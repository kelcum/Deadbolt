# [<img src="https://equicord.org/assets/favicon.png" width="40" align="left" alt="Equicord">](https://github.com/Equicord/Equicord-2) Equicord

[![Equicord](https://img.shields.io/badge/Equicord-grey?style=flat)](https://github.com/Equicord/Equicord-2)
[![Tests](https://github.com/Equicord/Equicord-2/actions/workflows/test.yml/badge.svg?branch=dev)](https://github.com/Equicord/Equicord-2/actions/workflows/test.yml)
[![Discord](https://img.shields.io/discord/1173279886065029291.svg?color=768AD4&label=Discord&logo=discord&logoColor=white)](https://equicord.org/discord)

Equicord for Discord Phoenix, Discord's native desktop client.

You can join our [Discord server](https://equicord.org/discord) for commits, changes, chatting, or even support.

> :exclamation: **This is not production ready.** There are no releases yet, and a Discord update can break a feature until it is fixed.

## Platforms

| Platform | State |
| --- | --- |
| Windows | The furthest along. Every feature is built here first. |
| Linux | Plugins, gateway events and the settings pages work. Message hooks, REST, toasts, the typing hook and devtools are not ported yet. |
| macOS | The loader attaches. Plugins and the settings pages are not ported yet. |

## Installing Equicord Devbuild

### Dependencies

[Git](https://git-scm.com/download), [Rust](https://rustup.rs), [just](https://just.systems), [Node.JS](https://nodejs.org) 22.18 or newer and [pnpm](https://pnpm.io) are required.

Clone Equicord:

```shell
git clone https://github.com/Equicord/Equicord-2
cd Equicord-2
```

Install dependencies:

```shell
just setup
```

Build Equicord:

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

Close Discord Phoenix first. `just uninject` removes it, and `just launch` starts Phoenix with Equicord loaded once.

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

It copies Phoenix to `~/Applications/Equicord Phoenix.app`, signs the copy and starts it with Equicord loaded.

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

However, Discord is pretty indifferent about them and there are no known cases of users getting banned for using client mods! So you should generally be fine if you don’t use plugins that implement abusive behaviour. But no worries, all inbuilt plugins are safe to use!

Regardless, if your account is essential to you and getting disabled would be a disaster for you, you should probably not use any client mods (not exclusive to Equicord), just to be safe.

Additionally, make sure not to post screenshots with Equicord in a server where you might get banned for it.

</details>

## License

Equicord is free software under the GNU General Public License, version 3 or any later version. The full text is in [LICENSE](LICENSE).
