//! `appIcon`: the icon of an exe, shortcut, file, folder or `shell:AppsFolder\<AUMID>` as a
//! PNG data URL.
//!
//! Making the icon can be slow (shell extensions, network paths), so one worker thread asks for
//! it, started on first use. Icons are
//! cached by `(target, size)`; a failure is answered with `null` and not cached.

use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use crate::bridge::{Reply, Target};
use crate::wake::{Msg, Waker};

/// More cached icons than this and the cache starts over.
const MAX_CACHED: usize = 256;

/// Windows' icon of a path at a size: its width, height and BGRA pixels, top row first.
pub type Maker = fn(&str, u32) -> Option<(u32, u32, Vec<u8>)>;

type Cache = Arc<Mutex<HashMap<(String, u32), String>>>;

struct Job {
    target: Target,
    path: String,
    size: u32,
}

pub struct Icons {
    make: Maker,
    worker: Option<Sender<Job>>,
    cache: Cache,
    waker: Waker,
}

impl Icons {
    pub fn new(waker: Waker, make: Maker) -> Self {
        Self {
            make,
            worker: None,
            cache: Cache::default(),
            waker,
        }
    }

    /// The icon of `path` at `size` pixels. A cached icon is answered at once; otherwise the
    /// worker makes it and answers later (`None`).
    pub fn get(&mut self, target: Target, path: &str, size: u32) -> Option<Reply> {
        let key = (path.to_owned(), size);
        if let Some(url) = self.cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
            return Some(Ok(Value::String(url)));
        }
        let job = Job {
            target,
            path: key.0,
            size,
        };
        let worker = self.worker.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            let (cache, waker, make) = (self.cache.clone(), self.waker.clone(), self.make);
            let spawned = std::thread::Builder::new()
                .name("app-icon".into())
                .spawn(move || {
                    // SAFETY: COM for the shell's icon extraction, for the life of this thread.
                    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                    for Job { target, path, size } in rx {
                        let icon = make(&path, size).and_then(address);
                        if let (Some(url), Ok(mut cache)) = (&icon, cache.lock()) {
                            if cache.len() >= MAX_CACHED {
                                cache.clear();
                            }
                            cache.insert((path, size), url.clone());
                        }
                        waker.send(Msg::Answered(
                            target,
                            Ok(icon.map_or(Value::Null, Value::String)),
                        ));
                    }
                });
            if let Err(e) = spawned {
                log::warn!("no icon worker: {e}");
            }
            tx
        });
        // A worker that could not start would never answer; say `null` rather than hang.
        match worker.send(job) {
            Ok(()) => None,
            Err(_) => Some(Ok(Value::Null)),
        }
    }
}

/// The PNG data URL of an icon.
fn address((width, height, mut bgra): (u32, u32, Vec<u8>)) -> Option<String> {
    to_rgba(&mut bgra);
    let png = encode_png(width, height, &bgra)?;
    Some(format!("data:image/png;base64,{}", base64(&png)))
}

/// Turns the shell's BGRA pixels into RGBA in place. The shell's alpha is straight (measured:
/// colors exceed alpha in its icons); a bitmap without any alpha at all is opaque.
fn to_rgba(pixels: &mut [u8]) {
    let (pixels, _) = pixels.as_chunks_mut::<4>();
    let has_alpha = pixels.iter().any(|p| p[3] != 0);
    for pixel in pixels {
        let [b, g, r, a] = *pixel;
        *pixel = [r, g, b, if has_alpha { a } else { 255 }];
    }
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc_4648() {
        for (input, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), encoded);
        }
    }

    #[test]
    fn bgra_becomes_rgba_with_alpha_kept() {
        // Half-transparent red, opaque blue, transparent.
        let mut pixels = vec![0, 0, 255, 128, 255, 0, 0, 255, 0, 0, 0, 0];
        to_rgba(&mut pixels);
        assert_eq!(pixels, [255, 0, 0, 128, 0, 0, 255, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn a_bitmap_without_alpha_is_opaque() {
        let mut pixels = vec![10, 20, 30, 0, 1, 2, 3, 0];
        to_rgba(&mut pixels);
        assert_eq!(pixels, [30, 20, 10, 255, 3, 2, 1, 255]);
    }

    #[test]
    fn png_round_trips() {
        let rgba: Vec<u8> = (0..4 * 3 * 2).map(|i| (i * 7) as u8).collect();
        let png = encode_png(3, 2, &rgba).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut decoded).unwrap();
        assert_eq!((frame.width, frame.height), (3, 2));
        assert_eq!(&decoded[..frame.buffer_size()], rgba);
    }
}
