# Ferrite Notes in Slint (experiment)

The same app with a native [Slint](https://slint.dev) window instead of a WebView, built to
compare the two. The database, search, sync, export and backups are the Tauri app's own files
(`src/main.rs` includes them from `../src-tauri/src`); only the interface is new.

Run it: `cargo run --release`. Tests: `cargo test`. It keeps its own notes in
`%APPDATA%\com.ferritenotes.slint`, or in `./data` when a file named `portable` is next to
the exe. It never opens the Tauri app's notes. Starting it a second time brings the running
copy's window to the front.

## Results (2026-12-30)

Windows 11, i5-14400, release builds, portable copies, 1000 × 680 window unless noted.

| | Tauri | Slint |
|---|---|---|
| Start → notes on screen, 7 notes (median of 7) | 344 ms | 77 ms |
| Start → notes on screen, 5,000 notes | 416 ms | 87 ms |
| Private memory, 7 notes | 115 MB (7 processes) | 8 MB (1 process) |
| Private memory, 5,000 notes | 133 MB | 13 MB |
| CPU for 4 s of scrolling a 600-line note | 0.8 s | 1.2 s |
| The same, maximized (1920 × 1040) | 1.7 s | 2.4 s |
| exe / zipped exe | 6.8 / 3.3 MB | 14.2 / 7.5 MB |

- The start is timed from outside: from starting the process until a screenshot of its window
  shows text in the note list. The first start of a newly copied exe is slower for both (about
  0.6 s and 0.25 s).
- Scrolling: 30 steps a second of 60 px. Both draw on the CPU (the Tauri app uses `--disable-gpu`).
  Slint gets its input as posted window messages, Tauri over the DevTools protocol. The Slint
  figure includes a mouse-move message per step. CPU times vary by about a quarter between runs.
- Both use next to no CPU when idle.
- Not measured: typing latency, battery, Linux, macOS, Android.

`docs/tauri-left-slint-right.webp` shows the themes side by side.

## Missing compared with the Tauri app

- Text being composed with an IME isn't shown inline. Screen readers can't read the note text.
- Android: Slint supports it, but this hasn't been built or tried there.

Different on purpose or by nature:

- Share as PDF (`src/pdf.rs`) writes the file itself and opens it, instead of going through the
  system's print dialog. It goes to Downloads, or next to the app in portable mode.
- Web images in the preview are PNG, JPEG, GIF (first frame) or WebP, over `https:` only.
- Raw HTML in a note is shown as text, not rendered.

## How the editor works

Slint has no rich text editor, so this one is our own (`src/doc.rs`, `src/editor.rs`): Parley
lays out each line, and Slint draws only the visible ones. A hidden text field receives the
keyboard and clipboard. That is the main cost of switching: every editor feature CodeMirror
gives us for free has to be written and maintained here.
