# SafeHarbor

SafeHarbor is my open-source backup tool for Windows. You pick what you want backed up, pick where it goes, and it handles the rest. That's the whole idea.

Drives die. It's not an if, it's a when, and finding out you had NO copy of your photos is the worst feeling there is. So this is my answer to that.

This is a from-scratch rewrite (0.2). The old version is still around on the `legacy-0.1` branch if you want it, but everything here is new code.

## What it does

- Backs up whatever files and folders you pick — either a straight folder copy or packed into a zip
- Has tick-boxes for the usual stuff (Documents, Desktop, Pictures, Downloads), your browsers (Chrome, Edge, Brave, Vivaldi, Firefox, Opera GX…), mail (Thunderbird, a thorough Outlook grab — data files, signatures, rules, templates, and an account-settings export), plus dev configs (VS Code, Windows Terminal, Git, SSH), chat apps (Discord, Slack, Signal, Telegram, Teams), and game saves (Documents\My Games, Minecraft, Steam) — so you're not digging through AppData yourself
- Can back up the things people always forget: your saved browser passwords, your Wi-Fi networks, and your Windows product key — all read straight off your own machine, nothing leaves it
- Skips junk with patterns like `*.tmp` or `**/node_modules/**`
- Makes a fresh dated backup each run and cleans up the old ones so your drive doesn't fill up
- Zips carry a checksum for every file, so a restore can actually prove your stuff came back intact
- Puts everything back where it came from when you restore, or into any folder you point it at
- Moves one Windows user's data over to another account (or another PC) — handy when you set up a new machine
- Can email you the log after a run, if you want that
- Runs on a schedule through Windows Task Scheduler, so you can set it and forget it
- Checks GitHub for new versions and updates itself — and it won't install anything whose checksum doesn't match

Your settings and logs live in `%APPDATA%\SafeHarbor`.

## Using it

Double-click `safeharbor.exe` for the window. Pick Back up / Restore / Transfer, then the backup wizard walks you through it: choose the source drive and which user profile(s) to pull from, pick where the backup goes, tick what you want across four tabs (User's data, Public data, Extra files and folders, Optional items), and review the exact list before you hit Launch. There's a live log and progress bar while it runs.

If you like the command line:

```
safeharbor list
safeharbor backup --source C:\Work --dest E:\Backups
safeharbor backup --source C:\Work --dest E:\Backups --zip
safeharbor backup --item desktop --item chrome --item wifi_keys --dest E:\Backups
safeharbor restore --from "E:\Backups\My backup_2026-12-07_210000.zip"
safeharbor restore --from "E:\Backups\My backup_2026-12-07_210000.zip" --to D:\Restored
safeharbor verify --zip "E:\Backups\My backup_2026-12-07_210000.zip"
safeharbor import --ini C:\Old\AutoBackup.ini --dest E:\Backups --source-drive D --save
safeharbor transfer --job "My backup" --from-user Alice --to Bob
safeharbor schedule "My backup" --every weekly --day SUN --time 21:00
safeharbor update
```

Run `safeharbor --help` to see everything.

## A note on the password / key backup

SafeHarbor can pull your saved browser passwords, Wi-Fi keys and Windows key into a backup. It only ever reads your own machine, using the same Windows mechanisms the apps themselves use, and it never sends any of it anywhere — it just lands in your backup so you can carry it to a new PC. Treat those backups like the sensitive stuff they are.

SafeHarbor needs to run as administrator (for shadow copies, other users' profiles, and locked files), so you'll see the UAC prompt.

## Building

You'll need Rust (stable, MSVC) and the VS Build Tools.

```
cargo build --release
cargo test
```

The release build is what asks for administrator; debug builds don't, which keeps the tests runnable.

## License

MIT. Do what you like with it.

The UI font is [Inter](https://rsms.me/inter/) by Rasmus Andersson, bundled under the SIL Open Font License 1.1 (see `assets/fonts/Inter-OFL.txt`).
