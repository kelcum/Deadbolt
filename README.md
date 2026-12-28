# Deadbolt for Discord Phoenix

Deadbolt for Phoenix, Discord's native desktop client. It is a fork of [Equicord for Phoenix](https://github.com/Equicord/Equicord-2) with Deadbolt's badges and look. Deadbolt for the classic Discord app is on the [main branch](https://github.com/kelcum/Deadbolt).

**[Website](https://xan.gripe/deadbolt/) · [Discord](https://discord.gg/x4n)**

> :exclamation: **This is not production ready.** A Discord update can break a feature until it is fixed.

## Platforms

| Platform | State |
| --- | --- |
| Windows | The furthest along. Every feature is built here first. |
| Linux | Plugins, gateway events and the settings pages work. Message hooks, REST, toasts, the typing hook and devtools are not ported yet. |
| macOS | The loader attaches. Plugins and the settings pages are not ported yet. |

## Installing on Windows

1. Close Discord completely, including the tray icon.
2. Download `equicord.dll` and `equicord-inject.exe` from the [Phoenix release](https://github.com/kelcum/Deadbolt/releases/tag/phoenix-latest) into the same folder.
3. Open PowerShell in that folder and run:

```shell
.\equicord-inject.exe --install
```

To pick a different Discord, add its folder at the end. `--uninstall` puts Discord back. Setup asks if you want the Deadbolt name and icon. New Deadbolt builds show up under **Settings > Updater**.

The files are not signed, so Windows can warn about them. If Windows Defender blocks one, leave it blocked and tell us on [Discord](https://discord.gg/x4n).

## Building Deadbolt

### Dependencies

[Git](https://git-scm.com/download), [Rust](https://rustup.rs), [just](https://just.systems), [Node.JS](https://nodejs.org) 22.18 or newer and [pnpm](https://pnpm.io) are required.

Clone Deadbolt:

```shell
git clone -b phoenix https://github.com/kelcum/Deadbolt Deadbolt-Phoenix
cd Deadbolt-Phoenix
```

Install dependencies:

```shell
just setup
```

Build Deadbolt:

```shell
just build
```

### Optional Rushc build

Run `just build-native` for a debug build or `just build-native-release` for an optimized build. Windows also needs `clang`, `lld-link` and `llvm-dlltool`.

When the repository includes `rushc.json`, the first build downloads the matching release archive, checks its SHA-256 hash and extracts it under `target/rushc-tools`. To pin a version, review the release's `rushc.json` and commit it at the repository root. Without a pin the recipes use `rushc` from PATH. Set `RUSHC` to a local compiler path to override either choice.

For a local build, run `cargo build --release --locked` in the Rushc checkout and add its `target/release` directory to the front of your PATH. Then run these commands from the Equicord checkout.

```shell
rustup component add rust-src
just build-native
```

These experimental builds bundle the plugins and write the loader and injector to `target/rushc-native` or its `release` subdirectory. Rushc archives include Cargo and the Rust standard library sources. The launch and install recipes still use the release build from `just build`.

### Running

Windows

```shell
just inject
```

Close Discord Phoenix first. `just uninject` removes it, and `just launch` starts Phoenix with Deadbolt loaded once.

All three take the folder of a Phoenix install that is somewhere else.

```shell
just inject C:\path\to\discord-phoenix
```

Linux

```shell
just launch /path/to/discord-phoenix
```

Or start Phoenix with `LD_PRELOAD=/path/to/libequicord.so`.

MacOS

```shell
just launch "/path/to/Discord Phoenix.app"
```

It copies Phoenix to `~/Applications/Deadbolt Phoenix.app`, signs the copy and starts it with Deadbolt loaded.

To use your own name and icon, add `--name` and `--icon` (or `--image`). PNG, JPEG, WebP, GIF and ICO files work.

```shell
target\release\equicord-inject.exe --install --name "My Chat" --icon C:\path\to\icon.png
just launch --name "My Chat" --icon /path/to/icon.png /path/to/discord-phoenix
```

On Windows, `just inject` also takes them, but a name or path with spaces only works with the command above. On Linux and macOS, launching without them goes back to the default.

The log is in `~/.local/share/equicord/equicord.log` on Linux and macOS.

## Contributing

Start with [CONTRIBUTING.md](CONTRIBUTING.md). Run `just` to list the build, lint and test recipes.

## Disclaimer

Discord is a trademark of Discord Inc. and is mentioned solely for descriptive purposes. Mention of Discord does not imply any affiliation with or endorsement by Discord Inc.

<details>
<summary>Using Equicord violates Discord's terms of service</summary>

Client modifications are against Discord’s Terms of Service.

Discord can warn, limit or disable accounts for it. If losing your account would be a disaster for you, don't use a client mod.

Additionally, make sure not to post screenshots with Equicord in a server where you might get banned for it.

</details>

## License

Deadbolt is free software under the GNU General Public License, version 3 or any later version. The full text is in [LICENSE](LICENSE).
