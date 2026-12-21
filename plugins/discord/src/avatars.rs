//! Fixed-size disk slots and a small working set of live host images.
use glaze_plugin_sdk::guest::{self, http, storage, ui};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const SIDE: u32 = 64;
const SLOTS: usize = 32;
const PIXELS: usize = (SIDE * SIDE * 4) as usize;

#[derive(Default)]
pub struct Avatars {
    images: BTreeMap<String, Option<u32>>,
    pending: BTreeMap<u64, String>,
}
fn slot(url: &str) -> String {
    format!(
        "portrait-{}",
        Sha256::digest(url.as_bytes())[0] as usize % SLOTS
    )
}

fn decode(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() > 128 * 1024 {
        return None;
    }
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(128);
    limits.max_image_height = Some(128);
    limits.max_alloc = Some(2 << 20);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let mut out = img
        .resize_exact(SIDE, SIDE, image::imageops::FilterType::Triangle)
        .to_rgba8()
        .into_raw();
    for pixel in out.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let a = pixel[3] as u16;
        for component in &mut pixel[..3] {
            *component = ((*component as u16 * a + 127) / 255) as u8;
        }
    }
    Some(out)
}
impl Avatars {
    pub fn image(&self, url: &str) -> Option<u32> {
        self.images.get(url).copied().flatten()
    }
    pub fn sync<'a>(&mut self, urls: impl Iterator<Item = &'a str>) {
        let mut wanted = BTreeSet::new();
        for url in urls.filter(|url| !url.is_empty()) {
            wanted.insert(url);
            if wanted.len() == SLOTS {
                break;
            }
        }
        self.images.retain(|url, id| {
            if wanted.contains(url.as_str()) {
                return true;
            }
            if let Some(id) = id {
                ui::drop_image(*id);
            }
            false
        });
        for url in wanted {
            if self.images.contains_key(url) || self.pending.values().any(|u| u == url) {
                continue;
            }
            if let Some(bytes) = storage::get(&slot(url)).ok().flatten()
                && let Some(pixels) = bytes
                    .strip_prefix(url.as_bytes())
                    .filter(|p| p.len() == PIXELS)
            {
                self.images
                    .insert(url.into(), ui::put_image(SIDE, SIDE, pixels).ok());
            } else if self.pending.len() < 4 {
                match guest::get(url) {
                    Ok(id) => {
                        self.pending.insert(id, url.into());
                    }
                    Err(_) => {
                        self.images.insert(url.into(), None);
                    }
                }
            }
        }
    }
    pub fn reply(&mut self, reply: http::Reply) {
        let Some(url) = self.pending.remove(&reply.id) else {
            return;
        };
        let image = reply
            .outcome
            .ok()
            .filter(|r| r.status == 200)
            .and_then(|r| decode(&r.body))
            .and_then(|pixels| {
                let mut entry = url.as_bytes().to_vec();
                entry.extend(&pixels);
                let _ = storage::set(&slot(&url), &entry);
                ui::put_image(SIDE, SIDE, &pixels).ok()
            });
        self.images.insert(url, image);
    }
    pub fn forget(&mut self) {
        self.sync(std::iter::empty());
        self.pending.clear();
        for i in 0..SLOTS {
            let _ = storage::remove(&format!("portrait-{i}"));
        }
    }
}
