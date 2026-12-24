//! Non-admin parallel directory enumeration. No file contents, short names, reparse traversal,
//! elevation, MFT reads or USN handles. All worker threads run in Windows background mode.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, RwLock, atomic::{AtomicUsize, Ordering}};
use std::time::Instant;

use anyhow::Result;
use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END,
    THREAD_PRIORITY_LOWEST,
};
use windows::core::PCWSTR;

use crate::rules::{Decision, Parent, Rules};
use crate::store::{DIRECTORY, EXCLUDED, REPARSE, SIZE_UNKNOWN, Store};

pub fn wide(path: &str) -> Vec<u16> {
    path.encode_utf16().chain([0]).collect()
}
pub fn long(path: &Path) -> Vec<u16> {
    let path = path.to_string_lossy().replace('/', "\\");
    wide(&if path.starts_with(r"\\?\") {
        path
    } else {
        format!(r"\\?\{path}")
    })
}

pub struct Background(bool);
impl Background {
    pub fn enter() -> Self {
        // SAFETY: background mode applies only to this worker thread and is reverted on drop.
        let entered =
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
        if let Err(error) = &entered {
            eprintln!("index background CPU/I/O priority unavailable: {error}");
        }
        Self(entered.is_ok())
    }
}
impl Drop for Background {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: this is the same worker thread that entered background mode.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END) };
        }
    }
}

/// How a multi-worker scan shares the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Four workers in Windows background mode: lowest CPU and very low I/O priority, so
    /// any other disk use starves them (measured 59 s -> 298 s for C: under load).
    Background,
    /// A volume with nothing indexed yet, so nothing to search: 32 workers at the lowest
    /// normal CPU priority but normal I/O priority. Foreground threads still win the
    /// CPU, and the first build is not starved by ordinary disk activity.
    First,
}

#[derive(Debug, Clone, Copy)]
pub enum Fetch {
    Basic,
    Large,
}

#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub attributes: u32,
    pub size: u64,
    pub modified: u32,
}

pub fn unix_seconds(time: windows::Win32::Foundation::FILETIME) -> u32 {
    let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    (ticks / 10_000_000)
        .saturating_sub(11_644_473_600)
        .min(u64::from(u32::MAX)) as u32
}

struct Find(HANDLE);
impl Drop for Find {
    fn drop(&mut self) {
        // SAFETY: owns the successful FindFirstFileExW result.
        let _ = unsafe { FindClose(self.0) };
    }
}

fn entry(data: &WIN32_FIND_DATAW) -> Entry {
    let end = data
        .cFileName
        .iter()
        .position(|c| *c == 0)
        .unwrap_or(data.cFileName.len());
    Entry {
        name: String::from_utf16_lossy(&data.cFileName[..end]),
        attributes: data.dwFileAttributes,
        size: (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
        modified: unix_seconds(data.ftLastWriteTime),
    }
}

/// One path's metadata through a one-name search, which also returns the on-disk spelling.
/// Under churn this costs ~92 us, mostly opening the just-written file (`GetFileAttributesExW`
/// measured the same), so live bursts read folder listings instead (`service::Listings`).
pub fn metadata(path: &Path) -> Result<Entry> {
    let name = long(path);
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: name is NUL terminated; data is a valid output structure.
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(name.as_ptr()),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_FLAGS(0),
        )?
    };
    let _handle = Find(handle);
    Ok(entry(&data))
}

pub fn enumerate(path: &Path, fetch: Fetch) -> Result<Vec<Entry>> {
    enumerate_quiet(path, fetch, None)
}

fn enumerate_quiet(
    path: &Path,
    fetch: Fetch,
    quiet: Option<&crate::quiet::Quiet>,
) -> Result<Vec<Entry>> {
    let pattern = long(&path.join("*"));
    let mut data = WIN32_FIND_DATAW::default();
    let flags = match fetch {
        Fetch::Basic => FIND_FIRST_EX_FLAGS(0),
        Fetch::Large => FIND_FIRST_EX_LARGE_FETCH,
    };
    // SAFETY: NUL-terminated absolute pattern and writable WIN32_FIND_DATAW.
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            None,
            flags,
        )?
    };
    let _handle = Find(handle);
    let mut entries = Vec::new();
    loop {
        if entries.len() % 256 == 0
            && let Some(quiet) = quiet
        {
            crate::budget::memory_checkpoint();
            quiet.wait();
        }
        let item = entry(&data);
        if item.name != "." && item.name != ".." && item.attributes & REPARSE == 0 {
            entries.push(item);
        }
        // SAFETY: live enumeration handle and valid output.
        if let Err(error) = unsafe { FindNextFileW(handle, &mut data) } {
            if error.code() == ERROR_NO_MORE_FILES.to_hresult() {
                break;
            }
            return Err(error.into());
        }
    }
    Ok(entries)
}

