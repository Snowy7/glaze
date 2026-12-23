//! Match vertical detail that moved, ignoring unchanged pixels and plain backgrounds.
use anyhow::{Context, Result};
use glaze_app::{glaze_ui::Image, picture};

const COLUMNS: usize = 96;
type Row = [u32; COLUMNS];

fn sample(image: &Image) -> Vec<Row> {
    let w = image.width as usize;
    let inset = (w / 20).min(24);
    let columns: [usize; COLUMNS] = std::array::from_fn(|i| inset + (w - 2 * inset) * i / COLUMNS);
    image.pixels.chunks_exact(w * 4).map(|line| {
        let pixels = line.as_chunks::<4>().0;
        columns.map(|x| u32::from_le_bytes(pixels[x]))
    }).collect()
}

/// Each changed edge votes for the offsets at which it appears in the previous picture.
/// Limit each row's votes so a playing video can't drown out a page of sparse text.
fn shift(old: &[Row], new: &[Row], last: usize) -> Option<usize> {
    let h = old.len();
    let max = h * 3 / 4;
    let mut votes = vec![0usize; max + 1];
    let mut tested = vec![0usize; h];
    for y in 1..h - 1 {
        for i in 0..COLUMNS {
            let x = (i * 31 + y * 17) % COLUMNS;
            let p = new[y][x];
            if p == old[y][x] || p == new[y - 1][x] {
                continue;
            }
            tested[y] += 1;
            let end = max.min(h - 1 - y);
            for d in 1..=end {
                if old[y + d][x] == p && old[y + d - 1][x] == new[y - 1][x] {
                    votes[d] += 1;
                }
            }
            if tested[y] == 4 {
                break;
            }
        }
    }
    for y in 1..h {
        tested[y] += tested[y - 1];
    }
    // Prefer the established step in a run of identical lines, then the smallest move.
    (1..=max).filter(|&d| {
        let n = tested[h - 1 - d];
        votes[d] >= 8 && votes[d] * 4 >= n
    }).max_by_key(|&d| {
        let n = tested[h - 1 - d];
        (votes[d] * votes[d] * 1000 / n, d == last, votes[d], h - d)
    })
}

/// A scroll thumb moves the other way. Keep the first one and lengthen the track
/// through its longest flat stretch, without touching columns that follow the page.
struct Track {
    x: usize,
    pixels: Vec<[u8; 4]>,
    stretch: usize,
}

fn find_tracks(tracks: &mut Vec<Track>, first: &Image, next: &Image, d: usize) {
    let (w, h) = (first.width as usize, first.height as usize);
    for x in w - (w / 12).min(24)..w {
        if tracks.iter().any(|track| track.x == x) {
            continue;
        }
        let column = |image: &Image| image.pixels.as_chunks::<4>().0.iter().skip(x).step_by(w).copied().collect::<Vec<_>>();
        let pixels = column(first);
        let other = column(next);
        let mut run = 0;
        let mut best = (0, 0);
        let mut changed = false;
        let mut follows = false;
        for y in 1..h - d {
            if pixels[y] != pixels[y - 1] {
                run = y;
            }
            if y - run > best.0 {
                best = (y - run, y);
            }
            if pixels[y] != other[y] {
                changed = true;
                if other[y] == pixels[y + d] && other[y] != other[y - 1] && other[y - 1] == pixels[y + d - 1] {
                    follows = true;
                    break;
                }
            }
        }
        if !follows && changed && best.0 >= h / 5 {
            tracks.push(Track { x, pixels, stretch: best.1 - best.0 / 2 });
        }
    }
}

pub struct Page {
    image: Image,
    previous: Image,
    tracks: Vec<Track>,
    rows: Vec<Row>,
    start: usize,
    step: usize,
    limit: usize,
}

impl Page {
    pub fn new(first: Image) -> Result<Self> {
        let width = first.width;
        let limit = 20_000.min(picture::MAX_PIXELS as usize / width as usize);
        anyhow::ensure!(first.height as usize <= limit, "Choose a smaller area.");
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(limit * width as usize * 4).context("Choose a smaller area.")?;
        Ok(Self {
            image: Image { width, height: first.height, pixels },
            rows: sample(&first),
            previous: first,
            tracks: Vec::new(),
            start: 0,
            step: 0,
            limit,
        })
    }

    pub fn height(&self) -> u32 {
        self.image.height
    }

    pub fn full(&self) -> bool {
        self.height() as usize >= self.limit
    }

    pub fn latest(&self) -> &Image {
        &self.previous
    }

    /// Whether `image` is the last picture again, but for a caret or something small that moves.
    pub fn shows(&self, image: &Image) -> bool {
        let changed = sample(image).iter().zip(&self.rows).filter(|(a, b)| a != b).count();
        changed * 10 < self.rows.len()
    }

