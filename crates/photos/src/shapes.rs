//! How wide each picture is for its height. The grid lays pictures out in their own shape, so it has
//! to know that before a picture is drawn, and keeps it in `%LOCALAPPDATA%\glaze\photos-shapes.bin`:
//! a file is opened for it once. Only numbers are kept, no names.
use crate::{
    app::Message,
    library::{Photo, video},
};
use glaze_app::{Handle, picture};
use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    ops::Range,
    os::windows::fs::MetadataExt,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Storage::FileSystem::FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN},
};

/// Until it is known, and for files that have no picture.
const PHOTO: f32 = 1.5;
const FILM: f32 = 16.0 / 9.0;
/// Panoramas and long pages are cut to these, or a row would be nothing else.
const SHAPES: Range<f32> = 0.5..3.0;
/// Bytes of one picture in the file: which file it was, and its shape.
const RECORD: usize = 12;
/// Beyond this many bytes the file starts again: most of it is about pictures long gone.
const KEPT: usize = RECORD * 400_000;

pub struct Shapes {
    known: HashMap<u64, f32>,
    file: Option<PathBuf>,
    /// The reading that counts; one that finds another number here stops.
    reading: Arc<AtomicUsize>,
}

/// Which file, as it is now: a changed one is another.
fn id(photo: &Photo) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&photo.path, photo.bytes, photo.changed).hash(&mut hasher);
    hasher.finish()
}

impl Shapes {
    pub fn new(file: Option<PathBuf>) -> Self {
        let bytes = file.as_ref().and_then(|file| fs::read(file).ok()).unwrap_or_default();
        let known = if bytes.len() > KEPT { HashMap::new() } else { parse(&bytes) };
        Self { known, file, reading: Arc::default() }
    }

    /// Width over height, as the grid shows it.
    pub fn of(&self, photo: &Photo) -> f32 {
        let known = self.known.get(&id(photo)).copied();
        known.unwrap_or(if video(&photo.path) { FILM } else { PHOTO }).clamp(SHAPES.start, SHAPES.end)
    }

    /// Opens those of `photos` whose shape isn't known, the first ones first. What was read comes
    /// back now and then as [`Message::Shapes`]. Forgets an earlier reading.
    pub fn read(&self, photos: &[Photo], handle: &Handle<Message>) {
        let mine = self.reading.fetch_add(1, Ordering::Relaxed) + 1;
        let unknown: Arc<[Photo]> = photos.iter().filter(|photo| !self.known.contains_key(&id(photo))).cloned().collect();
        if unknown.is_empty() {
            return;
        }
        let next = Arc::new(AtomicUsize::new(0));
        let done = Arc::new(Mutex::new((Vec::new(), Instant::now())));
        for _ in 0..THREADS.min(unknown.len()) {
            let (unknown, next, done, reading) = (unknown.clone(), next.clone(), done.clone(), self.reading.clone());
            let (handle, working) = (handle.clone(), handle.working());
            std::thread::spawn(move || {
                let _working = working;
                let mut hurried = true;
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(photo) = unknown.get(at) else { break };
                    if reading.load(Ordering::Relaxed) != mine {
                        return;
                    }
                    if at >= SOON && std::mem::take(&mut hurried) {
                        // SAFETY: only this thread's own work, which nobody waits for, steps back.
                        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
                    }
                    let shape = look(photo);
                    let mut done = done.lock().unwrap();
                    done.0.push((id(photo), shape));
                    // The first screenful is wanted at once.
                    if done.1.elapsed() > if at < SOON { PACE } else { LATER } || (at < SOON && done.0.len() == FIRST) {
                        handle.send(Message::Shapes(std::mem::take(&mut done.0)));
                        done.1 = Instant::now();
                    }
                }
                let rest = std::mem::take(&mut done.lock().unwrap().0);
                if !rest.is_empty() {
                    handle.send(Message::Shapes(rest));
                }
            });
        }
    }

    /// Keeps what was read.
    pub fn learn(&mut self, read: Vec<(u64, f32)>) {
        let bytes: Vec<u8> = read.iter().flat_map(|(id, shape)| record(*id, *shape)).collect();
        self.known.extend(read);
        let Some(file) = &self.file else { return };
        let over = fs::metadata(file).is_ok_and(|meta| meta.len() as usize > KEPT);
        let written = fs::OpenOptions::new().create(true).append(!over).write(true).truncate(over).open(file).and_then(|mut file| file.write_all(&bytes));
        if let Err(error) = written {
            log::warn!("keeping the pictures' shapes: {error}");
        }
    }
}

const THREADS: usize = 4;
const PACE: Duration = Duration::from_millis(250);
/// The same for those far down: each time, the whole grid is laid out again.
const LATER: Duration = Duration::from_secs(4);
const FIRST: usize = 48;
/// Those behind these are far down the grid: they are read when the disk has nothing else to do.
const SOON: usize = 600;

