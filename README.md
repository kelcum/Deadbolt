<div align="center">

<img src="./.github/assets/banner.png" width="100%" alt="Deadbolt">

[![Tests](https://img.shields.io/github/actions/workflow/status/kelcum/Deadbolt/test.yml?branch=main&style=for-the-badge&label=tests&labelColor=171A21&color=b6c0cb)](https://github.com/kelcum/Deadbolt/actions/workflows/test.yml)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-b6c0cb?style=for-the-badge&labelColor=171A21)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-b6c0cb?style=for-the-badge&labelColor=171A21)](#installing)
[![Plugins](https://img.shields.io/badge/plugins-300%2B%20%2B%20162%20originals-b6c0cb?style=for-the-badge&labelColor=171A21)](#plugins)

**The Discord mod that survives Discord updates.**

Discord's updater quietly wipes client mods. Deadbolt notices, puts itself back, and tells you when it did. Install it once and forget about it.

Built on [Equicord](https://github.com/Equicord/Equicord) (itself a fork of [Vencord](https://github.com/Vendicated/Vencord)), with extra quality-of-life plugins on top.

**[Website](https://xan.gripe/deadbolt/) · [Install](#installing) · [Plugins](#plugins) · [Badges](#badges) · [Contributors](#contributors) · [Discord](https://discord.gg/x4n)**

</div>

## Highlights

What sets this fork apart from vanilla Equicord:

- **Survives Discord updates** — Discord's updater resets client mods, the icon, splash and shortcuts. Deadbolt puts it all back on its own: on Windows the [one-click installer](#windows) checks every time you sign in, and [`scripts/reapply-branding.ps1`](scripts/reapply-branding.ps1) does it on demand.
- **DeadboltDoctor** — `/deadbolt` (or the toolbox, or the plugin's settings) shows whether every installed Discord version still has Deadbolt, whether the build and background tasks are healthy, and fixes it in one click: re-inject, repair everything, update now. If Discord installs an update without Deadbolt in it, a banner offers to fix it before your next restart.
- **Backup and restore** — DeadboltDoctor saves your settings, QuickCSS, themes and your own plugins to one file and restores them later. It also keeps a daily automatic backup whenever something changed (the last 7 by default), listed in `/deadbolt` with one click restore. Before restoring it shows exactly what will change, and if your plugins from the backup don't build, nothing is touched.
- **Crash safe mode** — if Discord fails to start twice in a row, Deadbolt starts with only its core plugins, tells you which plugin it suspects, and lets you go back to normal in one click.
- **Breakage alerts, opt-in** — turn on Breakage alerts in DeadboltDoctor and, when a Discord update breaks plugins, Deadbolt reports which ones so a fix can start right away. Only plugin names and Discord's build number are sent, and your own plugins are never included. Off by default.
- **A boot splash that's actually Deadbolt's** — replaces Discord's own connecting screen with an animated chrome crest and Deadbolt-branded quotes, instead of just retexting Discord's default one.
- **Animated profile badges** — a continuously rotating chrome shine on the Creator badge, a chrome wrench and violet nut for Contributors and a chrome puzzle piece for Plugin Creators, each with a rich hover card instead of a plain tooltip. See [Badges](#badges).
- **Design your own badge** — the badge designer in Deadbolt's settings (or [on the web](https://xan.gripe/deadbolt/badge/)) has a live preview, takes images and animated GIFs up to 5 MB, and can design a matching pair of badges in one request. Approved badges show up for everyone within about five minutes, no update needed.
- **`/addplugin` and `/myplugins`** — add, edit, switch, share and remove your own plugins from inside Discord itself. Deadbolt saves the code, rebuilds, and offers to reload. No editor, no terminal. See [Adding your own plugins](#adding-your-own-plugins).
- **QuickFind** — press Ctrl+Shift+F in any chat, DMs included, to search every message Discord has loaded there instantly and offline, step through matches with Enter, and load older history when you need it.
- **What's new, once** — after an update Deadbolt shows a short list of what changed, one time. Turn it off with the WhatsNew plugin or reopen it with `/whatsnew`.
- **VSCodeActivity** — shows the real file/workspace you're editing in VS Code instead of Discord's generic "Playing Visual Studio Code", with an optional spoof mode that fakes a coding session (and can hide real game activity) on demand.
- **A real macOS install, not a broken one** — macOS injects through Discord's external `discord_desktop_core` module instead of modifying the signed `app.asar`, so Discord's Apple code signature stays intact. See [macOS](#macos).
- **A default look out of the box** — new installs start with a black, grayscale QuickCSS theme that also tidies away Nitro/gift, stickers, emoji, Discover and a few other buttons. See [Default look](#default-look).

## Plugins

Deadbolt ships the full Equicord library of 300+ plugins ([browse them](https://equicord.org/plugins)) plus **192 plugins of its own**. Harmless helpers like QuickFind, ScamLinkGuard and TokenGuard start switched on, and everything that changes how Discord behaves waits for you to turn it on in the Plugins tab.

<details>
<summary><b>Chat and messages</b> · 27</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **AltTextShow** | Image and video alt text shown under the message. | k3 |
| **AutoCodeblock** | Pasted code gets wrapped in a code block with its language picked. | k3 |
| **BetterFormatting** | Format text as Discord Markdown and copy it without sending. | Zot |
| **CharInspector** | Every character in a message with its code point, hidden ones flagged. | k3 |
| **ChatExport** | Save a chat's messages as a text, HTML or JSON file. | k3 |
| **ChatScreenshot** | Turn selected messages into an image, with optional masking. | Zot |
| **CollapseLongMessages** | Folds walls of text down to a few lines with a Show more button. | k3 |
| **ConfirmMassMention** | Asks before an @everyone or @here goes out. | k3 |
| **CopyMessageRange** | Shift click two messages to copy everything between them as a transcript. | k3 |
| **DoubleSendGuard** | Catches the same message sent twice by accident. | k3 |
| **DraftHistory** | Brings back draft text lost to a stray clear or select all. | k3 |
| **DraftIndicator** | A pencil next to channels and DMs with an unsent draft. | k3 |
| **EnterToNewline** | Enter starts a new line and Ctrl+Enter sends, per kind of chat. | k3 |
| **FancyTextDecode** | A plain version under messages in fancy Unicode or zalgo text. | k3 |
| **FocusConversation** | Fades everyone out except you and the people you're talking with. | k3 |
| **ForgotAttachment** | Stops a message that mentions a file when nothing is attached. | k3 |
| **FormattingToolbar** | A visual toolbar that formats selected text in your draft. | Zot |
| **HighlightWords** | Colors words and names you pick wherever they show up in chat. | k3 |
| **IssueLinker** | #123 becomes a GitHub issue link when you send it, with a repo per channel or server. | k3 |
| **LateNightWarning** | Asks before you DM someone whose local time is the middle of the night. | k3 |
| **MentionRecentFirst** | People who spoke recently come first in @ suggestions. | k3 |
| **MessageTemplates** | Save reusable messages and copy them on demand. | Zot |
| **MessageTimestamps** | Timestamps on grouped messages without hovering. | Zot |
| **NotesInChat** | A note icon next to names you wrote a Discord note about. | k3 |
| **ReplyChainView** | Read the whole conversation a reply belongs to in one window. | k3 |
| **ReplyHighlight** | Hover a message to highlight what it replies to and its replies. | k3 |
| **ReplyWithQuote** | Select part of a message and press Q to reply quoting just that part. | k3 |
| **SearchSelection** | Select text in a message and search the channel for it. | k3 |
| **SentHistory** | Alt+Up and Alt+Down cycle through what you sent in this chat. | k3 |
| **ShoutGuard** | Asks before an all caps message or a pile of exclamation marks goes out. | k3 |
| **SilentAtNight** | DMs go out as @silent when it's night for the other person. | k3 |
| **SmartPaste** | Paste as plain text, a quote, a code block or a spoiler. | k3 |
| **StickyReply** | Keeps replying to the same message with every send until you stop it. | k3 |
| **TemplatePicker** | Save and insert the messages you send often. | Zot |
| **TimestampToCalendar** | Right click a message with a Discord timestamp to save it as a calendar file. | k3 |
| **TimeTextConvert** | Times like 5pm EST get your local time shown under the message. | k3 |
| **UserFilter** | Show only one person's messages in the open channel. | k3 |

</details>

<details>
<summary><b>Navigation and search</b> · 17</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **BackForward** | Mouse side buttons or Alt+Left and Alt+Right go back and forward through channels. | k3 |
| **ChannelHistory** | A list of the channels you visited this session. | Zot |
| **ChannelLastActive** | Right click a channel to see when it was last active and jump there. | k3 |
| **CollapseAllCategories** | Adds Expand All Categories to the category menu. | k3 |
| **FavoriteHotkeys** | Ctrl+Shift+1 to 9 open channels and DMs you choose. | k3 |
| **JumpToDate** | Open any chat at the messages from any day. | k3 |
| **NextMention** | Alt+M jumps to your next unread mention anywhere. | k3 |
| **PinsSearch** | A search box in the pinned messages popout. | k3 |
| **QuickFind** | Ctrl+Shift+F searches every loaded message in a chat, instantly and offline. | k3 |
| **QuietDMCollapse** | Folds DMs that have been quiet for a while. | k3 |
| **RecentChannels** | Ctrl+Tab flips through the channels and DMs you visited last. | k3 |
| **ReopenClosed** | Ctrl+Shift+T reopens the DM you closed last. | k3 |
| **ReturnFromJump** | After jumping to a reply, search result or pin, one click takes you back. | k3 |
| **SavedSearches** | Run your favorite searches from a top bar button. | k3 |
| **SearchUserHere** | Right click someone to list what they sent in this channel, server or DM. | k3 |
| **SessionRestore** | Save your current channel and reopen it later on request. | Zot |
| **SharedMedia** | Every image, video, file and link shared in a chat, in one place. | k3 |
| **SplitChat** | Open a saved or recent conversation beside the main chat. | Zot |
| **StartupChannel** | Opens a channel of your choice every time Discord starts. | k3 |
| **UnreadChannelsOnly** | Hide every channel in a server that has nothing new. | k3 |
| **UnreadServersOnly** | Hide every server without unread messages, from the server right click menu. | k3 |
| **UnreadThreads** | Every joined thread with unread messages, in one list. | k3 |
| **WorkspaceProfiles** | Save named sets of channels and reopen them together. | Zot |

</details>

<details>
<summary><b>Notifications and focus</b> · 16</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **EventsCalendar** | Scheduled events from all your servers on one calendar. | k3 |
| **FocusTimer** | A timer for studying, working or taking a break. | Zot |
| **GoLiveAlerts** | A notification when friends start streaming. | k3 |
| **MessageReminders** | Reminders for messages and tasks. | Zot |
| **NotificationControl** | Local rules for which notifications reach you. | Zot |
| **NotificationDigest** | Busy channels' notifications bundled into one summary every few minutes. | k3 |
| **NotificationHistory** | A bell that lists your DMs and mentions, even on Do Not Disturb. | k3 |
| **NotificationOverview** | Every server's notification level and mutes in one list, with unmute buttons. | k3 |
| **NotificationSoundsPlus** | Extra chimes for the people, channels and servers you pick. | Zot |
| **OnlineAlerts** | Tells you when people you pick come online or start a game. | k3 |
| **PrivateNotifications** | Desktop notifications show who wrote, never what they wrote. | k3 |
| **QuietHours** | Silences notifications on a schedule, except for people you pick. | k3 |
| **ReactionAlerts** | A notification when someone reacts to your recent messages. | k3 |
| **SilentFolder** | Mute whole server folders and clear their unread badges. | Zot |
| **SoundPerSource** | A different notification sound per person, channel or server. | k3 |
| **TypingAlert** | A notification when people you pick start typing to you. | k3 |
| **UnansweredDMs** | Lists the DMs still waiting on your reply, oldest first. | k3 |
| **UnreadInbox** | Your unread channels in one list, priority channels first. | Zot |
| **WhileYouWereAway** | A summary of the mentions, DMs and replies you got while away. | k3 |

</details>

<details>
<summary><b>Privacy and safety</b> · 10</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **AppLock** | A lock button in the top bar. | Zot |
| **BetterNSFWTag** | A clear age-restricted indicator in the channel toolbar. | Zot |
| **LinkInspector** | Inspect a link without opening it. | Zot |
| **LinkUnmask** | Shows where masked links really go, under the message. | k3 |
| **NewAccountWarning** | Tags messages from recently created accounts. | k3 |
| **PanicHide** | A hotkey that hides Discord behind a blank screen. | k3 |
| **PasteSecretCheck** | Warns when you paste a key, token, card number or IBAN. | k3 |
| **PrivacyMode** | Hides message bodies and attachments in the main chat. | Zot |
| **SafeFileWarning** | Warns when an attachment is a program, script or disguised file. | k3 |
| **ScamLinkGuard** | Warns about links that imitate Discord, Steam and other big sites. | k3 |
| **ScreenshareBlur** | Blurs chats you pick while you share your screen. | k3 |
| **StripImageMetadata** | Removes location and camera info from images before they upload. | k3 |
| **TextRedactor** | Copy text with sensitive strings masked. | Zot |
| **TokenGuard** | Holds back a message that contains your token, a key or a password. | k3 |
| **WrongChannelGuard** | Holds back a message that looks meant for the chat you just left. | k3 |

</details>

<details>
<summary><b>Voice, media and uploads</b> · 24</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **AltTextReminder** | Reminds you to add alt text before sending images and videos. | k3 |
| **AttachmentInfo** | Resolution, size and type under images and videos. | k3 |
| **AttachmentOrganizer** | Bookmark attachments and search them by filename. | Zot |
| **BetterMicQuality** | Raw voice and control over echo cancellation. | m0pu |
| **DownloadManager** | Save attachments with a native dialog and progress. | Zot |
| **FileExplorer** | Browse and filter a message's attachments. | Zot |
| **ImageAutoCompress** | Shrinks images over your upload limit so they still send. | k3 |
| **InputModePerChannel** | Push to talk or voice activity per voice channel or server. | k3 |
| **JoinMuted** | Mutes or deafens you whenever you join a voice channel. | k3 |
| **LyricsPresence** | Puts the current song's lyrics in your status. | k3 |
| **MediaPlayerPlus** | Audio and video playback with remembered position, speed and looping. | Zot |
| **MediaShelf** | Keep files you send often and attach them on demand. | Zot |
| **MutedSpeakingAlert** | Tells you when you start talking while muted. | k3 |
| **PasteCrop** | Crop or blur part of a pasted screenshot before it uploads. | k3 |
| **PDFPreview** | Open PDF attachments in a separate viewer. | Zot |
| **SoundboardHotkeys** | Ctrl+Alt+1 to Ctrl+Alt+9 play your favorite soundboard sounds. | k3 |
| **SpeakerHistory** | Who spoke most recently in your call. | k3 |
| **TextFilePreview** | A full preview for text attachments. | Zot |
| **UploadEditor** | Crop, draw, rotate, redact and compress images before upload. | Zot |
| **UploadQueue** | Reorder, rename and remove pending attachments. | Zot |
| **VoiceChatAutoOpen** | Opens a voice channel's text chat as soon as you join it. | k3 |
| **VoiceHistory** | Voice channels you were in recently, with a Join button. | k3 |
| **VoiceMixer** | Every person's volume and mute in one panel. | Zot |
| **VoicePresets** | Save and restore named device and audio setups. | Zot |
| **VSCodeActivity** | Shows the real file you're editing in VS Code. | k3 |

</details>

<details>
<summary><b>Servers and people</b> · 20</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **AuditLogSearch** | A search box for the server audit log. | k3 |
| **BadgeShare** | Share your custom badges with /sharebadge and see who has them. | k3 |
| **BadgesInChat** | Profile badges next to names in chat. | k3 |
| **BetterFriendList** | Search and filter friends by name and status. | Zot |
| **Birthdays** | Friends' birthdays saved on your device, with a reminder and a cake in chat. | k3 |
| **ChannelDetails** | Right click a channel for its ID, creation date and topic. | Zot |
| **FriendSchedule** | When your friends are usually online, on their profile. | k3 |
| **LastSeen** | When a friend was last online, on their profile. | k3 |
| **LocalAliases** | Private, searchable nicknames for servers, channels and people. | Zot |
| **LocalCustomization** | Manage your aliases and show them beside names. | Zot |
| **ModContextCard** | Right click a member for account age, join date, roles and warning signs. | k3 |
| **ModNotes** | Private notes about members, kept per server. | k3 |
| **ModQuickActions** | Time out, kick or ban from one right click menu. | k3 |
| **NameHistoryInChat** | A clock next to names in chat when someone had other names before. | k3 |
| **NewJoinerHighlight** | Tags messages from members who joined recently. | k3 |
| **NotesSearch** | Every note you've written on people in one searchable list. | k3 |
| **OnlineFriendCount** | How many friends are online right now. | Zot |
| **PermissionDiff** | Right click a channel to see which permissions differ from its category. | k3 |
| **ProfileHistory** | The usernames, names and avatars people had before. | k3 |
| **QuietDMs** | Open a DM without leaving your current channel. | Zot |
| **RaidWatch** | Warns you when a burst of people joins a server you moderate. | k3 |
| **RoleExplorer** | Browse a server's roles and their members. | Zot |
| **ServerCounter** | How many servers you're in. | Zot |
| **ServerDetails** | A compact summary of the current server. | Zot |
| **WhoIsThis** | When and where you first saw someone, on their profile. | k3 |
| **WorldClock** | The local time of every friend with a time zone set. | k3 |

</details>

<details>
<summary><b>Notes and productivity</b> · 8</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **ClipboardHistory** | Paste an older copy from the message box's right click menu. | k3 |
| **DataPackageViewer** | Stats from your Discord data package, read on your own computer. | k3 |
| **LinkHistory** | A searchable list of links you opened, with a jump back to the message. | k3 |
| **PersonalChecklist** | A local checklist for your account. | Zot |
| **PersonalPins** | Private message bookmarks in named folders. | Zot |
| **QuickNotes** | A local notebook with named entries. | Zot |
| **ScreenTime** | How long you spend in Discord each day and where, with an optional break reminder. | k3 |
| **ZotWorkspace** | Notes, tasks, templates, bookmarks and reminders in one place. | Zot |

</details>

<details>
<summary><b>Look and shortcuts</b> · 8</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **AlwaysOnTop** | Keeps the Discord window above other windows, with Ctrl+Alt+T to switch. | k3 |
| **BetterAnimations** | Smooth animations for dialogs and menus. | Zot |
| **ContrastNames** | Makes hard to read role colored names readable. | k3 |
| **EmojiStats** | Your most used emojis in messages and reactions. | k3 |
| **KeybindEditor** | Rebind Discord's shortcuts and give Deadbolt actions keys of their own. | k3 |
| **PerformanceMode** | Cuts blur, shadows and animations on slower PCs. | Zot |
| **ReactionHistory** | Reactions you added recently, with jump links. | k3 |
| **ReactionKeybinds** | Alt+1 to Alt+9 react to the latest message with your favorite emojis. | k3 |
| **ReducedMotionPlus** | Keeps avatars, banners and server icons still. | k3 |
| **ThemeDesigner** | Design a theme palette visually. | Zot |

</details>

<details>
<summary><b>Plugin and client tools</b> · 14</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **ClientImport** | Brings your plugins and themes over from another client mod. | k3 |
| **ConnectionMonitor** | Your network status and recent connection events. | Zot |
| **DeadboltDoctor** | Checks every Discord install, repairs it, backs up and restores your setup. | k3 |
| **PerformanceDashboard** | Memory use, plugin counts and responsiveness. | Zot |
| **PluginCompatibility** | Check plugin dependencies and restart needs. | Zot |
| **PluginHealth** | Patch failures and missing dependencies, with a copyable report. | Zot |
| **PluginInventory** | Search your installed plugins and what's on. | Zot |
| **PluginProfiles** | Save and switch between sets of enabled plugins. | Zot |
| **QuickRestart** | Restart Discord from a top bar button. | Zot |
| **SafeMode** | Start in safe mode and turn off suspected plugins. | Zot |
| **StorageManager** | See cache usage and clear the temporary cache. | Zot |
| **UpdateRollback** | Keep one previous build and roll back to it. | Zot |
| **UserPluginUploader** | /addplugin and /myplugins manage your own plugins inside Discord. | k3 |
| **WhatsNew** | A short list of what changed, once after each update. | k3 |

</details>

<details>
<summary><b>Slash commands</b> · 14</summary>

| Plugin | What it does | By |
| --- | --- | --- |
| **CaseConvert** | /case converts text between upper, lower, title, camel, snake and more. | k3 |
| **CoinFlip** | /coinflip flips a coin. | k3 |
| **DiceRoll** | /roll rolls dice. | k3 |
| **EightBall** | /8ball answers a yes or no question. | k3 |
| **JsonFormat** | /json pretty prints and validates JSON. | k3 |
| **MockText** | /mock turns text into mocking case. | k3 |
| **PasswordGen** | /genpass makes a random password. | k3 |
| **PickOne** | /pick chooses one option from a list. | k3 |
| **RandomColor** | /randomcolor gives a color in hex, RGB and HSL. | k3 |
| **ReverseText** | /reverse flips text backwards. | k3 |
| **Slugify** | /slug turns text into a URL slug. | k3 |
| **SnowflakeInspector** | /snowflake tells you when any ID was created and what it is. | k3 |
| **UnixTime** | /timestamp turns a time into every Discord timestamp format. | k3 |
| **WordStats** | /wordstats counts words, characters and sentences. | k3 |

</details>

## Installing

Equicord's official installer (Equilotl) only targets the upstream Equicord repo, not this fork, so each platform has its own one-command install. Windows gets a ready-made build; macOS and Linux build Deadbolt from source and inject it.

### Windows

Paste this into PowerShell (a normal window, not "Run as administrator"):

```powershell
irm https://github.com/kelcum/Deadbolt/releases/latest/download/install.ps1 | iex
```

Or download [DeadboltSetup.exe](https://github.com/kelcum/Deadbolt/releases/latest/download/DeadboltSetup.exe) and double-click it. It isn't signed, so your browser and SmartScreen warn about it the first time (**More info → Run anyway**); the command above doesn't trigger that.

Setup finds Discord, Discord PTB and Discord Canary (if you have more than one it asks which, or does all of them), downloads the latest Deadbolt build, puts it on and starts Discord. You don't need Git, Node.js or pnpm. It also:

- **Keeps Deadbolt on after Discord updates.** Setup keeps a copy of itself in `%LOCALAPPDATA%\DeadboltInstall` and runs it quietly each time you sign in to Windows. If Discord updated without Deadbolt, it puts Deadbolt back on and restarts Discord, but only if Discord was running without it. It also puts the Deadbolt icon and splash logo back if an update reset them. This needs no internet, and you only hear from it when it can't fix something; what it did is in `repair.log` in that folder.
- **Adds Repair Deadbolt and Uninstall Deadbolt to the Start menu.** Repair downloads the latest build and puts Deadbolt back on every Discord it was on. Uninstall puts every Discord back to stock, icons included, and removes everything except your settings in `%APPDATA%\Deadbolt`. Uninstall is also listed in **Settings → Apps**.

The same from a terminal: `DeadboltSetup.exe --repair`, `DeadboltSetup.exe --uninstall`, and `--quiet` for no prompts or windows (`--repair --quiet` is the offline sign-in check).

Prefer building from source? Follow [Building from source](#building-from-source) and run `pnpm inject`; [Windows: reapplying branding after a Discord update](#windows-reapplying-branding-after-a-discord-update) covers keeping a source install patched.

### macOS

```bash
curl -fsSL https://xan.gripe/deadbolt/install-macos.sh | bash
```

Injects through Discord's external `discord_desktop_core` module rather than modifying the signed `app.asar`, so `/Applications/Discord.app` is never touched and its Apple code signature stays valid — no "Discord is damaged", no re-signing, no Gatekeeper fights. Full details, manual install, update/uninstall/repair commands: **[MACOS.md](MACOS.md)**.

### Linux

```bash
curl -fsSL https://xan.gripe/deadbolt/install-linux.sh | bash
```

Works the same way across every distro — the script just checks Git/Node.js 22+/pnpm are present and tells you the right command for your distro if one's missing (it never runs a package manager for you). Per-distro prerequisite commands, manual install, update/uninstall/repair: **[LINUX.md](LINUX.md)**.

> [!IMPORTANT]
> Make sure you aren't using an admin/root terminal for any of the above. It **will** mess up your Discord/Deadbolt instance and you **will** most likely have to reinstall.

## Building from source

<details>
<summary>Manual build, any platform</summary>

### Dependencies

[Git](https://git-scm.com/download) and [Node.js 22+](https://nodejs.org) are required.

Install `pnpm`:

```shell
npm i -g pnpm
```

Clone Deadbolt:

```shell
git clone https://github.com/kelcum/Deadbolt
cd Deadbolt
```

Install dependencies:

```shell
pnpm install --frozen-lockfile
```

Build Deadbolt:

```shell
pnpm build
```

Inject Deadbolt into your desktop client:

```shell
pnpm inject
```

Build Deadbolt for web:

```shell
pnpm buildWeb
```

After building Deadbolt's web extension, locate the appropriate ZIP file in the `dist` directory and follow your browser's guide for installing custom extensions, if supported.

Note: Firefox extension zip requires Firefox for developers

</details>

## Default look

A fresh Deadbolt install starts with a default [QuickCSS](src/main/defaultQuickCss.css): an all-black, grayscale theme (built on the T1 theme, which it loads from `eight-p.github.io`) that also hides the Nitro and gift buttons, stickers, the emoji button, apps/activities, Discover, the soundboard, noise-suppression buttons, back/forward, and the inbox and help buttons.

It's only written when you have no QuickCSS yet, so it never replaces one you already have — including on updates. To change it, open the Themes tab in Deadbolt's settings and edit QuickCSS, or switch QuickCSS off there to go back to stock Discord. The file itself lives at:

- Windows: `%APPDATA%\Deadbolt\settings\quickCss.css`
- macOS: `~/Library/Application Support/Deadbolt/settings/quickCss.css`
- Linux: `~/.config/Deadbolt/settings/quickCss.css`

## Adding your own plugins

Every build (`pnpm build` or `pnpm dev`) creates `src/userplugins` for you. Any plugin folder you put in there gets built into Deadbolt automatically.

You can also add a plugin without leaving Discord. Turn on **UserPluginUploader**, then run:

```
/addplugin name:MyPlugin file:<your plugin file>
```

- `name` becomes the folder name, so the plugin lands in `src/userplugins/MyPlugin/`. Letters, numbers, dashes and underscores only.
- `file` is the plugin code. You can drag it straight into the command. `.ts`, `.tsx`, `.js`, `.jsx` and plain `.txt` all work: it's saved as `index.tsx` if the code has JSX in it and `index.ts` otherwise.
- `replace:True` overwrites a plugin folder that already has that name.

Deadbolt then rebuilds itself, turns the plugin on and offers to reload Discord. If the rebuild fails, nothing is changed and the build error is shown in chat, so a broken file can't break your next build. The file is read locally and never sent to Discord.

### Managing them

`/myplugins` (or **Open your plugins** in UserPluginUploader's settings) lists everything in `src/userplugins`:

- **Switch** turns a plugin on or off. Most switch right away; ones that patch Discord ask you to reload.
- **Edit** opens the plugin's `index.ts`/`index.tsx` in a code editor. Tab indents and Ctrl+S saves. Saving rebuilds Deadbolt, and if the build fails the build error is shown and the file goes back to how it was.
- **Share** puts the plugin's files into the current chat's message box, so you can send them to a friend. Nothing is sent until you press Enter.
- **Remove** moves the plugin folder to `removed-userplugins/` in your Deadbolt folder (so you can bring it back) and rebuilds without it.
- **Add from file** does the same as `/addplugin`, naming the folder after the plugin.

`/toggleplugin name:<plugin>` and `/shareplugin name:<plugin>` do the same for one plugin without opening the list.

This only works when you built Deadbolt from source on the same PC (it needs the `src` folder and `pnpm` in your PATH), and only in the desktop app. The plugin file needs the usual `export default definePlugin({ name: "...", ... })` with `name` as the first property.

## Windows: reapplying branding after a Discord update

Discord's own updater (Canary or Stable) prunes old install folders and
resets a few OS-level files (its icon, the boot splash image, Start Menu
shortcuts) on every update — none of that is part of Deadbolt itself, so it
silently reverts. It can also occasionally leave the injection stub in a
broken state, which shows up as a "Cannot find module ...patcher.js" crash
on launch.

If that happens, rebuild and reapply:

```shell
pnpm install
pnpm build
powershell -ExecutionPolicy Bypass -File scripts\reapply-branding.ps1 -Restart
```

By default this reapplies to both Canary and Stable; pass `-Clients Canary` or `-Clients Stable` to restrict it to one. `-Restart` only relaunches whichever client(s) were already running — it never launches one that wasn't. When a Discord update ships a fresh `resources/app.asar`, the script moves it to `_app.asar` and puts the small Deadbolt loader folder in its place, the same way the installer does. Folders Discord is still downloading (`.app-*.installing`) are left alone, and a client is never restarted while one exists. The script exits with code 2 if the version Discord launches still doesn't have Deadbolt afterwards.

### Running this automatically

[`scripts/auto-update.ps1`](scripts/auto-update.ps1) combines all of the above into one unattended script, run only if the working tree is clean (never rebasing/force-pulling over local changes):

1. Fast-forwards from `origin/main` (your own fork) if it's ahead.
2. Merges in new commits from `upstream` Equicord/Equicord:main. A clean merge gets rebuilt and verified before being pushed back to `origin/main`; a conflicted merge is aborted and left alone for a human to resolve — it never guesses at a resolution or pushes a broken build.
3. Reapplies branding to both Canary and Stable every run regardless of 1/2 — Discord's own updater can reset that independently of any Deadbolt-side change. Only restarts a client if it was already running; never launches Discord on its own.

Logs to `scripts/auto-update.log`, moved to `auto-update.log.1` once it passes 512 KB.

- A failed build never leaves Discord on a broken build: the last good `dist\desktop` is put back and nothing is restarted. The next run retries the build until `dist\built-from.txt` matches `HEAD`.
- If a run is killed between merging upstream and pushing, the next run finds that clean merge, builds it and pushes it (or drops it and merges again if `origin/main` moved meanwhile). A merge you resolved by hand is never touched.
- Two runs never overlap; a second one exits straight away.
- Create an empty `scripts\sync.paused` file to stop pulling, merging and building while you work. Branding is still reapplied. Delete the file to resume.

It only interrupts you when something is actually wrong, with a Windows notification, or a popup if notifications are switched off for your account. Either one offers to open the log.

- **Broken** (a failed build, a merge that broke the build, a failed reapply): announced right away, then at most once every 24 hours while it lasts.
- **Only waiting** (an upstream conflict, uncommitted changes, unpushed commits, a failed push or fetch): logged quietly, and announced only if it is still like that after 3 days.

Each problem is tracked on its own in `%LOCALAPPDATA%\DeadboltAutoUpdate\last-alert.json` and forgotten as soon as a run finds it fixed. The notification code is in [`scripts/stuck-alert.ps1`](scripts/stuck-alert.ps1).

To run it automatically, register the background tasks once:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install-background-tasks.ps1
```

That adds **Deadbolt Auto-Update** (every 5 hours) and **Deadbolt Guard** (at logon and every 10 minutes, reapplying Deadbolt right after Discord updates itself). Both run hidden and only write to `scripts\guard.log` when they fix something. If an install ever looks broken, `powershell -ExecutionPolicy Bypass -File scripts\repair.ps1` rebuilds if needed, reapplies, re-registers the tasks and restarts Discord.

## Badges

| | |
| --- | --- |
| **Deadbolt Creator** | A liquid chrome crest with a highlight that keeps sweeping around it. |
| **Deadbolt Contributor** | A chrome wrench and violet nut for people who build Deadbolt. Click it on a profile to see what they made. |
| **Plugin Creator** | A chrome puzzle piece for anyone with a plugin in Deadbolt. |
| **Your own** | Design one in Deadbolt's settings or [on the web](https://xan.gripe/deadbolt/badge/). Images and GIFs up to 5 MB, and approved badges show up for everyone within minutes. Share yours with friends using `/sharebadge` and see who has them with `/mybadges`. |

## Contributors

| | Role | Plugins |
| --- | --- | --- |
| **k3** | Creator and maintainer | 62 |
| **Zot** | Contributor | 58 |
| **m0pu** | Contributor | 1 |
| **dxcoy** | Contributor | 12 |
| **maws** | Contributor | New |

Want to build something? Read [CONTRIBUTING.md](CONTRIBUTING.md), open a pull request, and ask in the [Discord](https://discord.gg/x4n). Contributors get the Deadbolt Contributor badge.

## Credits

Deadbolt is built on [Equicord](https://github.com/Equicord/Equicord) and its 300+ plugin library — thank you to Equicord's contributors, to [Vendicated](https://github.com/Vendicated) for creating [Vencord](https://github.com/Vendicated/Vencord), and to [Suncord](https://github.com/verticalsync/Suncord) by [verticalsync](https://github.com/verticalsync).

## Disclaimer

Discord is trademark of Discord Inc., and solely mentioned for the sake of descriptivity.
Mentioning it does not imply any affiliation with or endorsement by Discord Inc.
Deadbolt is not connected to Vencord or Equicord.

<details>
<summary>Using Deadbolt violates Discord's terms of service</summary>

Client modifications are against Discord's Terms of Service.

However, Discord is pretty indifferent about them and there are no known cases of users getting banned for using client mods! So you should generally be fine if you don't use plugins that implement abusive behaviour. But no worries, all inbuilt plugins are safe to use!

Regardless, if your account is essential to you and getting disabled would be a disaster for you, you should probably not use any client mods (not exclusive to Deadbolt), just to be safe.

Additionally, make sure not to post screenshots with Deadbolt in a server where you might get banned for it.

</details>
