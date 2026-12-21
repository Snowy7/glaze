//! The library: the pictures in one place, newest first, in months.
use crate::app::{Message, Photos};
use glaze_app::{
    Handle, Pool, Window, files,
    glaze_ui::{
        Image, Role, TextRole,
        el::{self, Align, El, Handled, Justify, KeyCode, Transition, Tx, VirtualRows, col, row, text, token},
        icons::Icon,
    },
    kit::{Button, ButtonKind},
    parts::{self, TitleBar},
    picture, when,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};
use windows::Win32::UI::Shell::{
    FOLDERID_CameraRoll, FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Screenshots,
};

/// More than this and a folder is somebody's archive, not a library to scroll.
const MOST: usize = 60_000;
const SIDEBAR: f32 = 208.0;
const PAD: f32 = 20.0;
const GAP: f32 = 6.0;
/// Tile sides to aim for; the columns then share the width exactly.
const SIZES: [f32; 3] = [116.0, 164.0, 232.0];

/// A picture file.
#[derive(Debug, Clone, PartialEq)]
pub struct Photo {
    pub path: PathBuf,
    pub changed: SystemTime,
    pub bytes: u64,
}
impl Photo {
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }
    /// One file, when it is there.
    pub fn read(path: &Path) -> std::io::Result<Self> {
        let meta = std::fs::metadata(path)?;
        Ok(Self {
            path: path.to_owned(),
            changed: meta.modified()?,
            bytes: meta.len(),
        })
    }
}

/// Somewhere pictures are kept.
#[derive(Debug, Clone)]
pub struct Place {
    glyph: Icon,
    pub name: String,
    pub folder: PathBuf,
    /// Whether its folders count too.
    deep: bool,
}
impl Place {
    /// A folder the person chose.
    pub fn chosen(folder: PathBuf) -> Self {
        let name = folder.file_name().map_or_else(
            || folder.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        Self { glyph: Icon::Folder, name, folder, deep: true }
    }
}

/// The places Windows and phones put pictures, without those this PC doesn't have.
pub fn places() -> Vec<Place> {
    [
        (Icon::Images, "Pictures", &FOLDERID_Pictures, true),
        (Icon::Camera, "Camera Roll", &FOLDERID_CameraRoll, true),
        (Icon::Desktop, "Screenshots", &FOLDERID_Screenshots, true),
        (Icon::Download, "Downloads", &FOLDERID_Downloads, false),
        (Icon::Apps, "Desktop", &FOLDERID_Desktop, false),
    ]
    .into_iter()
    .filter_map(|(glyph, name, id, deep)| {
        Some(Place { glyph, name: name.into(), folder: files::known(id)?, deep })
    })
    .collect()
}

/// The pictures in a folder, newest first. Folders it may not read, hidden files and links are
/// passed over.
pub fn scan(folder: &Path, deep: bool) -> Vec<Photo> {
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    let (mut found, mut folders) = (Vec::new(), vec![folder.to_owned()]);
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let (Ok(kind), Ok(meta)) = (entry.file_type(), entry.metadata()) else { continue };
            if meta.file_attributes() & HIDDEN_OR_SYSTEM != 0 || kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                if deep {
                    folders.push(path);
                }
            } else if picture::is_picture(&path) && let Ok(changed) = meta.modified() {
                found.push(Photo { path, changed, bytes: meta.len() });
                if found.len() == MOST {
                    folders.clear();
                    break;
                }
            }
        }
    }
    newest_first(&mut found);
    found
}

fn newest_first(photos: &mut [Photo]) {
    photos.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.path.cmp(&b.path)));
}

/// One row of the grid.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Head,
    Month(String, usize),
    Tiles(Range<usize>),
}

