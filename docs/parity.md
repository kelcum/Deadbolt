# Parity with Equicord

How the plugins and plugin APIs here compare with Equicord for the web client. Checked by reading the code of both on 2026-12-16, not by running them, so a feature counted as there may still break in Phoenix.

- `parity`: everything upstream has is there.
- `partial`: the main purpose works, the listed features are missing.
- `stub`: name and settings only, or the main purpose does not work.

## APIs

28 at parity, 0 partial. APIs that only need live testing count as parity. Gaps that need React, JSX, a DOM or Electron are left out. Testing notes are also in the [plugin API README](../crates/equicord-loader/src/plugin_api/README.md).

At parity: AudioPlayer, Badges, ChatButtons, Commands, ContextMenu, DataStore, HeaderBar, MemberListDecorators, MessageAccessories, MessageDecorations, MessageEvents, MessagePopover, MessageUpdater, NicknameIcons, Notices, Notifications, PluginManager, ProfileCollections, ProfileSections, ServerList, Settings, SettingsSync, Styles, SurfaceClasses, Themes, UserArea, UserSettingDefinitions, UserSettings.

| API | Gaps and testing notes |
| --- | --- |
| Badges | Needs Tested: round icons, directory placement and clicks on Windows arm64, macOS (x64 and arm64) and Linux x64, signed-in badges without a profile id, name, detail and obtainedAt on the profile tooltip |
| ChatButtons | README Needs Tested: hiding and restoring native and plugin buttons on Linux and macOS, and on Windows with CollapsibleUI enabled; hideWhenDisabled on all platforms; action row on Linux and macOS; chat "any" in a thread side pane and a forum channel's post composer; Vencord Buttons submenu on Linux and macOS |
| Commands | ATTACHMENT options and native option values not checked live |
| ContextMenu | Needs Tested: custom label colors, activity and role settings menus, picker and attachment IDs without Copy ID rows, target IDs, and native row IDs and relabeling on Linux and macOS |
| MessageAccessories | Needs Tested: native accessories on Windows arm64 and Intel macOS, Intel macOS row fallback and Linux arm64 when an image is available |
| MessageDecorations | README Needs Tested: Linux x64 and macOS arm64 |
| MessageEvents | Needs Tested: upload timing with and without reservations, local echo before rewrites, emoji classifications against the client when validation lists are absent, async edits, native click cancellation, clicks on Linux x64 and both Mac architectures, and clicks on links and embeds on Windows x64 |
| MessagePopover | README Needs Tested: Linux x64 and macOS arm64 |
| NicknameIcons | README Needs Tested: native profile rendering on live Linux x64 and Apple Silicon macOS; DM sidebar coverage in Phoenix |
| Notifications | README Needs Tested: icon and image side by side on Linux and macOS; desktop click callback on Windows x64, click and dismiss callbacks on Linux x64 and macOS arm64; toasts in the left corners and hover pause; bottom right and card appearing while Phoenix is idle on Linux and macOS; macOS arm64 desktop notifications; the Linux desktop notification on screen |
| ProfileCollections | README Needs Tested: collections after the profile widgets in the DM sidebar, sections under Member Since |
| ProfileSections | README Needs Tested: placement under Member Since in the popout and the DM sidebar on Linux and macOS |
| ServerList | README Needs Tested: Questify selected state while its list is open; rail face icon tiles on macOS arm64; Windows arm64 and Linux arm64 not checked. Check nudgeOnClick on press and release. |
| SurfaceClasses | box-shadow in style draws on userArea on Windows x64, not seen on membersList or channelList, not checked on Linux and macOS |
| Themes | popout windows should get theme CSS through the shared hooks, not checked live |
| UserArea | README Needs Tested: orangeGlow; removeButtonTooltips on Linux and macOS |
| UserSettingDefinitions | same as UserSettings |
| UserSettings | README Needs Tested: updateSetting in a live client, whether Phoenix follows the change, and merging partial USER_SETTINGS_PROTO_UPDATE events. No useSetting (React hook) |

## Plugins

Of 364 plugins, 97 are at parity, 202 are partial, 62 are stubs and 3 have no upstream.

### At parity

accountPanelServerProfile, addAttachments, advancedPermissions, altKrispSwitch, alwaysAnimate, alwaysExpandProfiles, alwaysExpandRoles, alwaysTrust, animalese, anonymiseFileNames, atSomeone, autoDndWhilePlaying, autoJumpToMessage, autoZipper, baseDecoder, betterGifPicker, betterUploadButton, biggerStreamPreview, blockKrisp, bypassPinPrompt, bypassStatus, cleanerChannelGroups, clearURLs, clickableRoles, clientTheme, collapsibleUi, colorSighted, copyProfileColors, copyUserMention, copyUserURLs, customCommands, customSounds, dontRoundMyTimestamps, duplicateCategory, equissant, fixFileExtensions, fontLoader, forceOwnerCrown, friendInvites, friendshipRanks, gifPaste, gifProviderSwitcher, googleThat, husk, idleAutoRestart, ingtoninator, jumpTo, keyboardSounds, messageLatency, messageNotifier, micLoopbackTester, moyai, musicRichPresence, neverPausePreviews, noNitroUpsell, noPushToTalk, noRPC, notificationVolume, noTypingAnimation, overrideForumDefaults, pauseInvitesForever, pendingFriendRequest, pingNotifications, plainFolderIcon, polishWording, quickMention, readAllNotificationsButton, repeatMessages, replyPingControl, saveFavoriteGIFs, secretRingTone, serverListIndicators, showMessageEmbeds, showResourceChannels, signature, silenceUsers, silentMessageToggle, songLink, spotifyShareCommands, statusWhileActive, steamStatusSync, stopAutoUnread, streamerModeOnStream, streamingCodecDisabler, translatePlus, triviaAI, unitConverter, unlimitedAccounts, unlockedAvatarZoom, unsuppressEmbeds, voiceChatUtils, voiceDownload, voiceJoinMessages, voiceStats, volumeBooster, writeUpperCase, xsOverlay.

### Partial

