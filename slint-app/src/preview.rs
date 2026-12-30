//! The preview: markdown → styled lines for `doc.rs`, following GitHub's rules and spacing
//! in the theme's colours. A few simple HTML tags work; the rest is shown as text and never run.

use std::ops::Range;

use pulldown_cmark::{
    Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd, TextMergeWithOffset,
};

use crate::code;
use crate::diagram;
use crate::doc::{Block, Cell, Ink, Line, Picture, Span, Style, UNDER_HEADING};

const SIZE: f32 = 15.0;
const LINE_HEIGHT: f32 = 24.0;
const LIST_INDENT: f32 = 30.0;
const QUOTE_INDENT: f32 = 20.0;
/// Between the items of a list.
const ITEM_GAP: f32 = 4.0;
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
    /// The next item is its list's first.
    first_item: bool,
    /// Open quotes, and how many there have been.
    quotes: Vec<(usize, f32)>,
    quote_count: usize,
    marker: String,
    gap: f32,
    /// Tables so far, the open one's column alignments and its current row.
    tables: usize,
    aligns: Vec<Alignment>,
    row: Vec<Cell>,
    rows: usize,
    head: bool,
    /// Footnotes by name, in the order they are first mentioned.
    mentioned: Vec<String>,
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
                style: Style { ink, underline: style.underline || self.link.is_some(), ..style },
                link: self.link.clone(),
            });
        }
    }

    /// Text that may have bare web addresses in it.
    fn linked(&mut self, text: &str, style: Style) {
        let mut done = 0;
        if self.link.is_none() && self.image.is_none() {
            for r in web_addresses(text) {
                self.text(&text[done..r.start], style);
                let url = &text[r.clone()];
                let scheme = if url.starts_with("www.") { "http://" } else { "" };
                self.link = Some(format!("{scheme}{url}"));
                self.text(url, style);
                self.link = None;
                done = r.end;
            }
        }
        self.text(&text[done..], style);
    }

    /// Tags that only change how text looks. False for any other tag.
    fn html(&mut self, tag: &str) -> bool {
        let name = tag.trim_matches(['<', '>', '/', ' ']).to_ascii_lowercase();
        let on = !tag.starts_with("</");
        match name.as_str() {
            "br" => self.text("\n", self.style),
            "b" | "strong" => self.style.bold = on,
            "i" | "em" => self.style.italic = on,
            "s" | "del" => self.style.strike = on,
            "u" | "ins" => self.style.underline = on,
            "code" | "kbd" => (self.style.mono, self.style.code) = (on, on),
            _ => return false,
        }
        true
    }

    /// Where text starts inside the open lists and quotes.
    fn left(&self) -> f32 {
        LIST_INDENT * self.lists.len() as f32 + QUOTE_INDENT * self.quotes.len() as f32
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
        line.indent += self.left();
        if line.task.is_some() {
            line.indent -= TASK_SHIFT;
        }
        line.quotes = self.quotes.clone();
        if !line.quotes.is_empty() {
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
pub fn lines(body: &str, diagrams: &str, picture: &mut dyn FnMut(&str) -> Option<(f32, f32)>) -> Vec<Line> {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES;
    let starts: Vec<usize> =
        std::iter::once(0).chain(body.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let mut b = Builder {
        out: Vec::new(),
        line: Line::default(),
        style: Style::default(),
        link: None,
        lists: Vec::new(),
        first_item: false,
        quotes: Vec::new(),
        quote_count: 0,
        marker: String::new(),
        gap: 0.0,
        tables: 0,
        aligns: Vec::new(),
        row: Vec::new(),
        rows: 0,
        head: false,
        mentioned: Vec::new(),
        image: None,
    };
    let mut in_code = false;
    let mut language = String::new();
    // Footnotes, and the text that waits while one is read.
    let mut notes: Vec<(String, Vec<Line>)> = Vec::new();
    let mut outer = Vec::new();

    for (event, range) in TextMergeWithOffset::new(Parser::new_ext(body, opts).into_offset_iter()) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    b.flush();
                    let scale = match level {
                        HeadingLevel::H1 => 2.0,
                        HeadingLevel::H2 => 1.5,
                        HeadingLevel::H3 => 1.25,
                        HeadingLevel::H4 => 1.0,
                        HeadingLevel::H5 => 0.875,
                        HeadingLevel::H6 => 0.85,
                    };
                    b.line.size = SIZE * scale;
                    b.line.line_height = b.line.size * 1.25;
                    b.line.gap_before = 24.0;
                    b.line.base.bold = true;
                    if level <= HeadingLevel::H2 {
                        b.line.block = Block::Heading;
                        b.line.gap_after = b.line.size * UNDER_HEADING + 1.0;
                    }
                    if level == HeadingLevel::H6 {
                        b.line.base.ink = Ink::Muted;
                    }
                }
                Tag::List(first) => {
                    b.flush();
                    b.lists.push(first);
                    b.first_item = true;
                }
                Tag::Item => {
                    b.flush();
                    if !std::mem::take(&mut b.first_item) {
                        b.gap = b.gap.max(ITEM_GAP);
                    }
                    let depth = b.lists.len();
                    b.marker = match b.lists.last_mut() {
                        Some(Some(n)) => {
                            *n += 1;
                            format!("{}.", number(*n - 1, depth))
                        }
                        _ => ["•", "◦"].get(depth - 1).unwrap_or(&"▪").to_string(),
                    };
                }
                Tag::BlockQuote(_) => {
                    b.flush();
                    b.quote_count += 1;
                    b.quotes.push((b.quote_count, b.left()));
                }
                Tag::CodeBlock(kind) => {
                    b.flush();
                    in_code = true;
                    language = match kind {
                        CodeBlockKind::Fenced(info) => info.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                }
                Tag::Strong => b.style.bold = true,
                Tag::Emphasis => b.style.italic = true,
                Tag::Strikethrough => b.style.strike = true,
                Tag::Link { dest_url, .. } => b.link = Some(dest_url.to_string()),
                Tag::Image { dest_url, .. } => b.image = Some((dest_url.to_string(), String::new())),
                Tag::Table(aligns) => {
                    b.flush();
                    b.tables += 1;
                    b.rows = 0;
                    b.aligns = aligns;
                }
                Tag::TableHead => b.head = true,
                Tag::FootnoteDefinition(name) => {
                    b.flush();
                    notes.push((name.to_string(), Vec::new()));
                    outer = std::mem::take(&mut b.out);
                    b.gap = 0.0;
                }
                Tag::Paragraph if b.out.is_empty() && range.start == body.len() - body.trim_start().len() => {
                    // The first line is the note's title, as in the editor.
                    b.line.size = SIZE * 1.4;
                    b.line.line_height = b.line.size * 1.4;
                    b.line.base.bold = true;
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) => {
                    b.flush();
                    b.gap = GAP;
                    b.style = Style::default(); // An HTML tag may have been left open.
                }
                TagEnd::Item => {
                    if !b.marker.is_empty() && b.line.text.is_empty() {
                        b.line.text.push(' '); // An empty item still shows its bullet.
                    }
                    b.flush();
                    b.style = Style::default();
                }
                TagEnd::FootnoteDefinition => {
                    b.flush();
                    let lines = std::mem::replace(&mut b.out, std::mem::take(&mut outer));
                    if let Some(note) = notes.last_mut() {
                        note.1 = lines;
                    }
                }
                TagEnd::List(_) => {
                    b.flush();
                    b.lists.pop();
                    b.first_item = false;
                    if b.lists.is_empty() {
                        b.gap = GAP;
                    }
                }
                TagEnd::BlockQuote(_) => {
                    b.flush();
                    b.quotes.pop();
                    b.gap = GAP;
                }
                TagEnd::CodeBlock => {
                    in_code = false;
                    let text = b.line.text.trim_end_matches('\n').to_string();
                    if code::language(&language) == "mermaid" {
                        // The code stays until the drawing is there, or if it can't be drawn.
                        let url = diagram::address(diagrams, &text);
                        if let Some((w, h)) = picture(&url) {
                            b.line.text.clear();
                            b.line.picture = Some(Picture { url, w, h });
                            b.flush();
                            b.gap = GAP;
                            continue;
                        }
                    }
                    b.line.text = text;
                    b.line.spans = code::colours(&language, &b.line.text)
                        .into_iter()
                        .map(|(range, ink)| Span {
                            range,
                            style: Style { ink, mono: true, ..Default::default() },
                            link: None,
                        })
                        .collect();
                    b.line.base.mono = true;
                    (b.line.size, b.line.line_height) = (SIZE * 0.92, 22.0);
                    b.line.block = Block::Code;
                    b.line.indent = 14.0;
                    b.line.gap_before = GAP + b.line.pad();
                    b.line.gap_after = b.line.pad();
                    b.flush();
                    b.gap = GAP;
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
                    b.style = Style::default();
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
                    if !std::mem::take(&mut b.head) {
                        b.rows += 1;
                    }
                    b.line.shaded = b.rows > 0 && b.rows.is_multiple_of(2);
                    b.line.cells = std::mem::take(&mut b.row);
                    b.line.table = b.tables;
                    b.flush();
                    b.gap = 0.0;
                }
                TagEnd::Table => b.gap = GAP,
                _ => {}
            },
            Event::Text(t) if in_code => b.text(&t, Style::default()),
            Event::Text(mut t) => {
                while t.contains("  ") {
                    t = t.replace("  ", " ").into(); // As in HTML.
                }
                b.linked(&t, b.style);
            }
            Event::FootnoteReference(name) => {
                let known = b.mentioned.iter().position(|n| **n == *name);
                let n = known.unwrap_or(b.mentioned.len()) + 1;
                if known.is_none() {
                    b.mentioned.push(name.to_string());
                }
                b.text(&superscript(n), Style { ink: Ink::Accent, ..b.style });
            }
            Event::InlineHtml(t) if b.html(&t) => {}
            Event::Html(t) | Event::InlineHtml(t) if t.trim_start().starts_with("<!--") => {}
            Event::Code(t) => b.text(&t, Style { mono: true, code: true, ..b.style }),
            Event::Html(t) | Event::InlineHtml(t) => {
                b.text(t.trim_end(), Style { ink: Ink::Muted, mono: true, ..b.style })
            }
            Event::SoftBreak => b.text(" ", b.style),
            Event::HardBreak => b.text("\n", b.style),
            Event::Rule => {
                b.flush();
                b.line.block = Block::Rule;
                (b.line.size, b.line.line_height, b.line.gap_before) = (SIZE, 4.0, 24.0);
                b.flush();
                b.gap = 24.0;
            }
            Event::TaskListMarker(done) => {
                b.marker.clear();
                b.line.task = Some((b.line.text.len(), done));
                b.line.source_line = starts.partition_point(|&s| s <= range.start) - 1;
            }
            _ => {}
        }
    }
    b.flush();
    footnotes(&mut b, notes);
    b.out
}

