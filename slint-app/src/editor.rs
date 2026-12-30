//! The note editor: source text, cursor, selection, undo and the task shortcuts of the
//! Tauri app's `checkbox.ts`. Drawing and hit testing live in `doc.rs`.

use std::time::{Duration, Instant};

use crate::doc::{Doc, Fonts, Ink, Line, Pos, Span, Style};
use crate::notes::task_marker;

const SIZE: f32 = 15.0;
const LINE_HEIGHT: f32 = 24.0;
/// Typing pauses longer than this start a new undo step.
const UNDO_PAUSE: Duration = Duration::from_millis(600);

/// One undo (or redo) step: what to put back, last change first, and the cursor before it.
struct Step {
    changes: Vec<Change>,
    anchor: Pos,
    head: Pos,
}

/// `count` lines from `start` took the place of the lines in `old`.
struct Change {
    start: usize,
    count: usize,
    old: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Typing,
    Deleting,
    Other,
}

pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Enter,
    Tab,
}

/// See `Editor::field`. Positions are bytes in `text`.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Field {
    pub text: String,
    pub anchor: usize,
    pub head: usize,
}

impl Field {
    /// The difference to a later text: where it starts, what is gone and what is new there.
    fn change<'a>(&'a self, new: &'a Self) -> (usize, &'a str, &'a str) {
        let same = |(a, b): &(char, char)| a == b;
        let len = |(c, _): (char, char)| c.len_utf8();
        let start: usize = self.text.chars().zip(new.text.chars()).take_while(same).map(len).sum();
        let (a, b) = (&self.text[start..], &new.text[start..]);
        let end: usize = a.chars().rev().zip(b.chars().rev()).take_while(same).map(len).sum();
        (start, &a[..a.len() - end], &b[..b.len() - end])
    }

    /// Where the cursor is when the keyboard has made this into `text`, but doesn't say: what
    /// comes after the cursor stays, if it can.
    pub fn follow(&self, text: String) -> Self {
        let rest = &self.text[self.head..];
        let at = if self.anchor == self.head && text.ends_with(rest) {
            text.len() - rest.len()
        } else {
            let new = Self { text: text.clone(), ..Self::default() };
            let (start, _, added) = self.change(&new);
            start + added.len()
        };
        Self { text, anchor: at, head: at }
    }

    /// How much was changed to get to `new`.
    pub fn distance(&self, new: &Self) -> usize {
        let (_, gone, added) = self.change(new);
        gone.len() + added.len()
    }
}

#[derive(Default)]
pub struct Editor {
    lines: Vec<String>,
    pub doc: Doc,
    pub anchor: Pos,
    pub head: Pos,
    /// Where Up/Down aim, so passing a short line doesn't lose the column.
    goal_x: Option<f32>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    last_edit: Option<(Kind, Instant)>,
}

impl Editor {
    /// Another text. `relayout` comes next, unless it isn't going to be shown.
    pub fn load(&mut self, body: &str) {
        self.lines = split(body);
        self.undo.clear();
        self.redo.clear();
        self.last_edit = None;
        self.goal_x = None;
        (self.anchor, self.head) = (Pos::default(), Pos::default());
    }

    /// The text is laid out. Without that there is nothing to edit or to point at.
    pub fn ready(&self) -> bool {
        self.doc.paras.len() == self.lines.len()
    }

    pub fn body(&self) -> String {
        self.lines.join("\n")
    }

    pub fn relayout(&mut self, fonts: &mut Fonts, width: f32) {
        let mut in_code = false;
        let lines = self.lines.iter().enumerate().map(|(i, l)| shown_line(i, l, &mut in_code)).collect();
        self.doc.set(fonts, lines, width);
    }

    /// Puts `new` in the place of `count` lines, and lays out only those. Returns the old ones.
    fn swap(&mut self, fonts: &mut Fonts, start: usize, count: usize, new: Vec<String>) -> Vec<String> {
        let added = new.len();
        let old: Vec<String> = self.lines.splice(start..start + count, new).collect();
        let fences = |lines: &[String]| lines.iter().filter(|l| is_fence(l)).count();
        let new = &self.lines[start..start + added];
        if fences(&old) % 2 != fences(new) % 2 {
            // A code block starts or ends here, which changes every line after it.
            self.relayout(fonts, self.doc.width);
            return old;
        }
        let mut in_code = fences(&self.lines[..start]) % 2 == 1;
        let lines = new.iter().enumerate().map(|(i, l)| shown_line(start + i, l, &mut in_code)).collect();
        self.doc.splice(fonts, start..start + count, lines);
        old
    }

    /// `swap` that can be undone, as a part of the step `remember` has started.
    fn change(&mut self, fonts: &mut Fonts, start: usize, count: usize, new: Vec<String>) {
        let added = new.len();
        let old = self.swap(fonts, start, count, new);
        let Some(step) = self.undo.last_mut() else { return };
        match step.changes.last_mut() {
            // More typing in the same lines: what they were before is known already.
            Some(c) if (c.start, c.count) == (start, count) => c.count = added,
            _ => step.changes.push(Change { start, count: added, old }),
        }
    }

