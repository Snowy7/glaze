//! All disk access, process inspection and hashing stays on the measurement worker.
use super::*;
use anyhow::{Context, ensure};
use glaze_index::{Request, pipe};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    os::windows::fs::MetadataExt,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU64, AtomicUsize},
        mpsc,
    },
    time::{Duration, SystemTime},
};
use windows::{
    Win32::{
        Foundation::CloseHandle,
        System::{ProcessStatus::K32EnumProcesses, Threading::*},
        Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW},
        UI::Shell::*,
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

pub const DAY: u32 = 86400;
/// The most files whose contents are compared.
const DUPLICATES: usize = 150_000;
/// Folders can be 96 deep.
const STACK: usize = 8 << 20;
pub fn seconds(t: SystemTime) -> u32 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .min(u32::MAX as u64) as u32
}
pub fn kind(name: &str) -> usize {
    match name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" | "png" | "heic" | "raw" | "tiff" | "webp" | "gif" | "svg" | "avif"
        | "psd" => 0,
        "mp4" | "mkv" | "mov" | "webm" | "avi" | "m4v" | "wmv" => 1,
        "mp3" | "aac" | "flac" | "wav" | "ogg" | "m4a" => 2,
        "txt" | "pdf" | "doc" | "docx" | "odt" | "md" | "pptx" | "xlsx" | "csv" => 3,
        "rs" | "js" | "ts" | "tsx" | "html" | "css" | "py" | "cpp" | "cs" | "java" | "go"
        | "json" | "c" | "h" => 4,
        "zip" | "rar" | "7z" | "gz" | "tar" | "xz" | "iso" => 5,
        "msi" | "exe" | "msix" | "dll" | "appx" => 6,
        "sys" | "drv" | "efi" | "cat" => 7,
        _ => 8,
    }
}

fn lower(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().to_lowercase())
}
#[derive(Default)]
pub struct Guard {
    profile: PathBuf,
    protected: Vec<PathBuf>,
    running: Vec<PathBuf>,
    unknown: bool,
}
impl Guard {
    pub fn current() -> Self {
        let profile = lower(&PathBuf::from(
            std::env::var_os("USERPROFILE").unwrap_or_default(),
        ));
        let mut protected: Vec<_> = [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "ProgramData",
        ]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|p| lower(Path::new(&p)))
        .collect();
        for dir in ["APPDATA", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
        {
            protected.push(lower(&Path::new(&dir).join("glaze")));
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            protected.push(lower(dir));
        }
        let mut ids = vec![0u32; 16384];
        let mut bytes = 0;
        // SAFETY: buffers are sized in bytes for process IDs and UTF-16 units for image paths.
        let ok = unsafe { K32EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut bytes) };
        let unknown =
            !ok.as_bool() || bytes as usize >= ids.len() * 4 || profile.as_os_str().is_empty();
        let mut running = Vec::new();
        let mut buf = vec![0; 32768];
        for &pid in ids.iter().take(bytes as usize / 4) {
            // SAFETY: only query image names. Close each acquired process handle immediately.
            unsafe {
                let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                    continue;
                };
                let mut len = buf.len() as u32;
                let read = QueryFullProcessImageNameW(
                    h,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                );
                let _ = CloseHandle(h);
                if read.is_ok() {
                    running.push(PathBuf::from(
                        String::from_utf16_lossy(&buf[..len as usize]).to_lowercase(),
                    ));
                }
            }
        }
        Self {
            profile,
            protected,
            running,
            unknown,
        }
    }
    pub fn reason(&self, path: &str) -> Option<&'static str> {
        let p = lower(Path::new(path));
        if !p.is_absolute()
            || p.parent().is_none()
            || path.starts_with(['\\', '/'])
            || p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Some("Only local items below a drive root can be recycled");
        }
        if self.unknown {
            return Some("Couldn’t check running apps");
        }
        if self.profile.starts_with(&p)
            || (self.profile.parent().is_some_and(|u| p.starts_with(u))
                && !p.starts_with(&self.profile))
        {
            return Some("This is a profile root or another person’s folder");
        }
        let mut parts = p.iter().skip(2).filter_map(|s| s.to_str());
        let first = parts.next().unwrap_or("");
        if matches!(
            first,
            "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "system volume information"
                | "$recycle.bin"
                | "pagefile.sys"
                | "hiberfil.sys"
                | "swapfile.sys"
        ) || (first == "users"
            && (self.profile.as_os_str().is_empty() || !p.starts_with(&self.profile)))
            || self
                .protected
                .iter()
                .any(|dir| p.starts_with(dir) || dir.starts_with(&p))
            || p.iter().any(|s| s == "glaze")
        {
            return Some("Windows or Glaze needs this location");
        }
        if self.running.iter().any(|exe| exe.starts_with(&p)) {
            return Some("Close the running app first");
        }
        None
    }
    fn cache_running(&self, p: &str) -> bool {
        self.running
            .iter()
            .filter_map(|e| e.file_stem()?.to_str())
            .any(|stem| {
                p.split('\\').any(|s| {
                    s == stem
                        || s.strip_prefix('m') == Some(stem)
                        || s.strip_prefix(stem).is_some_and(|r| r.starts_with('-'))
                        || (stem == "msedge" && s == "edge")
                })
            })
    }
}

