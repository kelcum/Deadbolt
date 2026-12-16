# QuickCSS element ids

Phoenix has no DOM and no web class names, so selectors like `[class*="chatContent"]` or `.theme-dark #app-mount` match nothing. QuickCSS and themes reach Phoenix's own elements by the id Phoenix gives them:

```css
#chat-pane {
    background: linear-gradient(rgba(0, 0, 0, .5), rgba(0, 0, 0, .5)), url("https://i.imgur.com/XVA729b.jpeg");
}
#home { content: url("https://i.imgur.com/Ka5QNSy.png"); }
#rail-nav > * { opacity: .8; }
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
