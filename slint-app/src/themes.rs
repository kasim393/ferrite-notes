//! The looks, with the same values as the Tauri app's `themes.css`.

use slint::Color;

use crate::{LookTile, Palette};

pub struct Look {
    pub palette: Palette,
    pub code: Code,
    pub fonts: &'static [&'static str],
}

fn code(keyword: u32, string: u32, number: u32, name: u32) -> Code {
    [hex(keyword), hex(string), hex(number), hex(name)]
}
fn hex(v: u32) -> Color {
    Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
fn tint(v: u32, alpha: f32) -> Color {
    hex(v).with_alpha(alpha)
}

const CLEAR: Color = Color::from_argb_u8(0, 0, 0, 0);
const SEGOE: &[&str] = &["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI", "SF Pro Text", "Roboto", "sans-serif"];
const DIN: &[&str] = &["Bahnschrift", "DIN Alternate", "Roboto Condensed", "Arial Narrow", "Roboto", "sans-serif"];
pub const MONO: &[&str] = &["Cascadia Mono", "SF Mono", "Menlo", "Consolas", "Roboto Mono", "Droid Sans Mono", "monospace"];

/// The look to use for a saved one: another version may have had more of them.
pub fn known(look: &str) -> &'static str {
    if look == "eink" { "eink" } else { "macos" }
}

/// Colours for code: keywords, strings, numbers and names.
pub type Code = [Color; 4];

pub fn look(name: &str, dark: bool) -> Look {
    match (name, dark) {
        // Muted, to stay close to paper.
        ("eink", false) => Look {
            fonts: DIN,
            code: code(0x7d2424, 0x3a5220, 0x634b0c, 0x2c4668),
            palette: Palette {
                bg: hex(0xf0efeb),
                surface: hex(0xe7e6e1),
                surface_2: hex(0xdad9d3),
                selected: CLEAR,
                selected_text: hex(0x000000),
                selected_muted: hex(0x55544f),
                selected_border: hex(0x1a1a1a),
                border: hex(0xc9c8c1),
                text: hex(0x1a1a1a),
                muted: hex(0x55544f),
                mark: hex(0xcfcdc4),
                danger: hex(0x8a1c1c),
                ok: hex(0x1a1a1a),
                warn: hex(0x5a4a12),
                scroll: tint(0x000000, 0.3),
                check_border: hex(0x1a1a1a),
                ..paper_shape(accented(0x1a1a1a, 0xf0efeb, light()))
            },
        },
        ("eink", true) => Look {
            fonts: DIN,
            code: code(0xd99a90, 0xa9bf95, 0xc9b36a, 0xa9b8cc),
            palette: Palette {
                bg: hex(0x121212),
                surface: hex(0x181818),
                surface_2: hex(0x262626),
                selected: CLEAR,
                selected_text: hex(0xe4e2db),
                selected_muted: hex(0x8a8882),
                selected_border: hex(0x8a8882),
                border: hex(0x2c2c2c),
                text: hex(0xc9c7c0),
                muted: hex(0x8a8882),
                mark: hex(0x3a3934),
                danger: hex(0xd27a6e),
                ok: hex(0xc9c7c0),
                warn: hex(0xc9b36a),
                scroll: tint(0xffffff, 0.18),
                check_border: hex(0x8a8882),
                ..paper_shape(accented(0xd8d6cf, 0x121212, light()))
            },
        },
        // GitHub's colours, a little darker for our darker background.
        (_, false) => Look {
            fonts: SEGOE,
            code: code(0xb31d28, 0x0a3069, 0x0550ae, 0x6f42c1),
            palette: finish(light()),
        },
        (_, true) => Look {
            fonts: SEGOE,
            code: code(0xff8f87, 0xa5d6ff, 0x79c0ff, 0xd2a8ff),
            palette: finish(Palette {
                bg: hex(0x1e1e20),
                surface: hex(0x29292c),
                surface_2: hex(0x3a3a3e),
                selected: hex(0x0a5fd8),
                border: hex(0x38383c),
                text: hex(0xf2f2f7),
                muted: hex(0x98989f),
                mark: hex(0x6b5a1a),
                danger: hex(0xff5a52),
                ok: hex(0x32d74b),
                warn: hex(0xffb340),
                scroll: tint(0xffffff, 0.2),
                check_border: hex(0x6c6c72),
                ..accented(0x0a84ff, 0xffffff, light())
            }),
        },
    }
    .finished()
}

