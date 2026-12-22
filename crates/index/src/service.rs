//! Process lifecycle, event-driven reconciliation/checkpointing, and measurement CLI.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::{
    Request, pipe, query,
    room::{self, Room},
    rules::{Decision, Rules},
    scan::{self, Background, Fetch},
    store::{DIRECTORY, NONE, REPARSE, Store},
    watch::{self, Change},
};

const BENCH_QUERIES: [&str; 11] = [
    "cargo",
    "readme",
    "ext:rs",
    "folder:src",
    "wallpaper",
    "path:projects ext:toml",
    "unlikely-no-match-8932",
    "c",
    "ca",
    "ra",
    "e",
];

pub struct State {
    pub store: Store,
    pub scanning: bool,
    cache: PathBuf,
    activity: Option<mpsc::SyncSender<Change>>,
    rules: Arc<RwLock<Rules>>,
    quiet: Arc<crate::quiet::Quiet>,
    offline: BTreeSet<PathBuf>,
    room: Room,
}

impl State {
    pub(crate) fn rescan(&self) -> Result<()> {
        self.activity
            .as_ref()
            .context("index service is not running")?
            .try_send(Change::Rescan)
            .context("index service queue is busy")?;
        Ok(())
    }
    pub(crate) fn queried(&self) {
        if let Some(activity) = &self.activity {
            let _ = activity.try_send(Change::Queried);
        }
    }
}

fn offline_root(state: &RwLock<State>, root: &Path) {
    let mut state = state.write().expect("index state");
    state.offline.insert(root.to_owned());
    state.store.mark_offline(root);
}

fn hide_missing_roots(store: &mut Store, available: &[PathBuf]) -> BTreeSet<PathBuf> {
    let offline: BTreeSet<_> = store
        .roots()
        .into_iter()
        .filter(|root| !available.contains(root))
        .collect();
    for root in &offline {
        store.mark_offline(root);
    }
    offline
}

fn replace_store(state: &RwLock<State>, mut replacement: Store) -> Store {
    let mut state = state.write().expect("index state");
    // A watch may fail while the initial worker is streaming/opening a generation.
    // Reapply its current status at the swap so that worker cannot revive stale hits.
    for root in &state.offline {
        replacement.mark_offline(root);
    }
    std::mem::replace(&mut state.store, replacement)
}

pub(crate) fn trim_working_set() {
    // Reclaim validated/scanned file pages when the service settles. The mappings remain
    // valid; future queries fault their pages back from Windows' reclaimable file cache.
    // SAFETY: only trims this optional process, after its query quiet deadline.
    if let Err(error) = unsafe {
        windows::Win32::System::ProcessStatus::EmptyWorkingSet(
            windows::Win32::System::Threading::GetCurrentProcess(),
        )
    } {
        eprintln!("trim working set: {error}");
    }
}

pub fn cache_dir() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?)
            .join("glaze/index"),
    )
}

/// Infrequent lifecycle/recovery evidence for the hidden helper. Never called per file.
fn event(cache: &Path, message: impl std::fmt::Display) {
    use std::io::Write;
    eprintln!("{message}");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(cache.join("service.log"))
    {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let _ = writeln!(file, "{at} {} {message}", std::process::id());
    }
}

/// Applies the final state after a burst. A remove/rename event is just a missing old path;
/// metadata I/O happens outside the store write lock. Access-denied never erases an entry.
fn apply(state: &RwLock<State>, path: &Path) -> Result<()> {
    apply_cached(state, path, &mut crate::rules::Markers::default()).map(|_| ())
}

/// A recent snapshot may predate a directory created while the service was
/// stopped. Find the first missing branch below a known directory.
fn indexed_parent<'a>(store: &Store, path: &'a Path) -> Option<(u32, &'a Path)> {
    let mut branch = path;
    for ancestor in path.parent()?.ancestors() {
        if let Some(id) = store.find(&ancestor.to_string_lossy())
            && store.record(id).directory()
        {
            return Some((id, branch));
        }
        branch = ancestor;
    }
    None
}

/// Return the subtree, if any, already refreshed for this batch.
fn apply_cached(
    state: &RwLock<State>,
    path: &Path,
    markers: &mut crate::rules::Markers,
) -> Result<Option<PathBuf>> {
    crate::budget::memory_checkpoint();
    let (quiet, rules) = {
        let state = state.read().expect("index state");
        (state.quiet.clone(), state.rules.clone())
    };
    quiet.wait();
    let text = path.to_string_lossy();
    let metadata = scan::metadata(path);
    match metadata {
        Ok(entry) if entry.attributes & REPARSE == 0 => {
            let directory = entry.attributes & DIRECTORY != 0;
            let decision = rules
                .read()
                .expect("index rules")
                .decide_cached(path, directory, markers);
            if decision == Decision::Excluded {
                let mut state = state.write().expect("index state");
                if let Some(id) = state.store.find(&text)
                    && state.store.record(id).first != NONE
                {
                    state.store.remove(id);
                }
                if let Some(parent) = path
                    .parent()
                    .and_then(|p| state.store.find(&p.to_string_lossy()))
                {
                    // Conditional exclusions are resolved here, after delivery.
                    // A pruned directory already represents all of its children.
                    let parent_record = state.store.record(parent);
                    if parent_record.attributes & crate::store::EXCLUDED != 0
                        && parent_record.first == NONE
                    {
                        return Ok(None);
                    }
                    state.store.upsert(
                        parent,
                        &entry.name,
                        entry.attributes | crate::store::EXCLUDED | crate::store::SIZE_UNKNOWN,
                        0,
                        entry.modified,
                    );
                    state.store.refresh_unknown(parent);
                }
                return Ok(None);
            }
            let mut writer = state.write().expect("index state");
            let Some((parent_id, branch)) = indexed_parent(&writer.store, path) else {
                return Ok(None);
            };
            if branch != path
                || decision == Decision::Traverse
                || (directory
                    && writer.store.child(parent_id, &entry.name).is_none_or(|id| {
                        let old = writer.store.record(id);
                        !old.directory() || old.attributes & crate::store::EXCLUDED != 0
                    }))
            {
                drop(writer);
                reconcile(state, branch, false)?;
                return Ok(Some(branch.to_owned()));
            }
            writer.store.upsert(
                parent_id,
                &entry.name,
                entry.attributes,
                entry.size,
                entry.modified,
            );
        }
        Ok(_) => {
            let mut state = state.write().expect("index state");
            if let Some(id) = state.store.find(&text) {
                state.store.remove(id);
            }
        }
        Err(error) => {
            let code = error
                .downcast_ref::<windows::core::Error>()
                .map(|e| e.code());
            if code.is_some_and(|c| {
                c == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult()
                    || c == windows::Win32::Foundation::ERROR_PATH_NOT_FOUND.to_hresult()
            }) {
                let mut state = state.write().expect("index state");
                if let Some(id) = state.store.find(&text) {
                    state.store.remove(id);
                }
            }
        }
    }
    Ok(None)
}

fn apply_paths(
    state: &RwLock<State>,
    paths: BTreeSet<PathBuf>,
    replayed: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    // Parents sort first. A subtree scan already observed the final state of
    // descendants in this batch. Changes arriving during it remain queued.
    let mut markers = crate::rules::Markers::default();
    for path in paths {
        if path.ancestors().any(|parent| replayed.contains(parent)) {
            continue;
        }
        if let Some(root) = Rules::marker_root(&path) {
            let branch = indexed_parent(&state.read().expect("index state").store, &root)
                .map_or(root.as_path(), |(_, branch)| branch);
            reconcile(state, branch, false)?;
            replayed.insert(branch.to_owned());
        } else if let Some(root) = apply_cached(state, &path, &mut markers)? {
            replayed.insert(root);
        }
    }
    Ok(())
}