pub fn plain(p: &Path) -> Result<()> {
    let raw = p.to_string_lossy();
    ensure!(
        p.is_absolute() && !raw.starts_with(['\\', '/']),
        "Choose a local drive"
    );
    for part in p.ancestors() {
        let meta = fs::symlink_metadata(part)?;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Links and junctions are skipped"
        );
    }
    let full = fs::canonicalize(p)?;
    let expected = raw.replace('/', "\\");
    let expected = if shell::drive_root(&expected) {
        expected.as_str()
    } else {
        expected.trim_end_matches('\\')
    };
    ensure!(
        full.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .eq_ignore_ascii_case(expected),
        "Choose the original path"
    );
    Ok(())
}

/// How long the index may take, in milliseconds. It knows every drive, but reads what it knows
/// back from disk when nobody has asked for a while, and that can take ten seconds.
const PATIENCE: u32 = 45_000;
/// How long it has before the folders themselves are read as well.
const HEAD_START: Duration = Duration::from_millis(900);

fn indexed(root: &str) -> Option<Report> {
    let path = root.to_owned();
    let top = Request::Largest {
        path: path.clone(),
        limit: 64,
    };
    let largest = std::thread::spawn(move || pipe::request(&top, PATIENCE));
    let ask = Request::Tree {
        path,
        depth: 4,
        limit: 20,
    };
    let tree = pipe::request(&ask, PATIENCE).ok()?.tree?;
    if tree.entry.excluded || tree.entry.size == 0 && tree.entry.size_unknown {
        return None;
    }
    let largest = largest.join().ok().and_then(Result::ok);
    Some(Report {
        tree: Some(tree),
        largest: largest.map(|r| r.hits).unwrap_or_default(),
        ..Report::default()
    })
}

#[derive(Default)]
pub struct Report {
    pub tree: Option<SizeTree>,
    pub largest: Vec<Hit>,
    pub suggestions: Vec<Suggestion>,
    pub kinds: [u64; 9],
    #[cfg(test)]
    pub guard: Guard,
    pub space: Option<crate::model::DriveSpace>,
    pub bin: u64,
    pub scanned: bool,
    pub accessed: HashMap<String, u32>,
    pub note: String,
    pub blocked: HashMap<String, &'static str>,
    /// When it was complete; 0 while files are still being read.
    pub measured: u32,
}
/// Why something is suggested. The list groups by it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Reason {
    pub title: &'static str,
    /// The title for a single item.
    pub one: &'static str,
    pub note: &'static str,
    pub safe: bool,
}
const fn reason(title: &'static str, one: &'static str, note: &'static str, safe: bool) -> Reason {
    Reason {
        title,
        one,
        note,
        safe,
    }
}
pub const CACHES: Reason = reason("App caches", "App cache", "rebuilt automatically", true);
pub const PACKAGES: Reason = reason("Package caches", "Package cache", "downloaded again", true);
const TEMPORARY: Reason = reason("Temporary files", "Temporary", "over a week old", true);
const BUILDS: Reason = reason(
    "Inactive projects",
    "Inactive project",
    "rebuild or reinstall",
    false,
);
const CRASHES: Reason = reason("Crash reports", "Crash report", "only for debugging", false);
const EXTRACTED: Reason = reason(
    "Extracted archives",
    "Matching folder",
    "check extraction",
    false,
);
pub const DOWNLOADS: Reason = reason("Old downloads", "Old download", "keep if needed", false);
const VIDEOS: Reason = reason("Large videos", "Large video", "check your backup", false);
pub const UNTOUCHED: Reason = reason(
    "Untouched for a year",
    "Untouched for a year",
    "check first",
    false,
);
const COPIES: Reason = reason(
    "Duplicates",
    "Duplicate",
    "same contents as another file",
    false,
);
/// The reason with this title, for suggestions kept on disk.
pub fn reason_called(title: &str) -> Option<Reason> {
    [
        CACHES, PACKAGES, TEMPORARY, BUILDS, CRASHES, EXTRACTED, DOWNLOADS, VIDEOS, UNTOUCHED,
        COPIES,
    ]
    .into_iter()
    .find(|reason| reason.title == title)
}

#[derive(Clone)]
pub struct Suggestion {
    pub hit: Hit,
    pub reason: Reason,
    /// The file a duplicate is the same as.
    pub like: Option<String>,
}

