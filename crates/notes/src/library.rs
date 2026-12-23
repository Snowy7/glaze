//! Notes: a folder of plain Markdown files, so they are the person's own in any app. The files
//! are the only truth; what is kept here is what the sidebar shows, read again when they change.
use crate::{app::Kept, document::Document, markdown};
use anyhow::{Context, Result};
use glaze_app::files;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};
use windows::Win32::UI::Shell::FOLDERID_Documents;

/// More of a note than this is not looked into.
const LONGEST: u64 = 1 << 20;
const MOST: usize = 20_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub path: PathBuf,
    pub name: String,
    /// The first words after its name.
    pub line: String,
    pub modified: SystemTime,
    size: u64,
    pub tags: Vec<String>,
    pub links: Vec<String>,
}

/// What Notes remembers between runs, beside the drafts.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Another folder for notes, such as an Obsidian vault.
    pub folder: Option<PathBuf>,
    pub pins: Vec<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub side: bool,
    pub wrap: bool,
    pub numbers: bool,
    pub spelling: bool,
    pub font: String,
    pub size: i32,
    pub dark_pages: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            folder: None,
            pins: Vec::new(),
            recent: Vec::new(),
            side: true,
            wrap: true,
            numbers: false,
            spelling: true,
            font: String::new(),
            size: 16,
            dark_pages: false,
        }
    }
}
impl Settings {
    pub fn load() -> Self {
        let Ok(dir) = crate::document::folder() else { return Self::default() };
        fs::read(dir.join("notes.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self) -> Result<()> {
        let dir = crate::document::folder()?;
        fs::create_dir_all(&dir)?;
        crate::document::atomic(&dir.join("notes.json"), &serde_json::to_vec_pretty(self)?)
    }
    /// Where notes are kept. It is made with the first note.
    pub fn notes(&self) -> Result<PathBuf> {
        if let Some(folder) = std::env::var_os("GLAZE_NOTES") {
            return Ok(folder.into());
        }
        match &self.folder {
            Some(folder) => Ok(folder.clone()),
            None => Ok(files::known(&FOLDERID_Documents).context("Windows has no Documents folder.")?.join("Notes")),
        }
    }
}

/// Every note in the folder and the folders in it, the last changed first. Notes that are as
/// they were in `old` are not read again.
pub fn scan(folder: &Path, old: &[Note]) -> Vec<Note> {
    let known: HashMap<&Path, &Note> = old.iter().map(|n| (n.path.as_path(), n)).collect();
    let mut out = Vec::new();
    let mut folders = vec![(folder.to_owned(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Ok(meta) = entry.metadata() else { continue };
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            if meta.is_dir() {
                if depth < 8 {
                    folders.push((path, depth + 1));
                }
            } else if is_note(&path) && out.len() < MOST {
                let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                match known.get(path.as_path()) {
                    Some(n) if n.modified == modified && n.size == meta.len() => out.push((*n).clone()),
                    _ => out.push(note(path, modified, meta.len())),
                }
            }
        }
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.name.cmp(&b.name)));
    out
}
pub fn is_note(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("md"))
}
fn text(path: &Path) -> String {
    let small = fs::metadata(path).is_ok_and(|m| m.len() <= LONGEST);
    small.then(|| fs::read(path).ok()).flatten().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}
fn note(path: PathBuf, modified: SystemTime, size: u64) -> Note {
    let text = text(&path);
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    // A line of nothing but tags says nothing the tags don't.
    let tags = |l: &&str| l.split_whitespace().all(|w| w.len() > 1 && w.starts_with('#') && !w.starts_with("##"));
    let mut lines = body(&text).lines().filter(|l| !tags(l)).map(plain).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default();
    // The first line is usually the name again.
    let line = if name_of(&first) == name { lines.next().unwrap_or_default() } else { first };
    let line = line.chars().take(120).collect();
    Note { name, line, modified, size, tags: markdown::tags(&text), links: markdown::links(&text), path }
}
/// A note without the facts some apps put at its top.
fn body(text: &str) -> &str {
    let text = text.trim_start_matches('\u{feff}');
    text.strip_prefix("---\n").and_then(|t| t.split_once("\n---")).map_or(text, |t| t.1)
}
/// A line without its marks.
fn plain(line: &str) -> String {
    let line = line.trim().trim_start_matches(['#', '>', '-', '*', '+', ' ']);
    let line = line.trim_start_matches("[ ] ").trim_start_matches("[x] ");
    line.replace("**", "").replace("==", "").replace("[[", "").replace("]]", "").replace('`', "").trim().into()
}

/// The name a note gets from its first line, fit to be a file's name.
pub fn name_of(text: &str) -> String {
    let line = body(text).lines().map(plain).find(|l| !l.is_empty()).unwrap_or_default();
    let clean: String = line.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let words = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut name: String = words.chars().take(60).collect();
    // Cut at a word rather than inside one.
    if name.len() < words.len()
        && let Some((whole, _)) = name.rsplit_once(' ')
    {
        name = whole.into();
    }
    let name = name.trim_matches(['.', ' ']);
    let device = |n: &str| {
        let n = n.to_ascii_uppercase();
        matches!(n.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (n.len() == 4 && (n.starts_with("COM") || n.starts_with("LPT")))
    };
    if name.is_empty() || device(name) { "New note".into() } else { name.into() }
}

/// The note a link means, by its name in any case, or by the end of its path.
pub fn find<'a>(notes: &'a [Note], name: &str) -> Option<&'a Note> {
    let name = name.split('#').next().unwrap_or(name).trim().trim_end_matches(".md").to_lowercase().replace('/', "\\");
    let last = name.rsplit('\\').next().unwrap_or(&name);
    let mut same = notes.iter().filter(|n| n.name.to_lowercase() == last);
    if name == last {
        same.next()
    } else {
        same.find(|n| n.path.with_extension("").to_string_lossy().to_lowercase().ends_with(&name))
    }
}

