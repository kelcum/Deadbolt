# Architecture

How Equicord for Discord Phoenix is put together, for someone about to change it. Paths without a crate in front are under `crates/equicord-loader/src/`.

## The problem

Discord Phoenix is Discord's native desktop client. The UI, the state and the networking are Rust, compiled ahead of time into one binary, and the UI is drawn with GPUI. There is no web app and no JavaScript bundle, so nothing can be patched as source the way Equicord does it for the normal Discord app.

So Equicord here does four things:

1. Get a library into the Phoenix process.
2. Find the functions it needs in the machine code.
3. Hook or patch them.
4. Offer plugins and a settings UI on top of that.

Addresses move with every Phoenix build. Nothing in the loader is a fixed address. Everything is found again at every start.

## The pieces

| Path | What it is |
|---|---|
| `crates/equicord-loader` | The mod. A `cdylib` named `equicord` (`equicord.dll`, `libequicord.so`, `libequicord.dylib`) that runs inside the Discord process. |
| `crates/equicord-inject` | The launcher and installer. Starts Phoenix with the library, or installs it on Windows. |
| `crates/discord-types` | Discord's own types and values (ids, enums, routes, gateway names), named after Phoenix's. It depends on nothing in the workspace, so the loader, the tools and the tests can all use it. |
| `plugins/` | The built-in plugins in TypeScript, and `bundle.ts`, which bundles them into `dist/plugins`. `plugins/shared/` holds helpers for the built-in plugins. It has no `index.ts` of its own (`bundle.ts` only takes `plugins/<name>/index.ts`) and is bundled into each plugin that imports it. `plugins/shared/discord/` is the one home for Discord's values and payload types, and fills in the gateway and REST typings of `equicord.d.ts`. |
| `tools/equicord-devkit` | A workbench for finding things in a Phoenix binary, as a GUI and as an MCP server. Its own workspace. |
| `tools/equicord-images` | Fetches the newest Phoenix image of each platform and runs the locator tests against them. Its own workspace. |
| `scripts/` | Platform helpers and notes. |

The two tools are separate workspaces on purpose. Their GUI, download and TLS dependencies must not end up in the library that is loaded into Discord.

## Getting into the process

`crates/equicord-inject/src/main.rs` has one way in per platform.

- **Windows.** Without arguments it starts `Discord.exe` suspended, queues a `LoadLibraryW` of `equicord.dll` on the main thread with `QueueUserAPC` and resumes it. With `--install` it copies the loader next to `Discord.exe` as `version.dll` and sets one bit in the load flags of `Discord.exe`, without which Windows would not load a `version.dll` from the app folder. The old value is kept in `equicord-loadcfg.bak` and `--uninstall` puts it back. All three take the path of an install outside the usual folders. `--install` also asks whether to apply the Equicord name and icon, no by default, and a yes can swap in another name and image, kept in `equicord-branding.txt` and `equicord-branding.ico`. `--name` and `--icon` (or `--image`) answer those questions up front. The original resources are kept in `equicord-branding.bak`, and the loader only brands the window and taskbar when that file is there. `proxy.rs` makes the loader a working `version.dll`: it exports every function of the real one and forwards each call to System32. A named mutex per process keeps a second copy of the loader idle.
- **Linux.** `LD_PRELOAD`. The library's constructor attaches only when the executable is named `discord-phoenix` or `DiscordDevelopment`, or is the `runtime_executable` of the `discord-packaging.json` next to it, so helper processes and everything else that inherits the variable are left alone. `scripts/check-linux-loader.sh` checks the names. `--name` and `--icon` write a desktop entry for the app id Phoenix uses, `com.discord.libdiscord`, and a launch without them puts back the entry that was there.
- **macOS.** The shipped app uses the hardened runtime, which ignores `DYLD_INSERT_LIBRARIES`. The injector copies the app to `~/Applications/Equicord Phoenix.app`, writes the variable into the copy's `Info.plist`, signs the copy ad hoc and starts it. `--name` and `--icon` name the copy and set its icon, and a launch without them makes the default copy again. Phoenix can start itself a second time with its allocator settings, so the constructor skips the first image and attaches in the one that stays.

Stable, PTB and Canary switched to Phoenix run from a `phoenix-<version>` folder, and an update goes into a new one that is named in `install-state/phoenix.toml`. `patches/repatch/` watches that file and patches the new folder the way the Equilotl installer does, before Phoenix restarts into it.

## What happens at attach

`lib.rs` holds the entry points (`DllMain` on Windows, a constructor elsewhere) and `on_attach`, which runs before Phoenix's own code does:

1. Read the host image (`utils/image.rs`) and restore the answers saved for this build from `cache/locate-<build>.bin`.
2. Open the access gate (`patches/gate.rs`), grant the app access experiments (`patches/app_access.rs`) and apply the patches that built-in plugins declare (`patches/declared.rs`). These have to be in place before Phoenix runs.
3. Install the hooks: gateway, REST, typing, notifications, messages, the event gate of NoTrack and the settings sidebar. Which of them run depends on the platform, see the `cfg` lines in `on_attach`.
4. On a background thread: write one status line per step to the log, run the hook self-test, start the plugin engine and the updater, prepare the GPUI controls, and save the located answers for the next start.