/// Folders are read on up to this many threads, all below normal priority.
const THREADS: usize = 8;

/// Everything the threads find is shared, so it can be shown while they still read.
struct Scan<'a> {
    guard: Guard,
    now: u32,
    downloads: PathBuf,
    temp: PathBuf,
    count: AtomicUsize,
    stop: &'a AtomicBool,
    /// The index answered after all, so reading on would be for nothing.
    answered: AtomicBool,
    /// Files kept to look for duplicates among.
    kept: AtomicUsize,
    duplicates: bool,
    /// Threads that may still start.
    free: AtomicUsize,
    suggestions: Mutex<Vec<Suggestion>>,
    largest: Mutex<Vec<Hit>>,
    /// The smallest size that still gets among the largest.
    floor: AtomicU64,
    kinds: [AtomicU64; 9],
    same_size: Mutex<HashMap<u64, Vec<PathBuf>>>,
}

/// How many items the map holds in a folder, by how deep that folder is.
const WIDEST: [usize; 4] = [32, 14, 7, 4];

/// A folder of the map while it is read.
struct Live {
    depth: usize,
    /// What is finished in it.
    tree: Mutex<SizeTree>,
    /// The folders in it that are being read. Locked before `tree`.
    open: Mutex<Vec<Arc<Live>>>,
}

fn total(folder: &mut Hit, item: &Hit) {
    folder.modified = folder.modified.max(item.modified);
    folder.size += item.size;
    folder.files = folder.files.saturating_add(item.files);
    folder.size_unknown |= item.size_unknown;
}

/// Puts an item in a folder of the map, and what no longer fits among the rest.
fn place(tree: &mut SizeTree, depth: usize, item: SizeTree) {
    let Some(&limit) = WIDEST.get(depth) else {
        return;
    };
    if let Some(small) = keep(&mut tree.children, item, limit, |n| n.entry.size) {
        tree.remaining += 1;
        tree.remaining_bytes += small.entry.size;
    }
}

impl Live {
    fn new(folder: Hit, depth: usize) -> Self {
        Self {
            depth,
            tree: Mutex::new(leaf(folder)),
            open: Mutex::default(),
        }
    }
    fn add(&self, item: &Hit, branch: impl FnOnce() -> SizeTree) {
        let mut tree = self.tree.lock().unwrap();
        total(&mut tree.entry, item);
        if self.depth < WIDEST.len() {
            place(&mut tree, self.depth, branch());
        }
    }
    /// Something in here can't be read.
    fn unknown(&self) {
        self.tree.lock().unwrap().entry.size_unknown = true;
    }
    /// The finished folder as the map holds it.
    fn finish(&self, entry: Hit) -> SizeTree {
        let mut tree = self.tree.lock().unwrap();
        SizeTree {
            entry,
            children: std::mem::take(&mut tree.children),
            ..*tree
        }
    }
    fn close(&self, folder: &Arc<Self>, read: Option<&Hit>) {
        let mut open = self.open.lock().unwrap();
        open.retain(|f| !Arc::ptr_eq(f, folder));
        match read {
            Some(entry) => self.add(entry, || folder.finish(entry.clone())),
            None => self.unknown(),
        }
    }
    /// What is known by now. Folders that are still being read have an unknown size.
    fn so_far(&self) -> SizeTree {
        let open = self.open.lock().unwrap();
        let mut tree = self.tree.lock().unwrap().clone();
        for folder in open.iter() {
            let branch = folder.so_far();
            total(&mut tree.entry, &branch.entry);
            place(&mut tree, self.depth, branch);
        }
        tree.entry.size_unknown = true;
        tree
    }
}

/// Leave to run one more thread, given back when it ends.
struct Permit<'a>(&'a AtomicUsize);
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

fn found(path: &Path, directory: bool, modified: u32) -> Result<Hit> {
    let full = path.to_str().context("Unsupported name")?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(full);
    Ok(Hit {
        name: name.into(),
        path: full.into(),
        directory,
        size: 0,
        files: 0,
        modified,
        size_unknown: false,
        excluded: false,
    })
}
fn leaf(entry: Hit) -> SizeTree {
    SizeTree {
        entry,
        children: vec![],
        remaining: 0,
        remaining_bytes: 0,
    }
}
fn keep<T>(rows: &mut Vec<T>, item: T, limit: usize, size: impl Fn(&T) -> u64) -> Option<T> {
    if rows.len() == limit && size(rows.last()?) >= size(&item) {
        return Some(item);
    }
    let i = rows.partition_point(|x| size(x) >= size(&item));
    rows.insert(i, item);
    if rows.len() > limit { rows.pop() } else { None }
}