/// The notes that hold every word of a search, names first, each with the line it is on.
pub fn search(notes: &[Note], query: &str) -> Vec<(Note, String)> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let tag = query.strip_prefix('#').filter(|t| !t.is_empty() && !t.contains(' '));
    let (mut named, mut found) = (Vec::new(), Vec::new());
    for note in notes {
        if let Some(tag) = tag {
            if note.tags.iter().any(|t| t == tag || t.strip_prefix(tag).is_some_and(|rest| rest.starts_with('/'))) {
                named.push((note.clone(), note.line.clone()));
            }
            continue;
        }
        let name = note.name.to_lowercase();
        if words.iter().all(|w| name.contains(w)) {
            named.push((note.clone(), note.line.clone()));
            continue;
        }
        let text = text(&note.path);
        let lower = text.to_lowercase();
        if words.iter().all(|w| lower.contains(w) || name.contains(w)) {
            let holds = |l: &&str| words.iter().any(|w| l.to_lowercase().contains(w));
            let line = text.lines().find(holds).map(plain).unwrap_or_default();
            found.push((note.clone(), line.chars().take(120).collect()));
        }
    }
    named.extend(found);
    named
}

/// Every tag and how many notes have it, the most used first.
pub fn tags(notes: &[Note]) -> Vec<(String, usize)> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for tag in notes.iter().flat_map(|n| &n.tags) {
        *count.entry(tag).or_default() += 1;
    }
    let mut out: Vec<_> = count.into_iter().map(|(t, n)| (t.to_owned(), n)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Writes a note into the folder. A new one is named by its first line, and `named` (the name
/// it got that way) lets its file follow that line until it is closed.
pub fn keep(folder: &Path, doc: &Document, named: Option<&str>) -> Result<Kept> {
    let name = name_of(&doc.text);
    let mut doc = doc.clone();
    let (path, named) = match doc.path.clone() {
        None => {
            fs::create_dir_all(folder)?;
            (files::free_name(folder, &name, "md")?, Some(name))
        }
        Some(path) if named.is_some_and(|n| n != name) && path.exists() => {
            let new = files::free_name(path.parent().unwrap_or(folder), &name, "md")?;
            fs::rename(&path, &new)?;
            doc.path = Some(new.clone());
            (new, Some(name))
        }
        Some(path) => {
            fs::create_dir_all(path.parent().unwrap_or(folder))?;
            (path, named.map(str::to_owned))
        }
    };
    let modified = doc.save(&path)?;
    Ok(Kept { path, modified, named })
}

/// Keeps a picture beside a note, and says how the note names it.
pub fn keep_picture(folder: &Path, note: &str, bytes: &[u8]) -> Result<String> {
    let image = glaze_app::picture::read(bytes).context("This picture can’t be read.")?;
    let png = glaze_app::picture::encode(&image, glaze_app::picture::Format::Png)?;
    let pictures = folder.join("Pictures");
    fs::create_dir_all(&pictures)?;
    let path = files::free_name(&pictures, note, "png")?;
    crate::document::atomic(&path, &png)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().replace(' ', "%20");
    Ok(format!("Pictures/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_folder_of_notes_is_read_searched_and_linked() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("glaze-notes-{}", std::process::id()));
        fs::create_dir_all(dir.join("Work"))?;
        fs::write(dir.join("Plan.md"), "# Plan\n\nCall **Sara** about [[work/budget]] #home")?;
        fs::write(dir.join("Work/Budget.md"), "---\na: b\n---\nNumbers for the كتاب\n#work/money")?;
        fs::write(dir.join("other.txt"), "not a note")?;
        let notes = scan(&dir, &[]);
        assert_eq!(notes.len(), 2);
        let plan = find(&notes, "plan").unwrap();
        assert_eq!((plan.line.as_str(), &plan.tags[..]), ("Call Sara about work/budget #home", &["home".to_owned()][..]));
        assert_eq!(find(&notes, &plan.links[0]).unwrap().name, "Budget");
        assert_eq!(find(&notes, "Home/Budget"), None);
        let names = |q: &str| search(&notes, q).into_iter().map(|(n, l)| (n.name, l)).collect::<Vec<_>>();
        assert_eq!(names("كتاب numbers"), [("Budget".into(), "Numbers for the كتاب".into())]);
        assert_eq!(names("#work").len(), 1);
        assert!(names("sara budget").len() == 1 && names("nothing").is_empty());
        assert_eq!(tags(&notes).len(), 2);
        // Nothing changed: nothing is read, and it is the same list.
        assert_eq!(scan(&dir, &notes), notes);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
    #[test]
    fn a_new_note_follows_its_first_line_and_an_old_one_stays() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("glaze-keep-{}", std::process::id()));
        let doc = |text: &str, kept: Option<&Kept>| Document {
            text: std::sync::Arc::new(text.into()),
            path: kept.map(|k| k.path.clone()),
            modified: kept.map(|k| k.modified),
            ..Document::default()
        };
        let first = keep(&dir, &doc("Pl", None), None)?;
        let second = keep(&dir, &doc("# Plan\nmore", Some(&first)), first.named.as_deref())?;
        assert_eq!(second.path, dir.join("Plan.md"));
        assert!(!first.path.exists());
        let third = keep(&dir, &doc("# Other", Some(&second)), None)?;
        assert_eq!(third.path, second.path);
        assert_eq!(fs::read_to_string(&third.path)?, "# Other");
        // Someone else changed it: it is not written over.
        assert!(keep(&dir, &doc("mine", Some(&second)), None).is_err() || second.modified == third.modified);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
    #[test]
    fn a_note_is_named_by_its_first_line() {
        assert_eq!(name_of("\n# Trip: to \"Rome\"?\nmore"), "Trip to Rome");
        assert_eq!(name_of("- [ ] **buy** milk"), "buy milk");
        assert_eq!(name_of("con"), "New note");
        assert_eq!(name_of("***"), "New note");
        assert_eq!(name_of(&"word ".repeat(30)).len(), 59);
    }
}