/// Rows of `columns` pictures under their months. `month` names the one a time is in.
fn lines(photos: &[Photo], columns: usize, month: impl Fn(SystemTime) -> String) -> Vec<Line> {
    let mut lines = vec![Line::Head];
    let mut start = 0;
    while start < photos.len() {
        let name = month(photos[start].changed);
        let end = start + photos[start..].partition_point(|p| month(p.changed) == name);
        lines.push(Line::Month(name, end - start));
        for first in (start..end).step_by(columns) {
            lines.push(Line::Tiles(first..(first + columns).min(end)));
        }
        start = end;
    }
    lines
}

/// Small pictures of files, made when one is first in sight and kept while it is likely to be
/// seen again.
pub struct Thumbs {
    pool: Pool<(PathBuf, u32)>,
    kept: RefCell<Kept>,
}
#[derive(Clone)]
pub enum Small {
    Waiting,
    Ready(Arc<Image>),
    /// The file has no picture to show.
    Nothing,
}
#[derive(Default)]
struct Kept {
    /// Each with when it was last in sight.
    small: HashMap<PathBuf, (Small, u64)>,
    side: u32,
    bytes: usize,
    clock: u64,
}
impl Thumbs {
    const BUDGET: usize = 48 << 20;
    /// Scrolling fast passes hundreds of pictures; only the last ones are still in sight.
    const WAITING: usize = 240;

    pub fn new(handle: &Handle<Message>, threads: usize) -> Self {
        let pool = Pool::new(handle, "glaze-thumbs", threads, |(path, side): (PathBuf, u32), handle| {
            let image = picture::thumbnail(&path, side * 2)
                .or_else(|| picture::open(&path).ok().map(|p| p.image))
                .map(|image| picture::cover(&image, side, side));
            handle.send(Message::Small { path, side, image });
        });
        Self { pool, kept: RefCell::default() }
    }
    /// Pictures are wanted `side` device pixels across from now on.
    pub fn size(&self, side: u32) {
        let mut kept = self.kept.borrow_mut();
        if kept.side != side {
            *kept = Kept { side, clock: kept.clock, ..Kept::default() };
            drop(kept);
            self.pool.keep(0);
        }
    }
    /// The picture as far as it is. Asks for it the first time.
    pub fn get(&self, path: &Path) -> Small {
        let mut kept = self.kept.borrow_mut();
        let clock = kept.clock;
        if let Some((image, used)) = kept.small.get_mut(path) {
            *used = clock;
            return image.clone();
        }
        kept.small.insert(path.to_owned(), (Small::Waiting, clock));
        self.pool.push((path.to_owned(), kept.side));
        for (path, _) in self.pool.keep(Self::WAITING) {
            kept.small.remove(&path);
        }
        Small::Waiting
    }
    /// Takes a finished picture, and lets go of those out of sight the longest when it is over
    /// its budget.
    pub fn put(&self, path: PathBuf, side: u32, image: Option<Image>) {
        let mut kept = self.kept.borrow_mut();
        if kept.side != side {
            return;
        }
        let clock = kept.clock;
        let Some(image) = image else {
            kept.small.insert(path, (Small::Nothing, clock));
            return;
        };
        kept.bytes += image.pixels.len();
        kept.small.insert(path, (Small::Ready(Arc::new(image)), clock));
        if kept.bytes <= Self::BUDGET {
            return;
        }
        let mut old: Vec<_> = kept
            .small
            .iter()
            .filter(|(_, (small, used))| matches!(small, Small::Ready(_)) && used + 2 < clock)
            .map(|(path, (_, used))| (*used, path.clone()))
            .collect();
        old.sort();
        for (_, path) in old {
            if kept.bytes <= Self::BUDGET * 3 / 4 {
                break;
            }
            if let Some((Small::Ready(image), _)) = kept.small.remove(&path) {
                kept.bytes -= image.pixels.len();
            }
        }
    }
    /// A file is gone or has changed.
    pub fn forget(&self, path: &Path) {
        let mut kept = self.kept.borrow_mut();
        if let Some((Small::Ready(image), _)) = kept.small.remove(path) {
            kept.bytes -= image.pixels.len();
        }
    }
    /// A new view is being made: what it uses counts as in sight.
    pub fn tick(&self) {
        self.kept.borrow_mut().clock += 1;
    }
}