    /// Runs `f` on copies of these lines and puts those that changed in their place.
    fn change_each(&mut self, fonts: &mut Fonts, lines: impl IntoIterator<Item = usize>, mut f: impl FnMut(usize, &mut String)) {
        let mut changed: Vec<(usize, String)> = Vec::new();
        for i in lines {
            let mut line = self.lines[i].clone();
            f(i, &mut line);
            if line != self.lines[i] {
                changed.push((i, line));
            }
        }
        // As one stretch, so that many lines cost one layout.
        let (Some(first), Some(last)) = (changed.first().map(|c| c.0), changed.last().map(|c| c.0)) else { return };
        let mut new = self.lines[first..=last].to_vec();
        for (i, line) in changed {
            new[i - first] = line;
        }
        self.change(fonts, first, last + 1 - first, new);
    }

    fn clamp(&self, p: Pos) -> Pos {
        let para = p.para.min(self.doc.paras.len().saturating_sub(1));
        let Some(line) = self.doc.paras.get(para).map(|p| &p.line) else { return Pos::default() };
        Pos { para, byte: line.text.floor_char_boundary(p.byte) }
    }

    /// Shown position → byte in the source line.
    fn source(&self, p: Pos) -> usize {
        let line = &self.doc.paras[p.para].line;
        match line.task {
            Some((at, _)) if p.byte >= at => p.byte + line.hidden,
            _ => p.byte,
        }
    }

    /// Byte in a source line → shown position.
    fn shown(&self, para: usize, byte: usize) -> Pos {
        let line = &self.doc.paras[para].line;
        let byte = match line.task {
            Some((at, _)) if byte >= at => at.max(byte.saturating_sub(line.hidden)),
            _ => byte,
        };
        Pos { para, byte: byte.min(line.text.len()) }
    }

    fn range(&self) -> (Pos, Pos) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// Source bounds of the selection. Selecting everything includes a first line's box.
    fn source_range(&self) -> ((usize, usize), (usize, usize)) {
        let (a, b) = self.range();
        let start = if a == Pos::default() && a != b { 0 } else { self.source(a) };
        ((a.para, start), (b.para, self.source(b)))
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.head
    }

    pub fn selected_text(&self) -> String {
        let ((ap, ab), (bp, bb)) = self.source_range();
        if ap == bp {
            return self.lines[ap][ab..bb].to_string();
        }
        let mut out = self.lines[ap][ab..].to_string();
        for l in &self.lines[ap + 1..bp] {
            out.push('\n');
            out.push_str(l);
        }
        out.push('\n');
        out.push_str(&self.lines[bp][..bb]);
        out
    }

    // ---- Editing ----

