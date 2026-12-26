### Images

`@api/Images` exposes `equicord.images`. All calls return promises.

- `decode(bytes)` reads a Uint8Array and returns RGBA frames with width, height, data and delay in milliseconds. GIF keeps its animation. PNG, JPEG and WebP return one frame.
- `text(width, text, options)` returns a frame with centered, word-wrapped text. Height includes 1.2 times the font size per line and padding on both sides. Long words clip. Text takes 1 to 2048 UTF-8 bytes. Options are `font` (system sans-serif, serif or monospace), `size` (1 to 128 px, default 16), `padding` (0 to 128 px, default 0), `color` and `background` (0xRRGGBBAA, black on transparent by default). The default font is sans-serif. Linux needs DejaVu.
- `canvas(width, height, layers)` returns a transparent frame with each `{ image, x, y, width, height }` layer scaled with nearest-neighbor sampling, clipped and drawn over earlier layers. Optional `flipX` and `flipY` mirror the source before `rotate` turns it clockwise by 0, 90, 180 or 270 degrees. Scaling to the destination rectangle comes last.
- `encodePng(frame)` and `encodeGif(frames)` return a Uint8Array. GIF frames need matching dimensions. Delay rounds to 10 ms and playback loops.

Two jobs can run at once. Input files are limited to 8 MiB. Each axis is limited to 4096 pixels. A job accepts up to 120 frames or layers and 16,777,216 pixels in total, counted separately for source and scaled layers.

### Not Parity

- Images
  - no font downloads, complex text shaping, arbitrary rotation, paths or video decoding

- Overlay
  - Windows, Linux and macOS (x64 and arm64). Windows and Linux arm64 overlays were checked offline only. Intel Mac rendering and redraw locators passed offline on 2.0.101441 and 2.0.101917. The raster builder lookup failed on 2.0.101081 and the button builder lookup failed on 2.0.101558. `viewport()` returns the last main window width, height and cursor x and y in logical pixels, or null before layout or while unfocused. `draw(items)` replaces the plugin's frame with up to 512 squares, circles, text labels or HTTPS sprite cells. An empty array clears it.
- Settings tabs
  - IconViewer, ThemeLibrary, StartupTimings and ImplicitRelationships have native sidebar slots. On Windows the toolbox opens the same tab content in a GPUI modal. It cannot navigate the full settings window.

- MessageEvents
  - when the outbox hook is missing, only JSON sends can be cancelled at the HTTP layer
  - ordinary sends run listeners on the outgoing JSON body, after the local echo. Registered plugin commands run before the echo. Only numeric nonces support retry detection
  - send and edit listeners use supplied emoji lists. When both are absent, the bridge classifies custom emoji from gateway data
  - clicks are left clicks only. The target identifies the row

- Modals
  - code nodes support JSON colors only. Text cannot be selected. The markdown node only formats `<t:seconds:style>` tags, in en-US, and leaves the rest as plain text

- Composer
  - commands can read the reply target at send time. Plugins cannot read, set or clear it while composing
  - uploads staged in the chat input are not read
  - insertText and setDraft edit the chat input of the current channel, or the last one drawn, through Phoenix's own replace path, so undo, mentions and the typing indicator behave as when you type. Not on arm64

- UserProfileStore
  - getUserProfile and getGuildMemberProfile return only profiles Phoenix saved in its cache database, a profile it fetched but has not saved yet reads as null
  - profiles carry userId, accentColor, badges, banner, bio, pronouns, profileEffectId and themeColors, and user profiles also premiumType, premiumSince, premiumGuildSince and legacyUsername
- Local activity
  - setLocalActivity rides on the presence Phoenix last sent. Before Phoenix sends one, it starts from the activities of your first gateway session, which can include another device's

### Needs Tested

- NewPluginsManager
  - required switches in the New Plugins window