pub struct Library {
    pub places: Vec<Place>,
    pub here: usize,
    pub photos: Vec<Photo>,
    pub loading: bool,
    /// Which scan is the current one.
    pub scan: u64,
    size: usize,
    /// The picture the arrow keys are on.
    cursor: usize,
    lines: Vec<Line>,
    rows: VirtualRows,
    columns: usize,
    side: f32,
}
impl Library {
    pub fn new() -> Self {
        Self {
            places: places(),
            here: 0,
            photos: Vec::new(),
            loading: false,
            scan: 0,
            size: 1,
            cursor: 0,
            lines: Vec::new(),
            rows: VirtualRows::new(SIZES[1] + GAP),
            columns: 1,
            side: SIZES[1],
        }
    }
    pub fn place(&self) -> Option<&Place> {
        self.places.get(self.here)
    }
    /// Shows a folder, adding it to the sidebar when it isn't there.
    pub fn go(&mut self, folder: PathBuf) {
        self.here = self.places.iter().position(|p| p.folder == folder).unwrap_or_else(|| {
            self.places.push(Place::chosen(folder));
            self.places.len() - 1
        });
    }
    /// Reads the current place on a worker. The old pictures stay until the new ones are here.
    pub fn load(&mut self, handle: &Handle<Message>) {
        let Some(place) = self.place().cloned() else { return };
        self.scan += 1;
        self.loading = true;
        let scan_id = self.scan;
        handle.spawn("glaze-scan", move |handle| {
            let photos = scan(&place.folder, place.deep);
            handle.send(Message::Scanned { scan: scan_id, photos });
        });
    }
    /// Lays the grid out again for new pictures or another width.
    pub fn arrange(&mut self, window: &Window, thumbs: &Thumbs) {
        let room = (window.size().0 - SIDEBAR - PAD * 2.0).max(SIZES[0]);
        self.columns = ((room + GAP) / (SIZES[self.size] + GAP)).round().max(1.0) as usize;
        self.side = ((room + GAP) / self.columns as f32 - GAP).floor();
        thumbs.size((self.side * window.scale()).ceil().max(1.0) as u32);
        self.lines = lines(&self.photos, self.columns, |at| when::month(&when::local(at)));
        self.rows.set_keys(self.lines.iter().map(|line| match line {
            Line::Head => "head".into(),
            Line::Month(name, _) => format!("month/{name}"),
            Line::Tiles(range) => row_key(range.start),
        }));
        self.rows.invalidate();
        self.cursor = self.cursor.min(self.photos.len().saturating_sub(1));
    }
    /// Puts the grid where picture `index` can be seen, for coming back from it.
    pub fn reveal(&mut self, index: usize) {
        self.cursor = index;
        let line = self.lines.iter().find_map(|line| match line {
            Line::Tiles(range) if range.contains(&index) => Some(range.start),
            _ => None,
        });
        if let Some(first) = line {
            self.rows.reveal(row_key(first));
        }
    }
    /// The picture above or below in the grid, which months interrupt.
    fn vertical(&self, down: bool) -> usize {
        let tiles: Vec<&Range<usize>> = self
            .lines
            .iter()
            .filter_map(|line| if let Line::Tiles(range) = line { Some(range) } else { None })
            .collect();
        let Some(at) = tiles.iter().position(|range| range.contains(&self.cursor)) else {
            return 0;
        };
        let column = self.cursor - tiles[at].start;
        let next = if down { at + 1 } else { at.wrapping_sub(1) };
        tiles
            .get(next)
            .map_or(self.cursor, |range| (range.start + column).min(range.end - 1))
    }
}

fn row_key(first: usize) -> String {
    format!("row/{first}")
}
fn tile_key(photo: &Photo) -> String {
    format!("photo/{}", photo.path.display())
}