pub fn volumes() -> Vec<PathBuf> {
    let mut buffer = [0u16; 1024];
    // SAFETY: valid stack output buffer.
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut buffer)) } as usize;
    if len >= buffer.len() {
        return Vec::new();
    }
    buffer[..len]
        .split(|c| *c == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|root| {
            let name = String::from_utf16_lossy(root);
            let wide = wide(&name);
            let mut fs = [0; 64];
            // SAFETY: terminated root, writable file-system-name buffer; no volume mutation.
            unsafe {
                if GetDriveTypeW(PCWSTR(wide.as_ptr())) != 3 {
                    return None;
                }
                GetVolumeInformationW(PCWSTR(wide.as_ptr()), None, None, None, None, Some(&mut fs))
                    .ok()?;
            }
            let end = fs.iter().position(|c| *c == 0).unwrap_or(fs.len());
            matches!(
                String::from_utf16_lossy(&fs[..end]).as_str(),
                "NTFS" | "ReFS"
            )
            .then(|| PathBuf::from(name))
        })
        .collect()
}

pub struct Scanned {
    pub store: Store,
    pub seconds: f64,
    pub denied: usize,
}

#[derive(Debug)]
pub(crate) struct LargeSubtree;
impl std::fmt::Display for LargeSubtree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("subtree requires bounded scan scratch")
    }
}
impl std::error::Error for LargeSubtree {}

/// One enumerated child with its rule decision. Only directories keep a full path, for
/// their own enumeration; files are decided from the parent's normalized rule text.
struct Child {
    entry: Entry,
    decision: Decision,
    next: Option<(PathBuf, String, bool, Parent)>,
}

/// Decides a directory's children with the scan fast path (`Rules::decide_child`).
fn decide_children(
    rules: &Rules,
    path: &Path,
    text: &str,
    conditional: bool,
    parent: Parent,
    entries: Vec<Entry>,
) -> Vec<Child> {
    let has_project = entries.iter().any(|entry| {
        entry.attributes & DIRECTORY == 0
            && Path::new(&entry.name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("csproj"))
    });
    entries
        .into_iter()
        .map(|entry| {
            let directory = entry.attributes & DIRECTORY != 0;
            let child_text = format!("{text}/{}", entry.name.to_lowercase());
            let child_path = directory.then(|| path.join(&entry.name));
            let child_condition = match &child_path {
                Some(child_path) => {
                    Rules::child_condition(child_path, true, conditional, has_project)
                }
                None => conditional,
            };
            let (decision, next_parent) =
                rules.decide_child(&child_text, directory, child_condition, parent);
            let next = child_path
                .filter(|_| decision != Decision::Excluded)
                .map(|child_path| (child_path, child_text, child_condition, next_parent));
            Child {
                entry,
                decision,
                next,
            }
        })
        .collect()
}

fn flags(decision: &Decision) -> u32 {
    if *decision != Decision::Index {
        EXCLUDED | SIZE_UNKNOWN
    } else {
        0
    }
}

/// Live-created subtrees are usually a few entries. Enumerate on the already-background
/// service thread instead of starting four OS threads for every build/cache directory.
pub(crate) fn subtree(
    root: &Path,
    fetch: Fetch,
    rules: &Rules,
    quiet: &std::sync::Arc<crate::quiet::Quiet>,
) -> Result<Scanned> {
    let started = Instant::now();
    let mut store = Store::new();
    store.set_quiet(quiet.clone());
    let info = metadata(root).ok();
    let conditional = crate::rules::Markers::default().directory(root);
    let root_decision = rules.decide_known(root, true, conditional);
    let id = store.insert(
        0,
        root.to_string_lossy().trim_end_matches('\\'),
        info.as_ref().map_or(DIRECTORY, |entry| entry.attributes)
            | if root_decision != Decision::Index {
                EXCLUDED | SIZE_UNKNOWN
            } else {
                0
            },
        0,
        info.as_ref().map_or(0, |entry| entry.modified),
    );
    let root_text = crate::rules::normalized(root);
    let root_parent = rules.root_parent(&root_text, &root_decision);
    let mut pending = if root_decision == Decision::Excluded {
        vec![]
    } else {
        vec![(id, root.to_owned(), root_text, conditional, root_parent)]
    };
    let mut denied = 0;
    while let Some((parent, path, text, conditional, decided)) = pending.pop() {
        quiet.wait();
        match enumerate_quiet(&path, fetch, Some(quiet)) {
            Ok(entries) => {
                for child in decide_children(rules, &path, &text, conditional, decided, entries) {
                    let entry = child.entry;
                    // Switch to disk-backed scanning before an infallible Vec growth
                    // can abort the indexer when Windows is out of commit.
                    if !store.reserve_scan_entry(&entry.name) {
                        return Err(LargeSubtree.into());
                    }
                    let id = store.insert(
                        parent,
                        &entry.name,
                        entry.attributes | flags(&child.decision),
                        if child.decision == Decision::Excluded {
                            0
                        } else {
                            entry.size
                        },
                        entry.modified,
                    );
                    if store.len() > 25_000 || store.scan_bytes() > 8 * 1024 * 1024 {
                        return Err(LargeSubtree.into());
                    }
                    if let Some((path, text, condition, decided)) = child.next {
                        pending.push((id, path, text, condition, decided));
                    }
                }
            }
            Err(_) => {
                denied += 1;
                let mut record = store.record(parent);
                record.attributes |= EXCLUDED | SIZE_UNKNOWN;
                store.set(parent, record);
            }
        }
    }
    store.roll_up();
    Ok(Scanned {
        store,
        seconds: started.elapsed().as_secs_f64(),
        denied,
    })
}

