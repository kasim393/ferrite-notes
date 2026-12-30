<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="112" alt="Ferrite Notes icon: the iron tile, Fe">

# Ferrite Notes

Fast, light, offline-first notes for quick thoughts, task lists and bug lists.

Windows · Android

<a href="https://slint.dev"><img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" height="80" alt="Made with Slint"></a>

</div>

![Ferrite Notes on Windows: a list of notes on the left, a task list open on the right](docs/screenshots/macos-light.webp)

Ferrite Notes is a small notes app written in Rust, with a native window made with
[Slint](https://slint.dev). It opens in about a tenth of a second, uses about 11 MB of memory,
works fully offline, and keeps your notes as plain Markdown in a local SQLite database. If you
want your notes on several devices, it syncs through a free Cloudflare Worker that **you** run,
so nobody else ever holds your notes.

Ferrite Notes is inspired by [Simplenote](https://simplenote.com): the same idea of fast,
plain notes that just sync, with tasks, themes and self-hosted sync added.

> **New: the app moved from Tauri to Slint** ([why, with a
> benchmark](#why-we-moved-from-tauri-to-slint)). This page describes the Slint version. It has
> no release yet, so for now you [build it yourself](#build-from-source).

## Features

- **Tasks that click.** Type `[]` to start a task, click the box to tick it, or press
  `Ctrl+Enter` to tick every selected line. The list shows progress, like "2 of 5".
- **Markdown, quietly.** Write plain text; switch a note to preview for headings, tables,
  links, images, coloured code and Mermaid diagrams, laid out like on GitHub.
- **Find and replace** inside a note.
- **Instant search** across every note (about 5 ms for 5,000 notes).
- **Pin, trash and restore.** Trash empties itself after 30 days.
- **Share as PDF.**
- **Two themes:** macOS and E-ink, each light and dark.
- **Offline first, optional sync** through your own free Cloudflare Worker.
- **Portable mode:** run it from a USB stick; everything stays in a folder next to the app.
- **Your data stays yours:** export every note as `.md` files in a zip, and get a daily
  backup of the last 7 days. No accounts, no tracking.
- **Small:** one 15.5 MB program, an 8.2 MB portable zip. The Android app is 18.8 MB.

## Screenshots

| | |
|---|---|
| ![macOS theme, dark](docs/screenshots/macos-dark.webp) | ![The preview: the same note with headings, tasks and links laid out](docs/screenshots/preview.webp) |
| macOS (dark) | Preview |
| ![E-ink theme, light: black on paper](docs/screenshots/eink-light.webp) | ![E-ink theme, dark](docs/screenshots/eink-dark.webp) |
| E-ink (light) | E-ink (dark) |

Pick a theme in **Settings** (the gear at the bottom of the sidebar). Both follow your system's
light or dark mode, or you can fix one.

## Download

The Slint version isn't on the [Releases](https://github.com/kasim393/ferrite-notes/releases) page
yet. The latest release there, 0.1.1, is the older Tauri version: an installer or a portable zip
for Windows, an AppImage / `.deb` / `.rpm` for Linux, and a `.dmg` for macOS.

If you use its portable version, you can switch and keep your notes: close the app, make a copy
of the `data` folder, then replace `ferrite-notes.exe` with the new one.

The released builds aren't code-signed yet, so Windows SmartScreen may warn ("More info → Run
anyway") and macOS may need right-click → Open the first time. Instead, every file is
built by GitHub Actions from this repository's public code, with a published checksum and
a signed build attestation, so you can check exactly where it came from:

```bash
gh attestation verify Ferrite.Notes_0.1.1_x64-setup.exe --repo kasim393/ferrite-notes
```

You can also compare a download with the `SHA256SUMS-*.txt` file in the release
(`Get-FileHash <file>` in PowerShell, `shasum -a 256 <file>` on macOS and Linux).

## Build from source

You need [Rust](https://rustup.rs) (stable), and on Windows the Microsoft C++ Build Tools.

```bash
git clone https://github.com/kasim393/ferrite-notes.git
cd ferrite-notes/slint-app
cargo run --release      # build and run the app
cargo test               # run the tests
node package.mjs         # Windows portable zip in release/ (needs Node.js)
```

For Android 10 or newer, you also need the Android SDK and NDK, a JDK, Node.js, and the Rust
target `aarch64-linux-android`. Set `ANDROID_HOME`, `NDK_HOME` and `JAVA_HOME`, then:

```bash
node android/build.mjs   # target/android/ferrite-notes-arm64.apk
```

The app is signed with Android's debug key, which is fine for your own phone.
macOS and Linux haven't been tried yet. To build the Tauri version, see the
[`tauri` branch](https://github.com/kasim393/ferrite-notes/tree/tauri#build-from-source).

## Sync between devices (optional)

Sync runs on a tiny Cloudflare Worker with a D1 database, on a free Cloudflare account that
you own. Setup takes about five minutes:

```bash
cd worker
npm install
npx wrangler login
npm run setup
```

It prints a **Sync URL** and a **Sync token**. Paste both into **Settings** on every device.
Details, costs (free for personal use) and troubleshooting are in
[worker/README.md](worker/README.md).

Sync is last-write-wins per note, and nothing is ever lost: if two devices edit the same
note, the other version is kept as a "Conflict copy".

## Portable mode

Put an empty file named `portable` (or `portable.txt`) next to `ferrite-notes.exe`. The app
then keeps all its data in a `data` folder beside it. The portable zip already includes this file.

## Your data

- Notes live in a SQLite database: `%APPDATA%\com.ferritenotes.slint` on Windows (or the
  `data` folder in portable mode). **Settings → Your notes** shows the exact path.
- **Export all notes** writes a zip of plain `.md` files that any editor can open.
- A backup of the database is made once a day; the last 7 are kept in `backups/`.
- The app sends nothing anywhere except to your own sync server, if you set one up.
  Images from the web in a note's preview are downloaded from their sites, as in a browser.

## Keyboard shortcuts

| Keys | Action |
|---|---|
| `Ctrl+N` | New note |
| `Ctrl+F` | Search all notes, or find in the note you're typing in |
| `Ctrl+H` | Find and replace in the note |
| `Ctrl+B` | Show or hide the sidebar |
| `Ctrl+P` | Preview or edit |
| `Ctrl+Shift+P` | Pin or unpin |
| `Ctrl+Enter` | Tick or untick the task(s) on the selected lines |
| `[]` at a line start | Start a task |
| `Ctrl+Backspace` (outside the editor) | Move the note to the trash |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo |
| `Esc` | Close the find bar or clear the search |

## Why we moved from Tauri to Slint

A Tauri app draws its window with a web browser engine. For a small notes app, that engine was
most of the start time and nearly all of the memory, and no tuning of our own code could change
that. [Slint](https://slint.dev) draws the window itself, in the same Rust program. The notes
database, search and sync are the same code in both.

| | Tauri | Slint |
|---|---|---|
| Windows: start until the notes show | 0.40 s | **0.08 s** |
| Windows: the same with 5,000 notes | 0.50 s | **0.10 s** |
| Windows: memory | 112 MB | **11 MB** |
| Windows: portable zip | **3.3 MB** | 8.2 MB |
| Windows: processor time for 4 s of scrolling | **0.8 s** | 1.2 s |
| Android: start until the notes show | 1.25 s | **0.32 s** |
| Android: memory | 341 MB | **91 MB** |

Measured on Windows 11 (i5-14400) and a motorola edge 70 fusion, in December 2026.

What it costs: a bigger download, a little more work while scrolling, no Cyber theme, no screen
reader support for the note text, and no macOS or Linux version yet. How it was measured and what
else differs is in [slint-app/README.md](slint-app/README.md). The last Tauri-only code is on the
`tauri` branch.

## How it's built

- **App** ([slint-app](slint-app)): the window, the editor, the preview and the PDFs, in Rust and
  Slint, for Windows and Android.
- **Core** ([src-tauri/src](src-tauri/src)): SQLite with FTS5 search, sync client, export and
  backups, shared by both versions.
- **Older Tauri interface** ([src](src)): Svelte 5 and CodeMirror 6. It stays here while the Slint
  version is new.
- **Sync server** ([worker](worker)): a Cloudflare Worker in TypeScript with D1.

[slint-app/README.md](slint-app/README.md) explains how the Slint version works and how it was
measured. [CLAUDE.md](CLAUDE.md) has the reasons behind the main decisions, and
[PLAN.md](PLAN.md) is the original plan; both were written for the Tauri version.

## Contributing

Bug reports, ideas and pull requests are welcome. Please read
[CONTRIBUTING.md](CONTRIBUTING.md) first. To report a security problem, see
[SECURITY.md](SECURITY.md).

## Thanks

- [Simplenote](https://simplenote.com), the inspiration for an app that stays out of your way.
- [Slint](https://slint.dev), [SQLite](https://sqlite.org), [resvg](https://github.com/linebender/resvg),
  [krilla](https://github.com/LaurenzV/krilla) and the other open-source projects this is built
  on, and [Tauri](https://tauri.app), [Svelte](https://svelte.dev) and
  [CodeMirror](https://codemirror.net), which the first version was built on.
- [Lucide](https://lucide.dev) for the icons.

## Why "Ferrite"?

Ferrite is a form of iron, a nod to Rust, the language it's built in. And it ends just like
"write", which is what you do here.

## License

[MIT](LICENSE) © 2026 Kasim. Icons adapted from [Lucide](https://lucide.dev) (ISC); see
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
