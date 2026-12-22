# Equicord for Discord Phoenix, Apple silicon test build

1. Quit Discord Phoenix.
2. In Terminal, from this folder:

   ```sh
   cd ~/Downloads/equicord-macos-arm64
   xattr -dr com.apple.quarantine .
   ./equicord-inject
   ```

The first run copies `/Applications/Discord Phoenix.app` to `~/Applications/Equicord Phoenix.app`, signs the copy ad hoc and starts it with Equicord loaded. Later runs reuse the copy and copy again after Discord Phoenix updates. Keep this folder where it is, the copy loads `libequicord.dylib` from here.

Discord Phoenix somewhere else:

```sh
./equicord-inject "/path/to/Discord Phoenix.app"
```

Your own name and icon:

```sh
./equicord-inject --name "My Chat" --icon /path/to/icon.png
```

Closing Terminal closes Discord. After the first run you can also open Equicord Phoenix from `~/Applications` instead.

macOS may ask again for keychain, camera or microphone access for the copy. Allow it.

## Send back

- `~/.local/share/equicord/equicord.log`
- the Terminal output
- if it crashed, the newest `Discord*.ips` from `~/Library/Logs/DiagnosticReports`
