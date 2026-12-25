# Task runner: https://just.systems
# `just` lists the recipes.

set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

# List the recipes
default:
    @just --list --unsorted

# Install the plugin toolchain (run once, and after plugins/pnpm-lock.yaml changes)
setup:
    pnpm --dir plugins install --frozen-lockfile

# Bundle the plugins into dist/plugins (the loader build embeds them)
bundle:
    pnpm --dir plugins run bundle

# Type-check the plugins
check-plugins:
    pnpm --dir plugins run check

# Bundle the plugins, then build the injector and the loader in release mode
build: bundle
    cargo build --release

# Bundle the plugins, then build the injector and the loader in debug mode
build-dev: bundle
    cargo build

[doc('Build the injector and loader with Rushc (experimental)')]
build-native: bundle
    node scripts/rushc.mjs

[doc('Build the optimized native targets with Rushc (experimental)')]
build-native-release: bundle
    node scripts/rushc.mjs --release

[doc('Build the loader with the Stardust plugin engine (experimental)')]
build-stardust: bundle
    node scripts/stardust.mjs build --release

# Start Discord Phoenix once with the loader from the last release build (Linux: pass the Discord binary. macOS: pass nothing, or the .app)
[unix]
[positional-arguments]
launch *args:
    target/release/equicord-inject "$@"

# Start Discord Phoenix once with the loader from the last release build. Pass a folder for an install elsewhere
[windows]
launch *args:
    target\release\equicord-inject.exe {{ args }}

# Build, then launch
[unix]
[positional-arguments]
build-launch *args: build
    target/release/equicord-inject "$@"

# Build, then launch
[windows]
build-launch *args: build
    target\release\equicord-inject.exe {{ args }}

# Same as build-launch, with a debug build
[unix]
[positional-arguments]
dev *args: build-dev
    cargo run -p equicord-inject -- "$@"

# Same as build-launch, with a debug build
[windows]
dev *args: build-dev
    cargo run -p equicord-inject -- {{ args }}

# Install the loader from the last release build into Discord Phoenix (Windows)
[windows]
inject *args:
    {{ if path_exists(justfile_directory() / "target/release/equicord-inject.exe") == "true" { "" } else { error("No release build. Run just build-inject") } }}target\release\equicord-inject.exe --install {{ args }}

# Build, then inject (Windows)
[windows]
build-inject *args: build
    target\release\equicord-inject.exe --install {{ args }}

# Remove the installed loader (Windows)
[windows]
uninject *args:
    cargo run --release -p equicord-inject -- --uninstall {{ args }}

# Run equicord-devkit, a separate workspace. Pass the Discord binary
[unix]
[positional-arguments]
devkit binary:
    cargo run --release --manifest-path tools/equicord-devkit/Cargo.toml -- "$1"

# Run equicord-devkit, a separate workspace. Pass the Discord binary
[windows]
devkit binary:
    cargo run --release --manifest-path tools/equicord-devkit/Cargo.toml -- "{{ binary }}"

# Run clippy
lint: bundle
    cargo clippy --workspace --all-targets -- -D warnings

# Run clippy and apply its fixes
lint-fix: bundle
    cargo clippy --workspace --all-targets --fix --allow-dirty --allow-staged

# Format the code
fmt:
    cargo fmt --all

# Check the formatting
fmt-check:
    cargo fmt --all --check

# Format check, plugin type-check, clippy and cargo test
test: fmt-check check-plugins lint
    cargo test --workspace
