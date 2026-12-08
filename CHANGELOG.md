# Changelog

## 0.2.0 — 2026-12-08

This is a from-scratch rewrite. If you were on 0.1, basically everything here is new — new code, new window, new backup engine. The old version is still on the `legacy-0.1` branch (and the `v0.1.0` tag) if you want it.

### The window
- A proper home screen: **Back up**, **Restore**, or **Transfer**.
- Backup is a step-by-step wizard — pick the **source drive** and which **user profile(s)** to grab, pick **where it goes** (with optional `#DATE#` / `#COMPUTERNAME#` / `#PROFILENAME#` subfolders), **tick what you want** across four tabs (User's data, Public data, Extra files and folders, Optional items), then **review** the exact list and hit **Launch**.
- Each item shows where it lives and turns red **"Not found"** when it isn't there.
- **Transfer** moves one Windows user's data to another (A → B) — on this PC, or into a folder for a new machine.

### What it backs up
- The usual personal folders, your browsers, mail (a thorough Outlook grab — data files, signatures, rules, templates, and an account-settings export), dev configs, chat apps, and game saves.
- Public/shared data, installed-software and printers lists, and environment variables.
- The stuff people always forget: saved browser passwords, Wi-Fi keys, and your Windows product key — all read off your own machine, nothing ever leaves it.

### Under the hood
- Folder or zip backups; zips carry a SHA-256 for every file, so a restore can actually prove your stuff came back intact.
- Restore puts things back where they came from, or anywhere you point it.
- Skips junk (temp files, OST caches, `node_modules`…) by default.
- Command line, Task Scheduler scheduling, and email-the-log are all there.
- Updates itself from GitHub Releases — and won't install anything whose checksum doesn't match.

Runs as administrator (needed for shadow copies, other users' profiles, and locked files).

## 0.1.0

The original release. Preserved on the `legacy-0.1` branch and the `v0.1.0` tag.
