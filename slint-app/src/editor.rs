//! The note editor: source text, cursor, selection, undo and the task shortcuts of the
//! Tauri app's `checkbox.ts`. Drawing and hit testing live in `doc.rs`.

use std::time::{Duration, Instant};

use crate::doc::{Doc, Fonts, Ink, Line, Pos, Span, Style};
use crate::notes::task_marker;

const SIZE: f32 = 15.0;
const LINE_HEIGHT: f32 = 24.0;
/// Typing pauses longer than this start a new undo step.
const UNDO_PAUSE: Duration = Duration::from_millis(600);

struct Snapshot {
    lines: Vec<String>,
    anchor: Pos,
    head: Pos,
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

#[derive(Default)]
pub struct Editor {
    lines: Vec<String>,
    pub doc: Doc,
    pub anchor: Pos,
    pub head: Pos,
    /// Where Up/Down aim, so passing a short line doesn't lose the column.
    goal_x: Option<f32>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: Option<(Kind, Instant)>,
}

impl Editor {
    pub fn load(&mut self, fonts: &mut Fonts, body: &str) {
        self.lines = split(body);
        self.undo.clear();
        self.redo.clear();
        self.last_edit = None;
        self.goal_x = None;
        self.relayout(fonts, self.doc.width);
        (self.anchor, self.head) = (self.clamp(Pos::default()), self.clamp(Pos::default()));
    }

    pub fn body(&self) -> String {
        self.lines.join("\n")
    }

    pub fn relayout(&mut self, fonts: &mut Fonts, width: f32) {
        let mut in_code = false;
        let lines = self.lines.iter().enumerate().map(|(i, l)| shown_line(i, l, &mut in_code)).collect();
        self.doc.set(fonts, lines, width);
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
            self.undo.push(Snapshot { lines: self.lines.clone(), anchor: self.anchor, head: self.head });
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
    }

    pub fn undo(&mut self, fonts: &mut Fonts, redo: bool) -> bool {
        let from = if redo { &mut self.redo } else { &mut self.undo };
        let Some(s) = from.pop() else { return false };
        let now = Snapshot {
            lines: std::mem::replace(&mut self.lines, s.lines),
            anchor: self.anchor,
            head: self.head,
        };
        if redo { self.undo.push(now) } else { self.redo.push(now) }
        self.last_edit = None;
        self.relayout(fonts, self.doc.width);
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
        self.lines.splice(a.0..=b.0, new);
        self.relayout(fonts, self.doc.width);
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
            self.lines[para].replace_range(mark..mark + 1, if checked { " " } else { "x" });
            self.relayout(fonts, self.doc.width);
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
        let marks: Vec<_> = picked.iter().map(|&i| task_marker(&self.lines[i])).collect();
        if marks.iter().all(Option::is_some) {
            let check = marks.iter().flatten().any(|(_, done)| !done);
            for (&i, (mark, _)) in picked.iter().zip(marks.into_iter().flatten()) {
                self.lines[i].replace_range(mark..mark + 1, if check { "x" } else { " " });
            }
        } else {
            for (&i, mark) in picked.iter().zip(&marks) {
                if mark.is_none() {
                    let (at, bullet) = item_prefix(&self.lines[i]);
                    self.lines[i].insert_str(at, if bullet { "[ ] " } else { "- [ ] " });
                }
            }
        }
        self.relayout(fonts, self.doc.width);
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
        for l in &mut self.lines[a.para..=b.para] {
            if back {
                let n = l.bytes().take(2).take_while(|c| *c == b' ').count();
                l.replace_range(..n, "");
            } else {
                l.insert_str(0, "  ");
            }
        }
        self.relayout(fonts, self.doc.width);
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
            for &(i, a, b) in all.iter().rev() {
                self.lines[i].replace_range(a..b, with);
            }
            self.relayout(fonts, self.doc.width);
            self.head = self.clamp(self.head);
            self.anchor = self.head;
        }
        all.len()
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

fn shown_line(index: usize, source: &str, in_code: &mut bool) -> Line {
    let mut line = Line {
        text: source.to_string(),
        size: SIZE,
        line_height: LINE_HEIGHT,
        source_line: index,
        ..Default::default()
    };
    let mono = Style { mono: true, ..Default::default() };
    if source.trim_start().starts_with("```") {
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
        let pair = [("**", 0), ("~~", 1), ("`", 2), ("*", 3), ("_", 3)].into_iter().find_map(|(m, k)| {
            let inner = rest.strip_prefix(m)?;
            let word_before = text[..i].chars().next_back().is_some_and(char::is_alphanumeric);
            let len = inner.find(m).filter(|&n| n > 0)?;
            let tight = !inner.starts_with(' ') && !inner[..len].ends_with(' ');
            (tight && !(m == "_" && word_before)).then_some((m.len(), k, len))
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
        e.relayout(&mut fonts, 600.0);
        e.load(&mut fonts, body);
        (e, fonts)
    }

    fn at(e: &mut Editor, para: usize, byte: usize) {
        e.anchor = Pos { para, byte };
        e.head = e.anchor;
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
    fn numbered_lists_count_up() {
        let (mut e, mut f) = editor("T\n9. nine");
        at(&mut e, 1, 7);
        e.key(&mut f, Key::Enter, false, false, 0.0);
        assert_eq!(e.body(), "T\n9. nine\n10. ");
    }
}