/// In a folder that programs keep for themselves, such as an editor's language servers: old files
/// there are still in use.
fn installed(path: &Path) -> bool {
    path.components().any(|part| {
        let name = part.as_os_str().to_string_lossy();
        name.starts_with('.')
            || name.eq_ignore_ascii_case("appdata")
            || name.eq_ignore_ascii_case("node_modules")
    })
}

fn project(dir: &Path) -> bool {
    [
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "build.gradle",
        "pom.xml",
        "global.json",
        "CMakeLists.txt",
    ]
    .iter()
    .any(|name| dir.join(name).is_file())
        || fs::read_dir(dir).is_ok_and(|files| {
            files.flatten().any(|e| {
                matches!(
                    e.path().extension().and_then(|s| s.to_str()),
                    Some("csproj" | "sln" | "fsproj")
                )
            })
        })
}

impl Scan<'_> {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.answered.load(Ordering::Relaxed)
    }
    /// What is found by now, with the safe suggestions first.
    fn report(&self, tree: SizeTree) -> Report {
        let mut suggestions = self.suggestions.lock().unwrap().clone();
        suggestions.sort_by_key(|s| !s.reason.safe);
        Report {
            tree: Some(tree),
            largest: self.largest.lock().unwrap().clone(),
            suggestions,
            kinds: std::array::from_fn(|k| self.kinds[k].load(Ordering::Relaxed)),
            scanned: true,
            ..Report::default()
        }
    }
    fn offer(&self, hit: &Hit, reason: Reason, like: Option<String>) {
        if hit.size > 0 && !hit.size_unknown && self.guard.reason(&hit.path).is_none() {
            let suggestion = Suggestion {
                hit: hit.clone(),
                reason,
                like,
            };
            keep(
                &mut self.suggestions.lock().unwrap(),
                suggestion,
                256,
                |s| s.hit.size,
            );
        }
    }
    fn suggest(&self, h: &Hit, latest: u32, parent_project: bool) {
        let path = Path::new(&h.path);
        let p_path = lower(path);
        let p = p_path.to_string_lossy();
        let age = self.now.saturating_sub(latest) / DAY;
        let name = h.name.to_ascii_lowercase();
        let k = kind(&name);
        let reason = if h.directory {
            if [
                r"\.npm\_cacache",
                r"\npm-cache",
                r"\pnpm\store",
                r"\pnpm-store",
                r"\.bun\install\cache",
                r"\.cargo\registry\cache",
                r"\.cargo\registry\src",
                r"\pip\cache",
                r"\.nuget\packages",
                r"\.gradle\caches",
            ]
            .iter()
            .any(|s| p.ends_with(s))
            {
                PACKAGES
            } else if matches!(
                name.as_str(),
                "cache" | "code cache" | "gpucache" | "cache2" | "shadercache"
            ) && p.contains(r"\appdata\")
                && !self.guard.cache_running(&p)
            {
                CACHES
            } else if parent_project && age >= 60 {
                BUILDS
            } else {
                return;
            }
        } else if age > 7 && p_path.starts_with(&self.temp) {
            TEMPORARY
        } else if name.ends_with(".dmp") || name.ends_with(".mdmp") {
            CRASHES
        } else if k == 5 && path.with_extension("").is_dir() {
            EXTRACTED
        } else if p_path.starts_with(&self.downloads)
            && (k == 5
                || name.ends_with(".msi")
                || name.ends_with(".exe")
                || name.ends_with(".msix"))
            && age > 30
        {
            DOWNLOADS
        } else if k == 1 && h.size >= 500_000_000 {
            VIDEOS
        } else if age >= 365
            && h.size >= 10_000_000
            && !installed(path)
            && fs::symlink_metadata(path)
                .and_then(|m| m.accessed())
                .is_ok_and(|t| self.now.saturating_sub(seconds(t)) / DAY >= 365)
        {
            UNTOUCHED
        } else {
            return;
        };
        self.offer(h, reason, None);
    }

    /// `m` comes from the listing of the folder above: asking for each file by itself makes a
    /// whole drive take many minutes. `around` is the closest folder that the map shows.
    fn visit(&self, path: &Path, m: &fs::Metadata, depth: usize, around: &Live) -> Result<Hit> {
        ensure!(!self.stopped(), "Canceled");
        ensure!(
            m.file_attributes() & 0x400 == 0 && depth < 96,
            "Skipped link or deep folder"
        );
        let modified = m.modified().map(seconds).unwrap_or(self.now);
        let mut h = found(path, m.is_dir(), modified)?;
        if m.is_dir() {
            if depth > WIDEST.len() {
                return self.folder(path, h, depth, around);
            }
            let live = Arc::new(Live::new(h.clone(), depth));
            around.open.lock().unwrap().push(live.clone());
            let read = self.folder(path, h, depth, &live);
            around.close(&live, read.as_ref().ok());
            return read;
        }
        h.files = 1;
        h.size = m.len();
        self.count.fetch_add(1, Ordering::Relaxed);
        self.kinds[kind(&h.name)].fetch_add(h.size, Ordering::Relaxed);
        if h.size > self.floor.load(Ordering::Relaxed) {
            let mut largest = self.largest.lock().unwrap();
            if keep(&mut largest, h.clone(), 64, |e| e.size).is_some() {
                self.floor
                    .store(largest.last().map_or(0, |e| e.size), Ordering::Relaxed);
            }
        }
        if self.duplicates
            && h.size > 0
            && m.file_attributes() & (0x1000 | 0x40000 | 0x400000) == 0
            && self.kept.fetch_add(1, Ordering::Relaxed) < DUPLICATES
        {
            let mut same = self.same_size.lock().unwrap();
            same.entry(h.size).or_default().push(path.into());
        }
        self.suggest(&h, modified, false);
        around.add(&h, || leaf(h.clone()));
        Ok(h)
    }

    /// Reads what is in the folder `h`. `live` is that folder, or the closest one the map shows.
    fn folder(&self, path: &Path, mut h: Hit, depth: usize, live: &Live) -> Result<Hit> {
        let mut builds = Vec::new();
        let mut add = |item: Result<Hit>| {
            let Ok(item) = item else {
                h.size_unknown = true;
                live.unknown();
                return;
            };
            total(&mut h, &item);
            if item.directory
                && matches!(
                    item.name.to_ascii_lowercase().as_str(),
                    "node_modules" | "target" | "bin" | "obj" | ".next" | "dist"
                )
            {
                builds.push(item);
            }
        };
        // Nearly every suggestion is in the person's own folder, so read that first, with every
        // thread, and the rest of the drive after it.
        let leads = |child: &Path| self.guard.profile.starts_with(lower(child));
        let listing = fs::read_dir(path)?;
        let listing: Box<dyn Iterator<Item = _>> = if leads(path) {
            let mut listing: Vec<_> = listing.collect();
            listing.sort_by_key(|e| !e.as_ref().is_ok_and(|e| leads(&e.path())));
            Box::new(listing.into_iter())
        } else {
            Box::new(listing)
        };
        std::thread::scope(|scope| -> Result<()> {
            let mut others = Vec::new();
            for entry in listing {
                ensure!(!self.stopped(), "Canceled");
                let Ok(e) = entry else {
                    add(Err(anyhow::anyhow!("unreadable")));
                    continue;
                };
                // A link or junction takes no space here, and what it points to is measured there.
                if e.file_type().is_ok_and(|t| t.is_symlink()) {
                    continue;
                }
                let (child, m) = (e.path(), e.metadata());
                let m = match m {
                    Ok(m) if !e.file_name().eq_ignore_ascii_case("$Recycle.Bin") => m,
                    _ => {
                        add(Err(anyhow::anyhow!("not measured")));
                        continue;
                    }
                };
                if m.is_dir()
                    && !leads(&child)
                    && let Some(permit) = self.permit()
                {
                    others.push(std::thread::Builder::new().stack_size(STACK).spawn_scoped(
                        scope,
                        move || {
                            let _permit = permit;
                            background();
                            self.visit(&child, &m, depth + 1, live)
                        },
                    )?);
                } else {
                    add(self.visit(&child, &m, depth + 1, live));
                }
            }
            for other in others {
                add(other.join().map_err(|_| anyhow::anyhow!("Scan stopped"))?);
            }
            Ok(())
        })?;
        if !builds.is_empty() && !h.size_unknown && !installed(path) && project(path) {
            for b in builds {
                self.suggest(&b, h.modified, true);
            }
        }
        self.suggest(&h, h.modified, false);
        Ok(h)
    }

    fn permit(&self) -> Option<Permit<'_>> {
        self.free
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .ok()
            .map(|_| Permit(&self.free))
    }

    fn duplicates(&self) -> Result<()> {
        let groups = std::mem::take(&mut *self.same_size.lock().unwrap());
        self.count.store(0, Ordering::Relaxed);
        for (size, paths) in groups.into_iter().filter(|(_, g)| g.len() > 1) {
            let mut prefixes: HashMap<_, Vec<_>> = HashMap::new();
            for path in paths {
                ensure!(!self.stop.load(Ordering::Relaxed), "Canceled");
                if let Ok(hash) = digest(&path, 65536, self.stop) {
                    prefixes.entry(hash).or_default().push(path);
                }
                self.count.fetch_add(1, Ordering::Relaxed);
            }
            for group in prefixes.into_values().filter(|g| g.len() > 1) {
                let mut seen: HashMap<[u8; 32], String> = HashMap::new();
                for path in group {
                    ensure!(!self.stop.load(Ordering::Relaxed), "Canceled");
                    let Ok(hash) = digest(&path, size, self.stop) else {
                        continue;
                    };
                    if let Some(original) = seen.get(&hash) {
                        let modified = fs::symlink_metadata(&path)?
                            .modified()
                            .map(seconds)
                            .unwrap_or(0);
                        let hit = Hit {
                            path: path.to_string_lossy().into(),
                            name: path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into(),
                            size,
                            modified,
                            directory: false,
                            files: 1,
                            excluded: false,
                            size_unknown: false,
                        };
                        let label = Path::new(original)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(original.as_str());
                        self.offer(&hit, COPIES, Some(label.into()));
                    } else {
                        seen.insert(hash, path.display().to_string());
                    }
                }
            }
        }
        Ok(())
    }
}