/// Scans `root` again and puts it in the index. `false` when that has to wait for disk space.
fn reconcile(state: &RwLock<State>, root: &Path, parallel: bool) -> Result<bool> {
    crate::budget::memory_checkpoint();
    let quiet = state.read().expect("index state").quiet.clone();
    quiet.wait();
    if !parallel
        && !scan::metadata(root)
            .is_ok_and(|entry| entry.attributes & (DIRECTORY | REPARSE) == DIRECTORY)
    {
        return apply(state, root).map(|()| true);
    }
    // Measured warm trees on this machine favor Basic over LARGE_FETCH; the CLI retains both
    // so the choice can be remeasured on another disk or Windows version.
    let rules = state
        .read()
        .expect("index state")
        .rules
        .read()
        .expect("index rules")
        .clone();
    let mut streamed = parallel;
    let wait = || {
        let mut state = state.write().expect("index state");
        // The scan and the snapshot after it.
        let wait = !state.room.fits(&state.cache, 2);
        if wait && state.room.waiting.insert(root.to_owned()) {
            event(
                &state.cache,
                format_args!("{} waits for disk space", root.display()),
            );
        }
        wait
    };
    if parallel && wait() {
        return Ok(false);
    }
    let mut scanned = if parallel {
        let cache = state.read().expect("index state").cache.clone();
        scan::scan_cached(root, Fetch::Basic, &cache, &rules, &quiet)?
    } else {
        match scan::subtree(root, Fetch::Basic, &rules, &quiet) {
            Ok(scan) => scan,
            Err(error) if error.is::<scan::LargeSubtree>() => {
                if wait() {
                    return Ok(false);
                }
                streamed = true;
                let cache = state.read().expect("index state").cache.clone();
                event(&cache, format_args!("stream subtree {}", root.display()));
                scan::scan_cached(root, Fetch::Basic, &cache, &rules, &quiet)?
            }
            Err(error) => return Err(error),
        }
    };
    if streamed {
        event(
            &state.read().expect("index state").cache,
            format_args!(
                "scan {}: {} entries, {:.3}s, {} inaccessible directories",
                root.display(),
                scanned.store.len() - 1,
                scanned.seconds,
                scanned.denied
            ),
        );
    }
    if streamed {
        let snapshot = state
            .read()
            .expect("index state")
            .cache
            .join("snapshot.bin");
        if parallel {
            state
                .read()
                .expect("index state")
                .store
                .save_replacing_volume(&snapshot, &scanned.store, root)?;
        } else {
            let mut record = scanned.store.record(1);
            record.modified = scan::metadata(root).map_or(0, |entry| entry.modified);
            scanned.store.set(1, record);
            if !state
                .read()
                .expect("index state")
                .store
                .save_replacing_subtree(&snapshot, &mut scanned.store, root)?
            {
                return Ok(true);
            }
        }
        // The scan is now durable. Close its views before touching the new full snapshot,
        // and release old query pages to avoid retaining both generations in resident RAM.
        drop(scanned);
        trim_working_set();
        let replacement = Store::open_quiet(&snapshot, quiet.clone())?;
        let old = replace_store(state, replacement);
        drop(old);
        let _ = std::fs::remove_file(snapshot.with_file_name("changes.json"));
        return Ok(true);
    }
    let mut state = state.write().expect("index state");
    if state.store.is_empty() {
        // First volume: move its buffers instead of allocating a duplicate full index.
        state.store = scanned.store;
        return Ok(true);
    }
    merge(&mut state.store, &scanned.store, root).map(|()| true)
}

fn merge(store: &mut Store, source_store: &Store, root: &Path) -> Result<()> {
    let text = root.to_string_lossy();
    let old = store.find(&text);
    let Some(parent) = old
        .map(|id| store.record(id).parent)
        .or_else(|| root.parent().and_then(|p| store.find(&p.to_string_lossy())))
    else {
        // Marker notifications can originate below a pruned ancestor. They cannot create
        // a new top-level root; only volume reconciliation is allowed to do that.
        return Ok(());
    };
    if let Some(id) = old {
        store.remove(id);
    }
    if source_store.record(0).first != NONE {
        let source = source_store.record(0).first;
        // A scan names its root with the whole path; an in-tree import needs its basename.
        if parent == 0 {
            store.import(source_store, source, parent);
        } else {
            let name = root
                .file_name()
                .context("subtree basename")?
                .to_string_lossy();
            let root_info = source_store.record(source);
            let id = store.upsert(parent, &name, root_info.attributes, 0, root_info.modified);
            let mut child = source_store.record(source).first;
            while child != NONE {
                store.import(source_store, child, id);
                child = source_store.record(child).next;
            }
            // Removal already repaired the previous aggregate. A known-size
            // addition cannot change an ancestor's unknown status.
            if root_info.attributes & crate::store::SIZE_UNKNOWN != 0 {
                store.refresh_unknown(parent);
            }
        }
    }
    Ok(())
}

fn checkpoint(state: &RwLock<State>, path: &Path) -> Result<()> {
    // Only this event-loop thread mutates the store. Let pipe readers continue throughout
    // disk I/O and validation, taking the exclusive lock only for the mapping swap.
    {
        let state = state.read().expect("index state");
        state.store.save_quiet(path, state.quiet.clone())?;
    }
    let quiet = state.read().expect("index state").quiet.clone();
    let mapped = Store::open_quiet(path, quiet)?;
    let old = replace_store(state, mapped);
    drop(old);
    // If a crash left an older overlay behind, its generation also prevents replay.
    let _ = std::fs::remove_file(path.with_file_name("changes.json"));
    Ok(())
}

/// Saves what changed. `false` when that has to wait for disk space.
fn checkpoint_changes(state: &RwLock<State>, path: &Path) -> Result<bool> {
    crate::budget::memory_checkpoint();
    let current = state.read().expect("index state");
    let compact = current.store.should_compact();
    if !current.room.fits(&current.cache, u64::from(compact)) {
        return Ok(false);
    }
    if compact {
        drop(current);
        checkpoint(state, path)?;
    } else {
        current
            .store
            .save_changes(&path.with_file_name("changes.json"))?;
    }
    Ok(true)
}

pub fn run(roots: Vec<PathBuf>, cache: PathBuf) -> Result<()> {
    run_roots(roots, cache, true)
}

fn memory_error(error: &anyhow::Error) -> bool {
    error.downcast_ref::<std::io::Error>().is_some_and(|io| {
        io.kind() == std::io::ErrorKind::OutOfMemory
            || matches!(io.raw_os_error(), Some(8 | 14 | 1450 | 1455))
    })
}

