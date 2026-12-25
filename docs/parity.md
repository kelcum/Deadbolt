# Parity with Equicord

How the plugins and plugin APIs here compare with Equicord for the web client. Checked by reading the code of both on 2026-12-16, not by running them, so a feature counted as there may still break in Phoenix.

- `parity`: everything upstream has is there.
- `partial`: the main purpose works, the listed features are missing.
- `stub`: name and settings only, or the main purpose does not work.

## APIs

28 at parity, 1 partial. APIs that only need live testing count as parity. Gaps that need React, JSX, a DOM or Electron are left out. Testing notes are also in the [plugin API README](../crates/equicord-loader/src/plugin_api/README.md).

At parity: AudioPlayer, Badges, ChatButtons, Commands, ContextMenu, DataStore, HeaderBar, MemberListDecorators, MessageAccessories, MessageDecorations, MessageEvents, MessagePopover, MessageUpdater, NicknameIcons, Notices, Notifications, PluginManager, ProfileCollections, ProfileSections, ServerList, Settings, SettingsSync, Styles, SurfaceClasses, Themes, UserArea, UserSettingDefinitions, UserSettings.

| API | Gaps and testing notes |
| --- | --- |
| Badges | Needs Tested: round icons, directory placement and clicks on Windows arm64, macOS (x64 and arm64) and Linux x64, signed-in badges without a profile id, name, detail and obtainedAt on the profile tooltip |
| ChatButtons | Check the MessageFetchTimer tooltip on hover. README Needs Tested: hiding and restoring native and plugin buttons on Linux and macOS, and on Windows with CollapsibleUI enabled; hideWhenDisabled on all platforms; action row on Linux and macOS; chat "any" in a thread side pane and a forum channel's post composer; Vencord Buttons submenu on Linux and macOS |
| Commands | ATTACHMENT options and native option values not checked live |
| ContextMenu | Needs Tested: custom label colors, activity and role settings menus, picker and attachment IDs without Copy ID rows, target IDs, and native row IDs and relabeling on Linux and macOS |
| MessageAccessories | Needs Tested: native accessories on Windows arm64 and Intel macOS, Intel macOS row fallback and Linux arm64 when an image is available |
| MessageDecorations | Check MessageLatency on cached rows with a snowflake nonce after changing the threshold, precision or self filter. README Needs Tested: Linux x64 and macOS arm64 |
| MessageEvents | Needs Tested: upload timing with and without reservations, local echo before rewrites, emoji classifications against the client when validation lists are absent, async edits, native click cancellation, clicks on Linux x64 and both Mac architectures, and clicks on links and embeds on Windows x64 |
| MessagePopover | README Needs Tested: Linux x64 and macOS arm64 |
| NicknameIcons | README Needs Tested: native profile rendering on live Linux x64 and Apple Silicon macOS; DM sidebar coverage in Phoenix |
| Notifications | README Needs Tested: icon and image side by side on Linux and macOS; desktop click callback on Windows x64, click and dismiss callbacks on Linux x64 and macOS arm64; toasts in the left corners and hover pause; bottom right and card appearing while Phoenix is idle on Linux and macOS; macOS arm64 desktop notifications; the Linux desktop notification on screen |
| ProfileCollections | README Needs Tested: collections after the profile widgets in the DM sidebar, sections under Member Since |
| ProfileSections | Popout and sidebar placement needs testing on Linux and macOS. Full profile sections opt in with `includeModal` on Windows and Linux x86-64 |
| ProfileTabs | Partial. Windows and Linux x86-64 hook both full profile renderers and reset tab selection on open. Both support square HTTPS images, right-click actions and one scroll area per tab. They leave the native profile intact if click listeners are unavailable. GPUI adds plugin tabs beside the native tabs. Leyline adds a row below them and a Profile button to return from plugin content. Placement, switching, light profile contrast, images, menus, scrolling and reopening need live checks. macOS arm64 has offline locator coverage only. |
| ServerList | README Needs Tested: Questify selected state while its list is open; rail face icon tiles on macOS arm64; Windows arm64 and Linux arm64 not checked. Check nudgeOnClick on press and release. |
| SurfaceClasses | box-shadow in style draws on userArea on Windows x64, not seen on membersList or channelList, not checked on Linux and macOS |
| Themes | popout windows should get theme CSS through the shared hooks, not checked live |
| UserArea | README Needs Tested: orangeGlow; removeButtonTooltips on Linux and macOS |
| UserSettingDefinitions | same as UserSettings |
| UserSettings | README Needs Tested: updateSetting in a live client, whether Phoenix follows the change, and merging partial USER_SETTINGS_PROTO_UPDATE events. No useSetting (React hook) |

## Plugins

Of 364 plugins, 101 are at parity, 236 are partial, 24 are stubs and 3 have no upstream.

### At parity

accountPanelServerProfile, addAttachments, advancedPermissions, altKrispSwitch, alwaysAnimate, alwaysExpandProfiles, alwaysExpandRoles, alwaysTrust, animalese, anonymiseFileNames, atSomeone, autoDndWhilePlaying, autoJumpToMessage, autoZipper, baseDecoder, betterGifPicker, betterUploadButton, biggerStreamPreview, blockKrisp, bypassPinPrompt, bypassStatus, cleanerChannelGroups, clearURLs, clickableRoles, clientTheme, collapsibleUi, colorSighted, copyProfileColors, copyUserMention, copyUserURLs, customCommands, customSounds, dontRoundMyTimestamps, duplicateCategory, equissant, fixFileExtensions, fontLoader, forceOwnerCrown, friendInvites, friendshipRanks, gifPaste, googleThat, guildPickerDumper, hopOn, husk, idleAutoRestart, ingtoninator, jumpTo, keyboardSounds, messageFetchTimer, messageLatency, messageNotifier, micLoopbackTester, moyai, musicRichPresence, neverPausePreviews, noNitroUpsell, noPushToTalk, noRoleHeaders, noRPC, notificationVolume, noTypingAnimation, overrideForumDefaults, pauseInvitesForever, pendingFriendRequest, pingNotifications, plainFolderIcon, polishWording, quickMention, readAllNotificationsButton, repeatMessages, replyPingControl, saveFavoriteGIFs, secretRingTone, serverListIndicators, showMessageEmbeds, showResourceChannels, signature, silenceUsers, silentMessageToggle, songLink, spotifyShareCommands, statusWhileActive, steamStatusSync, stopAutoUnread, streamerModeOnStream, streamingCodecDisabler, talkInReverse, translatePlus, triviaAI, unitConverter, unlimitedAccounts, unlockedAvatarZoom, unsuppressEmbeds, voiceChatUtils, voiceDownload, voiceJoinMessages, voiceStats, volumeBooster, writeUpperCase, xsOverlay.

