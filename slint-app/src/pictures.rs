//! Web images for the preview. Like the Tauri app: `https:` only, and opening a note with
//! one downloads it, so that site sees your IP address. Diagrams come through here too, but
//! those are drawn on this computer.

use std::cell::RefCell;
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use resvg::usvg::fontdb;
use slint::{Rgba8Pixel, SharedPixelBuffer};

use crate::diagram;

const MAX_BYTES: usize = 20 * 1024 * 1024;
const MAX_SIDE: u32 = 12_000;
/// Wider than any note pane; anything bigger only costs memory.
const KEEP_WIDTH: u32 = 1600;

pub enum Picture {
    Loading,
    Failed,
    Ready(Loaded),
}

pub struct Pixels {
    pub buffer: SharedPixelBuffer<Rgba8Pixel>,
    /// Pixels per unit of the picture's own size: drawings are made at double size, to be
    /// sharp on any screen.
    pub scale: f32,
}

pub struct Loaded {
    pub full: slint::Image,
    /// The size the picture says it has.
    pub size: (f32, f32),
    /// The same picture at the size it is shown at.
    shown: RefCell<slint::Image>,
}

impl Loaded {
    pub fn new(pixels: Pixels) -> Self {
        let Pixels { buffer, scale } = pixels;
        let size = (buffer.width().max(1) as f32 / scale, buffer.height().max(1) as f32 / scale);
        let full = slint::Image::from_rgba8(buffer);
        Self { shown: RefCell::new(full.clone()), full, size }
    }

    /// Scaled down properly: Slint only picks single pixels, which makes edges jagged.
    pub fn sized(&self, w: f32, h: f32) -> slint::Image {
        let (w, h) = (w.round().max(1.0) as u32, h.round().max(1.0) as u32);
        let size = self.shown.borrow().size();
        if (size.width, size.height) != (w, h) {
            let full = self.full.size();
            let smaller = w < full.width && h < full.height;
            let scaled = smaller.then(|| self.shrink(w, h)).flatten();
            self.shown.replace(scaled.unwrap_or_else(|| self.full.clone()));
        }
        self.shown.borrow().clone()
    }

    fn shrink(&self, w: u32, h: u32) -> Option<slint::Image> {
        let p = self.full.to_rgba8_premultiplied()?;
        let view = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(p.width(), p.height(), p.as_bytes())?;
        let small = image::imageops::thumbnail(&view, w, h);
        Some(slint::Image::from_rgba8_premultiplied(SharedPixelBuffer::clone_from_slice(small.as_raw(), w, h)))
    }
}

/// Downloads and decodes `urls` one by one on a thread of their own. `done` gets each
/// result on the UI thread.
pub fn load(urls: Vec<String>, done: fn(String, Option<Pixels>)) {
    if urls.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
        let client = reqwest::Client::builder()
            .https_only(true)
            .timeout(Duration::from_secs(20))
            .user_agent("FerriteNotes");
        // As in sync.rs: without this, the first download on Android ends the app.
        #[cfg(target_os = "android")]
        let client = client.tls_certs_only(
            webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().filter_map(|der| reqwest::Certificate::from_der(der).ok()),
        );
        let client = client.build();
        let mut fonts = None;
        for url in urls {
            let bytes = match (diagram::parts(&url), &runtime, &client) {
                (Some((style, source)), ..) => diagram::svg(style, source),
                (None, Ok(rt), Ok(c)) => rt.block_on(fetch(c, &url)),
                _ => None,
            };
            let pixels = bytes.and_then(|b| if is_svg(&b) { draw_svg(&b, &mut fonts) } else { decode(&b) });
            let _ = slint::invoke_from_event_loop(move || done(url, pixels));
        }
    });
}

async fn fetch(client: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    let mut response = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_BYTES {
            return None;
        }
    }
    Some(bytes)
}

/// The start of the file tells, as not every address ends in `.svg`.
fn is_svg(bytes: &[u8]) -> bool {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(2000)]);
    let start = start.trim_start_matches('\u{feff}').trim_start();
    start.starts_with("<svg") || (["<?xml", "<!--", "<!DOCTYPE svg"].iter().any(|s| start.starts_with(s)) && start.contains("<svg"))
}

/// `fonts` keeps the computer's fonts for the next drawing: finding them takes a while.
fn draw_svg(bytes: &[u8], fonts: &mut Option<Arc<fontdb::Database>>) -> Option<Pixels> {
    use resvg::{tiny_skia, usvg};
    let text = std::str::from_utf8(bytes).ok()?;
    let mut options = usvg::Options { font_family: if cfg!(target_os = "android") { "Roboto" } else { "Segoe UI" }.into(), ..Default::default() };
    // A drawing from the web must not be able to show files from this computer.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    if text.contains("<text") {
        options.fontdb = fonts
            .get_or_insert_with(|| {
                let mut all = fontdb::Database::new();
                all.load_system_fonts();
                // The library knows where they are everywhere but here.
                #[cfg(target_os = "android")]
                {
                    all.load_fonts_dir("/system/fonts");
                    all.set_sans_serif_family("Roboto");
                    all.set_monospace_family("Droid Sans Mono");
                }
                Arc::new(all)
            })
            .clone();
    }
    let tree = usvg::Tree::from_str(text, &options).ok()?;
    let size = tree.size();
    let most = |side: f32, limit: u32| limit as f32 / side;
    let scale = 2f32.min(most(size.width(), 2 * KEEP_WIDTH)).min(most(size.height(), 2 * KEEP_WIDTH));
    let (w, h) = ((size.width() * scale).ceil() as u32, (size.height() * scale).ceil() as u32);
    let mut canvas = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut canvas.as_mut());
    let rgba = canvas.take_demultiplied();
    Some(Pixels { buffer: SharedPixelBuffer::clone_from_slice(&rgba, w, h), scale })
}

fn decode(bytes: &[u8]) -> Option<Pixels> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut picture = reader.decode().ok()?;
    if picture.width() > KEEP_WIDTH {
        picture = picture.thumbnail(KEEP_WIDTH, u32::MAX);
    }
    let rgba = picture.into_rgba8();
    let buffer = SharedPixelBuffer::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height());
    Some(Pixels { buffer, scale: 1.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_shrinks() {
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::new(3200, 100).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let p = decode(png.get_ref()).unwrap();
        assert_eq!((p.buffer.width(), p.buffer.height()), (1600, 50));
        assert!(decode(b"<html>not a picture</html>").is_none());
    }

    #[test]
    fn draws_svg_at_its_own_size() {
        let svg = r##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
            <rect width="40" height="20" fill="#ff0000"/><text x="2" y="15" fill="#fff">Hi</text>
            <image href="C:/Windows/Web/Screen/img100.jpg" width="40" height="20"/></svg>"##;
        assert!(is_svg(svg.as_bytes()) && !is_svg(b"<html><svg></svg></html>"));
        let p = draw_svg(svg.as_bytes(), &mut None).unwrap();
        assert_eq!((p.buffer.width(), p.buffer.height(), p.scale), (80, 40, 2.0));
        let px = p.buffer.as_slice();
        assert_eq!((px[0].r, px[0].g), (255, 0));
        assert!(px.iter().any(|p| p.g > 200), "the text is missing");
        assert!(draw_svg(b"<svg", &mut None).is_none());
    }
}
