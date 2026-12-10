# How the original works (and what this rebuild does)

Target: `AutoBackup7Pro.exe` 7.0.9.578, 32-bit Delphi program (stripped).
Evidence: the program's form resources (TFORM1, decoded from RT_RCDATA at file offset 7125424),
its language file `Language/English.ini`, its settings file `AutoBackup.ini`, and Ghidra
pseudocode of the functions below. No decompiled code was copied; this sheet describes the
rules in plain words and the rebuild implements them in its own code.

## Wizard flow (form TFORM1)

| Step | Original panel | Notes |
|---|---|---|
| Welcome | `WelcomePanel` | "What do you want to do ?" (clRed, 19 px) at y=35; three 370x77 buttons at y=77/163/249, centred (x=215 in 800): Backup data, Restore data, Transfer data. Admin status line at the bottom (bold white 16 px). |
| Settings | `WelcomeSettingsPanel` | Step bubbles at x=4. Source system panel (32,36,764x62): source drive combo (339 wide) + Windows directory. Users panel (32,104): check list 368 wide. Backup path panel (32,266,764x95): status icon, path edit, "Backup in subfolder" + pattern combo + `\#PROFILENAME#`. Restore/Transfer use `LinkPanel` (source user => target user) and `TransferUsersSummaryPanel` ("Linked users accounts", remove with "-" or Del). |
| Items | `UserItemsPanel`, `PublicItemsPanel`, `ExtraItemsPanel`, `OptionalItemsPanel` | Tab bar (y=85, 28 high): User's data, Public data, Extra files and folders, Optional settings. Cards 386x74 in two columns (x=4 and 394), rows every 78 px: check box (5,6), label (30,6), 32x32 icon at right, path edit (5,40). Section order: Personal folders, Web browsers, Email, Office, Misc, Cloud. "Select all / Select none" at the bottom. |
| Launch | `LaunchPanel` | "Selected items :" list (4,33,792x257, rows 25 high). Check boxes at y=291/313/335 (VSS, keep folder dates, purge), after-job combo (3,361,471 wide), "If files already exist" panel (510,324,284x66), "Get total size before copy" (275,400), Launch button. |
| Job | `JobPanel` | Log list (4,29,792x216), white progress bar (3,249,794x17, Max = 10000), counters: total / copied / remaining / failed files at x=20 (boxes at x=250, 150 wide) and sizes at x=405 (boxes at x=628), rows 24 apart from y=268; "Copying file:" at y=372. Cancel button turns into Previous / Show log when finished. |

Window: client 800 x 516, minimum 816 x 555 outer, Segoe UI 16 px, buttons 165x32 at (4,394) and (632,394).

## Colours (form + `[BRANDING]` in AutoBackup.ini)

Background #4972A9, cards and tab bar #7CAFE9, card hover #80B3EA, top gradient #020281 -> #4972A9 (vertical),
title #C1C1C1 (35 px), job type label #D8D8D8, inactive tab #5D5D5D with #D4D4D4 text, tab hover #62A0C1,
"Select all" text #E5E5E5.

These are the original's colours, kept here as a record. On 2026-12-09 the person asked for their own
SafeHarbor brand instead, so the build now uses the brand's colours (header navy #0E3A5C -> harbor blue
#1C6E8C, page #1C6E8C, cards #93C3D4, teal accent #179E8E, muted #62727B, error #C03A3A), the brand's
category colours on item pictures, and the sailboat logo. The layout and the copy rules below are unchanged.

## Updates

The original announces a newer version on the welcome page, as a bold white "Get <name> <version>" link
with a download arrow, right-aligned above "What do you want to do ?" (reference picture 1). The rebuild
shows its notice in the same place. Its source is SafeHarbor's GitHub Releases (flyingpengz/SafeHarbor):
the latest release is offered when its tag is newer than this build (0.3.0, one step above the published
v0.2.0), and installed only when `safeharbor.exe` matches the SHA-256 in `safeharbor.exe.sha256`
(the same release format the SafeHarbor project already uses). The top-left button is a GitHub
(Octocat) icon that opens the GitHub page.

## What it backs up (2026-12-09)

