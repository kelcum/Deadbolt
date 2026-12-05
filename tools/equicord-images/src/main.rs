// Fetches the newest Discord Phoenix image of each platform into phoenix-images/ and runs the loader's
// locator tests against them. Developer tool only, kept out of the loader build.

mod download;
mod manifest;
mod target;
mod template;
mod unpack;

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};

use download::{Client, FetchError};
use manifest::{parse_update, ManifestError, Sha256, Version};
use target::{Os, Target, DEFAULT_TARGETS};
use template::{ManifestTemplate, ENV_VAR, LOCAL_FILE};
use unpack::UnpackError;

const IMAGES_DIR: &str = "phoenix-images";
const TEST_VARIABLE_PREFIX: &str = "EQUICORD_TEST_";
const LOCK_FILE: &str = ".lock";
const USAGE: &str = "\
Usage: equicord-images [--env] [--repo <path>] [<target>...] [-- <test args>...]

Fetches the newest Phoenix image of each target into phoenix-images/, checks every hash and runs
`cargo test -p equicord-loader -- --test-threads=1` with EQUICORD_TEST_PE, EQUICORD_TEST_ELF and
EQUICORD_TEST_MACHO pointing at them.

  <target>       win-x64, linux-x64, osx-arm64 (the default), or another platform and arch pair
  --env          only fetch, then print the variable assignments for your shell
  --repo <path>  run the tests in another checkout (the images stay in this one)
  -- <args>      passed on to the test binary, like a test name filter";

#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Test {
        repo: Option<PathBuf>,
        test_args: Vec<OsString>,
    },
    PrintEnv,
}

#[derive(Debug, PartialEq, Eq)]
struct Options {
    mode: Mode,
    targets: Vec<Target>,
}

struct Image {
    target: Target,
    version: Version,
    binary: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Summary {
    passed: u64,
    failed: u64,
    ignored: u64,
}

struct TestRun {
    summary: Option<Summary>,
    status: ExitStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunVerdict {
    NoResults,
    NothingRan(Summary),
    Failed(Summary),
    Passed(Summary),
}

#[derive(Debug)]
enum ImageError {
    Manifest(FetchError),
    BadManifest(ManifestError),
    Package(FetchError),
    Unpack(UnpackError),
    Io { what: PathBuf, err: io::Error },
    Busy { dir: PathBuf },
    NoBinary { candidates: &'static [&'static str] },
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::Manifest(err) => write!(f, "no manifest, {err}"),
            ImageError::BadManifest(err) => write!(f, "{err}"),
            ImageError::Package(err) => write!(f, "no package, {err}"),
            ImageError::Unpack(err) => write!(f, "could not unpack, {err}"),
            ImageError::Io { what, err } => write!(f, "{}: {err}", what.display()),
            ImageError::Busy { dir } => {
                write!(
                    f,
                    "another run is fetching into {}, try again when it is done",
                    dir.display()
                )
            }
            ImageError::NoBinary { candidates } => {
                write!(f, "the package has none of {}", candidates.join(", "))
            }
        }
    }
}

