use std::ffi::c_void;
use std::sync::RwLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{FlowControl, Instruction, Mnemonic, OpKind, Register};
use serde_json::Value;

use super::locate::{x86_code, x86_has_immediate};
use crate::components::artwork;
use crate::plugins::natives;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;
use crate::utils::sys::write_code;

const MOST_WORDS: usize = 200;

static MARK: AtomicUsize = AtomicUsize::new(0);
static SEARCHED: AtomicUsize = AtomicUsize::new(0);
static WORDS: RwLock<Words> = RwLock::new(Words {
    list: Vec::new(),
    whole: true,
    exact: false,
});

struct Words {
    list: Vec<Vec<char>>,
    whole: bool,
    exact: bool,
}

#[repr(C)]
struct Ranges {
    capacity: usize,
    first: *mut (usize, usize),
    len: usize,
}

type Find = extern "C-unwind" fn(*mut Ranges, *const c_void, *const u8, usize) -> *mut Ranges;

#[repr(C)]
struct Finder {
    drop: usize,
    size: usize,
    align: usize,
    call: [Find; 3],
}

static FINDER: Finder = Finder {
    drop: 0,
    size: 0,
    align: 1,
    call: [find; 3],
};

fn is_word(letter: Option<char>) -> bool {
    letter.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

fn folded(text: &str, exact: bool) -> Vec<char> {
    if exact {
        text.chars().collect()
    } else {
        text.chars().flat_map(char::to_lowercase).collect()
    }
}

impl Words {
    fn end(&self, text: &str, word: &[char]) -> Option<usize> {
        let mut left = word;
        for (at, letter) in text.char_indices() {
            if left.is_empty() {
                return Some(at);
            }
            if self.exact {
                left = left.strip_prefix(&[letter])?;
            } else {
                for lower in letter.to_lowercase() {
                    left = left.strip_prefix(&[lower])?;
                }
            }
        }
        left.is_empty().then_some(text.len())
    }

    fn find(&self, text: &str) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        let mut from = 0;
        let mut before = None;
        for (at, letter) in text.char_indices() {
            if at >= from
                && !(self.whole && is_word(before))
                && let Some(len) = self
                    .list
                    .iter()
                    .filter_map(|word| self.end(&text[at..], word))
                    .find(|&len| !self.whole || !is_word(text[at + len..].chars().next()))
            {
                from = at + len;
                found.push((at, from));
            }
            before = Some(letter);
        }
        found
    }
}

extern "C-unwind" fn find(out: *mut Ranges, _: *const c_void, text: *const u8, len: usize) -> *mut Ranges {
    // SAFETY: Phoenix passes a piece of message text as a &str.
    let text = unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(text, len)) };
    let found = WORDS.read().unwrap_or_else(|e| e.into_inner()).find(text);
    let mut ranges = Ranges {
        capacity: 0,
        first: std::ptr::dangling_mut(),
        len: 0,
    };
    if !found.is_empty() {
        // SAFETY: mark only passes this finder once the host allocator is known, and the host frees the Vec with it.
        unsafe {
            let allocate: extern "C" fn(usize, usize) -> *mut (usize, usize) =
                std::mem::transmute(artwork::allocator());
            let first = allocate(size_of_val(&found[..]), align_of::<usize>());
            if !first.is_null() {
                std::ptr::copy_nonoverlapping(found.as_ptr(), first, found.len());
                ranges = Ranges {
                    capacity: found.len(),
                    first,
                    len: found.len(),
                };
            }
        }
    }
    // SAFETY: out is Phoenix's return slot for a Vec<Range<usize>>.
    unsafe { out.write(ranges) };
    out
}

extern "C-unwind" fn mark(markup: *mut c_void, searched: *const c_void) {
    if !searched.is_null() {
        // SAFETY: set before the call is replaced.
        let original: extern "C-unwind" fn(*mut c_void, *const c_void) =
            unsafe { std::mem::transmute(SEARCHED.load(Ordering::Acquire)) };
        original(markup, searched);
    }
    if artwork::allocator() == 0 || WORDS.read().unwrap_or_else(|e| e.into_inner()).list.is_empty() {
        return;
    }
    // SAFETY: locate found Phoenix's own marker, which takes the markup and a &dyn Fn(&str) -> Vec<Range<usize>>.
    let mark: extern "C-unwind" fn(*mut c_void, *const c_void, *const Finder) =
        unsafe { std::mem::transmute(MARK.load(Ordering::Acquire)) };
    mark(markup, std::ptr::dangling(), &FINDER);
}