The catalog was widened to match the latest Fab's AutoBackup and add more: on top of personal folders,
browsers, email, Office, cloud and the public/report items, it now covers more browsers (Opera GX),
developer tools (VS Code, Windows Terminal, PowerShell profiles, .gitconfig, .npmrc, JetBrains), chat
apps (Discord, Slack, Signal, Telegram, Teams, WhatsApp, Zoom), game saves (My Games, Minecraft), media
tools (OBS, Audacity, VLC) and more personal folders (Links, Searches, Screenshots, Camera Roll, captures).

A "Passwords & keys" section gathers this machine's / this user's own data for migration, each written
into a staging folder that the backup then copies: saved browser passwords (Chromium family — decrypts
this user's own logins with Windows DPAPI + the profile AES key, one CSV per profile), Wi-Fi networks and
keys (`netsh wlan export profile key=clear`, re-importable XML), the Windows product key (Base-24 decode
of the local `DigitalProductId`), environment variables and Outlook accounts (`reg export`). These read
only the local machine; nothing is sent anywhere. All are opt-in (unticked by default).

## Modern look (2026-12-09)

Kept the original's layout; softened it with rounded item-card and welcome-button corners, slightly
rounded push buttons, and accent-teal "Next"/"Launch" primary buttons.

## Copy rules — function 0x7d8a98 ("Procedure CopyFileTask")

1. Files larger than 0x3FF (1023) bytes are copied with a progress callback (CopyFileExW + routine at 0x6eff90);
   smaller ones without. Rebuild: files above 1023 bytes are copied in 1 MiB chunks so the bar moves.
2. Restore/Transfer with "remove source files": same drive (first 3 characters equal) -> MoveFileExW;
   otherwise copy then DeleteFileW of the source ("Deleting file", "Could not remove existing file").
3. After the copy, if the target does not exist: log "Copy error on file ... Trying again ..." as a WARNING
   (warning counter +1) and retry **once** (plain CopyFileW).
4. If it still fails: "Copy failed. Skipping to next file" as an error (error counter +1); if the source is gone:
   "Unable to find source file". Then the target is checked: a `\\` path that can't be reached gives
   "Unable to reach the network folder. It may be disconnected.", a missing drive gives
   "Unable to reach the target drive. It may be disconnected." with a Continue / Cancel dialog.
5. Successful copies log "Done".

## Folder naming — function 0x7d4018 and 0x8ac3f4

- `#DATE#` is replaced by the date formatted `yyyy-mm-dd` (literal near 0x8b24e4, set in 0x8ac3f4).
- `#COMPUTERNAME#` is replaced by the source computer name ([SOURCEOS] ComputerName).
- Subfolder patterns offered: `#DATE#`, `#DATE#-#COMPUTERNAME#`, `#DATE#\#COMPUTERNAME#` (default text).
- Each user goes in `<location>\<pattern>\<profile name>`; registry exports in an `archive` subfolder.
- Log file name: `Backup_Log_-_` + `yyyy-mm-dd` + `_-_` + time with ":" replaced by "-" + `.htm` (strings near 0x558b00).
- Installed software report: `InstalledSoftwareList_` + `yyyy-mm-dd` (string near 0x7ccec8).

## Settings defaults (AutoBackup.ini [CONFIG])

AlwaysOverWrite=1 (default "If files exist" = Overwrite), KeepFoldersDates=1, GetBackupSizeBeforeRun=0,
VSSEnabled=1, BackupInSubFolder=NO, CopyTimeOutInSeconds=1, PlaySoundAfterBackup=1.

## Rebuild choices (estimated or changed)

- **Keep both** renames the existing file to `name (1).ext` (the original's rename pattern was not found; estimated).
- Items are ticked automatically when found and marked "default on" in the catalog (estimated; the form starts all unchecked and the code fills them in at run time).
- The backup holds an `OpenAutoBackup.json` index (own format) so Restore knows where each item came from.
- The original's registry exports (Outlook Express, IE settings, MAPI profiles, network drives), VSS snapshots,
  NirSoft password/key tools, scheduled tasks, emailing logs, creating user accounts and taking ownership are
  not in this version.
- `CopyTimeOutInSeconds=1` is a setting in the original's file; its use in the copy loop was not traced (not used here).
