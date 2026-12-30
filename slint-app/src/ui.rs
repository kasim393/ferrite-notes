//! Connects the Slint interface to the notes core: the counterpart of the Tauri app's
//! `store.svelte.ts`. Everything here runs on the UI thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Global, Model, SharedString, Timer, TimerMode, VecModel, Weak};

use crate::doc::{bold_weight, Decor, Doc, Fonts, Ink, Line, Pos, Rect};
use crate::editor::{Editor, Field, Key};
use crate::error::AppResult;
use crate::notes::{self, ListFilter, NoteSummary};
use crate::pictures::{self, Loaded, Picture};
use crate::sync::{self, SyncState, SyncStatus, Trigger};
use crate::{diagram, export, pdf, preview, settings, system, themes, util};
use crate::{App, AppState, AppWindow, BoxPiece, ImagePiece, Note, Palette, RectPiece, Row, SettingsPage, TextPiece, Theme};

const SAVE_DELAY: Duration = Duration::from_millis(400);
/// A search starts when no letter has come for this long.
const SEARCH_DELAY: Duration = Duration::from_millis(120);
/// The note's margins: the same as the editor's in the Tauri app.
const TOP: f32 = 20.0;
const BOTTOM: f32 = 56.0;
/// Extra lines drawn above and below the visible part, so short scrolls need no update.
const OVERSCAN: f32 = 500.0;

/// The space to the left of the text, and to the right.
fn left() -> f32 {
    if touch() { 22.0 } else { 34.0 }
}

/// On a phone. Debug builds can pretend to be one: set `FERRITE_TOUCH`.
fn touch() -> bool {
    static TOUCH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TOUCH.get_or_init(|| system::PHONE || (cfg!(debug_assertions) && std::env::var_os("FERRITE_TOUCH").is_some()))
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// Runs `f` with the interface state, if the app is still up.
pub fn with(f: impl FnOnce(&mut Ui)) {
    UI.with_borrow_mut(|ui| {
        if let Some(ui) = ui {
            f(ui);
        }
    });
}

/// What the Tauri app keeps in localStorage.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Remembered {
    last_note: Option<String>,
    preview: Vec<String>,
    collapsed: bool,
    /// Computers only: the window's place and size in physical pixels, when it isn't maximized.
    window: Option<(i32, i32, u32, u32)>,
    maximized: bool,
}

pub struct Ui {
    window: Weak<AppWindow>,
    state: Arc<AppState>,
    fonts: Fonts,
    palette: Palette,
    code: themes::Code,
    /// The theme and its mode, such as "eink-dark".
    style: String,
    remembered: Remembered,
    current: Option<notes::Note>,
    editor: Editor,
    preview_doc: Doc,
    previewing: bool,
    /// The room for the note's text; 0 until the window has been laid out.
    width: f32,
    dirty: bool,
    save_timer: Timer,
    search_timer: Timer,
    trash: bool,
    /// Seconds to add to UTC for local time.
    utc_offset: i64,
    /// The part of the note handed to Slint, in document coordinates.
    drawn: (f32, f32),
    rows: Rc<VecModel<Row>>,
    pieces: Rc<VecModel<TextPiece>>,
    backs: Rc<VecModel<RectPiece>>,
    selection: Rc<VecModel<RectPiece>>,
    boxes: Rc<VecModel<BoxPiece>>,
    images: Rc<VecModel<ImagePiece>>,
    /// Web images of the open note.
    pictures: HashMap<String, Picture>,
    /// "Share as PDF" was pressed while they were still loading.
    share_waiting: bool,
    /// The find panel is open.
    finding: bool,
    /// What the hidden text field holds, for a phone's keyboard.
    /// What the hidden text field was given last, on a phone, and what it last said.
    field: Field,
    heard: Option<(Field, Instant)>,
}

