//! "Share as PDF": the preview on A4 pages, black on white whatever the theme, like the
//! Tauri app's print sheet. Text stays selectable and links stay clickable.

use std::collections::HashMap;

use krilla::action::{Action, LinkAction};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::geom::{Path, PathBuilder, Point, Rect as Area, Size, Transform};
use krilla::metadata::Metadata;
use krilla::page::PageSettings;
use krilla::paint::{Fill, Stroke};
use krilla::surface::Surface;
use krilla::text::{Font, GlyphId, KrillaGlyph, Tag};
use parley::Layout;

use crate::doc::{each_run, Block, Decor, Doc, Fonts, Ink, Line, Rect, Style, BOX};
use crate::error::{AppError, AppResult};

const PAGE: (f32, f32) = (595.28, 841.89);
const MARGIN: f32 = 45.35; // 16 mm
/// Points per layout pixel: our 15 px text prints at 11 pt.
const SCALE: f32 = 11.0 / 15.0;
/// The room for text on a page, in layout pixels.
pub const WIDTH: f32 = (PAGE.0 - 2.0 * MARGIN) / SCALE;
pub const HEIGHT: f32 = (PAGE.1 - 2.0 * MARGIN) / SCALE;
const FONTS: &[&str] = &["Segoe UI", "SF Pro Text", "Helvetica Neue", "Roboto", "Noto Sans", "sans-serif"];

const TEXT: u32 = 0x111111;
const MUTED: u32 = 0x777777;
const LINK: u32 = 0x1a4fb5;
const LINE: u32 = 0xbbbbbb;
const TINT: u32 = 0xf1f1f1;
const SHADE: u32 = 0xf7f7f7;

/// Pixels of a loaded picture: RGBA, width, height.
pub type Pixels = (Vec<u8>, u32, u32);

pub fn make(
    fonts: &mut Fonts,
    title: &str,
    lines: Vec<Line>,
    pixels: impl Fn(&str) -> Option<Pixels>,
) -> AppResult<Vec<u8>> {
    let paper = fonts.pick(FONTS);
    let screen = std::mem::replace(&mut fonts.ui, paper);
    let mut doc = Doc::default();
    doc.set(fonts, lines, WIDTH);
    let bytes = draw(&doc, title, pixels);
    fonts.ui = screen;
    bytes
}

fn draw(
    doc: &Doc,
    title: &str,
    pixels: impl Fn(&str) -> Option<Pixels>,
) -> AppResult<Vec<u8>> {
    let failed = || AppError::Other("The PDF could not be made".into());
    let mut pdf = krilla::Document::new();
    pdf.set_metadata(Metadata::new().title(title.to_string()));
    let mut faces = Faces::default();
    let mut images = HashMap::new();
    let tops = page_tops(doc);

    for (n, &top) in tops.iter().enumerate() {
        let end = tops.get(n + 1).copied().unwrap_or(f32::INFINITY);
        let on_page = |y: f32| y >= top - 0.01 && y < end - 0.01;
        let mut links = Vec::new();
        let mut page = pdf.start_page_with(PageSettings::from_wh(PAGE.0, PAGE.1).ok_or_else(failed)?);
        let mut s = page.surface();
        // From here on, everything is in layout pixels with the page's first row at 0.
        s.push_transform(&Transform::from_row(SCALE, 0.0, 0.0, SCALE, MARGIN, MARGIN));
        s.push_transform(&Transform::from_translate(0.0, -top));

        for i in doc.visible(top, end.min(top + HEIGHT)) {
            let p = &doc.paras[i];
            let mut decor = Vec::new();
            doc.decor(i, &mut decor);
            for (r, kind) in decor {
                // A long code block goes on over several pages.
                let (y0, y1) = (r.y.max(top), (r.y + r.h).min(end).min(top + HEIGHT + 12.0));
                let r = Rect { y: y0, h: y1 - y0, ..r };
                let color = match kind {
                    Decor::Line => LINE,
                    Decor::Shade => SHADE,
                    Decor::Code | Decor::CodeBlock => TINT,
                };
                if r.h > 0.0 && (kind != Decor::Code || on_page(r.y)) {
                    fill(&mut s, rect_path(r), color);
                }
            }
            if let (Some(pic), true) = (&p.line.picture, on_page(p.y)) {
                let image = images.entry(pic.url.clone()).or_insert_with(|| {
                    pixels(&pic.url).map(|(rgba, w, h)| krilla::image::Image::from_rgba8(rgba, w, h))
                });
                if let (Some(image), Some(size)) = (image.clone(), Size::from_wh(pic.w, pic.h)) {
                    s.push_transform(&Transform::from_translate(p.line.indent, p.y));
                    s.draw_image(image, size);
                    s.pop();
                }
            }
            if let (Some(b), Some((_, done))) = (doc.box_rect(i), p.line.task) {
                if on_page(p.y) {
                    checkbox(&mut s, b, done);
                }
            }
            for (line, layout, left, y) in p.parts() {
                text(&mut s, &mut faces, line, layout, left, y, &on_page, &mut links);
            }
        }
        s.pop();
        s.pop();
        s.finish();
        for (r, url) in links {
            let at = |v: f32| MARGIN + v * SCALE;
            let (x, y) = (at(r.x), at(r.y - top));
            if let Some(area) = Area::from_xywh(x, y, r.w * SCALE, r.h * SCALE) {
                let target = Target::Action(Action::Link(LinkAction::new(url)));
                page.add_annotation(Annotation::new_link(LinkAnnotation::new(area, target), None));
            }
        }
        page.finish();
    }
    pdf.finish().map_err(|_| failed())
}

