//! The folders under the places at the side. A place unfolds in place, and what lies between it and
//! the open folder unfolds with it. A place that was never unfolded looks the way it always did.
use crate::tabs::DRIVE;
use glaze_ui::icons::Icon;
use std::{
    collections::{HashMap, hash_map::Entry},
    os::windows::fs::MetadataExt,
    path::Path,
};
use windows::{Win32::Storage::FileSystem::*, core::HSTRING};

/// How many rows have an id at once: more than fit on any screen.
pub const SLOTS: usize = 300;
/// The most that is remembered to be unfolded.
const MOST: usize = 100;
const DRIVE_REMOTE: u32 = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    pub name: String,
    pub path: String,
    /// It has no folders in it.
    pub last: bool,
}

/// One line at the side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row<'a> {
    /// The path of the place it is under, or its own.
    pub place: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub icon: Icon,
    pub depth: usize,
    /// Whether it is unfolded; `None`: there is nothing to unfold.
    pub open: Option<bool>,
    /// The open folder. No more than one row is.
    pub here: bool,
}

#[derive(Default)]
pub struct Tree {
    /// Unfolded by hand: a place's path, and that of the folder in it.
    pub open: Vec<(String, String)>,
    /// Folded by hand although the open folder lies in it, until another one is opened.
    shut: Vec<(String, String)>,
    /// The folders in those that were looked at. `None`: on their way.
    under: HashMap<String, Option<Vec<Folder>>>,
    /// The place under which something was chosen last.
    pub from: String,
    /// The folder that was open at the last look, and the one that was scrolled to.
    at: String,
    pub shown: String,
    /// Just unfolded: what is under it comes into view.
    pub fresh: Option<(String, String)>,
}

/// A row and all that is unfolded under it.
pub fn branch(rows: &[Row<'_>], at: usize) -> std::ops::Range<usize> {
    let under = rows[at + 1..].iter().take_while(|row| row.place == rows[at].place && row.depth > rows[at].depth);
    at..at + 1 + under.count()
}

fn key(path: &str) -> String {
    path.trim_end_matches('\\').to_lowercase()
}

fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'))
}

/// Whether `path` lies in `folder`, however deep.
fn inside(path: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('\\');
    path.len() > folder.len() + 1
        && path.as_bytes()[folder.len()] == b'\\'
        && path.as_bytes()[..folder.len()].eq_ignore_ascii_case(folder.as_bytes())
}

fn has(list: &[(String, String)], place: &str, path: &str) -> bool {
    list.iter().any(|(p, f)| same(p, place) && same(f, path))
}

impl Tree {
    pub fn new(open: Vec<(String, String)>) -> Self {
        Self { open, ..Self::default() }
    }

    /// Everything at the side, from its places down.
    pub fn rows<'a>(&'a self, places: &'a [(String, String, Icon)], current: &'a str) -> Vec<Row<'a>> {
        let lead = self.lead(places, current);
        let mut rows = Vec::with_capacity(places.len());
        for (i, (name, path, icon)) in places.iter().enumerate() {
            let here = if lead == Some(i) { current } else { "" };
            let depth = usize::from(*icon == DRIVE);
            self.add(&mut rows, Row { place: path, name, path, icon: *icon, depth, open: None, here: false }, false, here);
        }
        rows
    }

    /// The place whose row or branch shows the open folder.
    fn lead(&self, places: &[(String, String, Icon)], current: &str) -> Option<usize> {
        let open = |path: &str| has(&self.open, path, path);
        let find = |fits: &dyn Fn(&str) -> bool| places.iter().position(|(_, path, _)| fits(path));
        find(&|path| same(path, &self.from) && (same(path, current) || inside(current, path) && open(path)))
            .or_else(|| find(&|path| same(path, current)))
            .or_else(|| {
                let around = places.iter().enumerate().filter(|(_, (_, path, _))| inside(current, path) && open(path));
                around.max_by_key(|(_, (_, path, _))| path.len()).map(|(i, _)| i)
            })
    }

    /// A row and what is unfolded under it. `last`: it has no folders in it.
    fn add<'a>(&'a self, rows: &mut Vec<Row<'a>>, row: Row<'a>, last: bool, current: &str) {
        let known = self.under.get(&key(row.path));
        let last = last || matches!(known, Some(Some(folders)) if folders.is_empty());
        let open = (Path::new(row.path).is_absolute() && !last).then(|| {
            has(&self.open, row.place, row.path)
                || row.path != row.place && inside(current, row.path) && !has(&self.shut, row.place, row.path)
        });
        rows.push(Row { open, here: same(row.path, current) && !current.is_empty(), ..row });
        if open == Some(true)
            && let Some(Some(folders)) = known
        {
            for folder in folders {
                let (name, path) = (&*folder.name, &*folder.path);
                let below = Row { name, path, icon: Icon::Folder, depth: row.depth + 1, ..row };
                self.add(rows, below, folder.last, current);
            }
        }
    }

    /// The folders that are unfolded and weren't looked at. They count as looked at from now on.
    pub fn wanted(&mut self, places: &[(String, String, Icon)], current: &str) -> Vec<String> {
        if self.at != current {
            self.at = current.to_owned();
            self.shut.clear();
        }
        let rows = self.rows(places, current).into_iter();
        let mut wanted: Vec<_> = rows.filter(|row| row.open == Some(true)).map(|row| row.path.to_owned()).collect();
        wanted.retain(|path| match self.under.entry(key(path)) {
            Entry::Vacant(new) => new.insert(None).is_none(),
            Entry::Occupied(_) => false,
        });
        wanted
    }

    pub fn learn(&mut self, path: &str, folders: Vec<Folder>) {
        self.under.insert(key(path), Some(folders));
    }

    /// Whether a folder's branch is out of date, now that these are the folders in it.
    pub fn stale<'a>(&self, path: &str, names: impl Iterator<Item = &'a str>) -> bool {
        let Some(Some(known)) = self.under.get(&key(path)) else { return false };
        let mut count = 0;
        let all = names.inspect(|_| count += 1).all(|name| known.iter().any(|f| f.name.eq_ignore_ascii_case(name)));
        !all || count != known.len()
    }

    /// Unfolds a row or folds it.
    pub fn toggle(&mut self, place: &str, path: &str, open: bool) {
        let this = (place.to_owned(), path.to_owned());
        let not = |(p, f): &(String, String)| !(same(p, place) && same(f, path));
        self.shut.retain(not);
        self.open.retain(not);
        if open {
            // Looked at again each time, as nothing says when it changes.
            self.under.remove(&key(path));
            self.fresh = Some(this.clone());
            self.open.push(this);
            let over = self.open.len().saturating_sub(MOST);
            self.open.drain(..over);
        } else {
            self.shut.push(this);
        }
    }

    /// Everything is looked at again: hidden folders are shown now, or not any more.
    pub fn forget(&mut self) {
        self.under.clear();
    }
}

