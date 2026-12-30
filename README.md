# SafeHarbor

SafeHarbor is my open-source backup tool for Windows. It backs up, restores and transfers Windows user profiles: your folders, browsers, email, Office settings, app stuff, all of it. You pick what you want, pick where it goes, and it handles the rest.

Drives die. It's not an if, it's a when. Finding out you had NO copy of your photos is the worst feeling there is, so this is my answer to that. It's also what I reach for when somebody gets a new PC and wants everything moved over from the old one.

![Home screen](shots/now.png)

## What it does

Open it up and you get three choices: **Back up**, **Restore**, or **Transfer**. From there it walks you through it step by step:

1. **Pick the source.** Choose the drive Windows is on and which user profile(s) you want. That drive doesn't have to be the one you're running from, so you can pull data off a drive from a dead PC.
2. **Pick where it goes.** You can drop it into a subfolder named by the date and/or computer name (`#DATE#`, `#COMPUTERNAME#`), so backups don't pile on top of each other. The name is the PC the files come from, also when you back up its drive from a rescue disk or another PC.
3. **Tick what you want.** Everything is laid out in four tabs: User's data, Public data, Extra files and folders, and Optional items. Each item shows where it lives, so you can see what it found before you commit.
4. **Review and launch.** You see the exact list, set your options, and hit Launch. Then you can watch it go with a live log, a progress bar, and file and size counters.

**Transfer** moves one user's stuff to another account (User A → User B). It's handy when someone made a new account, or when you're setting up a new machine.

![Picking items](shots/user.png)

## What it can back up