- Badges
  - Check round FriendshipRanks and GlobalBadges icons in profiles and the Badge Directory on Windows, Linux and macOS. Without a profile id, check that the directory shows your badges. Check both GlobalBadges copy actions and the server invite modal in settings.

- Images
  - GifMaker on a message attachment, including font selection, wrapping, resizing and saving an animated GIF

- Keyboard
  - Windows and Linux x64 window dispatch and text focus located offline on 2.0.101605, 2.0.101700 and 2.0.102044. Check keydown cancellation, keyup and modifiers on Linux x64, and switching focus between a text field and a tab in Phoenix. RandomVoice and ChannelTabs skip unmodified binds when the last frame had text focus or focus is unknown.

- ContextMenu
  - Check LastActive label colors on hover and at rest.
  - Check activity and role settings menus, picker and attachment IDs without a dynamic Copy ID row, and the IDs passed to nested clicks.
  - Check `roleId` on profile roles, `emojiId` and `stickerId` in the picker and `attachmentId` in the media viewer. Switch items, then open a menu without Copy ID and check that the old ID is absent.
  - Check `context.selectedText` in message menu patches and row renders. Reselect text in the same message and check that ReplaceGoogleSearch replaces only the native Google row and searches the new selection on click.

- Overlay
  - cursor alignment after resize and zoom, redraw while idle, clicks through the layer and sprite clipping on Windows, Linux and macOS (x64 and arm64)

- MessageAccessories
  - native placement on Windows arm64 and Intel macOS, including the Intel macOS row fallback
  - SongLink loading text, provider logos and clicks after an async lookup in a live client

  - Collections after the profile sections in the DM sidebar

- Settings
  - open a color swatch, drag each slider, check the hex field and dismiss the picker by clicking outside in a live client
  - toggle each plugin while settings is open, then open Icon Finder and Theme Library from the toolbox and check search and catalog loading
  - the password setting's reveal button, multiline input parts in the settings page and in modals, and the about slot in a live client

- Modals
  - wrapping in viewRaw, image nodes sized by width and height or by height alone, and markdown timestamps in a live client

- ProfileSections
  - Sections under Member Since in the popout and the DM sidebar on Linux and macOS

- ProfileTabs
  - On Windows and Linux x86-64, check that long tab labels wrap onto another row in a narrow full profile. Switch back to native content and check scrolling. Verify that a profile without Member Since can still show tabs.

- NicknameIcons
  - Native profile rendering in live Linux x64 and Apple Silicon macOS clients
  - DM sidebar coverage in Phoenix

- ServerList
  - selection while the Questify list is open, and nudgeOnClick on press and release
  - icon tiles drawn with the rail face on macOS arm64
  - Windows arm64 and Linux arm64, which has no current image to check

- MediaEngineStore and VoiceActions
  - self mute and deafen toggles and the equicord:self-voice-state event on Linux and macOS

- SPEAKING
  - the equicord:speaking event in a live call, for yourself and others

- Channel events
  - equicord:channel-select for DM list and quick switcher opens, and for sidebar opens on Linux and macOS, and equicord:messages-loaded for the first and older pages of a channel

- Wheel events
  - equicord:wheel from a touchpad on Windows x64, and from a mouse wheel, a horizontal wheel and a touchpad on Linux x64, and its signs

- Mouse up events
  - equicord:mouseup and equicord:auxclick for left, right, middle, back and forward on Linux x64, and whether keeping a release from Phoenix leaves a button stuck on Windows and Linux x64

- FrecencyStore
  - load fetching `/users/@me/settings-proto/2`, and partial USER_SETTINGS_PROTO_UPDATE events of type 2 keeping favoriteGifs current, in a live client

- Local activity
  - setLocalActivity showing in a live client with Phoenix's own games, music and custom status kept, and clearing cleanly on plugin stop

- MessageStore
  - getMessage and getMessages for history on screen, read from Phoenix's cache database, on Linux and macOS, and how soon a fetched page reaches the cache

