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

- Row label color (only default, brand, danger): lastActive
- The clicked role, emoji, sticker, image or activity in the menu context: showRolesInChat, betterRoleContext, expressionManager, copyEmojiMarkdown
- Text selection: replaceGoogleSearch

### Input

- Whether a text input has focus (binds without a modifier are ignored): randomVoice, channelTabs number keys; key events are Windows only, which also limits toggleVideoBind. Still blocked for other reasons: keyboardNavigation, quickThemeSwitcher, quickReply, f8break
- Message targets on mouse up and aux click events: messageClickActions

### Composer

- Read the uploads waiting in the composer: previewMessage
- Pending reply: spotifyShareCommands, customCommands, quickReply
- Async `onBeforeMessageSend` (the port cancels and resends): translate
- Drop a cancelled send without leaving a failed message: messageBurst

### Files and images

- Add an attachment to the composer: petpet, quoter, sekaiStickers, remix, gifMaker
- Replace files on upload, drop or paste: autoZipper
- Canvas text, fonts and transforms for quoter, sekaiStickers and gifMaker. Brush paths, cropping and pointer input for remix. Video frames for gifMaker.

### Voice

- followVoiceUser and voiceRejoin join with gateway op 4, untested against Phoenix's voice connection

### Client state and actions

- Open the Quick Switcher: serverSearch
- List every plugin with its setting definitions: newPluginsManager
- OAuth2 authorize modal: reviewDB, themeLibrary, streaks

### UI

- Navigate the full settings window from the toolbox. IconViewer and ThemeLibrary open the same tab content in a GPUI modal.
- Settings nodes: color picker popout (the color node is a swatch and hex field), plugin card (newPluginsManager)
- Modal nodes: selectable text and syntax colors in the code node (viewRaw), Phoenix's markdown renderer for mentions (serverInfo owner)
- Badge style, badge context menu, invite modal: friendshipRanks, globalBadges
- Full window overlay with cursor position on Linux, macOS and Windows arm64: snowfall, cursorBuddy, partyMode
- `chatBarButtonWrapper`: hideChatButtons

## Not ported

Web or dev only: arRPC, devCompanion, elementHighlighter, screenRecorder (Equibop), userpluginInstaller, webpackTarball.

EquicordToolbox is native only, the TS copy was removed because `bridge::sources` skipped it.
