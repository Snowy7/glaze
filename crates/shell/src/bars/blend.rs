//! The color a bar takes when it blends into the window that fills its display: the one that
//! window shows most along the edge the bar touches. Read from the screen on a thread of its
//! own, because the copy waits for Windows' next frame.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use glaze_bars::wake::Waker;
use glaze_desktop::Rect;
use glaze_ui::Rgba;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SRCCOPY, SelectObject,
};

/// After the window's own animation; again while its color still changes, this often at most.
const SETTLE: Duration = Duration::from_millis(250);
const TRIES: u8 = 4;

/// A display's device name and the line of pixels to read there.
pub(super) type Line = (String, Rect);

pub(super) struct Reader {
    ask: Sender<Vec<Line>>,
    answers: Receiver<Vec<(String, [u8; 3])>>,
    pub due: Option<Instant>,
    tries: u8,
    colors: HashMap<String, [u8; 3]>,
}

impl Reader {
    pub fn new(wake: Waker) -> Self {
        let (ask, asked) = mpsc::channel::<Vec<Line>>();
        let (send, answers) = mpsc::channel();
        std::thread::spawn(move || {
            for lines in asked {
                let colors = lines
                    .into_iter()
                    .filter_map(|(display, line)| match pixels(line) {
                        Ok(pixels) => Some((display, most_common(&pixels)?)),
                        Err(e) => {
                            log::info!("blending bar: {e:#}");
                            None
                        }
                    })
                    .collect();
                if send.send(colors).is_err() {
                    break;
                }
                wake.wake();
            }
        });
        Self { ask, answers, due: None, tries: 0, colors: HashMap::new() }
    }

    /// Something about the windows changed: read again once it settled.
    pub fn changed(&mut self, now: Instant) {
        self.due = Some(now + SETTLE);
        self.tries = 0;
    }

    pub fn read(&mut self, lines: Vec<Line>) {
        if !lines.is_empty() {
            self.tries += 1;
            let _ = self.ask.send(lines);
        }
    }

    /// The displays whose color is another one since the last call.
    pub fn take(&mut self, now: Instant) -> Vec<String> {
        let mut changed = Vec::new();
        for (display, color) in self.answers.try_iter().flatten() {
            if self.colors.insert(display.clone(), color) != Some(color) {
                changed.push(display);
            }
        }
        if !changed.is_empty() && self.tries < TRIES {
            self.due.get_or_insert(now + SETTLE);
        }
        changed
    }

    pub fn color(&self, display: &str) -> Option<Rgba> {
        self.colors.get(display).map(|c| Rgba::rgb8(*c, 1.0))
    }
}

/// The color most of `pixels` (BGRA) have, averaged over the ones close to it.
fn most_common(pixels: &[u8]) -> Option<[u8; 3]> {
    let mut near: HashMap<[u8; 3], (u32, [u32; 3])> = HashMap::new();
    for pixel in pixels.chunks_exact(4) {
        let rgb = [pixel[2], pixel[1], pixel[0]];
        let (count, sum) = near.entry(rgb.map(|c| c >> 3)).or_default();
        *count += 1;
        for (sum, c) in sum.iter_mut().zip(rgb) {
            *sum += u32::from(c);
        }
    }
    let (count, sum) = near.into_values().max_by_key(|(count, _)| *count)?;
    Some(sum.map(|c| (c / count) as u8))
}

fn pixels(line: Rect) -> Result<Vec<u8>> {
    let (w, h) = (line.width.max(1), line.height.max(1));
    // SAFETY: every GDI object made here is freed here; the bitmap's bits are read before it is.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let pixels = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .context("no bitmap")
            .and_then(|bitmap| {
                let old = SelectObject(dc, bitmap.into());
                let copied = BitBlt(dc, 0, 0, w, h, Some(screen), line.x, line.y, SRCCOPY);
                let _ = GdiFlush();
                let pixels = copied
                    .context("copying the screen")
                    .map(|()| std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize).to_vec());
                SelectObject(dc, old);
                let _ = DeleteObject(bitmap.into());
                pixels
            });
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_bar_counts_and_not_the_text_on_it() {
        let bar = [0x2c, 0x2a, 0x29, 0xff];
        let near = [0x2d, 0x2a, 0x29, 0xff];
        let text = [0xff, 0xff, 0xff, 0xff];
        let line: Vec<u8> = [bar, near, text, bar, text, near, bar].concat();
        assert_eq!(most_common(&line), Some([0x29, 0x2a, 0x2c]));
        assert_eq!(most_common(&[]), None);
    }
}