    fn remember(&mut self, kind: Kind) {
        let now = Instant::now();
        let joins = kind != Kind::Other
            && self.last_edit.is_some_and(|(k, t)| k == kind && now - t < UNDO_PAUSE);
        self.last_edit = Some((kind, now));
        self.redo.clear();
        if !joins {
            self.undo.push(Step { changes: Vec::new(), anchor: self.anchor, head: self.head });
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
    }

    pub fn undo(&mut self, fonts: &mut Fonts, redo: bool) -> bool {
        let from = if redo { &mut self.redo } else { &mut self.undo };
        let Some(s) = from.pop() else { return false };
        let mut back = Step { changes: Vec::new(), anchor: self.anchor, head: self.head };
        for c in s.changes.into_iter().rev() {
            let count = c.old.len();
            let old = self.swap(fonts, c.start, c.count, c.old);
            back.changes.push(Change { start: c.start, count, old });
        }
        if redo { self.undo.push(back) } else { self.redo.push(back) }
        self.last_edit = None;
        (self.anchor, self.head) = (self.clamp(s.anchor), self.clamp(s.head));
        true
    }

    fn replace(&mut self, fonts: &mut Fonts, a: (usize, usize), b: (usize, usize), text: &str) {
        let tail = self.lines[b.0][b.1..].to_string();
        let mut new = self.lines[a.0][..a.1].to_string();
        new.push_str(&text.replace("\r\n", "\n").replace('\r', "\n"));
        let mut new: Vec<String> = new.split('\n').map(str::to_string).collect();
        let last = new.len() - 1;
        let cursor = new[last].len();
        new[last].push_str(&tail);
        self.change(fonts, a.0, b.0 + 1 - a.0, new);
        self.head = self.shown(a.0 + last, cursor);
        self.anchor = self.head;
        self.goal_x = None;
    }

    /// Typed or pasted text, replacing the selection.
    pub fn insert(&mut self, fonts: &mut Fonts, text: &str) {
        self.remember(if text.contains('\n') { Kind::Other } else { Kind::Typing });
        let (a, b) = self.source_range();
        if text == "]" && a == b {
            // `[]` at the start of a line makes a task.
            let line = &self.lines[a.0];
            let before = &line[..a.1];
            let indent = before.len() - before.trim_start().len();
            let rest = before[indent..].trim_start_matches(['-', '*', '+']).trim_start();
            if (rest == "[" || rest == "[ ") && task_marker(line).is_none() {
                let prefix = if line[a.1..].starts_with(' ') { "- [ ]" } else { "- [ ] " };
                self.replace(fonts, (a.0, indent), a, prefix);
                return;
            }
        }
        self.replace(fonts, a, b, text);
    }

    pub fn delete_selection(&mut self, fonts: &mut Fonts) {
        if self.has_selection() {
            self.remember(Kind::Other);
            let (a, b) = self.source_range();
            self.replace(fonts, a, b, "");
        }
    }

    pub fn toggle_box(&mut self, fonts: &mut Fonts, para: usize) {
        if let Some((mark, checked)) = task_marker(&self.lines[para]) {
            self.remember(Kind::Other);
            let mark = mark..mark + 1;
            self.change_each(fonts, [para], |_, l| l.replace_range(mark.clone(), if checked { " " } else { "x" }));
        }
    }

    /// Ctrl+Enter: all tasks → check (or uncheck) them; otherwise make the lines tasks.
    pub fn toggle_tasks(&mut self, fonts: &mut Fonts) {
        let (a, b) = self.range();
        let last = if b.para > a.para && b.byte == 0 { b.para - 1 } else { b.para };
        let mut picked: Vec<usize> = (a.para..=last).collect();
        if picked.len() > 1 {
            picked.retain(|&i| !self.lines[i].trim().is_empty());
        }
        if picked.is_empty() {
            return;
        }
        self.remember(Kind::Other);
        let (sa, sh) = (self.until_end(self.anchor), self.until_end(self.head));
        let marks = || picked.iter().map(|&i| task_marker(&self.lines[i]));
        let all = marks().all(|m| m.is_some());
        let check = marks().flatten().any(|(_, done)| !done);
        self.change_each(fonts, picked, |_, line| match task_marker(line) {
            Some((mark, _)) if all => line.replace_range(mark..mark + 1, if check { "x" } else { " " }),
            Some(_) => {}
            None => {
                let (at, bullet) = item_prefix(line);
                line.insert_str(at, if bullet { "[ ] " } else { "- [ ] " });
            }
        });
        self.anchor = self.at_from_end(self.anchor.para, sa);
        self.head = self.at_from_end(self.head.para, sh);
    }

    /// Distance to the end of the line: stays put when a prefix is added.
    fn until_end(&self, p: Pos) -> usize {
        self.lines[p.para].len() - self.source(p)
    }

    fn at_from_end(&self, para: usize, back: usize) -> Pos {
        self.shown(para, self.lines[para].len().saturating_sub(back))
    }

    fn enter(&mut self, fonts: &mut Fonts) {
        self.remember(Kind::Other);
        let (a, b) = self.source_range();
        let line = &self.lines[a.0];
        let (mut end, bullet) = item_prefix(line);
        if a == b && bullet {
            let task = task_marker(line).is_some();
            if task {
                end = (end + 4).min(line.len());
            }
            if a.1 >= end {
                if line[end..].trim().is_empty() {
                    // Enter on an empty item ends the list.
                    let len = line.len();
                    self.replace(fonts, (a.0, 0), (a.0, len), "");
                    return;
                }
                let start = line.len() - line.trim_start().len();
                let mark = line[start..].split(' ').next().unwrap_or("-");
                let mark = match mark[..mark.len() - 1].parse::<u64>() {
                    Ok(n) => format!("{}{}", n + 1, &mark[mark.len() - 1..]),
                    Err(_) => mark.to_string(),
                };
                let next = format!("\n{}{mark} {}", &line[..start], if task { "[ ] " } else { "" });
                self.replace(fonts, a, b, &next);
                return;
            }
        }
        self.replace(fonts, a, b, "\n");
    }

    fn erase(&mut self, fonts: &mut Fonts, forward: bool, word: bool) {
        if self.has_selection() {
            self.delete_selection(fonts);
            return;
        }
        let at = self.head;
        let line = &self.doc.paras[at.para].line;
        if let (false, Some((start, _))) = (forward, line.task) {
            // Backspace right after a box removes the whole box.
            if at.byte == start {
                let end = start + line.hidden;
                self.remember(Kind::Other);
                self.replace(fonts, (at.para, start), (at.para, end), "");
                return;
            }
        }
        let to = self.doc.step(at, forward, word);
        if to == at {
            return;
        }
        self.remember(Kind::Deleting);
        let (a, b) = (at.min(to), at.max(to));
        // Joining a task onto the line above drops its box: `b` is after it.
        let (sa, sb) = ((a.para, self.source(a)), (b.para, self.source(b)));
        self.replace(fonts, sa, sb, "");
    }

    /// Tab indents the selected lines, Shift+Tab un-indents them.
    fn indent(&mut self, fonts: &mut Fonts, back: bool) {
        self.remember(Kind::Other);
        let (a, b) = self.range();
        let (sa, sh) = (self.until_end(self.anchor), self.until_end(self.head));
        self.change_each(fonts, a.para..=b.para, |_, l| {
            if back {
                let n = l.bytes().take(2).take_while(|c| *c == b' ').count();
                l.replace_range(..n, "");
            } else {
                l.insert_str(0, "  ");
            }
        });
        self.anchor = self.at_from_end(self.anchor.para, sa);
        self.head = self.at_from_end(self.head.para, sh);
    }

    // ---- Find and replace ----

    /// Every match as (line, start, end) in the source, leaving out hidden task markers.
    fn matches(&self, query: &str, case: bool) -> Vec<(usize, usize, usize)> {
        let fold = |c: char| if case { c } else { c.to_lowercase().next().unwrap_or(c) };
        let query: Vec<char> = query.chars().map(fold).collect();
        let mut out = Vec::new();
        if query.is_empty() {
            return out;
        }
        for (i, line) in self.lines.iter().enumerate() {
            let shown = self.doc.paras.get(i).map(|p| &p.line);
            let hidden = shown.and_then(|l| l.task.map(|(at, _)| at..at + l.hidden)).unwrap_or(0..0);
            let mut from = 0;
            while from < line.len() {
                let mut rest = line[from..].chars();
                if query.iter().all(|q| rest.next().is_some_and(|c| fold(c) == *q)) {
                    let end = line.len() - rest.as_str().len();
                    if hidden.end <= from || end <= hidden.start {
                        out.push((i, from, end));
                        from = end;
                        continue;
                    }
                }
                from += line[from..].chars().next().map_or(1, char::len_utf8);
            }
        }
        out
    }

    /// The matches as positions on screen.
    pub fn found(&self, query: &str, case: bool) -> Vec<(Pos, Pos)> {
        let m = self.matches(query, case);
        m.into_iter().map(|(i, a, b)| (self.shown(i, a), self.shown(i, b))).collect()
    }

    /// Selects the next (or previous) match, going round at the end. `stay` keeps a match
    /// that is already selected, for while the query is being typed.
    pub fn find(&mut self, query: &str, case: bool, back: bool, stay: bool) {
        let all = self.found(query, case);
        let (a, b) = self.range();
        let next = if back {
            all.iter().rev().find(|m| m.1 <= a).or(all.last())
        } else {
            let from = if stay { a } else { b };
            all.iter().find(|m| m.0 >= from).or(all.first())
        };
        if let Some(&(a, b)) = next {
            (self.anchor, self.head) = (a, b);
            self.goal_x = None;
            self.last_edit = None;
        } else if stay {
            self.anchor = self.head;
        }
    }

    /// Replaces the selected match and moves to the next one; without a selected match it
    /// only moves. Returns whether the text changed.
    pub fn replace_match(&mut self, fonts: &mut Fonts, query: &str, case: bool, with: &str) -> bool {
        let hit = self.has_selection() && self.found(query, case).contains(&self.range());
        if hit {
            self.remember(Kind::Other);
            let (a, b) = self.source_range();
            self.replace(fonts, a, b, with);
        }
        self.find(query, case, false, false);
        hit
    }

    /// Returns how many were replaced. One undo step.
    pub fn replace_all(&mut self, fonts: &mut Fonts, query: &str, case: bool, with: &str) -> usize {
        let all = self.matches(query, case);
        if !all.is_empty() {
            self.remember(Kind::Other);
            let mut lines: Vec<usize> = all.iter().map(|m| m.0).collect();
            lines.dedup();
            self.change_each(fonts, lines, |i, line| {
                let first = all.partition_point(|m| m.0 < i);
                let last = all.partition_point(|m| m.0 <= i);
                for &(_, a, b) in all[first..last].iter().rev() {
                    line.replace_range(a..b, with);
                }
            });
            self.head = self.clamp(self.head);
            self.anchor = self.head;
        }
        all.len()
    }

    // ---- On-screen keyboard ----

    /// What a phone's keyboard gets to see and change: the shown text of the cursor's line,
    /// with the selection in it. Nothing while several lines are selected; typing then
    /// replaces them.
    pub fn field(&self) -> Field {
        match self.doc.paras.get(self.head.para) {
            Some(p) if self.anchor.para == self.head.para => {
                Field { text: p.line.text.clone(), anchor: self.anchor.byte, head: self.head.byte }
            }
            _ => Field::default(),
        }
    }

    /// The keyboard changed that text, or moved the cursor in it: it corrects words after
    /// they are typed, so only the difference is known. Returns whether the text changed.
    pub fn set_field(&mut self, fonts: &mut Fonts, new: &Field) -> bool {
        let old = self.field();
        if *new == old || self.doc.paras.is_empty() {
            return false;
        }
        let para = self.head.para;
        let several = self.anchor.para != para;
        if new.text == old.text {
            if !several {
                (self.anchor, self.head) = (self.clamp(Pos { para, byte: new.anchor }), self.clamp(Pos { para, byte: new.head }));
                (self.goal_x, self.last_edit) = (None, None);
            }
            return false;
        }
        let (start, gone, added) = old.change(new);
        if !several {
            self.head = Pos { para, byte: start + gone.len() };
            // One character less is a backspace, which also takes a checkbox away.
            let backspace = added.is_empty() && gone.chars().count() == 1;
            self.anchor = if backspace { self.head } else { Pos { para, byte: start } };
            if added.is_empty() {
                self.erase(fonts, false, false);
            }
        }
        self.add(fonts, added);
        // The keyboard knows best where the cursor is, unless the line became another one.
        if self.head.para == para && self.doc.paras[para].line.text == new.text {
            (self.anchor, self.head) = (self.clamp(Pos { para, byte: new.anchor }), self.clamp(Pos { para, byte: new.head }));
        }
        true
    }

    /// The same for a change that was made before the keyboard got the line we gave it: `heard`
    /// is what it had. Only what was typed counts, and goes to the cursor.
    pub fn set_late_field(&mut self, fonts: &mut Fonts, heard: &Field, new: &Field) -> bool {
        let (_, _, added) = heard.change(new);
        self.add(fonts, added);
        !added.is_empty()
    }

    fn add(&mut self, fonts: &mut Fonts, added: &str) {
        // Enter arrives as text, sometimes together with the word before it.
        let (words, enter) = match added.strip_suffix('\n') {
            Some(rest) if !rest.contains('\n') => (rest, true),
            _ => (added, false),
        };
        if !words.is_empty() {
            self.insert(fonts, words);
        }
        if enter {
            self.enter(fonts);
        }
    }

    // ---- Cursor ----

    pub fn select_all(&mut self) {
        self.anchor = Pos::default();
        self.head = self.doc.end();
    }

    pub fn point(&mut self, x: f32, y: f32, extend: bool) {
        self.head = self.doc.hit(x, y);
        if !extend {
            self.anchor = self.head;
        }
        self.goal_x = None;
        self.last_edit = None;
    }

    pub fn select_word(&mut self, x: f32, y: f32) {
        (self.anchor, self.head) = self.doc.word_at(x, y);
    }

    fn go(&mut self, to: Pos, extend: bool) {
        self.head = to;
        if !extend {
            self.anchor = to;
        }
        self.last_edit = None;
    }

    /// Returns whether the text changed.
    pub fn key(&mut self, fonts: &mut Fonts, key: Key, ctrl: bool, shift: bool, page: f32) -> bool {
        if !matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown) {
            self.goal_x = None;
        }
        match key {
            Key::Left | Key::Right => {
                let right = matches!(key, Key::Right);
                let (a, b) = self.range();
                let to = if self.has_selection() && !shift && !ctrl {
                    if right { b } else { a }
                } else {
                    self.doc.step(self.head, right, ctrl)
                };
                self.go(to, shift);
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let c = self.doc.caret(self.head);
                let x = *self.goal_x.get_or_insert(c.x);
                let y = match key {
                    Key::Up => c.y - 8.0,
                    Key::Down => c.y + c.h + 8.0,
                    Key::PageUp => c.y - page,
                    _ => c.y + page,
                };
                let to = if y < 0.0 {
                    Pos::default()
                } else if y > self.doc.height {
                    self.doc.end()
                } else {
                    self.doc.hit(x, y)
                };
                self.go(to, shift);
            }
            Key::Home if ctrl => self.go(Pos::default(), shift),
            Key::End if ctrl => self.go(self.doc.end(), shift),
            Key::Home => self.go(self.doc.row_edge(self.head, false), shift),
            Key::End => self.go(self.doc.row_edge(self.head, true), shift),
            Key::Backspace => return self.edited(|e, f| e.erase(f, false, ctrl), fonts),
            Key::Delete => return self.edited(|e, f| e.erase(f, true, ctrl), fonts),
            Key::Enter if ctrl => return self.edited(|e, f| e.toggle_tasks(f), fonts),
            Key::Enter => return self.edited(|e, f| e.enter(f), fonts),
            Key::Tab => return self.edited(|e, f| e.indent(f, shift), fonts),
        }
        false
    }