/// Workers share a directory queue; enumeration happens outside the short store lock.
pub fn scan(root: &Path, fetch: Fetch, pace: Pace) -> Result<Scanned> {
    scan_rules(
        root,
        fetch,
        &Rules::new(&Default::default(), Path::new(""))?,
        pace,
    )
}

/// An in-memory scan with explicit rules (benchmarks).
pub fn scan_rules(root: &Path, fetch: Fetch, rules: &Rules, pace: Pace) -> Result<Scanned> {
    scan_with_store(root, fetch, Store::new(), rules, pace)
}

pub(crate) fn scan_cached(
    root: &Path,
    fetch: Fetch,
    cache: &Path,
    rules: &Rules,
    quiet: &std::sync::Arc<crate::quiet::Quiet>,
    pace: Pace,
) -> Result<Scanned> {
    let mut store = Store::temporary(&cache.join("scan"))?;
    store.set_quiet(quiet.clone());
    scan_with_store(root, fetch, store, rules, pace)
}

#[derive(Default)]
pub(crate) struct Live {
    pub store: RwLock<Store>,
    pub search: Mutex<crate::query::Partial>,
    pub files: AtomicUsize,
    pub total: std::sync::OnceLock<usize>,
}

fn scan_with_store(
    root: &Path,
    fetch: Fetch,
    store: Store,
    rules: &Rules,
    pace: Pace,
) -> Result<Scanned> {
    let live = Live::default();
    let (seconds, denied) = scan_into(root, fetch, store, rules, pace, &live)?;
    Ok(Scanned { store: live.store.into_inner().expect("finished scan"), seconds, denied })
}

