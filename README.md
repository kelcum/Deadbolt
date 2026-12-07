# [<img src="https://equicord.org/assets/favicon.png" width="40" align="left" alt="Equicord">](https://github.com/Equicord/Equicord) Equicord

[![Equicord](https://img.shields.io/badge/Equicord-grey?style=flat)](https://github.com/Equicord/Equicord)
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

[Git](https://git-scm.com/download), [Rust](https://rustup.rs), [Node.JS](https://nodejs.org) 22.18 or newer and [pnpm](https://pnpm.io) are required. [just](https://just.systems) is optional.

Clone Equicord:

```shell
git clone https://github.com/Equicord/Equicord-2
cd Equicord-2
```

Install dependencies and build Equicord:

```shell
pnpm --dir plugins install --frozen-lockfile
pnpm --dir plugins run bundle
cargo build --release
```

The plugins have to be bundled first, the Rust build embeds them. Or run `just build`.

### Running

Keep the loader next to `equicord-inject` in `target/release`.

Windows

```shell
equicord-inject --install
```

Close Discord Phoenix first. `--uninstall` removes it, and no arguments starts Phoenix with Equicord loaded once.

Linux

```shell
equicord-inject /path/to/discord-phoenix
```

Or start Phoenix with `LD_PRELOAD=/path/to/libequicord.so`.

MacOS

```shell
equicord-inject "/path/to/Discord Phoenix.app"
```

It copies Phoenix to `~/Applications/Equicord Phoenix.app`, signs the copy and starts it with Equicord loaded.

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