/// Adds the mentioned footnotes at the end, small and numbered, under a thin line.
fn footnotes(b: &mut Builder, mut notes: Vec<(String, Vec<Line>)>) {
    let mut first = true;
    for (i, name) in b.mentioned.iter().enumerate() {
        let Some(note) = notes.iter_mut().find(|n| n.0 == *name) else { continue };
        for (n, mut line) in std::mem::take(&mut note.1).into_iter().enumerate() {
            if std::mem::take(&mut first) {
                b.out.push(Line {
                    block: Block::Rule,
                    size: SIZE,
                    line_height: 1.0,
                    gap_before: 24.0,
                    gap_after: GAP,
                    ..Default::default()
                });
            }
            line.indent += LIST_INDENT;
            line.quotes.iter_mut().for_each(|q| q.1 += LIST_INDENT);
            if line.size == SIZE {
                (line.size, line.line_height) = (SIZE * 0.85, 20.0);
            }
            if n == 0 {
                line.marker = format!("{}.", i + 1);
                line.gap_before = ITEM_GAP;
            }
            b.out.push(line);
        }
    }
}

/// List numbers by depth, as browsers do it: 1. then i. then a.
fn number(n: u64, depth: usize) -> String {
    match depth {
        2 if (1..4000).contains(&n) => {
            let steps = [
                (1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"),
                (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i"),
            ];
            let (mut n, mut out) = (n, String::new());
            for (value, letters) in steps {
                while n >= value {
                    out += letters;
                    n -= value;
                }
            }
            out
        }
        3.. if (1..=26).contains(&n) => char::from(b'a' + n as u8 - 1).to_string(),
        _ => n.to_string(),
    }
}

fn superscript(n: usize) -> String {
    let digits = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    n.to_string().bytes().map(|d| digits[usize::from(d - b'0')]).collect()
}

/// Bare addresses in plain text, by GitHub's rules: `https://…`, `http://…` and `www.…` at
/// the start of a word, without the punctuation that ends the sentence.
fn web_addresses(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let start = ["https://", "http://", "www."].iter().filter_map(|s| rest.find(s)).min();
        let Some(start) = start.map(|s| s + at) else { break };
        let rest = &text[start..];
        let mut url = &rest[..rest.find(|c: char| c.is_whitespace() || c == '<').unwrap_or(rest.len())];
        loop {
            let unopened = url.ends_with(')') && url.matches(')').count() > url.matches('(').count();
            if !unopened && !url.ends_with(['?', '!', '.', ',', ':', '*', '_', '~', '\'', '"', ';']) {
                break;
            }
            url = &url[..url.len() - 1];
        }
        let word_start = text[..start].chars().last().is_none_or(|c| c.is_whitespace() || "*_~(".contains(c));
        let host = url.split_once("//").map_or(url, |(_, h)| h);
        if word_start && host.trim_start_matches("www.").contains('.') {
            out.push(start..start + url.len());
        }
        at = start + url.len().max(1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_only(body: &str) -> Vec<Line> {
        lines(body, "macos-light", &mut |_| None)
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
        let l = lines(body, "macos-light", &mut |url| url.ends_with("c.png").then_some((40.0, 30.0)));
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
        assert_eq!((shown[3].0, l[3].marker.as_str()), ("deep", "◦"));
        assert!(l[4].base.bold && l[5].block == Block::Code);
        assert_eq!(l[5].text, "a\n b");
    }

    #[test]
    fn lists_number_and_space_like_github() {
        let l = lines_only("T\n\n9. a\n1. b\n   1. c\n      1. d\n2. e\n\nend\n\n- x\n\n- y\n-\n");
        let shown: Vec<_> = l[1..].iter().map(|l| (l.marker.as_str(), l.text.as_str(), l.gap_before)).collect();
        assert_eq!(shown[..5], [
            ("9.", "a", 15.0), ("10.", "b", 4.0), ("i.", "c", 0.0), ("a.", "d", 0.0), ("11.", "e", 4.0),
        ]);
        assert_eq!(shown[5..], [("", "end", 15.0), ("•", "x", 15.0), ("•", "y", 15.0), ("•", " ", 15.0)]);
        assert_eq!([number(4, 2), number(1994, 2), number(27, 3)], ["iv", "mcmxciv", "27"]);
    }

    #[test]
    fn nested_quotes_keep_the_outer_bar() {
        let l = lines_only("T\n\n> a\n>> b\n\n- x\n  > c");
        assert_eq!(l[1].quotes, [(1, 0.0)]);
        assert_eq!(l[2].quotes, [(1, 0.0), (2, 20.0)]);
        assert_eq!(l[4].quotes, [(3, 30.0)]);
    }

    #[test]
    fn bare_addresses_become_links() {
        let found = |t| web_addresses(t).into_iter().map(|r| &t[r]).collect::<Vec<_>>();
        assert_eq!(found("see https://a.b/c_d(e). (www.x.org) or xhttps://no.pe"), ["https://a.b/c_d(e)", "www.x.org"]);
        assert!(found("https:// www. http://localhost é").is_empty());
        let l = lines_only("T\n\nat www.x.org/a_b_c and `https://co.de`");
        let links: Vec<_> = l[1].spans.iter().filter_map(|s| s.link.as_deref()).collect();
        assert_eq!(links, ["http://www.x.org/a_b_c"]);
    }

    #[test]
    fn footnotes_go_to_the_end_in_order() {
        let l = lines_only("T\n\nx[^b] y[^a] z[^b] [^no]\n\n[^a]: first\n\n    more\n\n[^b]: second\n\n[^c]: unused\n\nend");
        assert_eq!(l[1].text, "x¹ y² z¹ [^no]");
        let shown: Vec<_> = l[2..].iter().map(|l| (l.marker.as_str(), l.text.as_str())).collect();
        assert_eq!(shown, [("", "end"), ("", ""), ("1.", "second"), ("2.", "first"), ("", "more")]);
    }

    #[test]
    fn simple_html_tags_style_text() {
        let l = lines_only("T\n\na<br>b <b>c</b> <!-- no --><kbd>Ctrl</kbd> <b>open\n\nnext  one");
        assert_eq!(l[1].text, "a\nb c Ctrl open");
        assert!(l[1].spans.iter().any(|s| s.style.code) && l[2].spans.is_empty());
        assert_eq!(l[2].text, "next one");
    }

    #[test]
    fn links_keep_their_address() {
        let l = lines_only("see [site](https://example.com) and <script>x</script>");
        assert_eq!(l[0].spans.iter().find_map(|s| s.link.as_deref()), Some("https://example.com"));
        assert!(l[0].text.contains("<script>"));
    }
}