pub fn view(m: &Photos) -> El<Photos> {
    let library = &m.library;
    m.thumbs.tick();
    let mut side = parts::sidebar(SIDEBAR);
    for (i, place) in library.places.iter().enumerate() {
        side = side.child(
            parts::place(place.glyph, place.name.clone(), None, i == library.here, move |m: &mut Photos| m.visit(i))
                // An opened folder may be called "Pictures" too.
                .key(format!("place/{i}")),
        );
    }
    let side = side
        .child(el::el().h(8.0))
        .child(parts::place(Icon::Add, "Open folder…", None, false, Photos::pick_folder));
    let title = TitleBar::new("Photos")
        .trailing(size_switch(library.size))
        .trailing(parts::rule().pad_x(0.0))
        .trailing(parts::tool(Icon::Refresh, "Look again (F5)", |m: &mut Photos| m.reload()))
        .trailing(parts::tool(Icon::Photo, "Open a picture (Ctrl+O)", Photos::pick_file));
    parts::page(&m.window, title, row().h_full().child(side).child(content(m).grow(1.0).min_w(0.0).h_full()))
}

fn size_switch(size: usize) -> El<Photos> {
    let step = |glyph, label: &'static str, to: Option<usize>| {
        let tool = parts::tool(glyph, label, move |m: &mut Photos| {
            if let Some(size) = to {
                m.library.size = size;
                m.library.arrange(&m.window, &m.thumbs);
            }
        });
        parts::enabled(tool, to.is_some())
    };
    row()
        .child(step(Icon::Remove, "Smaller", size.checked_sub(1)))
        .child(step(Icon::Add, "Larger", Some(size + 1).filter(|s| *s < SIZES.len())))
}

fn content(m: &Photos) -> El<Photos> {
    let library = &m.library;
    if library.photos.is_empty() {
        return if library.loading {
            // Reading a folder is quick: say so only when it isn't.
            el::el()
        } else {
            parts::empty(
                Icon::Images,
                "No pictures here",
                "Pictures saved to this folder show up here. Drop one on the window to open it.",
                Some(
                    Button::new("Open folder…")
                        .key("open-folder")
                        .kind(ButtonKind::Gray)
                        .on_press(Photos::pick_folder)
                        .build(),
                ),
            )
        };
    }
    el::variable_list("grid", &library.rows, |i| match &library.lines[i] {
        Line::Head => head(library),
        Line::Month(name, count) => row()
            .h(44.0)
            .pad_x(PAD)
            .gap(10.0)
            .align(Align::Center)
            .child(text(name.clone()).font(TextRole::Headline).role(Role::Heading).label(name.clone()))
            .child(text(count.to_string()).font(TextRole::Footnote).color(token::TERTIARY)),
        Line::Tiles(range) => row()
            .h(library.side + GAP)
            .pad_x(PAD)
            .gap(GAP)
            .children(range.clone().map(|index| tile(m, index))),
    })
    .w_full()
    .h_full()
    .on_key(keys)
}

fn head(library: &Library) -> El<Photos> {
    let count = library.photos.len();
    let name = library.place().map(|p| p.name.clone()).unwrap_or_default();
    let pictures = if count == 1 { "1 picture".into() } else { format!("{} pictures", grouped(count)) };
    col()
        .pad_x(PAD)
        .pad_y(8.0)
        .gap(2.0)
        .child(text(name.clone()).font(TextRole::Title1).role(Role::Heading).label(name))
        .child(text(pictures).color(token::SECONDARY))
}

