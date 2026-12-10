use std::collections::{BTreeSet, HashMap, HashSet};

use super::color::Rgba;
use super::table::{Base, Overrides, Tokens};

pub const MOST_BYTES: usize = 1 << 20;
pub const MOST_DECLARATIONS: usize = 8192;
pub const MOST_HEADER: usize = 8 << 10;
pub const MOST_VAR_DEPTH: usize = 16;
pub const MOST_VALUE: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    TooLarge,
    NotText,
    HeaderTooLong(usize),
    TooManyDeclarations,
}

impl Refusal {
    pub fn describe(&self) -> String {
        match self {
            Refusal::TooLarge => format!("This file is over {} KiB, the most a theme can be.", MOST_BYTES / 1024),
            Refusal::NotText => "This file is not UTF-8 text.".to_owned(),
            Refusal::HeaderTooLong(bytes) => {
                format!("The /** */ header is {bytes} bytes long, and it can be at most {MOST_HEADER}.")
            }
            Refusal::TooManyDeclarations => format!("This file sets more than {MOST_DECLARATIONS} variables."),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub name: String,
    pub author: String,
    pub description: String,
    pub website: String,
    pub invite: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Root,
    Only(Base),
}

impl Scope {
    fn covers(self, base: Base) -> bool {
        match self {
            Scope::Root => true,
            Scope::Only(only) => only == base,
        }
    }

    fn named(selector: &str) -> Option<Scope> {
        match selector {
            ":root" => Some(Scope::Root),
            ".theme-dark" => Some(Scope::Only(Base::Dark)),
            ".theme-light" => Some(Scope::Only(Base::Light)),
            ".theme-midnight" => Some(Scope::Only(Base::Midnight)),
            ".theme-darker" => Some(Scope::Only(Base::Darker)),
            _ => None,
        }
    }
}

struct Declaration {
    id: usize,
    scope: Scope,
    name: String,
    value: String,
}

#[derive(Default)]
struct Sheet {
    declarations: Vec<Declaration>,
    sources: usize,
    ignored_rules: usize,
    ignored_declarations: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub applied: usize,
    pub unknown: usize,
    pub not_colors: usize,
    pub missing: usize,
    pub cycles: usize,
    pub too_deep: usize,
    pub ignored_rules: usize,
    pub ignored_declarations: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub header: Header,
    pub overrides: Overrides,
    pub counts: Counts,
}

pub fn parse(bytes: &[u8], file: &str, tokens: &Tokens) -> Result<Parsed, Refusal> {
    if bytes.len() > MOST_BYTES {
        return Err(Refusal::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Refusal::NotText)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let header = header(text, file)?;
    let sheet = read(text)?;
    let (overrides, counts) = resolve(&sheet, tokens);
    Ok(Parsed {
        header,
        overrides,
        counts,
    })
}

pub fn header(text: &str, file: &str) -> Result<Header, Refusal> {
    let stem = file
        .len()
        .checked_sub(4)
        .filter(|&cut| file.is_char_boundary(cut) && file[cut..].eq_ignore_ascii_case(".css"))
        .map_or(file, |cut| &file[..cut]);
    let mut found = Header {
        name: stem.to_owned(),
        author: "Unknown Author".to_owned(),
        description: "A Discord Theme.".to_owned(),
        website: String::new(),
        invite: String::new(),
    };
    let Some((_, after)) = text.split_once("/**") else {
        return Ok(found);
    };
    let block = after.split_once("*/").map_or(after, |(block, _)| block);
    if block.len() > MOST_HEADER {
        return Err(Refusal::HeaderTooLong(block.len()));
    }
    let mut fields: Vec<(&str, String)> = Vec::new();
    let mut field = "";
    let mut accumulated = String::new();
    for (index, line) in block.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let line = if index == 0 {
            line
        } else {
            let line = line.trim_start();
            let line = line.strip_prefix('*').unwrap_or(line);
            line.strip_prefix(' ').unwrap_or(line)
        };
        if line.chars().all(|c| c == '*' || c.is_whitespace()) {
            continue;
        }
        if let Some(tagged) = line.strip_prefix('@').filter(|rest| !rest.starts_with(' ')) {
            fields.push((field, std::mem::take(&mut accumulated)));
            let (name, rest) = tagged.split_once(' ').unwrap_or((tagged, ""));
            field = name;
            accumulated = rest.to_owned();
        } else {
            let line = line.replacen("\\n", "\n", 1);
            accumulated.push(' ');
            match line.strip_prefix("\\@") {
                Some(rest) => {
                    accumulated.push('@');
                    accumulated.push_str(rest);
                }
                None => accumulated.push_str(&line),
            }
        }
    }
    fields.push((field, accumulated));
    for (name, value) in fields {
        let value = value.trim().to_owned();
        match name {
            "name" if !value.is_empty() => found.name = value,
            "author" if !value.is_empty() => found.author = value,
            "description" if !value.is_empty() => found.description = value,
            "website" => found.website = value,
            "invite" => found.invite = value,
            _ => {}
        }
    }
    Ok(found)
}

fn strip_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut at, mut copied) = (0, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'"' | b'\'' => at = string_end(bytes, at),
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                out.push_str(&text[copied..at]);
                out.push(' ');
                at = memchr::memmem::find(&bytes[at + 2..], b"*/").map_or(bytes.len(), |end| at + 2 + end + 2);
                copied = at;
            }
            _ => at += 1,
        }
    }
    out.push_str(&text[copied..]);
    out
}

