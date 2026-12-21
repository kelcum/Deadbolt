# What the patch-free plugins still need

Covers the 120 upstream plugins that have no webpack patches. Their ports match upstream as far as the API allows. This lists what is left and which plugins each missing piece blocks.

## Waiting on an API from the plugin_api README

| API | Plugins | What they use |
| --- | --- | --- |
| UserSettings | autoDndWhilePlaying, statusWhileActive, commandPalette | `status.status` |
| | gameActivityToggle | `status.showCurrentGame` |
| | profileSets | `status.customStatus` |
| | inRole | `appearance.developerMode` |
| MessageEvents | writeUpperCase, talkInReverse, ingtoninator, iRememberYou, polishWording, clearURLs | pre-send listener |
| | messageClickActions | `onMessageClick` |
| Styles | clientTheme, fontLoader | `managedStyleRootNode` |
| | findReply | `enableStyle`, `disableStyle` |
| | collapsibleUi | managed style (port uses `styles.register`) |
| | quickThemeSwitcher | themes |
| MessagePopover | baseDecoder, downloadAllAttachments, husk, unitConverter, translatePlus, repeatMessages, quickMention, addAttachments, translate, triviaAI | popover button |
| MessageDecorations | showBadgesInChat, streaks, friendshipRanks (icon), showRolesInChat (role indicator) | decoration next to the name |
| ProfileCollections | reviewDB | profile card |

## Missing pieces

### Context menus

- Custom row label color for lastActive (`#aa6746`). Phoenix on Windows 2.0.101700 uses a row variant to select theme colors or built-in colors. No label-only color override verified.
- Activity targets, role settings, expressions without a dynamic Copy ID row and images without a Copy Attachment ID row: showRolesInChat, betterRoleContext, expressionManager, copyEmojiMarkdown

### Input

- Phoenix window key events outside Windows and Linux x64 remain unavailable for randomVoice, channelTabs and toggleVideoBind. keyboardNavigation, quickThemeSwitcher, quickReply and f8break have other blockers.
- Message targets on mouse up and aux click events: messageClickActions

### Composer

- Read the uploads waiting in the composer: previewMessage
- Read, set and clear the reply target and mention toggle before sending: quickReply
- Async `onBeforeMessageSend` (the port cancels and resends): translate
- Drop a cancelled send without leaving a failed message: messageBurst

### Files and images

- Add an attachment to the composer: petpet, quoter, sekaiStickers, remix, gifMaker
- Replace files on upload, drop or paste: autoZipper
- Custom fonts and arbitrary rotation for quoter and sekaiStickers. Brush paths, cropping and pointer input for remix. Google Fonts, speech bubbles and video frames for gifMaker.

### Voice

- followVoiceUser and voiceRejoin join with gateway op 4, untested against Phoenix's voice connection

### Client state and actions

- Open the Quick Switcher: serverSearch
- OAuth2 authorize modal: reviewDB, themeLibrary, streaks

### UI

- Navigate the full settings window from the toolbox. IconViewer and ThemeLibrary open their tabs in a GPUI modal. How to open an Equicord page through `user_settings::OpenUserSettings` remains unverified.
- Allow text selection in viewRaw code blocks.
- Render the serverInfo owner as a native `<@id>` mention. Modal markdown formats timestamps. GPUI's `rich_text` can make text clickable, but the loader still needs a verified way to construct a Phoenix mention.
- Full window overlay with cursor position on Linux, macOS and Windows arm64: snowfall, cursorBuddy, partyMode
- Find a verified disabled state for native composer buttons. The chat bar hook checks the native action list length, which cannot tell hideChatButtons whether every button is disabled.

## Not ported

Web or dev only: arRPC, devCompanion, elementHighlighter, screenRecorder (Equibop), userpluginInstaller, webpackTarball.

EquicordToolbox is native only, the TS copy was removed because `bridge::sources` skipped it.