/// Where each page starts. Rows, table rows and pictures are never cut in half, short code
/// blocks stay whole, and a heading moves along with what is under it.
fn page_tops(doc: &Doc) -> Vec<f32> {
    let mut tops = vec![0.0];
    let mut place = |from: f32, to: f32| {
        let top = tops.last().copied().unwrap_or(0.0);
        if to > top + HEIGHT && from > top {
            tops.push(from);
        }
    };
    // The top of the headings right above, if any.
    let mut above = None;
    for p in &doc.paras {
        let headings = above.take();
        let whole = !p.cells.is_empty() || p.line.picture.is_some();
        if whole || (p.line.block == Block::Code && p.height < HEIGHT * 0.6) {
            let pad = p.line.pad();
            let (from, to) = (p.y - pad, p.y + p.height + pad);
            place(headings.filter(|top| to - top <= HEIGHT).unwrap_or(from), to);
            continue;
        }
        let heading = if p.line.base.bold { 60.0 } else { 0.0 };
        if p.line.base.bold {
            above = headings.or(Some(p.y));
        }
        for row in p.layout.lines() {
            let m = row.metrics();
            place(p.y + m.block_min_coord, p.y + m.block_max_coord + heading);
        }
    }
    tops
}

/// Fonts already handed to the PDF, by file, face and weight.
#[derive(Default)]
struct Faces(HashMap<(u64, u32, Vec<u32>), Option<Font>>);

impl Faces {
    fn get(&mut self, run: &parley::layout::Run<'_, Style>) -> Option<Font> {
        let font = run.font();
        let axes: Vec<(Tag, f32)> = run
            .synthesis()
            .variation_settings()
            .iter()
            .map(|(tag, v)| (Tag::new(&tag.to_be_bytes()), *v))
            .collect();
        let key = (font.data.id(), font.index, axes.iter().map(|a| a.1.to_bits()).collect());
        self.0
            .entry(key)
            .or_insert_with(|| {
                let data = font.data.data().to_vec();
                if axes.is_empty() {
                    Font::new(data.into(), font.index)
                } else {
                    Font::new_variable(data.into(), font.index, &axes)
                }
            })
            .clone()
    }
}

#[allow(clippy::too_many_arguments)]
fn text(
    s: &mut Surface<'_>,
    faces: &mut Faces,
    line: &Line,
    layout: &Layout<Style>,
    left: f32,
    top: f32,
    on_page: &impl Fn(f32) -> bool,
    links: &mut Vec<(Rect, String)>,
) {
    each_run(layout, |r| {
        if !on_page(top + r.top) {
            return;
        }
        let Some(font) = faces.get(&r.run) else { return };
        let size = r.run.font_size();
        let mut glyphs: Vec<KrillaGlyph> = Vec::new();
        for c in &r.clusters {
            if c.is_ligature_continuation() {
                if let Some(g) = glyphs.last_mut() {
                    g.text_range.end = c.text_range().end;
                }
            }
            for g in c.glyphs() {
                let id = GlyphId::new(g.id);
                let (adv, x, y) = (g.advance / size, g.x / size, g.y / size);
                glyphs.push(KrillaGlyph::new(id, adv, x, y, 0.0, c.text_range(), None));
            }
        }
        let color = match r.style.ink {
            Ink::Text => TEXT,
            Ink::Muted => MUTED,
            Ink::Accent => LINK,
            Ink::Keyword => 0xb31d28,
            Ink::Str => 0x0a3069,
            Ink::Number => 0x0550ae,
            Ink::Name => 0x6f42c1,
        };
        let (x, y) = (left + r.x, top + r.baseline);
        s.set_stroke(None);
        s.set_fill(Some(ink(color)));
        s.draw_glyphs(Point::from_xy(x, y), &glyphs, font, &line.text, size, false);
        if r.style.strike {
            fill(s, rect_path(Rect { x, y: y - size * 0.3, w: r.w, h: 1.0 }), color);
        }
        if r.style.underline {
            fill(s, rect_path(Rect { x, y: y + size * 0.12, w: r.w, h: 0.8 }), color);
        }
        let link = line.spans.iter().find(|sp| sp.link.is_some() && sp.range.contains(&r.range.start));
        if let Some(url) = link.and_then(|sp| sp.link.clone()) {
            links.push((Rect { x, y: top + r.top, w: r.w, h: r.height }, url));
        }
    });
}

