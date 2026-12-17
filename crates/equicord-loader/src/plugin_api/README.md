### Not Parity

- ServerList
  - nudgeOnClick
  - tile shape and colour on hover and when selected on arm64
  - Questify: selected state, Queue All Quests in the right click menu

- ChatButtons
  - chat: "any" (isAnyChat) shows in every composer
  - Vencord Buttons submenu in the textarea context menu (not showing yet)

- Notifications
  - desktop notifications are Windows x64 only, show no image and never call onClose
  - hover pause and the close button of a card do not work on Windows

- MessageDecorations
  - shown above the message instead of in the header on Windows arm64, Linux arm64 and Intel macOS

- MessagePopover
  - shown in a pill of their own instead of the hover bar on Windows arm64, Linux arm64 and Intel macOS
  - the scroll arrows jump instead of scrolling smoothly

### Needs Tested

- ProfileSections
  - Sections under Member Since in the popout and the DM sidebar on Windows, Linux and macOS
  - isSideBar is always false, the DM sidebar is not told apart from the popout

- NicknameIcons
  - Native profile rendering in live Linux x64 and Apple Silicon macOS clients
  - Account popout and DM sidebar coverage in Phoenix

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