fn look(photo: &Photo) -> f32 {
    // A file that is still in the cloud isn't fetched for this. Its small picture says it too.
    let away = fs::metadata(&photo.path).is_ok_and(|meta| meta.file_attributes() & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 != 0);
    let film = video(&photo.path);
    let size = (!away && !film)
        .then(|| picture::size(&photo.path))
        .flatten()
        .or_else(|| picture::thumbnail(&photo.path, 96).map(|small| (small.width, small.height)));
    size.map_or(if film { FILM } else { PHOTO }, |(w, h)| w as f32 / h.max(1) as f32)
}

fn record(id: u64, shape: f32) -> [u8; RECORD] {
    let mut bytes = [0; RECORD];
    bytes[..8].copy_from_slice(&id.to_le_bytes());
    bytes[8..].copy_from_slice(&shape.to_le_bytes());
    bytes
}
fn parse(bytes: &[u8]) -> HashMap<u64, f32> {
    let (records, _) = bytes.as_chunks::<RECORD>();
    records
        .iter()
        .map(|b| (u64::from_le_bytes(b[..8].try_into().unwrap()), f32::from_le_bytes(b[8..].try_into().unwrap())))
        .filter(|(_, shape)| shape.is_finite() && *shape > 0.0)
        .collect()
}

/// Rows of pictures of these `shapes`, each about `height` tall and exactly `width` wide with `gap`
/// between them. The last row keeps the height it has room for and ends early.
pub fn rows(shapes: &[f32], width: f32, height: f32, gap: f32) -> Vec<(Range<usize>, f32)> {
    let tall = |shapes: &[f32]| (width - gap * (shapes.len() - 1) as f32) / shapes.iter().sum::<f32>();
    let mut rows = Vec::new();
    let mut start = 0;
    while start < shapes.len() {
        // With each picture the row gets lower. The one nearest to `height` it is.
        let mut end = start + 1;
        while end < shapes.len() && tall(&shapes[start..end]) > height {
            end += 1;
        }
        let row = tall(&shapes[start..end]);
        if row > height {
            // The last pictures don't fill a row.
            rows.push((start..end, height));
            break;
        }
        let without = (end - start > 1).then(|| tall(&shapes[start..end - 1]));
        match without.filter(|without| without / height < height / row) {
            Some(without) => {
                rows.push((start..end - 1, without));
                start = end - 1;
            }
            None => {
                rows.push((start..end, row));
                start = end;
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_fill_the_width_and_only_the_last_ends_early() {
        let shapes = [1.5, 0.67, 1.78, 1.5, 0.67, 1.5, 2.3, 1.5, 1.0, 1.5, 0.75, 1.5, 1.5];
        let (width, height, gap) = (900.0, 180.0, 4.0);
        let rows = rows(&shapes, width, height, gap);
        assert_eq!(rows.iter().flat_map(|(range, _)| range.clone()).collect::<Vec<_>>(), (0..shapes.len()).collect::<Vec<_>>());
        for (i, (range, tall)) in rows.iter().enumerate() {
            let wide = shapes[range.clone()].iter().sum::<f32>() * tall + gap * (range.len() - 1) as f32;
            if i + 1 < rows.len() {
                assert!((wide - width).abs() < 0.1, "row {i} is {wide} wide");
                assert!((0.7..1.45).contains(&(tall / height)), "row {i} is {tall} tall");
            } else {
                assert!(wide <= width + 0.1);
            }
        }
    }

    #[test]
    fn one_wide_picture_or_none_is_laid_out_too() {
        assert!(rows(&[], 500.0, 160.0, 4.0).is_empty());
        let one = rows(&[3.0], 300.0, 160.0, 4.0);
        assert_eq!(one, [(0..1, 100.0)], "no wider than there is room");
        assert_eq!(rows(&[1.0], 300.0, 160.0, 4.0), [(0..1, 160.0)]);
    }

    #[test]
    fn what_was_read_is_there_the_next_time() {
        let file = std::env::temp_dir().join(format!("glaze-shapes-{}.bin", std::process::id()));
        let _ = fs::remove_file(&file);
        let photo = |name: &str| Photo { path: name.into(), changed: std::time::UNIX_EPOCH, bytes: 5 };
        let mut shapes = Shapes::new(Some(file.clone()));
        assert_eq!((shapes.of(&photo("a.jpg")), shapes.of(&photo("a.mp4"))), (PHOTO, FILM));
        shapes.learn(vec![(id(&photo("a.jpg")), 0.75)]);
        shapes.learn(vec![(id(&photo("b.jpg")), 9.0)]);
        let again = Shapes::new(Some(file.clone()));
        assert_eq!(again.of(&photo("a.jpg")), 0.75);
        assert_eq!(again.of(&photo("b.jpg")), SHAPES.end, "a panorama is cut");
        assert_eq!(again.of(&Photo { bytes: 6, ..photo("a.jpg") }), PHOTO, "the file is another now");
        fs::remove_file(file).unwrap();
    }
}
