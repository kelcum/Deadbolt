### Not Parity

- ServerList
  - Questify: selected state, there is no Quests page signal to select it on

- ChatButtons
  - chat: "any" (isAnyChat) shows in every composer
  - Vencord Buttons submenu in the textarea context menu (not showing yet)

- Notifications
  - desktop notifications are Windows x64 only and never call onClose, and show the image only when there is no icon

- MessageDecorations
  - shown above the message instead of in the header on Windows arm64, Linux arm64 and Intel macOS

- MessagePopover
  - shown in a pill of their own instead of the hover bar on Windows arm64, Linux arm64 and Intel macOS

### Needs Tested

- ProfileSections
  - Sections under Member Since in the popout and the DM sidebar on Linux and macOS

- NicknameIcons
  - Native profile rendering in live Linux x64 and Apple Silicon macOS clients
  - Account popout and DM sidebar coverage in Phoenix

- ServerList
  - icon tiles drawn with the rail face on macOS arm64
  - Windows arm64, the loader reads its image as x86-64, and Linux arm64, which has no current image to check

- UserArea
  - orangeGlow
  - removeButtonTooltips on Linux and macOS

- ChatButtons
  - action row on Linux and macOS

- Notifications
  - timeout and log limit sliders
  - bottom right and a card appearing while Phoenix is idle on Linux and macOS

- MessageDecorations
  - inline in the message header on Linux x64 and macOS arm64

- MessagePopover
  - buttons in the hover bar on Linux x64 and macOS arm64

### Not Ported

- UserSettings
- MessageEvents
- UserSettingDefinitions
- ProfileCollections
- Styles
