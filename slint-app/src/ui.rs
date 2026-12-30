//! Connects the Slint interface to the notes core: the counterpart of the Tauri app's
//! `store.svelte.ts`. Everything here runs on the UI thread.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Global, Model, SharedString, Timer, TimerMode, VecModel, Weak};

use crate::doc::{bold_weight, Block, Doc, Fonts, Ink, Pos, Rect};
use crate::editor::{Editor, Key};
use crate::error::AppResult;
use crate::notes::{self, ListFilter, NoteSummary};
use crate::sync::{self, SyncState, SyncStatus, Trigger};
use crate::{export, preview, settings, themes, util};
use crate::{App, AppState, AppWindow, BoxPiece, Note, Palette, RectPiece, Row, SettingsPage, TextPiece, Theme};

const SAVE_DELAY: Duration = Duration::from_millis(400);
/// The note's margins: the same as the editor's in the Tauri app.
const TOP: f32 = 20.0;
const LEFT: f32 = 34.0;
const SIDE: f32 = 68.0;
const BOTTOM: f32 = 56.0;
/// Extra lines drawn above and below the visible part, so short scrolls need no update.
const OVERSCAN: f32 = 500.0;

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
}

pub struct Ui {
    window: Weak<AppWindow>,
    state: Arc<AppState>,
    fonts: Fonts,
    palette: Palette,
    remembered: Remembered,
    current: Option<notes::Note>,
    editor: Editor,
    preview_doc: Doc,
    previewing: bool,
    dirty: bool,
    save_timer: Timer,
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
        remembered,
        current: None,
        editor: Editor::default(),
        preview_doc: Doc::default(),
        previewing: false,
        dirty: false,
        save_timer: Timer::default(),
        trash: false,
        utc_offset,
        drawn: (0.0, 0.0),
        rows: Rc::default(),
        pieces: Rc::default(),
        backs: Rc::default(),
        selection: Rc::default(),
        boxes: Rc::default(),
    };

    let app = App::get(window);
    app.set_rows(ui.rows.clone().into());
    app.set_collapsed(ui.remembered.collapsed);
    let note = Note::get(window);
    note.set_pieces(ui.pieces.clone().into());
    note.set_backs(ui.backs.clone().into());
    note.set_selection(ui.selection.clone().into());
    note.set_boxes(ui.boxes.clone().into());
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
    app.on_search(|| with(Ui::refresh));
    app.on_set_trash(|on| with(|u| u.set_trash(on)));
    app.on_toggle_preview(|| with(Ui::toggle_preview));
    app.on_toggle_pin(|| with(Ui::toggle_pin));
    app.on_delete(|| with(Ui::delete));
    app.on_restore(|| with(Ui::restore));
    app.on_empty_trash(|| with(Ui::empty_trash));
    app.on_back(|| with(|u| { u.leave(); u.show_note(None); u.refresh(); }));
    app.on_sync_now(|| with(|u| u.state.sync.trigger(Trigger::Now)));
    app.on_open_settings(|| with(Ui::open_settings));
    app.on_toggle_sidebar(|| with(Ui::toggle_sidebar));
    app.on_shortcut(|text, ctrl, shift, in_note| {
        let mut handled = false;
        with(|u| handled = u.shortcut(&text, ctrl, shift, in_note));
        handled
    });

    let note = Note::get(window);
    note.on_resized(|| with(Ui::resized));
    note.on_scrolled(|| with(Ui::scrolled));
    note.on_over_link(|x, y| {
        let mut over = false;
        with(|u| over = u.previewing && u.preview_doc.hit_link(x - LEFT, y - TOP).is_some());
        over
    });
    note.on_pointer(|x, y, clicks, shift, moving| with(|u| u.pointer(x, y, clicks, shift, moving)));
    note.on_typed(|text| with(|u| u.typed(&text)));
    note.on_key(|text, ctrl, shift| {
        let mut handled = false;
        with(|u| handled = u.key(&text, ctrl, shift));
        handled
    });

    let page = SettingsPage::get(window);
    page.on_set_look(|v| with(|u| u.change_settings(|s| s.look = v.to_string())));
    page.on_set_mode(|v| with(|u| u.change_settings(|s| s.theme = v.to_string())));
    page.on_export(|| with(Ui::export));
    page.on_sync_now(|| with(|u| u.state.sync.trigger(Trigger::Now)));
    page.on_save_sync(|| with(|u| u.save_sync(false)));
    page.on_turn_off_sync(|| with(|u| u.save_sync(true)));

    window.on_system_theme_changed(|| with(Ui::apply_theme));
    window.on_close_app(|| {
        with(|u| { u.leave(); u.remember(); });
        let _ = slint::quit_event_loop();
    });
    window.window().on_close_requested(|| {
        with(|u| { u.leave(); u.remember(); });
        slint::CloseRequestResponse::HideWindow
    });
    use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
    window.window().on_winit_window_event(|_, event| {
        if let WindowEvent::Focused(focused) = event {
            with(|u| if *focused { u.state.sync.trigger(Trigger::Focused) } else { u.flush() });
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

    // ---- Notes ----

    fn refresh(&mut self) {
        let query = self.window.upgrade().map(|w| App::get(&w).get_query()).unwrap_or_default();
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
        let ok = self.fail(saved).is_some();
        self.dirty = !ok; // Keep the edit so the next save retries it.
        self.show_saved(if ok { "Saved" } else { "Not saved" }, !ok);
        if ok {
            self.state.sync.edited();
            self.refresh();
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
            Note::get(w).set_scroll(0.0);
        });
        if let Some(n) = &self.current {
            self.editor.load(&mut self.fonts, &n.body);
        }
        self.layout_preview();
        self.draw();
    }

    fn layout_preview(&mut self) {
        let lines = match &self.current {
            Some(n) if self.previewing => preview::lines(&n.body),
            _ => Vec::new(),
        };
        let width = self.editor.doc.width;
        self.preview_doc.set(&mut self.fonts, lines, width);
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
                n.set_focus_requests(n.get_focus_requests() + 1);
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
        self.fail(r);
        self.show(|w| App::get(w).set_pinned(pinned));
        self.state.sync.edited();
        self.refresh();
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
            self.remembered.preview.push(id);
        } else {
            self.remembered.preview.retain(|p| *p != id);
            self.focus_note();
        }
        self.remember();
        self.show(|w| {
            App::get(w).set_preview(self.previewing);
            Note::get(w).set_editable(!self.previewing);
            Note::get(w).set_scroll(0.0);
        });
        self.layout_preview();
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
        if self.previewing || self.current.is_none() {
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
        if text.is_empty() || self.previewing || self.current.is_none() {
            return;
        }
        self.editor.insert(&mut self.fonts, text);
        self.after_key(true);
    }

    fn after_key(&mut self, changed: bool) {
        if changed {
            self.edited();
        }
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
        let (x, y) = (x - LEFT, y - TOP);
        if self.previewing {
            if moving || clicks > 1 {
                return;
            }
            if let Some(i) = self.preview_doc.hit_box(x, y) {
                let line = self.preview_doc.paras[i].line.source_line;
                self.toggle_preview_task(line);
            } else if let Some(url) = self.preview_doc.hit_link(x, y) {
                if ["https://", "http://", "mailto:"].iter().any(|p| url.to_lowercase().starts_with(p)) {
                    self.show(|w| {
                        let n = Note::get(w);
                        n.set_payload(url.into());
                        n.set_url_requests(n.get_url_requests() + 1);
                    });
                }
            }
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
            self.editor.load(&mut self.fonts, &n.body);
            self.current = Some(n);
            self.state.sync.edited();
            self.layout_preview();
            self.draw();
            self.refresh();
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
        let width = (self.pane().0 - SIDE).max(60.0);
        if width != self.editor.doc.width {
            self.editor.relayout(&mut self.fonts, width);
            self.layout_preview();
        }
        self.draw();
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
        }
    }

    fn draw(&mut self) {
        let doc = if self.previewing { &self.preview_doc } else { &self.editor.doc };
        let top = self.scroll_top();
        let pane_height = self.pane().1;
        let range = (top - OVERSCAN, top + pane_height + OVERSCAN);
        self.drawn = range;
        let visible = doc.visible(range.0, range.1);

        let (mut pieces, mut backs, mut boxes) = (Vec::new(), Vec::new(), Vec::new());
        let mut buf = Vec::new();
        let rect = |r: Rect, color, radius| RectPiece {
            x: r.x + LEFT,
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
                    x: t.rect.x + LEFT,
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
                });
            }
            if !p.line.marker.is_empty() {
                pieces.push(TextPiece {
                    x: LEFT + p.line.indent - 18.0,
                    y: p.y + TOP,
                    w: 18.0,
                    h: p.line.line_height,
                    text: p.line.marker.as_str().into(),
                    color: self.palette.text,
                    size: p.line.size,
                    weight: 400,
                    ..Default::default()
                });
            }
            if let (Some(b), Some((_, checked))) = (doc.box_rect(i), p.line.task) {
                boxes.push(BoxPiece { x: b.x + LEFT, y: b.y + TOP, checked });
            }
            let full = |x: f32, pad: f32, h: f32| Rect { x, y: p.y - pad, w: doc.width - x, h: h + 2.0 * pad };
            match p.line.block {
                Block::None => {}
                Block::Code => {
                    let r = full(p.line.indent - 14.0, 12.0, p.height);
                    backs.push(rect(r, self.palette.surface_2, self.palette.radius));
                }
                Block::Quote => {
                    let r = Rect { x: p.line.indent - 17.0, y: p.y, w: 3.0, h: p.height };
                    backs.push(rect(r, self.palette.border, 0.0));
                }
                Block::Rule => {
                    let r = Rect { x: 0.0, y: p.y + p.height / 2.0, w: doc.width, h: 1.0 };
                    backs.push(rect(r, self.palette.border, 0.0));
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
        let height = doc.height + TOP + BOTTOM;
        let empty = self.editor.doc.end() == Pos::default();

        update(&self.backs, backs);
        update(&self.selection, selection);
        update(&self.pieces, pieces);
        update(&self.boxes, boxes);
        self.show(|w| {
            let n = Note::get(w);
            n.set_caret(caret);
            n.set_content_height(height);
            n.set_empty(empty);
        });
    }

    // ---- Settings ----

    fn apply_theme(&mut self) {
        let Ok(s) = self.state.settings().map(|s| s.clone()) else { return };
        let mut system_dark = false;
        self.show(|w| system_dark = w.get_system_dark());
        let dark = s.theme == "dark" || (s.theme == "system" && system_dark);
        let look = themes::look(&s.look, dark);
        self.palette = look.palette;
        let font = self.fonts.pick(look.fonts);
        if font != self.fonts.ui {
            self.fonts.ui = font;
            self.editor.doc.clear();
            self.preview_doc.clear();
            let width = self.editor.doc.width;
            self.editor.relayout(&mut self.fonts, width);
            self.layout_preview();
        }
        self.show(|w| {
            let t = Theme::get(w);
            t.set_p(self.palette.clone());
            t.set_look(s.look.as_str().into());
            t.set_font(self.fonts.ui.as_str().into());
            t.set_mono(self.fonts.mono.as_str().into());
            let page = SettingsPage::get(w);
            page.set_mode(s.theme.as_str().into());
            page.set_has_modes(themes::has_modes(&s.look));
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
        // Next to the app in portable mode, else into the data folder.
        let dir = if self.state.portable {
            self.state.data_dir.parent().unwrap_or(&self.state.data_dir).to_path_buf()
        } else {
            self.state.data_dir.clone()
        };
        let r = self.state.conn().and_then(|c| export::export_zip(&c, &dir));
        if let Some(path) = self.fail(r) {
            self.show(|w| SettingsPage::get(w).set_exported(path.to_string_lossy().as_ref().into()));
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