| Plugin | Missing |
| --- | --- |
| bannersEverywhere | member row playback and multi-account refresh need live verification |
| betterActivities | Playback time updates when the tooltip renders. Icons without art have text tooltips. hideTooltip covers role popouts. Extra cards lack native actions. Outside Windows x64 the first activity stays above the carousel. |
| betterAudioPlayer | Play with Visualizer opens a separate player with pause and resume. Compressed files need FFmpeg. Its analysis covers the first ten minutes. The inline Phoenix player is unchanged. |
| betterBackreading | Saved modes use their unread or latest fallback. Opening positions need cached message IDs. Saved scroll history, preload distance, message buffer and count, and earlier Jump to Present are missing. |
| betterBanReasons | Copy a preset or custom text from the user menu and paste it into Other. Saved deletion durations apply to matching reasons. No direct native selection or default text mode in Phoenix. |
| betterBlockedUsers | Search by name or ID, copy names and open profiles from plugin settings. Native list search, profile prompt handling and merging hidden groups remain. |
| betterCommands | autoFillArguments is unused. /refresh fetches the channel, guild and selected application or user indexes. Phoenix cache refresh is unverified. |
| betterFolders | closeOthers, closeAllFolders, closeServerFolder and forceOpen use native folder actions. Expansion tracking starts when the hooks load. Missing sidebar, sidebarAnim, closeAllHomeButton, keepIcons and showFolderIcon. |
| betterForwards | The footer links to the original message and shows the cached source server, channel and time. Missing dontFollowForwards, selfForward, the attachment and embed picker, and source server popouts. The resend hook only handles requests that reach it. |
| betterGifAltText | Updates live and loaded messages, including forwards. GIFV embeds use titles. Native alt text in the image modal is unverified. |
| betterImageEditor | Import originals and reopen crops in plugin settings. Zoom, position and quarter turns persist after export. Phoenix's own editor does not expose the original picture or shelf. |
| betterInvites | Shows the inviter, expiry, server description, member counts and destination channel below the invite. Browsing server channels and integration into the native card remain. |
| betterMutualServers | Requests missing members and adds the join date, two highest roles and remaining count to the native server name. Role colors and the overflow tooltip are missing. |
| betterPlusReacts | Resolves custom emoji and Phoenix Unicode shortcodes on send. Autocomplete after multiple plus signs is unverified. |
| betterPollDetails | Enables the native vote count renderer before voting. Falls back to accessory counts and percentages when the hook is unavailable. Native percentages and the extra results action still need checking. |
| betterRoleContext | Single-action menus can identify a cached role by its Copy ID callback in other languages. The guild ID alone cannot distinguish @everyone. Member list headers, native role settings and menus without a recognized role ID still need work. |
| betterRoleDot | Copies profile dot colors when either option is on. bothStyles adds a clickable member list dot for cached roles. Does not force name colors or handle standalone accessibility dots elsewhere. |
| betterSearch | Translates ten filters in native guild and channel search parameters. Missing search bar suggestions and filter chips. The separate POST search path is unchanged. |
| betterSessions | Shows a local timestamp in the Devices row when one is available. Notifications and View Devices open a separate dialog with custom names and NEW labels. Native rename controls, platform badges and the timestamp tooltip are missing. |
| betterSettings | Groups recognized English settings rows with separators and moves Log Out last. Nested menus and fade controls are missing. Preloading reads user settings and themes only. |
| betterTimeMention | The chat bar clock offers seven formats for the last duration or zoned time on clients with composer edits. Native autocomplete rows are missing. Send and edit still use default formats for unconverted expressions. |
| betterYoutubeEmbeds | Rewrites YouTube player URLs on live and loaded messages and expands each video description separately below the message. Ad filtering, Watch Together and blocked player recovery are missing. |
| blockKeywords | Filters gateway messages and hides matching history rows after content loads. The blocked message count and unread bar behavior are missing. |
| blurNsfw | Applies spoiler filenames to loaded and live media and uses native obscuring. Reveal requires a click. The configured amount only toggles the blur. |
| callTimer | Shows your connection time in the user area and optional timers on member rows and profiles. Native voice rows, hover cards and extra guild subscriptions are missing. |
| channelBadges | Shows configured type, thread, NSFW and rules badges in the active channel toolbar. Channel list badges are missing. |
| channelTabs | Uses Phoenix's tab bar and adds per-account bookmarks, folders and unread counts. The fallback bar handles older builds. Native tabs lack custom presets and placement. |
| characterCounter | Shows the selection length, draft length and account limit with color thresholds in the main composer. Selection counts require the editor hook. The native upsell is unchanged. |
| cleanChannelName | Keep Original Name can refresh cached channels. The edit dialog shows the cleaned name. Saving it unchanged preserves the original when the original payload is known. |
| clientSideBlock | Hides blocked history rows and removes blocked reply media. Voice filtering drops the voice state. The channel, mutual friends and blocked count bar can remain visible. |
| clipsEnhancements | Shares game detection with ClipUpload and respects manually selected games. Native capture durations, resolutions, frame rates and the settings shortcut are missing. |
| clipUpload | Reads the Discord clip footer and lets users import the game and participant IDs. Supports compatible MP4 and M4V files up to 32 MiB from the attachment menu. No transcoding or upload button inside previews. |
| commandPalette | The shortcut opens search, navigation, Discord actions, plugin controls, calculator, custom commands and DMs. Settings shortcuts target Equicord pages. Native Discord settings routes and live navigation need verification. |
| consoleJanitor | Filters plugin console levels, named loggers and noisy messages. Phoenix and host logs are unchanged. |
| consoleShortcuts | Uses the selected channel, guild and message stores and supports store lookup. Browser debugging and Webpack helpers are unavailable. |
| contentWarning | Covers whole native rows, including media and history, with hover or click reveal. Uses a placeholder instead of a blur. The first render can precede filtering. |
| copyEmojiMarkdown | Uses the Phoenix emoji table for selected Unicode and shortcode text. Custom emoji require a cached ID and picker menus may lack selected text. |
| copyFileContents | Adds per-file buttons and a file picker for messages with several text files, including forwards. The native preview modal lacks a copy button. |
| copyStatusUrls | Adds links to user and activity menus and requests missing button URLs on click. Right click on the activity button itself is missing. |
| crashHandler | Closes a failed plugin dialog and identifies its owner. Users can open Home from the notification. Other client state and native crashes are outside this recovery path. |
| cursorBuddy | Supports Oneko colors and idle animations. Horse window shake is missing. Overlay rendering needs live checks on Windows arm64, Linux arm64 and Intel Mac. |
| customFolderIcons | Edit an HTTPS image URL and size from a server in the folder. The native rail uses a neutral background for solid icons. Folder menu integration and live rendering need verification. |
| customIdle | Delays an outgoing idle update while retaining the phone notification flag. A shorter timeout cannot make Phoenix report idle earlier. |
| customRPC | Includes toolbox actions and preview. Your own activity buttons appear in a profile section outside the native activity card. |
| customStatusTimeouts | Adds sorted duration presets and Forever to the account menu. The native status picker is unchanged. |
| customTimestamps | Formats compact and cozy times on cached messages. The clock shows a custom tooltip. Native accessibility labels and inline timestamp tooltips still use Phoenix formatting. |
| customUserColors | Colors cached chat authors and adds a color picker. Member and DM lists use markers. Reply names still use native colors. |
| dearrow | Replaces titles and thumbnails in live messages and history. Each video has a toggle below the message. The native embed lacks an inline button. |
| declutter | Filters profile cosmetics, DM shortcuts, billing, the gift button and account controls. The emoji and profile hooks are Windows-only. Tooltip removal covers plugin user-area buttons. |
| decor | Draws Decor assets over member list avatars. Other avatar surfaces, uploads and the in-app authorization flow are missing. |
| directFileDownload | Downloads selected Discord attachments from the message and attachment menus. The inline download button still uses Phoenix's handler. Files over the fetch limit fall back to the browser. |
| disableCallIdle | The native CallIdleManager hook skips the 180-second disconnect timer. The separate AFK channel move is unverified. |
| disableCameras | unclear match: upstream forces self_video false in the RTC connection identify, port rewrites other users gateway voice states to self_video false, so their cameras may be hidden entirely instead of off by default and cannot be opened |
| discordDevBanner | Shows the configured banner in the header. Uses the Phoenix binary ID for {buildHash}. The client version and build number are available on Windows. |
| downloadAllAttachments | attachments over the 32 MiB plugin fetch limit fail, and large ones can exceed the 256 MiB plugin heap long before upstream's 1 GiB cap |
| draftNavigator | Lists saved drafts and opens from settings, the toolbox and the chat bar. On arm64, unsaved changes are missing until Phoenix writes drafts to disk. |
| dragFavoriteEmotes | Select an emote in the editor and drag its position slider to reorder favorites. Direct dragging in the native picker is missing. |
| dragify | Drag a member, channel or server into chat to insert a mention, link or invite. Only keyed native rows are supported. Mouse release events are missing on arm64. |
| editUsers | applies username colour, override role colour, member list banners, gateway cosmetics, shop link or SKU import, copying cosmetics from another user and JSON override backup export/import; avatar URL, profile banners, profile frames and REST-loaded history or profiles are not overridden natively, and local image files are not uploaded |
| equicordHelper | Support buttons and embed cards require the helper role from the message or guild cache. Equibot component cards work separately. Phoenix uses switches and settings buttons and lacks the required and missing plugin tooltips. The support warning relies on channel selection events. |
| equiTweaks | disableHolidayNotifications remaps soundpack sounds back to classic, showYourOwnActivityButtons renders own activity links in a profile section, /refresh-commands fetches channel, guild and user command indexes, and noOnboarding strips ONBOARDING on READY/GUILD_CREATE/GUILD_UPDATE; autoCorrect toggle is not applied to the editor, account standing button shows an alert instead of opening the settings panel, and native hooks remain missing for noMirroredCamera, removeActivitySection, forceRoleIcon, restoreFileDownloadButton, noModalAnimation, disableAdoptTagPrompt, jsonGateway, hideVoiceIndicatorForMutedChannels, removeChannelSuggestions, showAllBadges and gifPickerTyping |
| exitSounds | Uses the sound menu's ID and guild when available. Falls back to manual selection when Phoenix omits the ID. |
| experiments | sets the staff flag on your user in READY/USER_UPDATE, adds the warning card and DevTools toggle in plugin settings and wires toolbarDevMenu to a header bar DevTools toggle; replacing the native Help (?) toolbar button, warning card inside Phoenix's Experiments tab and dev:// experiment/playground embed patches are missing |
| exportMessages | Saves UTF-8 text and can open the saved .txt file. The contacts button uses the channel toolbar and is not limited to Friends. |
| expressionManager | clones, edits and deletes guild emojis/stickers via modals and REST, adds Clone Emoji, Upload as Emoji and sticker Copy/Open Link to message menus and supports external expressions with Copy ID rows; cloning stickers via multipart upload, forum-tag/image menus and Remove From Recents remain missing |
| fakeNitro | disableEmbedPermissionCheck never read, the embed permission notice needs an async confirm before send which the sync send hook cannot wait for; APNG stickers not converted to GIF (only the first PNG frame decodes); nitro client gradient themes and custom app icons not unlocked; picker unlocking of locked emojis/stickers unclear; fake emoji/sticker transform only on live MESSAGE_CREATE/UPDATE, not loaded history; fake notices on transformed items missing; GIF sticker upload goes through a link instead of an attachment |
| fakeProfileThemes | encodes and decodes 3y3 bio colors with nitroFirst support, color pickers and Copy 3y3 in plugin settings and a profile section card showing decoded colors; native profile card background recoloring and inline profile editor Copy 3y3 button remain missing |
| fastDeleteChannels | holding keyBind with reqCtrl/reqShift/reqAlt lets a single left-click on a keyed channel row delete it immediately, alongside the context menu confirm fallback; inline trash icon overlay on channel rows and non-x64 keybind support remain missing |
| favEmojiFirst | favorite emojis are not put first in emoji autocomplete (the plugin namesake); aliases are not offered in autocomplete, only expanded on send/edit; Set alias menu gets no clicked emoji from the menu context so it cannot label or place the row per emoji like upstream |
| favoriteAnything | adds per-attachment favoriting when attachmentId is provided, expression picker Favorites tab and automatic Discord URL refresh, stored locally in DataStore instead of the synced Discord favorite GIFs protobuf; localThumbnails, inline per-embed star buttons and filtering favorites out of the GIF tab remain missing |
| fileUpload | uploads local files from the attachment menu and re-hosts message/image URLs via Catbox, Litterbox, 0x0, tmpfiles, temp.sh, GoFile, Zipline, Nest, E-Z Host, PixelDrain, Buzzheavier, Filebin and ShareX (JSON and multipart), with auto-copy and chat input insertion; S3, WebDAV, Encrypting.host, PixelVault, draft attachment interception, paste auto-upload, progress bar and APNG-to-GIF remain missing |
| findReply | steps through multiple replies with Previous, Next and Close controls in the channel toolbar and fetches replies after the target when uncached; hideButtonIfNoReply only knows cached channel messages so older messages still show the button |
| fixImagesQuality | only rewrites proxy URLs in live MESSAGE_CREATE/UPDATE, not history loaded over REST; image modal original resolution not handled; freeze (animated=false) when unfocused not kept; unclear whether Phoenix keeps the rewritten URL or re-adds its own size params |
| flattenCopyServerInfo | flattens exposed Copy Server Info submenu children into the server context menu and falls back to inline Copy Server ID, Name and Link rows when native submenu children are opaque; live native submenu check needed |
| folderNotificationSettings | adds Mute Folder, Unmute Folder and Folder Notifications (All Messages, Only @mentions, Nothing, suppress @everyone/@role) to servers inside a folder using REST guild settings updates; direct folder header menu integration remains missing |
| followVoiceUser | moves by sending raw gateway op 4 instead of Phoenix voice channel selection, unclear whether Phoenix actually connects audio in the new channel (docs/plugin-api-needs.md marks it untested) |
| frequentQuickSwitcher | tracks channel visits locally and opens a searchable top-20 frequent channels switcher via Ctrl+Shift+K, header bar button or toolbox; replacing Phoenix's native Ctrl+K quick switcher results and reading Discord's synced guildAndChannelFrecency proto remain missing |
| friendCodes | lists, creates, copies and revokes friend codes through a modal, header bar button, toolbox action and plugin settings using /users/@me/invites; embedding directly inside Phoenix's native Add Friend tab remains missing |
| friendTags | manages tags, user context menus and opens a &tag switcher modal from the toolbox or header bar to open tagged users' DMs and profiles; filtering inside Phoenix's native Ctrl+K quick switcher remains missing |
| gameActivityToggle | does not change the synced showCurrentGame user setting, only filters game activities from this client presence, so other clients and the Discord setting are unaffected |
| ghosted | ghost icon is a nickname icon on the author instead of on the DM list entry and never shows for group DMs; ghosted users list is a text confirm dialog with only Clear All, no per DM clear button or click to open the DM |
| gifMaker | Make GIF resizes, captions and exports the first supported message image attachment. Three system font families. No Google Fonts, speech bubbles, video, embeds, GIF picker, image menu, edited preview or send |
| githubRepos | profile section is a generic button shown for every user instead of a repo preview with language icons; no GitHub profile tab |
| globalBadges | No CSP allow host notice. Needs Tested: round icons, both badge copy actions and the server invite modal |
| guildPickerDumper | emoji and Lottie sticker URLs use cdn.discordapp.com instead of the media proxy |
| hideAttachments | hidden messages fetched from history after start are not re-hidden (only cached messages and MESSAGE_CREATE or UPDATE are stripped); messages outside the cached last 50 of a channel show the button even without media |
| hideChatButtons | Detects disabled Send. Windows and Linux arm64 need live verification. Other native actions keep the toggle visible |
| hideMessages | Hide DM does not remove the DM from the DM list, it drops new messages and typing in it instead; no show or hide hidden DMs toggle by the Direct Messages header; hidden messages remain as a [Hidden Message] placeholder instead of disappearing; Hide DM still shows on pinned DMs when PinDMs is on |
| hideServers | hiding strips the guild from READY so it only applies after a reconnect and unloads the whole server instead of hiding its icon, unhiding also needs a reconnect; folder row shows on servers inside a folder since the menu context has no folder; server list indicator opens a text dialog without per server unhide buttons |
| hopOn | your own matching messages never trigger the URL, upstream triggers on them |
| iconViewer | no function search, preview modal or about component. Toolbox opens the tab in a modal |
| ignoreActivities | no toggle button on embedded activities in the app launcher; registered game menu context has no clicked game so the row cannot be the upstream Enable Activity checkbox and falls back to a picker of current activities; Import CustomRPC reads the live presence or clipboard instead of the CustomRPC app ID; does not re-enable game detection when un-ignoring |
| ignoreCalls | no Ignore button on the incoming call popup to dismiss a single ring |
| iLoveSpam | only clears the spammer flag on gateway events, messages and users fetched over REST (channel history, search, profiles) keep it; unclear whether that is enough for Phoenix to show them |
| imageLink | only rewrites live MESSAGE_CREATE and UPDATE events, messages loaded from channel history or search still hide the link; also edits message content with a zero width space instead of changing rendering |
| inRole | /inrole is a text command that shows a toast with up to 12 names instead of the members modal and has no role picker option; modal rows copy the ID instead of being mentions that open profiles; role menu row cannot see the clicked role so it opens a role picker; does not turn on developer mode for the role menu |
| invisibleChat | uses its own zero width XOR encoding instead of StegCloak, so messages are not compatible with upstream InvisibleChat users; no hidden message indicator in the message content; messages outside the cached last 50 of a channel show the Decrypt button even without a hidden message |
| inviteDefaults | forces the values on every invite create request instead of setting the invite dialog defaults, so changes made in the dialog are overwritten and the dialog does not show the defaults |
| iRememberYou | users are kept in a flat list with only their last server instead of grouped per server; no avatars, click to open profile or View Profile item; capped at 1500 users so older entries are dropped; list lives in plugin settings instead of its own settings tab |
| jumpToTop | jumps by opening a discord:// link through the OS handler, which on Windows and Linux may open normal Discord instead of navigating Phoenix (unclear); button still shows on forum posts and only errors when clicked |
| keepCurrentChannel | does not navigate back automatically, only shows a notice whose Jump button opens a discord:// link through the OS handler (unclear if it reaches Phoenix); current channel is guessed from REST requests instead of channel selection; account switch still goes home |
| keywordNotify | no Keywords tab in the inbox popout, the match log is a text list in plugin settings instead of rendered messages; jump from the log goes through a link (unclear) |
| lastActive | Check channel, thread and user menu labels on hover and at rest for `#aa6746` |
| limitlessScreenshare | only unlocks the stream quality check; no resolution or FPS slider and no custom presets in the stream option or stream settings menus, so maxFPS, maxResolution, roundResolution and the preset lists are edited but never used |
| loginWithQR | no QR image decoding, cannot drop, choose or paste an image of the code, only a typed or pasted login link is accepted; no Scan QR Code entry in the settings sidebar |
| memberCount | no count on the server tooltip, toolTip setting not read; member list shows the guild wide online count instead of the current channel or thread member list count |
| messageBurst | the merged send is cancelled, which per the API leaves a failed message in the chat; replies are not detected (OutgoingMessage has no message_reference) so a reply gets merged into the previous message |
| messageFetchTimer | no hover text on the chat bar button, Phoenix ignores tooltips on custom-drawn chat buttons |
| messageLinkEmbeds | preview is an injected rich embed, not the linked message drawn in chat style; automod embed mode only changes the footer instead of the compact automod style; messageBackgroundColor only sets a fixed embed color |
| messageLogger | edit history modal only from a View Edit History context menu item instead of clicking the edited marker; message menu rows still use context menu items, not patches; edit, reply and other buttons are not removed from the menu of deleted messages |
| messageLoggerEnhanced | logged deleted and edited messages not re-added to chat after a refetch; images not downloaded or cached (only URLs kept), image cache and logs folder not selectable or openable; ignoreMutedGuilds, ignoreMutedCategories, ignoreMutedChannels and permanentlyRemoveLogByDefault declared but not read; no folder entries in the Message Logger submenu |
| messagePeek | no last message preview (author, text, attachment icon) under DM names, no activity fallback; timestamp is a member list decorator after the name, does not tick up between messages; mutes only read from READY and later updates |
| messageTranslate | only messages arriving over the gateway are translated, not history already loaded; no-orig mode cannot replace the message content, translation is shown in an accessory instead |
| middleClickTweaks | middle click paste blocking not implemented, pasteScope not read, pasteThreshold only used as the link open window |
| moreCommands | imgtogif only replies that it is unavailable (needs GIF encoding, so no attachment option either), friendcloud sends a text list instead of an avatar cloud image, uwuEverything setting not read |
| moreUserTags | tags are plain pills, not Discord's own tag component; dontShowBotTag and noAppsAllowed not read (no patch of the BOT tag text); tag settings stored apart from settings.store.tagSettings; permissions only known for members the loader has seen |
| musicControls | Spotify playback controls and polling only on macOS through AppleScript, Windows and Linux fall back to presence data; no song, artist and album context menus (copy name or link, view cover), no volume slider, no lyrics context menu (copy lyric, provider switch) or lyrics modal |
| mutualGroupDMs | no mutual groups tab with count in the profile, list is plain text in a dialog, only the most recent group can be opened, no group icons |
| newGuildSettings | voiceChannels (hide names in voice channels) not read, no Apply NewGuildSettings to Folder menu item (menu context has no folder) |
| newPluginsManager | detects new plugins and setting keys even when disabled. Cards lock required plugins but lack upstream's required group and tooltips. Continue does not restart the client after changes that need it. |
| noBlockedMessages | only gateway MESSAGE_CREATE and MESSAGE_UPDATE are filtered, messages loaded from history are not hidden; thread starter regrouping not done; BlockKeywords ignoreBlockedMessages integration missing |
| noF1 | F1 is only suppressed on macOS through the AppKit sendEvent hook, not on Windows or Linux |
| noMaskedUrlPaste | does not change paste over selected text; only unmasks links whose label is itself a URL on send and edit, a masked link with plain selected text as label is kept |
| noMiddleClickPaste | keeps the middle button release from Phoenix like upstream, unclear whether Phoenix pastes the primary selection on middle click at all, and if it does on press, keeping the release does not stop it; not hidden on Windows and macOS |
| noMosaic | inlineVideo only registers web class CSS, unclear it has any effect on Phoenix, videos not played inline |
| noPendingCount | hides the incoming friend requests themselves (dropped from READY and RELATIONSHIP_ADD) instead of only the count; message requests are turned into normal DMs instead of keeping the requests tab and hiding only the badge |
| noReplyMention | applied at send by rewriting allowed_mentions, so the reply mention toggle does not show the default and a manual toggle is overridden; dmMentionToggle not read |
| noRoleHeaders | native header hook is refused on the current canary build because the row renderer signature changed, so headers likely still show there; the CSS fallback targets web classes |
| noServerEmojis | strips all guild emojis from gateway payloads, which removes them everywhere (picker, rendering) not only autocomplete; currentServer option does nothing |
| noSystemBadge | only the macOS Dock badge is suppressed; Windows taskbar overlay and tray icon badge and Linux badge not handled |
| notificationTitle | does not change Phoenix's own notification; sends a second notification with its own rules that ignore mutes, channel notification settings and window focus, so duplicates are likely; reply title not localized |
| onePingPerDM | repeat messages get the silent flag, which also drops their desktop notification instead of only the sound; alwaysPlaySound plays its own sound on top of Phoenix's instead of only when sounds are disabled; unread state not seeded from read state |
| openInMpv | openOnClick not read, no Open in mpv hover button on video attachments; menu rows open the first media of the message, not the clicked video, since the menu context has no clicked link or image |
| orbolayBridge | disconnect is sent as a raw gateway voice state op, unclear that Phoenix's own voice connection follows |
| partyMode | Typing confetti needs live verification on Windows arm64, Linux arm64 and Intel Mac. No native combo display, sounds or screen shake. Uses printable keys anywhere in Phoenix and a local combo timeout |
| permissionsViewer | no right-click menu on roles and users in the modal (copy role ID, view as role, copy user ID); profile button opens the roles modal instead of the per-permission popout showing which role grants each permission, with its sort toggle and role details |
| pictureInPicture | no picture in picture; the button opens the video in the external browser and copies its URL, loop not applied, button sits in the message popover instead of next to the video download button |
| pinIcon | icon only for pinned messages seen over the gateway or cached at start (50 per channel, 200 total); messages loaded later from history get no icon (unclear) |
| platformIndicators | icons in messages and profiles have no tooltip, colorMobileIndicator does not make the avatar mobile status follow the user status |
| previewMessage | no attachment preview, not on arm64, the button follows the chat input that changed last rather than each one |
| questify | no Quests page changes (tile colors, reordering, tile context menu, saved filters and sort); declared but not read: questButtonMiddleClickAction, makeMobileVideoQuestsDesktopCompatible, preventVideoQuestsPausing, resumeInterruptedQuests, autoCompleteQuestCombinations, hideNonAutoCompletableQuests, newExcludedQuestAlertSound and volume |
| randomVoice | autoStream not read (no screen share on join), no right-click menu on the button (servers, state filters, join settings, parameters), autoCamera only sets self_video in the gateway payload so camera start is unclear, keybinds require Windows or Linux x64 and unmodified binds require known text focus state |
| recentDMSwitcher | no Alt+Tab style overlay (default visualStyle), overlayMode, overlayRowLength, overlayShowAvatars and toastDurationMs not read |
| relationshipNotifier | roles setting and lost-role notifications missing, clicking a friend notification does not open the user profile |
| replaceGoogleSearch | no engine favicons, replacing the native Google row with the selection needs a live check |
| reverseImageSearch | searches the message first image (or last channel image or clipboard) instead of the clicked image, so other images in a multi-image message cannot be searched; no engine favicons |
| reviewDB | no authorize flow (authorize setting renders nothing, token never set), cannot write reviews, no delete, report, vote or block buttons on reviews, no pagination past first page, no User Reviews card in profiles (needs ProfileCollections), blocked users list is read-only (no unblock), ban notification has no Appeal button |
| richMagnetLinks | adds an extra non-clickable embed instead of an inline clickable magnet chip, only applied to live gateway messages so history loaded from the API is not decorated, dn name not plus-decoded |
| richPresence | no migration of old per-plugin settings |
| rpcEditor | edits only the outbound presence update, not the local activity store, so your own client keeps showing the unedited activity (unclear) |
| scheduledMessages | attachments are not scheduled (send hook has no uploads), no phantom messages in chat (only a status button on the latest message for the next item), no reactions on phantom messages |
| sedEnhanced | does not edit the replied-to own message when replying, always targets the last own message |
| sendTimestamps | plain text date input instead of a date picker |
| serverInfo | no click to view the server icon or banner full size, user rows do not open profiles, mutual users tab shows no mutual server icons, owner avatar not clickable; no info icon on the server header menu row |
| showAllMessageButtons | only forces the delete button and hides quick reacts, the rest of the shift-expanded hover bar is not forced (unclear), pin is a plugin popover button rather than the native pin button and shows without checking pin permission |
| showBadgesInChat | badge icons have no hover tooltip (image nodes take none); Nitro badge only shows when the loader knows the author's premium_type |
| showConnections | showOnModal has no effect |
| showHiddenChannels | no hidden channel lock screen (topic, last message, slowmode, allowed users and roles, permission details), channelStyle (muted) not read, lock and eye markers are emoji in the channel name instead of icons, hidden voice channel connected users unclear |
| showHiddenThings | works by faking Moderate Members and Manage Server on every role, so whether timeout icons, the invites paused tooltip and mod view appear is unclear, and it also exposes moderator and server settings controls that upstream does not |
| showMeYourName | names are rewritten into live gateway payloads only (history loaded over REST is not changed); per-name colors (custom, friend, nickname, display, username) not applied; searchAutocomplete, profilePopout, style* hover options, hideDefaultAtSign, ignoreFonts, ignoreEffects, animateEffects, alwaysAnimateEffects and gradientGlow not read; DM list, friends list and Active Now names unclear |
| showRolesInChat | role indicator menu, role settings and menus without a recognized Copy Role ID callback |
| showSongName | overwrites the Spotify activity state with the song name in every presence, so full activity cards lose the artist line instead of only the short status text changing |
| showTimeoutDuration | Tooltip display style shows nothing, inline label is a static snapshot not a live countdown, only added to messages that arrive live (not history), not attached to the timeout icon tooltip |
| silentTyping | the three hide-indicator options are not per location, any of them drops the whole TYPING_START event so indicators vanish everywhere (chat bar, member list and DM list together); textarea menu is hooked on x86-64 only |
| snowfall | Overlay needs live verification on Windows arm64, Linux arm64 and Intel Mac, image mode uses the text flake, no rotation, limited to 512 flakes |
| songSpotlight | no authorization with the Song Spotlight API, your songs are saved locally only and never uploaded so others cannot see them; profiles show a button that opens a text list instead of song cards with art and inline previews; no Song Spotlight tab in the full profile modal |
| sortFriendRequests | showDates does nothing (only registers CSS, no dates on requests); sorting works by reordering the READY relationships payload, whether Phoenix keeps that order is unclear |
| splitLargeMessages | no bypass of the client message length check or long-text-to-file conversion, so whether oversized messages reach the send hook is unclear; unsent parts go to the clipboard, never back into the chat box |
| spotifyCrack | no free listen along (Spotify premium spoof missing); auto-pause block relies on the Discord REST hook seeing Spotify player pause calls, which is unclear |
| startupTimings | no Server Trace section (READY _trace) |
| statusPresets | presets can only be created and applied from the plugin settings page; no presets submenu on Set/Edit Custom Status in the status menu, no Keep button in the custom status modal |
| stickerBlocker | only scrubs stickers from live gateway messages, stickers in fetched message history still show; expression picker item cannot see the hovered sticker so it depends on a sticker id value (unclear) |
| stickerPaste | sticker is not inserted into the chat box, it is staged invisibly and attached to the next sent message |
| streaks | streak badge in messages has no day streak tooltip (row and icon nodes take none) |
| superReactionTweaks | superReactByDefault does not set the picker default, it turns every reaction PUT into a super reaction; play limit strips burst from incoming reactions instead of skipping animations, so they show as normal reactions (unclear) |
| supportHelper | debug info lacks the client version, release channel, build date, last crash reason and the activity sharing, link embeds, dev build and outdated checks; no contributor DM warning card, no unsupported install or outdated build guards on support messages, no update prompts; plugin list file upload not checked live |
| talkInReverse | toggle starts enabled on every start, upstream starts disabled |
| textReplace | rules for others messages only apply to live gateway messages, not to fetched message history |
| themeLibrary | name search shows up to 50 themes, no filters, previews, install, likes, info modal or authorization flow. Toolbox opens the tab in a modal |
| tidalEmbeds | no in-message playable TIDAL player, a button opens the embed in the browser; native TIDAL embed only replaced on live gateway messages |
| timezones | Set Local Timezone has no timezone picker, it only takes a timezone from the clipboard or the system timezone; message header time has no hover tooltip with the full date; profile time is a profile section button with a dialog instead of the time drawn on the banner |
| title | window title prefix only applied on macOS (NSWindow setTitle hook), nothing on Windows or Linux |
| toastNotifications | the toast shows the author, place and plain text body with the avatar instead of the rendered message under a server or group icon header; right click dismisses without marking the message read; clicking does not open a voice channel's chat |
| toggleVideoBind | Camera toggling needs live verification on Windows and Linux arm64. The bind can't be a right-side modifier (ShiftRight, ControlRight, AltRight, MetaRight), Pause, CapsLock, PrintScreen, ContextMenu, NumLock, ScrollLock or a numpad key, the keyboard API has no code for them |
| toneIndicators | no inline tooltip on the indicator text, meanings shown as a message accessory instead; only live gateway messages are handled, not fetched history |
| translate | the Translate context menu row translates the whole message, not the selected text |
| unindent | received code blocks only unindented on live gateway messages, not in fetched history |
| universalMention | no users added to the mention autocomplete, typed @name is only rewritten to a mention on send |
| urlHighlighter | pattern colors not applied, matching URLs are only underlined or bolded via markdown; only live gateway messages are processed, not fetched history |
| userMessagesPronouns | pronouns only added to live gateway messages, not fetched history; falls back to PronounDB lookups instead of the Discord profile pronouns (unclear) |
| userVoiceShow | no indicator in the friends list; profile indicator is a button under Member Since instead of an icon by the nickname; tooltip only names the channel, no list of users in the channel; click opens a dialog instead of open channel and double click join |
| validReply | only replies in live gateway messages are hydrated, replies in fetched history still show could not be loaded; deleted referenced messages are not marked deleted in the reply |
| validUser | only mentions in live gateway messages are hydrated, not fetched history; no fetch on hover; fetched users get no profile fill-in (badges, banner, accent color, premium) |
| vcDoubleClick | requires a cached voice or stage channel and the native join check. Other joins keep Phoenix's normal behavior. |
| vcNarrator | voice is a free text field instead of a picker of installed voices; no warning when no or no English voices are installed |
| viewIcons | no click to open on profile avatars, banners and DM or group DM header icons; images show a link dialog instead of the image modal |
| viewRaw | code blocks have JSON colors and full copy buttons, but text cannot be selected |
| voiceButtons | no local mute or local deafen for other users, only server mute with permission; muteSoundboard and disableVideo not read; buttons are a member list header row, not per user buttons in the voice list; Chat opens a discord.com URL externally; showButtonsSelf hide vs disable not distinguished |
| voiceChannelLog | no play or download buttons on soundboard log entries, soundboardFileType and soundboardVolume not read |
| voiceMessagesInBackground | native voice message player is not kept playing across chats, playback starts from a separate popover button; mini player has only play and pause, no seek bar, speed cycle or stop button; playback rate not synced from Discord |
| voiceRejoin | rejoin only queues a raw op 4 voice state on the gateway, whether Phoenix then connects voice audio is unclear |
| waitForSlot | join when a slot opens only queues a raw op 4 voice state on the gateway, whether Phoenix connects voice is unclear |

