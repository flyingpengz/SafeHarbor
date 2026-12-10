# SafeHarbor

A simple wizard for Windows that **backs up, restores and transfers** user profiles — personal
folders, browsers, email, Office settings, cloud copies and public/shared data — with live progress,
file‑conflict choices, exclusions, extra files/folders and an HTML log.

Written in Rust with [egui](https://github.com/emilk/egui).

## What it can back up

- **Personal folders:** Desktop, Documents, Pictures, Music, Videos, Downloads, Favorites, Links,
  Searches, Screenshots, Camera Roll, captures, wallpaper, Start layout, avatar, and more.
- **Browsers:** Firefox, SeaMonkey, Waterfox, Edge, Chrome, Opera, Opera GX, Chromium, Vivaldi, Brave
  (cache can be skipped).
- **Email:** Thunderbird, Outlook data files / signatures / rules, Windows (Live) Mail, Opera Mail,
  Postbox, eM Client.
- **Office:** templates, custom dictionaries, AutoCorrect, startup and ribbon customizations.
- **Apps:** developer tools (VS Code, Windows Terminal, PowerShell profiles, Git/npm config,
  JetBrains), chat (Discord, Slack, Signal, Telegram, Teams, WhatsApp, Zoom), game saves
  (My Games, Minecraft), media tools (OBS, Audacity, VLC) and others.
- **Cloud copies:** OneDrive, Dropbox, Google Drive, iCloud, MEGAsync, Hubic.
- **Public / shared data** and reports: installed software and printers lists.
- **Passwords & keys (your own data, for migration):** saved browser passwords, Wi‑Fi networks &
  keys, the Windows product key, environment variables and Outlook account settings. These read only
  from the local machine, are opt‑in, and are never sent anywhere.

## Build

```
cargo build --release
```

The executable is `target/release/safeharbor.exe`.

## Updates

SafeHarbor checks this repository's GitHub Releases on start‑up. When a newer release is published
(with a `safeharbor.exe` asset and a matching `safeharbor.exe.sha256`), it offers to download and
install it, verifying the SHA‑256 before replacing itself.

## License

MIT — see [LICENSE](LICENSE).
