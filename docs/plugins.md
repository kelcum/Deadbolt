# Writing a plugin

A plugin is a folder under `plugins/` with an `index.ts` that calls `definePlugin`. It is bundled at build time and embedded in the loader, so adding one means a pull request here.

Phoenix is a native client. There are no webpack modules, no React components and no Flux stores to reach into, so a plugin from Equicord for the normal Discord app cannot be copied over. A plugin here can do what the loader has hooks for, and nothing else. When the hook you need does not exist yet, it has to be built in Rust first.

## Rules

Equicord's [plugin rules](https://github.com/Equicord/Equicord/blob/main/CONTRIBUTING.md#plugin-rules) apply here as far as they make sense for a native client. The ones that are never up for discussion:

- No selfbots and no API abuse: no auto-replies, no message pruning, nothing that acts on Discord without the user doing it.
- No separate client that uses the account outside of Discord, and nothing that reads the token.
- Nothing that changes how Phoenix identifies itself to Discord's servers.
- No untrusted third-party services.

Before you write one, open a plugin request and say you want to build it.

## A minimal plugin

`plugins/quietServers/index.ts`:

```ts
const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    servers: {
        type: OptionType.BOOLEAN,
        description: "Hide typing in servers.",
        default: true,
    },
});

definePlugin({
    name: "QuietServers",
    description: "Hide when people in servers are typing.",
    authors: [{ name: "prism", id: "390884143749136386" }],
    tags: ["Chat"],
    settings,
    gatewayBefore: {
        TYPING_START(data: { guild_id?: string; }) {
            if (data.guild_id && settings.store.servers) return false;
        },
    },
});
```

- `name` is letters and digits only. `description` and `authors` are required. The bundler stops when one of them is wrong.
- An author's `id` is their Discord user id. Put your own.
- The description is shown to users: capital first, period at the end.
- A plugin is off until the user turns it on, unless it sets `enabledByDefault`.

## What a plugin can use

[`crates/equicord-loader/equicord.d.ts`](../crates/equicord-loader/equicord.d.ts) is the reference. It types everything below, with the limits of each call in its comments.

| You want to | Use | A plugin that does it |
|---|---|---|
| React to a gateway event after Discord handled it | `gateway` in the manifest, or `equicord.gateway.on` | `plugins/messageNotifier` |
| Change or drop a gateway event before Discord sees it | `gatewayBefore`, or `equicord.gateway.before` | `plugins/noTypingIndicators` |
| Rewrite or stop a message before it is sent or edited | `onBeforeMessageSend`, `onBeforeMessageEdit` | `plugins/writeUpperCase` |
| Call Discord's API as the client does | `equicord.RestAPI` | `plugins/relationshipNotifier` |
| Fetch an https URL without the token | `fetch` | `plugins/clearURLs` |
| Keep data between starts | `equicord.storage` | `plugins/relationshipNotifier` |
| Offer settings | `definePluginSettings` | `plugins/noTypingIndicators` |
| Call into Rust | `equicord.native` | `plugins/silentTyping` |
| Patch Phoenix's code | `patches` in the manifest | `plugins/noAccountGate` |

Not all of it works everywhere yet. The engine runs on Windows and Linux. The message hooks, `RestAPI`, `fetch`, toasts and the typing hook are Windows only for now.

Three things to keep in mind:

- The data of a gateway event is Discord's raw payload, not the shape the web client's stores use.
- A handler that runs before Phoenix goes on has to answer at once. A promise is ignored, and after 100 ms the data goes through unchanged.
- Each task of a plugin has a time limit. A plugin that keeps running into it is stopped.

## Native functions

When a plugin needs something only Rust can do, the Rust side registers a function and the plugin calls it through `equicord.native`:

1. Write the hook or patch in the loader, with its locator test. See [architecture.md](architecture.md#hooks-and-patches).
2. Register the function with `plugins::natives::register` once the hook is in place, the way `patches/typing.rs` registers `setSilentTyping`.
3. Add it to `Equicord.Natives` in `equicord.d.ts` as an optional member.
4. In the plugin, check that it is there before calling it. It is missing on a build where the hook could not be installed.

## Declared patches

A manifest can carry byte patches. They are read at build time and applied by Rust before Phoenix runs, so they cannot be computed at run time. The loader puts the original bytes back when the plugin is turned off.

- `{ find, skip: "load" }` keeps Phoenix from reaching the function that uses the string `find`. `plugins/noAccountGate` is one line of this.
- `{ find, match, replace }` writes `replace` over the bytes that `match` finds, with one pattern per platform. Always give a `find` string, so a match only counts in or next to the function that uses it. A pattern needs four fixed bytes in a row and has to match exactly once.

A string anchor survives a Phoenix update far more often than a byte pattern. Use `skip` where it does the job.

## Build and try it

```sh
pnpm --dir plugins run check
pnpm --dir plugins run bundle
cargo build --release
```

Then start Phoenix as the [README](../README.md#running) says and turn the plugin on in Settings, Equicord, Plugins. What the plugin logs and every error it throws is in `equicord.log`.

A loader built with the `dev` feature also reads `.js` files from the `plugins` folder of the Equicord folder and reloads one when it changes, which saves the rebuild while you work on the TypeScript:

```sh
cargo build --release -p equicord-loader --features dev
```

Copy your bundle from `dist/plugins` into that folder. A file there replaces the built-in plugin of the same name. [architecture.md](architecture.md#files-on-disk) says where the Equicord folder is.

## Before the pull request

- `pnpm --dir plugins run check` passes, and so do the other [checks](../CONTRIBUTING.md#checks).
- The plugin was tried in a running Phoenix. Say on which platform.
- New Rust behind it follows [style.md](style.md) and comes with its locator test.
- The title is `feat(plugins): ...`, see [CONTRIBUTING.md](../CONTRIBUTING.md#pull-requests).
