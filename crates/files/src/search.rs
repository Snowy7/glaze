//! A search has its own worker so slow folders and index requests can't queue behind each other.
use crate::{backend::{Reply, matches_here}, model::{Entry, Size, Sort}};
use glaze_index::{Progress, Request, pipe, query::Query};
use std::{collections::{HashMap, HashSet}, io::Read, os::windows::fs::MetadataExt,
    path::Path, sync::Arc, time::{Duration, Instant}};

#[derive(Clone, Debug)]
pub enum Notice {
    Searching,
    Index(Progress),
    Text(usize),
    Limited,
    ChooseFolder,
    Skipped(usize),
}

impl Notice {
    pub fn message(&self) -> String {
        use glaze_app::parts::count;
        match self {
            Self::Searching => "Searching…".into(),
            Self::Text(n) => format!("Looking inside files · {} checked", count(*n)),
            Self::Limited => "Showing the first 2,000 matches. Narrow your search.".into(),
            Self::ChooseFolder => "Open a folder to search inside files.".into(),
            Self::Skipped(n) => format!("Couldn’t read {} items. Results may be missing.", count(*n)),
            Self::Index(progress) => match progress {
                Progress::Starting => "Starting file search…".into(),
                Progress::Loading { checked, total } if *total > 0 => format!("Loading saved names, {}%. Results may be missing.", checked * 100 / total),
                Progress::Loading { .. } => "Loading saved names. Results may be missing.".into(),
                Progress::Reading { drive, files, total } => {
                    if total.is_some() {
                        format!("Saving {drive} · {} files", count(*files))
                    } else {
                        format!("Still reading drive {drive} · {} files so far. Results may be missing.", count(*files))
                    }
                }
                Progress::Updating => "Checking for changes. Results may be missing.".into(),
                Progress::Off => "Indexing is off. Searching this folder only.".into(),
                Progress::NoRoom => "Indexing paused. Free up disk space to continue.".into(),
                Progress::Failed => "Index unavailable. Results may be missing.".into(),
                Progress::Ready => String::new(),
            }
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self, Self::Searching | Self::Text(_)) || matches!(self, Self::Index(p) if p.busy())
    }
}

pub struct Task {
    pub epoch: u64,
    pub query: u64,
    pub folder: Option<String>,
    pub text: String,
    pub entries: Arc<Vec<Entry>>,
    pub sort: Sort,
    pub sizes: HashMap<String, Size>,
}

fn matches(entry: &Entry, query: &Query) -> bool {
    let name = entry.name.to_lowercase();
    query.directory.is_none_or(|d| entry.directory == d)
        && query.terms.iter().all(|t| name.contains(t))
        && (query.extensions.is_empty() || (!entry.directory && name.rsplit_once('.')
            .is_some_and(|(_, ext)| query.extensions.iter().any(|e| e == ext))))
        && query.paths.iter().all(|p| entry.path.to_lowercase().contains(p))
}

fn merge(local: &[Entry], indexed: &[Entry]) -> Vec<Entry> {
    let mut seen = HashSet::new();
    indexed.iter().chain(local).filter(|e| seen.insert(e.path.to_lowercase())).cloned().collect()
}

