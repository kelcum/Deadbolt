# Contributing

Equicord for Discord Phoenix is a native library that runs inside Discord's process. A mistake here does not throw in a console, it crashes someone's Discord. Most of the rules below come from that.

Where things are written down:

- [docs/architecture.md](docs/architecture.md): how the loader is put together.
- [docs/style.md](docs/style.md): the rules for Rust and TypeScript code.
- [docs/plugins.md](docs/plugins.md): how to write a plugin, and which plugins are not accepted.
- [AGENTS.md](AGENTS.md): how Phoenix code is located, the locator tests, and how not to kill normal Discord. Written for coding agents, true for people too.

## Before you start

- A bug fix or a small improvement needs no ceremony. Open the pull request.
- For anything bigger, open a feature request first and say you want to build it. For a plugin, open a plugin request. That saves you the work if the idea does not fit.
- Questions go to the [Discord server](https://equicord.org/discord), not to an issue.
- A security problem goes through [SECURITY.md](SECURITY.md), never through an issue or a pull request.

## Setup

You need:

- [Rust](https://rustup.rs) stable, with rustfmt and clippy.
- A C compiler, because the plugin engine (QuickJS) is built from C. That is the MSVC build tools on Windows, gcc or clang on Linux and the Xcode command line tools on macOS.
- [Node.js](https://nodejs.org) 22.18 or newer and [pnpm](https://pnpm.io). Node runs `plugins/bundle.ts` directly, which older versions cannot.

```sh
git clone https://github.com/Equicord/Equicord-2
cd Equicord-2
git switch dev
pnpm --dir plugins install --frozen-lockfile
pnpm --dir plugins run bundle
cargo build --release
```

The loader build embeds the bundled plugins from `dist/plugins` and stops when that folder is missing. Bundle before the first `cargo build`, `cargo clippy` or `cargo test`, and again after you change a plugin.

The [README](README.md#running) says how to start Phoenix with what you built.

## Checks

```sh
cargo fmt --all --check
pnpm --dir plugins run check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

These four are the gate. CI runs them on Windows, Linux and macOS for every pull request. With [just](https://just.systems) installed, `just test` runs all four and `just` lists the other recipes.

- Run them before every commit, not only before the pull request. Every commit has to pass on its own.
- If you could not run one, say so in the pull request. Never say a check passed when it did not.
- The tools under `tools/` are separate workspaces that the commands above do not reach. When you change one, run `cargo fmt --check`, `cargo clippy` and `cargo test` inside its folder.
- When you add or update a dependency of the loader or the injector, run `cargo deny check` (it needs [cargo-deny](https://github.com/EmbarkStudios/cargo-deny)). [deny.toml](deny.toml) lists the licenses that are allowed next to GPL-3.0-or-later.

## Locator tests

Addresses move with every Phoenix build, so the loader finds everything it touches at run time, from strings and other anchors. The locator tests run those searches against real Phoenix binaries.

- They read the binaries named by `EQUICORD_TEST_PE`, `EQUICORD_TEST_ELF` and `EQUICORD_TEST_MACHO`. A test whose variable is unset returns early and counts as passed, so a green run without the variables has tested nothing.
- [AGENTS.md](AGENTS.md#offline-locator-tests) has the command and says where each binary comes from. [tools/equicord-images](tools/equicord-images/README.md) fetches the newest image of all three platforms and runs the tests against them in one go.
- What the locators find on one build is pinned in `crates/equicord-loader/tests/pins/`. After a Discord update, run the tests with `EQUICORD_UPDATE_PINS=1`, read the diff of the pin file and commit it with the fix.

The rules:

- A change that locates Phoenix code comes with a locator test in the same module.
- Before a pull request that touches a locator, a hook, a layout or an image query, run the tests with all three variables set in the same run.
- Leave another platform's pins alone unless you have its image.
- The update server's address is not in this repository and stays out of it. Never put it in a commit, a test, a comment or pull request text.

## Platforms

Equicord has to work on Windows, Linux and macOS. The [README](README.md#status) says how far each one is.

- Think a change through on all three before you write it: the `cfg` it builds under, the ABI and registers it reads, the image format it queries (PE, ELF, Mach-O), and whether its anchor exists in each build.
- A locator, hook, layout or query that platforms share changes for all of them at once. Never tune one to the image you happen to have.
- Where a platform cannot take the change yet, the code refuses there with a named line in the log. It does not run the wrong path.
- A change to hooking, memory or image reading is tested on a real machine. A cross `cargo check` is not a test.
- Say in the pull request where you ran it, like `tested live on windows only`. What you did not run counts as not verified.
- Normal Discord and Phoenix can run side by side under the same process name. [AGENTS.md](AGENTS.md#never-kill-normal-discord) says how to stop one without the other.

## Commits

- Lowercase, imperative, short. Describe the change, not how it was made: `add a justfile and document it in the readme`.
- No scope prefix, no trailing period, plain ASCII, no em dash, no semicolon.
- One concern per commit, and the checks pass at every commit.
- No build output, no `dist/`, no logs.
- Co-Authored-By trailers are for people. Do not add a tool or a bot as an author, and no "generated with" line.

## Pull requests

Branch from `dev` and open the pull request against `dev`. One concern per pull request.

The title becomes the commit on `dev`, so it follows one form: `type(area): summary`. Lowercase, imperative, no trailing period, like `fix(hook): refuse frame pointer changes the argument count cannot follow`. Pick one type and the one area the change is really about, not every folder it touches. A pull request that needs two areas is usually two pull requests. A `docs` or `ci` change with no area of its own leaves the area out, like `docs: add build and run instructions to the readme`.

| Type | For |
|---|---|
| `feat` | Something new a user or a plugin author can use |
| `fix` | Wrong behavior made right |
| `port` | An existing feature brought to another OS or architecture |
| `update` | Anchors, offsets or pins redone for a new Phoenix build |
| `perf` | Faster or lighter, same behavior |
| `refactor` | Same behavior, different shape |
| `test` | Tests only |
| `docs` | Docs and notes only |
| `chore` | Tooling, dependencies, formatting, repository upkeep |

| Area | Covers |
|---|---|
| `hook` | Trampolines and code writes (`utils/hook.rs`, `utils/sys.rs`, `utils/arm64.rs`) |
| `locate` | The image reader and anchor queries (`utils/image.rs`, `components/gpui/locate.rs`) |
| `patching` | Hooked or byte-patched Phoenix behavior (`patches/`), with the patches plugins declare |
| `api` | What plugins call (`api/`: gateway, rest, users, the settings model) |
| `engine` | The QuickJS bridge that runs the TypeScript plugins (`bridge/`) |
| `ui` | The settings UI (`components/`) |
| `plugins` | The plugins themselves, TypeScript under `plugins/` and native under `crates/equicord-loader/src/plugins/` |
| `inject` | The launcher and installer (`crates/equicord-inject`) |
| `devkit` | `tools/equicord-devkit` |
| `windows`, `linux`, `macos` | Work that is about one platform |
| `build` | The justfile, the bundler, `build.rs`, toolchain files, `tools/equicord-images` |
| `ci` | GitHub workflows |

The description is empty by default. The title says it. Add one only when a reviewer needs something the diff cannot show: a pull request that has to land first, a setup step, where it was run.

- Write it all lowercase, in one to three short sentences, the way you would tell a friend: `needs #26 first. fixes text inputs, rest and the settings menu on the new windows build. tested live on windows only.`
- Leave out test counts, image versions, a summary of the diff and how the work was done.
- No headings, no lists, no bold, no closing line.
- A pull request that changes performance carries one table and nothing else: what was measured, old, new, with the unit, and one line under it on how the numbers were taken. No table, no performance claim.

## Using AI tools

[AGENTS.md](AGENTS.md) holds what a coding agent has to know here, and every rule in this file applies to its output too. You answer for what you send, whoever typed it. Issues, pull request text and review replies read like a person wrote them: plain, short, no filler. No tool is added as a co-author.

## Conduct and license

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).

Equicord is free software under GPL-3.0-or-later, see [LICENSE](LICENSE). What you contribute is released under the same license.
