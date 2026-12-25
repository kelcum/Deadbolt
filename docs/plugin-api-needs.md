# What the patch-free plugins still need

Covers the 120 upstream plugins that have no webpack patches. Their ports match upstream as far as the API allows. This lists what is left and which plugins each missing piece blocks.

## Ready to port

The API exists, the port does not use it yet.

| API | Plugins | What they use |
| --- | --- | --- |
| UserSettings | profileSets | `status.customStatus` |
| | inRole | `appearance.developerMode` |
| ProfileCollections | reviewDB | profile card |

## Missing pieces

### Context menus

- Verify LastActive label color (`#aa6746`) on channel, thread and user menus, including hover.
- Verify activity and role settings targets, expressions without a dynamic Copy ID row and images without a Copy Attachment ID row: showRolesInChat, betterRoleContext, expressionManager, copyEmojiMarkdown

### Input

- On macOS, Windows arm64 and Linux arm64, key events are passive only. randomVoice, channelTabs, commandPalette, keyboardNavigation and quickThemeSwitcher need cancellable keydown and text focus on these platforms.

### Composer

- Read the uploads waiting in the composer: previewMessage
- Read, set and clear the reply target and mention toggle before sending: quickReply
- Drop a cancelled send without leaving a failed message: messageBurst

### Files and images

- Add an attachment to the composer: petpet, quoter, sekaiStickers, remix, gifMaker
- Custom fonts and arbitrary rotation for quoter and sekaiStickers. Brush paths, cropping and pointer input for remix. Google Fonts, speech bubbles and video frames for gifMaker.

### Voice

- followVoiceUser and voiceRejoin join with gateway op 4, untested against Phoenix's voice connection

### Client state and actions

- Open the Quick Switcher: serverSearch
- Pause the client: f8break
- Open Discord's authorize page from a plugin, only cloud sign in can: reviewDB, themeLibrary, streaks

### UI

- Open the full settings window from the toolbox and route commandPalette to Discord settings pages. `openEquicordSettings` opens core Equicord pages in a modal or launches QuickCSS. IconViewer and ThemeLibrary use separate modals. The `user_settings::OpenUserSettings` route still needs verification.
- Allow text selection in viewRaw code blocks.
- Verify live overlay rendering for snowfall, cursorBuddy and partyMode on Windows arm64, Linux arm64 and Intel Mac. Check cursor alignment, idle redraw and click-through.
- Verify hideChatButtons on Linux and Windows arm64 in a running client. Both passed offline composer checks. Verify other native actions before suppressing the toggle.

## Not ported

Web or dev only: arRPC, devCompanion, elementHighlighter, screenRecorder (Equibop), userpluginInstaller, webpackTarball.

EquicordToolbox is native only, the TS copy was removed because `bridge::sources` skipped it.

folderNotificationSettings is new upstream and has no port yet.