struct Site {
    skip: usize,
    len: usize,
    call: usize,
}

struct Targets {
    mark: usize,
    searched: usize,
    sites: Vec<Site>,
}

fn copies(ins: &Instruction, to: Register, from: Register) -> bool {
    ins.mnemonic() == Mnemonic::Mov
        && ins.op0_register() == to
        && ins.op1_kind() == OpKind::Register
        && ins.op1_register() == from
}

fn loads(ins: &Instruction, to: Register, from: Register, offset: u64) -> bool {
    ins.mnemonic() == Mnemonic::Mov
        && ins.op0_register() == to
        && ins.op1_kind() == OpKind::Memory
        && ins.memory_base() == from
        && ins.memory_index() == Register::None
        && ins.memory_displacement64() == offset
}

fn walker(image: &Image, mark: usize) -> Option<usize> {
    use Register::{R8, R9, RAX, RCX, RDX};
    let code = x86_code(image, mark, mark + 32);
    let [closure, table, blocks, len, first, jump, ..] = &code[..] else {
        return None;
    };
    (copies(closure, R9, R8)
        && copies(table, R8, RDX)
        && loads(blocks, RAX, RCX, 8)
        && loads(len, RDX, RCX, 16)
        && copies(first, RCX, RAX)
        && jump.flow_control() == FlowControl::UnconditionalBranch
        && jump.op0_kind() == OpKind::NearBranch64)
        .then(|| jump.near_branch_target() as usize)
}

fn guarded(image: &Image, call: usize) -> Result<Site, String> {
    let bad = || format!("the search marker call at {:#x} has no plain null check", call - image.base);
    let (start, _) = image.function_bounds(call).ok_or_else(bad)?;
    let code = x86_code(image, start, call + 16);
    let at = code.iter().position(|ins| ins.ip() as usize == call).ok_or_else(bad)?;
    let next = code[at + 1..]
        .iter()
        .find(|ins| ins.mnemonic() != Mnemonic::Nop)
        .ok_or_else(bad)?
        .ip();
    let after = code[at].next_ip();
    let skips: Vec<usize> = (1..at)
        .filter(|&i| {
            code[i].mnemonic() == Mnemonic::Je && (after..=next).contains(&code[i].near_branch_target())
        })
        .collect();
    let [skip] = skips[..] else { return Err(bad()) };
    let test = &code[skip - 1];
    let set = test.op0_register();
    let writes = |register: Register| {
        code[skip + 1..at]
            .iter()
            .filter(|ins| ins.op0_kind() == OpKind::Register && ins.op0_register().full_register() == register)
            .collect::<Vec<_>>()
    };
    let kept = if set == Register::RDX {
        writes(Register::RDX).is_empty() && !code[skip + 1..at].iter().any(|ins| ins.mnemonic() == Mnemonic::Call)
    } else {
        matches!(writes(Register::RDX).last(), Some(last) if copies(last, Register::RDX, set))
    };
    if test.mnemonic() != Mnemonic::Test || test.op1_register() != set || !kept {
        return Err(bad());
    }
    Ok(Site {
        skip: code[skip].ip() as usize,
        len: code[skip].len(),
        call,
    })
}

