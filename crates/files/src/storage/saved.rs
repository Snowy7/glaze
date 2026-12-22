//! Measurements kept on disk, so Storage opens with the last map instead of an empty page. One
//! file per drive or folder in `%LOCALAPPDATA%\glaze\storage`; only the newest are kept.
use super::{
    data::{self, Report, Suggestion},
    *,
};
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

const VERSION: u32 = 1;
const KEPT: usize = 16;
/// A measurement younger than this is shown as it is.
const FRESH: u32 = 10 * 60;

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    root: String,
    measured: u32,
    tree: SizeTree,
    largest: Vec<Hit>,
    /// Item, the title of its reason, and what a duplicate is the same as.
    suggestions: Vec<(Hit, String, Option<String>)>,
    kinds: [u64; 9],
    scanned: bool,
    note: String,
}

fn folder() -> Result<PathBuf> {
    Ok(glaze_tweaks::palette::local_dir()?.join("storage"))
}

fn file(root: &str) -> Result<PathBuf> {
    // FNV-1a: the name only has to differ between roots; the file says which one it is.
    let hash = root
        .to_lowercase()
        .bytes()
        .fold(0xcbf29ce484222325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3));
    Ok(folder()?.join(format!("{hash:016x}.json")))
}

/// Keeps `report` for the next time `root` is opened.
pub fn save(root: &str, report: &Report) -> Result<()> {
    let Some(tree) = report.tree.clone() else { return Ok(()) };
    let suggestions = report.suggestions.iter();
    let saved = Saved {
        version: VERSION,
        root: root.into(),
        measured: report.measured,
        tree,
        largest: report.largest.clone(),
        suggestions: suggestions.map(|s| (s.hit.clone(), s.reason.title.into(), s.like.clone())).collect(),
        kinds: report.kinds,
        scanned: report.scanned,
        note: report.note.clone(),
    };
    let (folder, file) = (folder()?, file(root)?);
    fs::create_dir_all(&folder)?;
    // Another window may be reading or writing the same one.
    let half = file.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&half, serde_json::to_vec(&saved)?)?;
    fs::rename(&half, &file)?;
    let mut files: Vec<_> = fs::read_dir(&folder)?
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    for (_, old) in files.into_iter().skip(KEPT) {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

/// The last measurement of `root`, without what is gone since.
pub fn load(root: &str) -> Result<Report> {
    let saved: Saved = serde_json::from_slice(&fs::read(file(root)?)?)?;
    ensure!(saved.version == VERSION && saved.root.eq_ignore_ascii_case(root), "another measurement");
    let mut tree = saved.tree;
    prune(&mut tree);
    let there = |hit: &Hit| fs::symlink_metadata(&hit.path).is_ok();
    let suggestions = saved.suggestions.into_iter().filter(|(hit, ..)| there(hit));
    Ok(Report {
        tree: Some(tree),
        largest: saved.largest.into_iter().filter(there).collect(),
        suggestions: suggestions
            .filter_map(|(hit, title, like)| Some(Suggestion { hit, reason: data::reason_called(&title)?, like }))
            .collect(),
        kinds: saved.kinds,
        scanned: saved.scanned,
        note: saved.note,
        measured: saved.measured,
        ..Report::default()
    })
}

/// Takes out what no longer exists, and its size out of every folder around it.
fn prune(tree: &mut SizeTree) {
    let before = tree.children.iter().map(|c| (c.entry.size, c.entry.files));
    let before = before.fold((0, 0), |sum, c| (sum.0 + c.0, sum.1 + c.1));
    tree.children
        .retain(|c| !fs::symlink_metadata(&c.entry.path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
    tree.children.iter_mut().for_each(prune);
    let after = tree.children.iter().map(|c| (c.entry.size, c.entry.files));
    let after = after.fold((0, 0), |sum, c| (sum.0 + c.0, sum.1 + c.1));
    tree.entry.size = tree.entry.size.saturating_sub(before.0.saturating_sub(after.0));
    tree.entry.files = tree.entry.files.saturating_sub(before.1.saturating_sub(after.1));
}

/// The part of a measured `report` that is the folder `root`, when its map goes that deep.
pub fn part(report: &Report, root: &str) -> Option<Report> {
    fn find<'a>(tree: &'a SizeTree, root: &str) -> Option<&'a SizeTree> {
        if tree.entry.path.eq_ignore_ascii_case(root) {
            return Some(tree);
        }
        let child = tree.children.iter().find(|c| shell::is_same_or_descendant(&c.entry.path, root))?;
        find(child, root)
    }
    let tree = find(report.tree.as_ref()?, root)?;
    if tree.children.is_empty() {
        return None;
    }
    let inside = |hit: &&Hit| shell::is_same_or_descendant(root, &hit.path);
    Some(data::tallied(Report {
        tree: Some(tree.clone()),
        largest: report.largest.iter().filter(inside).cloned().collect(),
        suggestions: report.suggestions.iter().filter(|s| inside(&&s.hit)).cloned().collect(),
        accessed: report.accessed.clone(),
        blocked: report.blocked.clone(),
        space: report.space,
        bin: report.bin,
        measured: report.measured,
        ..Report::default()
    }))
}

/// "just now", "12 min ago", "3 h ago", or the date.
pub fn ago(measured: u32) -> String {
    match data::seconds(std::time::SystemTime::now()).saturating_sub(measured) {
        0..60 => "just now".into(),
        passed @ 60..3600 => format!("{} min ago", passed / 60),
        passed @ 3600..data::DAY => format!("{} h ago", passed / 3600),
        _ => {
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(measured.into());
            format!("on {}", glaze_app::when::date(&glaze_app::when::local(at)))
        }
    }
}

/// What the index answered, with what only reading every file finds taken from the last time.
pub fn merged(root: &str, mut report: Report) -> Report {
    if !report.scanned
        && let Ok(before) = load(root)
        && before.scanned
    {
        report = Report {
            suggestions: before.suggestions,
            kinds: before.kinds,
            scanned: true,
            note: before.note,
            ..report
        };
    }
    report
}

/// Opens `root` with what is known, then brings that up to date without starting over: the
/// index answers for the whole drive at once. Files are only read again when nothing is known,
/// or when it is old and there is no index. `shown` is when the map on screen was measured.
pub fn open(root: &str, shown: Option<u32>, stop: &AtomicBool, send: &dyn Fn(Update)) -> Result<()> {
    data::background();
    let now = data::seconds(std::time::SystemTime::now());
    let mut known = shown;
    if known.is_none()
        && let Ok(report) = load(root)
    {
        known = Some(report.measured);
        send(Update::Known(Box::new(data::described(root, report, stop))));
    }
    let age = known.map(|at| now.saturating_sub(at));
    if age.is_some_and(|age| age < FRESH) {
        send(Update::Current);
        return Ok(());
    }
    if age.is_some_and(|age| age < data::DAY) {
        match data::measure(root, Mode::Check, stop, send) {
            Ok(report) => finish(root, report, send),
            Err(_) => send(Update::Current),
        }
        return Ok(());
    }
    finish(root, data::measure(root, Mode::Map, stop, send)?, send);
    Ok(())
}

/// Keeps a finished measurement and shows it.
pub fn finish(root: &str, report: Report, send: &dyn Fn(Update)) {
    let report = merged(root, report);
    if let Err(error) = save(root, &report).context("keeping the measurement") {
        log::warn!("{error:#}");
    }
    send(Update::Ready(Box::new(report)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measurement_is_there_again_without_what_was_deleted_since() -> Result<()> {
        let root = PathBuf::from(std::env::var("LOCALAPPDATA")?).join(format!("glaze-saved-{}", std::process::id()));
        fs::create_dir_all(root.join("photos"))?;
        fs::write(root.join("photos/a.jpg"), vec![1; 3000])?;
        fs::write(root.join("film.mp4"), vec![2; 9000])?;
        let path = root.to_str().unwrap();
        let shown = std::cell::RefCell::new(Vec::new());
        let send = |update| shown.borrow_mut().push(update);
        let stop = AtomicBool::new(false);
        finish(path, data::measure(path, Mode::Scan, &stop, &|_| {})?, &send);
        shown.borrow_mut().clear();

        fs::remove_file(root.join("film.mp4"))?;
        open(path, None, &stop, &send)?;
        let updates = shown.take();
        let [Update::Known(report), Update::Current] = &updates[..] else {
            panic!("a fresh measurement is shown and not measured again: {} updates", updates.len());
        };
        let tree = report.tree.as_ref().unwrap();
        assert_eq!((tree.entry.size, tree.entry.files, tree.children.len()), (3000, 1, 1));
        assert!(report.scanned && report.largest.iter().all(|h| h.name != "film.mp4"));

        // A folder in it is known from the same map.
        let photos = root.join("photos");
        let part = part(report, photos.to_str().unwrap()).unwrap();
        assert_eq!(part.tree.unwrap().entry.size, 3000);
        fs::remove_file(file(path)?)?;
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