fn string_end(bytes: &[u8], open: usize) -> usize {
    let quote = bytes[open];
    let mut at = open + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'\n' => return at,
            byte if byte == quote => return at + 1,
            _ => at += 1,
        }
    }
    bytes.len()
}

fn block_end(bytes: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    let mut at = open;
    while at < bytes.len() {
        match bytes[at] {
            b'"' | b'\'' => {
                at = string_end(bytes, at);
                continue;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
        at += 1;
    }
    bytes.len()
}

fn scopes(prelude: &str) -> Vec<Scope> {
    let mut found = Vec::new();
    for selector in prelude.split(',') {
        let selector = selector.trim();
        let named = if selector.eq_ignore_ascii_case(":root") {
            Some(Scope::Root)
        } else {
            Scope::named(selector)
        };
        if let Some(scope) = named.filter(|scope| !found.contains(scope)) {
            found.push(scope);
        }
    }
    found
}

fn read(text: &str) -> Result<Sheet, Refusal> {
    let clean = strip_comments(text);
    let bytes = clean.as_bytes();
    let mut sheet = Sheet::default();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        while at < bytes.len() && !matches!(bytes[at], b'{' | b';' | b'}') {
            at = match bytes[at] {
                b'"' | b'\'' => string_end(bytes, at),
                _ => at + 1,
            };
        }
        let prelude = clean[start..at.min(bytes.len())].trim();
        match bytes.get(at) {
            None => {
                sheet.ignored_rules += usize::from(!prelude.is_empty());
                break;
            }
            Some(b';') => {
                sheet.ignored_rules += usize::from(!prelude.is_empty());
                at += 1;
            }
            Some(b'}') => at += 1,
            Some(_) => {
                let end = block_end(bytes, at);
                let scopes = scopes(prelude);
                if prelude.starts_with('@') || scopes.is_empty() {
                    sheet.ignored_rules += 1;
                } else {
                    body(&clean[at + 1..end], &scopes, &mut sheet)?;
                }
                at = end + 1;
            }
        }
    }
    Ok(sheet)
}

fn body(text: &str, scopes: &[Scope], sheet: &mut Sheet) -> Result<(), Refusal> {
    let bytes = text.as_bytes();
    let (mut at, mut start, mut parens) = (0, 0, 0usize);
    while at < bytes.len() {
        match bytes[at] {
            b'"' | b'\'' => {
                at = string_end(bytes, at);
                continue;
            }
            b'(' => parens += 1,
            b')' => parens = parens.saturating_sub(1),
            b'{' => {
                sheet.ignored_rules += 1;
                at = block_end(bytes, at) + 1;
                start = at;
                parens = 0;
                continue;
            }
            b';' if parens == 0 => {
                declaration(&text[start..at], scopes, sheet)?;
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    if start < bytes.len() {
        declaration(&text[start..], scopes, sheet)?;
    }
    Ok(())
}

fn declaration(text: &str, scopes: &[Scope], sheet: &mut Sheet) -> Result<(), Refusal> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    let Some((name, value)) = text
        .split_once(':')
        .and_then(|(name, value)| Some((name.trim().strip_prefix("--")?, value)))
        .filter(|(name, _)| !name.is_empty() && !name.contains(char::is_whitespace))
    else {
        sheet.ignored_declarations += 1;
        return Ok(());
    };
    if sheet.sources == MOST_DECLARATIONS {
        return Err(Refusal::TooManyDeclarations);
    }
    let value = value.trim();
    let value = value
        .len()
        .checked_sub(10)
        .filter(|&cut| value.is_char_boundary(cut) && value[cut..].eq_ignore_ascii_case("!important"))
        .map_or(value, |cut| value[..cut].trim_end());
    let id = sheet.sources;
    sheet.sources += 1;
    for &scope in scopes {
        sheet.declarations.push(Declaration {
            id,
            scope,
            name: name.to_owned(),
            value: value.to_owned(),
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unreadable {
    NotAColor,
    Missing,
    Cycle,
    TooDeep,
}

fn variable(value: &str) -> Option<(&str, Option<&str>)> {
    let inner = value
        .get(..4)
        .filter(|head| head.eq_ignore_ascii_case("var("))
        .and(value.get(4..))?
        .strip_suffix(')')?;
    let (name, fallback) = match inner.split_once(',') {
        Some((name, fallback)) => (name, Some(fallback.trim())),
        None => (inner, None),
    };
    Some((name.trim().strip_prefix("--")?, fallback))
}

fn color<'a>(
    value: &'a str,
    env: &HashMap<&'a str, (usize, &'a str)>,
    stack: &mut Vec<&'a str>,
    depth: usize,
) -> Result<Rgba, Unreadable> {
    let value = value.trim();
    if value.len() > MOST_VALUE {
        return Err(Unreadable::NotAColor);
    }
    let Some((name, fallback)) = variable(value) else {
        return Rgba::parse(value).ok_or(Unreadable::NotAColor);
    };
    if depth == MOST_VAR_DEPTH {
        return Err(Unreadable::TooDeep);
    }
    if stack.contains(&name) {
        return Err(Unreadable::Cycle);
    }
    match (env.get(name), fallback) {
        (Some(&(_, target)), _) => {
            stack.push(name);
            let found = color(target, env, stack, depth + 1);
            stack.pop();
            found
        }
        (None, Some(fallback)) => color(fallback, env, stack, depth + 1),
        (None, None) => Err(Unreadable::Missing),
    }
}

fn referenced(value: &str, into: &mut HashSet<String>) {
    let mut rest = value;
    while let Some(at) = rest.find("var(") {
        rest = &rest[at + 4..];
        let name = rest.trim_start();
        if let Some(name) = name.strip_prefix("--") {
            let end = name
                .find(|c: char| c == ')' || c == ',' || c.is_whitespace())
                .unwrap_or(name.len());
            into.insert(name[..end].to_owned());
        }
    }
}

fn resolve(sheet: &Sheet, tokens: &Tokens) -> (Overrides, Counts) {
    let mut found: Vec<(Base, super::table::TokenIndex, Rgba)> = Vec::new();
    let mut applied = HashSet::new();
    let mut failed: HashMap<usize, Unreadable> = HashMap::new();
    for base in Base::ALL {
        let mut env: HashMap<&str, (usize, &str)> = HashMap::new();
        for declaration in sheet.declarations.iter().filter(|it| it.scope.covers(base)) {
            env.insert(&declaration.name, (declaration.id, &declaration.value));
        }
        for (&name, &(id, value)) in &env {
            let Some(token) = tokens.find(name) else { continue };
            match color(value, &env, &mut vec![name], 0) {
                Ok(rgba) => {
                    found.push((base, token, rgba));
                    applied.insert(id);
                }
                Err(why) => {
                    failed.insert(id, why);
                }
            }
        }
    }
    found.sort_unstable_by_key(|&(base, token, _)| (base.index(), token));
    let mut overrides = Overrides::default();
    for (base, token, rgba) in found {
        overrides.push(base, token, rgba);
    }
    let mut uses = HashSet::new();
    for declaration in &sheet.declarations {
        referenced(&declaration.value, &mut uses);
    }
    let unknown: BTreeSet<&str> = sheet
        .declarations
        .iter()
        .map(|declaration| declaration.name.as_str())
        .filter(|name| tokens.find(name).is_none() && !uses.contains(*name))
        .collect();
    let failed_only = |kind: Unreadable| {
        failed
            .iter()
            .filter(|&(id, &why)| why == kind && !applied.contains(id))
            .count()
    };
    let counts = Counts {
        applied: applied.len(),
        unknown: unknown.len(),
        not_colors: failed_only(Unreadable::NotAColor),
        missing: failed_only(Unreadable::Missing),
        cycles: failed_only(Unreadable::Cycle),
        too_deep: failed_only(Unreadable::TooDeep),
        ignored_rules: sheet.ignored_rules,
        ignored_declarations: sheet.ignored_declarations,
    };
    (overrides, counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patches::themes::table::tests::sample;
    use crate::patches::themes::table::TokenIndex;

    const LOW: TokenIndex = TokenIndex(0);
    const DEFAULT: TokenIndex = TokenIndex(1);
    const LINK: TokenIndex = TokenIndex(2);

    fn parsed(text: &str) -> Parsed {
        let (tokens, _) = sample();
        parse(text.as_bytes(), "made-up.css", &tokens).unwrap()
    }

    fn entries(overrides: &Overrides) -> Vec<(Base, TokenIndex, Rgba)> {
        overrides.iter().collect()
    }

    #[test]
    fn root_sets_every_base_and_a_theme_class_only_its_own() {
        let found = parsed(
            ":root { --text-link: #111111; }\n.theme-light { --text-link: #222222; }\n.theme-darker { --background-base-low: #33333380; }",
        );
        assert_eq!(
            entries(&found.overrides),
            vec![
                (Base::Dark, LINK, Rgba(0x111111ff)),
                (Base::Light, LINK, Rgba(0x222222ff)),
                (Base::Midnight, LINK, Rgba(0x111111ff)),
                (Base::Darker, LOW, Rgba(0x33333380)),
                (Base::Darker, LINK, Rgba(0x111111ff)),
            ]
        );
        assert_eq!(found.counts.applied, 3);
    }

    #[test]
    fn a_later_root_rule_wins_over_an_earlier_theme_class() {
        let found = parsed(".theme-light { --text-link: #222222; }\n:root { --text-link: #111111; }");
        assert_eq!(
            found.overrides.iter().find(|entry| entry.0 == Base::Light),
            Some((Base::Light, LINK, Rgba(0x111111ff)))
        );
        assert_eq!(found.counts.applied, 1);
    }

    #[test]
    fn a_var_chain_resolves_per_base_and_helpers_are_not_unknown() {
        let found = parsed(
            ":root { --accent: #ff7ab6; --text-link: var(--middle); --middle: var(--accent); }\n.theme-light { --accent: rgba(10, 20, 30, 0.5); }",
        );
        assert_eq!(
            found.overrides.iter().find(|entry| entry.0 == Base::Dark),
            Some((Base::Dark, LINK, Rgba(0xff7ab6ff)))
        );
        assert_eq!(
            found.overrides.iter().find(|entry| entry.0 == Base::Light),
            Some((Base::Light, LINK, Rgba(0x0a141e80)))
        );
        assert_eq!(found.counts.unknown, 0);
        assert_eq!(found.counts.applied, 1);
    }

    #[test]
    fn a_var_fallback_is_used_only_when_the_name_is_missing() {
        let found = parsed(":root { --text-link: var(--nowhere, #00ff00); --text-default: var(--nowhere); }");
        assert_eq!(entries(&found.overrides).len(), 4);
        assert!(found
            .overrides
            .iter()
            .all(|(_, token, rgba)| token == LINK && rgba == Rgba(0x00ff00ff)));
        assert_eq!(found.counts.missing, 1);
        assert_eq!(found.counts.applied, 1);
    }

    #[test]
    fn a_var_cycle_is_refused_by_name() {
        let found = parsed(
            ":root { --a: var(--b); --b: var(--a); --text-link: var(--a); --text-default: var(--text-default); }",
        );
        assert_eq!(found.overrides.len(), 0);
        assert_eq!(found.counts.cycles, 2);
        assert_eq!(found.counts.applied, 0);
    }

    #[test]
    fn a_var_chain_deeper_than_the_limit_is_refused_by_name() {
        let mut text = String::from(":root { --text-link: var(--v0); ");
        for level in 0..MOST_VAR_DEPTH {
            text.push_str(&format!("--v{level}: var(--v{}); ", level + 1));
        }
        text.push_str(&format!("--v{MOST_VAR_DEPTH}: #123456; }}"));
        assert_eq!(parsed(&text).counts.too_deep, 1);
        let nested = format!(
            ":root {{ --text-link: {}#123456{}; }}",
            "var(--x, ".repeat(MOST_VAR_DEPTH + 4),
            ")".repeat(MOST_VAR_DEPTH + 4)
        );
        assert_eq!(parsed(&nested).counts.too_deep, 1);
        let huge = format!(
            ":root {{ --text-link: {}#123456{}; }}",
            "var(--x, ".repeat(5000),
            ")".repeat(5000)
        );
        let counts = parsed(&huge).counts;
        assert_eq!((counts.not_colors, counts.too_deep, counts.applied), (1, 0, 0));
        let fits = ":root { --text-link: var(--a); --a: var(--b); --b: #123456; }";
        assert_eq!(parsed(fits).counts.applied, 1);
    }

    #[test]
    fn old_web_names_are_counted_as_unknown_and_not_mapped() {
        let found = parsed(
            ":root { --background-primary: #101010; --text-normal: #202020; --text-default: #303030 !important; }",
        );
        assert_eq!(
            entries(&found.overrides),
            Base::ALL
                .iter()
                .map(|&base| (base, DEFAULT, Rgba(0x303030ff)))
                .collect::<Vec<_>>()
        );
        assert_eq!(found.counts.unknown, 2);
        assert_eq!(found.counts.applied, 1);
    }

    #[test]
    fn values_that_are_not_colors_and_rules_that_do_not_apply_are_counted() {
        let found = parsed(concat!(
            "@import url(\"https://example.invalid/x.css\");\n",
            "@media (max-width: 10px) { :root { --text-link: #ffffff; } }\n",
            ".chat { --text-link: #ffffff; color: red; }\n",
            ":root, .theme-dark .nested { --text-link: hsl(var(--hue) 50% 50%); --text-default: 12px; color: red; }\n",
            ":root { .nested { --text-link: #ffffff; } --background-base-low: #010203; }\n",
            "/* :root { --text-default: #ffffff; } */ ",
        ));
        assert_eq!(found.counts.ignored_rules, 4);
        assert_eq!(found.counts.ignored_declarations, 1);
        assert_eq!(found.counts.not_colors, 2);
        assert_eq!(found.counts.applied, 1);
        assert!(found
            .overrides
            .iter()
            .all(|(_, token, rgba)| token == LOW && rgba == Rgba(0x010203ff)));
    }

    #[test]
    fn a_value_over_the_length_limit_is_not_a_color() {
        let long = format!("rgb(1, 2, 3{})", " ".repeat(300));
        let found = parsed(&format!(
            ":root {{ --big: {long}; --text-link: var(--big); --text-default: #123456; }}"
        ));
        assert_eq!(
            entries(&found.overrides),
            Base::ALL
                .iter()
                .map(|&base| (base, DEFAULT, Rgba(0x123456ff)))
                .collect::<Vec<_>>()
        );
        assert_eq!(found.counts.not_colors, 1);
        assert_eq!(found.counts.applied, 1);
        let fits = format!("rgb(1, 2, 3{})", " ".repeat(MOST_VALUE - 12));
        assert_eq!(fits.len(), MOST_VALUE);
        let found = parsed(&format!(":root {{ --text-link: {fits}; }}"));
        assert_eq!(
            entries(&found.overrides),
            Base::ALL
                .iter()
                .map(|&base| (base, LINK, Rgba(0x010203ff)))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn braces_and_comments_inside_strings_do_not_end_a_rule() {
        let found = parsed(":root { --x: \"}\"; --y: '/*'; --text-link: #abc; }");
        assert!(found
            .overrides
            .iter()
            .all(|(_, token, rgba)| token == LINK && rgba == Rgba(0xaabbccff)));
        assert_eq!(found.counts.applied, 1);
    }

    #[test]
    fn broken_css_ends_without_a_panic() {
        for text in [
            ":root { --text-link: #fff",
            ":root {{{{",
            "}}}} :root",
            "/* open",
            "\"open",
            ":root { --text-link: var(",
            "a{b:c}d{",
        ] {
            let (tokens, _) = sample();
            assert!(parse(text.as_bytes(), "made-up.css", &tokens).is_ok(), "{text}");
        }
    }

    #[test]
    fn a_file_over_the_size_limit_is_refused() {
        let (tokens, _) = sample();
        let big = vec![b' '; MOST_BYTES + 1];
        let refused = parse(&big, "made-up.css", &tokens).unwrap_err();
        assert_eq!(refused, Refusal::TooLarge);
        assert_eq!(
            refused.describe(),
            "This file is over 1024 KiB, the most a theme can be."
        );
        assert!(parse(&big[1..], "made-up.css", &tokens).is_ok());
    }

    #[test]
    fn a_file_that_is_not_utf8_is_refused() {
        let (tokens, _) = sample();
        assert_eq!(
            parse(&[b':', 0xff, 0xfe], "made-up.css", &tokens),
            Err(Refusal::NotText)
        );
    }

    #[test]
    fn a_header_over_the_limit_is_refused() {
        let (tokens, _) = sample();
        let long = format!("/**\n * @name {}\n */", "n".repeat(MOST_HEADER));
        assert!(matches!(
            parse(long.as_bytes(), "made-up.css", &tokens),
            Err(Refusal::HeaderTooLong(_))
        ));
        let unclosed = format!("/** @name x\n{}", " ".repeat(MOST_HEADER));
        assert!(matches!(
            parse(unclosed.as_bytes(), "made-up.css", &tokens),
            Err(Refusal::HeaderTooLong(_))
        ));
    }

    #[test]
    fn too_many_declarations_are_refused() {
        let (tokens, _) = sample();
        let mut text = String::from(":root {");
        for at in 0..MOST_DECLARATIONS {
            text.push_str(&format!("--v{at}: #000;"));
        }
        assert!(parse(format!("{text}}}").as_bytes(), "made-up.css", &tokens).is_ok());
        text.push_str("--one-more: #000; }");
        assert_eq!(
            parse(text.as_bytes(), "made-up.css", &tokens),
            Err(Refusal::TooManyDeclarations)
        );
    }

    #[test]
    fn the_header_reads_betterdiscord_meta_and_falls_back_to_the_file_name() {
        let text = "\u{feff}/**\r\n * @name Midnight Rose\r\n * @author thororen\r\n * @description Dark with pink\r\n * \\@everyone gets accents.\r\n * @version 1.0.0\r\n * @website https://example.invalid/rose\r\n * @invite made-up\r\n **/\n:root {}";
        let (tokens, _) = sample();
        let found = parse(text.as_bytes(), "rose.css", &tokens).unwrap();
        assert_eq!(
            found.header,
            Header {
                name: "Midnight Rose".to_owned(),
                author: "thororen".to_owned(),
                description: "Dark with pink @everyone gets accents.".to_owned(),
                website: "https://example.invalid/rose".to_owned(),
                invite: "made-up".to_owned(),
            }
        );
        assert_eq!(
            header(":root {}", "Plain.CSS").unwrap(),
            Header {
                name: "Plain".to_owned(),
                author: "Unknown Author".to_owned(),
                description: "A Discord Theme.".to_owned(),
                website: String::new(),
                invite: String::new(),
            }
        );
    }
}
