//! Mermaid diagrams for the preview. `mermaid-svg` turns the text into an SVG, in a second
//! copy of this program: a diagram that makes the library hang or crash then only ends that
//! copy, and is shown as code instead.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use mermaid_svg::Theme;
use slint::Color;

use crate::themes;

/// The first argument that makes this program draw a diagram and end.
pub const ARGUMENT: &str = "--draw-diagram";
/// The colours for a PDF.
pub const PAPER: &str = "macos-light";

const TIME_LIMIT: Duration = Duration::from_secs(3);
const MAX_SOURCE: usize = 50_000;
const SCHEME: &str = "mermaid-";

/// Diagrams travel as if they were pictures from the web; this is their address. `style` is
/// a theme and its mode, such as "eink-dark".
pub fn address(style: &str, source: &str) -> String {
    format!("{SCHEME}{style}:{source}")
}

/// The style and the source of an `address`.
pub fn parts(address: &str) -> Option<(&str, &str)> {
    address.strip_prefix(SCHEME)?.split_once(':')
}

/// Draws `source` in another process. `None` if it isn't a diagram we know, or takes too long.
pub fn svg(style: &str, source: &str) -> Option<Vec<u8>> {
    if source.len() > MAX_SOURCE {
        return None;
    }
    let mut command = Command::new(std::env::current_exe().ok()?);
    command.args([ARGUMENT, style]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let sent = child.stdin.take().map(|mut pipe| pipe.write_all(source.as_bytes()));
    let done = child.wait_with_output().ok()?; // It ends itself, at the latest after `TIME_LIMIT`.
    (matches!(sent, Some(Ok(()))) && done.status.success()).then_some(done.stdout)
}

/// The other process: the source comes in through stdin, and the SVG goes out through stdout.
pub fn draw_and_end(style: &str) -> ! {
    // Also ends it when the app itself is gone by then.
    std::thread::spawn(|| {
        std::thread::sleep(TIME_LIMIT);
        std::process::exit(2);
    });
    let mut source = String::new();
    let drawn = std::io::stdin().read_to_string(&mut source).ok().and_then(|_| render(style, &source));
    let sent = drawn.is_some_and(|svg| std::io::stdout().write_all(svg.as_bytes()).is_ok());
    std::process::exit(if sent { 0 } else { 1 });
}

fn render(style: &str, source: &str) -> Option<String> {
    mermaid_svg::render_with(source, &theme(style)).ok()
}

/// The app's own colours, so a diagram looks like a part of the note.
fn theme(style: &str) -> Theme {
    let (name, mode) = style.split_once('-').unwrap_or((style, "light"));
    let (dark, eink) = (mode == "dark", name == "eink");
    let p = themes::look(name, dark).palette;
    let css = |c: Color| format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue());
    // `share` of `c`, on the note's background.
    let tint = |c: Color, share: f32| css(c.mix(&p.bg, share));
    let many = |colours: Vec<String>| colours.into_iter().map(Into::into).collect::<Vec<_>>().into();

    let hues = [p.accent, p.ok, p.warn, Color::from_rgb_u8(0xa2, 0x4b, 0xd8), p.danger, Color::from_rgb_u8(0x0a, 0xa5, 0xb5)];
    // Areas have text on them, so they stay pale (or dark, in dark mode). E-ink gets greys.
    let areas: Vec<_> = if eink {
        [0.10, 0.28, 0.18, 0.36, 0.14, 0.23].map(|share| tint(p.text, share)).into()
    } else {
        hues.map(|c| tint(c, if dark { 0.45 } else { 0.3 })).into()
    };
    let lines: Vec<_> = if eink {
        [1.0, 0.5, 0.75, 0.38, 0.62, 0.88].map(|share| tint(p.text, share)).into()
    } else {
        hues.map(css).into()
    };
    let (fill, stroke) = if eink { (css(p.surface), css(p.muted)) } else { (tint(p.accent, 0.1), tint(p.accent, 0.7)) };
    let (text, muted, bg, line) = (css(p.text), css(p.muted), css(p.bg), css(p.muted));
    Theme {
        fg: text.into(),
        fg_muted: muted.into(),
        bg: bg.clone().into(),
        actor_fill: fill.clone().into(),
        actor_stroke: stroke.clone().into(),
        lifeline: css(p.border).into(),
        arrow_stroke: line.clone().into(),
        note_fill: tint(p.mark, 0.6).into(),
        note_stroke: tint(p.warn, 0.6).into(),
        activation_fill: css(p.surface_2).into(),
        activation_stroke: stroke.clone().into(),
        frame_label_fill: css(p.surface_2).into(),
        flow_node_fill: fill.into(),
        flow_node_stroke: stroke.into(),
        flow_edge_stroke: line.into(),
        flow_label_bg: bg.clone().into(),
        flow_cluster_fill: tint(p.surface, 0.6).into(),
        flow_cluster_stroke: css(p.border).into(),
        cscale_palette: many(areas.clone()),
        pie_palette: many(areas),
        git_palette: many(lines.clone()),
        xychart_palette: many(lines),
        pie_stroke: Some(bg.into()),
        font_family: if eink { "Bahnschrift, Segoe UI, sans-serif" } else { "Segoe UI, sans-serif" }.into(),
        ..if dark { Theme::dark() } else { Theme::default_theme() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_keep_the_source_as_it_is() {
        let source = "graph TD\n  A[\"mermaid-x: é\"] --> B";
        assert_eq!(parts(&address("eink-dark", source)), Some(("eink-dark", source)));
        assert_eq!(parts("https://example.com/mermaid-a:b.png"), None);
    }

    #[test]
    fn draws_in_the_themes_colours() {
        let dark = render("macos-dark", "graph TD\n A[Start] --> B{Ok?}").unwrap();
        assert!(dark.contains("Start") && dark.contains("#f2f2f7"), "{dark}");
        assert!(render("eink-light", "pie\n \"A\" : 1\n \"B\" : 2").is_some());
        assert!(render("macos-light", "graph TD\n A[Start --> B{").is_none());
        assert!(render("macos-light", "not a diagram").is_none());
    }
}