pub(crate) fn scan_into(
    root: &Path,
    fetch: Fetch,
    mut store: Store,
    rules: &Rules,
    pace: Pace,
    live: &Live,
) -> Result<(f64, usize)> {
    let started = Instant::now();
    let conditional = crate::rules::Markers::default().directory(root);
    let root_decision = rules.decide_known(root, true, conditional);
    let root_id = store.insert(
        0,
        root.to_string_lossy().trim_end_matches('\\'),
        DIRECTORY
            | if root_decision != Decision::Index {
                EXCLUDED | SIZE_UNKNOWN
            } else {
                0
            },
        0,
        0,
    );
    struct Work {
        pending: VecDeque<(u32, PathBuf, String, bool, Parent)>,
        active: usize,
        denied: usize,
    }
    let quiet = store.quiet();
    *live.store.write().expect("scan store") = store;
    let shared = (
        Mutex::new(Work {
            pending: if root_decision == Decision::Excluded {
                VecDeque::new()
            } else {
                let text = crate::rules::normalized(root);
                let parent = rules.root_parent(&text, &root_decision);
                VecDeque::from([(root_id, root.to_owned(), text, conditional, parent)])
            },
            active: 0,
            denied: 0,
        }),
        Condvar::new(),
    );
    let worker = || {
        let shared = &shared;
        let work_quiet = &quiet;
        loop {
            let (id, path, text, conditional, decided) = {
                let mut work = shared.0.lock().expect("scan queue");
                loop {
                    if let Some(task) = work.pending.pop_front() {
                        work.active += 1;
                        break task;
                    }
                    if work.active == 0 {
                        return;
                    }
                    work = shared.1.wait(work).expect("scan queue wake");
                }
            };
            if let Some(quiet) = &work_quiet {
                quiet.wait();
            }
            let children = enumerate_quiet(&path, fetch, work_quiet.as_deref())
                .map(|entries| decide_children(rules, &path, &text, conditional, decided, entries));
            let mut work = shared.0.lock().expect("scan queue");
            let mut store = live.store.write().expect("scan store");
            match children {
                Ok(children) => {
                    let mut files = 0;
                    for child in children {
                        let entry = child.entry;
                        files += usize::from(entry.attributes & DIRECTORY == 0 && child.decision != Decision::Excluded);
                        let id = store.insert(
                            id,
                            &entry.name,
                            entry.attributes | flags(&child.decision),
                            if child.decision == Decision::Excluded {
                                0
                            } else {
                                entry.size
                            },
                            entry.modified,
                        );
                        if let Some((path, text, condition, decided)) = child.next {
                            work.pending.push_back((id, path, text, condition, decided));
                        }
                    }
                    live.files.fetch_add(files, Ordering::Relaxed);
                }
                Err(_) => {
                    work.denied += 1;
                    let mut record = store.record(id);
                    record.attributes |= EXCLUDED | SIZE_UNKNOWN;
                    store.set(id, record);
                }
            }
            work.active -= 1;
            shared.1.notify_all();
        }
    };
    if crate::budget::Budget::active() {
        // Stay on the budgeted thread; spawning here would bypass its CPU accounting.
        worker();
    } else {
        let workers = match pace {
            Pace::Background => 4,
            // A cold walk is random directory reads; an SSD answers many at once. Cold
            // full-coverage D: (SATA, 6.5M entries): 8 workers 73-80 s, 24-48 workers 32-57 s,
            // at the same CPU. The workers mostly wait, at the lowest CPU priority.
            Pace::First => 32,
        };
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let worker = &worker;
                scope.spawn(move || {
                    let _background = (pace == Pace::Background).then(Background::enter);
                    if pace == Pace::First {
                        // SAFETY: lowers only this scoped worker thread, which then exits.
                        let _ = unsafe {
                            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST)
                        };
                    }
                    worker();
                });
            }
        });
    }
    let work = shared.0.into_inner().expect("completed scan");
    let _ = live.total.set(live.files.load(Ordering::Relaxed));
    live.store.write().expect("scan store").roll_up();
    Ok((started.elapsed().as_secs_f64(), work.denied))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conditional_build_trees_includes_and_unknown_sizes() {
        let root =
            std::env::temp_dir().join(format!("glaze-index-excludes-{}", std::process::id()));
        for dir in [
            "rust/target/keep",
            "ordinary/target",
            "dotnet/bin",
            "dotnet/obj",
            "node_modules/pkg",
            ".git/objects",
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("file.txt"), b"12345").unwrap();
        }
        std::fs::write(root.join("rust/target/CACHEDIR.TAG"), b"").unwrap();
        std::fs::write(root.join("dotnet/app.csproj"), b"").unwrap();
        let rules = Rules::new(
            &glaze_config::IndexConfig {
                include: vec![format!(
                    "{}/rust/target/keep/**",
                    root.to_string_lossy().replace('\\', "/")
                )],
                ..Default::default()
            },
            Path::new(""),
        )
        .unwrap();
        let quiet = std::sync::Arc::new(crate::quiet::Quiet::default());
        let scanned = subtree(&root, Fetch::Basic, &rules, &quiet).unwrap();
        let mut store = scanned.store;
        assert_eq!(store.record(1).size, 10);
        assert!(store.hit(1).size_unknown);
        assert!(
            store
                .find(&root.join("node_modules/pkg/file.txt").to_string_lossy())
                .is_none()
        );
        assert!(
            store
                .find(&root.join("rust/target/keep/file.txt").to_string_lossy())
                .is_some()
        );
        assert!(
            store
                .find(&root.join("ordinary/target/file.txt").to_string_lossy())
                .is_some()
        );
        for path in ["dotnet/bin", "dotnet/obj", "node_modules", ".git"] {
            let id = store.find(&root.join(path).to_string_lossy()).unwrap();
            assert!(store.hit(id).excluded);
            assert!(store.hit(id).size_unknown);
        }
        for path in ["dotnet/bin", "dotnet/obj", "node_modules", ".git", "rust"] {
            let id = store.find(&root.join(path).to_string_lossy()).unwrap();
            store.remove(id);
        }
        assert!(!store.hit(1).size_unknown);
        assert_eq!(store.hit(1).size, 5);
        std::fs::remove_dir_all(root).unwrap();
    }
}