- UserProfileStore
  - getUserProfile on Linux and macOS, getGuildMemberProfile on Windows, Linux and macOS, and how soon an opened profile reaches the cache

- UserArea
  - orangeGlow
  - removeButtonTooltips on Linux and macOS

- ChatButtons
  - hideWhenDisabled on Windows, Linux and macOS (x64 and arm64) with disabled Send, with and without its divider or an enabled plugin button
  - chatBarButtonWrapper hiding and restoring the native and plugin buttons on Linux and macOS, and on Windows with CollapsibleUI enabled
  - action row on Linux and macOS
  - chat: "any" in a thread side pane, and whether a forum channel's post composer counts as the main chat
  - Vencord Buttons submenu on Linux and macOS

- Notifications
  - icon and image side by side in the native image slot on Linux and macOS
  - desktop click callback on Windows x64, click and dismiss callbacks on Linux x64 and macOS arm64, window focus on Linux and macOS
  - toasts in the left corners, and the timer pausing on hover
  - bottom right and a card appearing while Phoenix is idle on Linux and macOS
  - desktop notifications on macOS arm64, only located offline
  - the Linux desktop notification on screen, it was only seen as a Notify call with the icon as image-path on a locked session

- MessageDecorations
  - inline in the message header on Linux x64 and macOS arm64

- MessagePopover
  - buttons in the hover bar on Linux x64 and macOS arm64

- Self video (`selfVideo`, `toggleSelfVideo`)
  - turning the camera on and off in a live call, and the state it reports, on Windows x64, Linux x64 and macOS arm64

- UserSettings and UserSettingDefinitions
  - updateSetting in a live client, whether Phoenix follows the change, and merging partial USER_SETTINGS_PROTO_UPDATE events

- StreamerMode
  - state, change event and setStreamerMode on Linux and macOS

- Relative time rounding
  - setRelativeTimeFloor: `<t:...:R>` timestamps round down on Linux and macOS, the inbox rounds down, and both update when the shown count changes

- Reduced motion
  - setReducedMotion: avatars, server icons, banners, decorations, nameplates, status emojis and role gradients stay still, also on hover, and move again once it is off

- Mention order
  - setMentionOrder: chosen users come first in the @ autocomplete of servers and DMs, and picking a moved row mentions that user

- Member list banners
  - setMemberBanners on Linux and macOS, and in the member list of a group DM

- Composer
  - send a Spotify link and a custom tag as replies with mentions on and off. Check that the reply bar clears after each send
  - saved drafts on Linux and macOS, and before opening a channel on arm64
  - getDraft, getDrafts and equicord:draft-change with the thread sidebar open
  - the Add Attachments button while editing, and pasting files and images into an edit, on Linux and macOS
  - insertText and setDraft at the cursor and undo on Linux x64, and with a selection, the typing indicator and that a closed input is refused on Windows x64 and Linux x64

- MessageEvents
  - send listeners awaiting a network request, and edit listeners awaiting a timer or network request, within the hook deadline
  - upload filenames, cancellation and retries with multiple files, and external and role-restricted emoji
  - uploads without an earlier reservation, local echo before a rewrite, and emoji lists against the client after role or Nitro changes
  - replies, stickers and text to speech in send listeners
  - preventDefault and stopPropagation on message rows
  - onMessageClick on Linux x64, Intel macOS and macOS arm64, including clicks on links, text and embeds in the row and double clicks, and clicks on links and embeds on Windows x64

- AudioPlayer PCM mixing
  - Animalese pitch, question endings and playback at each quality on Windows x64, Linux x64 and macOS arm64

- AudioPlayer sound packs
  - customSounds' soundpack setting swapping Discord's sounds in a live client on Windows x64, Linux x64 and macOS arm64

- EquicordToolbox
  - toolboxActions as a function: labels read again on open and after a click, the menu redraws once they arrive
