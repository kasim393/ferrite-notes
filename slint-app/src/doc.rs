//! Rich text layout for the note pane, shared by the editor and the preview.
//!
//! Slint's own `TextInput` draws plain text only, so it can't show a checkbox in place
//! of `- [ ] `, a bigger title or muted finished tasks. Instead, each line of the note is
//! laid out with Parley (the library Slint itself uses), and Slint draws the resulting
//! pieces as ordinary `Text`, `Rectangle` and checkbox elements. Only the lines near the
//! visible part are handed to Slint.

use std::ops::Range;

use parley::{
    Affinity, Alignment, AlignmentOptions, Cursor, FontContext, FontFamily, FontStyle, FontWeight,
    InlineBox, InlineBoxKind, Layout, LayoutContext, LineHeight, OverflowWrap, Selection,
    StyleProperty, VerticalAlign,
};

/// Checkbox size and the gap after it, as in the Tauri app's CSS.
pub const BOX: f32 = 16.0;
/// In the editor the text starts a little further away than in the preview.
const BOX_GAP: f32 = 10.0;
const PREVIEW_BOX_GAP: f32 = 6.0;
/// Space around inline code in the preview, on its tinted background.
const CODE_PAD: f32 = 5.0;
/// Space inside a table cell, left and right, and above and below.
pub const CELL_X: f32 = 13.0;
pub const CELL_Y: f32 = 6.0;
/// Inline code in the preview is a little smaller than the text around it.
const SMALL: f32 = 0.92;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Ink {
    #[default]
    Text,
    Muted,
    Accent,
    /// Preview: colours in code blocks.
    Keyword,
    Str,
    Number,
    Name,
}

/// How a piece of text looks. Doubles as Parley's "brush", so it comes back per glyph run.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Style {
    pub ink: Ink,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub strike: bool,
    /// Preview: inline code, smaller and on a tinted background.
    pub code: bool,
    pub underline: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
    pub link: Option<String>,
}