fn main() -> ExitCode {
    let options = match parse_args(std::env::args_os().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let template = match ManifestTemplate::load(&tool_dir().join(LOCAL_FILE), std::env::var_os(ENV_VAR)) {
        Ok(template) => template,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    let images_root = this_repo().join(IMAGES_DIR);
    let client = Client::new();
    let mut images = Vec::new();
    let mut missing = Vec::new();
    for target in &options.targets {
        match fetch(&client, &template, &images_root, *target) {
            Ok(image) => images.push(image),
            Err(err) => {
                eprintln!("{target}: not fetched, {err}");
                missing.push((*target, err.to_string()));
            }
        }
    }
    match options.mode {
        Mode::PrintEnv => {
            for line in env_lines(Shell::host(), &images) {
                println!("{line}");
            }
            report_images(&mut io::stderr(), &images, &missing);
            if missing.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Mode::Test { repo, test_args } => {
            if images.is_empty() {
                report_images(&mut io::stdout(), &images, &missing);
                println!("No image was fetched, so no test ran.");
                return ExitCode::FAILURE;
            }
            let repo = repo.unwrap_or_else(this_repo);
            let verdict = match run_tests(&repo, &images, &test_args) {
                Ok(run) => judge(run.summary, run.status.success()),
                Err(reason) => {
                    report_images(&mut io::stdout(), &images, &missing);
                    println!("The loader tests did not run: {reason}.");
                    return ExitCode::FAILURE;
                }
            };
            report_images(&mut io::stdout(), &images, &missing);
            println!("{}", describe(verdict, &repo));
            let fetched: Vec<Os> = images.iter().map(|image| image.target.os).collect();
            for note in skipped_notes(&fetched, host_skips()) {
                println!("{note}");
            }
            if run_succeeded(verdict, missing.len()) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn judge(summary: Option<Summary>, cargo_succeeded: bool) -> RunVerdict {
    match summary {
        None => RunVerdict::NoResults,
        Some(summary) if !cargo_succeeded => RunVerdict::Failed(summary),
        Some(summary) if summary.passed == 0 && summary.failed == 0 => RunVerdict::NothingRan(summary),
        Some(summary) if summary.failed == 0 => RunVerdict::Passed(summary),
        Some(summary) => RunVerdict::Failed(summary),
    }
}

fn run_succeeded(verdict: RunVerdict, missing: usize) -> bool {
    match verdict {
        RunVerdict::Passed(_) => missing == 0,
        RunVerdict::NoResults | RunVerdict::NothingRan(_) | RunVerdict::Failed(_) => false,
    }
}

fn describe(verdict: RunVerdict, repo: &Path) -> String {
    let counts = |summary: Summary| {
        format!(
            "{} passed, {} failed, {} ignored",
            summary.passed, summary.failed, summary.ignored
        )
    };
    match verdict {
        RunVerdict::NoResults => "The loader tests did not build or run, so nothing was checked.".to_owned(),
        RunVerdict::NothingRan(summary) => format!(
            "No test ran in {} ({}), so nothing was checked. Look at the filter.",
            repo.display(),
            counts(summary)
        ),
        RunVerdict::Failed(summary) | RunVerdict::Passed(summary) => {
            format!("Loader tests in {}: {}.", repo.display(), counts(summary))
        }
    }
}

const LINUX_SKIPS: &str = "proxy, patches::ctrl_q, patches::krisp, patches::messages, patches::typing, plugins::devtools and the crate-level tests";
const MACOS_SKIPS: &str = "bridge, components, plugins, proxy, api::gateway, api::notifications, api::recognition, api::rest, api::users, patches::ctrl_q, patches::declared, patches::gateway, patches::krisp, patches::messages, patches::relaunch, patches::typing and the crate-level tests";

fn host_skips() -> Option<&'static str> {
    if cfg!(target_os = "linux") {
        Some(LINUX_SKIPS)
    } else if cfg!(target_os = "macos") {
        Some(MACOS_SKIPS)
    } else {
        None
    }
}

fn skipped_notes(fetched: &[Os], host_skips: Option<&str>) -> Vec<String> {
    let mut notes: Vec<String> = DEFAULT_TARGETS
        .iter()
        .filter(|target| !fetched.contains(&target.os))
        .map(|target| {
            format!(
                "{} was not set, so the loader skipped the tests that read it. They count as passed but did not run.",
                target.os.test_variable()
            )
        })
        .collect();
    if let Some(modules) = host_skips {
        notes.push(format!(
            "This host does not build {modules}, so their tests did not run. A full run needs a Windows host."
        ));
    }
    notes
}

fn add_result(total: &mut Option<Summary>, line: &str) {
    if let Some(result) = parse_result_line(line) {
        let total = total.get_or_insert(Summary {
            passed: 0,
            failed: 0,
            ignored: 0,
        });
        total.passed += result.passed;
        total.failed += result.failed;
        total.ignored += result.ignored;
    }
}

fn parse_args(args: impl Iterator<Item = OsString>) -> Result<Option<Options>, String> {
    let mut print_env = false;
    let mut repo = None;
    let mut targets: Vec<Target> = Vec::new();
    let mut test_args = Vec::new();
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(None),
            Some("--env") => print_env = true,
            Some("--repo") => {
                if repo.is_some() {
                    return Err("--repo is given twice.".to_owned());
                }
                repo = Some(PathBuf::from(args.next().ok_or("--repo needs a path.")?));
            }
            Some("--") => {
                test_args.extend(args.by_ref());
            }
            Some(option) if option.starts_with('-') => return Err(format!("Unknown option {option}.")),
            Some(text) => {
                let target = Target::parse(text)?;
                if let Some(other) = targets.iter().find(|other| other.os == target.os) {
                    return Err(format!(
                        "{other} and {target} both set {}, pick one per platform.",
                        target.os.test_variable()
                    ));
                }
                targets.push(target);
            }
            None => return Err(format!("{} is not valid text.", arg.to_string_lossy())),
        }
    }
    if targets.is_empty() {
        targets = DEFAULT_TARGETS.to_vec();
    }
    let mode = if print_env {
        if repo.is_some() || !test_args.is_empty() {
            return Err("--env only fetches, it takes no --repo and no test args.".to_owned());
        }
        Mode::PrintEnv
    } else {
        Mode::Test { repo, test_args }
    };
    Ok(Some(Options { mode, targets }))
}

fn tool_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn this_repo() -> PathBuf {
    tool_dir().ancestors().nth(2).map_or_else(tool_dir, Path::to_path_buf)
}

fn fetch(client: &Client, template: &ManifestTemplate, root: &Path, target: Target) -> Result<Image, ImageError> {
    let answer = client
        .manifest(&template.address(target))
        .map_err(ImageError::Manifest)?;
    let package = parse_update(&answer).map_err(ImageError::BadManifest)?;
    let version = package.version.to_string();
    let dir = root.join(target.to_string());
    fs::create_dir_all(&dir).map_err(|err| ImageError::Io { what: dir.clone(), err })?;
    let _lock = lock_target(&dir)?;
    let tree = dir.join(&version);
    let file = dir.join(format!("{version}.distro"));
    let candidates = target.os.binary_candidates();
    let binary = match cached(&tree, package.sha256, target.os)? {
        Cached::Ready(binary) => {
            eprintln!("{target}: {version} is already unpacked");
            remove_file_if_present(&file)?;
            binary
        }
        Cached::NoBinary => {
            remove_file_if_present(&file)?;
            return Err(ImageError::NoBinary { candidates });
        }
        Cached::NoMarker | Cached::OtherPackage => {
            if tree.exists() {
                eprintln!("{target}: {version} is not a finished install, fetching it again");
                remove_tree(&tree)?;
            }
            if download::file_matches(&file, package.size, package.sha256).map_err(ImageError::Package)? {
                eprintln!("{target}: {version} is already downloaded");
            } else {
                eprintln!(
                    "{target}: downloading {version} ({} MiB)",
                    package.size.div_ceil(1 << 20)
                );
                client
                    .package(&package, &dir.join(format!("{version}.part")), &file)
                    .map_err(ImageError::Package)?;
            }
            eprintln!("{target}: unpacking {version}");
            let reader = File::open(&file).map_err(|err| ImageError::Io {
                what: file.clone(),
                err,
            })?;
            let tar = brotli_decompressor::Decompressor::new(BufReader::new(reader), 64 * 1024);
            let staging = dir.join(format!("{version}.unpacking"));
            let manifest = unpack::install(tar, &staging, &tree, package.sha256).map_err(ImageError::Unpack)?;
            eprintln!(
                "{target}: {version} has {} files, every hash matches",
                manifest.files.len()
            );
            remove_file_if_present(&file)?;
            find_binary(&tree, target.os).ok_or(ImageError::NoBinary { candidates })?
        }
    };
    let binary = std::path::absolute(&binary).map_err(|err| ImageError::Io { what: binary, err })?;
    Ok(Image {
        target,
        version: package.version,
        binary,
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Cached {
    NoMarker,
    OtherPackage,
    NoBinary,
    Ready(PathBuf),
}

fn cached(tree: &Path, sha256: Sha256, os: Os) -> Result<Cached, ImageError> {
    let path = tree.join(unpack::MARKER);
    let io_err = |err| ImageError::Io {
        what: path.clone(),
        err,
    };
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Cached::NoMarker),
        Err(err) => return Err(io_err(err)),
    };
    let mut marker = Vec::new();
    file.take(128).read_to_end(&mut marker).map_err(io_err)?;
    if Sha256::parse_hex(String::from_utf8_lossy(&marker).trim()) != Some(sha256) {
        return Ok(Cached::OtherPackage);
    }
    Ok(find_binary(tree, os).map_or(Cached::NoBinary, Cached::Ready))
}

fn remove_tree(tree: &Path) -> Result<(), ImageError> {
    remove_file_if_present(&tree.join(unpack::MARKER))?;
    match fs::remove_dir_all(tree) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(ImageError::Io {
            what: tree.to_path_buf(),
            err,
        }),
        _ => Ok(()),
    }
}

fn find_binary(tree: &Path, os: Os) -> Option<PathBuf> {
    os.binary_candidates()
        .iter()
        .map(|path| {
            let mut binary = tree.join(unpack::FILES_DIR);
            binary.extend(path.split('/'));
            binary
        })
        .find(|path| path.is_file())
}

fn remove_file_if_present(path: &Path) -> Result<(), ImageError> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(ImageError::Io {
            what: path.to_path_buf(),
            err,
        }),
        _ => Ok(()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameCase {
    Exact,
    Ignored,
}

impl NameCase {
    fn host() -> NameCase {
        if cfg!(windows) {
            NameCase::Ignored
        } else {
            NameCase::Exact
        }
    }
}

fn is_test_variable(name: &str, case: NameCase) -> bool {
    match case {
        NameCase::Exact => name.starts_with(TEST_VARIABLE_PREFIX),
        NameCase::Ignored => name.to_ascii_uppercase().starts_with(TEST_VARIABLE_PREFIX),
    }
}

fn lock_target(dir: &Path) -> Result<File, ImageError> {
    let path = dir.join(LOCK_FILE);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|err| ImageError::Io {
            what: path.clone(),
            err,
        })?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(ImageError::Busy { dir: dir.to_path_buf() }),
        Err(TryLockError::Error(err)) => Err(ImageError::Io { what: path, err }),
    }
}

fn run_tests(repo: &Path, images: &[Image], test_args: &[OsString]) -> Result<TestRun, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let mut command = Command::new(cargo);
    command
        .current_dir(repo)
        .args(["test", "-p", "equicord-loader", "--", "--test-threads=1"])
        .args(test_args)
        .stdout(Stdio::piped());
    for (name, _) in std::env::vars_os() {
        if name
            .to_str()
            .is_some_and(|name| is_test_variable(name, NameCase::host()))
        {
            command.env_remove(name);
        }
    }
    for image in images {
        command.env(image.target.os.test_variable(), &image.binary);
    }
    let mut child = command.spawn().map_err(|err| format!("could not start cargo: {err}"))?;
    let mut summary: Option<Summary> = None;
    let mut read_error = None;
    if let Some(stdout) = child.stdout.take() {
        let mut stdout = BufReader::new(stdout);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match stdout.read_until(b'\n', &mut raw) {
                Ok(0) => break,
                Ok(_) => {}
                Err(err) => {
                    read_error = Some(err);
                    break;
                }
            }
            let line = String::from_utf8_lossy(&raw);
            let line = line.trim_end();
            println!("{line}");
            add_result(&mut summary, line);
        }
    }
    let status = child.wait().map_err(|err| format!("cargo did not finish: {err}"))?;
    if let Some(err) = read_error {
        return Err(format!("could not read the test output: {err}"));
    }
    Ok(TestRun { summary, status })
}