/// 12045 as 12,045.
fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn tile(m: &Photos, index: usize) -> El<Photos> {
    let photo = &m.library.photos[index];
    let side = m.library.side;
    let path = photo.path.clone();
    let tile = el::el()
        .key(tile_key(photo))
        .size(side)
        .radius(6.0)
        .fill(token::FILL)
        .role(Role::Button)
        .label(photo.name())
        .on_press(move |m: &mut Photos| m.open_at(index))
        .on_context_menu(move |m: &mut Photos, x, y| m.menu = Some((path.clone(), (x, y))));
    match m.thumbs.get(&photo.path) {
        Small::Waiting => tile,
        Small::Ready(image) => tile.child(
            el::image(image)
                .key("small")
                .absolute(0.0, 0.0)
                .size(side)
                .radius(6.0)
                .transition(Transition::fade()),
        ),
        Small::Nothing => tile
            .align(Align::Center)
            .justify(Justify::Center)
            .child(el::icon(Icon::Photo).size(24.0).color(token::TERTIARY)),
    }
}

/// Puts the focus on the picture the arrows are on.
pub fn first(m: &mut Photos, tx: &mut Tx) -> Handled {
    let at = m.library.cursor;
    let Some(photo) = m.library.photos.get(at) else { return Handled::No };
    tx.focus(tile_key(photo));
    m.library.reveal(at);
    Handled::Yes
}

fn keys(m: &mut Photos, key: KeyCode, tx: &mut Tx) -> Handled {
    let library = &m.library;
    let last = library.photos.len().saturating_sub(1);
    let to = match key {
        KeyCode::LEFT => library.cursor.saturating_sub(1),
        KeyCode::RIGHT => (library.cursor + 1).min(last),
        KeyCode::UP => library.vertical(false),
        KeyCode::DOWN => library.vertical(true),
        KeyCode::HOME => 0,
        KeyCode::END => last,
        _ => return Handled::No,
    };
    let Some(photo) = library.photos.get(to) else { return Handled::No };
    tx.focus(tile_key(photo));
    m.library.reveal(to);
    Handled::Yes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn photo(name: &str, day: u64) -> Photo {
        Photo {
            path: name.into(),
            changed: SystemTime::UNIX_EPOCH + Duration::from_secs(day * 86_400),
            bytes: 1,
        }
    }

    #[test]
    fn months_start_a_new_row_and_every_picture_is_shown_once() {
        // 7 pictures in one "month", 3 in the next.
        let photos: Vec<Photo> = (0..10).rev().map(|d| photo(&d.to_string(), d)).collect();
        let month = |at: SystemTime| {
            let day = at.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() / 86_400;
            if day >= 3 { "new" } else { "old" }.to_owned()
        };
        let lines = lines(&photos, 4, month);
        assert_eq!(lines, [
            Line::Head,
            Line::Month("new".into(), 7),
            Line::Tiles(0..4),
            Line::Tiles(4..7),
            Line::Month("old".into(), 3),
            Line::Tiles(7..10),
        ]);
        let mut library = Library::new();
        (library.photos, library.lines, library.cursor) = (photos, lines, 3);
        // Down from the fourth column lands on the short row's end, then on the next month.
        library.cursor = library.vertical(true);
        assert_eq!(library.cursor, 6);
        library.cursor = library.vertical(true);
        assert_eq!(library.cursor, 9);
        assert_eq!(library.vertical(true), 9);
        assert_eq!(library.vertical(false), 6);
    }

    #[test]
    fn a_scan_finds_pictures_newest_first_and_only_goes_deep_when_asked() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("glaze-scan-{}", std::process::id()));
        std::fs::create_dir_all(root.join("inner"))?;
        for (name, day) in [("a.PNG", 3), ("b.jpg", 5), ("notes.txt", 9), ("inner/c.webp", 7)] {
            let file = std::fs::File::create(root.join(name))?;
            file.set_modified(photo("", day).changed)?;
        }
        let names = |deep| -> Vec<String> { scan(&root, deep).iter().map(Photo::name).collect() };
        assert_eq!(names(false), ["b.jpg", "a.PNG"]);
        assert_eq!(names(true), ["c.webp", "b.jpg", "a.PNG"]);
        std::fs::remove_dir_all(root)?;
        assert_eq!(grouped(1_204_500), "1,204,500");
        Ok(())
    }
}
