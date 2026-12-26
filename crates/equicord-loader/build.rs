use std::path::Path;
use std::{env, fs};

fn main() {
    if !cfg!(any(feature = "quickjs", feature = "stardust")) {
        panic!("Select a plugin engine. For Stardust use --no-default-features --features stardust");
    }
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    let bundles = Path::new(&root).join("../../dist/plugins");
    println!("cargo:rerun-if-changed={}", bundles.display());
    let mut files: Vec<_> = fs::read_dir(&bundles)
        .unwrap_or_else(|_| panic!("dist/plugins is missing, run `pnpm install` and `pnpm run bundle` in plugins/"))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "js"))
        .collect();
    files.sort();
    let mut out = String::from("static BUILTIN: &[(&str, &str)] = &[\n");
    for path in files {
        println!("cargo:rerun-if-changed={}", path.display());
        let path = fs::canonicalize(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name == "noMiddleClickPaste.js" {
            out.push_str("    #[cfg(target_os = \"linux\")]\n");
        }
        out.push_str(&format!(
            "    ({name:?}, include_str!({:?})),\n",
            path.to_string_lossy()
        ));
    }
    out.push_str("];\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("builtin.rs"), out).unwrap();

    // Strip blank lines, indentation, and full-line comments from the prelude to shrink binary size & JS parse time.
    let mut prelude_min = String::new();
    let files: &[&str] = if cfg!(feature = "quickjs") {
        &["polyfills.js", "prelude.js"]
    } else {
        &["prelude.js"]
    };
    for name in files {
        let path = Path::new(&root).join("src/bridge").join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        for line in fs::read_to_string(&path).unwrap().lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }
            prelude_min.push_str(trimmed);
            prelude_min.push('\n');
        }
    }
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("prelude.min.js"),
        prelude_min,
    )
    .unwrap();

    if cfg!(not(feature = "quickjs")) {
        println!("cargo:rerun-if-env-changed=STARDUST_DIR");
        let dir = env::var("STARDUST_DIR").expect("set STARDUST_DIR to an unpacked Stardust release");
        let name = if env::var_os("CARGO_CFG_WINDOWS").is_some() {
            "stardust-worker.exe"
        } else {
            "stardust-worker"
        };
        let worker = Path::new(&dir).join(name);
        if !worker.is_file() {
            panic!(
                "{} is missing, set STARDUST_DIR to an unpacked Stardust release",
                worker.display()
            );
        }
        println!("cargo:rerun-if-changed={}", worker.display());
        println!("cargo:rustc-env=STARDUST_WORKER={}", worker.display());
    }

    let git_dir = std::process::Command::new("git")
        .args(["rev-parse", "--git-dir"])
        .current_dir(&root)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            let raw = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            let path = Path::new(&raw);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                Path::new(&root).join(path)
            }
        })
        .unwrap_or_else(|| Path::new(&root).join("../../.git"));
    for path in ["HEAD", "refs/heads", "packed-refs"] {
        println!("cargo:rerun-if-changed={}", git_dir.join(path).display());
    }
    println!("cargo:rerun-if-env-changed=EQUICORD_GIT_HASH");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    let hash = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&root)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|value| !value.is_empty())
        .or_else(|| env::var("EQUICORD_GIT_HASH").ok().filter(|value| !value.is_empty()))
        .or_else(|| env::var("GITHUB_SHA").ok().filter(|value| !value.is_empty()))
        .unwrap_or_default();
    println!("cargo:rustc-env=EQUICORD_GIT_HASH={hash}");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let timestamp = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        });
    println!("cargo:rustc-env=EQUICORD_BUILD_TIMESTAMP={timestamp}");
    println!(
        "cargo:rustc-env=EQUICORD_SOURCE_DIR={}",
        Path::new(&root).ancestors().nth(2).unwrap().display()
    );
}
