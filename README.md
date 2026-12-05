# [<img src="https://equicord.org/assets/favicon.png" width="40" align="left" alt="Equicord">](https://github.com/Equicord/Equicord)&nbsp;Equicord

Equicord but for Discord's Phoenix Client

# THIS IS NOT PRODUCTION READY AT ALL

You can join our [Discord server](https://equicord.org/discord) for commits, changes, chatting, or even support.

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

## Disclaimer

Discord is a trademark of Discord Inc. and is mentioned solely for descriptive purposes. Mention of Discord does not imply any affiliation with or endorsement by Discord Inc.

<details>
<summary>Using Equicord violates Discord's terms of service</summary>

Client modifications are against Discord’s Terms of Service.

However, Discord is pretty indifferent about them and there are no known cases of users getting banned for using client mods! So you should generally be fine if you don’t use plugins that implement abusive behaviour. But no worries, all inbuilt plugins are safe to use!

Regardless, if your account is essential to you and getting disabled would be a disaster for you, you should probably not use any client mods (not exclusive to Equicord), just to be safe.

Additionally, make sure not to post screenshots with Equicord in a server where you might get banned for it.

</details>