fn run_roots(roots: Vec<PathBuf>, cache: PathBuf, discover: bool) -> Result<()> {
    crate::budget::memory_checkpoint();
    std::fs::create_dir_all(&cache)?;
    event(
        &cache,
        format_args!(
            "start; panic={}",
            if cfg!(panic = "unwind") {
                "unwind"
            } else {
                "abort"
            }
        ),
    );
    let snapshot = cache.join("snapshot.bin");
    let (tx, rx) = mpsc::sync_channel(256);
    let quiet = crate::quiet::Quiet::start(tx.clone())?;
    let config = glaze_config::Config::load()?;
    let rules = Arc::new(RwLock::new(Rules::new(&config.index, &cache)?));
    // Arm notifications before loading/validating the snapshot, closing the startup gap
    // even when a recent volume will skip offline reconciliation completely.
    let mut watches = BTreeMap::new();
    let mut failed = Vec::new();
    if discover {
        crate::volumes::start(tx.clone())?;
    }
    for root in &roots {
        match watch::start(root.clone(), tx.clone(), rules.clone(), quiet.clone()) {
            Ok(watch) => {
                watches.insert(root.clone(), watch);
            }
            Err(error) => {
                event(
                    &cache,
                    format_args!("watch {} offline: {error:#}", root.display()),
                );
                failed.push(root.clone());
            }
        }
    }
    let started = Instant::now();
    let mut store = loop {
        crate::budget::memory_checkpoint();
        match Store::open_quiet(&snapshot, quiet.clone()) {
            Ok(store) => break store,
            // A failed mapping under memory pressure says nothing about the file.
            // Keep the generation intact and retry without building a new index.
            Err(error) if memory_error(&error) => std::thread::sleep(Duration::from_secs(2)),
            Err(error) => {
                eprintln!("no usable snapshot: {error:#}");
                break Store::new();
            }
        }
    };
    let changes = cache.join("changes.json");
    store.set_quiet(quiet.clone());
    if changes.exists()
        && let Err(error) = store.load_changes(&changes)
    {
        eprintln!("ignoring unusable change checkpoint: {error:#}");
    }
    quiet.wait();
    store.clear_quiet();
    eprintln!(
        "loaded {} entries in {:.3}ms",
        store.len() - 1,
        started.elapsed().as_secs_f64() * 1000.0
    );
    let offline = hide_missing_roots(&mut store, &roots);
    let state = Arc::new(RwLock::new(State {
        store,
        scanning: false,
        cache: cache.clone(),
        activity: Some(tx.clone()),
        rules: rules.clone(),
        quiet: quiet.clone(),
        offline,
        room: Room::default(),
    }));
    let weak = Arc::downgrade(&state);
    quiet.on_pause(move || {
        if let Some(state) = weak.upgrade()
            && let Ok(state) = state.try_read()
        {
            state.store.release_query_paths();
        }
    });
    pipe::start(state.clone())?;
    crate::spool::cleanup(&cache.join("scan"));
    for root in failed {
        offline_root(&state, &root);
    }
    let mut roots: BTreeSet<_> = watches.keys().cloned().collect();
    // While waiting for catch-up, live notifications are applied immediately. Only an
    // active scan buffers events to replay final states after its snapshot replacement.
    let freshness = crate::startup::Freshness::load(&cache, &config.index);
    let generation = state.read().expect("index state").store.generation();
    let now = crate::startup::now();
    let mut scheduled: BTreeMap<_, _> = roots
        .iter()
        .map(|root| {
            let present = state
                .read()
                .expect("index state")
                .store
                .find(&root.to_string_lossy())
                .is_some();
            let remaining = if present {
                freshness.remaining(root, generation, now, config.index.startup_rescan_after)
            } else {
                0
            };
            (
                root.clone(),
                quiet.now().saturating_add(Duration::from_secs(
                    remaining.max(config.index.startup_rescan_delay),
                )),
            )
        })
        .collect();
    let stale = roots
        .iter()
        .filter(|root| freshness.due(root, generation, now, config.index.startup_rescan_after))
        .count();
    event(
        &cache,
        format_args!(
            "startup catch-up: {} stale, {} recent volumes; delay={}s",
            stale,
            roots.len() - stale,
            config.index.startup_rescan_delay
        ),
    );
    let config_tx = tx.clone();
    let _config_watch =
        glaze_fswatch::Watch::files(&glaze_config::dir()?, &["config.json"], move || {
            let _ = config_tx.try_send(Change::RulesChanged);
        })?;
    let _background = Background::enter();
    let mut initializing = false;
    let mut pending_paths = BTreeSet::new();
    let mut pending_overflows = BTreeSet::new();
    let mut pending_directories = BTreeSet::new();
    let mut dirty = None::<Duration>;
    // Something waits for disk space.
    let mut full = false;
    let mut trim_at = Some(quiet.now() + Duration::from_secs(2));
    let mut current_config = config.index;
    let mut completed = None::<Vec<PathBuf>>;
    let mut catchup_config = None;
    loop {
        let catchup_at = scheduled.values().copied().min();
        if !initializing && !quiet.paused() && catchup_at.is_some_and(|at| quiet.now() >= at) {
            let initial = state.clone();
            let selected: Vec<_> = scheduled
                .iter()
                .filter(|(_, at)| **at <= quiet.now())
                .map(|(root, _)| root.clone())
                .collect();
            for root in &selected {
                scheduled.remove(root);
            }
            let selected: Vec<_> = selected
                .into_iter()
                .filter(|root| roots.contains(root))
                .collect();
            let scan_tx = tx.clone();
            let config = current_config.clone();
            catchup_config = Some(config.clone());
            initializing = true;
            state.write().expect("index state").scanning = true;
            std::thread::Builder::new().name("index-catchup".into()).spawn(move || {
                let _background = Background::enter();
                let _budget = crate::budget::Budget::enter();
                let mut complete = Vec::new();
                for root in selected {
                    let cache = initial.read().expect("index state").cache.clone();
                    let freshness = crate::startup::Freshness::load(&cache, &config);
                    match freshness.changed_top_level(&root) {
                        Ok(changed) => event(&cache, format_args!("catch-up {}: {} changed top-level markers; recursive drift unverified, full fallback", root.display(), changed.len())),
                        Err(error) => event(&cache, format_args!("catch-up {}: markers unavailable ({error:#}); full fallback", root.display())),
                    }
                    // Markers are hints, not recursive change tokens. Do not lose deep
                    // edits/size changes by treating a matching ancestor as proof.
                    match reconcile(&initial, &root, true) {
                        Ok(true) => complete.push(root),
                        Ok(false) => {}
                        Err(error) => {
                            event(&cache, format_args!("catch-up {}: {error:#}", root.display()));
                            offline_root(&initial, &root);
                        }
                    }
                }
                let _ = scan_tx.send(Change::InitialDone(complete));
            })?;
        }
        let trim_wait = trim_at.map(|at| at.saturating_sub(quiet.now()));
        let mut wait = if quiet.paused() || initializing {
            None
        } else if full {
            Some(trim_wait.map_or(room::RETRY, |t| t.min(room::RETRY)))
        } else if dirty.is_some() {
            Some(trim_wait.map_or(Duration::from_secs(2), |t| t.min(Duration::from_secs(2))))
        } else {
            trim_wait
        };
        if !initializing
            && !quiet.paused()
            && let Some(at) = catchup_at
        {
            let until = at.saturating_sub(quiet.now());
            wait = Some(wait.map_or(until, |other| other.min(until)));
        }
        let message = if let Some(wait) = wait {
            rx.recv_timeout(wait)
        } else {
            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };
        // The bounded watch channel retains events while the writer is parked.
        // The query server can still read the current generation.
        crate::budget::memory_checkpoint();
        match message {
            Ok(first) => {
                let mut paths = BTreeSet::new();
                let mut overflows = BTreeSet::new();
                let mut directories = BTreeSet::new();
                for change in std::iter::once(first).chain(rx.try_iter().take(255)) {
                    match change {
                        Change::Activity => {}
                        Change::Rescan => {
                            scheduled.extend(roots.iter().map(|root| (root.clone(), quiet.now())));
                            event(&cache, "manual full rescan requested");
                        }
                        Change::VolumesChanged => {
                            if discover {
                                let available: BTreeSet<_> = scan::volumes().into_iter().collect();
                                for root in
                                    roots.difference(&available).cloned().collect::<Vec<_>>()
                                {
                                    watches.remove(&root);
                                    roots.remove(&root);
                                    offline_root(&state, &root);
                                    dirty.get_or_insert_with(|| quiet.now());
                                    event(
                                        &cache,
                                        format_args!("volume {} offline", root.display()),
                                    );
                                }
                                for root in available {
                                    if watches.contains_key(&root)
                                        && !state
                                            .read()
                                            .expect("index state")
                                            .offline
                                            .contains(&root)
                                    {
                                        continue;
                                    }
                                    watches.remove(&root);
                                    match watch::start(
                                        root.clone(),
                                        tx.clone(),
                                        rules.clone(),
                                        quiet.clone(),
                                    ) {
                                        Ok(watch) => {
                                            watches.insert(root.clone(), watch);
                                            roots.insert(root.clone());
                                            state
                                                .write()
                                                .expect("index state")
                                                .offline
                                                .remove(&root);
                                            overflows.insert(root);
                                        }
                                        Err(error) => {
                                            eprintln!(
                                                "watch {} still offline: {error:#}",
                                                root.display()
                                            );
                                            offline_root(&state, &root);
                                            roots.remove(&root);
                                        }
                                    }
                                }
                            }
                        }
                        Change::RulesChanged => {
                            if let Ok(config) = glaze_config::Config::load()
                                && config.index != current_config
                            {
                                match Rules::new(&config.index, &cache) {
                                    Ok(next) => {
                                        let rules_changed = config.index.exclude
                                            != current_config.exclude
                                            || config.index.include != current_config.include;
                                        *rules.write().expect("index rules") = next;
                                        current_config = config.index;
                                        if rules_changed {
                                            overflows.extend(roots.iter().cloned());
                                        }
                                    }
                                    Err(error) => eprintln!("invalid index rules: {error:#}"),
                                }
                            }
                        }
                        Change::InitialDone(roots) => {
                            initializing = false;
                            completed = Some(roots);
                            dirty = Some(quiet.now());
                            trim_at = Some(quiet.now() + Duration::from_secs(2));
                        }
                        Change::Queried => {
                            if !initializing {
                                trim_at = Some(quiet.now() + Duration::from_secs(2));
                            }
                        }
                        Change::Paths {
                            root,
                            paths: changed,
                        } => {
                            if roots.contains(&root) {
                                paths
                                    .extend(changed.into_iter().filter(|p| !p.starts_with(&cache)));
                            }
                        }
                        Change::Directories {
                            root,
                            paths: changed,
                        } => {
                            if roots.contains(&root) {
                                directories.extend(changed);
                            }
                        }
                        Change::Overflow(root) => {
                            if roots.contains(&root) {
                                overflows.insert(root);
                            }
                        }
                        Change::Failed { root, error } => {
                            if watches.get(&root).is_some_and(|watch| watch.failed()) {
                                event(
                                    &cache,
                                    format_args!("watch {} offline: {error}", root.display()),
                                );
                                watches.remove(&root);
                                roots.remove(&root);
                                offline_root(&state, &root);
                                dirty.get_or_insert_with(|| quiet.now());
                            }
                        }
                    }
                }
                // Keep draining watch completions during initial scans. Applying them before
                // import would race the scan; blocking the reader would overflow the kernel
                // buffer. A deduplicated set retains only the final state of each changed path.
                if initializing || quiet.paused() {
                    pending_paths.extend(paths);
                    pending_overflows.extend(overflows);
                    pending_directories.extend(directories);
                    // Small edits retain their precise names until resume.
                    // Collapse large bursts back to bounded directory replay.
                    if quiet.paused() && pending_paths.len() > watch::MAX_DIRTY {
                        pending_directories.extend(
                            std::mem::take(&mut pending_paths)
                                .into_iter()
                                .filter_map(|path| path.parent().map(Path::to_owned)),
                        );
                    }
                    if pending_paths.len() > 128_000 {
                        pending_overflows.extend(
                            roots
                                .iter()
                                .filter(|root| {
                                    pending_paths.iter().any(|path| path.starts_with(root))
                                })
                                .cloned(),
                        );
                        pending_paths.clear();
                    }
                    if pending_directories.len() > watch::MAX_DIRTY {
                        pending_overflows.extend(
                            roots
                                .iter()
                                .filter(|root| {
                                    pending_directories
                                        .iter()
                                        .any(|path| path.starts_with(root))
                                })
                                .cloned(),
                        );
                        pending_directories.clear();
                    }
                    continue;
                }
                if !pending_paths.is_empty() {
                    let rules = rules.read().expect("index rules");
                    pending_paths.retain(|path| rules.notify(path));
                    paths.append(&mut pending_paths);
                }
                // Replay belongs to catch-up too; retain its one-thread budget through
                // the durable checkpoint before certifying any volume as recent.
                let _replay_budget = completed.as_ref().map(|_| crate::budget::Budget::enter());
                overflows.append(&mut pending_overflows);
                directories.append(&mut pending_directories);
                overflows.retain(|root| roots.contains(root));
                let online = |path: &Path| roots.iter().any(|root| path.starts_with(root));
                paths.retain(|path| online(path));
                directories.retain(|path| online(path) && !path.starts_with(&cache));
                if !paths.is_empty() || !overflows.is_empty() || !directories.is_empty() {
                    dirty.get_or_insert_with(|| quiet.now());
                }
                let mut verified_roots = Vec::new();
                for root in &overflows {
                    event(&cache, format_args!("reconcile root {}", root.display()));
                    match reconcile(&state, root, true) {
                        Ok(true) => verified_roots.push(root.clone()),
                        Ok(false) => {}
                        Err(error) => {
                            eprintln!("reconcile {} offline: {error:#}", root.display());
                            offline_root(&state, root);
                        }
                    }
                    trim_at = Some(quiet.now() + Duration::from_secs(2));
                }
                let mut replayed = overflows.clone();
                for directory in directories {
                    if !directory
                        .ancestors()
                        .any(|parent| replayed.contains(parent))
                    {
                        event(
                            &cache,
                            format_args!("replay directory {}", directory.display()),
                        );
                        if roots.contains(&directory) {
                            if reconcile(&state, &directory, true)? {
                                verified_roots.push(directory.clone());
                            }
                        } else {
                            reconcile(&state, &directory, false)?;
                        }
                        replayed.insert(directory);
                    }
                }
                apply_paths(&state, paths, &mut replayed)?;
                if dirty.is_some_and(|t| quiet.now().saturating_sub(t) >= Duration::from_secs(120))
                {
                    full = !checkpoint_changes(&state, &snapshot)?;
                    dirty = dirty.filter(|_| full);
                    trim_at = Some(quiet.now() + Duration::from_secs(2));
                }
                let catchup_finished = completed.is_some();
                if let Some(scanned_roots) = completed.take()
                    && catchup_config
                        .take()
                        .is_some_and(|config: glaze_config::IndexConfig| {
                            config.exclude == current_config.exclude
                                && config.include == current_config.include
                        })
                {
                    verified_roots.extend(scanned_roots);
                }
                if catchup_finished || !verified_roots.is_empty() {
                    full = !checkpoint_changes(&state, &snapshot)?;
                    dirty = dirty.filter(|_| full);
                    // The next start may only skip a scan that is on disk.
                    if !full && !verified_roots.is_empty() {
                        let mut freshness =
                            crate::startup::Freshness::load(&cache, &current_config);
                        let state = state.read().expect("index state");
                        for root in verified_roots {
                            if !state.offline.contains(&root) {
                                freshness.complete(&root, &state.store, crate::startup::now());
                                scheduled.remove(&root);
                            }
                        }
                        if let Err(error) = freshness.save(&cache) {
                            event(&cache, format_args!("save scan freshness: {error:#}"));
                        }
                    }
                }
                if catchup_finished {
                    state.write().expect("index state").scanning = false;
                    event(
                        &cache,
                        "initial reconciliation and notification replay complete",
                    );
                }
                full |= !state.read().expect("index state").room.waiting.is_empty();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !initializing && dirty.is_some() {
                    full = !checkpoint_changes(&state, &snapshot)?;
                    dirty = dirty.filter(|_| full);
                }
                let mut current = state.write().expect("index state");
                if !initializing && full && current.room.fits(&current.cache, 2) {
                    let waiting = std::mem::take(&mut current.room.waiting);
                    if !waiting.is_empty() {
                        let (whole, parts) =
                            waiting.into_iter().partition(|path| roots.contains(path));
                        pending_overflows.extend::<BTreeSet<_>>(whole);
                        pending_directories.extend::<BTreeSet<_>>(parts);
                        // Any message replays what is pending.
                        let _ = tx.try_send(Change::Activity);
                    }
                }
                full = dirty.is_some() && full || !current.room.waiting.is_empty();
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if !initializing && !quiet.paused() && trim_at.is_some_and(|at| quiet.now() >= at) {
            trim_working_set();
            trim_at = None;
        }
    }
    Ok(())
}

pub fn cli(args: Vec<String>) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("--bench-replay") => {
            let snapshot = PathBuf::from(
                args.get(1)
                    .context("--bench-replay SNAPSHOT ROOT SCRATCH_PARENT")?,
            );
            let root = PathBuf::from(
                args.get(2)
                    .context("--bench-replay SNAPSHOT ROOT SCRATCH_PARENT")?,
            );
            let parent = PathBuf::from(
                args.get(3)
                    .context("--bench-replay SNAPSHOT ROOT SCRATCH_PARENT")?,
            );
            std::fs::create_dir_all(&parent)?;
            let cache = parent.join(format!(
                "replay-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_millis()
            ));
            std::fs::create_dir(&cache)?;
            let mut store = Store::open(&snapshot)?;
            anyhow::ensure!(
                store.find(&root.to_string_lossy()).is_some(),
                "replay root absent from snapshot"
            );
            let offline = hide_missing_roots(&mut store, &scan::volumes());
            let config = glaze_config::Config::load()?;
            let state = RwLock::new(State {
                store,
                offline,
                room: Room::default(),
                scanning: false,
                cache: cache.clone(),
                activity: None,
                rules: Arc::new(RwLock::new(Rules::new(
                    &config.index,
                    snapshot.parent().context("snapshot parent")?,
                )?)),
                quiet: Arc::new(crate::quiet::Quiet::default()),
            });
            let _background = Background::enter();
            let at = Instant::now();
            reconcile(&state, &root, false)?;
            let seconds = at.elapsed().as_secs_f64();
            let sizes = state
                .read()
                .expect("index state")
                .store
                .sizes(&root.to_string_lossy(), 1);
            anyhow::ensure!(
                !sizes.is_empty(),
                "replay removed the requested root; check its path/metadata"
            );
            let mut memory =
                windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX::default();
            memory.cb = size_of_val(&memory) as u32;
            // SAFETY: queries this benchmark process into correctly sized memory counters.
            unsafe {
                windows::Win32::System::ProcessStatus::GetProcessMemoryInfo(
                    windows::Win32::System::Threading::GetCurrentProcess(),
                    (&mut memory
                        as *mut windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX)
                        .cast(),
                    size_of_val(&memory) as u32,
                )?;
            }
            println!(
                "{}",
                serde_json::json!({"root":root,"seconds":seconds,"sizes":sizes,"peak_working_set_bytes":memory.PeakWorkingSetSize,"peak_private_bytes":memory.PeakPagefileUsage,"private_bytes":memory.PrivateUsage,"live_service_modified":false})
            );
            drop(state);
            std::fs::remove_dir_all(cache)?;
            Ok(())
        }
        Some("--bench-offline-query") => {
            let path = PathBuf::from(args.get(1).context("--bench-offline-query SNAPSHOT ROOT")?);
            let root = PathBuf::from(args.get(2).context("--bench-offline-query SNAPSHOT ROOT")?);
            let mut store = Store::open(&path)?;
            anyhow::ensure!(
                store.roots().contains(&root),
                "benchmark root is absent from snapshot"
            );
            store.mark_offline(&root);
            let mut samples = Vec::new();
            let mut forms = serde_json::Map::new();
            for query in BENCH_QUERIES {
                let mut times = Vec::new();
                for _ in 0..20 {
                    let at = Instant::now();
                    let hits = query::search(&store, query, 50);
                    anyhow::ensure!(
                        hits.iter()
                            .all(|hit| !Path::new(&hit.path).starts_with(&root)),
                        "offline hit escaped filtering"
                    );
                    std::hint::black_box(hits);
                    times.push(at.elapsed().as_secs_f64() * 1000.0);
                }
                times.sort_by(f64::total_cmp);
                forms.insert(
                    query.into(),
                    serde_json::json!({"p50_ms":times[10],"p95_ms":times[19]}),
                );
                samples.extend(times);
            }
            samples.sort_by(f64::total_cmp);
            println!(
                "{}",
                serde_json::json!({"offline_root":root,"entries":store.len()-1,"queries":samples.len(),"p50_ms":samples[samples.len()/2],"p95_ms":samples[samples.len()*95/100],"max_ms":samples.last(),"by_query":forms})
            );
            Ok(())
        }
        Some("--query" | "--sizes" | "--status" | "--rescan") => {
            let request = match args[0].as_str() {
                "--query" => Request::Search {
                    query: args[1..].join(" "),
                    limit: 50,
                },
                "--sizes" => Request::Sizes {
                    path: args.get(1).context("--sizes PATH")?.clone(),
                    limit: 50,
                },
                "--rescan" => Request::Rescan,
                _ => Request::Status,
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&pipe::request(&request, 5000)?)?
            );
            Ok(())
        }
        Some("--bench") => benchmark(
            args.get(1)
                .and_then(|s| s.parse().ok())
                .unwrap_or(1_000_000),
        ),
        Some("--bench-load") => {
            let path = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or(cache_dir()?.join("snapshot.bin"));
            let at = Instant::now();
            let store = Store::open(&path)?;
            let load_ms = at.elapsed().as_secs_f64() * 1000.0;
            let mut memory =
                windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX::default();
            memory.cb = size_of_val(&memory) as u32;
            // SAFETY: current-process counters, correctly sized output structure.
            unsafe {
                windows::Win32::System::ProcessStatus::GetProcessMemoryInfo(
                    windows::Win32::System::Threading::GetCurrentProcess(),
                    (&mut memory
                        as *mut windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX)
                        .cast(),
                    size_of_val(&memory) as u32,
                )?;
            }
            println!(
                "{}",
                serde_json::json!({"entries":store.len()-1,"load_ms":load_ms,"snapshot_bytes":std::fs::metadata(path)?.len(),"peak_working_set_bytes":memory.PeakWorkingSetSize,"working_set_bytes":memory.WorkingSetSize,"private_bytes":memory.PrivateUsage})
            );
            Ok(())
        }
        Some("--bench-query") => {
            let mut times = Vec::new();
            let cold = args.iter().any(|arg| arg == "--cold");
            let queries = BENCH_QUERIES;
            let rounds = if cold {
                1
            } else {
                args.get(1).and_then(|s| s.parse().ok()).unwrap_or(20)
            };
            if !cold {
                for query in queries {
                    pipe::request(
                        &Request::Search {
                            query: query.into(),
                            limit: 50,
                        },
                        5000,
                    )?;
                }
            }
            let mut samples = Vec::new();
            for _ in 0..rounds {
                for query in queries {
                    if cold {
                        std::thread::sleep(Duration::from_millis(2500));
                    }
                    let started = Instant::now();
                    let answer = pipe::request(
                        &Request::Search {
                            query: query.into(),
                            limit: 50,
                        },
                        5000,
                    )?;
                    times.push((
                        started.elapsed().as_secs_f64() * 1000.0,
                        answer.elapsed_us as f64 / 1000.0,
                    ));
                    samples.push(serde_json::json!({"query":query,"pipe_ms":times.last().expect("sample").0,"server_ms":answer.elapsed_us as f64 / 1000.0,"hits":answer.hits.len()}));
                }
            }
            times.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut server: Vec<_> = times.iter().map(|sample| sample.1).collect();
            server.sort_by(f64::total_cmp);
            println!(
                "{}",
                serde_json::json!({"cold_after_quiet_trim":cold,"queries":times.len(), "p50_ms":times[times.len()/2].0, "p95_ms":times[times.len()*95/100].0, "max_ms":times.last().expect("samples").0,"p50_server_ms":server[server.len()/2],"p95_server_ms":server[server.len()*95/100],"samples":samples})
            );
            Ok(())
        }
        Some("--bench-snapshot") => {
            let path = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or(cache_dir()?.join("snapshot.bin"));
            let mut store = Store::open(&path)?;
            let mut segments = Vec::new();
            for overlay in [false, true] {
                if overlay
                    && let Err(error) = store.load_changes(&path.with_file_name("changes.json"))
                {
                    segments.push(serde_json::json!({"overlay":true,"error":format!("{error:#}")}));
                    break;
                }
                let mut rows = Vec::new();
                for text in BENCH_QUERIES {
                    let parsed = query::Query::parse(text);
                    let filter = crate::names::Filter::new(
                        &parsed.terms,
                        &parsed.extensions,
                        parsed.directory,
                    );
                    let profile = Instant::now();
                    let (blocks, bytes) = store.candidate_blocks(&filter);
                    let filter_ms = profile.elapsed().as_secs_f64() * 1000.0;
                    let mut times = Vec::new();
                    for _ in 0..20 {
                        let at = Instant::now();
                        std::hint::black_box(query::search(&store, text, 50));
                        times.push(at.elapsed().as_secs_f64() * 1000.0);
                    }
                    times.sort_by(f64::total_cmp);
                    rows.push(
                        serde_json::json!({"query":text,"p50_ms":times[10],"p95_ms":times[19],"filter_ms":filter_ms,"possible_blocks":blocks,"possible_name_bytes":bytes,"total_blocks":store.search_blocks()}),
                    );
                }
                segments.push(serde_json::json!({"overlay":overlay,"entries":store.len()-1,"overlay_records":store.overlay_len(),"queries":rows}));
            }
            println!("{}", serde_json::to_string(&segments)?);
            Ok(())
        }
        Some("--bench-scan") => {
            let root = PathBuf::from(args.get(1).context("--bench-scan PATH")?);
            for fetch in [Fetch::Basic, Fetch::Large, Fetch::Large, Fetch::Basic] {
                let scanned = scan::scan(&root, fetch)?;
                println!(
                    "{}",
                    serde_json::json!({"root":root,"fetch":format!("{fetch:?}"),"seconds":scanned.seconds,"entries":scanned.store.len()-1,"denied":scanned.denied})
                );
            }
            Ok(())
        }
        Some("--root") => run_roots(
            vec![PathBuf::from(args.get(1).context("--root PATH [CACHE]")?)],
            args.get(2).map(PathBuf::from).unwrap_or(cache_dir()?),
            false,
        ),
        Some("--parent") => {
            let pid: u32 = args.get(1).context("--parent PID")?.parse()?;
            use windows::Win32::System::Threading::*;
            // SAFETY: wait-only handle; the service exits if its supervising core disappears.
            let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid)? };
            let raw = handle.0 as usize;
            std::thread::Builder::new()
                .name("index-parent".into())
                .spawn(move || {
                    // SAFETY: owned live process handle, closed immediately after its wait.
                    unsafe {
                        WaitForSingleObject(
                            windows::Win32::Foundation::HANDLE(raw as *mut _),
                            INFINITE,
                        );
                        let _ = windows::Win32::Foundation::CloseHandle(
                            windows::Win32::Foundation::HANDLE(raw as *mut _),
                        );
                    }
                    std::process::exit(0);
                })?;
            run(scan::volumes(), cache_dir()?)
        }
        None => run(scan::volumes(), cache_dir()?),
        _ => bail!(
            "glaze-index [--query QUERY | --sizes PATH | --status | --rescan | --bench [COUNT] | --bench-query | --bench-scan PATH | --root PATH [CACHE]]"
        ),
    }
}