- **Personal folders:** Desktop, Documents, Pictures, Music, Videos, Downloads, Favorites, Links, Searches, Screenshots, Camera Roll, captures, wallpaper, Start layout, account picture, and more
- **Browsers:** Chrome, Edge, Firefox, Brave, Vivaldi, Opera, Opera GX, Chromium, Waterfox, SeaMonkey (you can skip the cache so you're not copying gigs of junk)
- **Email:** Thunderbird, Outlook (data files, signatures, rules), Windows (Live) Mail, eM Client, Postbox, Opera Mail
- **Office:** templates, custom dictionaries, AutoCorrect, startup stuff and ribbon customizations
- **Apps:**
  - Dev tools: VS Code, Windows Terminal, PowerShell profiles, Git/npm config, JetBrains
  - Chat apps: Discord, Slack, Signal, Telegram, Teams, WhatsApp, Zoom (caches, logs, crash dumps and temp files are skipped too)
  - Game saves: My Games, Minecraft
  - Media tools: OBS, Audacity, VLC
  - Lively Wallpaper: your wallpaper library, settings, and which wallpaper is on which screen (Store and installer versions). Lively itself has to be installed on the new PC
- **Cloud folders:** OneDrive, Dropbox, Google Drive, iCloud, MEGAsync. OneDrive isn't ticked for you (except on a rescue disk), but if it holds files your backup leaves out, the log warns you
- **Added fonts:** the ones that didn't come with Windows. They're added back to Windows when you restore
- **Printers:** with their drivers and settings, on every edition of Windows including Home (run SafeHarbor as administrator). USB printers and ones Windows found by itself need connecting again; their driver is put back
- **Public / shared data:** plus a list of installed software and printers, so you know what to reinstall, with the PC's model, serial number and Windows version
- **Extra files and folders:** anything else you want to throw in

### The stuff people always forget

SafeHarbor can also grab your **saved browser passwords**, your **Wi-Fi networks and keys**, your **Windows product key**, your **environment variables**, and your **Outlook account settings**. These are all off by default, so you have to tick them yourself.

**Chrome and Edge passwords** need a minute of your time. Those browsers only give their newer passwords to you, not to other programs, so before the backup starts SafeHarbor opens each browser profile and shows you where its own Export button is. Windows asks for your PIN or password, you save the file, and SafeHarbor finds it, puts it in the backup and deletes the loose copy. Skip any profile you don't need. After a restore, you import the files on the browser's own page, and SafeHarbor deletes them when you say you're done. Scheduled backups can't do this part (nobody is there to click), so their log tells you what was left out.

The passwords are in the backup as plain text. Anyone who can open the backup can read them.

It only ever reads your own machine, and it never sends any of it anywhere. It just lands in your backup so you can carry it to a new PC. Treat those backups like the sensitive stuff they are.

## Options

- **If a file's already there:** ask me, overwrite it, skip it, keep both (renames the old one), or keep whichever is newest
- **Exclusions:** skip junk by pattern, like `*.tmp`
- **Purge old files** on the destination so your backup drive doesn't fill up with stuff you deleted ages ago
- **Show total size before copy**, so you know if it'll actually fit
- **When it's done:** do nothing, play a sound, quit, or shut the computer down (great for big jobs you run overnight)
- **Open programs:** before a restore or transfer, SafeHarbor lists the open programs that are using the files (Edge likes to hide in the background) and can force close them for you
- If a file fails to copy, it tries again once before giving up and moving on, so one bad file doesn't kill the whole job

Every run saves an **HTML log**, so you can see exactly what got copied, what got skipped, and what failed.

## Updates

SafeHarbor checks this repo's GitHub Releases when it starts. If there's a newer version, it offers to update itself. It won't install ANYTHING unless the download matches the SHA-256 checksum on the release.

## Running it

Grab `safeharbor.exe` from the [Releases](../../releases) page and run it. That's it. No installer, nothing else to download.

**You'll need:** Windows 10 or 11, 64-bit.

### First run

**Windows will probably warn you.** The first time you open it, you'll likely get a blue "Windows protected your PC" box. That's because the exe isn't code-signed (signing certificates cost money and this is a free tool), not because anything's wrong with it. Click **More info**, then **Run anyway**. You only have to do it once.

Your browser or antivirus might also give it a side-eye on download. SafeHarbor can read saved browser passwords and Wi-Fi keys (only when you tick those boxes, and only from your own PC), and some scanners get nervous about that. The full source is right here, so you can read every line of it or build it yourself.

**Run it as administrator** if you want to back up other users' profiles or files Windows has locked down. The home screen tells you whether it has admin.

### On a rescue disk (Hiren's BootCD PE)

If a PC won't start, you can run SafeHarbor from Hiren's BootCD PE or another Windows PE disk. Put `safeharbor.exe` on a USB stick, boot the rescue disk and run it. It needs no graphics driver there.

It looks for the Windows installed on the PC's own drives and uses that one, not the rescue disk's. For a restore or transfer you can pick which drive to copy to, next to "To user on drive". Things that only work from inside a running Windows (saved passwords, Wi-Fi keys, new accounts, scheduled backups) aren't available there. Save your backup to a real drive: the rescue disk's `X:` drive is only memory and is wiped when you restart.

The PC's printers (with their drivers), its installed software list and its Windows product key are read straight from the drive. The same goes for a drive you've taken out of another PC, when SafeHarbor runs as administrator. Printing preferences like paper size aren't included that way. Many newer PCs have no real key to find, because their licence is tied to the hardware or a Microsoft account.

OneDrive files that were downloaded to the PC are copied like any other. Files that are only online (the ones with a cloud icon) have nothing on the drive to copy: SafeHarbor lists them as not copied, and you get them by signing in to OneDrive.

A drive locked with BitLocker has to be unlocked first.

### Checking your download (optional)

Each release also has a `safeharbor.exe.sha256` file. You don't need it to run SafeHarbor. The built-in updater uses it, and you can use it too if you want to make sure your download is the real thing. In PowerShell:

```
Get-FileHash .\safeharbor.exe -Algorithm SHA256
```

The hash it prints should match the one in the `.sha256` file.

## Building it yourself

You'll need Rust (stable, MSVC toolchain) and the VS Build Tools.

```
cargo build --release
```

The exe ends up in `target/release/safeharbor.exe`.

## License

MIT. Do what you want with it. See [LICENSE](LICENSE).
