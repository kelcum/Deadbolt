# Agent notes

## Locating Phoenix code: avoid hex patterns

Don't rely on hex byte signatures when anything else works. Find targets through string literals, panic `Location`s, `lea_refs`, the call graph and `.rdata` vtable slots. Don't use hex instruction patterns (prologues like `55 41 57 ... 48 C7 85 .. FE FF FF FF`) when another way exists. Hex is only for the last step, reading an offset or immediate out of one instruction, or when nothing else reaches the target. `components/gpui/locate.rs` shows the style.

Patterns tie a locator to one compiler output and one ISA, need a copy per platform and break on rebuilds. String and call-graph anchors hold across builds and across Windows, Linux and macOS.

## Offline locator tests

The locator tests load real Phoenix binaries from disk and skip when the env vars are unset.

- `EQUICORD_TEST_PE`: the Windows `Discord.exe` from `%LOCALAPPDATA%\DiscordPhoenix\app\`
- `EQUICORD_TEST_ELF`: `discord-phoenix` extracted from the Linux AppImage (7-Zip can open it)

```sh
EQUICORD_TEST_PE=<PE> EQUICORD_TEST_ELF=<ELF> cargo test -q -p equicord-loader -- --test-threads=1
```

The expected addresses are for one specific build. After a Discord update, point the vars at the new binaries and update the expected values. A broken locator fails by name.

`tools/equicord-images` fetches the newest Windows, Linux and macOS images and runs these tests against all three in one go, see its README.

## Never kill normal Discord

Normal Discord and Phoenix both run as `Discord.exe`. `taskkill //IM Discord.exe` closes normal Discord too. Kill only by path:

- Phoenix: `%LOCALAPPDATA%\DiscordPhoenix\app\Discord.exe`
- Normal: `%LOCALAPPDATA%\Discord\app-*\Discord.exe`

Phoenix loads `target/release/equicord.dll` as `version.dll`.

## Linux

Run Phoenix from the AppImage with `LD_PRELOAD=libequicord.so`. The Linux constructor only attaches when the exe is named `discord-phoenix`. The log is `~/.local/share/equicord/equicord.log`.

Test Linux and macOS changes on a real machine, not only with a cross `cargo check`.

## Plugins

Run `pnpm install` and `pnpm run bundle` in `plugins/` before the Rust build. RE notes are in `docs/re/`.