pub fn start(window: &AppWindow, state: Arc<AppState>) -> AppResult<()> {
    let remembered: Remembered = std::fs::read(state.data_dir.join("slint-ui.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    // SQLite knows the time zone; no date library needed.
    let utc_offset = state.conn()?.query_row(
        "SELECT CAST(strftime('%s','now','localtime') AS INTEGER) - CAST(strftime('%s','now') AS INTEGER)",
        [],
        |r| r.get(0),
    )?;
    let mut fonts = Fonts::new();
    fonts.mono = fonts.pick(themes::MONO);
    let ui = Ui {
        window: window.as_weak(),
        state: state.clone(),
        fonts,
        palette: Palette::default(),
        code: Default::default(),
        style: String::new(),
        remembered,
        current: None,
        editor: Editor::default(),
        preview_doc: Doc::default(),
        previewing: false,
        width: 0.0,
        dirty: false,
        save_timer: Timer::default(),
        search_timer: Timer::default(),
        trash: false,
        utc_offset,
        drawn: (0.0, 0.0),
        rows: Rc::default(),
        pieces: Rc::default(),
        backs: Rc::default(),
        selection: Rc::default(),
        boxes: Rc::default(),
        images: Rc::default(),
        pictures: HashMap::new(),
        share_waiting: false,
        finding: false,
        field: Field::default(),
        heard: None,
    };
    #[cfg(not(target_os = "android"))]
    ui.place_window(window);

    Theme::get(window).set_touch(touch());
    let app = App::get(window);
    app.set_rows(ui.rows.clone().into());
    app.set_collapsed(ui.remembered.collapsed);
    let note = Note::get(window);
    note.set_left(left());
    note.set_pieces(ui.pieces.clone().into());
    note.set_backs(ui.backs.clone().into());
    note.set_selection(ui.selection.clone().into());
    note.set_boxes(ui.boxes.clone().into());
    note.set_images(ui.images.clone().into());
    let page = SettingsPage::get(window);
    page.set_looks(Rc::new(VecModel::from(themes::tiles())).into());
    page.set_portable(state.portable);
    page.set_data_dir(state.data_dir.to_string_lossy().as_ref().into());

    UI.set(Some(ui));
    connect(window);
    with(|u| {
        u.apply_theme();
        u.show_sync(&u.state.sync.status());
        u.refresh();
        if touch() {
            return; // A phone starts with the list.
        }
        let last = u.remembered.last_note.clone();
        let target = u
            .rows
            .iter()
            .find(|r| Some(r.id.as_str()) == last.as_deref())
            .or_else(|| u.rows.row_data(0));
        if let Some(r) = target {
            u.open(&r.id);
        }
    });
    Ok(())
}

fn connect(window: &AppWindow) {
    let app = App::get(window);
    app.on_open(|id| with(|u| u.open(&id)));
    app.on_create(|| with(Ui::create));
    app.on_search(|| with(Ui::search));
    app.on_set_trash(|on| with(|u| u.set_trash(on)));
    app.on_toggle_preview(|| with(Ui::toggle_preview));
    app.on_toggle_pin(|| with(Ui::toggle_pin));
    app.on_delete(|| with(Ui::delete));
    app.on_restore(|| with(Ui::restore));
    app.on_empty_trash(|| with(Ui::empty_trash));
    app.on_back(|| with(|u| { u.leave(); u.show_note(None); u.refresh(); }));
    app.on_leave_app(|| {
        with(Ui::paused);
        #[cfg(target_os = "android")]
        system::to_background();
    });
    app.on_sync_now(|| with(|u| u.state.sync.trigger(Trigger::Now)));
    app.on_open_settings(|| with(Ui::open_settings));
    app.on_toggle_sidebar(|| with(Ui::toggle_sidebar));
    app.on_find(|| with(|u| u.open_find(false)));
    app.on_share(|| with(Ui::share_pdf));
    app.on_shortcut(|text, ctrl, shift, in_note| {
        let mut handled = false;
        with(|u| handled = u.shortcut(&text, ctrl, shift, in_note));
        handled
    });

    let note = Note::get(window);
    note.on_resized(|| with(Ui::resized));
    note.on_scrolled(|| with(Ui::scrolled));
    note.on_over_action(|x, y| {
        let mut over = false;
        let (x, y) = (x - left(), y - TOP);
        with(|u| over = if u.previewing {
            u.preview_doc.hit_link(x, y).is_some() || u.preview_doc.hit_box(x, y).is_some()
        } else {
            u.editor.doc.hit_box(x, y).is_some()
        });
        over
    });
    note.on_pointer(|x, y, clicks, shift, moving| with(|u| u.pointer(x, y, clicks, shift, moving)));
    note.on_field_changed(|text, composing, anchor, head| {
        with(|u| u.field_changed(&text, &composing, anchor, head));
    });
    note.on_hold(|x, y| with(|u| u.pointer(x, y, 2, false, false)));
    note.on_drag_handle(|head, x, y| with(|u| u.drag_handle(head, x, y)));
    note.on_menu(|action| with(|u| {
        u.show(|w| Note::get(w).set_menu_open(action == "a"));
        u.ctrl_key(&action, false);
    }));
    note.on_typed(|text| with(|u| u.typed(&text)));
    note.on_key(|text, ctrl, shift| {
        let mut handled = false;
        with(|u| handled = u.key(&text, ctrl, shift));
        handled
    });

    note.on_find_typed(|| with(|u| u.find(false, true)));
    note.on_find_next(|back| with(|u| u.find(back, false)));
    note.on_replace_one(|| with(Ui::replace_one));
    note.on_replace_all(|| with(Ui::replace_all));
    note.on_close_find(|| with(Ui::close_find));

    let page = SettingsPage::get(window);
    #[cfg(not(target_os = "android"))]
    page.on_open_folder(|| with(|u| {
        let r = system::open(&u.state.data_dir).map_err(Into::into);
        u.fail(r);
    }));
    page.on_set_look(|v| with(|u| u.change_settings(|s| s.look = v.to_string())));
    page.on_set_mode(|v| with(|u| u.change_settings(|s| s.theme = v.to_string())));
    page.on_export(|| with(Ui::export));
    page.on_sync_now(|| with(|u| u.state.sync.trigger(Trigger::Now)));
    page.on_save_sync(|| with(|u| u.save_sync(false)));
    page.on_turn_off_sync(|| with(|u| u.save_sync(true)));

    window.on_system_theme_changed(|| with(Ui::apply_theme));
    #[cfg(not(target_os = "android"))]
    connect_window(window);
}

/// What a computer's window does: closing, and losing and getting the focus.
#[cfg(not(target_os = "android"))]
fn connect_window(window: &AppWindow) {
    window.on_close_app(|| {
        with(|u| { u.leave(); u.remember_window(); u.remember(); });
        let _ = slint::quit_event_loop();
    });
    window.window().on_close_requested(|| {
        with(|u| { u.leave(); u.remember_window(); u.remember(); });
        slint::CloseRequestResponse::HideWindow
    });
    use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
    window.window().on_winit_window_event(|_, event| {
        if let WindowEvent::Focused(focused) = event {
            with(|u| if *focused {
                u.keep_on_screen();
                u.state.sync.trigger(Trigger::Focused);
            } else {
                u.flush();
            });
        }
        EventResult::Propagate
    });
}

/// Replaces the rows, touching only those that differ, so Slint redraws only them.
fn update<T: Clone + PartialEq + 'static>(model: &VecModel<T>, new: Vec<T>) {
    if new.len() > model.row_count() + 200 || model.row_count() > new.len() + 200 {
        model.set_vec(new);
        return;
    }
    while model.row_count() > new.len() {
        model.remove(model.row_count() - 1);
    }
    let old = model.row_count();
    for (i, item) in new.into_iter().enumerate() {
        if i >= old {
            model.push(item);
        } else if model.row_data(i).as_ref() != Some(&item) {
            model.set_row_data(i, item);
        }
    }
}

impl Ui {
    fn show(&self, f: impl FnOnce(&AppWindow)) {
        if let Some(w) = self.window.upgrade() {
            f(&w);
        }
    }

    fn fail<T>(&self, r: AppResult<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.show(|w| App::get(w).set_error(e.to_string().into()));
                None
            }
        }
    }

    fn remember(&self) {
        let path = self.state.data_dir.join("slint-ui.json");
        if let Ok(json) = serde_json::to_vec(&self.remembered) {
            let _ = std::fs::write(path, json); // Only a convenience.
        }
    }

    /// The app is on the screen again.
    #[cfg(target_os = "android")]
    pub fn resumed(&mut self) {
        self.state.sync.trigger(Trigger::Focused);
    }

    /// The app is about to go away, maybe for good.
    pub fn paused(&mut self) {
        self.flush();
        self.remember();
    }

    // ---- The window ----

    #[cfg(not(target_os = "android"))]
    fn place_window(&self, window: &AppWindow) {
        if let Some((x, y, w, h)) = self.remembered.window {
            window.window().set_size(slint::PhysicalSize::new(w, h));
            window.window().set_position(slint::PhysicalPosition::new(x, y));
        }
        window.window().set_maximized(self.remembered.maximized);
    }

    #[cfg(not(target_os = "android"))]
    fn remember_window(&mut self) {
        let Some(w) = self.window.upgrade() else { return };
        let w = w.window();
        if w.is_minimized() {
            return; // Its place is far off the screen then.
        }
        self.remembered.maximized = w.is_maximized();
        if !self.remembered.maximized {
            let (at, size) = (w.position(), w.size());
            self.remembered.window = Some((at.x, at.y, size.width, size.height));
        }
    }

    /// The monitor the window was on last time may be gone.
    #[cfg(not(target_os = "android"))]
    fn keep_on_screen(&self) {
        use slint::winit_030::WinitWindowAccessor;
        let Some((x, y, w, _)) = self.remembered.window.filter(|_| !self.remembered.maximized) else { return };
        self.show(|window| {
            window.window().with_winit_window(|window| {
                // Enough of the title bar has to be reachable to drag it.
                let reachable = window.available_monitors().any(|m| {
                    let (p, s) = (m.position(), m.size());
                    let (right, bottom) = (p.x + s.width as i32, p.y + s.height as i32);
                    x + w as i32 > p.x + 100 && x < right - 100 && y >= p.y - 10 && y < bottom - 40
                });
                if let (false, Some(m)) = (reachable, window.primary_monitor()) {
                    let p = m.position();
                    let at = slint::winit_030::winit::dpi::PhysicalPosition::new(p.x + 80, p.y + 80);
                    window.set_outer_position(at);
                }
            });
        });
    }

    #[cfg(not(target_os = "android"))]
    pub fn come_to_front(&self) {
        use slint::winit_030::WinitWindowAccessor;
        self.show(|w| {
            w.window().set_minimized(false);
            w.window().with_winit_window(|w| w.focus_window());
        });
    }

    // ---- Notes ----

    fn search_text(&self) -> SharedString {
        self.window.upgrade().map(|w| App::get(&w).get_query()).unwrap_or_default()
    }

    /// The search text changed.
    fn search(&mut self) {
        if self.search_text().trim().is_empty() {
            self.refresh();
        } else {
            self.search_timer.start(TimerMode::SingleShot, SEARCH_DELAY, || with(Ui::refresh));
        }
    }

    /// Only this note changed: updates its row and moves it to its place in the list.
    fn refresh_note(&mut self, id: &str) {
        let index = self.rows.iter().position(|r| r.id == id);
        let (Some(index), false, "") = (index, self.trash, self.search_text().trim()) else {
            return self.refresh();
        };
        let place = self.state.conn().and_then(|c| notes::list_place(&c, id));
        let Some((summary, to)) = self.fail(place) else { return };
        let row = self.row(summary, self.day(util::now_ms()));
        if to >= self.rows.row_count() {
            self.refresh(); // The list isn't what we thought.
        } else if to != index {
            self.rows.remove(index);
            self.rows.insert(to, row);
        } else if self.rows.row_data(index).as_ref() != Some(&row) {
            self.rows.set_row_data(index, row);
        }
    }

    fn refresh(&mut self) {
        self.search_timer.stop();
        let query = self.search_text();
        let list = self.state.conn().and_then(|c| match (self.trash, query.trim()) {
            (true, _) => notes::list(&c, ListFilter::Trash),
            (false, "") => notes::list(&c, ListFilter::Notes),
            (false, q) => notes::search(&c, q),
        });
        if let Some(list) = self.fail(list) {
            let today = self.day(util::now_ms());
            let rows = list.into_iter().map(|n| self.row(n, today)).collect();
            update(&self.rows, rows);
        }
    }

    fn day(&self, ms: i64) -> i64 {
        (ms + self.utc_offset * 1000).div_euclid(util::DAY_MS)
    }

    fn row(&self, n: NoteSummary, today: i64) -> Row {
        let (before, rest) = n.snippet.split_once('\u{2}').unwrap_or((&n.snippet, ""));
        let (hit, after) = rest.split_once('\u{3}').unwrap_or((rest, ""));
        let clean = |s: &str| SharedString::from(s.replace(['\u{2}', '\u{3}'], ""));
        Row {
            title: if n.title.is_empty() { "Untitled".into() } else { n.title.as_str().into() },
            before: clean(before),
            r#match: clean(hit),
            after: clean(after),
            tasks: if n.tasks_total > 0 {
                slint::format!("{} of {}", n.tasks_done, n.tasks_total)
            } else {
                SharedString::new()
            },
            all_done: n.tasks_done == n.tasks_total,
            pinned: n.pinned && !n.deleted,
            time: self.when(n.updated_at, today),
            tall: !n.snippet.is_empty() || n.tasks_total > 0,
            id: n.id.into(),
        }
    }

    fn when(&self, ms: i64, today: i64) -> SharedString {
        const MONTHS: [&str; 12] =
            ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let (_, month, day, hour, minute, _) = util::utc_parts(ms + self.utc_offset * 1000);
        if self.day(ms) == today {
            let half = if hour < 12 { "am" } else { "pm" };
            slint::format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
        } else {
            slint::format!("{day} {}", MONTHS[(month as usize).clamp(1, 12) - 1])
        }
    }

    pub fn flush(&mut self) {
        self.save_timer.stop();
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        let Some(note) = &mut self.current else { return };
        note.body = self.editor.body();
        let saved = self.state.conn().and_then(|c| notes::save(&c, &note.id, &note.body));
        let id = note.id.clone();
        let ok = self.fail(saved).is_some();
        self.dirty = !ok; // Keep the edit so the next save retries it.
        self.show_saved(if ok { "Saved" } else { "Not saved" }, !ok);
        if ok {
            self.state.sync.edited();
            self.refresh_note(&id);
        }
    }

    fn show_saved(&self, text: &str, failed: bool) {
        self.show(|w| {
            App::get(w).set_save_status(text.into());
            App::get(w).set_save_failed(failed);
        });
    }

    /// Leave the current note: save it, and drop it if it was never written in.
    fn leave(&mut self) {
        self.flush();
        let Some(n) = &self.current else { return };
        if !n.deleted && n.body.trim().is_empty() {
            let on = self.state.sync_on();
            let r = self.state.conn().and_then(|c| notes::discard_if_empty(&c, &n.id, on));
            if self.fail(r) == Some(true) {
                self.state.sync.edited();
            }
        }
    }

    fn open(&mut self, id: &str) {
        if self.current.as_ref().is_some_and(|n| n.id == id) {
            return;
        }
        let had_empty = self.current.as_ref().is_some_and(|n| n.body.trim().is_empty());
        self.leave();
        let note = self.state.conn().and_then(|c| notes::get(&c, id));
        let note = self.fail(note);
        self.remembered.last_note = note.as_ref().map(|n| n.id.clone());
        self.show_note(note);
        self.remember();
        if had_empty {
            self.refresh();
        }
    }

    fn show_note(&mut self, note: Option<notes::Note>) {
        self.previewing =
            note.as_ref().is_some_and(|n| n.deleted || self.remembered.preview.contains(&n.id));
        self.current = note;
        self.pictures.clear();
        self.share_waiting = false;
        self.show(|w| {
            let app = App::get(w);
            let n = self.current.as_ref();
            app.set_current(n.map(|n| n.id.as_str().into()).unwrap_or_default());
            app.set_has_note(n.is_some());
            app.set_deleted(n.is_some_and(|n| n.deleted));
            app.set_pinned(n.is_some_and(|n| n.pinned));
            app.set_preview(self.previewing);
            app.set_save_status("Saved".into());
            Note::get(w).set_editable(!self.previewing);
            Note::get(w).set_menu_open(false);
            Note::get(w).set_scroll(0.0);
        });
        self.editor.load(self.current.as_ref().map_or("", |n| &n.body));
        self.lay_out();
        if self.finding && self.previewing {
            self.close_find();
        }
        self.show_found();
        self.draw();
    }

    /// Lays out what is on the screen, the editor or the preview, and drops the other one.
    fn lay_out(&mut self) {
        if self.width == 0.0 {
            return; // `resized` comes first.
        }
        if self.previewing {
            self.editor.doc.clear();
            let lines = self.preview_lines(self.width, f32::INFINITY, &self.style.clone());
            self.preview_doc.set(&mut self.fonts, lines, self.width);
        } else {
            self.preview_doc.clear();
            self.editor.relayout(&mut self.fonts, self.width);
        }
    }

    /// The note is open for editing, and on the screen.
    fn editing(&self) -> bool {
        !self.previewing && self.current.is_some() && self.editor.ready()
    }

    /// The open note as styled lines, with diagrams in the colours of `style`. Starts loading
    /// pictures that aren't here yet.
    fn preview_lines(&mut self, width: f32, height: f32, style: &str) -> Vec<Line> {
        let Some(n) = &self.current else { return Vec::new() };
        let mut wanted = Vec::new();
        let mut diagrams = Vec::new();
        let lines = preview::lines(&n.body, style, &mut |url| {
            let drawn = diagram::parts(url).is_some();
            if drawn {
                diagrams.push(url.to_string());
            }
            match self.pictures.get(url) {
                Some(Picture::Ready(image)) => {
                    let (w, h) = image.size;
                    let scale = (width / w).min(height / h).min(1.0);
                    Some((w * scale, h * scale))
                }
                Some(_) => None,
                None => {
                    if (drawn || url.starts_with("https://")) && !wanted.iter().any(|w| w == url) {
                        wanted.push(url.to_string());
                    }
                    None
                }
            }
        });
        // Earlier versions of a diagram that has been edited.
        self.pictures.retain(|url, _| {
            diagram::parts(url).is_none_or(|(s, _)| s != style) || diagrams.contains(url)
        });
        if !wanted.is_empty() {
            self.pictures.extend(wanted.iter().map(|u| (u.clone(), Picture::Loading)));
            // Diagrams don't wait for the web.
            let (drawn, web): (Vec<_>, Vec<_>) = wanted.into_iter().partition(|u| diagram::parts(u).is_some());
            for urls in [drawn, web] {
                pictures::load(urls, |url, pixels| with(|u| u.picture_done(&url, pixels)));
            }
        }
        lines
    }

    fn picture_done(&mut self, url: &str, pixels: Option<pictures::Pixels>) {
        // Another note may be open by now, or the diagram has changed.
        if let Some(slot) = self.pictures.get_mut(url) {
            *slot = pixels.map_or(Picture::Failed, |p| Picture::Ready(Loaded::new(p)));
            if self.previewing {
                self.lay_out();
                self.draw();
            }
        }
        if self.share_waiting && !self.loading() {
            self.share_pdf();
        }
    }

    fn loading(&self) -> bool {
        self.pictures.values().any(|p| matches!(p, Picture::Loading))
    }

    // ---- Share as PDF ----

    fn share_pdf(&mut self) {
        self.flush();
        let Some(n) = &self.current else { return };
        let (title, _) = notes::title_and_snippet(&n.body);
        let lines = self.preview_lines(pdf::WIDTH, pdf::HEIGHT, diagram::PAPER);
        self.share_waiting = self.loading();
        if self.share_waiting {
            self.show_saved("Loading pictures…", false); // `picture_done` carries on.
            return;
        }
        let pictures = &self.pictures;
        let made = pdf::make(&mut self.fonts, &title, lines, |url| match pictures.get(url) {
            Some(Picture::Ready(image)) => {
                let p = image.full.to_rgba8()?;
                Some((p.as_bytes().to_vec(), p.width(), p.height()))
            }
            _ => None,
        });
        let saved = made.and_then(|bytes| {
            system::share_pdf(&self.export_dir(), &export::file_stem(&title), &bytes)
        });
        if let Some(folder) = self.fail(saved) {
            self.show_saved(&format!("PDF saved in {folder}"), false);
        }
    }

    /// As in the Tauri app: next to the app in portable mode, else the Downloads folder.
    fn export_dir(&self) -> std::path::PathBuf {
        let data = &self.state.data_dir;
        #[cfg(target_os = "android")]
        return data.clone(); // Not used: files go to Downloads through Android.
        #[cfg(not(target_os = "android"))]
        if self.state.portable {
            data.parent().unwrap_or(data).to_path_buf()
        } else {
            system::downloads().unwrap_or_else(|| data.clone())
        }
    }

    // ---- Find and replace ----

    fn query(&self) -> (String, bool) {
        self.window.upgrade().map_or_else(Default::default, |w| {
            let n = Note::get(&w);
            (n.get_find_text().into(), n.get_find_case())
        })
    }

    fn open_find(&mut self, replace: bool) {
        if !self.editing() {
            return;
        }
        self.finding = true;
        let picked = self.editor.selected_text();
        self.show(|w| {
            let n = Note::get(w);
            n.set_find_open(true);
            n.set_menu_open(false);
            if !picked.is_empty() && !picked.contains('\n') {
                n.set_find_text(picked.into());
            }
        });
        self.show_found();
        self.draw();
        // Next turn of the event loop: the panel may only just be appearing.
        let weak = self.window.clone();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(w) = weak.upgrade() {
                let n = Note::get(&w);
                if replace {
                    n.set_replace_requests(n.get_replace_requests() + 1);
                } else {
                    n.set_find_requests(n.get_find_requests() + 1);
                }
            }
        });
    }

    fn close_find(&mut self) {
        self.finding = false;
        self.show(|w| Note::get(w).set_find_open(false));
        self.draw();
        self.focus_note();
    }

    fn find(&mut self, back: bool, typing: bool) {
        let (query, case) = self.query();
        self.editor.find(&query, case, back, typing);
        self.show_found();
        self.after_key(false);
    }

    fn replace_one(&mut self) {
        let (query, case) = self.query();
        let with = self.replacement();
        let changed = self.editor.replace_match(&mut self.fonts, &query, case, &with);
        self.after_key(changed);
        self.show_found();
    }

    fn replace_all(&mut self) {
        let (query, case) = self.query();
        let with = self.replacement();
        let count = self.editor.replace_all(&mut self.fonts, &query, case, &with);
        self.after_key(count > 0);
        self.show(|w| Note::get(w).set_find_status(slint::format!("{count} replaced")));
    }

    fn replacement(&self) -> String {
        self.window.upgrade().map(|w| Note::get(&w).get_replace_text().into()).unwrap_or_default()
    }

    /// "2 of 5" beside the find field.
    fn show_found(&self) {
        if !self.finding {
            return;
        }
        let (query, case) = self.query();
        let all = self.editor.found(&query, case);
        let picked = (self.editor.anchor.min(self.editor.head), self.editor.anchor.max(self.editor.head));
        let status = match all.iter().position(|m| *m == picked) {
            Some(i) => slint::format!("{} of {}", i + 1, all.len()),
            None if query.is_empty() => SharedString::new(),
            None if all.is_empty() => "No matches".into(),
            None => slint::format!("{} found", all.len()),
        };
        self.show(|w| Note::get(w).set_find_status(status));
    }

    fn create(&mut self) {
        self.leave();
        self.trash = false;
        self.show(|w| {
            App::get(w).set_trash(false);
            App::get(w).set_query("".into());
        });
        let note = self.state.conn().and_then(|c| notes::create(&c));
        if let Some(n) = self.fail(note) {
            self.remembered.last_note = Some(n.id.clone());
            self.show_note(Some(n));
            self.focus_note();
        }
        self.refresh();
    }

    /// Next turn of the event loop: the note pane may only just be appearing.
    fn focus_note(&self) {
        let weak = self.window.clone();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(w) = weak.upgrade() {
                let n = Note::get(&w);
                n.set_focus_wanted(true);
            }
        });
    }

    fn set_trash(&mut self, on: bool) {
        if self.trash != on {
            self.leave();
            self.trash = on;
            self.show(|w| App::get(w).set_trash(on));
            self.show_note(None);
            self.refresh();
        }
    }

    fn toggle_pin(&mut self) {
        let Some(n) = &mut self.current else { return };
        if n.deleted {
            return;
        }
        let r = self.state.conn().and_then(|c| notes::set_pinned(&c, &n.id, !n.pinned));
        n.pinned = !n.pinned;
        let pinned = n.pinned;
        let id = n.id.clone();
        self.fail(r);
        self.show(|w| App::get(w).set_pinned(pinned));
        self.state.sync.edited();
        self.refresh_note(&id);
    }

    fn delete(&mut self) {
        self.flush();
        let Some(n) = &self.current else { return };
        if n.deleted {
            return;
        }
        let index = self.rows.iter().position(|r| r.id == n.id).unwrap_or(0);
        let r = self.state.conn().and_then(|c| notes::set_deleted(&c, &n.id, true));
        if self.fail(r).is_none() {
            return;
        }
        self.state.sync.edited();
        self.show_note(None);
        self.refresh();
        if touch() {
            return; // Back to the list.
        }
        let next = index.min(self.rows.row_count().saturating_sub(1));
        if let Some(r) = self.rows.row_data(next) {
            self.open(&r.id);
        }
    }

    fn restore(&mut self) {
        let Some(n) = self.current.take() else { return };
        let r = self.state.conn().and_then(|c| notes::set_deleted(&c, &n.id, false));
        self.fail(r);
        self.state.sync.edited();
        self.trash = false;
        self.show(|w| App::get(w).set_trash(false));
        self.refresh();
        self.open(&n.id);
    }

    fn empty_trash(&mut self) {
        let on = self.state.sync_on();
        let r = self.state.conn().and_then(|c| notes::purge_trash(&c, on));
        self.fail(r);
        self.state.sync.edited();
        self.show_note(None);
        self.refresh();
    }

    fn toggle_preview(&mut self) {
        self.flush();
        let Some(id) = self.current.as_ref().filter(|n| !n.deleted).map(|n| n.id.clone()) else { return };
        self.previewing = !self.previewing;
        if self.previewing {
            self.finding = false;
            self.show(|w| Note::get(w).set_find_open(false));
            self.remembered.preview.push(id);
        } else {
            self.remembered.preview.retain(|p| *p != id);
            if !touch() {
                self.focus_note(); // Not with a keyboard that covers half the note.
            }
        }
        self.remember();
        self.show(|w| {
            App::get(w).set_preview(self.previewing);
            Note::get(w).set_editable(!self.previewing);
            Note::get(w).set_menu_open(false);
            Note::get(w).set_scroll(0.0);
        });
        self.lay_out();
        self.draw();
    }

    fn toggle_sidebar(&mut self) {
        self.remembered.collapsed = !self.remembered.collapsed;
        self.show(|w| App::get(w).set_collapsed(self.remembered.collapsed));
        self.remember();
    }

    /// Notes changed on another device and were just pulled in.
    pub fn remote_changes(&mut self, ids: &[String]) {
        self.refresh();
        // Never swap the text out from under unsaved typing; the next sync merges it.
        let Some(id) = self.current.as_ref().map(|n| n.id.clone()) else { return };
        if self.dirty || !ids.contains(&id) {
            return;
        }
        let fresh = self.state.conn().and_then(|c| notes::get(&c, &id)).ok();
        self.show_note(fresh);
    }

    // ---- Keyboard and mouse ----

    fn shortcut(&mut self, text: &str, ctrl: bool, shift: bool, in_note: bool) -> bool {
        match (text.to_lowercase().as_str(), ctrl, shift) {
            ("n", true, false) => self.create(),
            ("b", true, false) => self.toggle_sidebar(),
            ("f", true, false) if in_note && !self.previewing => self.open_find(false),
            ("h", true, false) if self.current.is_some() && !self.previewing => self.open_find(true),
            ("f", true, false) => {
                if self.remembered.collapsed {
                    self.toggle_sidebar();
                }
                // Next turn of the event loop: the sidebar may only just be appearing.
                let weak = self.window.clone();
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(w) = weak.upgrade() {
                        let a = App::get(&w);
                        a.set_search_requests(a.get_search_requests() + 1);
                    }
                });
            }
            ("p", true, true) => self.toggle_pin(),
            ("p", true, false) => self.toggle_preview(),
            (t, true, _) if !in_note && t == key_text(slint::platform::Key::Backspace) => self.delete(),
            (t, false, _) if t == key_text(slint::platform::Key::Escape) => {
                if self.finding && in_note {
                    self.close_find();
                    return true;
                }
                let mut used = false;
                self.show(|w| {
                    let app = App::get(w);
                    if app.get_settings_open() {
                        app.set_settings_open(false);
                        used = true;
                    } else if !app.get_query().is_empty() {
                        app.set_query("".into());
                        used = true;
                    }
                });
                if used {
                    self.refresh();
                }
                return used;
            }
            _ => return false,
        }
        true
    }

    fn key(&mut self, text: &str, ctrl: bool, shift: bool) -> bool {
        use slint::platform::Key as K;
        if !self.editing() {
            return true;
        }
        let is = |k: K| text == key_text(k);
        let key = if is(K::LeftArrow) {
            Key::Left
        } else if is(K::RightArrow) {
            Key::Right
        } else if is(K::UpArrow) {
            Key::Up
        } else if is(K::DownArrow) {
            Key::Down
        } else if is(K::Home) {
            Key::Home
        } else if is(K::End) {
            Key::End
        } else if is(K::PageUp) {
            Key::PageUp
        } else if is(K::PageDown) {
            Key::PageDown
        } else if is(K::Backspace) {
            Key::Backspace
        } else if is(K::Delete) {
            Key::Delete
        } else if is(K::Return) {
            Key::Enter
        } else if is(K::Tab) || is(K::Backtab) {
            Key::Tab
        } else if ctrl {
            return self.ctrl_key(&text.to_lowercase(), shift);
        } else {
            return false; // Ordinary typing arrives through `typed`.
        };
        let shift = shift || is(K::Backtab);
        let page = self.pane().1 - 60.0;
        let changed = self.editor.key(&mut self.fonts, key, ctrl, shift, page);
        self.after_key(changed);
        true
    }

    fn ctrl_key(&mut self, text: &str, shift: bool) -> bool {
        match text {
            "a" => {
                self.editor.select_all();
                self.draw();
            }
            "c" | "x" if self.editor.has_selection() => {
                let copied = self.editor.selected_text();
                if text == "x" {
                    self.editor.delete_selection(&mut self.fonts);
                    self.after_key(true);
                }
                self.show(|w| {
                    let n = Note::get(w);
                    n.set_payload(copied.into());
                    n.set_copy_requests(n.get_copy_requests() + 1);
                });
            }
            "v" => self.show(|w| {
                let n = Note::get(w);
                n.set_paste_requests(n.get_paste_requests() + 1);
            }),
            "z" | "y" => {
                let changed = self.editor.undo(&mut self.fonts, shift || text == "y");
                self.after_key(changed);
            }
            _ => {}
        }
        true
    }

    fn typed(&mut self, text: &str) {
        if text.is_empty() || !self.editing() {
            return;
        }
        self.editor.insert(&mut self.fonts, text);
        self.after_key(true);
    }

    /// A phone's keyboard changed the hidden field. `composing` is the word being typed,
    /// which the field keeps apart from its text.
    fn field_changed(&mut self, text: &str, composing: &str, anchor: i32, head: i32) {
        let at = |i: i32| text.floor_char_boundary(i.max(0) as usize);
        let (mut anchor, mut head) = (at(anchor), at(head));
        let mut whole = text.to_string();
        if !composing.is_empty() {
            whole.insert_str(head, composing);
            if whole == self.field.text {
                return; // It only marked a word as the one it works on.
            }
            Field { text: whole, anchor, head } = self.field.follow(whole);
        }
        let new = Field { text: whole, anchor, head };
        if new == self.field || !self.editing() {
            return;
        }
        // After Enter, for example, the field gets another line, but the keyboard only hears of
        // that a moment later. Until then it repeats or adds to the line it had.
        let heard = self.heard.take().filter(|(_, at)| at.elapsed() < Duration::from_millis(500));
        let late = heard.filter(|(heard, _)| *heard != self.field && heard.distance(&new) < self.field.distance(&new));
        self.heard = Some((new.clone(), Instant::now()));
        let changed = match late {
            Some((heard, _)) if heard == new => return,
            Some((heard, _)) => self.editor.set_late_field(&mut self.fonts, &heard, &new),
            None => self.editor.set_field(&mut self.fonts, &new),
        };
        self.field = new;
        self.after_key(changed);
    }

    /// Gives the hidden field the cursor's line, if it doesn't have that yet.
    fn fill_field(&mut self) {
        let wanted = if self.previewing { Field::default() } else { self.editor.field() };
        if !touch() || wanted == self.field {
            return;
        }
        self.show(|w| {
            let n = Note::get(w);
            n.set_field_text(wanted.text.as_str().into());
            n.set_field_anchor(wanted.anchor as i32);
            n.set_field_head(wanted.head as i32);
            n.set_field_requests(n.get_field_requests() + 1);
        });
        self.field = wanted;
    }

    fn drag_handle(&mut self, head: bool, x: f32, y: f32) {
        let to = self.editor.doc.hit(x - left(), y - TOP);
        // Never to nothing: the handles would be gone.
        let other = if head { self.editor.anchor } else { self.editor.head };
        if to != other {
            *(if head { &mut self.editor.head } else { &mut self.editor.anchor }) = to;
            self.draw();
        }
    }

    fn after_key(&mut self, changed: bool) {
        if changed {
            self.edited();
            self.show_found();
        }
        self.show(|w| Note::get(w).set_menu_open(false));
        // Keep the cursor in view.
        let c = self.editor.doc.caret(self.editor.head);
        let (_, height) = self.pane();
        let mut top = self.scroll_top();
        if c.y + TOP - 24.0 < top {
            top = (c.y + TOP - 24.0).max(0.0);
        } else if c.y + c.h + TOP + 24.0 > top + height {
            top = c.y + c.h + TOP + 24.0 - height;
        }
        self.draw(); // First: it sets the content height the scroll position depends on.
        self.show(|w| {
            let note = Note::get(w);
            if (note.get_scroll() + top).abs() > 0.5 {
                note.set_scroll(-top);
            }
        });
    }

    fn edited(&mut self) {
        self.dirty = true;
        self.show_saved("Editing…", false);
        self.save_timer.start(TimerMode::SingleShot, SAVE_DELAY, || with(Ui::flush));
    }

    fn pointer(&mut self, x: f32, y: f32, clicks: i32, shift: bool, moving: bool) {
        let (x, y) = (x - left(), y - TOP);
        if self.previewing {
            if moving || clicks > 1 {
                return;
            }
            if let Some(i) = self.preview_doc.hit_box(x, y) {
                let line = self.preview_doc.paras[i].line.source_line;
                self.toggle_preview_task(line);
            } else if let Some(url) = self.preview_doc.hit_link(x, y) {
                if ["https://", "http://", "mailto:"].iter().any(|p| url.to_lowercase().starts_with(p)) {
                    #[cfg(target_os = "android")]
                    self.fail(system::open_link(url));
                    #[cfg(not(target_os = "android"))]
                    self.show(|w| {
                        let n = Note::get(w);
                        n.set_payload(url.into());
                        n.set_url_requests(n.get_url_requests() + 1);
                    });
                }
            }
            return;
        }
        if !self.editing() {
            return;
        }
        if clicks == 2 {
            self.editor.select_word(x, y);
        } else if let (false, Some(i)) = (moving, self.editor.doc.hit_box(x, y)) {
            self.editor.toggle_box(&mut self.fonts, i);
            self.edited();
        } else {
            self.editor.point(x, y, shift);
        }
        self.draw();
    }

    fn toggle_preview_task(&mut self, line: usize) {
        let Some(id) = self.current.as_ref().filter(|n| !n.deleted).map(|n| n.id.clone()) else { return };
        let r = self.state.conn().and_then(|c| notes::toggle_task(&c, &id, line));
        if let Some(n) = self.fail(r) {
            self.editor.load(&n.body);
            self.current = Some(n);
            self.state.sync.edited();
            self.lay_out();
            self.draw();
            self.refresh_note(&id);
        }
    }

    // ---- Drawing the note ----

    fn pane(&self) -> (f32, f32) {
        self.window.upgrade().map_or((0.0, 0.0), |w| {
            let n = Note::get(&w);
            (n.get_pane_width(), n.get_pane_height())
        })
    }

    fn scroll_top(&self) -> f32 {
        self.window.upgrade().map_or(0.0, |w| -Note::get(&w).get_scroll())
    }

    fn resized(&mut self) {
        let width = (self.pane().0 - 2.0 * left()).max(60.0);
        if width != self.width {
            self.width = width;
            self.lay_out();
        }
        if touch() && !self.previewing {
            self.after_key(false); // The keyboard came up: keep the cursor above it.
        } else {
            self.draw();
        }
    }

    fn scrolled(&mut self) {
        let top = self.scroll_top();
        let (from, to) = self.drawn;
        if top - TOP < from || top + self.pane().1 > to {
            self.draw();
        }
    }

    fn ink(&self, ink: Ink) -> slint::Color {
        match ink {
            Ink::Text => self.palette.text,
            Ink::Muted => self.palette.muted,
            Ink::Accent => self.palette.accent,
            Ink::Keyword => self.code[0],
            Ink::Str => self.code[1],
            Ink::Number => self.code[2],
            Ink::Name => self.code[3],
        }
    }

    fn draw(&mut self) {
        let doc = if self.previewing { &self.preview_doc } else { &self.editor.doc };
        let top = self.scroll_top();
        let pane_height = self.pane().1;
        let range = (top - OVERSCAN, top + pane_height + OVERSCAN);
        self.drawn = range;
        let visible = doc.visible(range.0, range.1);

        let (mut pieces, mut backs, mut boxes, mut images) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (mut buf, mut decor) = (Vec::new(), Vec::new());
        let dpi = self.window.upgrade().map_or(1.0, |w| w.window().scale_factor());
        let rect = |r: Rect, color, radius| RectPiece {
            x: r.x + left(),
            y: r.y + TOP,
            w: r.w,
            h: r.h,
            color,
            radius,
        };
        for i in visible.clone() {
            let p = &doc.paras[i];
            doc.pieces(i, &mut buf);
            for t in buf.drain(..) {
                pieces.push(TextPiece {
                    x: t.rect.x + left(),
                    y: t.rect.y + TOP,
                    w: t.rect.w,
                    h: t.rect.h,
                    text: t.text.into(),
                    color: self.ink(t.style.ink),
                    size: t.size,
                    weight: if t.style.bold { bold_weight(t.size) as i32 } else { 400 },
                    italic: t.style.italic,
                    mono: t.style.mono,
                    strike: t.style.strike,
                    underline: t.style.underline,
                });
            }
            if let (Some(b), Some((_, checked))) = (doc.box_rect(i), p.line.task) {
                boxes.push(BoxPiece { x: b.x + left(), y: b.y + TOP, checked });
            }
            if let Some(p) = &p.line.picture {
                if let Some(Picture::Ready(image)) = self.pictures.get(&p.url) {
                    let y = doc.paras[i].y + TOP;
                    let x = doc.paras[i].line.indent + left();
                    images.push(ImagePiece { x, y, w: p.w, h: p.h, image: image.sized(p.w * dpi, p.h * dpi) });
                }
            }
            doc.decor(i, &mut decor);
            for (r, kind) in decor.drain(..) {
                backs.push(match kind {
                    Decor::Code => rect(r, self.palette.surface_2, 4.0),
                    Decor::CodeBlock => rect(r, self.palette.surface_2, self.palette.radius),
                    Decor::Shade => rect(r, self.palette.surface_2.with_alpha(0.5), 0.0),
                    Decor::Line => rect(r, self.palette.border, 0.0),
                });
            }
        }
        if self.finding && !self.previewing {
            let (query, case) = self.query();
            for (a, b) in self.editor.found(&query, case) {
                for r in doc.selection(a, b, visible.clone()) {
                    backs.push(rect(r, self.palette.accent.with_alpha(0.22), 2.0));
                }
            }
        }
        let selection = if self.previewing {
            Vec::new()
        } else {
            doc.selection(self.editor.anchor, self.editor.head, visible)
                .into_iter()
                .map(|r| rect(r, self.palette.selection, 0.0))
                .collect()
        };
        let caret = rect(doc.caret(self.editor.head), self.palette.accent, 0.0);
        let anchor = rect(doc.caret(self.editor.anchor), self.palette.accent, 0.0);
        let height = doc.height + TOP + BOTTOM;
        let empty = self.editing() && doc.end() == Pos::default();

        update(&self.backs, backs);
        update(&self.selection, selection);
        update(&self.pieces, pieces);
        update(&self.boxes, boxes);
        update(&self.images, images);
        self.show(|w| {
            let n = Note::get(w);
            n.set_caret(caret);
            n.set_anchor(anchor);
            n.set_has_selection(self.editor.has_selection());
            n.set_content_height(height);
            n.set_empty(empty);
        });
        self.fill_field();
    }

    // ---- Settings ----

    fn apply_theme(&mut self) {
        let Ok(s) = self.state.settings().map(|s| s.clone()) else { return };
        let mut system_dark = false;
        self.show(|w| system_dark = w.get_system_dark());
        let dark = s.theme == "dark" || (s.theme == "system" && system_dark);
        let name = themes::known(&s.look);
        let look = themes::look(name, dark);
        (self.palette, self.code) = (look.palette, look.code);
        let font = self.fonts.pick(look.fonts);
        if font != self.fonts.ui {
            self.fonts.ui = font;
            self.editor.doc.clear();
            self.preview_doc.clear();
        }
        self.style = format!("{name}-{}", if dark { "dark" } else { "light" });
        self.lay_out();
        self.show(|w| {
            let t = Theme::get(w);
            t.set_p(self.palette.clone());
            t.set_look(name.into());
            t.set_font(self.fonts.ui.as_str().into());
            t.set_mono(self.fonts.mono.as_str().into());
            let page = SettingsPage::get(w);
            page.set_mode(s.theme.as_str().into());
        });
        self.show_sync(&self.state.sync.status());
        self.draw();
    }

    fn change_settings(&mut self, f: impl FnOnce(&mut settings::Settings)) {
        let r = (|| {
            let previous = self.state.settings()?.clone();
            let mut next = previous.clone();
            f(&mut next);
            let next = next.normalized()?;
            settings::save(&self.state.data_dir.join("settings.json"), &next)?;
            let url_changed = previous.sync_url != next.sync_url;
            let sync_on = next.sync_config().is_some();
            let resync = url_changed || previous.sync_token != next.sync_token;
            *self.state.settings()? = next;
            let conn = self.state.conn()?;
            if url_changed && sync_on {
                // A different server knows nothing about our notes: send them all.
                sync::reset_state(&conn)?;
            }
            if !sync_on {
                notes::clean_up_purged(&conn, false)?;
            }
            if resync {
                self.state.sync.trigger(Trigger::Now);
            }
            Ok(())
        })();
        self.fail(r);
        self.apply_theme();
    }

    fn open_settings(&mut self) {
        let Ok(s) = self.state.settings().map(|s| s.clone()) else { return };
        self.show(|w| {
            let page = SettingsPage::get(w);
            page.set_url(s.sync_url.unwrap_or_default().into());
            page.set_token(s.sync_token.unwrap_or_default().into());
            page.set_exported("".into());
            App::get(w).set_settings_open(true);
        });
    }

    fn save_sync(&mut self, off: bool) {
        let mut fields = (String::new(), String::new());
        self.show(|w| {
            let page = SettingsPage::get(w);
            if off {
                page.set_url("".into());
                page.set_token("".into());
            }
            fields = (page.get_url().into(), page.get_token().into());
        });
        self.change_settings(|s| (s.sync_url, s.sync_token) = (Some(fields.0), Some(fields.1)));
    }

    fn export(&mut self) {
        self.flush();
        let dir = self.export_dir();
        let r = self.state.conn().and_then(|c| system::export(&c, &dir));
        if let Some(place) = self.fail(r) {
            self.show(|w| SettingsPage::get(w).set_exported(place.into()));
        }
    }

    pub fn show_sync(&self, s: &SyncStatus) {
        let p = &self.palette;
        let time = |ms| self.when(ms, self.day(util::now_ms()));
        let (label, dot) = match s.state {
            SyncState::Off => ("Sync off".into(), p.muted),
            SyncState::Syncing => ("Syncing…".into(), p.accent),
            SyncState::Offline => ("Offline".into(), p.warn),
            SyncState::Error => ("Sync error".into(), p.danger),
            SyncState::Idle => match s.last_synced_at {
                Some(ms) => (slint::format!("Synced {}", time(ms)), p.ok),
                None => ("Synced".into(), p.ok),
            },
        };
        let on = !matches!(s.state, SyncState::Off);
        let detail = match &s.message {
            Some(m) => m.as_str().into(),
            None if !on => "Sync is off.".into(),
            None => slint::format!("{label}."),
        };
        self.show(|w| {
            App::get(w).set_sync_label(label);
            App::get(w).set_sync_dot(dot);
            App::get(w).set_sync_on(on);
            SettingsPage::get(w).set_sync_on(on);
            SettingsPage::get(w).set_sync_status(detail);
        });
    }
}

fn key_text(k: slint::platform::Key) -> String {
    SharedString::from(k).to_string()
}