    pub fn add(&mut self, next: Image) -> bool {
        let rows = sample(&next);
        let Some(d) = shift(&self.rows, &rows, self.step) else { return false };
        // Some scroll bars appear only after the first wheel event.
        find_tracks(&mut self.tracks, &self.previous, &next, d);
        // Keep the lower half pending. The seam stays in the overlap, leaving the
        // header in the first frame and the footer in the last, even on a blank line.
        let seam = (rows.len() - d) / 2;
        let end = (seam + d).max(self.start);
        self.append(end);
        self.start = end - d;
        self.step = d;
        self.rows = rows;
        self.previous = next;
        self.image.height = (self.height() as usize + d).min(self.limit) as u32;
        true
    }

    fn append(&mut self, end: usize) {
        let stride = self.image.width as usize * 4;
        let remaining = self.limit - self.image.pixels.len() / stride;
        let end = end.min(self.start + remaining);
        let first = self.image.pixels.len() / stride;
        self.image.pixels.extend_from_slice(&self.previous.pixels[self.start * stride..end * stride]);
        for track in &self.tracks {
            for y in first..self.image.pixels.len() / stride {
                let at = y * stride + track.x * 4;
                let source = if end == self.rows.len() {
                    (self.start + y - first).max(track.stretch).min(y)
                } else {
                    y.min(track.stretch)
                };
                self.image.pixels[at..at + 4].copy_from_slice(&track.pixels[source]);
            }
        }
    }

    pub fn finish(mut self) -> Image {
        self.append(self.rows.len());
        self.image
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: usize, h: usize, offset: usize, video: bool) -> Image {
        let mut pixels = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let n = y + offset;
                let value = if y < 42 || y >= h - 17 {
                    0xeeeeee
                } else if video && x < w / 5 {
                    y * 127 + offset * 93 + x
                } else if (180..290).contains(&n) {
                    0
                } else if x < w * 4 / 5 {
                    n % 19
                } else {
                    n
                };
                pixels.extend_from_slice(&(value as u32 | 0xff000000).to_le_bytes());
            }
        }
        Image { width: w as u32, height: h as u32, pixels }
    }

    #[test]
    fn repeated_lines_across_a_blank_gap_with_fixed_bars_and_smooth_steps() -> Result<()> {
        let mut page = Page::new(frame(120, 400, 0, false))?;
        for y in [1, 7, 24, 69, 140, 211, 282, 353, 359] {
            assert!(page.add(frame(120, 400, y, false)), "at {y}");
            assert_eq!(page.height(), 400 + y as u32);
        }
        assert!(page.shows(&frame(120, 400, 359, false)) && !page.shows(&frame(120, 400, 400, false)));
        assert!(!page.add(frame(120, 400, 359, false)));
        assert_eq!(page.finish().pixels, frame(120, 759, 0, false).pixels);
        Ok(())
    }

    #[test]
    fn motion_in_one_part_of_the_page_is_not_a_scroll() -> Result<()> {
        let mut page = Page::new(frame(140, 400, 0, true))?;
        assert!(page.add(frame(140, 400, 62, true)));
        assert_eq!(page.height(), 462);
        assert!(!page.add(frame(140, 400, 62, false)));
        page.limit = 475;
        assert!(page.add(frame(140, 400, 125, true)));
        assert!(page.full());
        assert_eq!(page.finish().pixels.len(), 140 * 475 * 4);
        Ok(())
    }

    #[test]
    fn the_scroll_thumb_only_appears_once() -> Result<()> {
        let make = |offset| {
            let mut image = frame(120, 400, offset, false);
            for (y, row) in image.pixels.chunks_exact_mut(120 * 4).enumerate() {
                let value = if (70..110).contains(&y.saturating_sub(offset / 3)) { 80 } else { 0 };
                row[119 * 4..].copy_from_slice(&[value, value, value, 255]);
            }
            image
        };
        let mut page = Page::new(make(0))?;
        for y in (60..=900).step_by(60) {
            assert!(page.add(make(y)));
        }
        assert_eq!(page.finish().pixels.chunks_exact(120 * 4).filter(|row| row[119 * 4] == 80).count(), 40);
        Ok(())
    }

    #[test]
    fn full_hd_comparison() {
        let a = frame(1920, 1080, 0, true);
        let b = frame(1920, 1080, 181, true);
        let start = std::time::Instant::now();
        for _ in 0..40 {
            assert_eq!(shift(&sample(&a), &sample(&b), 0), Some(181));
        }
        println!("1920 × 1080 comparison: {:?}", start.elapsed() / 40);
    }
}