fn ink(rgb: u32) -> Fill {
    let [_, r, g, b] = rgb.to_be_bytes();
    Fill { paint: rgb::Color::new(r, g, b).into(), ..Default::default() }
}

fn rect_path(r: Rect) -> Option<Path> {
    let mut b = PathBuilder::new();
    b.push_rect(Area::from_xywh(r.x, r.y, r.w, r.h)?);
    b.finish()
}

fn fill(s: &mut Surface<'_>, path: Option<Path>, color: u32) {
    if let Some(path) = path {
        s.set_stroke(None);
        s.set_fill(Some(ink(color)));
        s.draw_path(&path);
    }
}

fn checkbox(s: &mut Surface<'_>, b: Rect, done: bool) {
    let inner = Rect { x: b.x + 1.0, y: b.y + 1.0, w: BOX - 2.0, h: BOX - 2.0 };
    let line = |width| Stroke { paint: ink(0x555555).paint, width, ..Default::default() };
    s.set_fill(None);
    s.set_stroke(Some(line(1.2)));
    if let Some(p) = rect_path(inner) {
        s.draw_path(&p);
    }
    if done {
        let mut t = PathBuilder::new();
        t.move_to(b.x + 4.0, b.y + 8.5);
        t.line_to(b.x + 7.0, b.y + 11.5);
        t.line_to(b.x + 12.5, b.y + 5.0);
        s.set_stroke(Some(line(1.8)));
        if let Some(p) = t.finish() {
            s.draw_path(&p);
        }
    }
    s.set_stroke(None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview;

    #[test]
    fn long_notes_break_between_rows() {
        let mut fonts = Fonts::for_tests();
        let body = format!(
            "Title\n\n{}\n\n| a | b |\n|---|---|\n{}\n```\n{}\n```\n- [x] done\n- ~~no~~ [l](https://example.com)",
            "A line of text that wraps. ".repeat(400),
            "| 1 | 2 |\n".repeat(60),
            "code\n".repeat(120),
        );
        let lines = preview::lines(&body, "macos-light", &mut |_| None);
        let mut doc = Doc::default();
        doc.set(&mut fonts, lines.clone(), WIDTH);
        let tops = page_tops(&doc);
        assert!(tops.len() > 3);
        assert!(tops.windows(2).all(|t| t[1] > t[0] && t[1] - t[0] <= HEIGHT + 1.0));

        let pdf = make(&mut fonts, "Title", lines, |_| None).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
    }

    #[test]
    fn a_heading_stays_with_the_picture_under_it() {
        let mut fonts = Fonts::for_tests();
        let body = "Title\n\n## One\n\n```mermaid\na\n```\n\n## Two\n\n```mermaid\nb\n```\n";
        let mut doc = Doc::default();
        let size = HEIGHT * 0.8;
        doc.set(&mut fonts, preview::lines(body, "macos-light", &mut |_| Some((100.0, size))), WIDTH);
        let two = doc.paras.iter().find(|p| p.line.text == "Two").unwrap().y;
        assert_eq!(page_tops(&doc), [0.0, two]);
    }

    /// Writes a PDF of a markdown file to look at:
    /// `FERRITE_PDF_IN=note.md FERRITE_PDF_OUT=note.pdf cargo test pdf -- --ignored`
    #[test]
    #[ignore]
    fn sample() {
        let body = std::fs::read_to_string(std::env::var("FERRITE_PDF_IN").unwrap()).unwrap();
        let mut fonts = Fonts::for_tests();
        fonts.mono = fonts.pick(crate::themes::MONO);
        let mut size = |_: &str| Some((120.0, 80.0));
        let lines = preview::lines(&body, "macos-light", &mut size);
        let pixels = |_: &str| Some(([200, 60, 40, 255].repeat(120 * 80), 120, 80));
        let pdf = make(&mut fonts, "Sample", lines, pixels).unwrap();
        std::fs::write(std::env::var("FERRITE_PDF_OUT").unwrap(), pdf).unwrap();
    }
}