fn locate(image: &Image) -> Result<Targets, String> {
    let mut marks: Vec<(usize, usize)> = image
        .functions_at_column(b"automod_card.rs", 28)
        .into_iter()
        .flat_map(|(start, end)| image.calls_in(start, end))
        .filter_map(|(_, target)| Some((target, walker(image, target)?)))
        .collect();
    marks.sort_unstable();
    marks.dedup();
    let [(mark, walker)] = marks[..] else {
        return Err(format!("word marker not unique ({} matches)", marks.len()));
    };
    let mut searched: Vec<usize> = image
        .callers(walker)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .filter(|&(start, end)| {
            start != walker
                && x86_code(image, start, end).iter().take(3).any(|ins| {
                    ins.mnemonic() == Mnemonic::Cmp
                        && ins.memory_base() == Register::RDX
                        && ins.memory_displacement64() == 0x18
                        && x86_has_immediate(ins, 0)
                })
        })
        .map(|(start, _)| start)
        .collect();
    searched.dedup();
    let [searched] = searched[..] else {
        return Err(format!("search marker not unique ({} matches)", searched.len()));
    };
    let sites = image
        .callers(searched)
        .into_iter()
        .map(|call| guarded(image, call))
        .collect::<Result<Vec<_>, _>>()?;
    if !matches!(sites.len(), 1 | 2) {
        return Err(format!("expected 1 or 2 search marker calls, found {}", sites.len()));
    }
    Ok(Targets { mark, searched, sites })
}

fn hook(image: &Image) -> Result<(), String> {
    let Targets { mark: marker, searched, sites } = locate(image)?;
    MARK.store(marker, Ordering::Release);
    SEARCHED.store(searched, Ordering::Release);
    for site in &sites {
        replace_direct_call(image, site.call, searched, mark as *const () as usize, || Ok(()))?;
        // SAFETY: the branch only skipped the call when there was nothing to mark, and `mark` takes a null set.
        if !unsafe { write_code(site.skip, &vec![0x90; site.len]) } {
            return Err("could not write the null check".to_owned());
        }
    }
    Ok(())
}

fn set(args: &Value) -> Result<Value, String> {
    let words = &args[0];
    let exact = words["caseSensitive"] == true;
    let mut list: Vec<Vec<char>> = words["words"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|word| folded(word.trim(), exact))
        .filter(|word| !word.is_empty())
        .take(MOST_WORDS)
        .collect();
    list.sort_by_key(|word| std::cmp::Reverse(word.len()));
    *WORDS.write().unwrap_or_else(|e| e.into_inner()) = Words {
        list,
        whole: words["wholeWords"] != false,
        exact,
    };
    Ok(Value::Bool(true))
}

pub fn install(image: &Image) -> String {
    match hook(image) {
        Ok(()) => {
            natives::register("setHighlightWords", set);
            "highlight_words: ready".to_owned()
        }
        Err(error) => format!("highlight_words: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(text: &str, words: &[&str], whole: bool, exact: bool) -> Vec<String> {
        let mut list: Vec<_> = words.iter().map(|word| folded(word, exact)).collect();
        list.sort_by_key(|word| std::cmp::Reverse(word.len()));
        Words { list, whole, exact }
            .find(text)
            .into_iter()
            .map(|(from, to)| text[from..to].to_owned())
            .collect()
    }

    #[test]
    fn finds_words_without_splitting_letters() {
        assert_eq!(marked("Cat category cat!", &["cat"], true, false), ["Cat", "cat"]);
        assert_eq!(marked("Cat category", &["cat"], false, false), ["Cat", "cat"]);
        assert_eq!(marked("Cat cat", &["cat"], true, true), ["cat"]);
        assert_eq!(marked("łódź ŁÓDŹ łódźka", &["Łódź"], true, false), ["łódź", "ŁÓDŹ"]);
        assert_eq!(marked("İstanbul istanbul", &["istanbul"], true, false), ["istanbul"]);
        assert_eq!(marked("new york new", &["new", "new york"], true, false), ["new york", "new"]);
        assert_eq!(marked("c++ is c++x", &["c++"], true, false), ["c++"]);
        assert_eq!(marked("aaaa", &["aa"], false, false), ["aa", "aa"]);
        assert_eq!(marked("", &["a"], true, false), [""; 0]);
        assert_eq!(marked("ca", &["cat"], false, false), [""; 0]);
    }

    #[test]
    fn locates_the_word_marker() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let targets = locate(&image).unwrap_or_else(|error| panic!("{error}"));
        for site in &targets.sites {
            println!("call {:#x} skip {:#x}+{}", site.call - image.base, site.skip - image.base, site.len);
        }
        println!("mark {:#x} searched {:#x}", targets.mark - image.base, targets.searched - image.base);
    }
}
