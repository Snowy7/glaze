//! The library: the pictures in one place, newest first, in months.
use crate::{
    app::{Message, Photos},
    grid::{self, Line, Month},
    narrow::{self, Rule},
    shapes::Shapes,
    thumbs::Small,
};
use glaze_app::{
    Handle, Window, files,
    glaze_ui::{
        TextRole,
        el::{self, Align, El, Justify, VirtualRows, col, icon, row, text, token},
        icons::Icon,
    },
    kit::{Button, ButtonKind, Menu, MenuItem, SearchField},
    parts::{self, TitleBar},
    picture, when,
    words,
};
use glaze_index::words::{File, Known, plain};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::UI::Shell::{
    FOLDERID_CameraRoll, FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Screenshots,
};

/// More than this and a folder is somebody's archive, not a library to scroll.
const MOST: usize = 60_000;
const SIDEBAR: f32 = 212.0;
/// The sidebar without names, for a window narrower than [`NARROW`].
const FOLDED: f32 = 66.0;
const NARROW: f32 = 620.0;
fn narrow(window: &Window) -> bool {
    window.size().0 < NARROW
}
/// The small pictures in the sidebar.
const COVER: f32 = 22.0;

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
    /// As the words read in it are kept.
    fn as_read(&self) -> File {
        File::new(self.path.clone(), self.bytes, self.changed)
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
    /// All that the file index knows of, on every drive. It has no folder of its own.
    everywhere: bool,
    /// Listed because many pictures are in it.
    found: bool,
}
impl Place {
    pub fn is_everywhere(&self) -> bool {
        self.everywhere
    }
    /// A folder the person chose.
    pub fn chosen(folder: PathBuf) -> Self {
        let name = folder.file_name().map_or_else(
            || folder.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        Self {
            glyph: Icon::Folder,
            name,
            folder,
            deep: true,
            everywhere: false,
            found: false,
        }
    }
    /// Whether a file is in this folder.
    fn holds(&self, path: &Path) -> bool {
        if self.deep { path.starts_with(&self.folder) } else { path.parent() == Some(&self.folder) }
    }
}

/// The places Windows and phones put pictures, without those this PC doesn't have. A drive that
/// takes long to say keeps its place: its pictures come when it answers.
pub fn places() -> Vec<Place> {
    use std::{sync::mpsc, time::{Duration, Instant}};
    let (asked, missing) = mpsc::channel();
    let ids = [FOLDERID_Pictures, FOLDERID_CameraRoll, FOLDERID_Screenshots, FOLDERID_Downloads, FOLDERID_Desktop];
    std::thread::spawn(move || ids.iter().try_for_each(|id| asked.send(files::known(id).is_none())));
    let until = Instant::now() + Duration::from_millis(300);
    let missing: Vec<bool> = ids
        .iter()
        .map(|_| missing.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap_or(false))
        .collect();
    [
        (Icon::Images, "Pictures", &FOLDERID_Pictures, true),
        (Icon::Camera, "Camera Roll", &FOLDERID_CameraRoll, true),
        (Icon::Desktop, "Screenshots", &FOLDERID_Screenshots, true),
        (Icon::Download, "Downloads", &FOLDERID_Downloads, false),
        (Icon::Apps, "Desktop", &FOLDERID_Desktop, false),
    ]
    .into_iter()
    .zip(missing)
    .filter(|(_, missing)| !missing)
    .filter_map(|((glyph, name, id, deep), _)| {
        Some(Place {
            glyph,
            name: name.into(),
            folder: files::meant(id)?,
            deep,
            everywhere: false,
            found: false,
        })
    })
    .chain(indexed().then(|| Place {
        glyph: Icon::Images,
        name: "Everything".into(),
        folder: PathBuf::new(),
        deep: true,
        everywhere: true,
        found: false,
    }))
    .collect()
}

/// Whether the file index is there to ask. It says so at once when it isn't.
fn indexed() -> bool {
    glaze_index::pipe::request(&glaze_index::Request::Status, 100).is_ok_and(|status| status.entries > 0)
}

/// Every picture and video of the person's on this PC, by the file index, handed over as they
/// come: the newest at once, the rest in a few goes. Small ones are icons. Stops when `wanted`
/// says so.
fn everywhere(without: &[PathBuf], wanted: impl Fn() -> bool, mut more: impl FnMut(Vec<Photo>)) -> anyhow::Result<()> {
    use std::time::{Duration, Instant};
    const PAGE: usize = 1000;
    const LEAST: u64 = 24 * 1024;
    /// The index looks through every folder for the first page, and may be busy just then.
    const PATIENCE: u32 = 20_000;
    const EVERY: Duration = Duration::from_millis(600);
    let endings: Vec<String> = picture::ENDINGS
        .iter()
        .chain(glaze_app::media::VIDEO)
        .filter(|ending| **ending != "ico")
        .map(|ending| (*ending).to_owned())
        .collect();
    let without: Vec<String> = without.iter().map(|folder| folder.to_string_lossy().into_owned()).collect();
    let (mut skip, mut found, mut shown) = (0, Vec::new(), None::<Instant>);
    while wanted() {
        let page = glaze_index::Request::Newest {
            endings: endings.clone(),
            least: LEAST,
            skip,
            limit: PAGE,
            without: without.clone(),
        };
        let page = glaze_index::pipe::request(&page, PATIENCE)?;
        let hits = page.hits.len();
        found.extend(page.hits.into_iter().map(|hit| Photo {
            changed: SystemTime::UNIX_EPOCH + Duration::from_secs(hit.modified.into()),
            bytes: hit.size,
            path: hit.path.into(),
        }));
        skip += PAGE;
        // An index from before `total` says it is over with a short page.
        let over = skip >= MOST || page.total.map_or(hits < PAGE, |total| skip >= total);
        if over || shown.is_none_or(|at| at.elapsed() >= EVERY) {
            more(std::mem::take(&mut found));
            shown = Some(Instant::now());
        }
        if over {
            break;
        }
    }
    Ok(())
}

/// The pictures in a folder, newest first. Folders it may not read, hidden files and links are
/// passed over.
pub fn scan(folder: &Path, deep: bool) -> Vec<Photo> {
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    let (mut found, mut folders) = (Vec::new(), vec![folder.to_owned()]);
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let (Ok(kind), Ok(meta)) = (entry.file_type(), entry.metadata()) else {
                continue;
            };
            if meta.file_attributes() & HIDDEN_OR_SYSTEM != 0 || kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                if deep {
                    folders.push(path);
                }
            } else if (picture::is_picture(&path) || video(&path))
                && let Ok(changed) = meta.modified()
            {
                found.push(Photo {
                    path,
                    changed,
                    bytes: meta.len(),
                });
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

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Filter {
    #[default]
    Pictures,
    Stars,
    Videos,
    Screenshots,
}
impl Filter {
    /// Whether a file belongs there, by its name alone.
    fn fits(self, photo: &Photo) -> bool {
        (self == Self::Videos) == video(&photo.path)
            && (self != Self::Screenshots || photo.name().to_lowercase().contains("screenshot"))
    }
}

/// How many pictures an entry of the sidebar has, and the newest of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    count: usize,
    cover: Option<PathBuf>,
}
impl Group {
    fn add(&mut self, photo: &Photo) {
        self.count += 1;
        self.cover.get_or_insert_with(|| photo.path.clone());
    }
}
/// What the sidebar says about each entry, from all that is known of the whole PC.
#[derive(Debug, Default, PartialEq)]
pub struct Overview {
    filters: [(Filter, Group); 4],
    folders: Vec<(PathBuf, Group)>,
}
impl Overview {
    /// Folders that get an entry of their own beside the usual ones.
    const FOUND: usize = 6;
    /// Fewer pictures than this in a folder aren't worth one.
    const LEAST: usize = 8;