impl Task {
    pub fn run(self, cancelled: impl Fn() -> bool, send: impl Fn(Reply)) {
        let show = |mut entries: Vec<Entry>, indexed, notice| {
            if cancelled() { return; }
            self.sort.apply(&mut entries);
            send(Reply::Search { epoch: self.epoch, query: self.query, entries: Arc::new(entries), indexed, notice });
        };
        let text = self.text.trim();
        if cancelled() { return; }
        if let Some(phrase) = text.strip_prefix("text:") {
            let Some(folder) = &self.folder else {
                show(vec![], false, Some(Notice::ChooseFolder));
                return;
            };
            let phrase = phrase.trim().trim_matches('"');
            if phrase.is_empty() {
                show(vec![], false, None);
                return;
            }
            // Avoid opening files for every keystroke.
            std::thread::sleep(Duration::from_millis(150));
            let mut rows = Vec::new();
            let mut at = Instant::now();
            let skipped = contents(Path::new(folder), phrase, &cancelled, |entry, count| {
                let entry_found = entry.is_some();
                if let Some(entry) = entry { rows.push(entry); }
                if (entry_found && rows.len() == 1) || at.elapsed().as_millis() > 180 {
                    show(rows.clone(), true, Some(Notice::Text(count)));
                    at = Instant::now();
                }
                rows.len() < 2000
            });
            let notice = if rows.len() >= 2000 { Some(Notice::Limited) }
                else { (skipped > 0).then_some(Notice::Skipped(skipped)) };
            show(rows, true, notice);
            return;
        }
        let here = text.strip_prefix("here:").map(|t| t.trim().to_lowercase());
        let query = Query::parse(text);
        let mut local: Vec<_> = self.entries.iter()
            .filter(|e| here.as_ref().map_or_else(|| matches(e, &query), |t| matches_here(&e.name, e.directory, t)))
            .cloned().collect();
        for entry in &mut local {
            if entry.directory { entry.size = self.sizes.get(&entry.path).copied().or(entry.size); }
        }
        if here.is_some() || text.is_empty() {
            show(local, false, None);
            return;
        }
        if !local.is_empty() { show(local.clone(), false, Some(Notice::Searching)); }
        let request = Request::Search { query: text.into(), limit: 100 };
        let mut folder = self.folder.as_deref();
        let mut walk = None;
        let mut failures = 0;
        let mut indexed = Vec::new();
        let mut last = None;
        let mut check_only = false;
        while !cancelled() {
            // While a journal is replayed or space is low, a status request
            // costs no scan. Refresh once the generation is ready.
            let next = if check_only { &Request::Status } else { &request };
            let progress = match pipe::request(next, if failures == 0 { 350 } else { 1500 }) {
                Ok(response) if response.error.is_none() => {
                    failures = 0;
                    let progress = response.progress.unwrap_or(if response.scanning { Progress::Updating } else { Progress::Ready });
                    if check_only {
                        if !matches!(progress, Progress::Updating | Progress::NoRoom) {
                            check_only = false;
                            continue;
                        }
                    } else {
                        indexed = response.hits.into_iter().map(|hit| Entry {
                            name: hit.name, path: hit.path, directory: hit.directory,
                            size: Some(Size::indexed(hit.size, hit.size_unknown, hit.excluded)),
                            modified: (u64::from(hit.modified) + 11_644_473_600) * 10_000_000,
                            kind: if hit.directory { "Folder" } else { "File" }.into(),
                            hidden: false, from: None,
                        }).collect();
                    }
                    progress
                }
                _ => {
                    failures += 1;
                    if !glaze_config::Config::load().is_ok_and(|c| c.experimental.file_index) {
                        Progress::Off
                    } else if failures < 6 { Progress::Starting } else { Progress::Failed }
                }
            };
            if progress == Progress::Ready {
                show(indexed, true, None);
                break;
            }
            check_only = matches!(progress, Progress::Updating | Progress::NoRoom);
            let busy = progress.busy();
            let notice = Some(Notice::Index(progress.clone()));
            // A full page can change rank while its length stays the same.
            if !check_only || last.as_ref() != Some(&progress) {
                last = Some(progress);
                show(merge(&local, &indexed), !indexed.is_empty() || busy, notice.clone());
            }
            if !busy && !check_only { break; }
            if let Some(path) = folder.take() {
                walk = Some(Walk::new(Path::new(path)));
            }
            let at = Instant::now();
            let mut published = local.len();
            let interval = match notice {
                Some(Notice::Index(Progress::Starting | Progress::Loading { .. })) => 120,
                Some(Notice::Index(Progress::NoRoom)) => 5000,
                _ => 800,
            };
            while at.elapsed() < Duration::from_millis(interval) && !cancelled() {
                if local.len() < 2000 && let Some(w) = walk.as_mut() {
                    if let Some(entry) = w.next(&cancelled) {
                        if matches(&entry, &query) {
                            local.push(entry);
                            if published == 0 || local.len() >= published + 64 {
                                show(merge(&local, &indexed), true, notice.clone());
                                published = local.len();
                            }
                        }
                        continue;
                    }
                    walk = None;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            if published != local.len() { show(merge(&local, &indexed), true, notice); }
        }
    }
}

// Keep just the current directory stack. Never chase junctions or hydrate cloud placeholders.
struct Walk {
    stack: Vec<std::fs::ReadDir>,
    hidden: bool,
    protected: bool,
    skipped: usize,
}

impl Walk {
    fn new(root: &Path) -> Self {
        let (hidden, protected) = crate::shell::hidden_settings();
        let stack: Vec<_> = std::fs::read_dir(root).into_iter().collect();
        Self { skipped: usize::from(stack.is_empty()), stack, hidden, protected }
    }

    fn next(&mut self, cancelled: &impl Fn() -> bool) -> Option<Entry> {
        while !cancelled() {
            let Some(child) = self.stack.last_mut()?.next() else { self.stack.pop(); continue; };
            let Ok((file, meta)) = child.and_then(|f| Ok((f.path(), f.metadata()?))) else {
                self.skipped += 1;
                continue;
            };
            use windows::Win32::Storage::FileSystem::*;
            let flags = meta.file_attributes();
            let skip = FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
            if flags & skip.0 != 0
                || (!self.hidden && flags & FILE_ATTRIBUTE_HIDDEN.0 != 0)
                || (!self.protected && flags & FILE_ATTRIBUTE_SYSTEM.0 != 0) { continue; }
            if meta.is_dir() && self.stack.len() < 96 {
                match std::fs::read_dir(&file) {
                    Ok(dir) => self.stack.push(dir),
                    Err(_) => self.skipped += 1,
                }
            }
            return Some(Entry {
                name: file.file_name()?.to_string_lossy().into_owned(),
                path: file.to_string_lossy().into_owned(), directory: meta.is_dir(),
                size: meta.is_file().then_some(Size::Exact(meta.len())), modified: meta.last_write_time(),
                kind: if meta.is_dir() { "Folder" } else { "File" }.into(),
                hidden: flags & FILE_ATTRIBUTE_HIDDEN.0 != 0, from: None,
            });
        }
        None
    }
}

pub fn contents(root: &Path, phrase: &str, cancelled: &impl Fn() -> bool,
    mut report: impl FnMut(Option<Entry>, usize) -> bool) -> usize {
    let mut walk = Walk::new(root);
    let mut bytes = Vec::new();
    let phrase = phrase.to_lowercase();
    let mut count = 0;
    const MAX: u64 = 8 << 20;
    while let Some(entry) = walk.next(cancelled) {
        if entry.directory || entry.size.and_then(Size::exact).is_some_and(|n| n > MAX) { continue; }
        bytes.clear();
        count += 1;
        let found = match std::fs::File::open(&entry.path).and_then(|file| file.take(MAX + 1).read_to_end(&mut bytes)) {
            Ok(n) if n > MAX as usize => false,
            Ok(_) => match crate::document::contains(Path::new(&entry.path), &bytes, &phrase, cancelled) {
                Some(Ok(found)) => found,
                Some(Err(_)) => { walk.skipped += 1; false }
                None => !bytes.contains(&0)
                    && std::str::from_utf8(&bytes).is_ok_and(|s| s.to_lowercase().contains(&phrase)),
            },
            Err(_) => { walk.skipped += 1; false }
        };
        if !report(found.then_some(entry), count) { break; }
    }
    walk.skipped
}