Every step returns a status line that says where it landed or why it was skipped. A step that cannot find its target turns that one feature off. It never guesses.

## Locating code

`utils/image.rs` is the reader for the loaded image (PE, ELF or Mach-O, x86-64 or arm64). Its queries are the anchors everything else is built from:

- `find`: where a string or byte sequence is.
- `lea_refs`, `call_refs`, `pointer_refs`: the code that loads an address, calls a function or stores a pointer to it.
- `column_refs`, `functions_at_column`: the code that refers to a panic `Location` with a given source file and column. Rust leaves these in release builds, and they name the function they came from.
- `function_start`, `function_bounds`, `calls_in`: the function around an address, and the calls inside it.

A locator combines these until exactly one candidate is left, and returns an error that names the anchor when there are none or several. `patches/typing.rs` is a short complete example, `components/gpui/locate.rs` the largest one. [AGENTS.md](../AGENTS.md#locating-phoenix-code-avoid-hex-patterns) says why hex patterns are the last resort.

The answers are kept per build, so the second start of the same build does not search again. `utils/arguments.rs` reads how many arguments a function takes, so a hook is refused when its detour would not forward all of them.

## Hooks and patches

- `utils/hook.rs`: trampoline hooks. `Hook::install` moves the first instructions of the target into a trampoline, fixes up what was relative, and writes a jump to the detour over the entry. x86-64 goes through iced-x86, arm64 through the small decoder in `utils/arm64.rs`. An entry it cannot move safely is refused.
- `utils/sys.rs`: the per-OS part. Finding the host image, allocating executable memory near the target, and `write_code`, the one function that writes into Phoenix's code.
- `patches/`: one file per hooked or patched Phoenix behavior. The usual shape is a `locate` step, an `install` that returns the status line, and a locator test.
- `patches/declared.rs`: the patches a plugin declares in its manifest. It keeps the original bytes of every site and puts them back when the plugin is turned off.

## Plugins

- TypeScript plugins live in `plugins/<name>/index.ts`. `plugins/bundle.ts` bundles each one into a single file in `dist/plugins`, with the manifest written as a comment header. `crates/equicord-loader/build.rs` embeds those files into the library.
- `bridge/` runs them in QuickJS on one thread of its own (`equicord-js`). `bridge/mod.rs` parses the headers and owns the task queue, `bridge/engine.rs` owns the runtime, with a memory limit, a stack limit and a time limit per task. `bridge/prelude.js` builds the `equicord` object a plugin sees, and `bridge/polyfills.js` adds the web APIs QuickJS lacks.
- `api/` is what that object reaches: gateway events (`gateway.rs`), Discord's REST API through Phoenix's own HTTP client (`rest.rs`), cached users (`users.rs`), toasts (`notifications.rs`) and the settings store (`settings_model.rs`).
- A hook that asks plugins before Phoenix goes on (`gatewayBefore`, `onBeforeMessageSend`) holds a Phoenix thread. It waits at most 100 ms, then the data goes through unchanged.
- `plugins/` (inside the loader) has the native plugins written in Rust (NoTrack, the devtools switch, the build expiry patch) and `natives.rs`, the registry of Rust functions a TypeScript plugin imports from `@utils/native`.
- Only a build with the `dev` feature reads plugins from disk. Any file in that folder runs as code inside Discord, so a normal build ignores it.

[plugins.md](plugins.md) is the guide for writing one.

## Settings UI

Phoenix draws with GPUI, so the settings pages are GPUI elements built by calling Phoenix's own constructors.

- `components/gpui/` finds those constructors and layouts in the image (`locate.rs`) and wraps them: divs, text, switches, buttons, modals, dropdowns (`mod.rs`, `modal.rs`, `widgets.rs`).
- `components/settings/mod.rs` adds the Equicord section to the settings sidebar. `components/settings/tabs/` has one file per page: Equicord, Plugins, Updater, Changelog, Cloud, Backup & Restore and Startup Timings. Icon Finder and Theme Library use plugin UI nodes. These tabs and Startup Timings appear while their plugins run.

## Files on disk

The loader keeps everything in one folder: `%LOCALAPPDATA%\Equicord` on Windows, `$XDG_DATA_HOME/equicord` or `~/.local/share/equicord` on Linux and macOS. `EQUICORD_HOME` overrides it, which is how the tests get a folder of their own.

| Path | What |
|---|---|
| `equicord.log` | One line per thing the loader did, with the process id and a timestamp |
| `settings/` | The settings store |
| `plugins-data/` | One JSON file per plugin, for `Storage` from `@api/Storage` |
| `cache/` | The located answers of the current Phoenix build |
| `plugins/` | Plugins loaded from disk, read by dev builds only |

## Tests

- Unit tests sit next to the code in a `tests` module. The engine tests in `bridge/tests.rs` run real plugins in a real QuickJS runtime.
- Locator tests load a real Phoenix binary from disk and compare what they find with the pins in `crates/equicord-loader/tests/pins/<platform>-<build>.txt`. `utils/pins.rs` reads and writes those files, and in a survey run prints what a build without a file holds. See [CONTRIBUTING.md](../CONTRIBUTING.md#locator-tests).
- `scripts/check-linux-loader.sh` starts stand-in executables through the injector and checks from the log that the loader attached only where it should.
