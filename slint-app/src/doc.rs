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
const BOX_GAP: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Ink {
    #[default]
    Text,
    Muted,
    Accent,
}

/// How a piece of text looks. Doubles as Parley's "brush", so it comes back per glyph run.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Style {
    pub ink: Ink,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub strike: bool,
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
    /// Preview: a tinted background (code block) or a bar on the left (quote).
    pub block: Block,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Block {
    #[default]
    None,
    Code,
    Quote,
    Rule,
}

/// A laid-out line. Positions inside it are byte offsets into `line.text`.
pub struct Para {
    pub line: Line,
    pub layout: Layout<Style>,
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

    fn layout(&mut self, line: &Line, width: f32) -> Layout<Style> {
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
        }
        if let Some((at, _)) = line.task {
            b.push_inline_box(InlineBox {
                id: 0,
                kind: InlineBoxKind::InFlow,
                index: at,
                width: BOX + BOX_GAP,
                height: BOX,
                baseline: Some(BOX - 3.0),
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
    /// Replaces the content, keeping the layout of lines that didn't change.
    pub fn set(&mut self, fonts: &mut Fonts, lines: Vec<Line>, width: f32) {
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
        let changed: Vec<Para> = lines
            .into_iter()
            .take(new_end)
            .skip(same_start)
            .map(|line| {
                let layout = fonts.layout(&line, width);
                let height = layout.height().max(line.line_height);
                Para { line, layout, y: 0.0, height }
            })
            .collect();
        let old_end = self.paras.len() - same_end;
        self.paras.splice(same_start..old_end, changed);

        let mut y = 0.0;
        for p in &mut self.paras {
            y += p.line.gap_before;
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
        let pos = self.hit(x, y);
        let p = self.paras.get(pos.para)?;
        p.line.spans.iter().find(|s| s.link.is_some() && s.range.contains(&pos.byte))?.link.as_deref()
    }

    pub fn word_at(&self, x: f32, y: f32) -> (Pos, Pos) {
        let at = self.hit(x, y);
        let Some(p) = self.paras.get(at.para) else { return (at, at) };
        let r = Selection::word_from_point(&p.layout, x - p.line.indent, y - p.y).text_range();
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
            parley::PositionedLayoutItem::InlineBox(b) => Some(b),
            _ => None,
        })?;
        Some(Rect { x: b.x + p.line.indent, y: b.y + p.y, w: BOX, h: BOX })
    }

    /// The text of line `i`, cut into pieces of one style on one row.
    pub fn pieces(&self, i: usize, out: &mut Vec<Piece>) {
        let p = &self.paras[i];
        for line in p.layout.lines() {
            let m = line.metrics();
            let y = p.y + m.block_min_coord;
            for run in line.runs() {
                let mut open: Option<(Range<usize>, Style, f32, f32)> = None;
                let mut x = None;
                for c in run.visual_clusters() {
                    let start = *x.get_or_insert_with(|| c.visual_offset().unwrap_or(0.0));
                    let style = c.style().brush;
                    let range = c.text_range();
                    match &mut open {
                        Some((r, s, _, w)) if *s == style => {
                            r.start = r.start.min(range.start);
                            r.end = r.end.max(range.end);
                            *w += c.advance();
                        }
                        _ => {
                            if let Some(done) = open.replace((range, style, start, c.advance())) {
                                p.push(done, y, m.line_height, out);
                            }
                        }
                    }
                    x = Some(start + c.advance());
                }
                if let Some(done) = open {
                    p.push(done, y, m.line_height, out);
                }
            }
        }
    }
}

impl Para {
    fn push(&self, (r, style, x, w): (Range<usize>, Style, f32, f32), y: f32, h: f32, out: &mut Vec<Piece>) {
        let text = self.line.text[r].trim_end_matches(['\n', '\r']);
        if text.trim().is_empty() {
            return;
        }
        out.push(Piece {
            rect: Rect { x: x + self.line.indent, y, w, h },
            text: text.replace('\t', "    "),
            style,
            size: self.line.size,
        });
    }
}
