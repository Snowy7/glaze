//! Inactive tabs keep immutable row snapshots and their own history, selection and scroll.
//! Only the active tab has a directory watcher or background requests.
use crate::{
    model::{Entry, History, Selection, Sort},
    shell::Location,
};
use glaze_ui::{
    Scroll,
    icons::{Icon, IconPath},
};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

pub const DRIVE: Icon = Icon::Path(&IconPath {
    name: "files-drive",
    d: "M2 14 5 5Q5.4 4 7 4H17Q18.6 4 19 5L22 14M4 13H20Q22 13 22 15V18Q22 20 20 20H4Q2 20 2 18V15Q2 13 4 13ZM6 16.5H7M11 16.5H11.2",
});

// The computer and the Desktop folder need different silhouettes in the same strip.
pub const COMPUTER: Icon = Icon::Path(&IconPath {
    name: "files-computer",
    d: "M4 16V6Q4 4 6 4H18Q20 4 20 6V16M2 16H22L20 20H4ZM10 16V17H14V16",
});

/// Recognize shell aliases before a tab has loaded. For resolved known folders, use
/// the sidebar paths (including redirects) instead of guessing from the last component.
pub fn identity<'a>(path: &str, places: &'a [(String, String, Icon)]) -> (Icon, Option<&'a str>) {
    if path.starts_with(crate::storage::PREFIX) {
        return (crate::storage::SYMBOL, Some("Storage"));
    }
    if crate::shell::is_this_pc(path) {
        return (COMPUTER, Some("This PC"));
    }
    if crate::trash::is(path) {
        return (Icon::Delete, Some("Recycle Bin"));
    }
    if let Some((prefix, alias)) = path.split_once(':')
        && prefix.eq_ignore_ascii_case("shell")
    {
        for (name, label, icon) in [
            ("profile", "Home", Icon::Home),
            ("Desktop", "Desktop", Icon::Desktop),
            ("Downloads", "Downloads", Icon::Download),
            ("Personal", "Documents", Icon::File),
            ("My Pictures", "Pictures", Icon::Photo),
            ("My Music", "Music", Icon::Music),
            ("My Video", "Videos", Icon::Video),
        ] {
            if alias.eq_ignore_ascii_case(name) || alias.eq_ignore_ascii_case(label) {
                return (icon, Some(label));
            }
        }
    }
    let path = path.trim_end_matches(['\\', '/']);
    for (name, target, icon) in places {
        if path.eq_ignore_ascii_case(target.trim_end_matches(['\\', '/'])) {
            return (*icon, Some(name));
        }
    }
    (
        if path.ends_with(':') {
            DRIVE
        } else {
            Icon::Folder
        },
        None,
    )
}

#[derive(Default, Clone)]
pub struct Tab {
    pub path: String,
    pub location: Option<Location>,
    pub entries: Arc<Vec<Entry>>,
    pub shown: Arc<Vec<Entry>>,
    pub history: History,
    pub selection: Selection,
    pub sort: Sort,
    pub scroll: Scroll,
    pub query_text: String,
    pub indexed: bool,
    pub sizes: HashMap<String, crate::model::Size>,
    pub loaded: bool,
}

impl Tab {
    pub fn new(path: String) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }
    pub fn presentation<'a>(&'a self, places: &'a [(String, String, Icon)]) -> (Icon, &'a str) {
        let (icon, known) = identity(&self.path, places);
        let label = known
            .or_else(|| self.location.as_ref().map(|l| l.name.as_str()))
            .unwrap_or_else(|| {
                std::path::Path::new(&self.path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&self.path)
            });
        (icon, label)
    }
}

#[derive(Clone)]
pub struct Folder {
    pub location: Location,
    pub entries: Arc<Vec<Entry>>,
    pub sort: Sort,
    pub sizes: HashMap<String, crate::model::Size>,
}

/// A bounded LRU by entries as well as folder count. No folder scan on a cache hit.
#[derive(Default)]
pub struct FolderCache(VecDeque<Folder>);
impl FolderCache {
    pub fn insert(&mut self, folder: Folder) {
        self.0
            .retain(|f| !f.location.path.eq_ignore_ascii_case(&folder.location.path));
        if folder.entries.len() > 120_000 {
            return;
        }
        self.0.push_back(folder);
        while self.0.len() > 8 || self.0.iter().map(|f| f.entries.len()).sum::<usize>() > 120_000 {
            self.0.pop_front();
        }
    }
    pub fn get(&mut self, path: &str, sort: Sort) -> Option<Folder> {
        let at = self
            .0
            .iter()
            .position(|f| f.location.path.eq_ignore_ascii_case(path) && f.sort == sort)?;
        let folder = self.0.remove(at)?;
        self.0.push_back(folder.clone());
        Some(folder)
    }
    pub fn invalidate(&mut self, path: &str) {
        self.0
            .retain(|f| !f.location.path.eq_ignore_ascii_case(path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_symbols_survive_restore_and_shell_resolution() {
        let places = [("Downloads".into(), r"D:\Incoming".into(), Icon::Download)];
        for path in ["shell:Downloads", r"d:\incoming\"] {
            let tab = Tab::new(path.into());
            assert_eq!(tab.presentation(&places), (Icon::Download, "Downloads"));
        }
        for path in [
            "shell:MyComputerFolder",
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
        ] {
            let tab = Tab::new(path.into());
            assert_eq!(tab.presentation(&places), (COMPUTER, "This PC"));
        }
        assert_eq!(identity(r"D:\", &places).0, DRIVE);
        assert_eq!(identity(r"D:\Archive\Downloads", &places).0, Icon::Folder);
    }

    #[test]
    fn cache_respects_sort_and_invalidates_changes() {
        let mut cache = FolderCache::default();
        for n in 0..10 {
            cache.insert(Folder {
                location: Location {
                    path: format!("C:\\{n}"),
                    name: n.to_string(),
                    parent: None,
                    filesystem: true,
                },
                entries: Arc::default(),
                sort: Sort::default(),
                sizes: HashMap::new(),
            });
        }
        assert!(cache.get("C:\\0", Sort::default()).is_none());
        assert!(cache.get("c:\\9", Sort::default()).is_some());
        assert!(
            cache
                .get(
                    "C:\\9",
                    Sort {
                        descending: true,
                        ..Default::default()
                    }
                )
                .is_none()
        );
        cache.invalidate("C:\\9");
        assert!(cache.get("C:\\9", Sort::default()).is_none());
    }
}
