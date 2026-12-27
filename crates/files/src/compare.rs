//! Two folders side by side: what only one of them has, and what is newer in which. It goes by
//! names, times and sizes, as listed; nothing is read or changed for it. While it is on, both
//! sides go into folders of the same name and out of them together.
use crate::{
    app::App,
    model::{Entry, Size},
    shell::Location,
};
use anyhow::Result;
use glaze_ui::icons::{Icon, IconPath};
use std::{
    collections::HashMap,
    path::Path,
    sync::Arc,
};

/// Lucide's "equal-not".
pub const ICON: Icon = Icon::Path(&IconPath { name: "files-compare", d: "M5 9H19M5 15H19M19 5L5 19" });
/// Lucide's "list-checks".
pub const SELECT_ICON: Icon = Icon::Path(&IconPath {
    name: "files-list-checks",
    d: "M13 5H21M13 12H21M13 19H21M3 17L5 19L9 15M3 7L5 9L9 5",
});

/// How an item stands to the one of the same name in the other folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Only,
    Newer,
    Older,
    /// Of the same time, or a folder, but not of the same size.
    Different,
    Same,
    /// A folder both have, whose size isn't known on both sides.
    Folder,
}

impl Mark {
    /// What the list says about it.
    pub fn word(self) -> Option<&'static str> {
        match self {
            Self::Only => Some("Only here"),
            Self::Newer => Some("Newer"),
            Self::Older => Some("Older"),
            Self::Different => Some("Different"),
            Self::Same | Self::Folder => None,
        }
    }

    /// The other folder lacks this, or has another one that isn't newer.
    pub fn worth_copying(self) -> bool {
        matches!(self, Self::Only | Self::Newer | Self::Different)
    }
}

pub type Sizes = HashMap<String, Size>;

fn name(entry: &Entry) -> String {
    Path::new(&entry.path).file_name().map_or_else(|| entry.name.to_lowercase(), |name| name.to_string_lossy().to_lowercase())
}

/// Two files of the same name, by the times they were changed at and their sizes.
pub fn files(mine: (u64, Option<u64>), theirs: (u64, Option<u64>)) -> Mark {
    // Some file systems keep times by two seconds.
    const CLOSE: u64 = 2 * 10_000_000;
    match mine.0.abs_diff(theirs.0) > CLOSE {
        true if mine.0 > theirs.0 => Mark::Newer,
        true => Mark::Older,
        false if mine.1 == theirs.1 => Mark::Same,
        false => Mark::Different,
    }
}

/// Each of `shown`, compared with what the folder on the other side holds.
pub fn marks(shown: &[Entry], sizes: &Sizes, there: &[Entry], there_sizes: &Sizes) -> Vec<Mark> {
    let there: HashMap<_, _> = there.iter().map(|entry| (name(entry), entry)).collect();
    let size = |entry: &Entry, sizes: &Sizes| entry.size.or_else(|| sizes.get(&entry.path).copied()).and_then(Size::exact);
    let mark = |entry: &Entry| {
        let Some(other) = there.get(&name(entry)) else { return Mark::Only };
        if entry.directory != other.directory {
            return Mark::Different;
        }
        let (mine, theirs) = (size(entry, sizes), size(other, there_sizes));
        if entry.directory {
            return match (mine, theirs) {
                (Some(mine), Some(theirs)) if mine == theirs => Mark::Same,
                (Some(_), Some(_)) => Mark::Different,
                _ => Mark::Folder,
            };
        }
        files((entry.modified, mine), (other.modified, theirs))
    };
    shown.iter().map(mark).collect()
}

/// "2 only here, 1 newer"
pub fn summary(marks: &[Mark]) -> String {
    let parts = [(Mark::Only, "only here"), (Mark::Newer, "newer"), (Mark::Older, "older"), (Mark::Different, "different")]
        .map(|(mark, word)| (marks.iter().filter(|m| **m == mark).count(), word));
    let parts: Vec<_> = parts.iter().filter(|(count, _)| *count > 0).map(|(count, word)| format!("{} {word}", glaze_app::parts::count(*count))).collect();
    if parts.is_empty() { "No differences".into() } else { parts.join(", ") }
}