    fn edited(&mut self, f: impl FnOnce(&mut Self, &mut Fonts), fonts: &mut Fonts) -> bool {
        f(self, fonts);
        true
    }
}

fn split(body: &str) -> Vec<String> {
    body.replace("\r\n", "\n").split('\n').map(str::to_string).collect()
}

/// End of `  - ` or `1. ` (else the end of the indent), and whether there is a bullet.
fn item_prefix(line: &str) -> (usize, bool) {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    let bullet = match rest.bytes().next() {
        Some(b'-' | b'*' | b'+') => 1,
        _ => match rest.bytes().take_while(u8::is_ascii_digit).count() {
            0 => 0,
            n if matches!(rest.as_bytes().get(n), Some(b'.' | b')')) => n + 1,
            _ => 0,
        },
    };
    if bullet > 0 && rest.as_bytes().get(bullet) == Some(&b' ') {
        (indent + bullet + 1, true)
    } else {
        (indent, false)
    }
}

// ---- Source line → styled line ----

/// Starts or ends a code block.
fn is_fence(source: &str) -> bool {
    source.trim_start().starts_with("```")
}

fn shown_line(index: usize, source: &str, in_code: &mut bool) -> Line {
    let mut line = Line {
        text: source.to_string(),
        size: SIZE,
        line_height: LINE_HEIGHT,
        ..Default::default()
    };
    let mono = Style { mono: true, ..Default::default() };
    if is_fence(source) {
        *in_code = !*in_code;
        line.base = Style { ink: Ink::Muted, ..mono };
        return line;
    }
    if *in_code {
        line.base = mono;
        return line;
    }

    let mut from = 0;
    if let Some((mark, done)) = task_marker(source) {
        let (item, _) = item_prefix(source);
        let indent = source.len() - source.trim_start().len();
        let numbered = source.as_bytes()[indent].is_ascii_digit();
        // Hide `- ` with the brackets; keep numbers visible.
        let start = if numbered { item } else { indent };
        let end = (mark + 3).min(source.len()); // the mark and `] `
        line.text = format!("{}{}", &source[..start], &source[end..]);
        line.hidden = end - start;
        line.task = Some((start, done));
        if done {
            line.base.ink = Ink::Muted;
        }
        from = start;
    } else if index > 0 {
        let hashes = source.bytes().take_while(|b| *b == b'#').count();
        let (item, bullet) = item_prefix(source);
        if (1..=6).contains(&hashes) && source.as_bytes().get(hashes) == Some(&b' ') {
            line.base.bold = true;
            line.size = SIZE * [1.3, 1.15, 1.0][hashes.min(3) - 1];
            line.line_height = line.size * 1.6;
            line.spans.push(muted(0..hashes, line.base));
            from = hashes;
        } else if bullet {
            line.spans.push(muted(0..item, line.base));
            from = item;
        } else if source.starts_with('>') {
            line.base.ink = Ink::Muted;
        }
    }
    if index == 0 {
        line.base.bold = true;
        line.size = SIZE * 1.4;
        line.line_height = line.size * 1.4;
        line.gap_after = 4.0;
    }
    inline(&line.text, from, line.base, &mut line.spans);
    line
}

