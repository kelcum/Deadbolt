# Plugin migration

Every plugin of Equicord for the web client and what it needs on Phoenix. Status: `done` is ported and tried in Phoenix, `ported` is ported and checked offline only, `todo` waits for the backend named in Needs, `n/a` has nothing to port to.

| Plugin | From | Needs | Status | Notes |
|---|---|---|---|---|
| accountPanelServerProfile | vencord | user_area, context_menu, profile, rest, client_action | todo |  |
| addAttachments | vencord | msg_send_fields, rest, media, message_popover, chatbar_button, clipboard, notification, store_read | todo |  |
| advancedPermissions | equicord | other_ui | todo |  |
| altKrispSwitch | equicord | voice_engine | todo |  |
| alwaysAnimate | vencord | other_ui, message_render, member_list | todo |  |
| alwaysExpandProfiles | equicord | profile | todo |  |
| alwaysExpandRoles | vencord | profile | todo |  |
| alwaysTrust | vencord | other_ui, modal, store_read, client_action | todo |  |
| animalese | equicord | gateway_read, audio, fetch, store_read | todo |  |
| anonymiseFileNames | vencord | media, msg_send_fields, other_ui, commands | todo |  |
| arRPC | vencord | presence, rest, notification, settings_ui, web_only | n/a | web build only |
| atSomeone | equicord | msg_send, other_ui, store_read | todo |  |
| autoDndWhilePlaying | vencord | gateway_read, presence, client_action, store_read, web_only | todo |  |
| autoJumpToMessage | equicord | gateway_read, store_read, client_action | todo | needs a notification created event and window focus state |
| autoZipper | equicord | media, clipboard, client_action, store_read | todo |  |
| bannersEverywhere | equicord | member_list, store_read, datastore | todo |  |
| baseDecoder | equicord | message_popover, modal, clipboard, store_read | todo |  |
| betterActivities | equicord | member_list, profile, presence | todo |  |
| betterAudioPlayer | equicord | media, audio, native, fetch, other_ui, web_only | todo |  |
| betterBackreading | equicord | other_ui, datastore, store_read, client_action, settings_ui | todo |  |
| betterBanReasons | equicord | other_ui, settings_ui | todo |  |
| betterBlockedUsers | equicord | message_render, other_ui, store_read, client_action | todo |  |
| betterCommands | equicord | commands, client_action, store_read, other_ui | todo |  |
| betterFolders | vencord | server_list, store_read, gateway_read, other_ui | todo |  |
| betterForwards | equicord | send_message, rest, other_ui, store_read, client_action | todo |  |
| betterGifAltText | vencord | message_render | todo |  |
| betterGifPicker | vencord | other_ui | todo |  |
| betterImageEditor | equicord | other_ui, media, datastore, native, settings_ui | todo |  |
| betterInvites | equicord | other_ui, rest, client_action, store_read | todo |  |
| betterMutualServers | equicord | other_ui, store_read, gateway_read, client_action | todo |  |
| betterPlusReacts | equicord | msg_send_fields, store_read, other_ui | todo |  |
| betterPollDetails | equicord | other_ui | todo |  |
| betterRoleContext | vencord | context_menu, modal, profile, client_action, store_read, member_list | todo |  |
| betterRoleDot | vencord | clipboard, member_list, profile, message_render | todo |  |
| betterSearch | vencord | other_ui | todo |  |
| betterSessions | vencord | rest, datastore, notification, gateway_read, store_read, modal, other_ui | todo |  |
| betterSettings | vencord | context_menu, other_ui | todo |  |
| betterTimeMention | equicord | other_ui, msg_send_fields | todo |  |
| betterUploadButton | vencord | chatbar_button | todo |  |
| betterYoutubeEmbeds | vencord | native, media, message_render, web_only | todo |  |
| biggerStreamPreview | vencord | context_menu, modal, store_read | todo |  |
| blockKeywords | equicord | gateway_rewrite, settings_ui | todo |  |
| blockKrisp | equicord | voice_engine | todo |  |
| blurNsfw | vencord | message_render, css_only | todo |  |
| bypassPinPrompt | equicord | client_action, other_ui | todo |  |
| bypassStatus | equicord | gateway_read, store_read, notification, context_menu, client_action, audio | todo |  |
| callTimer | vencord | voice_ui, store_read, gateway_read, client_action | todo |  |
| channelBadges | equicord | other_ui, store_read | todo |  |
| channelTabs | equicord | other_ui, client_action, datastore, input, context_menu, store_read, settings_ui | todo |  |
| characterCounter | vencord | other_ui, store_read | todo |  |
| cleanChannelName | equicord | store_write, context_menu, gateway_read | todo |  |
| cleanerChannelGroups | equicord | other_ui | todo |  |
| clearURLs | vencord | msg_send, fetch | ported | existing port, parity unchecked |
| clickableRoles | equicord | other_ui, rest, client_action, store_read | todo |  |
| clientSideBlock | equicord | message_render, member_list, voice_ui, other_ui, store_read | todo |  |
| clientTheme | vencord | theme, css_only, settings_ui | n/a | theme, handled in the separate theme work |
| clipsEnhancements | equicord | media, other_ui, store_read, settings_ui, web_only | todo |  |
| clipUpload | equicord | media, native, rest, fetch, send_message, other_ui | todo |  |
| collapsibleUi | equicord | channel_list, member_list, chatbar_button, user_area | todo |  |
| colorSighted | vencord | other_ui | todo |  |
| commandPalette | equicord | input, other_ui, client_action | todo |  |
| consoleJanitor | vencord | dev_tool, settings_ui | n/a | silences the JS console, Phoenix has none |
| consoleShortcuts | vencord | dev_tool, native, store_read, client_action, web_only | n/a | webpack console globals, Phoenix has no JS client |
| contentWarning | equicord | message_render, datastore, settings_ui | todo |  |
| copyEmojiMarkdown | vencord | context_menu, clipboard | todo |  |
| copyFileContents | vencord | media, clipboard, other_ui | todo |  |
| copyProfileColors | equicord | context_menu, clipboard, store_read | todo |  |
| copyStatusUrls | equicord | other_ui, rest, clipboard | todo |  |
| copyUserMention | equicord | context_menu, clipboard | todo |  |
| copyUserURLs | vencord | context_menu, clipboard | todo |  |
| crashHandler | vencord | other_ui, notification, client_action, store_write, datastore | todo |  |
| cursorBuddy | equicord | other_ui, input, fetch, settings_ui | todo |  |
| customCommands | vencord | commands, send_message, modal, settings_ui | todo |  |
| customFolderIcons | equicord | other_ui, context_menu, server_list, settings_ui, datastore | todo |  |
| customIdle | vencord | presence, notification, client_action | todo |  |
| customRPC | vencord | presence, settings_ui, other_ui, profile, datastore, gateway_read | todo |  |
| customSounds | equicord | audio, datastore, settings_ui | todo |  |
| customStatusTimeouts | equicord | other_ui, presence | todo |  |
| customTimestamps | equicord | message_render, settings_ui | todo |  |
| customUserColors | equicord | context_menu, datastore, modal, other_ui | todo |  |
| dearrow | vencord | message_render, fetch | todo |  |
| declutter | equicord | other_ui, css_only | todo |  |
| decor | vencord | profile, message_render, member_list, settings_ui, modal, fetch, store_read, gateway_read | todo |  |
| devCompanion | vencord | dev_tool, notification, other_ui, web_only | n/a | inspects webpack modules for the VS Code companion |
| directFileDownload | vencord | native, media, web_only | todo |  |
| disableCallIdle | vencord | voice_ui | todo |  |
| disableCameras | equicord | voice_engine | todo |  |
| discordDevBanner | equicord | other_ui, settings_ui, dev_tool | todo |  |
| dontRoundMyTimestamps | vencord | other_ui | todo |  |
| downloadAllAttachments | equicord | context_menu, fetch, media | todo |  |
| draftNavigator | equicord | chatbar_button, modal, store_read, client_action, other_ui | todo |  |
| dragFavoriteEmotes | equicord | other_ui, client_action, store_read | todo |  |
| dragify | equicord | input, other_ui, client_action, rest, store_read | todo |  |
| duplicateCategory | equicord | context_menu, modal, rest, store_read | todo |  |
| editUsers | vencord | store_write, store_read, context_menu, modal, profile, message_render, member_list, datastore, settings_ui | todo |  |
| elementHighlighter | equicord | dev_tool, input, other_ui, web_only | n/a | inspects DOM elements and CSS |
| equibopStreamFixes | equicord | voice_engine, web_only | n/a | Equibop only |
| equicordHelper | equicord | modal, client_action, other_ui | todo |  |
| equicordToolbox | equicord | header_bar, other_ui | todo |  |
| equissant | equicord | audio, input, fetch | todo | needs a mouse click event |
| equiTweaks | equicord | other_ui, voice_ui, member_list, profile, message_render, header_bar, channel_list, media, input, audio, commands, rest, context_menu | todo |  |
| exitSounds | equicord | audio, gateway_read, store_read, settings_ui | todo |  |
| experiments | vencord | dev_tool, other_ui, message_render, settings_ui | todo |  |
| exportMessages | equicord | context_menu, other_ui, store_read, clipboard, native | todo |  |
| expressionManager | vencord | context_menu, rest, store_read, modal, clipboard, fetch, notification, other_ui | todo |  |
| f8break | vencord | dev_tool, input | n/a | pauses the JS debugger |
| fakeNitro | vencord | msg_send, msg_send_fields, message_render, other_ui, voice_engine, theme, fetch, store_write | todo |  |
| fakeProfileThemes | vencord | theme, profile, other_ui, rest, store_read | todo |  |
| fastDeleteChannels | equicord | input, other_ui, rest | todo |  |
| favEmojiFirst | vencord | other_ui, context_menu, msg_send, datastore, settings_ui, modal | todo |  |
| favoriteAnything | equicord | message_render, media, other_ui, rest, native | todo |  |
| fileUpload | equicord | media, fetch, native, gateway_rewrite, settings_ui | todo |  |
| findReply | equicord | store_read, client_action, other_ui | todo |  |
| fixCodeblockGap | vencord | message_render | todo |  |
| fixFileExtensions | equicord | media | todo |  |
| fixImagesQuality | vencord | media, settings_ui | todo |  |
| fixSpotifyEmbeds | vencord | native, audio, media, web_only | todo |  |
| flattenCopyServerInfo | equicord | context_menu, other_ui | todo |  |
| followVoiceUser | equicord | context_menu, gateway_read, client_action, store_read | todo |  |
| fontLoader | equicord | fetch, other_ui, settings_ui | todo |  |
| forceOwnerCrown | vencord | message_render, member_list, store_read | todo |  |
| frequentQuickSwitcher | equicord | other_ui, store_read | todo |  |
| friendCodes | equicord | other_ui, clipboard | todo |  |
| friendInvites | vencord | commands, rest | done |  |
| friendshipRanks | equicord | profile, message_render, store_read | todo |  |
| friendTags | equicord | other_ui, context_menu, store_read, datastore | todo |  |
| fullSearchContext | vencord | context_menu, other_ui, store_read | todo |  |
| fullVcPfp | equicord | voice_ui, store_read, other_ui | todo |  |
| gameActivityToggle | vencord | user_area, presence, store_read, client_action, context_menu, other_ui | todo |  |
| ghosted | equicord | server_list, channel_list, modal, context_menu, store_read | todo |  |
| gifCollections | equicord | context_menu, other_ui, datastore, modal, settings_ui | todo |  |
| gifMaker | equicord | media, native, fetch, context_menu, other_ui | todo |  |
| gifPaste | vencord | other_ui | todo |  |
| gifProviderSwitcher | vencord | rest, fetch, store_read, media, other_ui | todo |  |
| githubRepos | equicord | profile, fetch, modal, other_ui | todo |  |
| globalBadges | equicord | fetch, profile, message_render, context_menu, client_action, settings_ui | todo |  |
| googleThat | equicord | commands | done |  |
| greetStickerPicker | vencord | send_message, context_menu | todo |  |
| guildPickerDumper | equicord | context_menu, fetch, media | todo |  |
| hideAttachments | vencord | message_popover, message_render, datastore | todo |  |
| hideChatButtons | equicord | chatbar_button, other_ui | todo |  |
| hideMessages | equicord | store_write, context_menu, channel_list | todo |  |
| hideServers | equicord | server_list, context_menu, other_ui, settings_ui | todo |  |
| homeTyping | equicord | other_ui, store_read | todo |  |
| hopOn | equicord | gateway_read, store_read, native | todo |  |
| husk | equicord | message_popover, rest, store_read | todo |  |
| iconViewer | equicord | dev_tool, settings_ui, other_ui | todo |  |
| idleAutoRestart | equicord | input, store_read, native, other_ui | todo |  |
| ignoreActivities | vencord | presence, context_menu, store_read, client_action, settings_ui | todo |  |
| ignoreCalls | equicord | voice_ui, context_menu, gateway_rewrite, store_read, other_ui | ported | existing port, parity unchecked |
| iLoveSpam | vencord | message_render | todo |  |
| imageFilename | vencord | message_render, media | todo |  |
| imageLink | vencord | message_render | todo |  |
| imageZoom | vencord | media, input, context_menu | todo |  |
| implicitRelationships | vencord | gateway_read, store_read, store_write, client_action, other_ui | todo |  |
| ingtoninator | equicord | msg_send, chatbar_button | ported | existing port, parity unchecked |
| inRole | equicord | commands, context_menu, modal, store_read, settings_ui | todo |  |
| instantScreenshare | equicord | voice_engine, client_action, store_read | todo |  |
| invisibleChat | equicord | chatbar_button, message_popover, modal, message_render, msg_send | todo |  |
| inviteDefaults | equicord | other_ui | todo |  |
| ircColors | vencord | message_render, member_list, store_read | todo |  |
| iRememberYou | equicord | datastore, store_read, settings_ui, other_ui | todo |  |
| jumpTo | equicord | context_menu, rest, client_action | todo |  |
| jumpToTop | vencord | header_bar, client_action | todo |  |
| keepCurrentChannel | vencord | gateway_read, datastore, client_action, store_read | done | account switch untested |
| keyboardNavigation | equicord | input, other_ui, client_action, settings_ui | todo |  |
| keyboardSounds | equicord | input, audio, fetch | todo |  |
| keywordNotify | equicord | gateway_read, notification, datastore, other_ui, store_read, settings_ui | todo |  |
| lastActive | equicord | context_menu, rest, client_action | todo |  |
| limitlessScreenshare | equicord | voice_engine, other_ui, settings_ui, datastore | todo |  |
| loadingQuotes | vencord | other_ui | todo |  |
| loginWithQR | equicord | modal, settings_ui, input | todo |  |
| markdownTables | equicord | message_render | todo |  |
| mediaPlaybackSpeed | equicord | media, other_ui, context_menu | todo |  |
| memberCount | vencord | member_list, server_list, gateway_read, store_read | todo |  |
| mentionAvatars | vencord | message_render, other_ui, store_read | todo |  |
| messageBurst | equicord | msg_send, send_message, store_read | done | no reply flag on the outgoing message, a cancelled send leaves a failed message |
| messageClickActions | vencord | input, rest, client_action, store_read, native, settings_ui | todo |  |
| messageColors | equicord | message_render | todo |  |
| messageFetchTimer | equicord | gateway_read, store_read, chatbar_button | todo |  |
| messageLatency | vencord | message_render | todo |  |
| messageLinkEmbeds | vencord | message_render, rest, store_read | todo |  |
| messageLinkTooltip | equicord | message_render, other_ui, rest, store_read, store_write | todo |  |
| messageLogger | vencord | gateway_read, gateway_rewrite, message_render, message_popover, context_menu, modal, store_read | todo |  |
| messageLoggerEnhanced | equicord | gateway_read, gateway_rewrite, store_read, store_write, datastore, native, message_render, media, header_bar, context_menu, modal, settings_ui | todo |  |
| messageNotifier | equicord | gateway_read, store_read, notification, client_action | ported | existing port, parity unchecked |
| messagePeek | equicord | channel_list, member_list, rest, store_read | todo |  |
| messageTranslate | equicord | fetch, message_render, store_read | todo |  |
| micLoopbackTester | equicord | user_area, voice_engine, client_action, store_read | todo |  |
| middleClickTweaks | equicord | input, clipboard | todo |  |
| moreCommands | equicord | commands, send_message, msg_send, fetch, media, store_read, other_ui | todo |  |
| moreQuickReactions | vencord | context_menu | todo |  |
| moreStickers | equicord | chatbar_button, other_ui, settings_ui, datastore, fetch, native, media, web_only | todo |  |
| moreUserTags | equicord | message_render, member_list, other_ui, store_read, settings_ui | todo |  |
| moyai | equicord | gateway_read, store_read, audio | done | no window focus state |
| musicControls | equicord | user_area, media, rest, fetch, datastore, native, settings_ui | todo |  |
| musicRichPresence | vencord | presence, fetch, native, store_read, settings_ui | todo |  |
| mutedServersActivityBadge | vencord | server_list | todo |  |
| mutualGroupDMs | vencord | profile, store_read, client_action | todo |  |
| neverPausePreviews | equicord | voice_ui, settings_ui | todo |  |
| newGuildSettings | vencord | gateway_read, client_action, store_read, context_menu | todo |  |
| newPluginsManager | equicord | modal, datastore, gateway_read | todo |  |
| noBlockedMessages | vencord | message_render, notification, store_read | todo |  |
| noDeepLinks | vencord | web_only | n/a | web build only |
| noDevtoolsWarning | vencord | dev_tool | n/a | removes a JS console warning |
| noF1 | vencord | input | done | F1 swallowed by a keybind |
| noMaskedUrlPaste | vencord | clipboard, input | todo |  |
| noMiddleClickPaste | vencord | clipboard, input | todo |  |
| noMosaic | vencord | media | todo |  |
| noNitroUpsell | equicord | store_write, gateway_read | todo |  |
| noOnboardingDelay | vencord | other_ui | todo |  |
| noPendingCount | vencord | other_ui | todo |  |
| noProfileThemes | vencord | profile | todo |  |
| noPushToTalk | equicord | voice_ui | todo |  |
| noReplyMention | vencord | msg_send_fields, store_read, other_ui | todo |  |
| normalizeMessageLinks | equicord | clipboard | n/a | Phoenix's links have nothing to strip |
| noRoleHeaders | equicord | member_list | todo |  |
| noRPC | equicord | web_only | todo |  |
| noServerEmojis | vencord | other_ui | todo |  |
| noSystemBadge | vencord | web_only, notification | todo |  |
| notificationTitle | equicord | notification, web_only | todo |  |
| notificationVolume | vencord | audio | todo |  |
| noTypingAnimation | vencord | other_ui | todo |  |
| noUnblockToJump | vencord | client_action | todo |  |
| onePingPerDM | vencord | notification, audio, store_read | todo |  |
| openInApp | vencord | native, fetch, other_ui | todo |  |
| openInMpv | equicord | media, context_menu, input, native | todo |  |
| orbolayBridge | equicord | gateway_read, store_read, client_action, datastore, notification, settings_ui | todo |  |
| overrideForumDefaults | vencord | other_ui | todo |  |
| partyMode | equicord | store_write | todo |  |
| pauseInvitesForever | vencord | rest, store_read, other_ui | todo |  |
| pendingFriendRequest | equicord | context_menu, profile, other_ui, rest, store_read | todo |  |
| permissionFreeWill | vencord | other_ui | todo |  |
| permissionsViewer | vencord | context_menu, modal, profile, store_read | todo |  |
| petpet | vencord | commands, fetch, media, msg_send_fields, store_read | todo |  |
| pictureInPicture | vencord | media, message_render | todo |  |
| pinDms | vencord | channel_list, context_menu, gateway_read, store_read | todo |  |
| pingNotifications | equicord | gateway_read, store_read, notification, client_action | ported | needs a second user to try |
| pinIcon | equicord | message_render | todo |  |
| plainFolderIcon | vencord | server_list, css_only | todo |  |
| platformIndicators | vencord | member_list, profile, message_render, store_read, store_write | todo |  |
| polishWording | equicord | msg_send | ported | existing port, parity unchecked |
| previewMessage | vencord | chatbar_button, message_render, gateway_read, store_read | todo |  |
| profileSets | equicord | settings_ui, store_read, store_write, datastore, fetch, modal | todo |  |
| questify | equicord | audio, context_menu, gateway_read, member_list, message_render, notification, other_ui, profile, rest, server_list, store_read, user_area, settings_ui, native | todo |  |
| quickMention | vencord | message_popover, client_action, store_read | todo |  |
| quickReply | vencord | input, gateway_read, client_action, store_read | todo |  |
| quickThemeSwitcher | equicord | theme, input, notification, native, web_only, settings_ui | n/a | theme, handled in the separate theme work |
| quoter | equicord | context_menu, modal, media, fetch | todo |  |
| randomVoice | equicord | user_area, context_menu, input, client_action, voice_engine, gateway_read, store_read, native, notification, settings_ui | todo |  |
| reactErrorDecoder | vencord | dev_tool, fetch | n/a | decodes React errors, Phoenix has no React |
| reactionTimestamps | equicord | gateway_read, other_ui | todo |  |
| readAllNotificationsButton | vencord | client_action, store_read, server_list | todo |  |
| recentDMSwitcher | equicord | gateway_read, store_read, client_action, datastore, input, modal, notification, settings_ui | todo |  |
| relationshipNotifier | vencord | gateway_read, store_read, datastore, notification | ported | existing port, parity unchecked |
| remix | equicord | context_menu, modal, media, client_action, store_read | todo |  |
| repeatMessages | equicord | context_menu, message_popover, send_message, input | todo |  |
| replaceGoogleSearch | vencord | context_menu | todo |  |
| replyPingControl | equicord | gateway_rewrite, store_read | ported | needs a second user to try |
| replyTimestamp | vencord | message_render | todo |  |
| revealAllSpoilers | vencord | input, other_ui | todo |  |
| reverseImageSearch | vencord | context_menu | todo |  |
| reviewDB | vencord | fetch, datastore, store_read, gateway_read, context_menu, profile, modal, notification, settings_ui | todo |  |
| richMagnetLinks | equicord | message_render | todo |  |
| richPresence | equicord | presence | todo |  |
| roleColorEverywhere | vencord | message_render, member_list, voice_ui, other_ui, store_read | todo |  |
| rpcEditor | equicord | presence, gateway_rewrite, settings_ui, datastore | todo |  |
| saveFavoriteGIFs | equicord | commands, store_read, fetch, native, notification, other_ui | todo |  |
| scheduledMessages | equicord | gateway_read, msg_send, msg_send_fields, send_message, store_write, datastore, chatbar_button, message_render, modal, other_ui, notification | todo |  |
| screenRecorder | equicord | context_menu, media, client_action, web_only | n/a | Equibop only |
| searchFix | equicord | store_write, settings_ui | todo |  |
| secretRingTone | vencord | audio | todo | needs a ringtone pick or sound replacement hook |
| sedEnhanced | equicord | msg_send, rest, store_read | done | a cancelled send leaves a failed message |
| sekaiStickers | equicord | chatbar_button, modal, fetch | todo |  |
| sendTimestamps | vencord | msg_send, chatbar_button, modal, settings_ui | ported | existing port, parity unchecked |
| serverInfo | vencord | context_menu, modal, store_read, client_action | todo |  |
| serverListIndicators | vencord | server_list, store_read | todo |  |
| serverSearch | equicord | server_list, client_action | todo |  |
| shikiCodeblocks | vencord | message_render, fetch, clipboard, settings_ui | todo |  |
| showAllMessageButtons | vencord | other_ui, client_action, input | todo |  |
| showBadgesInChat | equicord | message_render, settings_ui | todo |  |
| showConnections | vencord | profile, fetch, clipboard, store_read | todo |  |
| showHiddenChannels | vencord | channel_list, header_bar, voice_ui, other_ui, input, store_read, store_write | todo |  |
| showHiddenThings | vencord | message_render, server_list, context_menu, other_ui | todo |  |
| showMessageEmbeds | equicord | context_menu, rest, store_read, store_write, notification | todo |  |
| showMeYourName | vencord | message_render, member_list, profile, voice_ui, channel_list, other_ui, context_menu, modal, datastore, store_read | todo |  |
| showResourceChannels | equicord | channel_list | todo |  |
| showRolesInChat | equicord | message_render, context_menu, store_read | todo |  |
| showSongName | equicord | other_ui | todo |  |
| showTimeoutDuration | vencord | message_render, store_read | todo |  |
| sidebarChat | equicord | context_menu, header_bar, other_ui, modal, client_action, store_read | todo |  |
| signature | equicord | msg_send, chatbar_button, context_menu, commands | ported | existing port, parity unchecked |
| silenceUsers | equicord | gateway_rewrite | ported | existing port, parity unchecked |
| silentMessageToggle | vencord | chatbar_button, msg_send, msg_send_fields | ported | existing port, parity unchecked |
| silentTyping | vencord | gateway_read, gateway_rewrite, commands, context_menu, chatbar_button, member_list, channel_list, store_read | ported | existing port, parity unchecked |
| snowfall | equicord | other_ui, settings_ui | todo |  |
| songLink | equicord | message_render, commands, send_message, fetch, native, settings_ui | todo |  |
| songSpotlight | equicord | profile, gateway_read, datastore | todo |  |
| sortFriendRequests | vencord | other_ui, store_read | todo |  |
| splitLargeMessages | equicord | msg_send, send_message, clipboard, notification, store_read, other_ui, client_action | todo |  |
| spotifyCrack | vencord | gateway_rewrite, presence | todo | needs patches in Phoenix's native Spotify code |
| spotifyShareCommands | vencord | commands, send_message, store_read, client_action | todo |  |
| startupTimings | vencord | settings_ui, dev_tool | ported | settings page in components/settings/tabs/startup_timings.rs |
| statusPresets | equicord | presence, modal, notification, other_ui | todo |  |
| statusWhileActive | equicord | gateway_read, presence, store_read | done | status read from the settings proto API, READY has none |
| steamStatusSync | equicord | gateway_read, presence | todo | needs openUrl for steam:// links |
| stickerBlocker | equicord | message_render, context_menu | todo |  |
| stickerPaste | vencord | msg_send_fields, other_ui | todo |  |
| stopAutoUnread | equicord | store_write | todo |  |
| streaks | equicord | gateway_read, rest, store_read, message_render, member_list, settings_ui | todo |  |
| streamerModeOnStream | vencord | gateway_read, store_read, store_write | todo | needs a streamer mode action |
| streamingCodecDisabler | equicord | voice_engine | todo |  |
| superReactionTweaks | vencord | message_render, other_ui, store_read | todo |  |
| talkInReverse | equicord | chatbar_button, msg_send | ported | existing port, parity unchecked |
| textReplace | vencord | msg_send, message_render, store_read, settings_ui | todo |  |
| themeAttributes | vencord | theme, message_render, other_ui, store_read | n/a | theme, handled in the separate theme work |
| themeLibrary | equicord | theme, settings_ui, datastore, native | n/a | theme, handled in the separate theme work |
| tidalEmbeds | equicord | message_render, media | todo |  |
| timezones | equicord | profile, message_render, context_menu, modal, datastore, fetch, store_read, notification, settings_ui | todo |  |
| title | equicord | other_ui | todo |  |
| toastNotifications | equicord | gateway_read, store_read, client_action, notification | todo |  |
| toggleVideoBind | equicord | input, client_action, store_read | todo | needs a camera toggle action and video state |
| toneIndicators | equicord | message_render | todo |  |
| translate | vencord | fetch, native, msg_send, message_render, message_popover, chatbar_button, context_menu, modal, settings_ui | todo |  |
| translatePlus | equicord | fetch, message_render, context_menu, message_popover, store_read | todo |  |
| triviaAI | equicord | context_menu, message_popover, fetch, send_message, client_action, store_read, store_write, settings_ui | todo |  |
| typingIndicator | vencord | channel_list, store_read | todo |  |
| typingTweaks | vencord | other_ui, store_read | todo |  |
| unindent | vencord | msg_send, message_render | ported | existing port, parity unchecked |
| unitConverter | equicord | message_popover, message_render, store_read | todo |  |
| universalMention | equicord | other_ui, store_read, settings_ui | todo |  |
| unlimitedAccounts | equicord |  | todo |  |
| unlockedAvatarZoom | vencord | media | todo |  |
| unreadBadgeCount | equicord | channel_list, store_read | todo |  |
| unsuppressEmbeds | vencord | context_menu, rest, store_read | todo |  |
| urlHighlighter | equicord | message_render, settings_ui | todo |  |
| userMessagesPronouns | vencord | message_render, store_read | todo |  |
| userpfp | equicord | datastore, fetch, context_menu, modal, other_ui, store_read, native, settings_ui | todo |  |
| userpluginInstaller | equicord | dev_tool, native, notification, message_render, modal, settings_ui | todo |  |
| userVoiceShow | vencord | member_list, message_render, profile, other_ui, voice_ui, store_read | todo |  |
| usrbg | vencord | fetch, profile, voice_ui, settings_ui | todo |  |
| validReply | vencord | message_render, rest, store_write | todo |  |
| validUser | vencord | message_render, rest, store_read, store_write, profile | todo |  |
| vcDoubleClick | vencord | channel_list, input, client_action, other_ui | todo |  |
| vcNarrator | vencord | gateway_read, audio, store_read, settings_ui | todo |  |
| vcPanelSettings | equicord | voice_ui, voice_engine, gateway_read, store_read, settings_ui | todo |  |
| viewIcons | vencord | context_menu, modal, media, store_read | todo |  |
| viewRaw | vencord | message_popover, context_menu, modal, clipboard, store_read | todo |  |
| voiceButtons | equicord | voice_ui, voice_engine, client_action, store_read | todo |  |
| voiceChannelLog | equicord | voice_ui, header_bar, context_menu, modal, gateway_read, store_read, audio, fetch, native | todo |  |
| voiceChatUtils | equicord | context_menu, rest, store_read, client_action | todo |  |
| voiceDownload | vencord | media, message_render | todo |  |
| voiceJoinMessages | equicord | gateway_read, store_read, store_write, client_action | ported | needs a friend joining voice to try |
| voiceMessages | vencord | audio, native, media, rest, send_message, msg_send_fields, context_menu, modal, other_ui | todo |  |
| voiceMessagesInBackground | equicord | voice_ui, header_bar, media, audio, gateway_read, message_render | todo |  |
| voiceMessageTranscriber | equicord | message_render, media, audio, modal, datastore, fetch, native, settings_ui, web_only | todo |  |
| voiceRejoin | equicord | gateway_read, store_read, client_action, datastore | done |  |
| voiceStats | equicord | profile, datastore, gateway_read, store_read | todo |  |
| volumeBooster | vencord | audio, voice_engine, other_ui | todo |  |
| waitForSlot | equicord | context_menu, gateway_read, store_read, client_action, notification, audio, fetch | todo |  |
| webContextMenus | vencord | context_menu, clipboard, native, web_only | n/a | web build only |
| webKeybinds | vencord | input, other_ui, web_only | n/a | web build only |
| webpackTarball | equicord | dev_tool, modal, web_only | n/a | dumps webpack modules |
| webPWA | vencord | web_only, other_ui, store_read, notification | n/a | browser only |
| webScreenShare | vencord | voice_engine, modal, store_read, store_write, web_only | n/a | browser only |
| webScreenShareFixes | vencord | voice_engine, web_only | n/a | web build only |
| whitelistedEmojis | equicord | datastore, context_menu, other_ui, settings_ui, notification, store_read, native, modal | todo |  |
| whoReacted | vencord | message_render, rest, gateway_read, store_read, store_write | todo |  |
| whosWatching | equicord | voice_ui, store_read | todo |  |
| wigglyText | equicord | message_render, settings_ui | todo |  |
| writeUpperCase | equicord | msg_send | ported | existing port, parity unchecked |
| xsOverlay | vencord | gateway_read, native, notification, audio, store_read | todo |  |
| zipPreview | equicord | media, message_render | todo |  |