fn benchmark(count: usize) -> Result<()> {
    let path = std::env::temp_dir().join(format!("glaze-index-bench-{}.bin", std::process::id()));
    let mut store = Store::new();
    let root = store.insert(0, "X:", DIRECTORY, 0, 0);
    for i in 0..count {
        store.insert(
            root,
            &format!("project-{i:07}-report.txt"),
            128,
            i as u64,
            i as u32,
        );
    }
    store.roll_up();
    store.save(&path)?;
    drop(store);
    let started = Instant::now();
    let store = Store::open(&path)?;
    let load_ms = started.elapsed().as_secs_f64() * 1000.0;
    let queries = [
        "report",
        "000123",
        "missing",
        "project-0000500",
        "ext:txt report",
        "file:report",
        "folder:report",
        "path:X: report",
        "path:nonexistent report",
    ];
    let mut elapsed = Vec::new();
    let mut by_query = serde_json::Map::new();
    for query in queries {
        let mut samples = Vec::new();
        for _ in 0..20 {
            let at = Instant::now();
            std::hint::black_box(query::search(&store, query, 50));
            samples.push(at.elapsed().as_secs_f64() * 1000.0);
        }
        samples.sort_by(f64::total_cmp);
        by_query.insert(
            query.into(),
            serde_json::json!({"p50_ms":samples[10],"p95_ms":samples[19]}),
        );
        elapsed.extend(samples);
    }
    elapsed.sort_by(f64::total_cmp);
    let mut memory = windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX::default();
    memory.cb = size_of_val(&memory) as u32;
    // SAFETY: querying this process into a correctly sized extended counter structure.
    unsafe {
        windows::Win32::System::ProcessStatus::GetProcessMemoryInfo(
            windows::Win32::System::Threading::GetCurrentProcess(),
            (&mut memory as *mut windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX)
                .cast(),
            size_of_val(&memory) as u32,
        )?;
    }
    let lookup_started = Instant::now();
    std::hint::black_box(store.child(root, "PROJECT-0000500-REPORT.TXT"));
    let lookup_ms = lookup_started.elapsed().as_secs_f64() * 1000.0;
    let mut after_lookup =
        windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX::default();
    after_lookup.cb = size_of_val(&after_lookup) as u32;
    // SAFETY: same current-process query and correctly sized counter output as above.
    unsafe {
        windows::Win32::System::ProcessStatus::GetProcessMemoryInfo(
            windows::Win32::System::Threading::GetCurrentProcess(),
            (&mut after_lookup
                as *mut windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX)
                .cast(),
            size_of_val(&after_lookup) as u32,
        )?;
    }
    trim_working_set();
    let mut trimmed = windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX::default();
    trimmed.cb = size_of_val(&trimmed) as u32;
    // SAFETY: current process, correctly sized output counter structure.
    unsafe {
        windows::Win32::System::ProcessStatus::GetProcessMemoryInfo(
            windows::Win32::System::Threading::GetCurrentProcess(),
            (&mut trimmed
                as *mut windows::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX)
                .cast(),
            size_of_val(&trimmed) as u32,
        )?;
    }
    let cold = Instant::now();
    std::hint::black_box(query::search(&store, "report", 50));
    let post_trim_query_ms = cold.elapsed().as_secs_f64() * 1000.0;
    println!(
        "{}",
        serde_json::json!({"entries":count,"record_bytes":size_of::<crate::store::Record>(),"snapshot_bytes":std::fs::metadata(&path)?.len(),"load_ms":load_ms,"queries":elapsed.len(),"p50_ms":elapsed[elapsed.len()/2],"p95_ms":elapsed[elapsed.len()*95/100],"max_ms":elapsed.last(),"by_query":by_query,"private_bytes":memory.PrivateUsage,"peak_pagefile_bytes":memory.PeakPagefileUsage,"working_set_bytes":memory.WorkingSetSize,"private_with_wide_lookup_bytes":after_lookup.PrivateUsage,"wide_lookup_build_ms":lookup_ms,"trimmed_working_set_bytes":trimmed.WorkingSetSize,"first_query_after_trim_ms":post_trim_query_ms})
    );
    drop(store);
    std::fs::remove_file(&path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_commit_failure_is_not_snapshot_corruption() {
        let oom =
            anyhow::Error::from(std::io::Error::from_raw_os_error(1455)).context("map snapshot");
        assert!(memory_error(&oom));
        assert!(!memory_error(&std::io::Error::from_raw_os_error(2).into()));
        assert!(!memory_error(&anyhow::anyhow!("bad index header")));
    }

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn native_watch_latency_updates_search_without_root_rescan() {
        let base = std::env::temp_dir().join(format!(
            "glaze-live-watch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&base).unwrap();
        let _fixture = Fixture(base.clone());
        let root = base.join("watched");
        let cache = base.join("cache");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&cache).unwrap();
        let rules = Arc::new(RwLock::new(
            Rules::new(
                &glaze_config::IndexConfig {
                    // The test profile itself may live under an excluded temp directory.
                    include: vec![format!("{}/**", root.to_string_lossy().replace('\\', "/"))],
                    ..Default::default()
                },
                &cache,
            )
            .unwrap(),
        ));
        let quiet = Arc::new(crate::quiet::Quiet::default());
        let snapshot = cache.join("snapshot.bin");
        let sentinel = root.join("untouched.txt");
        let replaced = root.join("replacement");
        std::fs::write(&sentinel, b"").unwrap();
        std::fs::write(&replaced, b"").unwrap();
        let initial = scan::subtree(&root, Fetch::Basic, &rules.read().unwrap(), &quiet).unwrap();
        initial.store.save(&snapshot).unwrap();
        let store = Store::open(&snapshot).unwrap();
        let generation = store.generation();
        let sentinel_id = store.find(&sentinel.to_string_lossy()).unwrap();
        let state = RwLock::new(State {
            store,
            scanning: false,
            cache,
            activity: None,
            rules: rules.clone(),
            quiet: quiet.clone(),
            offline: BTreeSet::new(),
            room: Room::default(),
        });

        // Replay an unchanged file, then a file replaced by a populated directory
        // at the same path. Only the final path survives event coalescing.
        apply(&state, &sentinel).unwrap();
        assert_eq!(state.read().unwrap().store.overlay_len(), 0);
        std::fs::remove_file(&replaced).unwrap();
        std::fs::create_dir(&replaced).unwrap();
        std::fs::write(replaced.join("inside.txt"), b"").unwrap();
        apply(&state, &replaced).unwrap();
        assert_eq!(
            query::search(&state.read().unwrap().store, "inside.txt", 1).len(),
            1
        );

        let branch = root.join("project");
        let nested = branch.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let marker = nested.join("sample.csproj");
        let source = nested.join("source.txt");
        std::fs::write(&marker, b"").unwrap();
        std::fs::write(&source, b"").unwrap();
        let mut replayed = BTreeSet::new();
        apply_paths(
            &state,
            BTreeSet::from([marker, source.clone()]),
            &mut replayed,
        )
        .unwrap();
        assert_eq!(replayed, BTreeSet::from([branch]));
        assert!(
            state
                .read()
                .unwrap()
                .store
                .find(&source.to_string_lossy())
                .is_some()
        );

        // This parent was created while the watcher was offline. The first
        // notification below it must make the missing branch searchable.
        let parent = root.join("offline").join("nested");
        std::fs::create_dir_all(&parent).unwrap();
        let (tx, rx) = mpsc::sync_channel(256);
        let _watch = watch::start(root.clone(), tx, rules, quiet).unwrap();
        let wait =
            |label: &str, start: Instant, present: &[&Path], absent: &[&Path], bytes: u64| {
                let timeout = Duration::from_secs(5);
                loop {
                    assert!(start.elapsed() < timeout, "{label} timed out");
                    let change = rx
                        .recv_timeout(timeout.saturating_sub(start.elapsed()))
                        .unwrap_or_else(|error| panic!("{label}: {error}"));
                    let Change::Paths {
                        root: watched,
                        paths,
                    } = change
                    else {
                        panic!("{label}: expected precise notifications, got {change:?}");
                    };
                    assert_eq!(watched, root);
                    let mut replayed = BTreeSet::new();
                    apply_paths(&state, paths.into_iter().collect(), &mut replayed).unwrap();
                    assert!(!replayed.contains(&root));
                    let state = state.read().unwrap();
                    let store = &state.store;
                    assert_eq!(store.generation(), generation);
                    assert_eq!(store.find(&sentinel.to_string_lossy()), Some(sentinel_id));
                    let found = |path: &Path| {
                        let name = path.file_name().unwrap().to_str().unwrap();
                        query::search(store, name, 10)
                            .iter()
                            .any(|hit| Path::new(&hit.path) == path)
                    };
                    if present.iter().all(|path| found(path))
                        && absent.iter().all(|path| !found(path))
                        && store.record(1).size == bytes
                    {
                        println!("{label} to searchable state: {:?}", start.elapsed());
                        break;
                    }
                }
            };

        let file = parent.join("first.txt");
        let folder = root.join("created");
        let moved = folder.join("renamed.txt");
        let renamed = root.join("renamed-folder");
        let child = renamed.join("renamed.txt");
        let start = Instant::now();
        std::fs::write(&file, b"abc").unwrap();
        wait("create file", start, &[&file, &parent], &[], 3);
        let start = Instant::now();
        std::fs::create_dir(&folder).unwrap();
        wait("create folder", start, &[&folder], &[], 3);
        let start = Instant::now();
        std::fs::rename(&file, &moved).unwrap();
        wait("move and rename file", start, &[&moved], &[&file], 3);
        let start = Instant::now();
        std::fs::rename(&folder, &renamed).unwrap();
        wait(
            "rename folder",
            start,
            &[&renamed, &child],
            &[&folder, &moved],
            3,
        );
        let start = Instant::now();
        std::fs::remove_file(&child).unwrap();
        wait("delete file", start, &[], &[&child], 0);
        let start = Instant::now();
        std::fs::remove_dir(&renamed).unwrap();
        wait("delete folder", start, &[], &[&renamed], 0);
    }

    #[test]
    fn large_live_subtree_streams_a_generation_instead_of_a_large_overlay() {
        let root = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("fixtures")
            .join(format!("glaze-large-replay-{}", std::process::id()));
        let _fixture = Fixture(root.clone());
        let scratch = root.join("project");
        let cache = root.join("cache");
        std::fs::create_dir_all(&scratch).unwrap();
        let rules = Arc::new(RwLock::new(
            Rules::new(
                &glaze_config::IndexConfig {
                    include: vec![format!("{}/**", root.to_string_lossy().replace('\\', "/"))],
                    ..Default::default()
                },
                &cache,
            )
            .unwrap(),
        ));
        let quiet = Arc::new(crate::quiet::Quiet::default());
        let scanned = scan::subtree(&root, Fetch::Basic, &rules.read().unwrap(), &quiet).unwrap();
        let state = RwLock::new(State {
            store: scanned.store,
            offline: BTreeSet::new(),
            room: Room::default(),
            scanning: false,
            cache: cache.clone(),
            activity: None,
            rules,
            quiet,
        });
        for i in 0..26_000 {
            std::fs::write(scratch.join(format!("{i}.txt")), b"123").unwrap();
        }
        reconcile(&state, &scratch, false).unwrap();
        let state = state.read().unwrap();
        assert!(cache.join("snapshot.bin").exists());
        assert_eq!(state.store.overlay_len(), 0);
        let sizes = state.store.sizes(&scratch.to_string_lossy(), 1);
        assert_eq!(sizes[0].files, 26_000);
        assert_eq!(sizes[0].size, 78_000);
        assert!(!sizes[0].size_unknown);
        assert_eq!(query::search(&state.store, "file:25999.txt", 1).len(), 1);
    }

    #[test]
    fn paused_native_burst_replays_one_subtree_and_preserves_queryable_sizes() {
        let root = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("fixtures")
            .join(format!("glaze-paused-replay-{}", std::process::id()));
        let _fixture = Fixture(root.clone());
        let project = root.join("project");
        let scratch = project.join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let rules = Arc::new(RwLock::new(
            Rules::new(
                &glaze_config::IndexConfig {
                    include: vec![format!("{}/**", root.to_string_lossy().replace('\\', "/"))],
                    ..Default::default()
                },
                &root.join("cache"),
            )
            .unwrap(),
        ));
        let quiet = Arc::new(crate::quiet::Quiet::default());
        let scanned = scan::subtree(&root, Fetch::Basic, &rules.read().unwrap(), &quiet).unwrap();
        let state = RwLock::new(State {
            store: scanned.store,
            offline: BTreeSet::new(),
            room: Room::default(),
            scanning: false,
            cache: root.join("cache"),
            activity: None,
            rules: rules.clone(),
            quiet: quiet.clone(),
        });
        assert!(
            state
                .read()
                .unwrap()
                .store
                .find(&scratch.to_string_lossy())
                .is_some(),
            "fixture directory must be indexed before pause"
        );
        quiet.set_paused_for_test(true);
        let (tx, rx) = mpsc::sync_channel(256);
        let watch = watch::start(root.clone(), tx, rules, quiet.clone()).unwrap();
        let started = Instant::now();
        let files = 20_000u32;
        let suffix = format!("{}-resume.txt", "x".repeat(100));
        for i in 0..files {
            std::fs::write(scratch.join(format!("{i:06}-{suffix}")), [0; 128]).unwrap();
        }
        let burst_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut directories = BTreeSet::new();
        let mut modified = BTreeSet::new();
        let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(watch);
        for change in std::iter::once(first).chain(rx.try_iter()) {
            match change {
                Change::Directories {
                    root: watched,
                    paths,
                } => {
                    assert_eq!(watched, root);
                    directories.extend(paths);
                }
                Change::Paths { paths, .. } => modified.extend(paths),
                other => panic!("unexpected paused notification: {other:?}"),
            }
        }
        assert_eq!(directories, BTreeSet::from([scratch.clone()]));
        assert!(modified.iter().all(|path| path.starts_with(&scratch)));
        assert!(quiet.paused());
        let sizes = state
            .read()
            .unwrap()
            .store
            .sizes(&scratch.to_string_lossy(), 1);
        assert_eq!(sizes[0].files, 0, "pause cannot mutate the store");
        assert_eq!(sizes[0].size, 0);
        quiet.set_paused_for_test(false);
        let resumed = Instant::now();
        let mut replayed = BTreeSet::new();
        for directory in &directories {
            if !directory
                .ancestors()
                .any(|parent| replayed.contains(parent))
            {
                reconcile(&state, directory, false).unwrap();
                replayed.insert(directory.clone());
            }
        }
        let replay_ms = resumed.elapsed().as_secs_f64() * 1000.0;
        let state = state.read().unwrap();
        let sizes = state.store.sizes(&scratch.to_string_lossy(), 1);
        assert_eq!(sizes[0].files, files);
        assert_eq!(sizes[0].size, u64::from(files) * 128);
        assert!(!sizes[0].size_unknown);
        assert_eq!(
            query::search(&state.store, &format!("000000-{suffix}"), 50).len(),
            1
        );
        println!(
            "{}",
            serde_json::json!({"fixture":"offline-real-native-watch", "files":files, "bytes":u64::from(files)*128, "burst_ms":burst_ms, "replay_ms":replay_ms, "dirty_directories":directories.len(), "subtree_replays":replayed.len(), "root_reconciliations":0, "paused_sizes_files":0, "resumed_sizes_files":sizes[0].files, "resumed_sizes_bytes":sizes[0].size})
        );
    }

    #[test]
    fn cached_roots_absent_at_startup_stay_hidden_across_a_racing_scan_swap() {
        let mut store = Store::new();
        // Older snapshots can also contain a phantom root shadowed by a later C: root.
        let orphan = store.insert(0, r"C:\pruned\orphan", DIRECTORY, 0, 0);
        store.insert(orphan, "report-phantom", 128, 1, 0);
        let c = store.insert(0, "C:", DIRECTORY, 0, 0);
        let z = store.insert(0, "Z:", DIRECTORY, 0, 0);
        store.insert(c, "report-live", 128, 1, 0);
        store.insert(z, "report-stale", 128, 1, 0);
        let stale_worker = store.fork().unwrap();
        let offline = hide_missing_roots(&mut store, &[PathBuf::from(r"C:\")]);
        assert_eq!(
            offline,
            BTreeSet::from([PathBuf::from(r"Z:\"), PathBuf::from(r"C:\pruned\orphan")])
        );
        let state = RwLock::new(State {
            store,
            offline,
            room: Room::default(),
            scanning: false,
            cache: PathBuf::new(),
            activity: None,
            rules: Arc::new(RwLock::new(
                Rules::new(&Default::default(), Path::new("")).unwrap(),
            )),
            quiet: Arc::new(crate::quiet::Quiet::default()),
        });
        replace_store(&state, stale_worker);
        assert_eq!(
            query::search(&state.read().unwrap().store, "report", 50).len(),
            1
        );
        offline_root(&state, Path::new(r"C:\"));
        assert!(query::search(&state.read().unwrap().store, "report", 50).is_empty());
    }

    #[test]
    fn a_full_disk_holds_scans_and_saves_and_keeps_what_the_index_knew() {
        let base = std::env::temp_dir().join(format!("glaze-full-disk-{}", std::process::id()));
        let _fixture = Fixture(base.clone());
        let (cache, dir) = (base.join("cache"), base.join("files"));
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("before.txt"), b"1").unwrap();
        let mut state = State {
            store: scan::scan(&dir, Fetch::Basic).unwrap().store,
            scanning: false,
            cache: cache.clone(),
            activity: None,
            rules: Arc::new(RwLock::new(
                Rules::new(&Default::default(), &cache).unwrap(),
            )),
            quiet: Arc::new(crate::quiet::Quiet::default()),
            offline: BTreeSet::new(),
            room: Room::default(),
        };
        state.room.spare = u64::MAX;
        let state = RwLock::new(state);
        let has = |name: &str| {
            state
                .read()
                .unwrap()
                .store
                .find(&dir.join(name).to_string_lossy())
                .is_some()
        };
        std::fs::write(dir.join("after.txt"), b"2").unwrap();
        assert!(!reconcile(&state, &dir, true).unwrap());
        assert!(!checkpoint_changes(&state, &cache.join("snapshot.bin")).unwrap());
        assert_eq!(
            std::fs::read_dir(&cache)
                .unwrap()
                .filter(|file| { file.as_ref().unwrap().file_name() != "service.log" })
                .count(),
            0
        );
        assert!(has("before.txt") && !has("after.txt"));
        assert_eq!(state.read().unwrap().room.waiting, [dir.clone()].into());
        // One file only changes memory, so it doesn't wait.
        apply(&state, &dir.join("after.txt")).unwrap();
        assert!(has("after.txt"));

        std::fs::write(dir.join("later.txt"), b"3").unwrap();
        state.write().unwrap().room.spare = 0;
        assert!(checkpoint_changes(&state, &cache.join("snapshot.bin")).unwrap());
        assert!(reconcile(&state, &dir, true).unwrap());
        assert!(has("before.txt") && has("after.txt") && has("later.txt"));
    }

    #[test]
    fn marker_below_unindexed_parent_cannot_import_an_orphan_root() {
        let dir = std::env::temp_dir().join(format!("glaze-orphan-{}", std::process::id()));
        let target = dir.join("node_modules/project/target");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("CACHEDIR.TAG"), b"").unwrap();
        let scanned = scan::scan(&dir, Fetch::Basic).unwrap();
        let state = RwLock::new(State {
            store: scanned.store,
            scanning: false,
            cache: dir.join("cache"),
            activity: None,
            rules: Arc::new(RwLock::new(
                Rules::new(&Default::default(), Path::new("")).unwrap(),
            )),
            quiet: Arc::new(crate::quiet::Quiet::default()),
            offline: BTreeSet::new(),
            room: Room::default(),
        });
        let before = state.read().unwrap().store.len();
        reconcile(&state, &target, false).unwrap();
        let state = state.read().unwrap();
        assert_eq!(state.store.len(), before);
        assert_eq!(state.store.record(state.store.record(0).first).next, NONE);
        assert!(state.store.find(&target.to_string_lossy()).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn live_final_state_changes_keep_subtree_sizes_and_moves_current() {
        let dir = std::env::temp_dir().join(format!("glaze-index-changes-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/test.txt"), b"123").unwrap();
        let scanned = scan::scan(&dir, Fetch::Large).unwrap();
        let state = RwLock::new(State {
            store: scanned.store,
            scanning: false,
            cache: dir.join("cache"),
            activity: None,
            rules: Arc::new(RwLock::new(
                Rules::new(&Default::default(), Path::new("")).unwrap(),
            )),
            quiet: Arc::new(crate::quiet::Quiet::default()),
            offline: BTreeSet::new(),
            room: Room::default(),
        });
        std::fs::write(dir.join("a/test.txt"), b"1234567").unwrap();
        assert_eq!(scan::metadata(&dir.join("a/test.txt")).unwrap().size, 7);
        apply(&state, &dir.join("a/test.txt")).unwrap();
        assert_eq!(state.read().unwrap().store.record(1).size, 7);
        std::fs::rename(dir.join("a"), dir.join("b")).unwrap();
        apply(&state, &dir.join("a")).unwrap();
        apply(&state, &dir.join("b")).unwrap();
        assert_eq!(state.read().unwrap().store.record(1).size, 7);
        assert!(
            state
                .read()
                .unwrap()
                .store
                .find(&dir.join("b/test.txt").to_string_lossy())
                .is_some()
        );
        let moved = state
            .read()
            .unwrap()
            .store
            .find(&dir.join("b").to_string_lossy())
            .unwrap();
        assert!(state.read().unwrap().store.record(moved).modified > 0);
        std::fs::remove_file(dir.join("b/test.txt")).unwrap();
        apply(&state, &dir.join("b/test.txt")).unwrap();
        assert_eq!(state.read().unwrap().store.record(1).files, 0);
        std::fs::create_dir_all(dir.join("project/bin")).unwrap();
        std::fs::write(dir.join("project/app.csproj"), b"").unwrap();
        std::fs::write(dir.join("project/bin/build.dll"), b"123").unwrap();
        apply(&state, &dir.join("project")).unwrap();
        assert!(state.read().unwrap().store.hit(1).size_unknown);
        std::fs::remove_dir_all(dir.join("project")).unwrap();
        apply(&state, &dir.join("project")).unwrap();
        // A coalesced .csproj deletion follows its already-removed parent event.
        reconcile(&state, &dir.join("project"), false).unwrap();
        assert!(
            state
                .read()
                .unwrap()
                .store
                .find(&dir.join("project").to_string_lossy())
                .is_none()
        );
        assert!(!state.read().unwrap().store.hit(1).size_unknown);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