    /// Goes through `photos`, the newest first. The folders with the most pictures directly in one
    /// of `places` come behind those.
    fn of(photos: &[Photo], places: &[Place], stars: &BTreeSet<PathBuf>) -> Self {
        let mut filters = [Filter::Pictures, Filter::Stars, Filter::Videos, Filter::Screenshots]
            .map(|filter| (filter, Group::default()));
        let mut usual: Vec<(PathBuf, Group)> =
            places.iter().filter(|place| !place.everywhere).map(|place| (place.folder.clone(), Group::default())).collect();
        let mut found = HashMap::<PathBuf, Group>::new();
        for photo in photos {
            for (filter, group) in &mut filters {
                if if *filter == Filter::Stars { stars.contains(&photo.path) } else { filter.fits(photo) } {
                    group.add(photo);
                }
            }
            let Some(folder) = photo.path.parent().filter(|_| !video(&photo.path)) else { continue };
            for (place, (_, group)) in places.iter().filter(|place| !place.everywhere).zip(&mut usual) {
                let Ok(inner) = folder.strip_prefix(&place.folder) else { continue };
                match inner.components().next() {
                    None => group.add(photo),
                    Some(first) => {
                        if place.deep {
                            group.add(photo);
                        }
                        let first = place.folder.join(first);
                        match found.get_mut(&first) {
                            Some(group) => group.add(photo),
                            None => found.entry(first).or_default().add(photo),
                        }
                    }
                }
            }
        }
        let mut found: Vec<_> = found
            .into_iter()
            .filter(|(folder, group)| group.count >= Self::LEAST && !usual.iter().any(|(known, _)| known == folder))
            .collect();
        found.sort_by(|a, b| b.1.count.cmp(&a.1.count).then_with(|| a.0.cmp(&b.0)));
        found.truncate(Self::FOUND);
        usual.extend(found);
        Self { filters, folders: usual }
    }
    fn filter(&self, filter: Filter) -> Option<&Group> {
        self.filters.iter().find(|(f, group)| *f == filter && group.count > 0).map(|(_, group)| group)
    }
    fn folder(&self, folder: &Path) -> Option<&Group> {
        self.folders.iter().find(|(f, group)| f == folder && group.count > 0).map(|(_, group)| group)
    }
}

pub fn video(path: &Path) -> bool {
    glaze_app::media::classify(path) == Some(glaze_app::media::Kind::Video)
}

pub const FAVORITES: &str = "photos-favorites.json";
pub const LEFT_OUT: &str = "photos-left-out.json";

/// The paths kept in one of Photos' files.
fn kept(name: &str) -> BTreeSet<PathBuf> {
    glaze_config::dir()
        .ok()
        .and_then(|dir| std::fs::read(dir.join(name)).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Pictures that were never read for the words in them: how many a search has met, and how many
/// of them were read since. A few are read at once, more when that is asked for: thousands take a
/// while.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Inside {
    asked: bool,
    unread: usize,
    read: usize,
}
impl Inside {
    fn reads(self) -> bool {
        self.asked || self.unread <= 100
    }
}

pub struct Library {
    pub history: bool,
    /// How far it is with looking for words inside pictures.
    pub inside: Inside,
    pub source: Arc<Vec<Photo>>,
    pub filter: Filter,
    /// What narrows that down further, and what else could.
    pub rules: Vec<Rule>,
    pub choices: Vec<(Rule, usize)>,
    pub selected: BTreeSet<usize>,
    /// Pressing a picture chooses it, even while none is chosen yet.
    pub selecting: bool,
    pub favorites: BTreeSet<PathBuf>,
    pub search: String,
    pub days: bool,
    pub bursts: HashMap<PathBuf, Vec<Photo>>,
    pub expanded: bool,
    pub dragging: bool,
    pub generation: u64,
    pub pending: bool,
    pub places: Vec<Place>,
    pub here: usize,
    pub photos: Vec<Photo>,
    /// The width over the height of each of those.
    pub aspects: Vec<f32>,
    pub shapes: Shapes,
    pub overview: Overview,
    pub loading: bool,
    /// It has taken long enough to say so.
    pub slow: bool,
    /// Why the pictures couldn't be looked up.
    pub failed: bool,
    /// Which scan is the current one.
    pub scan: u64,
    /// The same, for the scans themselves: an older one stops.
    latest: Arc<std::sync::atomic::AtomicU64>,
    /// Everything there is, to have it at once the next time.
    whole: Option<Arc<Vec<Photo>>>,
    /// Folders whose pictures "Everything" is without.
    pub left_out: BTreeSet<PathBuf>,
    /// Which of [`grid::SIZES`].
    pub size: usize,
    /// The picture the arrow keys are on.
    pub cursor: usize,
    /// What is shown next isn't the same pictures with more behind them.
    fresh: bool,
    /// The grid begins at its top the next time it is laid out.
    top: bool,
    pub lines: Vec<Line>,
    pub rows: VirtualRows,
    pub months: Vec<Month>,
    /// Which of them is in sight, and whether the grid has left its top.
    pub month: usize,
    pub down: bool,
    cancel: Arc<std::sync::atomic::AtomicBool>,
}
impl Library {
    pub fn new() -> Self {
        let places = places();
        let shapes = glaze_tweaks::palette::local_dir().ok().map(|dir| dir.join("photos-shapes.bin"));
        Self {
            // All of it, where the file index knows that.
            here: places.iter().position(|place| place.everywhere).unwrap_or(0),
            places,
            history: false,
            inside: Inside::default(),
            favorites: kept(FAVORITES),
            left_out: kept(LEFT_OUT),
            source: Arc::default(),
            filter: Filter::Pictures,
            rules: Vec::new(),
            choices: Vec::new(),
            selected: BTreeSet::new(),
            selecting: false,
            search: String::new(),
            days: false,
            bursts: HashMap::new(),
            expanded: false,
            dragging: false,
            generation: 0,
            pending: false,
            photos: Vec::new(),
            aspects: Vec::new(),
            shapes: Shapes::new(shapes),
            overview: Overview::default(),
            loading: false,
            slow: false,
            failed: false,
            scan: 0,
            latest: Arc::default(),
            whole: None,
            size: 1,
            cursor: 0,
            fresh: true,
            top: true,
            lines: Vec::new(),
            rows: VirtualRows::new(grid::SIZES[1]),
            months: Vec::new(),
            month: 0,
            down: false,
            cancel: Arc::default(),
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
    /// The place with every picture on this PC, while the file index runs.
    pub fn everything(&self) -> Option<usize> {
        self.places.iter().position(|place| place.everywhere)
    }
    pub fn copy_reading(&self, path: PathBuf, handle: &Handle<Message>, owner: isize) {
        handle.spawn("copy-history-text", move |h| {
            let result = (|| -> anyhow::Result<()> {
                let value = glaze_app::ocr::text(&glaze_app::ocr::quick(&picture::open(&path)?.image)?);
                anyhow::ensure!(!value.is_empty(), "No text found. Try a clearer picture.");
                picture::copy_text(windows::Win32::Foundation::HWND(owner as _), &value)
            })();
            h.send(match result {
                Ok(()) => Message::Say(Icon::Copy, "Copied text".into(), None),
                Err(e) => Message::Say(Icon::Warning, e.to_string(), None),
            });
        });
    }
    pub fn load(&mut self, handle: &Handle<Message>) {
        use std::sync::atomic::Ordering;
        let Some(place) = self.place().cloned() else { return };
        self.scan += 1;
        (self.loading, self.slow, self.failed) = (true, false, false);
        let scan_id = self.scan;
        self.latest.store(scan_id, Ordering::Relaxed);
        if !place.everywhere {
            return handle.spawn("glaze-scan", move |handle| {
                let photos = scan(&place.folder, place.deep);
                handle.send(Message::Scanned { scan: scan_id, first: true, photos: Some(photos), last: true });
            });
        }
        let known = self.whole.clone().filter(|_| self.source.is_empty());
        if let Some(whole) = &known {
            self.source = whole.clone();
            self.filter(handle);
        }
        let (latest, without) = (self.latest.clone(), self.left_out.iter().cloned().collect::<Vec<_>>());
        // What is there already is only replaced once all of the new is known.
        let whole = !self.source.is_empty();
        handle.spawn("glaze-scan", move |handle| {
            let wanted = || latest.load(Ordering::Relaxed) == scan_id;
            let (mut first, mut all) = (true, Vec::new());
            let result = everywhere(&without, wanted, |photos| {
                if whole {
                    all.extend(photos);
                } else {
                    let first = std::mem::take(&mut first);
                    handle.send(Message::Scanned { scan: scan_id, first, photos: Some(photos), last: false });
                }
            });
            if let Err(error) = &result {
                log::warn!("asking the file index for pictures: {error:#}");
            }
            let photos = match result {
                Ok(()) if whole => Some(all),
                Ok(()) => Some(Vec::new()),
                Err(_) => None,
            };
            handle.send(Message::Scanned { scan: scan_id, first: whole, photos, last: true });
        });
    }
    /// Takes what a scan has found so far; `first` begins anew, `None` is a failed scan.
    pub fn scanned(&mut self, first: bool, photos: Option<Vec<Photo>>, last: bool, handle: &Handle<Message>) {
        self.loading = !last;
        self.failed = photos.is_none() && self.source.is_empty();
        let Some(photos) = photos else { return };
        if first {
            // The same pictures as before are still there: nothing to move for.
            if *self.source == photos && !photos.is_empty() {
                self.remember(handle);
                return;
            }
            self.source = Arc::new(photos);
        } else if !photos.is_empty() {
            Arc::make_mut(&mut self.source).extend(photos);
        } else if !self.source.is_empty() {
            self.remember(handle);
            return;
        }
        if last {
            self.remember(handle);
        }
        self.fresh |= first;
        self.sift(handle);
    }
    /// Keeps the whole PC's pictures, and has the sidebar's entries counted. Without the file index
    /// that is done for the folder that is open.
    fn remember(&mut self, handle: &Handle<Message>) {
        if self.place().is_some_and(|place| place.everywhere) {
            self.whole = Some(self.source.clone());
        } else if self.everything().is_some() {
            return;
        }
        self.count(handle);
    }
    /// Has the sidebar's entries counted again.
    pub fn count(&self, handle: &Handle<Message>) {
        if self.whole.is_none() && self.everything().is_some() {
            return;
        }
        let (whole, stars) = (self.whole.as_ref().unwrap_or(&self.source).clone(), self.favorites.clone());
        // Those found the last time are looked for again.
        let usual: Vec<Place> = self.places.iter().filter(|place| !place.found).cloned().collect();
        handle.spawn("photo-places", move |handle| {
            handle.send(Message::Overview(Overview::of(&whole, &usual, &stars)));
        });
    }
    /// Takes what the sidebar says, with a line for each folder that was found.
    pub fn overlook(&mut self, overview: Overview) {
        for (folder, _) in &overview.folders {
            if !self.places.iter().any(|place| place.folder == *folder) {
                self.places.push(Place { found: true, ..Place::chosen(folder.clone()) });
            }
        }
        self.overview = overview;
    }
    /// Takes a folder's pictures out of "Everything", or back in.
    pub fn leave_out(&mut self, folder: PathBuf, handle: &Handle<Message>) {
        if self.left_out.remove(&folder) {
            // They have to be looked up again.
            self.whole = None;
            return self.load(handle);
        }
        Arc::make_mut(&mut self.source).retain(|photo| !photo.path.starts_with(&folder));
        // A folder in it needs no line of its own any more.
        self.left_out.retain(|inner| !inner.starts_with(&folder));
        self.left_out.insert(folder);
        self.remember(handle);
        self.deselect();
        self.sift(handle);
    }
    /// The folders a picture is in that can be left out, the nearest first, and how many of the
    /// pictures each has.
    pub fn folders_of(&self, path: &Path) -> Vec<(PathBuf, usize)> {
        // A drive and a person's own folder hold everything.
        let person = files::known(&windows::Win32::UI::Shell::FOLDERID_Profile);
        path.ancestors()
            .skip(1)
            .take_while(|folder| folder.parent().is_some() && person.as_deref().is_none_or(|p| !p.starts_with(folder)))
            .take(6)
            .map(|folder| (folder.to_owned(), self.source.iter().filter(|p| p.path.starts_with(folder)).count()))
            .collect()
    }
    pub fn filter(&mut self, handle: &Handle<Message>) {
        self.fresh = true;
        self.sift(handle);
    }
    /// Looks through what is known again, and stays where the grid is.
    pub fn sift(&mut self, handle: &Handle<Message>) {
        self.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        self.cancel = Arc::default();
        let cancel = self.cancel.clone();
        self.pending = false;
        self.generation += 1;
        let (generation, source, filter, query, stars) = (
            self.generation,
            self.source.clone(),
            self.filter,
            self.search.to_lowercase(),
            self.favorites.clone(),
        );
        let (history, rules) = (self.history, self.rules.clone());
        self.inside = Inside { asked: self.inside.asked && !query.is_empty(), ..Inside::default() };
        let asked = self.inside.asked;
        handle.spawn("filter-photos", move |h| {
            let mut photos = if filter == Filter::Stars {
                stars.iter().filter_map(|p| Photo::read(p).ok()).collect()
            } else {
                source.as_ref().clone()
            };
            if history {
                photos.truncate(100);
            }
            let phrase = Some(plain(&query)).filter(|phrase| phrase.chars().count() >= 3);
            let mut known = phrase.as_ref().map(|phrase| Known::new(None, phrase));
            let mut unread = Vec::new();
            photos.retain(|photo| {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return false;
                }
                if !history && !filter.fits(photo) {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                if photo.name().to_lowercase().contains(&query) {
                    return true;
                }
                let t = when::local(photo.changed);
                if format!("{:04}-{:02}-{:02} {}", t.wYear, t.wMonth, t.wDay, when::month(&t))
                    .to_lowercase()
                    .contains(&query)
                {
                    return true;
                }
                if video(&photo.path) {
                    return false;
                }
                let camera = |photo: &Photo| picture::metadata(&photo.path).ok()?.camera;
                if !history && query.len() >= 3 && camera(photo).is_some_and(|s| s.to_lowercase().contains(&query)) {
                    return true;
                }
                let Some(known) = &mut known else { return false };
                known.found(&photo.as_read()).unwrap_or_else(|| {
                    if words::readable(&photo.path, Some(photo.bytes)) {
                        unread.push(photo.as_read());
                    }
                    false
                })
            });
            let cancelled = || cancel.load(std::sync::atomic::Ordering::Relaxed);
            let show = |mut photos: Vec<Photo>, inside| {
                newest_first(&mut photos);
                let choices = narrow::narrow(&mut photos, &rules, SystemTime::now());
                if !cancelled() {
                    h.send(Message::Filtered(generation, photos, choices, inside));
                }
            };
            let mut inside = Inside { asked, unread: unread.len(), read: 0 };
            let Some(phrase) = phrase.filter(|_| inside.reads() && !unread.is_empty()) else { return show(photos, inside) };
            show(photos.clone(), inside);
            unread.sort_by_key(|file| std::cmp::Reverse(file.modified));
            let mut told = Instant::now();
            words::read_all(&unread, &cancelled, |file, words| {
                inside.read += 1;
                if words.is_some_and(|words| words.contains(&phrase)) {
                    photos.extend(Photo::read(&file.path));
                }
                // The grid is laid out again with each.
                if told.elapsed() > Duration::from_millis(400) || inside.read == inside.unread {
                    told = Instant::now();
                    show(photos.clone(), inside);
                }
                true
            });
        });
    }
    /// Shows these. More of the same behind what is there leaves the place in the grid and what
    /// is selected alone.
    pub fn set_results(&mut self, photos: Vec<Photo>) {
        self.bursts.clear();
        self.photos.clear();
        if std::mem::take(&mut self.fresh) {
            self.deselect();
            self.cursor = 0;
            self.top = true;
        }
        for p in photos {
            if !self.expanded
                && !video(&p.path)
                && let Some(first) = self.photos.last()
                && one_burst(first, &p)
            {
                self.bursts
                    .entry(first.path.clone())
                    .or_insert_with(|| vec![first.clone()])
                    .push(p);
            } else {
                self.photos.push(p);
            }
        }
        self.measure();
    }
    fn measure(&mut self) {
        self.aspects = self.photos.iter().map(|photo| self.shapes.of(photo)).collect();
    }
    /// The shapes of pictures became known.
    pub fn learn(&mut self, read: Vec<(u64, f32)>) {
        self.shapes.learn(read);
        self.measure();
    }
    /// These files are gone.
    pub fn forget(&mut self, gone: &[PathBuf]) {
        let gone: HashSet<&Path> = gone.iter().map(PathBuf::as_path).collect();
        let left = |photo: &Photo| !gone.contains(photo.path.as_path());
        self.photos.retain(left);
        self.measure();
        self.deselect();
        self.known(|_, photos| photos.retain(left));
    }
    /// These files are there again. [`Self::sift`] shows them.
    pub fn welcome(&mut self, back: &[Photo]) {
        let left_out = self.left_out.clone();
        self.known(|place, photos| {
            photos.retain(|photo| back.iter().all(|new| new.path != photo.path));
            photos.extend(back.iter().filter(|photo| match place {
                Some(place) => place.holds(&photo.path),
                None => !left_out.iter().any(|folder| photo.path.starts_with(folder)),
            }).cloned());
            newest_first(photos);
        });
    }
    /// Changes what is known without asking the drive or the index again: the pictures of the
    /// place that is open, and those of the whole PC, which have none.
    fn known(&mut self, change: impl Fn(Option<&Place>, &mut Vec<Photo>)) {
        let here = self.place().cloned();
        let whole = self.whole.take();
        // In "Everything" they are the same list.
        if here.as_ref().is_some_and(|place| place.everywhere) {
            drop(whole);
            change(None, Arc::make_mut(&mut self.source));
            self.whole = Some(self.source.clone());
        } else {
            change(here.as_ref(), Arc::make_mut(&mut self.source));
            self.whole = whole.map(|mut whole| {
                change(None, Arc::make_mut(&mut whole));
                whole
            });
        }
    }
    pub fn deselect(&mut self) {
        self.selected.clear();
        self.selecting = false;
    }
    /// Whether pressing a picture chooses it.
    pub fn selects(&self) -> bool {
        self.selecting || !self.selected.is_empty()
    }
    pub fn resize(&mut self, delta: i16, window: &Window) {
        let size = (self.size as i32 + delta.signum() as i32).clamp(0, 2) as usize;
        if size != self.size {
            self.size = size;
            self.arrange(window);
        }
    }
    /// Takes note of what is at the top now. Says whether that is another month.
    pub fn scrolled(&mut self) -> bool {
        let first = self.in_sight().map_or(0, |(_, picture)| picture);
        let month = self.months.partition_point(|month| month.first() <= first).saturating_sub(1);
        let (before, now) = ((self.month, self.down), (month, self.rows.top() > 0));
        (self.month, self.down) = now;
        before != now
    }
    pub fn focused(&self) -> Option<&Photo> {
        self.photos.get(self.selected.first().copied().unwrap_or(self.cursor))
    }
    pub fn chosen(&self) -> Vec<Photo> {
        self.selected
            .iter()
            .filter_map(|i| self.photos.get(*i).cloned())
            .collect()
    }
    pub fn burst(&self, index: usize) -> Option<Vec<Photo>> {
        self.bursts.get(&self.photos.get(index)?.path).cloned()
    }
    pub fn show_history(&mut self, dir: PathBuf) {
        self.places = vec![Place::chosen(dir)];
        self.history = true;
        self.expanded = true;
        self.days = true;
    }
    /// The width the pictures share.
    fn room(&self, window: &Window) -> f32 {
        let sidebar = match self.history {
            true => parts::SHEET_GAP,
            false if narrow(window) => FOLDED,
            false => SIDEBAR,
        } + parts::SHEET_GAP;
        let rail = if self.months.len() > 1 { grid::RAIL } else { grid::PAD };
        (window.size().0 - sidebar - grid::PAD - rail).max(grid::SIZES[0])
    }
    /// Lays the grid out again for new pictures, shapes or another width. The picture at the top
    /// stays there.
    pub fn arrange(&mut self, window: &Window) {
        let before = self.in_sight().map(|(line, picture)| (line.key(), picture));
        self.months = grid::months(&self.photos);
        let name: fn(&windows::Win32::Foundation::SYSTEMTIME) -> String = if self.days { when::date } else { when::month };
        let height = grid::SIZES[self.size];
        self.lines = grid::lines(&self.photos, &self.aspects, self.room(window), height, |at| name(&when::local(at)));
        self.cursor = self.cursor.min(self.photos.len().saturating_sub(1));
        let keys: Vec<String> = self.lines.iter().map(Line::key).collect();
        let to = if std::mem::take(&mut self.top) {
            keys.first().cloned()
        } else {
            // Rows that begin with other pictures now aren't the same rows.
            let lost = before.filter(|(key, _)| !keys.contains(key));
            lost.and_then(|(_, picture)| self.line_of(picture)).map(|line| keys[line].clone())
        };
        self.rows.set_rows(keys.into_iter().zip(self.lines.iter().map(Line::height)));
        if let Some(key) = to {
            self.rows.reveal(key);
        }
        self.scrolled();
    }
}

/// The row over the grid.
const TOOLS: f32 = 52.0;

pub fn view(m: &Photos) -> El<Photos> {
    let library = &m.library;
    m.thumbs.tick();
    m.small.tick();
    let title = TitleBar::new(if library.history { "Capture history" } else { "Photos" })
        .detail(what_is_shown(library))
        .trailing(parts::tool(Icon::Refresh, "Look again (F5)", Photos::reload))
        .trailing(parts::tool(Icon::Photo, "Open a picture (Ctrl+O)", Photos::pick_file));
    let bar = if library.selects() { with_chosen(m) } else { tools(m) };
    let mut body = col()
        .h_full()
        .min_w(0.)
        .grow(1.)
        .child(bar.h(TOOLS).align(Align::Center).pad_x(grid::PAD).gap(8.))
        .child(content(m).w_full().h(0.).grow(1.));
    if library.pending {
        body = body.child(
            el::el()
                .absolute(0., 0.)
                .key(format!("search/{}", library.generation))
                .on_timeout(Duration::from_millis(280), |m: &mut Photos| m.library.filter(&m.handle)),
        );
    }
    parts::page(
        &m.window,
        title,
        row()
            .h_full()
            .children((!library.history).then(|| sidebar(m)))
            .child(parts::sheet(body, !library.history)),
    )
}

/// The month in sight, or how many pictures there are while the first ones are.
fn what_is_shown(library: &Library) -> String {
    if library.down && let Some(month) = library.months.get(library.month) {
        return month.name().into();
    }
    let videos = library.filter == Filter::Videos;
    let (one, several) = if videos { ("video", "videos") } else { ("picture", "pictures") };
    // A burst is one tile.
    let stacked: usize = library.bursts.values().map(|burst| burst.len() - 1).sum();
    match (library.photos.len() + stacked, library.loading) {
        (0, true) => "Looking…".into(),
        (0, false) => String::new(),
        // More come in below.
        (n, true) => format!("{}…", parts::counted(n, one, several)),
        (n, false) => parts::counted(n, one, several),
    }
}

fn sidebar(m: &Photos) -> El<Photos> {
    let library = &m.library;
    let everything = library.everything();
    let folded = narrow(&m.window);
    let entry = |group: Option<&Group>, glyph: Icon, name: String, here: bool, press: Box<dyn Fn(&mut Photos)>| {
        let cover = group.and_then(|group| group.cover.as_ref()).map(|path| {
            let side = (COVER * m.window.scale()).ceil() as u32;
            m.small.get(path, (side, side))
        });
        let lead = match cover {
            Some(Small::Ready(image)) => el::image(image).size(COVER).radius(5.0),
            _ => row().size(COVER).align(Align::Center).justify(Justify::Center).child(
                icon(glyph).size(16.0).color(if here { token::ACCENT } else { token::SECONDARY }),
            ),
        };
        match folded {
            true => parts::place_folded(lead, name, here, press),
            false => parts::place_with(lead, name, group.map(|group| group.count), here, press),
        }
    };
    let mut side = parts::sidebar(if folded { FOLDED } else { SIDEBAR });
    for (filter, glyph, name) in [
        (Filter::Pictures, Icon::Images, "Everything"),
        (Filter::Stars, Icon::Heart, "Favorites"),
        (Filter::Screenshots, Icon::Desktop, "Screenshots"),
        (Filter::Videos, Icon::Video, "Videos"),
    ] {
        let all = filter == Filter::Pictures;
        if all && everything.is_none() {
            continue;
        }
        // Hearts are given and taken while the rest is counted now and then.
        let stars = (filter == Filter::Stars && !library.favorites.is_empty()).then(|| Group {
            count: library.favorites.len(),
            cover: library.overview.filter(filter).and_then(|group| group.cover.clone()),
        });
        side = side.child(entry(
            stars.as_ref().or(library.overview.filter(filter).filter(|_| filter != Filter::Stars)),
            glyph,
            name.into(),
            library.filter == filter && (!all || everything == Some(library.here)),
            // These are about the whole PC, where the file index knows it.
            Box::new(move |m: &mut Photos| {
                if let Some(at) = everything.filter(|at| *at != m.library.here) {
                    m.visit(at);
                }
                m.library.filter = filter;
                m.library.filter(&m.handle);
            }),
        ));
    }
    side = side.child(if folded { el::el().h(16.) } else { parts::heading("Folders") });
    // With the whole PC known, "Screenshots" above has that folder's pictures too.
    let twice = |place: &Place| everything.is_some() && place.name == "Screenshots";
    for (i, place) in library.places.iter().enumerate().filter(|(_, place)| !place.everywhere && !twice(place)) {
        let here = i == library.here && library.filter == Filter::Pictures;
        let group = library.overview.folder(&place.folder);
        // An opened folder may be called "Pictures" too.
        side = side.child(
            entry(group, place.glyph, place.name.clone(), here, Box::new(move |m: &mut Photos| m.visit(i)))
                .key(format!("place/{i}")),
        );
    }
    side = side.child(el::el().h(8.0)).child(entry(
        None,
        Icon::Add,
        "Open folder…".into(),
        false,
        Box::new(Photos::pick_folder),
    ));
    if everything.is_some() && !library.left_out.is_empty() {
        let group = Group { count: library.left_out.len(), cover: None };
        let open = Box::new(|m: &mut Photos| m.leaving = Some(Leaving::Back));
        side = side.child(
            entry(Some(&group), glaze_app::icons::EYE_OFF, "Left out".into(), false, open)
                .key("left-out")
                .tooltip("Folders whose pictures aren't shown"),
        );
    }
    side
}

/// What is looked for, how it is laid out, and the way to choose several.
fn tools(m: &Photos) -> El<Photos> {
    let library = &m.library;
    let search = SearchField::new("")
        .key("search")
        .placeholder(if m.window.size().0 < 760. { "Search" } else { "Search names, dates and words inside" })
        .value(library.search.clone())
        .on_input(|m: &mut Photos, value| {
            m.library.search = value.into();
            m.library.generation += 1;
            m.library.pending = true;
        })
        .accessory(narrow::chips(m))
        .build()
        .w(0.)
        .grow(1.);
    let open = |m: &mut Photos| m.laying_out = !m.laying_out;
    let choose = |m: &mut Photos| m.library.selecting = true;
    let (layout_button, select) = if narrow(&m.window) {
        (
            parts::tool(Icon::Grid, "View", open).key("view"),
            parts::enabled(parts::tool(Icon::Check, "Select", choose).key("select"), !library.photos.is_empty()),
        )
    } else {
        (
            Button::new("View").key("view").kind(ButtonKind::Gray).on_press(open).build(),
            Button::new("Select")
                .key("select")
                .kind(ButtonKind::Gray)
                .disabled(library.photos.is_empty())
                .on_press(choose)
                .build(),
        )
    };
    let layout = layout_button.overlay(m.laying_out.then(|| layout(library).overlay().align(Align::End)));
    row().child(search).children(look_inside(library.inside)).child(layout).child(select)
}

/// How the grid is laid out.
fn layout(library: &Library) -> Menu<Photos> {
    let mut menu = Menu::new().on_dismiss(|m: &mut Photos| m.laying_out = false).section("Size");
    // Ctrl and the wheel do the same.
    for (size, name) in ["Small", "Medium", "Large"].into_iter().enumerate() {
        menu = menu.item(MenuItem::new(name).radio(library.size == size).on_press(move |m: &mut Photos| {
            m.library.size = size;
            m.library.arrange(&m.window);
        }));
    }
    menu = menu.separator().section("Group by");
    for (days, name) in [(false, "Month"), (true, "Day")] {
        menu = menu.item(MenuItem::new(name).radio(library.days == days).on_press(move |m: &mut Photos| {
            m.library.days = days;
            m.library.arrange(&m.window);
        }));
    }
    menu.separator().item(MenuItem::new("Stack bursts").checked(!library.expanded).on_press(|m: &mut Photos| {
        m.library.expanded = !m.library.expanded;
        m.library.filter(&m.handle);
    }))
}

/// What can be done with the chosen pictures.
fn with_chosen(m: &Photos) -> El<Photos> {
    let library = &m.library;
    let n = library.selected.len();
    let chosen = || library.selected.iter().filter_map(|i| library.photos.get(*i));
    let pictures = n > 0 && !chosen().any(|photo| video(&photo.path));
    let stars = n > 0 && chosen().all(|photo| library.favorites.contains(&photo.path));
    let said = match n {
        _ if narrow(&m.window) => parts::count(n),
        0 => "Choose pictures".into(),
        n => format!("{} selected", parts::count(n)),
    };
    let star = parts::tool(
        Icon::Heart,
        if stars { "Remove from favorites" } else { "Add to favorites" },
        Photos::star_chosen,
    );
    row()
        .child(text(said).font(TextRole::Headline).min_w(0.).grow(1.))
        .children(
            (n == 2 && pictures).then(|| {
                Button::new("Compare").key("compare").kind(ButtonKind::Gray).on_press(Photos::compare).build()
            }),
        )
        .children((!library.history).then(|| parts::enabled(parts::chosen(star, stars), n > 0)))
        .child(parts::enabled(parts::tool(Icon::Download, "Save copies (Ctrl+S)", Photos::save_copy), pictures))
        .child(parts::enabled(
            parts::tool(Icon::Delete, "Move to the Recycle Bin (Delete)", Photos::delete_chosen),
            n > 0,
        ))
        .child(
            Button::new("All")
                .key("all")
                .kind(ButtonKind::Gray)
                .disabled(n == library.photos.len())
                .on_press(Photos::choose_all)
                .build()
                .tooltip("Choose all (Ctrl+A)"),
        )
        .child(
            Button::new("Done")
                .key("done")
                .on_press(|m: &mut Photos| m.library.deselect())
                .build()
                .tooltip("Back to all pictures (Esc)"),
        )
}

fn content(m: &Photos) -> El<Photos> {
    let library = &m.library;
    if !library.photos.is_empty() {
        return grid::view(m);
    }
    if library.history && !library.loading && library.search.is_empty() {
        return parts::empty(
            Icon::Camera,
            "No saved captures",
            "Save a screenshot or recording and refresh with F5.",
            None,
        );
    }
    if !library.search.is_empty() {
        return parts::empty(
            Icon::Search,
            "No matches",
            "Try another name, date, file type, camera or words inside.",
            (!library.rules.is_empty()).then(unfiltered),
        );
    }
    if !library.loading && !library.rules.is_empty() {
        return parts::empty(
            glaze_app::icons::FUNNEL,
            "Nothing fits the filter",
            "There are no such pictures here.",
            Some(unfiltered()),
        );
    }
    if library.loading {
        return grid::waiting(library, library.room(&m.window));
    }
    if library.failed {
        return parts::empty(
            Icon::Images,
            "Couldn't look through this PC",
            "The file index didn't answer. It may still be starting.",
            Some(Button::new("Try again").key("again").kind(ButtonKind::Gray).on_press(Photos::reload).build()),
        );
    }
    let (title, note) = match library.filter {
        Filter::Stars => ("No favorites yet", "Press the heart on a picture to keep it here."),
        Filter::Videos => ("No videos here", "Recordings and films show up here once there are some."),
        Filter::Screenshots => ("No screenshots yet", "Take one with Win+Shift+S."),
        Filter::Pictures => (
            "No pictures here",
            "Pictures saved to this folder show up here. Drop one on the window to open it.",
        ),
    };
    let open = Button::new("Open folder…").key("open-folder").kind(ButtonKind::Gray).on_press(Photos::pick_folder);
    parts::empty(Icon::Images, title, note, Some(open.build()))
}

/// Offers to look for the words inside pictures nobody read yet, and says how far that is.
fn look_inside(inside: Inside) -> Option<El<Photos>> {
    let Inside { unread, read, .. } = inside;
    if inside.reads() {
        let going = format!("Reading {} of {}…", parts::count(read), parts::count(unread));
        return (read < unread).then(|| text(going).font(TextRole::Footnote).color(token::SECONDARY));
    }
    let look = Button::new(format!("Look inside {}", parts::counted(unread, "picture", "pictures")))
        .key("look-inside")
        .kind(ButtonKind::Gray)
        .on_press(|m: &mut Photos| {
            m.library.inside.asked = true;
            m.library.sift(&m.handle);
        })
        .build();
    Some(look.tooltip("Looks for the words inside these pictures too. Each is read once, on this PC"))
}

fn unfiltered() -> El<Photos> {
    Button::new("Take the filter off").key("unfiltered").kind(ButtonKind::Gray).on_press(narrow::clear).build()
}

/// The end of a long path, which says the most.
fn ending(path: &Path) -> String {
    const MOST: usize = 44;
    let path = path.to_string_lossy();
    let n = path.chars().count();
    if n <= MOST { path.into_owned() } else { format!("…{}", path.chars().skip(n - MOST).collect::<String>()) }
}

/// The list of folders to leave out for a picture, or of those left out.
#[derive(Debug, Clone)]
pub enum Leaving {
    /// The folders to choose from, how many pictures each has, and where the picture's menu was.
    Out(Vec<(PathBuf, usize)>, (f32, f32)),
    Back,
}
pub fn leaving(m: &Photos) -> Option<el::Overlay<Photos>> {
    let mut menu = Menu::new().on_dismiss(|m: &mut Photos| m.leaving = None);
    let item = |name: String, folder: PathBuf, count: Option<usize>| {
        let item = MenuItem::new(name).icon(Icon::Folder).on_press(move |m: &mut Photos| m.leave_out(folder.clone()));
        match count {
            Some(count) => item.shortcut(parts::count(count)),
            None => item,
        }
    };
    let name = |folder: &Path| folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned();
    Some(match m.leaving.as_ref()? {
        Leaving::Out(folders, (x, y)) => {
            menu = menu.section("Leave out the pictures in");
            for (folder, count) in folders {
                menu = menu.item(item(name(folder), folder.clone(), Some(*count)));
            }
            menu.overlay().at(*x, *y)
        }
        Leaving::Back => {
            menu = menu.section("Show again");
            for folder in &m.library.left_out {
                menu = menu.item(item(ending(folder), folder.clone(), None));
            }
            menu.overlay().anchor("left-out")
        }
    })
}

/// Taken within a second of each other and named alike but for their numbers, as a camera does.
/// Different pictures that were copied at once share only the time.
fn one_burst(newer: &Photo, older: &Photo) -> bool {
    let words = |photo: &Photo| -> String {
        let name = photo.path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        name.chars().filter(|c| !c.is_ascii_digit() && !"() _-".contains(*c)).collect()
    };
    newer.changed.duration_since(older.changed).is_ok_and(|delta| delta.as_millis() <= 1000)
        && newer.path.parent() == older.path.parent()
        && words(newer) == words(older)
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
    fn burst_members_remain_accessible_and_expansion_is_reversible() {
        let mut library = Library::new();
        let photos = vec![photo("IMG_0013.jpg", 5), photo("IMG_0012.jpg", 5), photo("IMG_0011.jpg", 3)];
        library.set_results(photos.clone());
        assert_eq!(library.burst(0).unwrap(), photos[..2]);
        assert_eq!(library.photos.len(), 2);
        library.expanded = true;
        library.set_results(photos.clone());
        assert_eq!(library.photos, photos);

        // Copied in one go, these aren't one burst.
        library.expanded = false;
        let copied = vec![photo("lake.jpg", 5), photo("forest.jpg", 5)];
        library.set_results(copied.clone());
        assert_eq!(library.photos, copied);
    }

    #[test]
    fn more_pictures_leave_the_place_and_the_choice_alone() {
        let mut library = Library::new();
        library.set_results(vec![photo("a.jpg", 9), photo("b.jpg", 8)]);
        (library.cursor, library.top) = (1, false);
        library.selected.insert(1);
        library.set_results(vec![photo("a.jpg", 9), photo("b.jpg", 8), photo("c.jpg", 1)]);
        assert_eq!((library.photos.len(), library.cursor, library.top), (3, 1, false));
        assert_eq!(library.selected.len(), 1);
        // Another place or filter begins at the top, with nothing chosen.
        library.fresh = true;
        library.set_results(vec![photo("z.jpg", 9)]);
        assert_eq!((library.cursor, library.top, library.selected.len()), (0, true, 0));
    }

    #[test]
    fn deleted_pictures_leave_every_list_and_come_back_where_they_belong() {
        let mut library = Library::new();
        let everything = vec![photo(r"D:\a\3.jpg", 3), photo(r"D:\b\2.jpg", 2), photo(r"D:\a\1.jpg", 1)];
        library.places = vec![
            Place { everywhere: true, ..Place::chosen("".into()) },
            Place::chosen(r"D:\a".into()),
        ];
        let gone = [everything[1].clone(), everything[2].clone()];
        let paths = gone.clone().map(|photo| photo.path);
        for here in [0, 1] {
            library.here = here;
            let shown = if here == 0 { everything.clone() } else { vec![everything[0].clone(), everything[2].clone()] };
            library.source = Arc::new(shown.clone());
            library.whole = Some(Arc::new(everything.clone()));
            library.set_results(shown.clone());

            library.forget(&paths);
            assert_eq!(library.photos, everything[..1]);
            assert_eq!(library.source[..], everything[..1]);
            assert_eq!(library.whole.as_ref().unwrap()[..], everything[..1]);

            library.welcome(&gone);
            assert_eq!(*library.source, shown);
            assert_eq!(**library.whole.as_ref().unwrap(), everything);
        }
        // What is left out of "Everything" stays out of it.
        library.left_out.insert(r"D:\b".into());
        library.forget(&paths);
        library.welcome(&gone);
        assert_eq!(library.whole.unwrap().len(), 2);
    }

    #[test]
    fn a_picture_can_be_left_out_by_any_folder_it_is_in_but_the_drive() {
        let mut library = Library::new();
        library.source = Arc::new(vec![photo(r"D:\a\b\1.jpg", 2), photo(r"D:\a\2.jpg", 1), photo(r"D:\c\3.jpg", 1)]);
        assert_eq!(
            library.folders_of(Path::new(r"D:\a\b\1.jpg")),
            [(PathBuf::from(r"D:\a\b"), 1), (PathBuf::from(r"D:\a"), 2)]
        );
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
        Ok(())
    }
}