fn digest(path: &Path, limit: u64, stop: &AtomicBool) -> Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    plain(path)?;
    let mut input = fs::File::open(path)?.take(limit);
    let mut sha = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        ensure!(!stop.load(Ordering::Relaxed), "Canceled");
        let n = input.read(&mut buf)?;
        if n == 0 {
            return Ok(sha.finalize().into());
        }
        sha.update(&buf[..n]);
    }
}

/// Called on this module's own threads, which end with their measurement.
pub fn background() {
    // SAFETY: lower only this disposable worker's priority.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// The space on the drive of `root`, and in the person's Recycle Bin.
fn space(root: &str) -> (Option<crate::model::DriveSpace>, u64) {
    let space = shell::drive_space(root);
    let mut bin = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: ask for the current person's bin across all drives, as in the Empty dialog.
    let bin = match unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut bin) } {
        Ok(()) => bin.i64Size.max(0) as u64,
        Err(_) => 0,
    };
    (space, bin)
}

/// A kept `report` with what is only true now: the drive's space, when its items were last
/// opened and which of them can't be cleared.
pub fn described(root: &str, mut report: Report, stop: &AtomicBool) -> Report {
    let guard = Guard::current();
    (report.space, report.bin) = space(root);
    if let Some(tree) = &report.tree {
        times(tree, &mut report.accessed, stop, &guard, &mut report.blocked);
    }
    for h in &report.largest {
        if let Some(reason) = guard.reason(&h.path) {
            report.blocked.insert(h.path.clone(), reason);
        }
    }
    report
}

