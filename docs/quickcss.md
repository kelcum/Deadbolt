# QuickCSS element ids

Phoenix has no DOM and no web class names, so selectors like `[class*="chatContent"]` or `.theme-dark #app-mount` match nothing. QuickCSS and themes reach Phoenix's own elements by the id Phoenix gives them:

```css
:root {
    --background-primary: #1e1e2e;
    --background-secondary: #181825;
    --background-tertiary: #11111b;
    --background-floating: #313244;
    --border-subtle: #45475a;

    --brand-500: #cba6f7;
    --header-primary: #ffffff;
    --text-normal: #cdd6f4;
    --text-muted: #a6adc8;

    --font-primary: "Poppins";
    --font-code: "JetBrains Mono";

    --background-image: url("https://i.imgur.com/haXMPNr.png");
}
```

Ids combine with `>`, descendant selectors, `:hover`, `:focus-within`, `:is`, `:not` and `:where`. An id that repeats, like `#guild` or `#dm-item`, matches every one of them.

Supported properties: `opacity`, `color`, `background` and `background-color`, `border-color`, `border-width`, `border-radius`, `padding`, `gap`, sizes, `inset`, `position`, `display`, `flex`, `flex-wrap`, `align-items`, `justify-content`, `overflow`, `font-size`, `font-weight`, `transform`, `transition`, `pointer-events`, `z-index` and `grid-template-rows` and `-columns`.

Pictures need an `https://` URL and work on Windows only for now:

- `background-image: url(...)`, or `background` with a `url(...)` in it, draws behind the element.
- `content: url(...)` replaces what the element shows.
- `background-size` or `object-fit` takes `cover` or `contain`.
- A `linear-gradient` with one colour all the way through tints the picture.

Ids come from Phoenix and can change with a Phoenix update.

## Window

| Id | What |
| --- | --- |
| `root` | The whole window |
| `workspace` | Everything below the window frame |
| `app-body` | Everything below the title bar |
| `app-title` | The title bar |
| `title-bar` | The title in the title bar |
| `nav-back`, `nav-forward` | Back and forward buttons |
| `inbox` | Inbox button |
| `window-controls` | Minimize, maximize and close |
| `win-minimize`, `win-maximize`, `win-close` | Each window button |

## Server list

| Id | What |
| --- | --- |
| `rail-nav` | The whole server list |
| `rail` | The scrolling list inside it |
| `home` | Home button |
| `guild` | Each server |
| `guild-badge` | A server's unread or mention badge |
| `folder` | Each server folder |
| `rail-add` | Add a Server |
| `rail-discover` | Discover |

## Channel list and DMs

| Id | What |
| --- | --- |
| `sidebar-nav` | The whole column, channel list and user area |
| `channel-list` | A server's channel list |
| `channels` | The scrolling list inside the column |
| `channel-sidebar-resize` | The column's resize handle |
| `dm-header` | Find or start a conversation |
| `dm-list-box` | The DM list |
| `dm-friends-row`, `dm-nitro-row`, `dm-shop-row`, `dm-quests` | The rows above the DMs |
| `dm-item` | Each DM |
| `dm-avatar`, `dm-status`, `dm-name`, `dm-subtitle` | Parts of a DM row |

## User area

| Id | What |
| --- | --- |
| `user-panels-host` | Everything at the bottom of the column |
| `user-panels` | The panels above and including the account row |
| `account-row` | Your avatar, name and buttons |
| `user-panel-avatar` | Your avatar |
| `mute-button`, `deafen-button`, `settings` | The account buttons |

## Chat

| Id | What |
| --- | --- |
| `channel-header` | The bar above the chat |
| `chat-pane` | The chat |
| `side-panel-members` | The member list |

## Friends

| Id | What |
| --- | --- |
| `friends-main` | The Friends page |
| `friends-tab-panel` | The list under the tabs |
| `friends-list` | The friends themselves |
| `friend` | Each friend |
| `friend-avatar`, `friend-name` | Parts of a friend row |
| `friends-active-now` | Active Now |

## Example: Midnight

A port of the floating panels from [Midnight](https://github.com/refact0r/midnight-discord) by refact0r (MIT). `gap` does nothing between the panels, so the outer element's padding makes the space and the element inside it carries the outline.

```css
:root {
    --background-primary: hsl(220, 15%, 10%);
    --background-secondary: hsl(220, 15%, 10%);
    --background-tertiary: hsl(220, 15%, 10%);
    --background-floating: hsl(220, 15%, 13%);
    --border-subtle: hsl(220, 15%, 16%);

    --brand-500: #46aec5;
    --header-primary: hsl(220, 45%, 95%);
    --text-normal: hsl(220, 20%, 60%);
    --text-muted: hsl(220, 15%, 40%);

    --font-primary: "Figtree";

    --gap: 12px;
    --radius: 12px;
    --border: hsl(220, 15%, 20%);
    --border-hover: hsl(220, 15%, 30%);
}

#workspace { padding: 0 var(--gap) var(--gap); }
#rail-nav { padding-right: 1px; padding-bottom: 42px;}
#sidebar-nav { padding-right: var(--gap); padding-bottom: 76px; }
#rail { padding-top: 8px; }

#rail, #channels, #user-panels-host, #friends-main, #chat-pane {
    border-width: 1px;
    border-color: var(--border);
    border-radius: var(--radius);
    transition: border-color .2s ease;
}

#rail:hover, #channels:hover, #user-panels-host:hover, #friends-main:hover, #chat-pane:hover {
    border-color: var(--border-hover);
}

```