impl Look {
    /// The title bar follows the other colours unless a look says otherwise.
    fn finished(mut self) -> Self {
        let p = &mut self.palette;
        if p.bar_bg == CLEAR {
            (p.bar_bg, p.bar_text) = (p.surface, p.text);
        }
        self
    }
}

/// macOS: a muted title with a line under it.
fn finish(p: Palette) -> Palette {
    Palette { bar_bg: p.surface, bar_text: p.muted, bar_border: p.border, ..p }
}

fn accented(accent: u32, on_accent: u32, p: Palette) -> Palette {
    Palette {
        accent: hex(accent),
        on_accent: hex(on_accent),
        selection: tint(accent, 0.28),
        check_bg: hex(accent),
        check_tick: hex(on_accent),
        ..p
    }
}

fn paper_shape(p: Palette) -> Palette {
    let bar_border = p.border;
    Palette { radius: 4.0, radius_sm: 3.0, radius_lg: 6.0, check_radius: 2.0, bar_border, ..p }
}

/// macOS light, the base every look starts from (the CSS `:root`).
fn light() -> Palette {
    Palette {
        bg: hex(0xffffff),
        surface: hex(0xf2f2f4),
        surface_2: hex(0xe5e5ea),
        selected: hex(0x0a64ff),
        selected_text: hex(0xffffff),
        selected_muted: tint(0xffffff, 0.8),
        selected_border: CLEAR,
        border: hex(0xdcdce0),
        text: hex(0x1d1d1f),
        muted: hex(0x6e6e73),
        accent: hex(0x0a64ff),
        on_accent: hex(0xffffff),
        mark: hex(0xffe07a),
        danger: hex(0xe0352b),
        ok: hex(0x28a745),
        warn: hex(0xd98e04),
        selection: tint(0x0a64ff, 0.28),
        scroll: tint(0x000000, 0.2),
        check_border: hex(0xb4b4bb),
        check_bg: hex(0x0a64ff),
        check_tick: hex(0xffffff),
        bar_bg: CLEAR,
        bar_text: CLEAR,
        bar_border: CLEAR,
        radius: 8.0,
        radius_sm: 6.0,
        radius_lg: 12.0,
        check_radius: 4.0,
    }
}

pub fn tiles() -> Vec<LookTile> {
    [
        ("macos", "macOS", 0xffffff, 0xf2f2f4, 0x0a64ff, 0x1d1d1f),
        ("eink", "E-ink", 0xf0efeb, 0xe7e6e1, 0x1a1a1a, 0x1a1a1a),
    ]
    .into_iter()
    .map(|(value, label, bg, side, accent, text)| LookTile {
        value: value.into(),
        label: label.into(),
        bg: hex(bg),
        side: hex(side),
        accent: hex(accent),
        text: hex(text),
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(c: Color) -> f32 {
        let part = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(c.red()) + 0.7152 * part(c.green()) + 0.0722 * part(c.blue())
    }

    #[test]
    fn code_is_easy_to_read_in_every_theme() {
        for tile in tiles() {
            for dark in [false, true] {
                let look = look(&tile.value, dark);
                assert_eq!(known(&tile.value), tile.value.as_str());
                for c in look.code {
                    let (a, b) = (light(c), light(look.palette.surface_2));
                    let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(contrast >= 4.5, "{} dark={dark} {c:?} {contrast}", tile.value);
                }
            }
        }
    }
}