/// The marks of both sides, and the lists they are for.
pub struct Compared {
    of: [Arc<Vec<Entry>>; 4],
    known: usize,
    pub here: Vec<Mark>,
    pub there: Vec<Mark>,
}

impl App {
    pub fn comparing(&self) -> bool {
        self.split.as_ref().is_some_and(|split| split.compare)
    }

    pub fn toggle_compare(&mut self) -> Result<()> {
        if self.split.is_none() {
            self.toggle_split()?;
        }
        if let Some(split) = &mut self.split {
            split.compare = !split.compare;
            split.compared = None;
        }
        Ok(())
    }

    /// Before each drawing: compares again when either side shows something else.
    pub fn compare(&mut self) {
        let Some(split) = self.split.as_mut().filter(|split| split.compare) else { return };
        let other = &split.other;
        let folder = |location: &Option<Location>, query: &str| query.is_empty() && location.as_ref().is_some_and(|l| l.filesystem && !l.is_this_pc());
        let ready = !self.loading && !other.loading && folder(&self.location, &self.query_text) && folder(&other.location, &other.query_text);
        if !ready {
            split.compared = None;
            return;
        }
        let of = [&self.shown, &self.entries, &other.shown, &other.entries];
        let known = self.sizes.len() + other.sizes.len();
        if split.compared.as_ref().is_some_and(|c| c.known == known && c.of.iter().zip(of).all(|(a, b)| Arc::ptr_eq(a, b))) {
            return;
        }
        split.compared = Some(Compared {
            of: of.map(Arc::clone),
            known,
            here: marks(&self.shown, &self.sizes, &other.entries, &other.sizes),
            there: marks(&other.shown, &other.sizes, &self.entries, &self.sizes),
        });
    }

    /// Selects what the other side lacks or has older.
    pub fn select_different(&mut self) {
        self.compare();
        let Some(compared) = self.split.as_ref().and_then(|split| split.compared.as_ref()) else { return };
        let worth: Vec<_> = (0..compared.here.len()).filter(|i| compared.here[*i].worth_copying()).collect();
        if worth.is_empty() {
            self.selection.clear();
            self.status = "The other side has all of this".into();
            return;
        }
        self.selection.focus = worth.first().copied();
        self.selection.anchor = self.selection.focus;
        self.selection.items = worth.into_iter().collect();
        self.status = "Shift+F5 copies these to the other side".into();
    }

