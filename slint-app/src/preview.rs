//! The preview: markdown → styled lines for `doc.rs`. Raw HTML is shown as text and
//! never run.

use pulldown_cmark::{Alignment, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::doc::{Block, Cell, Ink, Line, Picture, Span, Style};

const SIZE: f32 = 15.0;
const LINE_HEIGHT: f32 = 24.0;
const LIST_INDENT: f32 = 40.0;
/// As in the CSS: a task's box sits where the bullet was.
const TASK_SHIFT: f32 = 21.0;
const GAP: f32 = 15.0;

struct Builder {
    out: Vec<Line>,
    line: Line,
    style: Style,
    link: Option<String>,
    /// Open lists: the next number, or `None` for bullets.
    lists: Vec<Option<u64>>,
    /// For each open list: is its current item a task?
    tasks: Vec<bool>,
    quote: usize,
    marker: String,
    gap: f32,
    /// Tables so far, the open one's column alignments and its current row.
    tables: usize,
    aligns: Vec<Alignment>,
    row: Vec<Cell>,
    head: bool,
    /// The open image: its address and the alt text so far.
    image: Option<(String, String)>,
}

impl Builder {
    fn text(&mut self, text: &str, style: Style) {
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(text);
            return;
        }
        let start = self.line.text.len();
        self.line.text.push_str(text);
        let ink = if self.link.is_some() { Ink::Accent } else { style.ink };
        if style != Style::default() || self.link.is_some() {
            self.line.spans.push(Span {
                range: start..self.line.text.len(),
                style: Style { ink, underline: self.link.is_some(), ..style },
                link: self.link.clone(),
            });
        }
    }

    /// Ends the current block, if it has anything in it.
    fn flush(&mut self) {
        let mut line = std::mem::take(&mut self.line);
        let blank = line.text.is_empty() && line.cells.is_empty() && line.picture.is_none();
        if blank && line.task.is_none() && line.block != Block::Rule {
            return;
        }
        if line.size == 0.0 {
            (line.size, line.line_height) = (SIZE, LINE_HEIGHT);
        }
        line.indent += LIST_INDENT * self.lists.len() as f32
            - TASK_SHIFT * self.tasks.iter().filter(|t| **t).count() as f32;
        if self.quote > 0 {
            line.indent += 17.0 * self.quote as f32;
            line.block = Block::Quote;
            line.base.ink = Ink::Muted;
        }
        if matches!(line.task, Some((_, true))) {
            line.base.ink = Ink::Muted;
        }
        // Spans were styled before the line's own look was known.
        for s in &mut line.spans {
            if s.style.ink == Ink::Text {
                s.style.ink = line.base.ink;
            }
            s.style.bold |= line.base.bold;
        }
        line.marker = std::mem::take(&mut self.marker);
        line.gap_before = if self.out.is_empty() { 0.0 } else { line.gap_before.max(self.gap) };
        self.gap = if self.lists.is_empty() { GAP } else { 0.0 };
        self.out.push(line);
    }
}

