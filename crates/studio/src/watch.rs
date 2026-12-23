//! Follows edits made outside Studio (parity S32): the settings files and the user's wallpaper
//! folders. The watcher's thread only posts; workers re-read after a short quiet spell.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use notify::Watcher;

use crate::docs::DocId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Doc(DocId),
    Theme(PathBuf),
}

/// Keeps the watch alive.
pub struct Watch {
    _watcher: notify::RecommendedWatcher,
}

/// Watches `%APPDATA%\glaze` (the files, and `themes\` below it).
pub fn start(inbox: Sender<crate::app::Msg>, thread: u32) -> Result<Watch> {
    let dir = glaze_config::dir()?;
    std::fs::create_dir_all(&dir)?;
    let files: Vec<(DocId, std::ffi::OsString)> = DocId::ALL
        .iter()
        .zip(crate::docs::paths())
        .filter_map(|(id, p)| Some((*id, p?.file_name()?.to_owned())))
        .collect();
    let themes = dir.join("themes");
    // Bursts (a save is a write plus a rename) collapse into one message.
    let pending: Arc<Mutex<Vec<Change>>> = Arc::default();
    let (opened, every) = (inbox.clone(), files.iter().map(|(id, _)| Change::Doc(*id)).collect());
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        if event.kind.is_access() {
            return;
        }
        let mut changes = Vec::new();
        for path in &event.paths {
            if let Ok(relative) = path.strip_prefix(&themes) {
                // Draft previews update continuously; their editor owns output polling.
                let child = relative.components().next().map(|child| child.as_os_str());
                if child.is_some_and(|name| name.to_string_lossy().starts_with(".draft-")) {
                    continue;
                }
                changes.push(Change::Theme(child.map_or_else(|| themes.clone(), |name| themes.join(name))));
            } else if let Some((id, _)) = files.iter().find(|(_, n)| Some(n.as_os_str()) == path.file_name()) {
                changes.push(Change::Doc(*id));
            }
        }
        if changes.is_empty() {
            return;
        }
        let first = {
            let mut p = pending.lock().unwrap_or_else(|e| e.into_inner());
            let first = p.is_empty();
            for c in changes {
                if !p.contains(&c) {
                    p.push(c);
                }
            }
            first
        };
        if first {
            let (pending, inbox) = (pending.clone(), inbox.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(80));
                let changes = std::mem::take(&mut *pending.lock().unwrap_or_else(|e| e.into_inner()));
                let _ = inbox.send(crate::app::Msg::Files(changes));
                crate::wake(thread);
            });
        }
    })?;
    watcher.watch(&dir, notify::RecursiveMode::NonRecursive)?;
    // Studio read the files before anyone watched them. On a first start the shell writes its
    // own in just that moment, so read each once more; an unchanged one costs nothing.
    let _ = opened.send(crate::app::Msg::Files(every));
    crate::wake(thread);
    let themes_dir = dir.join("themes");
    // Watch the first import too, even when Studio opens before themes exists.
    if let Err(error) = std::fs::create_dir_all(&themes_dir) {
        log::warn!("Cannot watch wallpapers: {error}");
    } else if let Err(error) = watcher.watch(&themes_dir, notify::RecursiveMode::Recursive) {
        log::warn!("Cannot watch wallpapers: {error}");
    }
    Ok(Watch { _watcher: watcher })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file written between Studio's first read and the watch is read again.
    #[test]
    fn every_file_is_read_again_once_the_watch_stands() {
        let (tx, rx) = std::sync::mpsc::channel();
        let _watch = start(tx, 0).unwrap();
        let Ok(crate::app::Msg::Files(changes)) = rx.try_recv() else { panic!("nothing to read") };
        assert_eq!(changes, DocId::ALL.map(Change::Doc));
    }
}