/// The id of a row among those in view, and back.
pub fn slot(index: usize) -> u32 {
    (index % SLOTS) as u32
}
pub fn index(slot: u32, first: usize) -> usize {
    first + (slot as usize + SLOTS - first % SLOTS) % SLOTS
}

/// Whether looking around in it goes over a network, or starts a Linux distribution.
fn remote(path: &str) -> bool {
    let root: String = path.chars().take(3).collect();
    // SAFETY: the string lives through the query.
    path.starts_with(r"\\") || unsafe { GetDriveTypeW(&HSTRING::from(root)) } == DRIVE_REMOTE
}

/// The folders in one, for a worker: a drive may be slow to answer.
pub fn folders(path: &str) -> Vec<Folder> {
    let (hidden, protected) = crate::shell::hidden_settings();
    // As in the list.
    let seen = |attributes: u32| {
        let is = |flag: FILE_FLAGS_AND_ATTRIBUTES| attributes & flag.0 != 0;
        is(FILE_ATTRIBUTE_DIRECTORY)
            && (hidden || !is(FILE_ATTRIBUTE_HIDDEN))
            && (protected || !is(FILE_ATTRIBUTE_SYSTEM))
    };
    let Ok(entries) = std::fs::read_dir(path) else { return vec![] };
    let remote = remote(path);
    let folders = entries
        .flatten()
        .filter_map(|entry| Some((entry.metadata().ok()?.file_attributes(), entry)))
        .filter(|(attributes, _)| seen(*attributes));
    let mut folders: Vec<_> = folders
        .take(5000)
        .enumerate()
        .map(|(i, (attributes, entry))| {
            // A look inside must stay cheap, and must not fetch anything from the cloud.
            let away = attributes & (FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_OFFLINE).0 != 0;
            let last = !remote && !away && i < 500 && std::fs::read_dir(entry.path()).map_or(true, |mut within| {
                let mut folders = within.by_ref().flatten().take(400).filter_map(|e| e.metadata().ok());
                !folders.any(|m| seen(m.file_attributes())) && within.next().is_none()
            });
            Folder {
                name: entry.file_name().to_string_lossy().into_owned(),
                path: entry.path().to_string_lossy().into_owned(),
                last,
            }
        })
        .collect();
    folders.sort_by(|a, b| crate::model::natural(&a.name, &b.name));
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places() -> Vec<(String, String, Icon)> {
        [("Home", r"C:\Users\me", Icon::Home), ("Downloads", r"C:\Users\me\Downloads", Icon::Download),
            ("This PC", "shell:MyComputerFolder", Icon::Desktop), ("Windows (C:)", r"C:\", DRIVE)]
        .map(|(n, p, i)| (n.into(), p.into(), i))
        .into()
    }

    fn folder(path: &str, last: bool) -> Folder {
        Folder { name: path.rsplit('\\').next().unwrap().into(), path: path.into(), last }
    }

    /// Answers everything that is asked for until nothing is.
    fn grow(tree: &mut Tree, places: &[(String, String, Icon)], current: &str) {
        loop {
            let wanted = tree.wanted(places, current);
            for path in &wanted {
                tree.learn(path, match key(path).as_str() {
                    "c:" => vec![folder(r"C:\Users", false), folder(r"C:\Work", true)],
                    r"c:\users" => vec![folder(r"C:\Users\me", false)],
                    r"c:\users\me" => vec![folder(r"C:\Users\me\Downloads", false), folder(r"C:\Users\me\Music", true)],
                    r"c:\users\me\downloads" => vec![folder(r"C:\Users\me\Downloads\new", true)],
                    _ => vec![],
                });
            }
            if wanted.is_empty() {
                return;
            }
        }
    }

    fn drawn(tree: &Tree, places: &[(String, String, Icon)], current: &str) -> String {
        let line = |row: &Row| {
            let sign = row.open.map_or("·", |open| if open { "v" } else { ">" });
            format!("{}{sign}{}{}", " ".repeat(row.depth), row.name, if row.here { "*" } else { "" })
        };
        tree.rows(places, current).iter().map(line).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_place_unfolds_and_follows_the_open_folder() {
        let (mut tree, places) = (Tree::default(), places());
        let new = r"C:\Users\me\Downloads\new";
        grow(&mut tree, &places, new);
        assert_eq!(drawn(&tree, &places, new), ">Home\n>Downloads\n·This PC\n >Windows (C:)", "nothing moves by itself");
        tree.toggle(r"C:\", r"C:\", true);
        grow(&mut tree, &places, new);
        assert_eq!(
            drawn(&tree, &places, new),
            ">Home\n>Downloads\n·This PC\n vWindows (C:)\n  vUsers\n   vme\n    vDownloads\n     ·new*\n    ·Music\n  ·Work"
        );
        tree.toggle(r"C:\", r"C:\Users", false);
        assert_eq!(drawn(&tree, &places, new), ">Home\n>Downloads\n·This PC\n vWindows (C:)\n  >Users\n  ·Work");
        let elsewhere = drawn(&tree, &places, r"D:\");
        grow(&mut tree, &places, r"D:\");
        assert!(drawn(&tree, &places, new).contains("new*"), "folded only while it is that folder");
        assert_eq!(elsewhere, ">Home\n>Downloads\n·This PC\n vWindows (C:)\n  >Users\n  ·Work", "what followed folds again");
    }

    #[test]
    fn the_open_folder_is_marked_once_where_it_was_chosen() {
        let (mut tree, places) = (Tree::default(), places());
        let downloads = r"c:\users\me\downloads";
        tree.toggle(r"C:\Users\me", r"C:\Users\me", true);
        grow(&mut tree, &places, downloads);
        assert_eq!(drawn(&tree, &places, downloads).matches('*').count(), 1);
        assert!(drawn(&tree, &places, downloads).contains("\n>Downloads*"), "the place, unless the folder was chosen");
        tree.from = r"C:\Users\me".into();
        assert!(drawn(&tree, &places, downloads).contains("\n >Downloads*"));
        // The folder lies in a place that is folded: that place isn't marked, and nor is another.
        assert!(!drawn(&tree, &places, r"C:\Work").contains('*'));
    }

    #[test]
    fn a_branch_knows_when_it_is_out_of_date() {
        let mut tree = Tree::default();
        assert!(!tree.stale(r"C:\Work", ["a"].into_iter()), "never unfolded");
        tree.learn(r"C:\Work\", vec![folder(r"C:\Work\a", true), folder(r"C:\Work\b", true)]);
        assert!(!tree.stale(r"c:\work", ["b", "A"].into_iter()));
        assert!(tree.stale(r"C:\Work", ["a"].into_iter()));
        assert!(tree.stale(r"C:\Work", ["a", "c"].into_iter()));
    }

    #[test]
    fn rows_in_view_keep_their_ids_apart() {
        for first in [0, 7, 299, 300, 1234] {
            for at in first..first + 40 {
                assert_eq!(index(slot(at), first), at);
            }
        }
        assert!(inside(r"C:\Users", r"C:\") && inside(r"C:\a\b", r"C:\A") && !inside(r"C:\ab", r"C:\a") && !inside(r"C:\", r"C:\"));
    }

    #[test]
    fn folders_say_whether_something_is_in_them() {
        let dir = std::env::temp_dir().join(format!("glaze-tree-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("10").join("in")).unwrap();
        std::fs::create_dir_all(dir.join("9")).unwrap();
        std::fs::write(dir.join("9").join("file"), "").unwrap();
        std::fs::write(dir.join("file"), "").unwrap();
        let found = folders(&dir.to_string_lossy());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.iter().map(|f| (&*f.name, f.last)).collect::<Vec<_>>(), [("9", true), ("10", false)]);
    }
}