/// `picture` gives the size to show an image at, or `None` while it isn't there (its alt
/// text stands in for it).
pub fn lines(body: &str, picture: &mut dyn FnMut(&str) -> Option<(f32, f32)>) -> Vec<Line> {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let starts: Vec<usize> =
        std::iter::once(0).chain(body.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let mut b = Builder {
        out: Vec::new(),
        line: Line::default(),
        style: Style::default(),
        link: None,
        lists: Vec::new(),
        tasks: Vec::new(),
        quote: 0,
        marker: String::new(),
        gap: 0.0,
        tables: 0,
        aligns: Vec::new(),
        row: Vec::new(),
        head: false,
        image: None,
    };
    let mut code = false;

    for (event, range) in Parser::new_ext(body, opts).into_offset_iter() {
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    b.flush();
                    let scale = match level {
                        HeadingLevel::H1 => 2.0,
                        HeadingLevel::H2 => 1.5,
                        HeadingLevel::H3 => 1.17,
                        _ => 1.0,
                    };
                    b.line.size = SIZE * scale;
                    b.line.line_height = b.line.size * 1.25;
                    b.line.gap_before = b.line.size * 1.2;
                    b.line.base.bold = true;
                }
                Tag::List(first) => {
                    b.flush();
                    b.gap = if b.lists.is_empty() { b.gap } else { 0.0 };
                    b.lists.push(first);
                    b.tasks.push(false);
                }
                Tag::Item => {
                    b.flush();
                    if let Some(t) = b.tasks.last_mut() {
                        *t = false;
                    }
                    b.marker = match b.lists.last_mut() {
                        Some(Some(n)) => {
                            *n += 1;
                            format!("{}.", *n - 1)
                        }
                        _ => "•".into(),
                    };
                }
                Tag::BlockQuote(_) => {
                    b.flush();
                    b.quote += 1;
                }
                Tag::CodeBlock(_) => {
                    b.flush();
                    code = true;
                }
                Tag::Strong => b.style.bold = true,
                Tag::Emphasis => b.style.italic = true,
                Tag::Strikethrough => b.style.strike = true,
                Tag::Link { dest_url, .. } => b.link = Some(dest_url.to_string()),
                Tag::Image { dest_url, .. } => b.image = Some((dest_url.to_string(), String::new())),
                Tag::Table(aligns) => {
                    b.flush();
                    b.tables += 1;
                    b.aligns = aligns;
                }
                Tag::TableHead => b.head = true,
                Tag::Paragraph if b.out.is_empty() => {
                    // The first line is the note's title, as in the editor.
                    b.line.size = SIZE * 1.4;
                    b.line.line_height = b.line.size * 1.4;
                    b.line.base.bold = true;
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item => b.flush(),
                TagEnd::List(_) => {
                    b.flush();
                    b.lists.pop();
                    b.tasks.pop();
                    b.gap = if b.lists.is_empty() { GAP } else { 0.0 };
                }
                TagEnd::BlockQuote(_) => {
                    b.flush();
                    b.quote = b.quote.saturating_sub(1);
                }
                TagEnd::CodeBlock => {
                    let text = b.line.text.trim_end_matches('\n').to_string();
                    b.line.text = text;
                    b.line.spans.clear();
                    b.line.base.mono = true;
                    (b.line.size, b.line.line_height) = (SIZE * 0.92, 22.0);
                    b.line.block = Block::Code;
                    b.line.indent = 14.0;
                    b.line.gap_before = GAP + 12.0;
                    b.line.gap_after = 12.0;
                    b.flush();
                    code = false;
                }
                TagEnd::Strong => b.style.bold = false,
                TagEnd::Emphasis => b.style.italic = false,
                TagEnd::Strikethrough => b.style.strike = false,
                TagEnd::Link => b.link = None,
                TagEnd::Image => {
                    let Some((url, alt)) = b.image.take() else { continue };
                    if let Some((w, h)) = picture(&url) {
                        b.flush();
                        b.line.picture = Some(Picture { url, w, h });
                        b.flush();
                    } else {
                        let alt = if alt.is_empty() { "image" } else { &alt };
                        b.text(alt, Style { ink: Ink::Muted, italic: true, ..b.style });
                    }
                }
                TagEnd::TableCell => {
                    let mut line = std::mem::take(&mut b.line);
                    (line.size, line.line_height) = (SIZE, LINE_HEIGHT);
                    line.base.bold = b.head;
                    line.spans.iter_mut().for_each(|s| s.style.bold |= b.head);
                    let align = match b.aligns.get(b.row.len()) {
                        Some(Alignment::Center) => 0.5,
                        Some(Alignment::Right) => 1.0,
                        None | Some(Alignment::None) if b.head => 0.5, // as browsers do
                        _ => 0.0,
                    };
                    b.row.push(Cell { line, align, ..Default::default() });
                }
                TagEnd::TableHead | TagEnd::TableRow => {
                    b.head = false;
                    b.line.cells = std::mem::take(&mut b.row);
                    b.line.table = b.tables;
                    b.flush();
                    b.gap = 0.0;
                }
                TagEnd::Table => b.gap = GAP,
                _ => {}
            },
            Event::Text(t) => {
                let style = if code { Style::default() } else { b.style };
                b.text(&t, style);
            }
            Event::Code(t) => b.text(&t, Style { mono: true, code: true, ..b.style }),
            Event::Html(t) | Event::InlineHtml(t) => {
                b.text(t.trim_end(), Style { ink: Ink::Muted, mono: true, ..b.style })
            }
            Event::SoftBreak => b.text(" ", b.style),
            Event::HardBreak => b.text("\n", b.style),
            Event::Rule => {
                b.flush();
                b.line.block = Block::Rule;
                b.flush();
            }
            Event::TaskListMarker(done) => {
                b.marker.clear();
                b.line.task = Some((b.line.text.len(), done));
                if let Some(t) = b.tasks.last_mut() {
                    *t = true;
                }
                b.line.source_line = starts.partition_point(|&s| s <= range.start) - 1;
            }
            _ => {}
        }
    }
    b.flush();
    b.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_only(body: &str) -> Vec<Line> {
        lines(body, &mut |_| None)
    }

    #[test]
    fn tables_keep_rows_cells_and_alignment() {
        let l = lines_only("T\n\n| a | b |\n|---|--:|\n| 1 | `2` |\n\nafter");
        assert_eq!(l.len(), 4);
        assert!(l[1].cells[0].line.base.bold && l[1].table == 1);
        assert_eq!((l[2].cells[1].line.text.as_str(), l[2].cells[1].align), ("2", 1.0));
        assert_eq!((l[2].gap_before, l[3].text.as_str()), (0.0, "after"));
    }

    #[test]
    fn images_show_once_loaded_and_alt_text_until_then() {
        let body = "T\n\nbefore ![a cat](https://example.com/c.png) after";
        assert_eq!(lines_only(body)[1].text, "before a cat after");
        let l = lines(body, &mut |url| url.ends_with("c.png").then_some((40.0, 30.0)));
        let texts: Vec<_> = l.iter().map(|l| l.text.trim()).collect();
        assert_eq!(texts, ["T", "before", "", "after"]);
        assert_eq!(l[2].picture.as_ref().map(|p| p.h), Some(30.0));
    }

    #[test]
    fn tasks_know_their_source_line() {
        let l = lines_only("Title\n\n- [ ] one\n- [x] two\n  - deep\n\n## Head\n\n```\na\n b\n```");
        let shown: Vec<_> = l.iter().map(|l| (l.text.as_str(), l.task.map(|t| t.1), l.source_line)).collect();
        assert_eq!(shown[0], ("Title", None, 0));
        assert_eq!(shown[1], ("one", Some(false), 2));
        assert_eq!(shown[2], ("two", Some(true), 3));
        assert_eq!((shown[3].0, l[3].marker.as_str()), ("deep", "•"));
        assert!(l[4].base.bold && l[5].block == Block::Code);
        assert_eq!(l[5].text, "a\n b");
    }

    #[test]
    fn links_keep_their_address() {
        let l = lines_only("see [site](https://example.com) and <script>x</script>");
        assert_eq!(l[0].spans.iter().find_map(|s| s.link.as_deref()), Some("https://example.com"));
        assert!(l[0].text.contains("<script>"));
    }
}
