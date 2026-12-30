//! Web images for the preview. Like the Tauri app: `https:` only, and opening a note with
//! one downloads it, so that site sees your IP address.

use std::io::Cursor;
use std::time::Duration;

use slint::{Rgba8Pixel, SharedPixelBuffer};

const MAX_BYTES: usize = 20 * 1024 * 1024;
const MAX_SIDE: u32 = 12_000;
/// Wider than any note pane; anything bigger only costs memory.
const KEEP_WIDTH: u32 = 1600;

pub enum Picture {
    Loading,
    Failed,
    Ready(slint::Image),
}

/// Downloads and decodes `urls` one by one on a thread of their own. `done` gets each
/// result on the UI thread.
pub fn load(urls: Vec<String>, done: fn(String, Option<SharedPixelBuffer<Rgba8Pixel>>)) {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
        let client = reqwest::Client::builder()
            .https_only(true)
            .timeout(Duration::from_secs(20))
            .user_agent("FerriteNotes")
            .build();
        for url in urls {
            let bytes = match (&runtime, &client) {
                (Ok(rt), Ok(c)) => rt.block_on(fetch(c, &url)),
                _ => None,
            };
            let pixels = bytes.and_then(|b| decode(&b));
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

fn decode(bytes: &[u8]) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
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
    Some(SharedPixelBuffer::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_shrinks() {
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::new(3200, 100).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let p = decode(png.get_ref()).unwrap();
        assert_eq!((p.width(), p.height()), (1600, 50));
        assert!(decode(b"<html>not a picture</html>").is_none());
    }
}
