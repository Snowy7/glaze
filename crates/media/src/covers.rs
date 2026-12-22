//! Album covers for the music library: read when one is first in sight, kept while it is likely
//! to be seen again, and let go of with the library.
use crate::{app::Message, library::Update, meta};
use glaze_app::{Handle, Pool, glaze_ui::Image, picture};
use std::{cell::RefCell, collections::HashMap, path::PathBuf, sync::Arc};

/// Device pixels across: sharp on a tile of the grid at 150 %, and 230 KB each.
const SIDE: u32 = 240;
const KEPT: usize = 96;

pub struct Covers {
    /// None makes the pictures up, for fixtures.
    pool: Option<Pool<PathBuf>>,
    kept: RefCell<Kept>,
}
#[derive(Default)]
struct Kept {
    /// Each with the last view it was in. None while it is read, and for songs without one.
    small: HashMap<PathBuf, (Option<Arc<Image>>, u64)>,
    views: u64,
}
impl Covers {
    pub fn new(handle: &Handle<Message>) -> Self {
        let pool = Pool::new(handle, "media-covers", 2, |path: PathBuf, handle| {
            if let Some((image, _)) = meta::cover(&path) {
                let image = Arc::new(picture::cover(&image, SIDE, SIDE));
                handle.send(Message::Library(Update::Small(path, image)));
            }
        });
        Self {
            pool: Some(pool),
            kept: RefCell::default(),
        }
    }
    pub fn fixture() -> Self {
        Self {
            pool: None,
            kept: RefCell::default(),
        }
    }
    /// A new view is being made: what it asks for counts as in sight.
    pub fn tick(&self) {
        self.kept.borrow_mut().views += 1;
    }
    /// The cover of a song, once it has been read. Asks for it the first time.
    pub fn get(&self, song: &PathBuf) -> Option<Arc<Image>> {
        let mut kept = self.kept.borrow_mut();
        let views = kept.views;
        if let Some((image, seen)) = kept.small.get_mut(song) {
            *seen = views;
            return image.clone();
        }
        let Some(pool) = &self.pool else {
            let image = Arc::new(crate::app::synth_cover(song));
            kept.small.insert(song.clone(), (Some(image.clone()), views));
            return Some(image);
        };
        kept.small.insert(song.clone(), (None, views));
        pool.push(song.clone());
        // Scrolling fast passes hundreds; only the last ones are still in sight.
        for passed in pool.keep(KEPT) {
            kept.small.remove(&passed);
        }
        None
    }
    pub fn put(&self, song: PathBuf, image: Arc<Image>) {
        let mut kept = self.kept.borrow_mut();
        let views = kept.views;
        kept.small.insert(song, (Some(image), views));
        let mut old: Vec<_> = kept
            .small
            .iter()
            .filter(|(_, (image, seen))| image.is_some() && seen + 2 < views)
            .map(|(path, (_, seen))| (*seen, path.clone()))
            .collect();
        old.sort();
        let images = kept.small.values().filter(|(image, _)| image.is_some()).count();
        let extra = images.saturating_sub(KEPT);
        for (_, path) in old.into_iter().take(extra) {
            kept.small.remove(&path);
        }
    }
}