### Partial

| Plugin | Missing |
| --- | --- |
| bannersEverywhere | member row playback and multi-account refresh need live verification |
| betterActivities | Timed activities have a playback bar and clock on artwork tooltips and extra profile cards. Progress updates on render. Icons without art have text tooltips. hideTooltip covers role popouts. Extra cards lack native actions. Outside Windows x64 the first activity stays above the carousel. |
| betterAudioPlayer | Play with Visualizer opens a separate player with pause and resume. Compressed files need FFmpeg. Its analysis covers the first ten minutes. The inline Phoenix player is unchanged. |
| betterBackreading | Chat button selects the opening mode. Custom counts apply to history GET routes with an explicit limit in the URL. Saved modes fall back to unread or latest cached IDs. Missing scroll history, preload distance, buffer, trim guard and earlier Jump to Present. |
| betterBanReasons | Copy a preset or custom text from the user menu and paste it into Other. Saved deletion durations apply to matching reasons. No direct native selection or default text mode in Phoenix. |
| betterBlockedUsers | Search by name or ID, copy names and open profiles from plugin settings. Native list search, profile prompt handling and merging hidden groups remain. |
| betterCommands | autoFillArguments is unused. /refresh fetches the channel, guild and selected application or user indexes. Phoenix cache refresh is unverified. |
| betterFolders | closeOthers, closeAllFolders, closeServerFolder and forceOpen use native folder actions. Expansion tracking starts when the hooks load. Missing sidebar, sidebarAnim, closeAllHomeButton, keepIcons and showFolderIcon. |
| betterForwards | Footer actions open the original message or a separate server preview using cached or public data. Missing native hover popouts, dontFollowForwards, selfForward and the attachment and embed picker. The resend hook only handles requests that reach it. |
| betterGifAltText | Updates live and loaded messages, including forwards. GIFV embeds use titles. Native alt text in the image modal is unverified. |
| betterImageEditor | Import originals and reopen crops in plugin settings. Zoom, position and quarter turns persist after export. Phoenix's own editor does not expose the original picture or shelf. |
| betterInvites | Shows the inviter, relative expiry tooltip, server details and accessible cached channels. Missing non-member browsing of discoverable servers and integration into the native invite card. |
| betterMutualServers | Requests missing members and adds the join date, two highest roles and remaining count to the native server name. Role colors and the overflow tooltip are missing. |
| betterPlusReacts | Resolves custom emoji and Phoenix Unicode shortcodes on send. Autocomplete after multiple plus signs is unverified. |
| betterPollDetails | Enables native counts before voting. The fallback shows counts and percentages for text and emoji answers, including forwarded polls. Native percentages and hiding the tertiary action remain unverified. |
| betterRoleContext | Single-action menus can identify a cached role by its Copy ID callback in other languages. The guild ID alone cannot distinguish @everyone. Member list headers, native role settings and menus without a recognized role ID still need work. |
| betterRoleDot | Copies profile dot colors when either option is on. bothStyles adds a clickable member list dot for cached roles. Does not force name colors or handle standalone accessibility dots elsewhere. |
| betterSearch | Translates ten filters in native guild and channel search parameters. Missing search bar suggestions and filter chips. The separate POST search path is unchanged. |
| betterSessions | Shows local timestamps in Devices. The separate dialog includes custom names, NEW labels, device icons and timestamp tooltips. Missing native rename controls and platform-specific brand badges. |
| betterSettings | The cog menu has submenus for active plugin settings, QuickCSS and local themes. Native English rows stay grouped by separators with Log Out last. Missing native section submenus and fade controls. Preloading reads user settings and themes only. |
| betterTimeMention | The chat bar clock offers eight formats, including short date and time with seconds for second-based durations, and labels nearby days. Missing native autocomplete. Send and edit use default formats for unconverted expressions. |
| betterYoutubeEmbeds | Rewrites YouTube player URLs on live and loaded messages and expands each video description separately below the message. Ad filtering, Watch Together and blocked player recovery are missing. |
| blockKeywords | Ignore mode drops matching gateway events and hides matching history rows. Otherwise messages pass through and get a click-to-reveal row. Missing grouped counts. Native unread bar behavior remains unverified. |
| blurNsfw | Applies spoiler filenames to live and loaded media, including forwards based on the destination channel or thread parent. Native obscuring requires a click to reveal. The configured amount only toggles the blur. |
| callTimer | Loads cached connection times, tracks DM call creation and deletion, and shows timers in the user area, member rows and profiles. Native voice rows, hover cards and extra guild subscriptions are missing. |
| channelBadges | Toolbar badges respect type visibility, inherit thread NSFW status and show priority-aware tooltips. Channel list badges are missing. |
| channelTabs | Uses Phoenix's tab bar and adds per-account bookmarks, folders and unread counts. Reconciles bookmark mentions and saved counts with read positions on reconnect. Native tabs lack custom presets and placement. |
| characterCounter | Shows selection length, draft length and the account limit in the main composer. Keeps the selection count across color and account updates. Selection requires the editor hook. The native upsell is unchanged. |
| cleanChannelName | Keep Original Name refreshes cached channels and leaves intentional renames alone. Other channels still show the cleaned name in the edit dialog. Saving it unchanged preserves the original when known. |
| clientSideBlock | Hides blocked history rows and strips media, stickers, polls and forwarded snapshots from blocked reply previews. Voice filtering drops the voice state. The channel, mutual friends and blocked count bar can remain visible. |
| clipsEnhancements | Matches the clip title or filename without the video extension against playing activities. Respects manually selected games. Native capture durations, resolutions, frame rates and the settings shortcut are missing. |
| clipUpload | Imports game and participant IDs from the clip footer without replacing manually entered IDs. Supports compatible MP4 and M4V files up to 32 MiB from the attachment menu. No transcoding or upload button inside previews. |
| commandPalette | Supports navigation, Discord actions, plugin controls, calculator, custom commands and DMs. Shows the current status and distinguishes friends by username. Settings shortcuts target Equicord pages. Native Discord settings routes and live navigation need verification. |
| consoleJanitor | Filters plugin console levels, named loggers and noisy messages. Phoenix and host logs are unchanged. |
| consoleShortcuts | Uses the selected channel, guild and message stores and supports store lookup. Browser debugging and Webpack helpers are unavailable. |
| contentWarning | Checks text, reply previews, polls, embeds, attachment names and descriptions, and forwards. Covers whole rows with a hover or click placeholder. Native blur is missing and the first render can precede filtering. |
| copyEmojiMarkdown | Copies selected Unicode, shortcodes and custom emoji markup. A custom shortcode resolves only when the message has one matching emoji. The picker still needs a cached guild emoji and a native emoji ID. |
| copyFileContents | Adds per-file buttons and a file picker for messages with several text files, including forwards. Each copied file shows a checkmark and ignores repeat clicks for two seconds. The native preview modal lacks a copy button. |
| copyStatusUrls | User and activity menus copy links and fetch missing button URLs on demand. Right-click handling requires a native button ID with the activity ID and index and a unique cached activity. The button format was located offline on Windows and Linux x86-64. Pointer delivery still needs a live check. |
| crashHandler | Closes failed plugin dialogs and shows at most one notice per plugin per second. Home opens on click. Native crashes and other client state are outside this recovery path. |
| cursorBuddy | Supports Oneko colors and idle animations, directional sprites, gradual horse fading and idle roaming. Horse window shake is missing. Overlay rendering needs live checks on Windows arm64, Linux arm64 and Intel Mac. |
| customFolderIcons | Edit an HTTPS image URL and size from a server in the folder. The native rail uses the folder color at 40% or full opacity, with a neutral fallback for solid icons. Direct folder menu support is missing. Live rendering needs verification. |
| customIdle | Delays or disables auto-idle and can hold the idle status until confirmed. These changes preserve the phone notification flag. A shorter timeout cannot make Phoenix report idle earlier. |
| customRPC | Includes toolbox actions and preview. Disabled profile edits stay local. Late asset results only refresh the selected activity if it uses that image. Your own buttons appear in a profile section outside the native activity card. |
| customStatusTimeouts | The account menu combines 15 minutes, 1 hour, 8 hours, 24 hours and 3 days with custom durations. Duplicate times appear once. Forever can go first or last. The native status picker is unchanged. |
| customTimestamps | Formats compact and cozy times on cached messages, including ISO week dates, quarters, day of year and fractional seconds. The clock shows a custom tooltip. Native accessibility labels and inline timestamp tooltips still use Phoenix formatting. |
| customUserColors | Colors cached chat authors and server member names independently of IrcColors. Member and DM lists have clickable color markers. Reply names still use native colors. |
| dearrow | Replaces titles and thumbnails in live messages and history. Restoring a video keeps later edits and thumbnail metadata. Each toggle appears below the message, outside the native embed. |
| declutter | Filters profile cosmetics, DM shortcuts, billing, the gift button and account controls. Styles cover the boost goal and both account layouts. The emoji and profile hooks require Windows x64. Tooltip removal covers plugin user-area buttons. |
| decor | Draws Decor assets over member list avatars and previews selections on your avatar in the picker. Other avatar surfaces, uploads and the in-app authorization flow are missing. |
| directFileDownload | Reuses individual download rows for Discord attachments and groups files without a matching row. The inline download button still uses Phoenix's handler. Files over the fetch limit fall back to the browser. |
| disableCallIdle | The native CallIdleManager hook skips the 180-second disconnect timer. The separate AFK channel move is unverified. |
| disableCameras | Hides other users' video in guild and DM call snapshots and voice updates. Uses gateway states instead of the RTC identify patch. Manually reopening a camera is unverified. |
| discordDevBanner | Renders the configured dev banner with SVG icons above the bottom-left user panel dock. Uses the Phoenix binary ID for {buildHash}, and client version and build number from Windows product metadata or the macOS bundle. |
| downloadAllAttachments | Streams Discord CDN and media proxy files to temporary storage with a 1 GiB combined limit. Saves a single success directly or multiple files as a ZIP. Downloads run sequentially, one batch at a time. |
| draftNavigator | Refreshes draft previews on channel and server changes. Clears live drafts and closes the navigator when the account changes. On arm64, drafts appear once Phoenix writes them to disk. |
| dragFavoriteEmotes | Drag a row before another favorite in the editor, or use the position slider. Save applies the order. Phoenix's refreshed picker has its own drag targets and sorting restrictions. Native picker behavior is unverified. |
| dragify | Drag a member, channel or server into chat to insert a mention, link or invite. Server drops prefer the active, system, rules and updates channels, then channel position. Only keyed native rows are supported. Mouse release events are missing on arm64. |
| editUsers | Supports name colours, member list banners, HTTPS avatar and decoration overlays, gateway cosmetics, shop and user imports and JSON backups. Preferring server avatars leaves the native member avatar visible even without a server image. Custom avatars can cover status indicators. Profile frames, profile banners, REST history and local image uploads remain incomplete. |
| equicordHelper | Support buttons and embed cards require the helper role from the message or guild cache. Equibot component cards work separately. Icons explain required and unavailable plugins. Cards lack dependent plugin names and platform-specific exclusions. The support warning relies on channel selection events. |
| equiTweaks | Styles hide member activity, the adopt-tag prompt and Favorites suggestions. Other server sidebars are unverified. Supports classic notification sounds, own activity links, command index refresh and skipping onboarding. Account standing uses an alert. Autocorrect, camera mirroring, compact role icons, file download buttons, modal animation, JSON gateway, muted voice indicators, expanded badges and GIF typing remain incomplete. |
| exitSounds | Requires a source server and sound ID. Skips playback when deafened and checks the account and channel before a delayed disconnect. Falls back to manual selection when Phoenix omits the sound ID. |
| experiments | Sets the local staff flag on READY and USER_UPDATE. Shows read-only previews of experiment and playground links, including numeric and named treatments. The warning and DevTools button live in plugin settings. The optional toolbar button leaves Help intact. Native warning placement, treatment controls and interactive playgrounds are missing. |
| exportMessages | Saves UTF-8 text and can open the saved .txt file. Copies friends, blocked users and both request lists from the current relationship store. The contacts button uses the channel toolbar and is not limited to Friends. |
| expressionManager | Clones emojis, edits and deletes guild expressions and copies or opens sticker links. Image menus offer cloning when Phoenix exposes the emoji ID and upload for the selected image attachment. Image menus without IDs, forum tags, sticker cloning and Remove From Recents remain incomplete. |
| fakeNitro | Converts Discord CDN emoji and sticker links on incoming messages and through the local message updater for loaded rows. Shows a message-level notice for recent conversions. Loaded rows are unverified in Phoenix. Embed permission confirmation, per-item notices, APNG conversion, GIF attachment uploads, gradient themes and app icons remain incomplete. Picker behavior is unverified. |
| fakeProfileThemes | Decodes 3y3 bio colors with Nitro preference, separates global and server themes and copies the displayed pair from each card. The selected channel supplies the server. Native profile backgrounds and the inline profile editor button remain missing. |
| fastDeleteChannels | Holding the shortcut and moving over a manageable channel draws a trash icon. Only a click inside that icon on the same row requests immediate deletion. The context menu asks for confirmation. Thread row IDs, live overlay placement and non-x64 shortcuts are unverified. |
| favEmojiFirst | Alias menus use the selected emoji ID when available and offer multiple choices on messages and forwards, with cached custom favorites first. Aliases can be edited in settings and expand on send and edit. Native autocomplete still lacks favorite ordering and alias suggestions. |
| favoriteAnything | Adds a star for each distinct HTTPS media embed below messages and forwards. Supports individual attachment favorites, an expression picker tab and Discord URL refresh. Favorites stay local. Synced GIF favorites, local file thumbnails and GIF tab filtering are missing. |
| fileUpload | Uploads local files and re-hosts media links, including PixelVault and Encrypting.host. HTTPS WebDAV uploads request no overwrite and stay on the selected server without fallback. Nextcloud and ownCloud create a read-only public share. Generic WebDAV returns the file URL. S3, draft interception, paste auto-upload, progress and APNG conversion remain missing. |
| findReply | Checks cached replies on hover even for older messages without an author. With the hide option off, a click can fetch up to 100 later messages. Previous, Next and Close are in the channel toolbar. Switching channels cancels pending jumps. |
| fixImagesQuality | Rewrites Discord attachment proxy URLs in live messages and cached history on render, including embeds, replies and forwards. Preserves explicit animation freezes in optimized mode. Focus changes and the image modal have no hook. Final Phoenix image sizing is unverified. |
| flattenCopyServerInfo | flattens exposed Copy Server Info submenu children into the server context menu and falls back to inline Copy Server ID, Name and Link rows when native submenu children are opaque; live native submenu check needed |
| folderNotificationSettings | Server menus inside a folder offer bulk mute, notification level and mention suppression. Reads cached server settings on enable and refreshes on reconnect. The folder header menu still lacks a folder ID. |
| followVoiceUser | Tracks friend moves, ignores duplicate states and only leaves a shared channel. Resets on READY or lost friendship. Uses gateway op 4. Phoenix audio selection remains unverified. |
| frequentQuickSwitcher | Ranks up to 20 matching channels by synced usage counts with local visits for missing entries. Ctrl+K and Ctrl+Shift+K outside text inputs open the plugin modal. The header button and toolbox also open it. Native result rows are unchanged. |
| friendCodes | Lists, creates and revokes friend codes in settings and a modal opened from the header or toolbox. Open panels share updates and show copy confirmation on the selected code. The native Add Friend tab has no embedded panel. |
| friendTags | Search &tags in FrequentQuickSwitcher or the standalone tag picker. Results include friends and DM contacts. The standalone picker also opens profiles. Phoenix's native switcher has no tag filter. |
| gameActivityToggle | The user area button and Windows toolbox checkbox reflect and update the synced game activity setting. Right-click the panel button for Spotify accounts. |
| ghosted | DM icons follow question edits. Deleting the latest DM rechecks the previous cached message. The filtered list opens DMs and clears individual entries or all entries. Group DM placement still needs a live check. |
| gifCollections | Image menus target the selected attachment. Collection covers and rows use video thumbnails when available and keep the original sharing link. The browser supports sending, inserting with GifPaste, rename, move, copy, remove and delete. No video playback or inline collection context menus. |
| gifMaker | Message and image menus support image attachments, direct HTTPS GIF links and embedded images. Speech bubbles use sliders. Preview shows the first edited frame. Missing video, Google Fonts, GIF picker editing and the upload prompt. |
| gifProviderSwitcher | The picker searches selected providers. `/tenor` opens a result list and inserts the selection into the original draft. Native inline command results and migration from TenorGifSearch are missing. |
| githubRepos | A linked GitHub account adds a tab that loads up to 30 public repositories per group on selection. The organization selector shows avatars and counts, sorts by count or name and wraps across rows. Failed loads can be retried in the tab. The tab and popout dialog share repository cards with language icons. Language labels and star counts are optional. Remote SVG display needs a live check. |
| globalBadges | Each HTTPS endpoint has its own cache. Blocked clients and client filters apply to both saved and fresh badges. Round icons, copy actions and the server invite still need live checks. |
| greetStickerPicker | The message menu opens a picker with six welcome stickers. Single and multi-greet selections stay separate. Empty selections disable Send and messages marked deleted cannot be greeted. The native wave button is unchanged. |
| hideAttachments | Reapplies saved choices when history loads. Show Media uses a saved snapshot even after the message leaves the cache. Without a snapshot, failed fetches leave the message hidden for retry. |
| hideChatButtons | Detects disabled Send. Windows and Linux arm64 need live verification. Other native actions keep the toggle visible |
| hideMessages | Targets DM rows by channel ID and adds a header toggle to reveal them. Messages and typing continue to arrive. Pinned DMs are skipped with PinDMs enabled. Row spacing needs a live check. Hidden messages still have a placeholder. |
| hideServers | hides guild tiles without filtering session events. The indicator and settings restore individual servers or groups. Folder actions use a member server's menu. Empty folder shells and Quick Switcher results are not filtered. Live rail layout unverified |
| homeTyping | Shows three animated dots over Home for DM and group typing. The overlay and Home click target need live verification. |
| iconViewer | Searches native icon names and previews sizes with a native color menu or custom hex colors. No function search, CSS variable browser or image export. |
| ignoreActivities | Settings can toggle current applications by ID and import the selected CustomRPC profile. The launcher lacks a toggle. Registered games need an ID from the menu. Executable path matching and re-enabling game detection are missing. |
| ignoreCalls | Ignore This Call and both longer ignore options in the DM or group menu stop the current ring locally. The incoming call popup still lacks the button. |
| iLoveSpam | Clears the flag on gateway events including merged members, presences and voice states, and on cached messages when history loads. Search, profiles and uncached history still need a native flag check. |
| imageFilename | The image menu shows and copies the selected attachment's filename or URL. The message hover menu lists all images. Direct image hover tooltips are missing. |
| imageLink | Keeps media links visible with a zero width space on live messages, edits with matching cached embeds and cached history. Search and older history need a native rendering change. |
| imageZoom | Image menu opens a clipped preview with position buttons and sliders. Wheel zoom and Shift-wheel sizing use x64 input events while the preview is open. Preview size caps at 480px. Cursor tracking and nearest neighbour filtering are missing. Needs live verification. |
| implicitRelationships | Searchable settings tab with affinity sorting, native cached names and on-demand member lookup in shared servers. The Friends section is missing. |
| inRole | The command and role menu show cached members with nicknames and user mentions. The role menu depends on Phoenix exposing the role ID and developer mode is left unchanged. |
| invisibleChat | Shows a hidden message indicator and Decrypt only for recognized content. The local encoding remains incompatible with upstream StegCloak. |
| inviteDefaults | Fills missing fields and replaces the standard seven day, unlimited, permanent membership combination on submission. Skips targeted, scheduled event and flagged invites. Cannot distinguish an explicit choice of the standard combination. The dialog still shows Phoenix defaults. |
| iRememberYou | Groups users by server with avatars, profile actions and search. Includes replies without a channel ID and skips forwards. The list is in plugin settings. Initial collection matches upstream's 1000 members per owned server. |
| ircColors | Colors cached message authors and guild member names. Preserving role colors affects only plain member names when the renderer exposes a verified color tag. Native colors need live verification. |
| jumpToTop | Uses native Phoenix navigation and skips forum posts. Requests the first message before jumping. The fallback to the channel ID still needs live verification. |
| keepCurrentChannel | Restores the last selection on startup and account change, including guilds, DMs and threads loaded after READY. Favorites fallback and live account switching need verification. |
| keyboardNavigation | The palette searches settings, plugins and servers. It opens Quick CSS and the settings folder, and shows update checks in the Updater tab. Server deep links need live verification. |
| keywordNotify | Match history in settings has pagination, timestamp ordering, matching embed text and message jumps. The inbox tab and native message cards are missing. |
| lastActive | Searches the selected conversation and skips surrounding messages. Check channel, thread and user menu labels on hover and at rest for `#aa6746`. |
| limitlessScreenshare | Settings support sorted resolution and FPS presets. The stream menus still lack sliders and preset selection, so they ignore these values and rounding. |
| loadingQuotes | The native loading screen can mix Discord tips, plugin presets and custom quotes. Event quotes are not distinguished, so replaceEvents has no effect. Live startup needs verification. |
| loginWithQR | no QR image decoding, cannot drop, choose or paste an image of the code, only a typed or pasted login link is accepted; no Scan QR Code entry in the settings sidebar |
| markdownTables | Aligned tables below messages support per-table Raw toggles, bold cells and timestamps. Horizontal scrolling needs live verification. Missing inline replacement and mixed formatting. Skips spoiler messages and caps previews at 256 cells. |
| mediaPlaybackSpeed | Voice and audio attachments use the plugin player. Click the rate for a picker from 0.25x to 3.5x or adjust in 0.25x steps. Native embed controls and video playback speed are unchanged. |
| memberCount | The member list uses thread membership and presence updates, then channel groups or the guild count. Thread counts need live verification. Server tooltips are missing. |
| mentionAvatars | User avatars and role icons appear below messages. Partial mentions fall back to cached server nicknames and avatars. Plugin modal mentions use native avatars. Missing inline chat and composer icons and animated hover. Previews skip spoiler messages and show up to 20 distinct mentions. |
| messageBurst | Queues edits per message so a delayed update cannot drop later parts of a burst. Replies, uploads, stickers and TTS stay separate. Cancelling a merged send can still leave a failed message in chat. |
| messageClickActions | Click actions include copying, quoting, reacting, pinning, deleting and opening existing threads. Both reaction settings search Phoenix aliases and cached server emoji. Missing native edit, reply and thread creation, selected-text quotes and emoji category browsing. |
| messageColors | Hex, RGB, RGBA and HSL previews support text, background and block modes below the message. Missing inline rendering. Skips spoiler messages and caps previews at 24. |
| messageLinkEmbeds | Compact and rich previews show up to ten distinct Discord media images, skip spoiler attachments and link to the source. Rich previews support optional backgrounds. Missing nested previews and full message formatting. |
| messageLinkTooltip | Hover icons below messages preview links, replies and forwards. Missing messages load on hover with two retries for network or server errors. Auto layout follows compact mode. Missing inline hover targets and full message rendering. |
| messageLogger | Clearing a DM log affects only that channel. A separate clickable edited marker opens history even with inline edits disabled. Phoenix's own edited label is unpatched. Deleted message menu filtering depends on English labels. |
| messageLoggerEnhanced | Logs preserve multiline edits and respect mute filters and permanent removal. Image and video searches include embed media recorded with new logs. Missing chat restoration after refetch, local image downloads, folder selection and folder menu entries. |
| messagePeek | DM rows show cached message previews below names, minute timestamps and activity after an hour. Hide Muted reads existing DM and group chat mutes at startup. Missing uncached history fetches and rich activity rendering. |
| messageTranslate | Translates visible history. Up to 32 cached messages can show text replacements at once. Other rows use separate translations. Subtext lacks Discord formatting. |
| middleClickTweaks | The editor paste hook respects the time limit. Focus mode needs the x64 Windows or Linux focus locator. Pasting outside the editor is unpatched. |
| moreCommands | imgtogif and friendcloud save local GIF and PNG files. Missing a draft upload prompt and the uwuEverything setting. Avatar clouds are limited to 100 users. |
| moreQuickReactions | The message menu and hover button open a configurable reaction grid. Uses favorites or session usage. Missing native inline replacement and Discord's full frequency ranking. |
| moreStickers | A chat bar picker browses imported packs and recents. Uploads PNG or decoded GIF frames. Drafts use links. Missing the native picker tab, APNG animation, pending replies and dynamic pack refresh. |
| moreUserTags | Uses custom badges, saved tag labels and message roles when guild membership is uncached. APP hiding and BOT replacement target message headers only. Native visibility still needs a live check. |
| musicControls | Right-click the track for metadata, link copying, cached artwork and Tidal volume. Spotify playback controls require macOS. Missing Spotify volume, artist and album links and lyrics menus. |
| mutedServersActivityBadge | Adds a voice icon to muted guild tiles with connected users. Uses cached voice states. Native rendering and stream-specific badges still need checking. |
| mutualGroupDMs | The full profile tab lists every shared chat, including groups past the first 64. Each row checks membership again before opening the chat. The popout collection opens a separate dialog. Closing the native profile on navigation needs a live check. |
| newGuildSettings | Apply defaults to a folder from a member server's menu. Missing the folder's own menu and automatic voice name hiding. |
| newPluginsManager | Groups required plugins separately with a tooltip on their locked switches. Continue does not restart the client after changes that need it. |
| noBlockedMessages | Filters gateway events and rendered history, including replies and BlockKeywords matches. Missing thread starter regrouping and cleanup of trailing dividers. |
| noF1 | Keyboard dispatch cancels plain F1 and keeps modified shortcuts. AppKit also checks modifiers. Needs live confirmation on Windows, Linux and macOS. |
| noMaskedUrlPaste | On x64 a single HTTP or HTTPS link replaces selected chat text through the plain paste path. Preserves authored Markdown. Needs live confirmation and arm64 editor support. |
| noMiddleClickPaste | Included only in Linux builds. Cancels middle button release like upstream. Needs live verification of primary selection paste timing. |
| noMosaic | The native layout stacks attachments and limits their widths to the chat column. The inlineVideo option is unused. |
| noPendingCount | Hides friend and message request badges independently on Windows and Linux x64 without removing requests. Needs live checks and arm64 support. Premium offer filtering still suppresses the offers themselves. |
| noProfileThemes | Filters gateway themes and hides other users' theme colors in cached profile responses read by plugins. The native profile renderer still needs a patch. |
| noReplyMention | checks listed users and roles from member events, merged members and cached messages at send time. The native reply bar still shows its own default, manual changes can be overridden and dmMentionToggle is unused |
| noServerEmojis | strips all guild emojis from gateway payloads, which removes them everywhere (picker, rendering) not only autocomplete; currentServer option does nothing |
| noSystemBadge | only the macOS Dock badge is suppressed; Windows taskbar overlay and tray icon badge and Linux badge not handled |
| notificationTitle | skips focused, silent, muted and disabled guild alerts. Adds a separate notification after a Phoenix alert, so duplicates remain possible. Reply titles are English only |
| onePingPerDM | reads existing unread DMs on startup and reconnect, including lazy group DMs. The silent flag also suppresses desktop notifications and alwaysPlaySound can duplicate Phoenix audio |
| openInMpv | targets the selected attachment when the menu supplies its ID, otherwise uses the first video. Missing openOnClick and the video hover button |
| orbolayBridge | uses voice member nicknames and waits for late user records. Disconnect still sends a gateway voice state update without invoking Phoenix's native leave action |
| partyMode | typing confetti and a fading combo counter use a local timeout. Printable keys still count when text focus is unknown. Missing sounds and screen shake. Needs live verification on Windows arm64, Linux arm64 and Intel Mac |
| permissionsViewer | right-click role and user ID copying needs live verification. Profile permissions include granting roles, sort and details in a modal. Missing View as Role |
| pictureInPicture | enables Phoenix sticky media playback where available without changing saved preferences. Needs live verification. Missing the manual video button and loop setting support |
| pinIcon | shows pins from loaded history and retains up to 512 pending pin events for uncached rows. Older pins need successful history hydration, unavailable on Linux arm64 |
| platformIndicators | message and profile icon tooltips need live verification. colorMobileIndicator does not change the native avatar status mask |
| previewMessage | follows the selected channel's saved and live drafts. Missing attachment previews, independent buttons for simultaneous composers and arm64 draft tracking |
| questify | alerts for newly excluded Quests support filtering, sound and volume. Missing native Quests page changes, mobile video compatibility, pause prevention, interrupted Quest resumption, autoCompleteQuestCombinations and hideNonAutoCompletableQuests |
| quickReply | Ctrl+Up/Down picks a reply and Shift selects edits in a separate text modal. Uses cached messages and roles. Missing native composer integration, scrolling to targets and tracking native replies or edits |
| quickThemeSwitcher | cycles local and online themes, watches filenames and supports manual reload. Ctrl+Shift+Up/Down toggles are reserved for QuickReply edits when both plugins are enabled |
| randomVoice | right-click menu uses pages and step controls for servers, filters, join settings and parameters. No screen share on join, autoCamera only sets self_video in the gateway payload, keybinds require Windows or Linux x64 and unmodified binds require known text focus state |
| reactionTimestamps | message menu lists locally observed reaction times. Missing inline timestamps in the native reactions popout |
| recentDMSwitcher | Ctrl+Tab cycles a paged row or a single card with optional avatars. Timed toasts use a bottom corner. Missing macOS Command+Tab and guild selection handling while cycling |
| relationshipNotifier | friend and request cards open profiles. Role loss alerts need a previous member snapshot. Startup checks use REST and can miss changes before the snapshot loads |
| remix | edit a local file or selected image attachment, preview crops, rotation, mirroring and captions, then save a PNG. Missing freehand tools, stickers, layers and attaching the result to a draft |
| replaceGoogleSearch | selected text replaces the native search row in bridge tests. Only Google and Reddit have native engine icons. Live menu placement unverified |
| replyTimestamp | shows the original timestamp beside the reply author when the reference is loaded. Same-day times use 24-hour format. Missing placement inside the quoted preview |
| revealAllSpoilers | Ctrl-click anywhere on a message with text spoilers shows them underneath. Shift includes up to 100 loaded messages. Does not toggle native spoiler spans or media |
| reverseImageSearch | resolves clicked attachment IDs in messages and cached channel images. Multiple images need an attachment ID, standalone URLs need message context. Only Google has a native engine icon |
| reviewDB | authorization, profile previews, pagination, editing, votes, moderation, unblock and appeals are wired. Confirmation is inline, emoji choices are limited and badge links are missing. API flows need live verification |
| richMagnetLinks | clickable message accessories preserve exact topics and decode display names. Missing inline markdown placement and link nesting checks. Opening an installed handler needs a live check |
| richPresence | one-time migration preserves custom display settings and skips accounts with existing connection details. Individual services still need live verification |
| roleColorEverywhere | shows primary colors on user and role mentions below messages, shared with MentionAvatars. Missing inline and composer colors, gradients, message text, member headers, voice users, reactors and poll results |
| rpcEditor | edits matching activities on initial gateway presence and subsequent presence updates. Does not patch the local activity store |
| scheduledMessages | local phantom messages show scheduled times and store reactions. Missing attachment scheduling. Native display and reaction refresh need live verification |
| searchFix | flips sort order and resets offsets above 5000 in the native search builder. Falls back to blocking oversized GETs if the hook misses. Live pagination needs verification |
| sedEnhanced | targets the author's own reply target and rejects foreign or incomplete references. Without a reply or cached target it checks only the last 50 loaded messages |
| sekaiStickers | chat button opens a sticker editor with 359 choices, curved and rotated captions, PNG preview, save and auto-close. Uses the system font, limits text to 256 characters and eight lines, and lacks attachment staging. Image hosting needs a live check |
| sendTimestamps | local date and time picker supports years 1970 through 2100. The web input accepts dates outside this range |
| serverInfo | opens larger icons and banners, owner and member profiles, and shows up to three shared server icons. Mutual counts depend on cached member lists. Image zoom is missing |
| serverSearch | server list search opens cached channels and DMs by server, name or ID. Uses a separate picker without native quick switcher ranking or special destinations |
| showAllMessageButtons | forces delete and hides quick reacts. The plugin pin button checks cached pin permissions and supports DMs. Missing the full native Shift hover bar |
| showBadgesInChat | badge images have donor, contributor, Discord and Nitro tier tooltips. Nitro requires cached or message premium type. Native hover needs a live check |
| showConnections | showOnModal controls the separate full profile section on Windows and Linux x86-64 when the Member Since row and profile user are available. Other architectures lack modal placement. Live rendering needs verification |
| showHiddenChannels | blocks message, pin and typing requests for channels known to be locked. Missing the lock screen, muted channel style and native lock or eye icons. Voice member visibility needs verification |
| showHiddenThings | shows cached timeout icons, paused invite badges and read-only member details without changing permissions. Missing native Mod View and members absent from the cache. Badge hover needs live verification |
| showMeYourName | formats live messages and up to 256 cached messages on history load, including replies and mentions. Missing per-name colors, autocomplete, profile, hover and font effects, and hiding the default @. DM list, friends list and Active Now need verification |
| showRolesInChat | Hide and restore actions use the message menu. The indicator has no separate menu. Role menus need a recognized Copy Role ID callback. |
| showSongName | Member rows show the title when Spotify is first and there is no custom status. Other short status surfaces still use Discord's text. |
| showTimeoutDuration | History and live messages use a plugin clock icon with a countdown tooltip and optional inline text. Discord's own tooltip is unchanged. |
| silentTyping | When filtering typing events, visible indicators use a main composer label or dots beside member and DM names. Other plugins can miss filtered events. The textarea menu is hooked on x86-64 only. |
| snowfall | Image mode rotates three local SVG designs in discrete steps. Text flakes do not rotate. The overlay caps flakes at 512 and needs live verification on Windows arm64, Linux arm64 and Intel Mac. |
| songSpotlight | The full profile tab appears before GitHub and Mutual Groups. It loads on selection and shows the full list, an empty state or a retry action. Right-click a song to copy its link, open the editor with another user's song or confirm removal from your own list. An empty personal tab opens the song manager. The tab refreshes after edits and when a preview ends or fails. Saved songs stay local. No Song Spotlight authorization or uploads. Art and preview controls depend on track metadata. |
| sortFriendRequests | Settings list pending requests newest first. Dates also appear on pending users' profiles. Native Friends rows lack dates and may reorder the sorted READY entries. |
| splitLargeMessages | Phoenix may reject or convert long text before the send hook. Failed follow-up parts return to an empty active composer or go to the clipboard if the channel changed or a draft exists. |
| spotifyCrack | Idle activity uses session and presence data and respects track expiry. Listen Along is unchanged. Automatic pause filtering requires the request to reach the Discord REST hook. |
| startupTimings | Server Trace displays and copies up to 128 lines of 512 characters from READY when available. Client timings use the Phoenix startup log. |
| statusPresets | The account menu can keep the current text status and apply or delete presets beside Set/Edit Custom Status. No Keep button inside the editor. Saved timed statuses reuse the original duration. |
| stickerBlocker | Filters live and cached messages. The picker needs a recognized guild sticker ID. Up to 200 messages retain removed stickers and 50 retain unblock buttons. |
| stickerPaste | A removable composer button represents the staged sticker. It depends on the picker request reaching the REST hook and does not use the native sticker tray. |
| streaks | The message tooltip covers the flame icon. The number beside it has no separate hover target. |
| superReactionTweaks | Premium users can default to Super Reactions and switch back in MoreQuickReactions. The limit filters incoming burst colors without changing reaction types. Missing the native picker default and simultaneous animation limit. |
| supportHelper | Debug info includes Phoenix version, channel, build ID, loader build date, debug and age warnings, activity sharing and embed checks. Missing crash reason, contributor DM warning, support message guards and update prompts. Plugin list upload unverified live. |
| textReplace | Rules apply to live and historical rows once the author and original text are cached. Up to 32 replacements can be displayed at once. Native history rendering needs live verification. |
| themeLibrary | Paged catalog, author and tag search, filters, previews, info, like counts and online theme add/remove. Missing sign-in, voting and submission. Toolbox opens the tab in a modal. |
| tidalEmbeds | Live and historical album and track rows use TIDAL metadata. The play button opens the embed in the browser. Missing inline playback. |
| timezones | Search and preview IANA zones in the user menu. Message headers and the profile banner include full-date tooltips. Native placement and database sync need live verification. |
| title | macOS uses the native window title hook. Windows follows Discord captions and restores the original on disable. Missing Linux support and live Windows verification. |
| toastNotifications | Server and group headers, icons, mentions and masked spoilers. Right-clicking a card marks the message read. Missing full message rendering and opening voice channel chat on click. |
| toggleVideoBind | Windows distinguishes right modifiers and numpad digits and operators on focused key events. Lock keys, Pause, PrintScreen and ContextMenu depend on Phoenix forwarding the key. Other platforms lack side and numpad detection. Camera toggling needs live verification. |
| toneIndicators | Live and historical rows show hoverable indicators below the message. Missing inline tooltips on the original text. |
| translate | The message menu translates the selection when Phoenix supplies it. The hover button translates the full message. Native selection coverage needs live verification. |
| typingIndicator | The channel toolbar shows active channels and threads in this server with avatars, dots and name tooltips. Missing sidebar placement and dot animation. |
| typingTweaks | Native typing bar renders avatars, role colors, alternative multi-user formatting and preserves custom typing suffixes. Self display depends on a typing event from the gateway, and clickable profiles remain open. |
| unindent | Trims code blocks on send, edit and display of cached messages. Up to 32 incoming rows can be replaced at once. Other plugins replacing the same text may override it. |
| universalMention | Offers up to three cached matches in the composer after two characters and resolves typed names on send. Missing native autocomplete integration. |
| unreadBadgeCount | Toolbar badges for three channels or threads in the current server. Tracks live messages only, up to 1,000 per channel across 256 channels. Missing initial counts and channel list placement. |
| urlHighlighter | Live and cached messages show colored domain labels and bold or underlined links. Colors are below the message, not on the link itself. Cached embeds get labels only. |
| userMessagesPronouns | Chat decorations use cached Discord profiles for live and historical messages, preferring server pronouns. Missing profiles stay blank. Placement follows the native decoration slot in both layouts. |
| userpfp | Local HTTPS URLs and UserPFP repository images appear in profile sections and chat decorations. Native avatar replacement, data URLs and animation controls are missing. |
| userVoiceShow | Tooltips list up to 13 participants. Missing friends list indicator and profile nickname placement. Message and profile clicks still open a join dialog. |
| usrbg | Shows banners in profile sections and feeds BannersEverywhere with Nitro priority. Missing native profile header replacement and voice backgrounds. |
| validReply | Cached replies use local messages first, then load on hover or click of a separate icon. Missing originals get a separate deletion label. Live messages still prefetch. |
| validUser | Resolves cached mentions in history and shows up to five separate hover or click icons for unknown users. Live messages still prefetch. Missing profile badge, banner, accent and premium updates. |
| vcDoubleClick | Independent 500 ms windows for cached voice and stage channels at the native join check. No separate handling for invite auto-join or Active Now navigation. |
| vcNarrator | Windows lists installed speech voices, groups large lists by language and warns about missing voices. Other platforms still use a text field. |
| viewIcons | Opens image modals from profile buttons, DM and group DM toolbars and context menus. Native avatars, banners and header images are not directly clickable. |
| viewRaw | code blocks have JSON colors and full copy buttons, but text cannot be selected |
| voiceButtons | Per-user member and DM list actions for voice participants, including separate hide and disable modes. Missing voice panel placement, position control, local controls for others, soundboard and video toggles. Self chat opens the DM page externally. |
| voiceChannelLog | Updates open logs and pages through 200 stored entries. Soundboard previews use the configured volume. Save uses the selected filename extension in Downloads without a file dialog or transcoding. |
| voiceMessages | Uploads an existing Ogg Opus file with duration from the final granule and a flat fallback waveform. Missing recording, waveform analysis, reply and silent-send integration. Clipboard links remain a separate option. |
| voiceMessagesInBackground | Toolbar mini player supports pause, seek, speed, stop and return to channel. Start from the message popover. Native playback and speed changes do not sync with it. |
| voiceRejoin | Checks the saved account, waits up to five seconds for the channel and honors ended DM calls. Rejoin queues gateway op 4. Phoenix audio connection remains unverified. |
| waitForSlot | Intercepts outbound joins to full channels and offers a queue. Rechecks capacity on notice clicks. An open slot can queue gateway op 4, but Phoenix audio connection remains unverified. |
| whoReacted | Shows up to five clickable profiles per reaction below the message with separate burst counts and channel and reaction limits. Missing inline placement on native reaction pills and blocked-user filtering. |
| whosWatching | Shows spectators from stream events in a toolbar tooltip and an optional panel with profile links. Missing placement on the native screenshare icon and stream panel. |
| zipPreview | Confirms attachment fetches, browses folders, previews text and images, copies text and saves individual files. Uses a message accessory instead of the attachment widget. |

