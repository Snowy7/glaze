//! Small pictures of files, made when one is first in sight and kept while it is likely to be
//! seen again.
use crate::app::Message;
use glaze_app::{Handle, Pool, glaze_ui::Image, picture};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Device pixels, across and down.
pub type Size = (u32, u32);

pub struct Thumbs {
    pool: Pool<(PathBuf, Size)>,
    kept: RefCell<Kept>,
}
#[derive(Clone)]
pub enum Small {
    Waiting,
    Ready(Arc<Image>),
    /// The file has no picture to show.
    Nothing,
}
struct One {
    small: Small,
    /// The size it was last asked for in. Until that is there, the one before it stays.
    asked: Size,
    /// When it was last in sight.
    used: u64,
}
impl One {
    fn bytes(&self) -> usize {
        if let Small::Ready(image) = &self.small { image.pixels.len() } else { 0 }
    }
}
#[derive(Default)]
struct Kept {
    all: HashMap<PathBuf, One>,
    bytes: usize,
    clock: u64,
}
impl Kept {
    fn remove(&mut self, path: &Path) {
        if let Some(one) = self.all.remove(path) {
            self.bytes -= one.bytes();
        }
    }
}

/// Whether a picture made in one size does for another: it isn't enlarged, not much too large
/// and cut to the same shape.
fn serves(have: Size, want: Size) -> bool {
    let (a, b) = (u64::from(have.0) * u64::from(want.1), u64::from(want.0) * u64::from(have.1));
    want.1 <= have.1 && have.1 <= want.1 * 2 && a.abs_diff(b) * 40 <= a
}

fn make(path: &Path, (w, h): Size) -> Option<Image> {
    let side = w.max(h);
    let image = match picture::thumbnail(path, side) {
        // What is cut off a panorama or a long page counts in its longer side too.
        Some(image) if image.width < w || image.height < h => {
            let more = (w as f32 / image.width.max(1) as f32).max(h as f32 / image.height.max(1) as f32);
            picture::thumbnail(path, (side as f32 * more.min(4.0)).ceil() as u32).unwrap_or(image)
        }
        Some(image) => image,
        None => picture::open(path).ok()?.image,
    };
    Some(picture::cover(&image, w, h))
}

impl Thumbs {
    const BUDGET: usize = 20 << 20;
    /// Scrolling fast passes hundreds of pictures; only the last ones are still in sight.
    const WAITING: usize = 240;

    pub fn new(handle: &Handle<Message>, threads: usize) -> Self {
        let pool = Pool::new(handle, "glaze-thumbs", threads, |(path, size): (PathBuf, Size), handle| {
            let image = make(&path, size).map(Arc::new);
            handle.send(Message::Small { path, size, image });
        });
        Self { pool, kept: RefCell::default() }
    }
    /// The picture as far as it is, filling `size`. Asks for it the first time, and once more when
    /// it is wanted larger or in another shape.
    pub fn get(&self, path: &Path, size: Size) -> Small {
        let mut kept = self.kept.borrow_mut();
        let used = kept.clock;
        if let Some(one) = kept.all.get_mut(path) {
            one.used = used;
            if serves(one.asked, size) || matches!(one.small, Small::Nothing) {
                return one.small.clone();
            }
            one.asked = size;
        } else {
            kept.all.insert(path.to_owned(), One { small: Small::Waiting, asked: size, used });
        }
        self.pool.push((path.to_owned(), size));
        for (path, size) in self.pool.keep(Self::WAITING) {
            // Asked for again when it is next in sight.
            match kept.all.get_mut(&path).filter(|one| one.asked == size) {
                Some(one) if matches!(one.small, Small::Ready(_)) => one.asked = (0, 0),
                Some(_) => kept.remove(&path),
                None => {}
            }
        }
        kept.all.get(path).map_or(Small::Waiting, |one| one.small.clone())
    }
    /// Takes a finished picture, and lets go of those out of sight the longest when it is over
    /// its budget.
    pub fn put(&self, path: &Path, size: Size, image: Option<Arc<Image>>) {
        let mut kept = self.kept.borrow_mut();
        let clock = kept.clock;
        let Some(one) = kept.all.get_mut(path).filter(|one| one.asked == size) else { return };
        let before = one.bytes();
        one.small = image.map_or(Small::Nothing, Small::Ready);
        let now = one.bytes();
        kept.bytes = kept.bytes + now - before;
        if kept.bytes <= Self::BUDGET {
            return;
        }
        let mut old: Vec<_> = kept
            .all
            .iter()
            .filter(|(_, one)| matches!(one.small, Small::Ready(_)) && one.used + 2 < clock)
            .map(|(path, one)| (one.used, path.clone()))
            .collect();
        old.sort();
        for (_, path) in old {
            if kept.bytes <= Self::BUDGET * 3 / 4 {
                break;
            }
            kept.remove(&path);
        }
    }
    /// A file is gone or has changed.
    pub fn forget(&self, path: &Path) {
        self.kept.borrow_mut().remove(path);
    }
    /// Lets go of all of them: nobody sees them.
    pub fn clear(&self) {
        let mut kept = self.kept.borrow_mut();
        *kept = Kept { clock: kept.clock, ..Kept::default() };
        self.pool.keep(0);
    }
    /// A new view is being made: what it uses counts as in sight.
    pub fn tick(&self) {
        self.kept.borrow_mut().clock += 1;
    }
}

#[test]
fn a_picture_is_made_again_for_a_larger_size_or_another_shape() {
    assert!(serves((240, 160), (240, 160)));
    assert!(serves((288, 192), (240, 160)));
    assert!(!serves((240, 160), (288, 192)), "it would be blurred");
    assert!(!serves((960, 640), (240, 160)), "it is far too much");
    assert!(!serves((240, 160), (107, 160)), "the shape has become known");
}