fn muted(range: std::ops::Range<usize>, base: Style) -> Span {
    Span { range, style: Style { ink: Ink::Muted, ..base }, link: None }
}

/// Light markdown colouring: `code`, **bold**, *italic*, ~~strike~~, links and URLs.
fn inline(text: &str, from: usize, base: Style, out: &mut Vec<Span>) {
    let mut i = from;
    while i < text.len() {
        let rest = &text[i..];
        let pair = [("**", 0), ("__", 0), ("~~", 1), ("`", 2), ("*", 3), ("_", 3)].into_iter().find_map(|(m, k)| {
            let inner = rest.strip_prefix(m)?;
            let word_before = text[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
            let len = inner.find(m).filter(|&n| n > 0)?;
            let tight = !inner.starts_with(' ') && !inner[..len].ends_with(' ');
            (tight && !(m.starts_with('_') && word_before)).then_some((m.len(), k, len))
        });
        if let Some((m, kind, len)) = pair {
            let style = match kind {
                0 => Style { bold: true, ..base },
                1 => Style { strike: true, ..base },
                2 => Style { mono: true, ..base },
                _ => Style { italic: true, ..base },
            };
            let (a, b) = (i + m, i + m + len);
            out.push(muted(i..a, style));
            out.push(Span { range: a..b, style, link: None });
            out.push(muted(b..b + m, style));
            i = b + m;
        } else if rest.starts_with("https://") || rest.starts_with("http://") {
            let len = rest.find(|c: char| c.is_whitespace() || matches!(c, ')' | '>')).unwrap_or(rest.len());
            out.push(accent(i..i + len, base));
            i += len;
        } else if let Some(end) = link_len(rest) {
            out.push(accent(i..i + end, base));
            i += end;
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
}

fn accent(range: std::ops::Range<usize>, base: Style) -> Span {
    Span { range, style: Style { ink: Ink::Accent, ..base }, link: None }
}

/// Length of `[text](url)` at the start of `s`.
fn link_len(s: &str) -> Option<usize> {
    let close = s.strip_prefix('[')?.find("](")? + 1;
    let end = s[close + 2..].find(')')?;
    Some(close + 2 + end + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(body: &str) -> (Editor, Fonts) {
        let mut fonts = Fonts::for_tests();
        let mut e = Editor::default();
        e.load(body);
        e.relayout(&mut fonts, 600.0);
        (e, fonts)
    }

    fn at(e: &mut Editor, para: usize, byte: usize) {
        e.anchor = Pos { para, byte };
        e.head = e.anchor;
    }

    #[test]
    fn colours_bold_in_both_spellings() {
        let styled = |text: &str| {
            let mut spans = vec![];
            inline(text, 0, Style::default(), &mut spans);
            spans.into_iter().map(|s| (text[s.range].to_string(), s.style.bold, s.style.italic)).collect::<Vec<_>>()
        };
        for m in ["**", "__"] {
            let mark = (m.to_string(), true, false);
            assert_eq!(styled(&format!("{m}b c{m}")), [mark.clone(), ("b c".into(), true, false), mark]);
        }
        assert!(styled("snake__case__name").is_empty());
    }

    #[test]
    fn typing_brackets_makes_a_task() {
        let (mut e, mut f) = editor("Title\n");
        at(&mut e, 1, 0);
        for c in ["[", "]", "m", "i", "l", "k"] {
            e.insert(&mut f, c);
        }
        assert_eq!(e.body(), "Title\n- [ ] milk");
        assert_eq!(e.doc.paras[1].line.text, "milk");
        // Enter continues the list; Enter on the empty item ends it.
        e.key(&mut f, Key::Enter, false, false, 0.0);
        assert_eq!(e.body(), "Title\n- [ ] milk\n- [ ] ");
        e.key(&mut f, Key::Enter, false, false, 0.0);
        assert_eq!(e.body(), "Title\n- [ ] milk\n");
    }

    #[test]
    fn backspace_after_the_box_removes_the_whole_box() {
        let (mut e, mut f) = editor("T\n  - [x] done");
        at(&mut e, 1, 2);
        e.key(&mut f, Key::Backspace, false, false, 0.0);
        assert_eq!(e.body(), "T\n  done");
        assert!(e.undo(&mut f, false));
        assert_eq!(e.body(), "T\n  - [x] done");
        assert!(e.undo(&mut f, true));
        assert_eq!(e.body(), "T\n  done");
    }

    #[test]
    fn ctrl_enter_makes_checks_and_unchecks() {
        let (mut e, mut f) = editor("a\n- b\n\n- [x] c");
        e.select_all();
        e.toggle_tasks(&mut f);
        assert_eq!(e.body(), "- [ ] a\n- [ ] b\n\n- [x] c");
        e.toggle_tasks(&mut f);
        assert_eq!(e.body(), "- [x] a\n- [x] b\n\n- [x] c");
        e.toggle_tasks(&mut f);
        assert_eq!(e.body(), "- [ ] a\n- [ ] b\n\n- [ ] c");
    }

    #[test]
    fn selection_copies_source_and_deletes_across_lines() {
        let (mut e, mut f) = editor("Title\n- [ ] one\n- [ ] two\nend");
        e.select_all();
        assert_eq!(e.selected_text(), "Title\n- [ ] one\n- [ ] two\nend");
        e.anchor = Pos { para: 1, byte: 1 };
        e.head = Pos { para: 2, byte: 2 };
        assert_eq!(e.selected_text(), "ne\n- [ ] tw");
        e.insert(&mut f, "X");
        assert_eq!(e.body(), "Title\n- [ ] oXo\nend");
    }

    #[test]
    fn moving_crosses_lines_and_accents() {
        let (mut e, mut f) = editor("né\n- [ ] x");
        e.key(&mut f, Key::Right, false, false, 0.0);
        e.key(&mut f, Key::Right, false, false, 0.0);
        assert_eq!(e.head, Pos { para: 0, byte: 3 });
        e.key(&mut f, Key::Right, false, false, 0.0);
        assert_eq!(e.head, Pos { para: 1, byte: 0 });
        e.key(&mut f, Key::Left, false, false, 0.0);
        assert_eq!(e.head, Pos { para: 0, byte: 3 });
        e.key(&mut f, Key::Down, false, false, 0.0);
        assert_eq!(e.head.para, 1);
        e.key(&mut f, Key::Up, false, false, 0.0);
        assert_eq!(e.head.para, 0);
    }

    #[test]
    fn find_goes_round_and_replaces() {
        let (mut e, mut f) = editor("Milk\n- [x] milk, É x\nMILK");
        assert_eq!(e.found("milk", false).len(), 3);
        assert_eq!(e.found("milk", true).len(), 1);
        assert_eq!(e.found("é", false).len(), 1);
        assert_eq!(e.found("x", false).len(), 1); // not the one in `[x]`
        e.find("milk", false, false, false);
        assert_eq!(e.selected_text(), "Milk");
        e.find("milk", false, false, false);
        assert_eq!(e.selected_text(), "milk");
        e.find("milk", false, true, false);
        assert_eq!(e.selected_text(), "Milk");
        e.find("milk", false, true, false);
        assert_eq!(e.selected_text(), "MILK");
        assert!(e.replace_match(&mut f, "milk", false, "tea"));
        assert_eq!((e.lines[2].as_str(), e.selected_text().as_str()), ("tea", "Milk"));
        assert_eq!(e.replace_all(&mut f, "milk", false, "oat milk"), 2);
        assert_eq!(e.body(), "oat milk\n- [x] oat milk, É x\ntea");
        e.undo(&mut f, false);
        assert_eq!(e.body(), "Milk\n- [x] milk, É x\ntea");
    }

    #[test]
    fn a_phone_keyboard_edits_the_line() {
        let field = |text: &str, at: usize| Field { text: text.into(), anchor: at, head: at };
        let (mut e, mut f) = editor("Title\n- [ ] buy mlk\nend");
        at(&mut e, 1, 7);
        assert_eq!(e.field(), field("buy mlk", 7));
        // A word is corrected after it was typed.
        assert!(e.set_field(&mut f, &field("buy milk ", 9)));
        assert_eq!((e.body().as_str(), e.head), ("Title\n- [ ] buy milk \nend", Pos { para: 1, byte: 9 }));
        // Only the cursor moves.
        assert!(!e.set_field(&mut f, &field("buy milk ", 3)));
        assert_eq!(e.head.byte, 3);
        // Typed twice the same: the cursor is where the keyboard says.
        assert!(e.set_field(&mut f, &field("buyy milk ", 3)));
        assert_eq!(e.head.byte, 3);
        assert!(e.set_field(&mut f, &field("buy milk", 8)));
        // Enter, alone or with the word before it.
        assert!(e.set_field(&mut f, &field("buy milk\n", 9)));
        assert_eq!(e.body(), "Title\n- [ ] buy milk\n- [ ] \nend");
        assert_eq!(e.field(), field("", 0));
        assert!(e.set_field(&mut f, &field("eggs\n", 5)));
        assert_eq!(e.body(), "Title\n- [ ] buy milk\n- [ ] eggs\n- [ ] \nend");
        // Typed right after Enter, before the keyboard knew of the new line.
        assert!(e.set_late_field(&mut f, &field("eggs\n", 5), &field("eggs\nm", 6)));
        assert_eq!(e.field(), field("m", 1));
        assert!(!e.set_late_field(&mut f, &field("eggs\n", 5), &field("eggs", 4)));
        assert!(e.set_field(&mut f, &field("", 0)));
        // `[]` makes a task here too.
        e.key(&mut f, Key::Enter, false, false, 100.0);
        assert!(e.set_field(&mut f, &field("[", 1)));
        assert!(e.set_field(&mut f, &field("[]", 2)));
        assert_eq!(e.body(), "Title\n- [ ] buy milk\n- [ ] eggs\n- [ ] \nend");
        // A word being typed: the keyboard doesn't tell where in it the cursor is.
        let old = field("be here", 1);
        assert_eq!(old.follow("bee here".into()), field("bee here", 2));
        assert_eq!(old.follow("e here".into()), field("e here", 0));
        assert_eq!(old.follow("being here".into()), field("being here", 5));
        // Over a selection of several lines.
        e.select_all();
        assert_eq!(e.field(), Field::default());
        assert!(e.set_field(&mut f, &field("né", 3)));
        assert_eq!((e.body().as_str(), e.field()), ("né", field("né", 3)));
        assert!(e.set_field(&mut f, &field("n", 1)));
        assert_eq!(e.body(), "n");
    }

    /// Our copy of the text library has no word lists for these languages.
    #[test]
    fn languages_without_spaces_still_wrap_and_select() {
        for text in ["ภาษาไทยเขียนติดกันโดยไม่มีช่องว่างระหว่างคำ".repeat(6), "中文文本没有空格。".repeat(20), "日本語のテキスト".repeat(20)] {
            let (mut e, mut f) = editor(&format!("Title\n{text}"));
            let p = &e.doc.paras[1];
            assert!(p.layout.lines().count() > 1 && p.layout.width() <= 600.0, "{text}");
            let y = p.y + 4.0;
            e.select_word(40.0, y);
            assert!(e.has_selection());
            e.insert(&mut f, "x");
            assert!(e.body().contains('x'));
        }
    }

    /// Whatever is edited, undone or redone, laying out only what changed has to give the same
    /// as laying out everything.
    #[test]
    fn small_changes_match_a_full_layout() {
        let (mut e, mut f) = editor("Title\n# Head\n- [ ] a\n- b\n```rust\nlet x = 1;\n```\ntext **bold** and more\n1. one\n\nend");
        let mut fresh_fonts = Fonts::for_tests();
        // The same "random" numbers every time.
        let mut seed = 7u32;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as usize % below
        };
        let mut history = vec![e.body()];
        for n in 0..1500 {
            if e.undo.len() > 150 {
                history = vec![e.body()]; // Before the oldest steps are dropped.
                e.load(&history[0]);
                e.relayout(&mut f, 600.0);
            }
            let mut place = |e: &Editor| {
                let para = random(e.lines.len());
                let shown = &e.doc.paras[para].line.text;
                Pos { para, byte: shown.floor_char_boundary(random(shown.len() + 1)) }
            };
            e.head = place(&e);
            e.anchor = if n % 3 == 0 { place(&e) } else { e.head };
            e.last_edit = None;
            let steps = e.undo.len();
            match random(13) {
                0 => e.insert(&mut f, "x"),
                1 => e.insert(&mut f, "é\n- [ ] new\n"),
                2 => e.insert(&mut f, "\n```\n"),
                3 => e.insert(&mut f, "`"),
                4 => {
                    e.key(&mut f, Key::Backspace, false, false, 0.0);
                }
                5 => {
                    e.key(&mut f, Key::Delete, true, false, 0.0);
                }
                6 => {
                    e.key(&mut f, Key::Enter, false, false, 0.0);
                }
                7 => e.toggle_tasks(&mut f),
                8 => e.indent(&mut f, n % 2 == 0),
                9 => e.toggle_box(&mut f, e.head.para),
                10 => {
                    e.replace_all(&mut f, "e", false, "ee\u{301}");
                }
                _ => {
                    let back = 1 + random(4);
                    let now = e.body();
                    let undone = (0..back).take_while(|_| e.undo(&mut f, false)).count();
                    assert_eq!(e.body(), history[history.len() - 1 - undone], "undo {undone}, round {n}");
                    (0..undone).for_each(|_| assert!(e.undo(&mut f, true)));
                    assert_eq!(e.body(), now, "redo, round {n}");
                }
            }
            if e.undo.len() > steps {
                history.push(e.body());
            }
            if e.body().len() > 1500 {
                e.select_all();
                e.last_edit = None;
                e.insert(&mut f, "Title\n- [ ] a\n```\ncode\n```\nend");
                history.push(e.body());
            }
            let mut full = Editor::default();
            full.load(&e.body());
            full.relayout(&mut fresh_fonts, 600.0);
            assert_eq!(e.doc.paras.len(), full.doc.paras.len(), "round {n}");
            for (a, b) in e.doc.paras.iter().zip(&full.doc.paras) {
                assert_eq!((&a.line, a.height), (&b.line, b.height), "round {n}");
                assert!((a.y - b.y).abs() < 0.01, "round {n}: {} is not {}", a.y, b.y);
            }
            assert!((e.doc.height - full.doc.height).abs() < 0.01, "round {n}");
        }
    }

    #[test]
    fn typing_is_one_undo_step_that_keeps_one_line() {
        let (mut e, mut f) = editor("Title\none\ntwo");
        at(&mut e, 1, 3);
        for c in ["a", "b", "c"] {
            e.insert(&mut f, c);
        }
        assert_eq!((e.undo.len(), e.undo[0].changes.len()), (1, 1));
        assert_eq!(e.undo[0].changes[0].old, ["one"]);
        e.undo(&mut f, false);
        assert_eq!((e.body().as_str(), e.head), ("Title\none\ntwo", Pos { para: 1, byte: 3 }));
    }

    #[test]
    fn numbered_lists_count_up() {
        let (mut e, mut f) = editor("T\n9. nine");
        at(&mut e, 1, 7);
        e.key(&mut f, Key::Enter, false, false, 0.0);
        assert_eq!(e.body(), "T\n9. nine\n10. ");
    }
}
