# SafeHarbor

SafeHarbor is, to me, an open-source alternative to AutoFab's Backup program, for Windows. You pick what you want backed up, pick where it goes, and it handles the rest. That's pretty much it.

Drives die. It's not a matter of if, it's when, and finding out you had NO backup of your pictures is honestly the worst feeling. So yeah, this is my answer to that.

![SafeHarbor](screenshots/backup.png)

## What it does

- Backs up whatever files and folders you pick, either as a regular folder copy or packed into a zip
- Has checkboxes for the usual stuff like Documents, Desktop, Pictures, Downloads, and your Chrome, Edge, Brave, Firefox or Thunderbird profiles, so you don't have to go digging through AppData
- Lets you skip junk with patterns like `*.tmp` or `**/node_modules/**`
- Can make a new dated backup every time it runs and clean up the old ones so your drive doesn't fill up
- Puts stuff back where it came from when you restore, or into whatever folder you want
- Checks every file against a checksum when restoring, so you actually know your stuff came back right
- Runs on a schedule (daily or weekly) through Windows Task Scheduler, so you can set it and forget it
- Keeps logs if you ever need to see what happened
- Checks here on GitHub for new versions and can update itself. It won't install anything unless the download matches the checksum GitHub shows for it

Your settings and logs live in `%APPDATA%\SafeHarbor`.

## Using it

Open `safeharbor.exe` and you get the window. Make a job, add your folders, hit "Back up now". Done.

If you're more of a command line person (no judgment), it does that too:

```
safeharbor backup --job "My backup"
safeharbor backup --source C:\Work --dest E:\Backups
safeharbor restore --from "E:\Backups\My backup_2026-12-04_210000.zip"
safeharbor restore --from "E:\Backups\My backup_2026-12-04_210000.zip" --to D:\Restored
safeharbor list
safeharbor schedule "My backup" --every weekly --day SUN --time 21:00
safeharbor update
```

Run `safeharbor --help` to see everything.

A couple of nerdy extras: if you put `{drive}` at the start of a path, SafeHarbor swaps in whatever drive you tell it to, which is handy if you're backing up a drive that's plugged into a different computer. It can also pull the file and folder lists out of an old INI job file with `safeharbor import-ini`.

## Building it yourself

You'll need Rust and the Visual Studio C++ build tools. Then:

```
cargo build --release
```

The exe ends up in `target\release`.

## Heads up

This is a personal project, so there are probably some rough edges. If something breaks or you have an idea, open an issue and I'll take a look when I can.

And yes - I did use AI to help create this port. There is nothing wrong with using AI as a helper.
