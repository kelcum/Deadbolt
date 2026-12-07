# [<img src="https://equicord.org/assets/favicon.png" width="40" align="left" alt="Equicord">](https://github.com/Equicord/Equicord)&nbsp;Equicord

Equicord but for Discord's Phoenix Client

# THIS IS NOT PRODUCTION READY AT ALL

You can join our [Discord server](https://equicord.org/discord) for commits, changes, chatting, or even support.

## What it is

Discord Phoenix is Discord's native desktop client, written in Rust. It has no web app to patch, so this is not a port of the Equicord you know but a native mod with the same plugin ideas:

- `equicord-loader` is a library loaded into the Discord process. It finds Phoenix's code by stable anchors such as strings, then hooks or patches it.
- `equicord-inject` starts Discord Phoenix with that library, or installs it.
- Plugins are written in TypeScript, bundled at build time and run inside the loader.

## Status

There are no releases yet. You build it yourself, and a Discord update can break a feature until its anchors are found again.

| Platform | State |
|---|---|
| Windows | The furthest along. Every feature is built here first. |
| Linux | The plugin engine, gateway events and the settings pages are ported. The message hooks, REST, toasts, the typing hook and devtools are not yet. |
| macOS | The loader attaches and opens the access gate. Plugins and the settings pages are not ported yet. |

The locator tests run against the Windows x64, Linux x64 and macOS arm64 builds of Phoenix.

## Building

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) and [pnpm](https://pnpm.io).

```sh
cd plugins
pnpm install
pnpm run bundle
cd ..
cargo build --release
```

The plugins have to be bundled before the Rust build, which embeds them. The output in `target/release` is `equicord-inject` and the loader: `equicord.dll` on Windows, `libequicord.so` on Linux, `libequicord.dylib` on macOS.

## Running

Keep the loader next to `equicord-inject`.

- Windows: `equicord-inject --install` installs Equicord into Discord Phoenix, `--uninstall` removes it. Close Phoenix first. Running it with no arguments starts Phoenix with Equicord loaded once.
- Linux: `equicord-inject /path/to/discord-phoenix`, or start Phoenix with `LD_PRELOAD=/path/to/libequicord.so`.
- macOS: `equicord-inject`, or `equicord-inject "/path/to/Discord Phoenix.app"`. It copies Phoenix to `~/Applications/Equicord Phoenix.app`, signs the copy and starts it with Equicord loaded.

The log is in `~/.local/share/equicord/equicord.log` on Linux and macOS.

## Development

Needs [Rust](https://rustup.rs) (stable), [just](https://just.systems), and [Node](https://nodejs.org) 22.18 or newer with [pnpm](https://pnpm.io) for the plugins. Run `just` to list the recipes.

| Command | What it does |
|---|---|
| `just setup` | Install the plugin toolchain (once, and after `plugins/pnpm-lock.yaml` changes) |
| `just bundle` | Bundle the plugins into `dist/plugins` |
| `just build` | Bundle the plugins, then build the injector and the loader in release mode |
| `just launch` | Build, then start Discord Phoenix once with the loader (Linux: pass the Discord binary. macOS: pass nothing, or the `.app`) |
| `just dev` | Same as `launch`, with a debug build |
| `just inject` | Build, then install the loader into Discord Phoenix (Windows) |
| `just uninject` | Remove the installed loader (Windows) |
| `just lint` / `just lint-fix` | Run clippy |
| `just fmt` / `just fmt-check` | Run rustfmt |
| `just check-plugins` | Type-check the plugins |
| `just test` | Format check, plugin type-check, clippy and `cargo test` |
| `just devkit <Discord binary>` | Run `tools/equicord-devkit` |

## Disclaimer

Discord is a trademark of Discord Inc. and is mentioned solely for descriptive purposes. Mention of Discord does not imply any affiliation with or endorsement by Discord Inc.

<details>
<summary>Using Equicord violates Discord's terms of service</summary>

Client modifications are against Discord’s Terms of Service.

However, Discord is pretty indifferent about them and there are no known cases of users getting banned for using client mods! So you should generally be fine if you don’t use plugins that implement abusive behaviour. But no worries, all inbuilt plugins are safe to use!

Regardless, if your account is essential to you and getting disabled would be a disaster for you, you should probably not use any client mods (not exclusive to Equicord), just to be safe.

Additionally, make sure not to post screenshots with Equicord in a server where you might get banned for it.

</details>

## Repository layout

| Path | What is in it |
|---|---|
| `crates/equicord-loader` | The mod itself, the library that runs inside Discord |
| `crates/equicord-inject` | The launcher and installer |
| `plugins/` | The built-in plugins and their bundler |
| `tools/equicord-devkit` | A workbench for finding things in a Phoenix binary |
| `tools/equicord-images` | Fetches the newest Phoenix images and runs the locator tests against them |
| `scripts/` | Platform helpers and notes |
| `docs/` | Architecture, code style and the plugin guide |

## Contributing

Start with [CONTRIBUTING.md](CONTRIBUTING.md). It covers the setup, the checks, and the rules for commits and pull requests.

- [docs/architecture.md](docs/architecture.md): how the loader gets into Phoenix and what its parts do.
- [docs/style.md](docs/style.md): the rules for Rust and TypeScript code.
- [docs/plugins.md](docs/plugins.md): how to write a plugin.
- [AGENTS.md](AGENTS.md): how Phoenix code is located and how the locator tests run.
- [SECURITY.md](SECURITY.md): how to report a vulnerability.

## License

Equicord is free software under the GNU General Public License, version 3 or any later version. The full text is in [LICENSE](LICENSE).