fn parse_result_line(line: &str) -> Option<Summary> {
    let rest = line.trim().strip_prefix("test result: ")?;
    let (_, counts) = rest.split_once(". ")?;
    let count = |label: &str| -> Option<u64> {
        counts
            .split("; ")
            .find_map(|part| part.strip_suffix(label)?.trim().parse().ok())
    };
    Some(Summary {
        passed: count(" passed")?,
        failed: count(" failed")?,
        ignored: count(" ignored")?,
    })
}

fn report_images(out: &mut impl Write, images: &[Image], missing: &[(Target, String)]) {
    let _ = writeln!(out);
    for image in images {
        let _ = writeln!(
            out,
            "{:<11} {}: {} was set to {}",
            image.target.to_string(),
            image.version,
            image.target.os.test_variable(),
            image.binary.display()
        );
    }
    for (target, reason) in missing {
        let _ = writeln!(out, "{:<11} not fetched, {reason}", target.to_string());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shell {
    PowerShell,
    Sh,
}

impl Shell {
    fn host() -> Shell {
        if cfg!(windows) {
            Shell::PowerShell
        } else {
            Shell::Sh
        }
    }
}

fn assignment(shell: Shell, name: &str, path: &Path) -> String {
    let path = path.display().to_string();
    match shell {
        Shell::PowerShell => {
            let mut quoted = String::with_capacity(path.len());
            for c in path.chars() {
                if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
                    quoted.push(c);
                }
                quoted.push(c);
            }
            format!("$env:{name} = '{quoted}'")
        }
        Shell::Sh => format!("export {name}='{}'", path.replace('\'', r"'\''")),
    }
}

fn env_lines(shell: Shell, images: &[Image]) -> Vec<String> {
    let mut lines: Vec<String> = images
        .iter()
        .map(|image| assignment(shell, image.target.os.test_variable(), &image.binary))
        .collect();
    lines.extend(
        DEFAULT_TARGETS
            .iter()
            .filter(|target| !images.iter().any(|image| image.target.os == target.os))
            .map(|target| unset(shell, target.os.test_variable())),
    );
    lines
}

fn unset(shell: Shell, name: &str) -> String {
    match shell {
        Shell::PowerShell => format!("Remove-Item Env:{name} -ErrorAction SilentlyContinue"),
        Shell::Sh => format!("unset {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use target::Arch;

    fn args(list: &[&str]) -> impl Iterator<Item = OsString> {
        list.iter().map(OsString::from).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn defaults_to_the_three_newest_images() {
        let options = parse_args(args(&[])).unwrap().unwrap();
        assert_eq!(
            options.mode,
            Mode::Test {
                repo: None,
                test_args: Vec::new()
            }
        );
        assert_eq!(options.targets, DEFAULT_TARGETS.to_vec());
    }

    #[test]
    fn reads_targets_repo_and_test_args() {
        let options = parse_args(args(&[
            "linux-arm64",
            "--repo",
            "../other",
            "--",
            "gpui",
            "--nocapture",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            options.targets,
            vec![Target {
                os: Os::Linux,
                arch: Arch::Arm64
            }]
        );
        assert_eq!(
            options.mode,
            Mode::Test {
                repo: Some(PathBuf::from("../other")),
                test_args: vec![OsString::from("gpui"), OsString::from("--nocapture")]
            }
        );
    }

    #[test]
    fn refuses_two_images_for_one_platform() {
        let err = parse_args(args(&["osx-arm64", "osx-x64"])).unwrap_err();
        assert_eq!(
            err,
            "osx-arm64 and osx-x64 both set EQUICORD_TEST_MACHO, pick one per platform."
        );
    }

    #[test]
    fn refuses_test_args_in_env_mode() {
        assert!(parse_args(args(&["--env", "--", "gpui"])).is_err());
        assert_eq!(parse_args(args(&["--env"])).unwrap().unwrap().mode, Mode::PrintEnv);
    }

    #[test]
    fn refuses_a_second_repo() {
        assert_eq!(
            parse_args(args(&["--repo", "a", "--repo", "b"])).unwrap_err(),
            "--repo is given twice."
        );
    }

    #[test]
    fn the_host_picks_its_own_rules() {
        if cfg!(windows) {
            assert_eq!(NameCase::host(), NameCase::Ignored);
            assert_eq!(Shell::host(), Shell::PowerShell);
        } else {
            assert_eq!(NameCase::host(), NameCase::Exact);
            assert_eq!(Shell::host(), Shell::Sh);
        }
    }

    #[test]
    fn clears_inherited_test_variables_by_the_host_rules() {
        assert!(is_test_variable("EQUICORD_TEST_PE", NameCase::Exact));
        assert!(!is_test_variable("equicord_test_pe", NameCase::Exact));
        assert!(is_test_variable("equicord_test_pe", NameCase::Ignored));
        assert!(is_test_variable("Equicord_Test_Macho", NameCase::Ignored));
        assert!(!is_test_variable("EQUICORD_IMAGES_MANIFEST_URL", NameCase::Ignored));
        assert!(!is_test_variable("MY_EQUICORD_TEST_PE", NameCase::Ignored));
    }

    #[test]
    fn refuses_an_unknown_option() {
        assert_eq!(parse_args(args(&["--fast"])).unwrap_err(), "Unknown option --fast.");
    }

    #[test]
    fn reads_cargo_result_lines() {
        let summary = parse_result_line(
            "test result: FAILED. 180 passed; 41 failed; 4 ignored; 0 measured; 0 filtered out; finished in 9.10s",
        )
        .unwrap();
        assert_eq!((summary.passed, summary.failed, summary.ignored), (180, 41, 4));
        assert!(parse_result_line("test gpui::locate::tests::finds_root ... ok").is_none());
    }

    #[test]
    fn names_each_state_of_a_cached_tree() {
        let abc = Sha256::parse_hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").unwrap();
        let other = Sha256::parse_hex("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855").unwrap();
        let tree = std::env::temp_dir().join(format!("equicord-images-cached-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tree);
        assert!(matches!(cached(&tree, abc, Os::Linux), Ok(Cached::NoMarker)));
        let bin = tree.join("files").join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("DiscordDevelopment"), b"elf").unwrap();
        assert!(matches!(cached(&tree, abc, Os::Linux), Ok(Cached::NoMarker)));
        fs::write(tree.join(unpack::MARKER), other.to_string()).unwrap();
        assert!(matches!(cached(&tree, abc, Os::Linux), Ok(Cached::OtherPackage)));
        fs::write(tree.join(unpack::MARKER), [0xff, 0xfe, 0x20, 0x6e]).unwrap();
        assert!(matches!(cached(&tree, abc, Os::Linux), Ok(Cached::OtherPackage)));
        fs::write(tree.join(unpack::MARKER), abc.to_string()).unwrap();
        assert!(
            matches!(cached(&tree, abc, Os::Linux), Ok(Cached::Ready(path)) if path == bin.join("DiscordDevelopment"))
        );
        assert!(matches!(cached(&tree, abc, Os::Windows), Ok(Cached::NoBinary)));
        fs::remove_file(bin.join("DiscordDevelopment")).unwrap();
        assert!(matches!(cached(&tree, abc, Os::Linux), Ok(Cached::NoBinary)));
        fs::remove_file(tree.join(unpack::MARKER)).unwrap();
        fs::create_dir(tree.join(unpack::MARKER)).unwrap();
        assert!(matches!(cached(&tree, abc, Os::Linux), Err(ImageError::Io { .. })));
        assert!(tree.join("files").is_dir());
        fs::remove_dir_all(tree).unwrap();
    }

    #[test]
    fn removing_a_tree_takes_the_marker_first() {
        let tree = std::env::temp_dir().join(format!("equicord-images-remove-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tree);
        fs::create_dir_all(tree.join("files")).unwrap();
        fs::write(tree.join(unpack::MARKER), b"x").unwrap();
        remove_tree(&tree).unwrap();
        assert!(!tree.exists());
        remove_tree(&tree).unwrap();
    }

    #[test]
    fn a_second_fetch_of_one_target_is_refused_while_the_first_runs() {
        let dir = std::env::temp_dir().join(format!("equicord-images-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let first = lock_target(&dir).unwrap();
        let second = lock_target(&dir);
        assert!(
            matches!(&second, Err(ImageError::Busy { dir: busy }) if *busy == dir),
            "{second:?}"
        );
        drop(first);
        drop(lock_target(&dir).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_run_where_no_test_ran_is_a_failure() {
        let mut summary = None;
        add_result(
            &mut summary,
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out",
        );
        let verdict = judge(summary, true);
        assert_eq!(
            verdict,
            RunVerdict::NothingRan(Summary {
                passed: 0,
                failed: 0,
                ignored: 0
            })
        );
        assert!(!run_succeeded(verdict, 0));
        assert_eq!(
            describe(verdict, Path::new("repo")),
            "No test ran in repo (0 passed, 0 failed, 0 ignored), so nothing was checked. Look at the filter."
        );
    }

    #[test]
    fn a_failed_cargo_wins_over_a_run_where_nothing_ran() {
        let nothing = Summary {
            passed: 0,
            failed: 0,
            ignored: 0,
        };
        assert_eq!(judge(Some(nothing), false), RunVerdict::Failed(nothing));
    }

    #[test]
    fn names_the_platforms_whose_tests_the_loader_skipped() {
        assert_eq!(
            skipped_notes(&[Os::Windows], None),
            [
                "EQUICORD_TEST_ELF was not set, so the loader skipped the tests that read it. They count as passed but did not run.",
                "EQUICORD_TEST_MACHO was not set, so the loader skipped the tests that read it. They count as passed but did not run.",
            ]
        );
        assert_eq!(
            skipped_notes(&[Os::Windows, Os::Linux, Os::Macos], Some("bridge")),
            ["This host does not build bridge, so their tests did not run. A full run needs a Windows host."]
        );
        assert!(skipped_notes(&[Os::Macos, Os::Linux, Os::Windows], None).is_empty());
    }

    #[test]
    fn a_run_without_result_lines_is_a_failure() {
        assert_eq!(judge(None, false), RunVerdict::NoResults);
        assert!(!run_succeeded(RunVerdict::NoResults, 0));
    }

    #[test]
    fn a_failing_test_or_cargo_fails_the_run() {
        let ran = Summary {
            passed: 3,
            failed: 0,
            ignored: 1,
        };
        assert_eq!(judge(Some(ran), false), RunVerdict::Failed(ran));
        let failed = Summary { failed: 2, ..ran };
        assert_eq!(judge(Some(failed), true), RunVerdict::Failed(failed));
        assert!(!run_succeeded(RunVerdict::Failed(failed), 0));
    }

    #[test]
    fn a_passing_run_succeeds_only_with_every_image() {
        let ran = Summary {
            passed: 3,
            failed: 0,
            ignored: 1,
        };
        assert_eq!(judge(Some(ran), true), RunVerdict::Passed(ran));
        assert!(run_succeeded(RunVerdict::Passed(ran), 0));
        assert!(!run_succeeded(RunVerdict::Passed(ran), 1));
    }

    #[test]
    fn quotes_the_path_for_powershell() {
        let path = Path::new("C:/work/it's \u{2018}a\u{2019} \u{201A}b\u{201B}/Discord Development");
        assert_eq!(
            assignment(Shell::PowerShell, "EQUICORD_TEST_MACHO", path),
            "$env:EQUICORD_TEST_MACHO = 'C:/work/it''s \u{2018}\u{2018}a\u{2019}\u{2019} \u{201A}\u{201A}b\u{201B}\u{201B}/Discord Development'"
        );
    }

    #[test]
    fn quotes_the_path_for_sh() {
        let path = Path::new("/work/it's \u{2018}a\u{2019}/Discord Development");
        assert_eq!(
            assignment(Shell::Sh, "EQUICORD_TEST_MACHO", path),
            "export EQUICORD_TEST_MACHO='/work/it'\\''s \u{2018}a\u{2019}/Discord Development'"
        );
    }

    #[test]
    fn env_mode_unsets_every_variable_it_did_not_set() {
        let image = Image {
            target: Target {
                os: Os::Windows,
                arch: Arch::X64,
            },
            version: manifest::parse_update(
                br#"{"full":{"host_version":[2,0,7],"package_sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","package_size":1,"url":"https://example.invalid/p"}}"#,
            )
            .unwrap()
            .version,
            binary: PathBuf::from("/images/DiscordDevelopment.exe"),
        };
        assert_eq!(
            env_lines(Shell::Sh, &[image]),
            [
                "export EQUICORD_TEST_PE='/images/DiscordDevelopment.exe'",
                "unset EQUICORD_TEST_ELF",
                "unset EQUICORD_TEST_MACHO",
            ]
        );
        assert_eq!(
            env_lines(Shell::PowerShell, &[]),
            [
                "Remove-Item Env:EQUICORD_TEST_PE -ErrorAction SilentlyContinue",
                "Remove-Item Env:EQUICORD_TEST_ELF -ErrorAction SilentlyContinue",
                "Remove-Item Env:EQUICORD_TEST_MACHO -ErrorAction SilentlyContinue",
            ]
        );
    }

    #[test]
    fn unsets_a_variable_for_each_shell() {
        assert_eq!(
            unset(Shell::PowerShell, "EQUICORD_TEST_ELF"),
            "Remove-Item Env:EQUICORD_TEST_ELF -ErrorAction SilentlyContinue"
        );
        assert_eq!(unset(Shell::Sh, "EQUICORD_TEST_ELF"), "unset EQUICORD_TEST_ELF");
    }
}