/// One line (editor) or block (preview) before layout.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Line {
    pub text: String,
    pub spans: Vec<Span>,
    pub base: Style,
    pub size: f32,
    pub line_height: f32,
    /// A checkbox sits in the text at this byte offset.
    pub task: Option<(usize, bool)>,
    /// Editor: bytes of the source hidden at `task.0` (`- [ ] `).
    pub hidden: usize,
    /// Preview: the source line the checkbox belongs to.
    pub source_line: usize,
    pub indent: f32,
    pub gap_before: f32,
    pub gap_after: f32,
    /// Preview: a bullet or number in the margin.
    pub marker: String,
    /// Preview: what is drawn with the text.
    pub block: Block,
    /// Preview: the quotes this line is in, outermost first, each with its bar's position.
    pub quotes: Vec<(usize, f32)>,
    /// Preview: this line is a table row (`text` is empty then).
    pub cells: Vec<Cell>,
    /// Which table the row belongs to, counted from 1.
    pub table: usize,
    /// Every other table row is tinted.
    pub shaded: bool,
    /// Preview: this line is a picture.
    pub picture: Option<Picture>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Cell {
    pub line: Line,
    /// The column's place in the table, set by `Doc::fit_tables`.
    pub x: f32,
    pub w: f32,
    /// 0 = left, 0.5 = centre, 1 = right.
    pub align: f32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Picture {
    pub url: String,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Block {
    #[default]
    None,
    Code,
    /// A line across, as thick as the row is high.
    Rule,
    /// A big heading, with a thin line under it.
    Heading,
}

/// The line under a big heading: this far below it, in parts of the text size.
pub const UNDER_HEADING: f32 = 0.3;

/// A laid-out line. Positions inside it are byte offsets into `line.text`.
pub struct Para {
    pub line: Line,
    pub layout: Layout<Style>,
    /// One per table cell.
    pub cells: Vec<Layout<Style>>,
    /// The bullet or number, laid out.
    marker: Option<(Line, Layout<Style>)>,
    pub y: f32,
    pub height: f32,
}

pub struct Fonts {
    pub fcx: FontContext,
    lcx: LayoutContext<Style>,
    pub ui: String,
    pub mono: String,
}

impl Fonts {
    pub fn new() -> Self {
        // Slint's own collection, so both sides pick the same font files.
        Self::with(slint::fontique_012::shared_collection())
    }

    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self::with(Default::default())
    }

    fn with(collection: parley::fontique::Collection) -> Self {
        Self {
            fcx: FontContext { collection, source_cache: Default::default() },
            lcx: LayoutContext::new(),
            ui: String::new(),
            mono: String::new(),
        }
    }

    /// The first installed family of `names`.
    pub fn pick(&mut self, names: &[&str]) -> String {
        names
            .iter()
            .find(|n| self.fcx.collection.family_id(n).is_some())
            .or(names.last())
            .map(|n| n.to_string())
            .unwrap_or_default()
    }

    pub fn layout(&mut self, line: &Line, width: f32) -> Layout<Style> {
        // An empty line still needs a cursor and a height.
        let text = &line.text;
        let mut b = self.lcx.ranged_builder(&mut self.fcx, text, 1.0, false);
        b.push_default(StyleProperty::FontFamily(FontFamily::named(&self.ui)));
        b.push_default(StyleProperty::FontSize(line.size));
        b.push_default(StyleProperty::LineHeight(LineHeight::Absolute(line.line_height)));
        b.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
        b.push_default(StyleProperty::Brush(line.base));
        if line.base.bold {
            b.push_default(StyleProperty::FontWeight(FontWeight::new(bold_weight(line.size))));
        }
        if line.base.mono {
            b.push_default(StyleProperty::FontFamily(FontFamily::named(&self.mono)));
        }
        for s in &line.spans {
            let r = || s.range.clone();
            b.push(StyleProperty::Brush(s.style), r());
            if s.style.bold {
                b.push(StyleProperty::FontWeight(FontWeight::new(bold_weight(line.size))), r());
            }
            if s.style.italic {
                b.push(StyleProperty::FontStyle(FontStyle::Italic), r());
            }
            if s.style.mono {
                b.push(StyleProperty::FontFamily(FontFamily::named(&self.mono)), r());
            }
            if s.style.code {
                b.push(StyleProperty::FontSize(line.size * SMALL), r());
            }
        }
        if let Some((at, _)) = line.task {
            b.push_inline_box(InlineBox {
                id: 0,
                kind: InlineBoxKind::InFlow,
                index: at,
                width: BOX + if line.hidden > 0 { BOX_GAP } else { PREVIEW_BOX_GAP },
                height: BOX,
                baseline: Some(BOX - 3.0),
                vertical_align: VerticalAlign::default(),
            });
        }
        for at in line.spans.iter().filter(|s| s.style.code).flat_map(|s| [s.range.start, s.range.end]) {
            b.push_inline_box(InlineBox {
                id: 1,
                kind: InlineBoxKind::InFlow,
                index: at,
                width: CODE_PAD,
                height: 1.0,
                baseline: Some(1.0),
                vertical_align: VerticalAlign::default(),
            });
        }
        let mut layout = b.build(text);
        layout.break_all_lines(Some((width - line.indent).max(40.0)));
        layout.align(Alignment::Start, AlignmentOptions::default());
        layout
    }
}

/// The title is semibold (600) as in the CSS, inline bold is 700.
pub fn bold_weight(size: f32) -> f32 {
    if size > 18.0 { 600.0 } else { 700.0 }
}

/// A position in the document: line number and byte offset into that line's shown text.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Pos {
    pub para: usize,
    pub byte: usize,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A stretch of text in one style, ready to be a Slint `Text`.
pub struct Piece {
    pub rect: Rect,
    pub text: String,
    pub style: Style,
    pub size: f32,
}

#[derive(Default)]
pub struct Doc {
    pub paras: Vec<Para>,
    pub width: f32,
    pub height: f32,
}

impl Doc {
    /// Gives every table's columns a place: as wide as their text, and when that doesn't
    /// fit, the widest columns give way first.
    fn fit_tables(fonts: &mut Fonts, lines: &mut [Line], width: f32) {
        for rows in lines.chunk_by_mut(|a, b| a.table == b.table) {
            let count = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
            if count == 0 {
                continue;
            }
            let mut columns = vec![0.0f32; count];
            for (i, c) in rows.iter().flat_map(|r| r.cells.iter().enumerate()) {
                columns[i] = columns[i].max(fonts.layout(&c.line, 1e5).width().ceil() + 1.0);
            }
            let room = (width - rows[0].indent - 2.0 * CELL_X * count as f32).max(40.0 * count as f32);
            if columns.iter().sum::<f32>() > room {
                let mut cap = room / count as f32;
                for _ in 0..count {
                    let narrow: f32 = columns.iter().filter(|c| **c <= cap).sum();
                    let wide = columns.iter().filter(|c| **c > cap).count().max(1);
                    cap = (room - narrow) / wide as f32;
                }
                columns.iter_mut().for_each(|c| *c = c.min(cap));
            }
            for r in rows {
                let mut x = r.indent;
                r.cells.resize_with(count, Cell::default);
                for (c, w) in r.cells.iter_mut().zip(&columns) {
                    (c.x, c.w) = (x, w + 2.0 * CELL_X);
                    x += c.w;
                }
            }
        }
    }

    /// Replaces the content, keeping the layout of lines that didn't change.
    pub fn set(&mut self, fonts: &mut Fonts, mut lines: Vec<Line>, width: f32) {
        Self::fit_tables(fonts, &mut lines, width);
        if width != self.width {
            self.paras.clear();
            self.width = width;
        }
        let same_start =
            lines.iter().zip(&self.paras).take_while(|(l, p)| **l == p.line).count();
        let max_end = lines.len().min(self.paras.len()) - same_start;
        let same_end = lines
            .iter()
            .rev()
            .zip(self.paras.iter().rev())
            .take(max_end)
            .take_while(|(l, p)| **l == p.line)
            .count();
        let new_end = lines.len() - same_end;
        let changed = lines.drain(same_start..new_end).collect();
        self.splice(fonts, same_start..self.paras.len() - same_end, changed);
    }

    /// Puts `new` in the place of these lines. Only `new` is laid out; the lines below move.
    pub fn splice(&mut self, fonts: &mut Fonts, old: Range<usize>, new: Vec<Line>) {
        let width = self.width;
        let new: Vec<Para> = new
            .into_iter()
            .map(|line| {
                let layout = fonts.layout(&line, width);
                let cells: Vec<_> =
                    line.cells.iter().map(|c| fonts.layout(&c.line, c.w - 2.0 * CELL_X)).collect();
                let height = match &line.picture {
                    Some(p) => p.h,
                    None => cells
                        .iter()
                        .map(|c| c.height() + 2.0 * CELL_Y)
                        .fold(layout.height().max(line.line_height), f32::max),
                };
                let marker = (!line.marker.is_empty()).then(|| {
                    // Bullets use the code font: they are small in most others, and square in
                    // Bahnschrift.
                    let mono = !line.marker.ends_with('.');
                    let scale = if mono { 1.2 } else { 1.0 };
                    let marker = Line {
                        text: line.marker.clone(),
                        base: Style { ink: line.base.ink, mono, ..Default::default() },
                        size: line.size * scale,
                        line_height: line.line_height,
                        ..Default::default()
                    };
                    let layout = fonts.layout(&marker, 1e5);
                    (marker, layout)
                });
                Para { line, layout, cells, marker, y: 0.0, height }
            })
            .collect();
        let (start, new_end) = (old.start, old.start + new.len());
        let below = |p: &Para| p.y + p.height + p.line.gap_after;
        let mut y = start.checked_sub(1).map_or(0.0, |i| below(&self.paras[i]));
        self.paras.splice(old, new);
        for (i, p) in self.paras.iter_mut().enumerate().skip(start) {
            y += p.line.gap_before;
            if i >= new_end && p.y == y {
                return; // From here on, nothing moved.
            }
            p.y = y;
            y += p.height + p.line.gap_after;
        }
        self.height = y;
    }

    pub fn clear(&mut self) {
        self.paras.clear();
    }

    fn para_at(&self, y: f32) -> usize {
        self.paras.partition_point(|p| p.y <= y).saturating_sub(1)
    }

    /// Lines that touch `top..bottom`.
    pub fn visible(&self, top: f32, bottom: f32) -> Range<usize> {
        let start = self.para_at(top);
        let end = self.paras.partition_point(|p| p.y < bottom);
        start..end.max(start)
    }

    pub fn hit(&self, x: f32, y: f32) -> Pos {
        let para = self.para_at(y);
        let Some(p) = self.paras.get(para) else { return Pos::default() };
        let local_y = (y - p.y).clamp(0.0, (p.height - 1.0).max(0.0));
        let c = Cursor::from_point(&p.layout, x - p.line.indent, local_y);
        Pos { para, byte: c.index().min(p.line.text.len()) }
    }

    /// The line whose checkbox is at this point.
    pub fn hit_box(&self, x: f32, y: f32) -> Option<usize> {
        let para = self.para_at(y);
        let r = self.box_rect(para)?;
        let near = |v: f32, a: f32, len: f32| v >= a - 3.0 && v <= a + len + 3.0;
        (near(x, r.x, r.w) && near(y, r.y, r.h)).then_some(para)
    }

    pub fn hit_link(&self, x: f32, y: f32) -> Option<&str> {
        let p = self.paras.get(self.para_at(y))?;
        let (line, layout, left, top) = p.parts().find(|(_, layout, left, top)| {
            (*left..*left + layout.width()).contains(&x) && (*top..*top + layout.height()).contains(&y)
        })?;
        let byte = Cursor::from_point(layout, x - left, y - top).index();
        line.spans.iter().find(|s| s.link.is_some() && s.range.contains(&byte))?.link.as_deref()
    }

    pub fn word_at(&self, x: f32, y: f32) -> (Pos, Pos) {
        let at = self.hit(x, y);
        let Some(p) = self.paras.get(at.para) else { return (at, at) };
        let mut r = Selection::word_from_point(&p.layout, x - p.line.indent, y - p.y).text_range();
        // The gap after a word, or the empty space after the line: the word before it.
        let before = &p.line.text[..r.start.min(p.line.text.len())];
        if p.line.text.get(r.clone()).is_none_or(|s| s.trim().is_empty()) && !before.ends_with(char::is_whitespace) {
            let start = before.char_indices().rev().take_while(|(_, c)| !c.is_whitespace()).last();
            r = start.map_or(r.start, |(i, _)| i)..before.len();
        }
        (Pos { byte: r.start, ..at }, Pos { byte: r.end.min(p.line.text.len()), ..at })
    }

    fn cursor(&self, pos: Pos) -> Option<(&Para, Cursor)> {
        let p = self.paras.get(pos.para)?;
        // A caret at the start of a task belongs after its box, not before it.
        Some((p, Cursor::from_byte_index(&p.layout, pos.byte, Affinity::Downstream)))
    }

    pub fn caret(&self, pos: Pos) -> Rect {
        let Some((p, c)) = self.cursor(pos) else { return Rect::default() };
        let g = c.geometry(&p.layout, 1.5);
        let mut r = Rect {
            x: g.x0 as f32 + p.line.indent,
            y: g.y0 as f32 + p.y,
            w: 1.5,
            h: (g.y1 - g.y0) as f32,
        };
        if p.line.text.is_empty() {
            (r.y, r.h) = (p.y, p.line.line_height);
        }
        if let (Some((at, _)), Some(b)) = (p.line.task, self.box_rect(pos.para)) {
            if at == pos.byte {
                r.x = r.x.max(b.x + BOX + BOX_GAP);
                (r.y, r.h) = (p.y, p.line.line_height);
            }
        }
        // As tall as the text, not the whole line, like a browser's caret.
        let pad = (r.h - p.line.size * 1.25).max(0.0) / 2.0;
        Rect { y: r.y + pad, h: r.h - 2.0 * pad, ..r }
    }

    /// Moves one character (or word) left or right, crossing lines.
    pub fn step(&self, pos: Pos, forward: bool, word: bool) -> Pos {
        let Some((p, c)) = self.cursor(pos) else { return pos };
        let next = match (forward, word) {
            (true, false) => c.next_visual(&p.layout),
            (false, false) => c.previous_visual(&p.layout),
            (true, true) => c.next_logical_word(&p.layout),
            (false, true) => c.previous_logical_word(&p.layout),
        };
        let byte = next.index().min(p.line.text.len());
        if byte != pos.byte {
            Pos { byte, ..pos }
        } else if forward && pos.para + 1 < self.paras.len() {
            Pos { para: pos.para + 1, byte: 0 }
        } else if !forward && pos.para > 0 {
            Pos { para: pos.para - 1, byte: self.paras[pos.para - 1].line.text.len() }
        } else {
            pos
        }
    }

    pub fn end(&self) -> Pos {
        let para = self.paras.len().saturating_sub(1);
        Pos { para, byte: self.paras.get(para).map_or(0, |p| p.line.text.len()) }
    }

    /// Start or end of the row (of a wrapped line) that `pos` is on.
    pub fn row_edge(&self, pos: Pos, end: bool) -> Pos {
        let c = self.caret(pos);
        let Some(p) = self.paras.get(pos.para) else { return pos };
        let y = c.y + c.h / 2.0 - p.y;
        for line in p.layout.lines() {
            let m = line.metrics();
            if y <= m.block_max_coord {
                let r = line.text_range();
                let last_row = r.end >= p.line.text.len();
                let mut byte = if end { r.end } else { r.start };
                if end && !last_row {
                    // Stay on this row: before the space it wrapped at.
                    byte = p.line.text[..r.end].char_indices().last().map_or(byte, |(i, _)| i);
                }
                return Pos { byte: byte.min(p.line.text.len()), ..pos };
            }
        }
        if end { Pos { byte: p.line.text.len(), ..pos } } else { Pos { byte: 0, ..pos } }
    }

    pub fn selection(&self, a: Pos, b: Pos, visible: Range<usize>) -> Vec<Rect> {
        let (a, b) = (a.min(b), a.max(b));
        let mut out = Vec::new();
        if a == b {
            return out;
        }
        for i in visible.start.max(a.para)..visible.end.min(b.para + 1) {
            let p = &self.paras[i];
            let from = if i == a.para { a.byte } else { 0 };
            let to = if i == b.para { b.byte } else { p.line.text.len() };
            let at = |byte| Cursor::from_byte_index(&p.layout, byte, Affinity::Downstream);
            if from < to {
                for (g, _) in Selection::new(at(from), at(to)).geometry(&p.layout) {
                    out.push(Rect {
                        x: g.x0 as f32 + p.line.indent,
                        y: g.y0 as f32 + p.y,
                        w: (g.x1 - g.x0) as f32,
                        h: (g.y1 - g.y0) as f32,
                    });
                }
            }
            if i < b.para {
                // The selected line break, as a sliver at the end of the line.
                let c = self.caret(Pos { para: i, byte: p.line.text.len() });
                let bottom = p.y + p.height;
                out.push(Rect { x: c.x, y: bottom - p.line.line_height, w: 5.0, h: p.line.line_height });
            }
        }
        out
    }

    pub fn box_rect(&self, para: usize) -> Option<Rect> {
        let p = self.paras.get(para)?;
        p.line.task?;
        let line = p.layout.lines().next()?;
        let b = line.items().find_map(|i| match i {
            parley::PositionedLayoutItem::InlineBox(b) if b.id == 0 => Some(b),
            _ => None,
        })?;
        Some(Rect { x: b.x + p.line.indent, y: b.y + p.y, w: BOX, h: BOX })
    }

    /// The text of line `i`, cut into pieces of one style on one row.
    pub fn pieces(&self, i: usize, out: &mut Vec<Piece>) {
        for (line, layout, left, top) in self.paras[i].parts() {
            each_run(layout, |run| {
                let text = line.text[run.range.clone()].trim_end_matches(['\n', '\r']);
                if !text.trim().is_empty() {
                    out.push(Piece {
                        rect: Rect { x: run.x + left, y: run.top + top, w: run.w, h: run.height },
                        text: text.replace('\t', "    "),
                        style: run.style,
                        size: if run.style.code { line.size * SMALL } else { line.size },
                    });
                }
            });
        }
    }

    /// Everything about line `i` that isn't text: backgrounds, bars, rules, table lines.
    pub fn decor(&self, i: usize, out: &mut Vec<(Rect, Decor)>) {
        let p = &self.paras[i];
        for (line, layout, left, top) in p.parts() {
            if !line.spans.iter().any(|s| s.style.code) {
                continue;
            }
            each_run(layout, |run| {
                if run.style.code {
                    let h = line.size * 1.3;
                    let y = run.top + top + (run.height - h) / 2.0;
                    out.push((Rect { x: run.x + left - CODE_PAD, y, w: run.w + 2.0 * CODE_PAD, h }, Decor::Code));
                }
            });
        }
        let line = &p.line;
        match line.block {
            Block::None => {}
            Block::Code => {
                let (x, pad) = (line.indent - 14.0, line.pad());
                let r = Rect { x, y: p.y - pad, w: self.width - x, h: p.height + 2.0 * pad };
                out.push((r, Decor::CodeBlock));
            }
            Block::Rule => {
                let r = Rect { x: line.indent, y: p.y, w: self.width - line.indent, h: line.line_height };
                out.push((r, Decor::Line));
            }
            Block::Heading => {
                let y = p.y + p.height + line.size * UNDER_HEADING;
                out.push((Rect { x: line.indent, y, w: self.width - line.indent, h: 1.0 }, Decor::Line));
            }
        }
        for quote in &line.quotes {
            // Goes on from the line above when that is in the same quote.
            let above = i.checked_sub(1).map(|i| &self.paras[i]).filter(|p| p.line.quotes.contains(quote));
            let top = above.map_or(p.y - line.pad(), |a| a.y + a.height);
            let bottom = p.y + p.height + line.pad();
            out.push((Rect { x: quote.1, y: top, w: 4.0, h: bottom - top }, Decor::Line));
        }
        if let (Some(first), Some(last)) = (line.cells.first(), line.cells.last()) {
            let right = last.x + last.w;
            if line.shaded {
                // Below the line that the row above drew.
                let r = Rect { x: first.x, y: p.y + 1.0, w: right - first.x, h: p.height - 1.0 };
                out.insert(0, (r, Decor::Shade));
            }
            let mut stroke = |x, y, w, h| out.push((Rect { x, y, w, h }, Decor::Line));
            if i == 0 || self.paras[i - 1].line.table != line.table {
                stroke(first.x, p.y, right - first.x, 1.0);
            }
            stroke(first.x, p.y + p.height, right - first.x + 1.0, 1.0);
            for c in &line.cells {
                stroke(c.x, p.y, 1.0, p.height);
            }
            stroke(right, p.y, 1.0, p.height);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Decor {
    /// Behind inline code.
    Code,
    CodeBlock,
    /// Behind every other table row.
    Shade,
    Line,
}

impl Line {
    /// Space above and below the text that belongs to the block.
    pub fn pad(&self) -> f32 {
        if self.block == Block::Code { 12.0 } else { 0.0 }
    }
}

impl Para {
    /// The laid-out texts of this line (itself, or its table cells, and the bullet or
    /// number) and where they start.
    pub fn parts(&self) -> impl Iterator<Item = (&Line, &Layout<Style>, f32, f32)> {
        let own = self.line.cells.is_empty().then_some((&self.line, &self.layout, self.line.indent, self.y));
        let cells = self.line.cells.iter().zip(&self.cells).map(|(c, layout)| {
            let spare = (c.w - 2.0 * CELL_X - layout.width()).max(0.0);
            (&c.line, layout, c.x + CELL_X + spare * c.align, self.y + CELL_Y)
        });
        let marker = self.marker.iter().map(|(line, layout)| {
            let gap = if line.text.ends_with('.') { 5.0 } else { 7.0 };
            (line, layout, self.line.indent - gap - layout.width(), self.y)
        });
        own.into_iter().chain(cells).chain(marker)
    }
}

/// A stretch of one style on one row, relative to its layout.
pub struct StyledRun<'a> {
    pub run: parley::layout::Run<'a, Style>,
    pub clusters: Vec<parley::layout::Cluster<'a, Style>>,
    pub range: Range<usize>,
    pub style: Style,
    pub x: f32,
    pub w: f32,
    /// The row's top, height and baseline.
    pub top: f32,
    pub height: f32,
    pub baseline: f32,
}

pub fn each_run<'a>(layout: &'a Layout<Style>, mut f: impl FnMut(StyledRun<'a>)) {
    for line in layout.lines() {
        let m = line.metrics();
        for run in line.runs() {
            let mut open: Option<StyledRun<'a>> = None;
            let mut next_x = None;
            for c in run.visual_clusters() {
                let x = next_x.unwrap_or_else(|| c.visual_offset().unwrap_or(0.0));
                next_x = Some(x + c.advance());
                let (style, range, w) = (c.style().brush, c.text_range(), c.advance());
                match &mut open {
                    Some(o) if o.style == style => {
                        o.range = o.range.start.min(range.start)..o.range.end.max(range.end);
                        o.w += w;
                        o.clusters.push(c);
                    }
                    _ => {
                        let started = StyledRun {
                            run,
                            clusters: vec![c],
                            range,
                            style,
                            x,
                            w,
                            top: m.block_min_coord,
                            height: m.line_height,
                            baseline: m.baseline,
                        };
                        if let Some(done) = open.replace(started) {
                            f(done);
                        }
                    }
                }
            }
            if let Some(done) = open {
                f(done);
            }
        }
    }
}
