# Ferrite Notes in Slint (experiment)

The same app with a native [Slint](https://slint.dev) window instead of a WebView, built to
compare the two. The database, search, sync, export and backups are the Tauri app's own files
(`src/lib.rs` includes them from `../src-tauri/src`); only the interface is new.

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
| exe / zipped exe | 6.8 / 3.3 MB | 12.4 / 5.9 MB |

- The start is timed from outside: from starting the process until a screenshot of its window
  shows text in the note list. The first start of a newly copied exe is slower for both (about
  0.6 s and 0.25 s).
- Scrolling: 30 steps a second of 60 px. Both draw on the CPU (the Tauri app uses `--disable-gpu`).
  Slint gets its input as posted window messages, Tauri over the DevTools protocol. The Slint
  figure includes a mouse-move message per step. CPU times vary by about a quarter between runs.
- Both use next to no CPU when idle.
- Typing in a note of 1,000 or 5,000 lines takes about 0.02 ms per key in our own code (laying the
  line out again, not drawing it). Opening one takes 14 or 70 ms.
- Not measured: battery, Linux, macOS.

On a phone (motorola edge 70 fusion, Android 17, arm64), Tauri 0.1.1 as installed for daily use and
a release build of this one:

| | Tauri | Slint |
|---|---|---|
| Tap → notes on screen, cold (median of 8 and 10) | 1.25 s | 0.29 s |
| Memory with the list open (PSS) | 341 MB (167 app + 174 WebView) | 69 MB |
| APK | 17.6 MB | 15.9 MB |

- Both apps write `ferrite-startup: shown_unix_ms=…` to logcat after the first picture; the time counts
  from just before `am start`. The Tauri app had the user's own notes, this one three.
- Scrolling a long preview with images: no dropped or late frames at 90 Hz (SurfaceFlinger's timestats),
  and 101 MB afterwards. Not compared, as that meant opening the user's notes in the Tauri app.

`docs/tauri-left-slint-right.webp` shows the themes side by side, from when both had Cyber.

## Missing compared with the Tauri app

- Text being composed with an IME isn't shown inline. Screen readers can't read the note text.
- Android: after leaving an empty task, the keyboard once stayed in capitals.

Different on purpose or by nature:

- Share as PDF (`src/pdf.rs`) writes the file itself and opens it, instead of going through the
  system's print dialog. It goes to Downloads, or next to the app in portable mode.
- Web images in the preview are PNG, JPEG, GIF (first frame), WebP or SVG, over `https:` only. An
  SVG can't open other files or addresses.
- The preview follows GitHub's rules and spacing (checked against `marked` with
  `github-markdown-css`), so it also has footnotes, links from bare addresses, tinted table rows
  and lines under big headings.
- Code blocks with a known language get colours from our own small highlighter (`src/code.rs`): it
  finds comments, strings, numbers, keywords and names, and doesn't really parse the code.
- Mermaid diagrams are drawn by the `mermaid-svg` crate, in the theme's colours. That runs in a
  second copy of the program (`src/diagram.rs`), which ends itself after 3 seconds, so a bad
  diagram can't hang or crash the app: it is shown as code. Known faults: a merge in a git graph
  is drawn to the wrong commit, Gantt charts keep the library's own colours, and text on a pale
  colour set in the diagram itself is hard to read in dark mode.
- The Cyber theme was removed here (2026-12-30); a saved "cyber" shows macOS.
- Of raw HTML, only simple tags work (`<br>`, `<b>`, `<i>`, `<s>`, `<u>`, `<code>`, `<kbd>` and
  the like). Other tags are shown as text.

## Android

`node android/build.mjs arm64` (or `x86_64` for an emulator) makes
`target/android/ferrite-slint-<abi>.apk`, signed with the debug key; `--check` only runs clippy.
It needs `JAVA_HOME`, `ANDROID_HOME`, `NDK_HOME` and the Rust target, and no Gradle. The package is
`com.ferritenotes.slint`, so it installs next to the Tauri app and never touches its notes.

- The list and the note are separate screens, and the back gesture goes from settings or a note to
  the list. A long press selects a word and opens Cut / Copy / Paste / Select all; the two round
  handles change the selection.
- Phone keyboards suggest and correct words, so on Android the hidden text field holds a copy of
  the cursor's line, and `Editor::set_field` takes over what the keyboard changed in it.
- The PDF and the export go to Downloads, then the share sheet opens (`android/MainActivity.java`).
- Tried by hand on the phone: typing with suggestions, tasks, selecting, search, pin, trash, preview with
  images and diagrams, PDF, export, both themes, turning the screen, and closing the app while typing.
  Sync works there too. Not tried: opening a link.
- Slint stops a list the moment the finger lifts when the phone's animations are off, which other
  Android apps don't do. `keep_gliding` in `src/system_android.rs` turns the glide back on.
- Android's start screen stays until our first picture is drawn (`surfaceRedrawNeededAsync` in
  `MainActivity.java`). Without that, the screen was black for about 60 ms.
- To see this layout on a PC, run a debug build with `FERRITE_TOUCH=1` in a narrow window.

## How the editor works

Slint has no rich text editor, so this one is our own (`src/doc.rs`, `src/editor.rs`): Parley
lays out each line, and Slint draws only the visible ones. A hidden text field receives the
keyboard and clipboard. That is the main cost of switching: every editor feature CodeMirror
gives us for free has to be written and maintained here.

An edit lays out only the lines it touches, unless it starts or ends a code block, and an undo step
keeps only what those lines were. Of the editor and the preview, only the one on the screen is laid
out. After a save, only that note's row in the list is read again.

## Keeping it small

- `vendor/parley_engine` is Slint's text library without its 3 MB of word lists for Thai, Lao, Khmer,
  Burmese, Chinese and Japanese, which Slint always turns on. The text looks the same, but a line may
  break inside a Thai, Lao, Khmer or Burmese word, and a double click doesn't find words in any of
  the six. When Slint moves to another parley version: copy that one here, and rename the feature
  `complex-scripts` in `src/analysis.rs` to `word-lists` as in this copy. `cargo` warns when the copy
  isn't used.
- PDF, diagram and network crates are built with `opt-level = "z"` (0.6 MB less; making a PDF of
  1,000 lines went from 31 to 62 ms). Not the picture crates: those got two to three times slower.