### Stubs

| Plugin | Missing |
| --- | --- |
| f8break | metadata only, F8 does not pause the client |
| fixCodeblockGap | only registers web CSS for pre/br elements, unclear whether the Phoenix CSS engine has such elements; markdown parse rule that swallows the newline after a codeblock not changed |
| fixSpotifyEmbeds | volume is applied through the audio processor, which per equicord.d.ts covers plugin audio and Discord sounds, not Spotify embed playback; unclear whether Phoenix embed audio passes through it |
| fullSearchContext | Windows and Linux x64 search results use the message menu patcher with the selected result's channel and message IDs. Adds missing jump, copy text, author ID and profile actions alongside native rows. Native reply and forward are missing. No arm64 hook or live check. |
| fullVcPfp | Native QuickCSS targets call tile avatars and their image corners. Full tile coverage needs a visual check. No high-resolution image replacement or speaking avatar variant. |
| instantScreenshare | Voice join uses native mute and deafen controls. A configurable in-app shortcut requests a stream or stops the current user's stream. Desktop capture, source selection, Discord keybind settings, audio and preview integration are missing. |
| noDevtoolsWarning | no implementation; unclear whether Phoenix has a devtools warning or token hiding to disable |
| noOnboardingDelay | only web class CSS that zeroes animations, unclear it has any effect on Phoenix; the onboarding delay itself is not skipped |
| normalizeMessageLinks | no implementation, copied message links are not normalized (unclear whether Phoenix ever uses canary or ptb hosts) |
| noUnblockToJump | no implementation, jumping to blocked or ignored users' messages is not unblocked (unclear whether Phoenix gates it) |
| openInApp | settings only, no link interception for Spotify, Steam, Epic, Tidal, iTunes, VRCX or Telegram, no connected account view handling |
| permissionFreeWill | settings only; permission lockout and onboarding checks not bypassed, lockout and onboarding not read |
| petpet | no implementation, no /petpet command |
| pinDms | pins and categories are only stored, the DM list is not reordered or split into categories; no category create, edit, delete or move menu, no collapsible DM section, canCollapseDmSection, dmSectionCollapsed and friendsSidebarGroupDms not read |
| profileSets | only lists stored presets in an alert from a profile button; no settings tab, cannot save, load, update, rename, delete, reorder, export or import presets, no server section picker, no toolbox action |
| quoter | no implementation, no quote image creation from a message, settings not read |
| reactErrorDecoder | no implementation; Phoenix has no React so there are no minified React errors to decode |
| shikiCodeblocks | no Shiki syntax highlighting, no codeblock header with language name or devicon, no copy button; only registers CSS for theme background and foreground colors; tryDiscordHighlighter and ignoredLanguages not read |
| sidebarChat | sidebar is only a header bar panel listing 8 recent messages as text, no real chat view, no sending or live updates; popout just navigates via a discord:// link instead of opening a separate window; popoutAlwaysOnTop not read; no popout header bar button for the current channel |
| themeAttributes | no per element attributes: no data-tab-id on tabs, no data-author-id, data-author-username or data-is-self on messages, no per avatar --avatar-url vars; only sets root CSS vars for your own user id, name and avatar |
| vcPanelSettings | settings only, no volume sliders or device and camera selectors in the voice panel |
| voiceMessageTranscriber | Displays and copies full cached transcripts in live and historical rows. No Whisper inference, language selection or model downloads. GPU and quantization settings have no runtime effect. |
| whitelistedEmojis | Picker and guild menus manage a saved list with collapsible groups, previews and group removal. Incoming messages are unchanged. Native emoji autocomplete is still unfiltered. |
| wigglyText | Settings include copyable examples for all three directions. Web CSS keyframes do not animate Phoenix text. Missing native markdown parsing and per-character animation. |

### No upstream

| Plugin | Missing |
| --- | --- |
| contributorBadges | no upstream; required plugin adding Vencord and Equicord contributor profile badges from the Devs lists (in upstream this lives in the Badges API, not a plugin) |
| noAccountGate | no upstream; skips the Phoenix No Access screen for accounts not in the client rollout |
| quick-css | no upstream; not a plugin, it is the HTML/JS QuickCSS editor page used by the QuickCSS settings tab |
