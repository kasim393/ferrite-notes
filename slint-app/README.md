# Ferrite Notes in Slint (experiment)

The same app with a native [Slint](https://slint.dev) window instead of a WebView, built to
compare the two. The database, search, sync, export and backups are the Tauri app's own files
(`src/main.rs` includes them from `../src-tauri/src`); only the interface is new.

Run it: `cargo run --release`. Tests: `cargo test`. It keeps its own notes in
`%APPDATA%\com.ferritenotes.slint`, or in `./data` when a file named `portable` is next to
the exe. It never opens the Tauri app's notes.

## Results (2026-12-30)

Windows 11, i5-14400, release builds, portable copies, 1000 × 680 window unless noted.

| | Tauri | Slint |
|---|---|---|
| Start → notes on screen, 7 notes (median of 7) | 357 ms | 75 ms |
| Start → notes on screen, 5,000 notes | 425 ms | 92 ms |
| Private memory, 7 notes | 112 MB (7 processes) | 7.5 MB (1 process) |
| Private memory, 5,000 notes | 131 MB | 12 MB |
| CPU for 4 s of scrolling a 600-line note | 0.8 s | 1.3 s |
| The same, maximized (1920 × 1040) | 1.7 s | 2.4 s |
| CPU when idle | 0 % | 0 % |
| exe / zipped exe | 6.8 / 3.3 MB | 12.0 / 6.6 MB |

- The start is timed from outside: from starting the process until a screenshot of its window
  shows text in the note list. The first start of a newly copied exe is slower for both (about
  0.6 s and 0.25 s).
- Scrolling: 30 steps a second of 60 px. Both draw on the CPU (the Tauri app uses `--disable-gpu`).
  Slint gets its input as posted window messages, Tauri over the DevTools protocol. The Slint
  figure includes a mouse-move message per step.
- Not measured: typing latency, battery, Linux, macOS, Android.

`docs/tauri-left-slint-right.webp` shows the themes side by side.

## Missing compared with the Tauri app

- Find and replace, Share as PDF, images and real tables in the preview.
- "One running copy", remembering the window's size and place, "Open data folder".
- Text being composed with an IME isn't shown inline. Screen readers can't read the note text.
- Small differences in looks: tighter gap after checkboxes, wider inline code, no cut corner on
  Cyber's + button.
- Android: Slint supports it, but this hasn't been built or tried there.

## How the editor works

Slint has no rich text editor, so this one is our own (`src/doc.rs`, `src/editor.rs`): Parley
lays out each line, and Slint draws only the visible ones. A hidden text field receives the
keyboard and clipboard. That is the main cost of switching: every editor feature CodeMirror
gives us for free has to be written and maintained here.