/// A drive as the list of places shows it.
pub struct Drive {
    pub path: String,
    pub label: String,
}

/// The drives there is something to clear on: not a disc or a server.
pub fn drives() -> Vec<Drive> {
    let paths = shell::drives().into_iter();
    // SAFETY: a query with a terminated string that outlives it. 2 is removable, 3 is fixed.
    let paths = paths.filter(|path| matches!(unsafe { GetDriveTypeW(&HSTRING::from(path.as_str())) }, 2 | 3));
    paths
        .filter_map(|path| {
            let space = shell::drive_space(&path)?;
            let mut name = [0; 64];
            // SAFETY: both strings outlive the call, which is given the buffer's length.
            let named = unsafe {
                GetVolumeInformationW(&HSTRING::from(path.as_str()), Some(&mut name), None, None, None, None)
            };
            let name = String::from_utf16_lossy(&name);
            let name = name.trim_end_matches('\0');
            let name = if named.is_err() || name.is_empty() { "Local Disk" } else { name };
            let letter = path.trim_end_matches('\\');
            Some(Drive {
                label: format!("{name} ({letter})  ·  {}", space.label()),
                path,
            })
        })
        .collect()
}

pub fn measure(root: &str, mode: Mode, stop: &AtomicBool, send: &dyn Fn(Update)) -> Result<Report> {
    background();
    plain(Path::new(root))?;
    let index = matches!(mode, Mode::Map | Mode::Check).then(|| {
        let (answer, index) = mpsc::channel();
        let root = root.to_owned();
        std::thread::spawn(move || answer.send(indexed(&root)));
        index
    });
    let guard = Guard::current();
    let (space, bin) = space(root);
    // What has been looked up for the map, kept from one update to the next.
    let (mut accessed, mut blocked) = (HashMap::new(), HashMap::new());
    let mut complete = |mut report: Report, guard: &Guard| {
        if let Some(tree) = &report.tree {
            times(tree, &mut accessed, stop, guard, &mut blocked);
        }
        for h in &report.largest {
            if let Some(reason) = guard.reason(&h.path) {
                blocked.insert(h.path.clone(), reason);
            }
        }
        report.measured = seconds(SystemTime::now());
        report.accessed = accessed.clone();
        report.blocked = blocked.clone();
        (report.space, report.bin) = (space, bin);
        report
    };
    // Only checking: the person has a map already, so there is no hurry and no reading instead.
    let patience = if mode == Mode::Check {
        Duration::from_millis(PATIENCE.into())
    } else {
        HEAD_START
    };
    let known = index
        .as_ref()
        .and_then(|index| index.recv_timeout(patience).ok()?);
    if let Some(report) = known {
        return Ok(complete(tallied(report), &guard));
    }
    ensure!(mode != Mode::Check, "The index doesn’t know this folder");

    let norm = |p: PathBuf| {
        let p = fs::canonicalize(&p)
            .map(|c| PathBuf::from(c.to_string_lossy().trim_start_matches(r"\\?\")))
            .unwrap_or(p);
        lower(&p)
    };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(THREADS));
    let scan = Scan {
        guard,
        now: seconds(SystemTime::now()),
        downloads: shell::known_folder(&FOLDERID_Downloads)
            .map(|p| norm(PathBuf::from(p)))
            .unwrap_or_else(|| PathBuf::from(r"?:\")),
        temp: norm(std::env::temp_dir()),
        count: AtomicUsize::new(0),
        stop,
        answered: AtomicBool::new(false),
        kept: AtomicUsize::new(0),
        duplicates: mode == Mode::Duplicates,
        free: AtomicUsize::new(threads - 1),
        suggestions: Mutex::default(),
        largest: Mutex::default(),
        floor: AtomicU64::new(0),
        kinds: Default::default(),
        same_size: Mutex::default(),
    };
    let top = found(Path::new(root), true, 0)?;
    let live = Live::new(top.clone(), 0);
    let caller = std::thread::current();
    let read = std::thread::scope(|scope| {
        let (scan, live) = (&scan, &live);
        let worker =
            std::thread::Builder::new()
                .stack_size(STACK)
                .spawn_scoped(scope, move || {
                    background();
                    let read = scan.folder(Path::new(root), top, 0, live);
                    let read = read.and_then(|h| {
                        if scan.duplicates {
                            scan.duplicates()?;
                        }
                        Ok(h)
                    });
                    caller.unpark();
                    read
                })?;
        // Soon at first, then seldom enough to read rows between two updates.
        let (mut sent, mut wait) = (Instant::now(), Duration::from_millis(300));
        while !worker.is_finished() {
            if let Some(Ok(Some(report))) = index.as_ref().map(|index| index.try_recv()) {
                scan.answered.store(true, Ordering::Relaxed);
                return Ok(Err(report));
            }
            send(Update::Progress(scan.count.load(Ordering::Relaxed)));
            if sent.elapsed() > wait {
                let report = complete(scan.report(live.so_far()), &scan.guard);
                send(Update::Partial(Box::new(report)));
                (sent, wait) = (Instant::now(), Duration::from_secs(1));
            }
            std::thread::park_timeout(Duration::from_millis(150));
        }
        let read = worker.join().map_err(|_| anyhow::anyhow!("Scan stopped"))?;
        read.map(Ok)
    })?;
    let mut report = match read {
        Ok(entry) => complete(scan.report(live.finish(entry)), &scan.guard),
        Err(known) => complete(tallied(known), &scan.guard),
    };
    if scan.kept.load(Ordering::Relaxed) > DUPLICATES {
        report.note = "Compared the first 150,000 files. Zoom in for more.".into();
    }
    Ok(report)
}

/// The index doesn't count kinds, so add up the files that its map names.
pub fn tallied(mut report: Report) -> Report {
    fn tally(n: &SizeTree, kinds: &mut [u64; 9]) {
        if !n.entry.directory {
            kinds[kind(&n.entry.name)] += n.entry.size;
        }
        for c in &n.children {
            tally(c, kinds);
        }
    }
    if let Some(tree) = &report.tree {
        tally(tree, &mut report.kinds);
    }
    report
}

/// When each item of the map was last opened, and why it can't be cleared. What is known already
/// isn't looked up again.
fn times(
    n: &SizeTree,
    accessed: &mut HashMap<String, u32>,
    stop: &AtomicBool,
    guard: &Guard,
    blocked: &mut HashMap<String, &'static str>,
) {
    if stop.load(Ordering::Relaxed) {
        return;
    }
    if !accessed.contains_key(&n.entry.path) {
        if let Some(reason) = guard.reason(&n.entry.path) {
            blocked.insert(n.entry.path.clone(), reason);
        }
        if let Ok(m) = fs::symlink_metadata(&n.entry.path)
            && let Ok(t) = m.accessed()
        {
            accessed.insert(n.entry.path.clone(), seconds(t));
        }
    }
    for child in &n.children {
        times(child, accessed, stop, guard, blocked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_skips_junctions_and_guard_blocks_protected_and_running_locations() -> Result<()> {
        let root = std::env::temp_dir().join(format!("glaze-storage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let real = root.join("real");
        let target = root.join("outside");
        fs::create_dir_all(&real)?;
        fs::create_dir_all(&target)?;
        fs::write(real.join("inside.bin"), vec![1u8; 4096])?;
        fs::write(target.join("big.bin"), vec![2u8; 900_000])?;
        let link = real.join("link");
        let status = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                link.to_str().unwrap(),
                target.to_str().unwrap(),
            ])
            .output()?;
        assert!(status.status.success(), "mklink /J failed");
        let stop = AtomicBool::new(false);
        let report = measure(real.to_str().unwrap(), Mode::Scan, &stop, &|_| {})?;
        assert_eq!(
            report.tree.as_ref().unwrap().entry.size,
            4096,
            "junction target bytes must never be counted"
        );
        assert!(
            !report.tree.as_ref().unwrap().entry.size_unknown,
            "a folder with links in it can still be cleared"
        );
        assert!(plain(&link).is_err(), "junction itself must be rejected");
        let guard = Guard::current();
        let exe = std::env::current_exe()?;
        assert!(guard.reason(exe.to_str().unwrap()).is_some());
        assert!(
            guard
                .reason(exe.parent().unwrap().to_str().unwrap())
                .is_some()
        );
        if let Ok(profile) = std::env::var("USERPROFILE") {
            assert!(guard.reason(&profile).is_some());
        }
        for p in [
            r"C:\",
            r"C:\Windows",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\ProgramData",
            r"C:\pagefile.sys",
            r"C:\hiberfil.sys",
            r"\\server\share\file.txt",
            r"C:\Users\me\..\Windows",
        ] {
            assert!(guard.reason(p).is_some(), "{p}");
        }
        // Remove the junction directory entry (not target) before cleaning up.
        fs::remove_dir(&link)?;
        fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_folder_shows_what_is_read_before_it_is_complete() {
        let hit = |name: &str, directory, size| Hit {
            size,
            files: !directory as u32,
            ..found(Path::new(name), directory, 1).unwrap()
        };
        let root = Live::new(hit(r"C:\", true, 0), 0);
        let file = |live: &Live, name: &str, size| {
            let item = hit(name, false, size);
            live.add(&item, || leaf(item.clone()));
        };
        file(&root, r"C:\big.iso", 50);
        let users = Arc::new(Live::new(hit(r"C:\Users", true, 0), 1));
        root.open.lock().unwrap().push(users.clone());
        file(&users, r"C:\Users\film.mp4", 70);
        // Folders that are still being read show too, at the size they have by now.
        let tree = root.so_far();
        assert_eq!((tree.entry.size, tree.entry.files), (120, 2));
        let shown = tree.children.iter().map(|c| (c.entry.name.as_str(), c.entry.size));
        let shown: Vec<_> = shown.collect();
        assert_eq!(shown, [("Users", 70), ("big.iso", 50)]);
        assert!(tree.children[0].entry.size_unknown && !tree.children[1].entry.size_unknown);
        // Finished, it counts once and its size is certain.
        root.close(&users, Some(&hit(r"C:\Users", true, 70)));
        let tree = root.so_far();
        assert_eq!(tree.entry.size, 120);
        assert_eq!(tree.children[0].children.len(), 1);
        assert!(!tree.children[0].entry.size_unknown);
        // More than fits goes with the smaller ones, and no byte is lost.
        for i in 0..40 {
            file(&root, &format!(r"C:\{i}.bin"), 1);
        }
        let tree = root.so_far();
        assert_eq!((tree.children.len(), tree.remaining), (32, 10));
        let shown: u64 = tree.children.iter().map(|c| c.entry.size).sum();
        assert_eq!(shown + tree.remaining_bytes, tree.entry.size);
    }

    #[test]
    fn a_programs_own_folder_is_no_project() {
        for path in [
            r"C:\Users\me\AppData\Local\Zed\languages\eslint",
            r"C:\Users\me\.vscode\extensions\tool",
            r"D:\code\site\node_modules\package",
        ] {
            assert!(installed(Path::new(path)), "{path}");
        }
        assert!(!installed(Path::new(r"D:\code\site")));
    }

    #[test]
    fn scan_counts_real_bytes_and_checks_both_hash_passes() -> Result<()> {
        // Not the temp folder: an elevated session's is inside Windows, which the guard protects.
        let root = PathBuf::from(std::env::var("LOCALAPPDATA")?)
            .join(format!("glaze-measure-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root)?;
        let mut bytes = vec![7; 65537];
        fs::write(root.join("one.bin"), &bytes)?;
        fs::write(root.join("two.bin"), &bytes)?;
        bytes[65536] = 8;
        fs::write(root.join("three.bin"), &bytes)?;
        let stop = AtomicBool::new(false);
        let report = measure(root.to_str().unwrap(), Mode::Duplicates, &stop, &|_| {})?;
        assert_eq!(report.tree.unwrap().entry.size, 65537 * 3);
        assert_eq!(report.suggestions.len(), 1);
        assert_eq!(report.suggestions[0].reason, COPIES);
        stop.store(true, Ordering::Relaxed);
        assert!(digest(&root.join("one.bin"), 65537, &stop).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