    /// This side is about to open `to`: the other one goes along, into the folder of the same
    /// name or out of it.
    pub fn follow(&mut self, to: &str) {
        let here = self.location.as_ref().filter(|here| here.filesystem);
        let (Some(here), Some(split)) = (here, self.split.as_mut().filter(|split| split.compare)) else { return };
        let Some(there) = split.other.location.as_ref().filter(|there| there.filesystem) else { return };
        let leaf = |path: &str| Path::new(path).file_name().map(|name| name.to_string_lossy().to_lowercase());
        let target = if crate::shell::same_parent(to, &here.path) {
            let into = leaf(to);
            split.other.entries.iter().find(|entry| entry.directory && leaf(&entry.path) == into).map(|entry| entry.path.clone())
        } else if crate::shell::same_parent(&here.path, to) && leaf(&here.path) == leaf(&there.path) {
            Path::new(&there.path).parent().map(|parent| parent.to_string_lossy().into_owned())
        } else {
            None
        };
        if let Some(target) = target {
            split.other.open(target.clone());
            split.other_epoch = self.backend.other_folder(target, split.other.sort);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, directory: bool, size: Option<u64>, seconds: u64) -> Entry {
        Entry {
            path: path.into(),
            name: Path::new(path).file_stem().unwrap().to_string_lossy().into_owned(),
            directory,
            size: size.map(Size::Exact),
            modified: seconds * 10_000_000,
            kind: String::new(),
            hidden: false,
            from: None,
        }
    }

    #[test]
    fn the_other_side_goes_along_into_a_folder_and_out_again() -> Result<()> {
        // SAFETY: isolated test thread OLE setup.
        unsafe { windows::Win32::System::Ole::OleInitialize(None)? };
        let result = (|| -> Result<()> {
            let at = |path: &str| Some(Location { path: path.into(), name: "x".into(), parent: None, filesystem: true });
            let mut app = App::new(std::env::temp_dir().to_string_lossy().into_owned(), Some(glaze_ui::Scheme::Dark))?;
            app.toggle_compare()?;
            app.location = at(r"C:\Work");
            let other = |app: &App| app.split.as_ref().unwrap().other.path.clone();
            let split = app.split.as_mut().unwrap();
            split.other.path = r"D:\Backup".into();
            split.other.location = at(r"D:\Backup");
            split.other.entries = Arc::new(vec![entry(r"D:\Backup\Plans", true, None, 0)]);

            app.follow(r"C:\Work\Letters");
            assert_eq!(other(&app), r"D:\Backup", "it has no such folder");
            app.follow(r"C:\Elsewhere\Plans");
            assert_eq!(other(&app), r"D:\Backup");
            app.follow(r"C:\Work\plans");
            assert_eq!(other(&app), r"D:\Backup\Plans");
            app.location = at(r"C:\Work\plans");
            app.split.as_mut().unwrap().other.location = at(r"D:\Backup\Plans");
            app.follow(r"C:\Work");
            assert_eq!(other(&app), r"D:\Backup");
            // Two folders of different names stay where they are.
            app.location = at(r"C:\Work");
            app.split.as_mut().unwrap().other.location = at(r"D:\Backup");
            app.follow(r"C:\");
            assert_eq!(other(&app), r"D:\Backup");
            Ok(())
        })();
        // SAFETY: balances OleInitialize above.
        unsafe { windows::Win32::System::Ole::OleUninitialize() };
        result
    }

    #[test]
    fn items_are_matched_by_name_and_told_apart_by_time_and_size() {
        let here = [
            entry(r"C:\a\only.txt", false, Some(1), 100),
            entry(r"C:\a\New.txt", false, Some(1), 100),
            entry(r"C:\a\old.txt", false, Some(1), 100),
            entry(r"C:\a\close.txt", false, Some(1), 100),
            entry(r"C:\a\size.txt", false, Some(1), 100),
            entry(r"C:\a\photos", true, None, 100),
            entry(r"C:\a\trips", true, None, 100),
            entry(r"C:\a\kind", true, None, 100),
            // Only its ending is another one.
            entry(r"C:\a\same.doc", false, Some(1), 100),
        ];
        let there = [
            entry(r"D:\b\new.TXT", false, Some(1), 50),
            entry(r"D:\b\old.txt", false, Some(9), 150),
            entry(r"D:\b\close.txt", false, Some(1), 102),
            entry(r"D:\b\size.txt", false, Some(2), 100),
            entry(r"D:\b\photos", true, None, 7),
            entry(r"D:\b\trips", true, None, 7),
            entry(r"D:\b\kind", false, Some(1), 100),
            entry(r"D:\b\same.txt", false, Some(1), 100),
        ];
        let sizes: Sizes = [(r"C:\a\trips".to_owned(), Size::Exact(5)), (r"C:\a\photos".to_owned(), Size::Exact(5))].into();
        let there_sizes: Sizes = [(r"D:\b\trips".to_owned(), Size::Exact(6)), (r"D:\b\photos".to_owned(), Size::LowerBound(6))].into();
        use Mark::*;
        let found = marks(&here, &sizes, &there, &there_sizes);
        assert_eq!(found, [Only, Newer, Older, Same, Different, Folder, Different, Different, Only]);
        assert_eq!(summary(&found), "2 only here, 1 newer, 1 older, 3 different");
        assert_eq!(marks(&there, &there_sizes, &here, &sizes)[..2], [Older, Newer]);
        assert_eq!(summary(&[Same, Folder]), "No differences");
    }
}
