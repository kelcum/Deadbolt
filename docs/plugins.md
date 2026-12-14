# Writing a plugin

A plugin is a folder under `plugins/` with an `index.ts` that calls `definePlugin`. It is bundled at build time and embedded in the loader, so adding one means a pull request here.

Phoenix is a native client. There are no webpack modules, no React components and no Flux stores to reach into, so a plugin from Equicord for the normal Discord app cannot be copied over. A plugin here can do what the loader has hooks for, and nothing else. When the hook you need does not exist yet, it has to be built in Rust first.

## Rules

The [plugin rules](../CONTRIBUTING.md#plugin-rules) apply here too. The ones that are never up for discussion:

- No selfbots and no API abuse: no auto-replies, no message pruning, nothing that acts on Discord without the user doing it.
- No separate client that uses the account outside of Discord, and nothing that reads the token.
- Nothing that changes how Phoenix identifies itself to Discord's servers.
- No untrusted third-party services.
- Never log message content, tokens or auth headers.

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
    authors: [{ name: "thororen", id: "848339671629299742" }],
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
| Know when Phoenix notifies about a message, and open its channel | the `equicord:notification` event, `native.openChannel` | `plugins/autoJumpToMessage` |
| Change or drop a gateway event before Discord sees it | `gatewayBefore`, or `equicord.gateway.before` | `plugins/noTypingIndicators` |
| Rewrite or stop a message before it is sent or edited | `onBeforeMessageSend`, `onBeforeMessageEdit` | `plugins/writeUpperCase` |
| Read users, guilds, channels, members, roles, presences, voice states, recent messages and permissions | `equicord.stores` | |
| Send, edit, delete, react to or fetch messages on a user action | `equicord.messages` | |
| Show a message or an edit only in this client | `equicord.gateway.dispatch` | |
| Add badges, a name suffix or a block with buttons to a message, or show other text or another author name for it | `renderMessage` in the manifest, `equicord.messages.rerender` | |
| Add sections and badges to user profiles | `renderProfile` in the manifest, `equicord.profiles.rerender` | |
| Add badges to the badge row of user profiles | `userProfileBadges` in the manifest, or `equicord.badges.addProfileBadge` | `plugins/friendshipRanks` |
| Add icons and text after names in the member list and the DM list | `renderMemberListDecorator` in the manifest, or `equicord.memberListDecorators.addMemberListDecorator` | `plugins/platformIndicators` |
| Add text after channel names, rename or hide channels in the channel list | `renderChannel` in the manifest, `equicord.channelList.rerender` | |
| Call Discord's API as the client does | `equicord.RestAPI` | `plugins/relationshipNotifier` |
| Fetch an https URL without the token | `fetch` | `plugins/clearURLs` |
| Keep data between starts | `equicord.storage` | `plugins/relationshipNotifier` |
| Offer settings | `definePluginSettings` | `plugins/noTypingIndicators` |
| Show a modal with fields, buttons and a log | `equicord.modal.open` | |
| Add rows, checkboxes and submenus to right click menus | `equicord.ui.contextMenus.add` | `plugins/betterForwards` |
| Add slash commands, with replies only you see | `commands` in the manifest, or `equicord.commands.register` | |
| Read the chat input's text, replace it or insert at the cursor | `equicord.composer` | |
| Add icon buttons to the chat input bar | `chatBarButton` in the manifest, or `equicord.chatBar.add` | `plugins/silentMessageToggle` |
| Add icon buttons to the bar over a hovered message | `messagePopoverButton` in the manifest, or `equicord.messagePopover.add` | |
| Add buttons alongside GIF and Emoji in the composer | `equicord.ui.chatBox.add` | Windows x64 |
| Add icon buttons to the title bar, or to the channel header's toolbar with `location: "channeltoolbar"` | `headerBarButton` in the manifest, or `equicord.headerBar.add` | |
| Add icon buttons to the user area at the bottom of the channel list | `userAreaButton` in the manifest, or `equicord.userArea.add` | |
| Add items to the server list, or a badge to a guild's icon | `serverListItem` and `renderGuild` in the manifest, or `equicord.serverList.add` | |
| React to a shortcut or watch keys going down and up while Phoenix is focused | `equicord.keybinds.add`, `equicord.keybinds.onKey` | |
| Check whether shift or ctrl was held at the last key or click | `equicord.keybinds.modifiers` | |
| Show a notification, in the app or from the operating system, with a click handler | `equicord.notifications.show` | |
| Show a toast at the top of the window | `equicord.notifications.toast` | |
| Play a URL, a data URI or one of Discord's sounds, with pause, seek, speed and volume | `equicord.audio.createAudioPlayer`, `equicord.audio.playAudio` | `plugins/keyboardSounds` |
| Change or replace any sound before it plays, Discord's own too | `audioProcessor` in the manifest, or `equicord.audio.addAudioProcessor` | `plugins/customSounds` |
| Call into Rust | `equicord.native` | `plugins/silentTyping` |
| Patch Phoenix's code | `patches` in the manifest | `plugins/noAccountGate` |

Not all of it works everywhere yet. The engine, `equicord.stores`, keybinds and toasts run on Windows and Linux. The message hooks and so slash commands, context menus, chat bar, message popover, header bar, user area and server list additions, `renderMessage`, `renderProfile`, `renderChannel`, `equicord.actions`, `equicord.composer`, `RestAPI` and so `equicord.messages`, `fetch`, desktop notifications and the typing hook are Windows only for now.

Three things to keep in mind:

- The data of a gateway event is Discord's raw payload, not the shape the web client's stores use.
- A handler that runs before Phoenix goes on has to answer at once. A promise is ignored, and after 100 ms the data goes through unchanged.
- Each task of a plugin has a time limit. A plugin that keeps running into it is stopped.

## Client state

There are no Flux stores to read, so the loader keeps its own copy of the client state from the gateway events Phoenix gets, from READY on, with the guilds Phoenix had cached filled in from its cache database. `equicord.stores` reads it synchronously and answers in Discord's raw payload shape (`global_name`, `guild_id`, `permission_overwrites`), or `undefined` when it does not know.

- It only knows the members the gateway sent or Phoenix cached, not every member of a guild, and the last 50 messages per channel it saw, not the history Phoenix loads.
- `permissions` and `can` apply Discord's rules: roles, the channel's overwrites (a thread uses its parent's), administrator, owner and timeouts.
- `equicord.users.get` asks Phoenix's own user cache first on Windows, then this copy.

`equicord.messages.send`, `edit`, `delete`, `react`, `unreact` and `fetch` go through `RestAPI`. Call them only on something the user did.

`renderMessage(message, context)` is asked once for each message Phoenix shows, with the message from `equicord.stores` when it has it and otherwise its id, channel, author and text. What it answers shows from the next frame on, and is kept until the message changes or `equicord.messages.rerender(messageId)` asks again.

- `content` replaces the text Phoenix shows for the message, drawn with Phoenix's own markdown. Edits and copies still use the real text.
- `authorName` replaces the author's name in the header, which only the first message of a group has.
- A decoration with `position: "header"` is added after the author's name as plain text in the name's color. Every other decoration is drawn in a row under the message text, where it can have an icon, a color, a `tooltip` and an `onClick`. A decoration or button with `onClick` calls it when clicked.

`renderProfile(user, context)` is asked once for each user whose popout or full profile Phoenix shows, and `renderMember(user, context)` once for each user in a member list, with the user from `equicord.stores` when it has it. The answers show from the next frame on and are kept until `equicord.profiles.rerender(userId)` asks again.

- Sections and badges go under the popout's content and after the note of the full profile, not into Phoenix's own badge row.
- A member decoration is added to the name as text, in the member list and, with `type: "dm"`, in the DM list. The name color is not covered yet.

`renderChannel(channel, context)` is asked once for each text and voice channel of the channel list and each DM of the DM list, with the channel from `equicord.stores`. `name` replaces the name in the list only, decorations are added after it as text, and `hidden` removes a channel's row on this client. Text rows show an answer the next time Phoenix builds the list, such as when the guild is opened. `equicord.channelList.rerender(channelId)` asks again.

`renderGuild(guild)` works the same way for the guilds of the server list, with the guild from `equicord.stores`. Its answer is kept until `equicord.serverList.rerender` asks again, and a guild the state copy did not know yet is asked again a few seconds later.

`equicord.gateway.dispatch(event, data)` makes Phoenix take in an event as if the gateway had sent it, only in this client, like a bot message only you see or a local edit. Phoenix takes it in on its gateway thread with the next frame or within half a second, whichever comes first. Nothing is sent to Discord for it. Plugins and the state copy see it like any other event. Only message, reaction, typing and presence events are taken.

## Settings

`definePluginSettings` takes Equicord's definitions, with the same keys and defaults, so a plugin's stored settings carry over from Equicord and back through import and export. `displayName`, `placeholder`, `restartNeeded`, `onChange` and `isValid` work as there. `hidden` and `disabled` can be functions, asked again each time one of the plugin's settings changes. `isValid` is asked before a value the user entered is saved, and a string it returns is shown under the setting.

| `type` | Value | Shown as |
|---|---|---|
| `STRING`, `NUMBER`, `BOOLEAN`, `SELECT`, `SLIDER` | as in Equicord | a text input, a switch or buttons |
| `BIGINT` | a bigint, stored as a decimal string | a text input |
| `CUSTOM` | any JSON | nothing |
| `TEXTAREA`, or `STRING` with `multiline` | a string | a text input, one line for now |
| `COLOR` | `"#rrggbb"` or `""` | a swatch and a text input |
| `KEYBIND` | a combo like `"ctrl+shift+k"` or `""` | a text input |
| `LIST` | `string[]` | a text input per row, with Add and Remove |
| `KEYVALUE` | `[string, string][]` | two text inputs per row, with Add and Remove |
| `BUTTON` | none | a button with `label`, which calls `onClick` |
| `INFO` | none | the `description`, in `color` when given |

Changes inside a stored object or array, like `settings.store.words.push("x")`, are saved.

`equicord.Settings`, `PlainSettings`, `SettingsStore` and the `migratePlugin...` functions are Equicord's `@api/Settings`. A key that is not in the definitions is stored too, as with `withPrivateSettings`. `equicord.settingsSync` is `@api/SettingsSync`: backups as text or files, and the cloud.

Phoenix has no React, so `COMPONENT` does not exist. Most components in Equicord plugins are one of these:

| The component | Use |
|---|---|
| A button that clears, resets or opens something | `BUTTON` |
| An editor for a list of words, ids or rules | `LIST`, or `KEYVALUE` for pairs like find and replace |
| A color picker | `COLOR` |
| A keybind recorder | `KEYBIND` |
| A note or a warning | `INFO` |
| A text area | `TEXTAREA` |
| Data the component kept with `setValue` | `CUSTOM`, edited from a `BUTTON` that opens `equicord.modal.open` |
| A whole custom page | a `BUTTON` that opens `equicord.modal.open` |

## Modals

`equicord.modal.open({ title, size, body, buttons, onClose })` shows Phoenix's modal with the plugin's parts and returns `{ close(), update(options) }`. Parts are `string`, `textarea`, `color`, `keybind`, `list` and `keyvalue` fields with `value` and `onChange`, `button` and `info` as in settings, and `log`, lines of text in a box that scrolls back to the last line whenever the lines change. Buttons go under the body and close the modal after their `onClick` unless it returns `false`. `update` merges new options in and draws the modal again, which is how a log grows. `size` is `small`, `medium` or `large` (the default), Discord's 400, 480 and 680 wide modals.

Only one plugin modal shows at a time. Opening one closes the one before, and its `onClose` runs. Modals are Windows only for now.

## Profile badges

The API is Equicord's: `userProfileBadges: [badge]` in the manifest, or `equicord.badges.addProfileBadge(badge)` and `removeProfileBadge(badge)` with the same object. A badge has an `id`, `iconSrc` and `description` (the tooltip), and may have a `link` to open on click, `onClick(badge, { userId, guildId })`, `onContextMenu` for a right click, and `position` (`BadgePosition.START` or `END`).

`shouldShow({ userId, guildId })` and `getBadges({ userId, guildId })` are asked on the JS thread when a profile shows, at most once a second for each profile, and their answer shows from the next frame on. Answer at once, a promise is ignored. The row shows donor badges first, then GlobalBadges, the `START` badges with the last added first and the contributor badges, then Phoenix's own and the `END` badges after them. On Phoenix 2.0.101558 and newer they are all in Phoenix's badge grid, with Phoenix's badge tooltip showing `largeIconSrc` (or `iconSrc`), `description` and `infoLabel`. Older builds show ours in a row above Phoenix's. `component` and `props` have no meaning here. `name`, `detail`, `obtainedAt` and `rarity` are kept but not shown.

## Member list decorators

The API is Equicord's: `renderMemberListDecorator(props)` in the manifest, or `equicord.memberListDecorators.addMemberListDecorator(identifier, render, onlyIn)` and `removeMemberListDecorator(identifier)`. `onlyIn` is `"guilds"` or `"dms"`. `props` has the `type` of the list (`"guild"` or `"dm"`), the `user`, the `channel` in the DM list and `isOwner` in a member list, as raw payloads, and `guildId`.

There is no JSX here. `render` returns a decoration, an array of them or nothing. A decoration is `{ icon, text, color, background, size, tooltip, onClick }` with at least an `icon` (one of Phoenix's icon paths or an https URL) or a `text`.

`render` runs on the JS thread when a row shows, at most once a second for each row, and its answer shows right after. Answer at once, a promise is ignored. Call `refresh(userId)` when something other than the row itself changed what it would return.

## Context menus

`equicord.ui.contextMenus.add(navId, row)` returns a function that removes the row, and `update(navId, id, patch)`, `remove(navId, id)` and `list(navId)` work on it later. `navId` names the menu: `message`, `user-context`, `channel-context` (threads too), `channel-category-context`, `gdm-context`, `guild-context`, `image-context` and the others `classify_menu` returns in `plugin_api/context_menu.rs`.

A row is `{ id, label, onClick(event) }`, and `event` has the `messageId`, `channelId`, `guildId` and `userId` the menu was opened on, where known. A boolean `checked` makes it a checkbox, with `radio: true` a radio row. A click does not change `checked`, call `update` for that. `danger` draws the row red, `icon` is one of Phoenix's icon paths, `after` and `before` place it next to the row with that label, and `requires` (`"guild"`, `"message"` and so on, see `equicord.d.ts`) hides it where that is missing.

`children` makes a submenu, with `{ type: "separator" }` for a line. `onClick` works one submenu deep. Radio rows show the same check mark as checkboxes. The server menu may show a row with `children` as a plain row.

## Slash commands

The API is Vencord's: `commands: [{ name, description, options, inputType, predicate, execute(args, ctx) }]`, with `findOption`, `sendBotMessage`, `generateId` and the option types on `equicord.commands`. Commands show in Phoenix's command picker with their options, all as text. A message that starts with `/name` is cancelled before it is sent and the command runs with the options parsed from the text: `/name 3 some text` or `/name count:3 text:"some text"`. Words fill the required options first, and a string option with only optional ones after it takes the rest of the text. Content that `execute` returns is sent in place of the command, unless `inputType` is `BUILT_IN`. An error is shown as a bot message. `sendBotMessage` and the removal of the cancelled message go through `equicord.gateway.dispatch`, so they show within half a second.

A command with a `usage` string reads its own text instead: `execute(ctx)` gets `rawArgs` and `args`, and returns `{ content }`, `{ reply }` or `{ cancel }`. It shows in the picker with one `args` option.

## Audio

`equicord.audio` is Equicord's AudioPlayer API. `audio` is a name from `defaultAudioNames()` such as `"message1"`, an https or localhost URL, or a base64 data URI. Files on disk and blob URLs are not played. Volume goes from 0 to 100 and speed from 0.0625 to 16. Each plugin can hold 64 players, and they all stop with the plugin.

A processor gets `{ audio, type, volume, speed }` and changes it in place. The processors of all plugins run in turn for each sound a plugin loads and for each sound Phoenix plays. For Phoenix's sounds they have the same 100 ms as other handlers that run before Phoenix goes on, and Phoenix's volume already includes the user's sound volume. A Discord sound name at speed 1 plays through Phoenix, anything else through the player of the operating system.

The player is Media Foundation on Windows (Ogg needs the Web Media Extensions), AVFoundation on macOS and GStreamer with its good plugins on Linux.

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