### Stubs

| Plugin | Missing |
| --- | --- |
| f8break | metadata only, F8 does not pause the client |
| fixCodeblockGap | only registers web CSS for pre/br elements, unclear whether the Phoenix CSS engine has such elements; markdown parse rule that swallows the newline after a codeblock not changed |
| fixSpotifyEmbeds | volume is applied through the audio processor, which per equicord.d.ts covers plugin audio and Discord sounds, not Spotify embed playback; unclear whether Phoenix embed audio passes through it |
| fullSearchContext | search results do not get the full message context menu, port only adds Copy Author ID to the normal message-actions menu; unclear if Phoenix search results open that menu |
| fullVcPfp | only registers web CSS for data-selenium-video-tile selectors that no Phoenix surface exposes, voice tiles do not get full avatars; speaking avatar variant not used |
| gifCollections | collections never appear in the GIF picker so saved GIFs cannot be browsed or sent; no rename, move, collection or gif info, remove gif or delete collection items; onlyShowCollections and stopWarnings not read; Add To Collection shows on any message with attachments or embeds since the menu context has no clicked image |
| greetStickerPicker | no list of welcome stickers to pick from, the message menu item only sends the default Wumpus sticker or IDs from hidden settings; not attached to the Wave to say hi button; no greet mode radio or Unholy Multi-Greet checkbox submenu |
| homeTyping | name only, home button never shows a typing indicator |
| imageFilename | settings only, no filename or URL tooltip on images |
| imageZoom | no magnifier lens on images, scroll zoom or shift scroll lens size; CSS for a lens class nothing renders; Zoom, Lens Size and Zoom Speed are rows that cycle values instead of sliders; invertScroll unused |
| implicitRelationships | settings only, no Implicit section in the Friends tab, no affinity fetch or sort |
| instantScreenshare | only sends a raw gateway stream create op, the client never captures or sends the chosen source so the stream likely does not work (unclear); streamMedia source, includeVideoDevices and focusDiscord are not read; no Instant Screenshare keybind; auto mute and deafen send a raw voice state op instead of toggling the client mute or deafen; sound and preview settings not applied |
| ircColors | settings only, usernames in chat and member list are never recolored |
| keyboardNavigation | settings only, the hotkey is never listened for and there is no command palette or any of its actions |
| loadingQuotes | settings only, loading screen quotes are never replaced |
| markdownTables | settings only, tables are never rendered and there is no Table or Raw toggle |
| mediaPlaybackSpeed | no playback speed button on voice messages, audio or video embeds; default speeds only go through the audio processor, which covers plugin players and Phoenix sounds, unclear whether any media embed is affected |
| mentionAvatars | only registers web CSS, avatar and role icon helpers are never called, mentions in chat and the input box get no avatars or role icons; showAtSymbol not read |
| messageClickActions | settings only, no single, double or triple click actions on messages and no react emoji picker setting |
| messageColors | only registers web CSS, color codes in messages are never parsed or rendered as text color, block or background |
| messageLinkTooltip | only registers web CSS, no message preview tooltip on links, replies or forwards |
| moreQuickReactions | no implementation, settings only; reaction count, frequent emojis, rows, columns, compact mode and scroll not read |
| moreStickers | only pack import, export and removal in settings; no sticker picker tab or chat bar button, stickers cannot be sent, promptToUpload not read, no GIF conversion, no dynamic pack sets |
| mutedServersActivityBadge | no implementation, activity badge still hidden for muted servers |
| noDevtoolsWarning | no implementation; unclear whether Phoenix has a devtools warning or token hiding to disable |
| noOnboardingDelay | only web class CSS that zeroes animations, unclear it has any effect on Phoenix; the onboarding delay itself is not skipped |
| noProfileThemes | only strips theme fields from gateway payloads; profile themes come from the profile REST response, which is not filtered, so themes likely still show (unclear) |
| normalizeMessageLinks | no implementation, copied message links are not normalized (unclear whether Phoenix ever uses canary or ptb hosts) |
| noUnblockToJump | no implementation, jumping to blocked or ignored users' messages is not unblocked (unclear whether Phoenix gates it) |
| openInApp | settings only, no link interception for Spotify, Steam, Epic, Tidal, iTunes, VRCX or Telegram, no connected account view handling |
| permissionFreeWill | settings only; permission lockout and onboarding checks not bypassed, lockout and onboarding not read |
| petpet | no implementation, no /petpet command |
| pinDms | pins and categories are only stored, the DM list is not reordered or split into categories; no category create, edit, delete or move menu, no collapsible DM section, canCollapseDmSection, dmSectionCollapsed and friendsSidebarGroupDms not read |
| profileSets | only lists stored presets in an alert from a profile button; no settings tab, cannot save, load, update, rename, delete, reorder, export or import presets, no server section picker, no toolbox action |
| quickReply | no access to the reply target before sending, no ctrl+up/down reply or ctrl+shift+up/down edit keybinds, shouldMention and ignoreBlockedAndIgnored not read |
| quickThemeSwitcher | no implementation, no theme cycling keybinds, settings not read |
| quoter | no implementation, no quote image creation from a message, settings not read |
| reactErrorDecoder | no implementation; Phoenix has no React so there are no minified React errors to decode |
| reactionTimestamps | no implementation, no reaction times in the reaction popout |
| remix | no implementation, no Remix image editor, no context menu or upload entry |
| replyTimestamp | only registers a CSS rule, no timestamp is added to reply previews |
| revealAllSpoilers | no implementation, no ctrl-click or ctrl+shift-click spoiler reveal |
| roleColorEverywhere | settings only, nothing reads them; no role colors in mentions, member list headers, voice users, reactors, poll results or message text |
| searchFix | search is a GET request whose URL cannot be rewritten, so offsets over 5000 are blocked with a toast instead of flipping sort order; the body rewrite path never applies to GET; magnifying glass error is avoided but results past 5000 are not reachable |
| sekaiStickers | settings only, no chat bar button, no sticker maker modal, AutoCloseModal not read |
| serverSearch | no implementation, no search button in the server list to open the quick switcher |
| shikiCodeblocks | no Shiki syntax highlighting, no codeblock header with language name or devicon, no copy button; only registers CSS for theme background and foreground colors; tryDiscordHighlighter and ignoredLanguages not read |
| sidebarChat | sidebar is only a header bar panel listing 8 recent messages as text, no real chat view, no sending or live updates; popout just navigates via a discord:// link instead of opening a separate window; popoutAlwaysOnTop not read; no popout header bar button for the current channel |
| themeAttributes | no per element attributes: no data-tab-id on tabs, no data-author-id, data-author-username or data-is-self on messages, no per avatar --avatar-url vars; only sets root CSS vars for your own user id, name and avatar |
| typingIndicator | settings only, no typing indicator on channels or threads, no avatars or dots, no tooltip |
| typingTweaks | settings only, no avatars or role colors in the typing indicator, no alternative several-users formatting, no amITyping |
| unreadBadgeCount | settings only, no unread count badge on channels or threads |
| userpfp | custom avatars are saved but never shown anywhere; UserPFP database never loaded; overrideServerAvatars and preferNitro not read; set avatar only via clipboard URL, no modal |
| usrbg | settings only, no USRBG banners in profiles or voice backgrounds |
| vcPanelSettings | settings only, no volume sliders or device and camera selectors in the voice panel |
| voiceMessages | no recording and no sending of voice messages, no upload of an existing audio file as a voice message; menu item only says native recorder support is needed and toggles noise suppression |
| voiceMessageTranscriber | no transcription, the button only reports that Whisper inference needs a native runtime; no language selection; model, GPU and quantized settings only shown in text; embed only shows cached results |
| whitelistedEmojis | emoji autocomplete is not filtered; instead non whitelisted emojis are stripped from incoming live message text, which upstream does not do; emoji menu item cannot see the right-clicked emoji (menu context has no emoji) |
| whoReacted | settings only, no reactor avatars on reactions, clickableAvatars unused |
| whosWatching | settings only, no spectator list on the screenshare icon or under the stream panel |
| wigglyText | only registers web CSS keyframes, no markdown rule, <~ ~>, ^~ ~^ and )~ ~( text never wiggles; no example in settings |
| zipPreview | ZIP contents are never read or listed, no folder browsing, no file previews or downloads; only shows filename and size and opens the link externally |

### No upstream

| Plugin | Missing |
| --- | --- |
| contributorBadges | no upstream; required plugin adding Vencord and Equicord contributor profile badges from the Devs lists (in upstream this lives in the Badges API, not a plugin) |
| noAccountGate | no upstream; skips the Phoenix No Access screen for accounts not in the client rollout |
| quick-css | no upstream; not a plugin, it is the HTML/JS QuickCSS editor page used by the QuickCSS settings tab |
