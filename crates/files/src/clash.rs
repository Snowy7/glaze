//! Names that are taken already. Before it copies or moves something, Files looks for what is in
//! the way and asks about it in its own window. Folders that are on both sides become one. Then
//! each item goes to a name that is free ([`Operation::Place`]), so Windows has nothing to ask.
use crate::{
    app::App,
    compare::{self, Mark},
    model::size_label,
    native::Modifiers,
    progress::folder_label,
    shell::{self, Operation, Placed},
    trash,
};
use anyhow::Result;
use glaze_app::parts::counted;
use glaze_desktop::desktop_view::unique_name;
use glaze_ui::*;
use std::{collections::HashSet, fs::Metadata, os::windows::fs::MetadataExt, path::Path, time::Instant};
use windows::{Win32::Storage::FileSystem::GetDriveTypeW, core::HSTRING};

pub const BASE: u32 = 8900;
/// Beyond that many it would take too long to look at each, and Windows asks.
const MOST: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Replace,
    Both,
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Row(usize, Choice),
    All(Choice),
    Go,
    Cancel,
}

/// Something that goes where another thing has its name.
struct Clash {
    from: String,
    to: String,
    /// How the new one stands to the one there; none where one of them is no file, which rules
    /// out replacing it.
    stands: Option<Mark>,
    /// Time and size of the new one, and of the one there.
    sides: [(u64, Option<u64>); 2],
    choice: Choice,
}

pub struct Question {
    destination: String,
    moving: bool,
    /// What is replaced can go to the Recycle Bin.
    bin: bool,
    /// What goes there without a question.
    free: Vec<Placed>,
    /// Folders that go into ones of the same name, each before those inside it.
    merged: Vec<String>,
    rows: Vec<Clash>,
    /// The names that will be taken, small.
    claimed: HashSet<String>,
    focus: usize,
    /// The arrow keys were used, so the row they are at is shown.
    keys: bool,
    pub scroll: Scroll,
    actions: Vec<Action>,
}

fn text(path: &Path) -> Option<String> {
    path.to_str().map(str::to_owned)
}

fn side(file: &Metadata) -> (u64, Option<u64>) {
    (file.last_write_time(), file.is_file().then_some(file.len()))
}

/// The drive of this folder is one whose files go to the Recycle Bin.
fn has_bin(folder: &str) -> bool {
    // SAFETY: asks for the kind of a drive, by a text that outlives the call.
    folder.as_bytes().get(1) == Some(&b':') && folder.get(..2).is_some_and(|root| unsafe { GetDriveTypeW(&HSTRING::from(format!(r"{root}\"))) } == 3)
}

/// `to`, or with a number what isn't there and isn't in `claimed`, which then has it too.
fn free_name(to: &Path, claimed: &mut HashSet<String>) -> Option<String> {
    let folder = to.parent()?;
    let whole = to.file_name()?.to_str()?;
    let (stem, ending) = match (to.is_dir(), whole.rfind('.')) {
        (false, Some(dot)) if dot > 0 => whole.split_at(dot),
        _ => (whole, ""),
    };
    let taken = |name: &str| {
        let path = folder.join(name);
        path.symlink_metadata().is_ok() || claimed.contains(&path.to_string_lossy().to_lowercase())
    };
    let name = text(&folder.join(unique_name(stem, ending, taken)))?;
    claimed.insert(name.to_lowercase());
    Some(name)
}

/// Gives what was free when it was asked about another name if it no longer is.
pub fn still_free(items: &mut [Placed]) {
    let mut claimed = items.iter().map(|item| item.to.to_lowercase()).collect();
    for item in items.iter_mut().filter(|item| !item.replaces && Path::new(&item.to).symlink_metadata().is_ok()) {
        if let Some(name) = free_name(Path::new(&item.to), &mut claimed) {
            item.to = name;
        }
    }
}

impl Question {
    /// What to ask before this is done. None where no name is taken, and where only Windows can
    /// tell: on phones, out of the Recycle Bin, or where a folder can't be read.
    pub fn about(operation: &Operation) -> Option<Self> {
        let Operation::Copy { paths, destination, moving } = operation else { return None };
        let into = Path::new(destination);
        // Moving something to where it is does nothing; copies beside the original get a new name.
        let mut paths: Vec<_> = paths.iter().filter(|path| !(*moving && shell::same_parent(path, destination))).collect();
        paths.dedup();
        let known = |path: &&String| {
            let own = shell::same_parent(path, destination) || shell::is_same_or_descendant(path, destination);
            Path::new(path).is_absolute() && !trash::holds(path) && !own
        };
        if !into.is_absolute() || !paths.iter().all(known) {
            return None;
        }
        let mut names = HashSet::new();
        let mut taken = |path: &&String| {
            Path::new(path).file_name().is_some_and(|name| {
                !names.insert(name.to_string_lossy().to_lowercase()) || into.join(name).symlink_metadata().is_ok()
            })
        };
        if !paths.iter().any(&mut taken) {
            return None;
        }
        let mut question = Self {
            destination: destination.clone(),
            moving: *moving,
            bin: has_bin(destination),
            free: Vec::new(),
            merged: Vec::new(),
            rows: Vec::new(),
            claimed: HashSet::new(),
            focus: 0,
            keys: false,
            scroll: Scroll::default(),
            actions: Vec::new(),
        };
        for path in paths {
            question.add(Path::new(path), into)?;
        }
        // One file alone was meant to go there.
        if let [only] = &mut question.rows[..]
            && question.free.is_empty()
            && only.stands.is_some()
        {
            only.choice = Choice::Replace;
        }
        Some(question)
    }

    fn add(&mut self, from: &Path, into: &Path) -> Option<()> {
        if self.free.len() + self.rows.len() > MOST {
            return None;
        }
        let to = into.join(from.file_name()?);
        let source = text(from)?;
        let Ok(old) = to.symlink_metadata() else {
            // Two of the same name, from different folders, both get there.
            let to = if self.claimed.insert(text(&to)?.to_lowercase()) { text(&to)? } else { free_name(&to, &mut self.claimed)? };
            self.free.push(Placed { from: source, to, replaces: false });
            return Some(());
        };
        let new = from.symlink_metadata().ok()?;
        if new.is_dir() && old.is_dir() {
            self.merged.push(source);
            for item in std::fs::read_dir(from).ok()? {
                self.add(&item.ok()?.path(), &to)?;
            }
            return Some(());
        }
        let files = new.is_file() && old.is_file();
        let sides = [side(&new), side(&old)];
        let stands = files.then(|| compare::files(sides[0], sides[1]));
        // The same file by another way to it: replacing it would take it away.
        if stands == Some(Mark::Same) && from.canonicalize().ok()? == to.canonicalize().ok()? {
            return None;
        }
        let name = to.file_name()?.to_string_lossy().to_lowercase();
        let to = text(&to)?;
        // Windows' own notes on a folder are nothing to be asked about.
        if files && matches!(name.as_str(), "desktop.ini" | "thumbs.db") {
            if self.moving {
                self.free.push(Placed { from: source, to, replaces: true });
            }
            return Some(());
        }
        let choice = match stands {
            Some(Mark::Older | Mark::Same) => Choice::Skip,
            Some(_) => Choice::Replace,
            None => Choice::Both,
        };
        self.rows.push(Clash { from: source, to, stands, sides, choice });
        Some(())
    }

    /// Nothing has to be asked: only folders become one.
    pub fn is_clear(&self) -> bool {
        self.rows.is_empty()
    }

    /// What was decided, item by item.
    pub fn answer(mut self) -> Operation {
        let mut items = self.free;
        for row in self.rows {
            match row.choice {
                Choice::Replace => items.push(Placed { from: row.from, to: row.to, replaces: true }),
                Choice::Both => {
                    let to = free_name(Path::new(&row.to), &mut self.claimed).unwrap_or(row.to);
                    items.push(Placed { from: row.from, to, replaces: false });
                }
                Choice::Skip => {}
            }
        }
        let emptied = if self.moving { self.merged } else { Vec::new() };
        Operation::Place { items, destination: self.destination, moving: self.moving, bin: self.bin, emptied }
    }

    fn set(&mut self, row: usize, choice: Choice) {
        if let Some(row) = self.rows.get_mut(row)
            && (choice != Choice::Replace || row.stands.is_some())
        {
            row.choice = choice;
        }
    }

    fn all(&mut self, choice: Choice) {
        (0..self.rows.len()).for_each(|row| self.set(row, choice));
    }

    pub fn action(&self, id: u32) -> Option<Action> {
        self.actions.get(id.checked_sub(BASE)? as usize).copied()
    }

    fn title(&self) -> String {
        let folder = folder_label(&self.destination);
        match &self.rows[..] {
            [row] => {
                let name = Path::new(&row.to).file_name().unwrap_or_default().to_string_lossy();
                format!("“{name}” is already in “{folder}”")
            }
            rows => format!("{} are already in “{folder}”", counted(rows.len(), "item", "items")),
        }
    }

    /// "3 new, 2 replaced, 1 skipped"
    fn summary(&self) -> String {
        let of = |choice| self.rows.iter().filter(|row| row.choice == choice).count();
        let parts = [(self.free.len(), "new"), (of(Choice::Replace), "replaced"), (of(Choice::Both), "beside the old"), (of(Choice::Skip), "skipped")];
        let parts: Vec<_> = parts.iter().filter(|(count, _)| *count > 0).map(|(count, word)| format!("{} {word}", glaze_app::parts::count(*count))).collect();
        parts.join(", ")
    }
}

const CHOICES: [(Choice, &str); 3] = [(Choice::Replace, "Replace"), (Choice::Both, "Keep both"), (Choice::Skip, "Skip")];

/// Asks, over the whole window.
pub fn draw(f: &mut Frame<'_>, question: &mut Question, bounds: Rect) {
    let s = f.s;
    let px = |v: f32| (v * s).round();
    let c = f.theme.color;
    let mut actions = Vec::new();
    // The id of the first of the choices, which follow one another.
    let mut choices = |of: &dyn Fn(Choice) -> Action, all: bool| {
        let id = BASE + actions.len() as u32;
        actions.extend(CHOICES.iter().filter(|(choice, _)| all || *choice != Choice::Replace).map(|(choice, _)| of(*choice)));
        id
    };

    f.fill(bounds, 0.0, c.shadow.with_alpha(0.36));
    f.list.hits.clear();
    let several = question.rows.len() > 1;
    let (row_h, band_h) = (px(48.0), px(36.0));
    let rows_h = row_h * question.rows.len() as f32;
    let width = px(800.0).min(bounds.width() - px(36.0));
    let fixed = px(20.0) * 2.0 + px(56.0) + px(8.0) + band_h + px(16.0) + px(32.0);
    let height = (fixed + rows_h).min(px(560.0)).min(bounds.height() - px(36.0));
    let panel = bounds.place(width, height, Align::Center, Align::Center);
    f.push(Op::Shadow { rect: panel, radius: px(14.0), spread: px(16.0), drop: px(6.0), color: c.shadow.with_alpha(c.shadow.a * 0.35) });
    f.fill(panel, px(14.0), c.elevated.with_alpha(1.0));

    let inner = panel.inset(Insets::all(px(20.0)));
    let (head, body) = inner.take_top(px(56.0), px(8.0));
    let (title, note) = head.take_top(px(30.0), 0.0);
    f.text_in(title, &question.title(), TextRole::Title3, c.label, Align::Start);
    let words = match (question.bin, question.rows.iter().any(|row| row.choice == Choice::Replace)) {
        (_, false) => "Nothing there is replaced.",
        (true, true) => "What is replaced goes to the Recycle Bin. Ctrl+Z brings it back.",
        (false, true) => "There is no Recycle Bin on that drive: what is replaced is gone.",
    };
    f.text_in(note.take_top(px(22.0), 0.0).0, words, TextRole::Callout, c.secondary, Align::Start);

    let (footer, body) = body.take_bottom(px(32.0), px(16.0));
    // Room for the four columns: the name, both sides and the choice.
    let choice_w = px(228.0);
    let wide = inner.width() >= px(640.0);
    let side_w = if wide { px(140.0) } else { 0.0 };
    let columns = |row: Rect| {
        let (choice, rest) = row.inset(Insets { left: px(10.0), top: 0.0, right: px(6.0), bottom: 0.0 }).take_right(choice_w, px(12.0));
        let (old, rest) = rest.take_right(side_w, 0.0);
        let (new, name) = rest.take_right(side_w, if wide { px(12.0) } else { 0.0 });
        (name, new, old, choice.place(choice_w, px(28.0), Align::Center, Align::Center))
    };

    let (band, list) = body.take_top(band_h, 0.0);
    let band = band.inset(Insets { left: 0.0, top: 0.0, right: 0.0, bottom: px(2.0) });
    f.fill(band, px(7.0), c.well);
    let (name, new, old, choice) = columns(band);
    f.text_in(name, "Name", TextRole::Callout, c.secondary, Align::Start);
    if wide {
        f.text_in(new, "Coming in", TextRole::Callout, c.secondary, Align::Start);
        f.text_in(old, "There now", TextRole::Callout, c.secondary, Align::Start);
    }
    if several {
        let same = |choice| question.rows.iter().all(|row| row.choice == choice || (choice == Choice::Replace && row.stands.is_none()));
        let chosen = CHOICES.iter().position(|(choice, _)| same(*choice)).unwrap_or(usize::MAX);
        f.segmented(choices(&Action::All, true), choice, &["Replace all", "Keep both", "Skip all"], chosen);
    }
    let (now, folder) = (Instant::now(), Path::new(&question.destination));
    f.scroll(list, &question.scroll, now, |f, origin| {
        for (index, row) in question.rows.iter().enumerate() {
            let rect = Rect::new(list.left, origin.y + row_h * index as f32, list.width(), row_h);
            if !rect.intersects(&list) {
                continue;
            }
            if question.keys && index == question.focus {
                f.fill(rect.inset(Insets::xy(0.0, px(2.0))), px(7.0), c.accent_wash);
            }
            let (name, new, old, choice) = columns(rect);
            let to = Path::new(&row.to);
            let inside = to.parent().and_then(|parent| parent.strip_prefix(folder).ok()).map(|inside| inside.to_string_lossy()).filter(|inside| !inside.is_empty());
            let sizes = row.sides.map(|(_, size)| size.map_or("Folder".into(), size_label));
            let [new_words, old_words] = [(0, Mark::Newer, Mark::Older), (1, Mark::Older, Mark::Newer)].map(|(side, newer, older)| {
                let (time, size) = (row.sides[side].0, sizes[side].clone());
                let size = match row.stands {
                    Some(mark) if mark == newer => format!("{size}, newer"),
                    Some(mark) if mark == older => format!("{size}, older"),
                    Some(Mark::Same) => format!("{size}, the same"),
                    _ => size,
                };
                (shell::modified_label(time), size)
            });
            let lines = |rect: Rect| {
                let rect = rect.inset(Insets::xy(0.0, px(5.0)));
                rect.take_top((rect.height() * 0.52).round(), 0.0)
            };
            let below = match (inside, wide) {
                (Some(inside), true) => Some(format!("in {inside}")),
                (None, true) => None,
                (_, false) if row.stands.is_none_or(|mark| mark == Mark::Different) => Some(format!("{}, there {}", sizes[0], sizes[1])),
                (_, false) if sizes[0] != sizes[1] => Some(format!("{} instead of {}", new_words.1, sizes[1])),
                (_, false) => Some(new_words.1.clone()),
            };
            let title = to.file_name().unwrap_or_default().to_string_lossy();
            if let Some(below) = below {
                let (top, bottom) = lines(name);
                f.text_in(top, &title, TextRole::Body, c.label, Align::Start);
                f.text_in(bottom, &below, TextRole::Footnote, c.secondary, Align::Start);
            } else {
                f.text_in(name, &title, TextRole::Body, c.label, Align::Start);
            }
            if wide {
                for (rect, (time, size), newer) in [(new, new_words, Mark::Newer), (old, old_words, Mark::Older)] {
                    let (top, bottom) = lines(rect);
                    let ink = if row.stands == Some(newer) { c.label } else { c.secondary };
                    f.text_in(top, &time, TextRole::Callout, ink, Align::Start);
                    f.text_in(bottom, &size, TextRole::Footnote, ink, Align::Start);
                }
            }
            let whole = row.stands.is_some();
            let names: Vec<_> = CHOICES.iter().filter(|(choice, _)| whole || *choice != Choice::Replace).collect();
            let chosen = names.iter().position(|(choice, _)| *choice == row.choice).unwrap_or(usize::MAX);
            let names: Vec<_> = names.iter().map(|(_, name)| *name).collect();
            f.segmented(choices(&|choice| Action::Row(index, choice), whole), choice, &names, chosen);
        }
        rows_h
    });

    let go = if question.moving { "Move" } else { "Copy" };
    let mut button = |f: &mut Frame<'_>, room: Rect, label: &str, kind, action| {
        let width = f.button_size(label, false).0.max(px(88.0));
        let (rect, rest) = room.take_right(width, px(8.0));
        actions.push(action);
        f.button(BASE + actions.len() as u32 - 1, rect, label, None, kind, true);
        rest
    };
    let rest = button(f, footer, go, ButtonKind::Filled, Action::Go);
    let rest = button(f, rest, "Cancel", ButtonKind::Gray, Action::Cancel);
    f.text_in(rest, &question.summary(), TextRole::Callout, c.secondary, Align::Start);
    question.actions = actions;
}

impl App {
    /// Asks before something is copied or moved. Several of these are asked one after another.
    pub fn ask_about(&mut self, question: Question) -> Result<()> {
        self.close_palette()?;
        self.batch_rename = None;
        self.quick_look = false;
        self.focus(crate::app::Field::None)?;
        self.clashes.push_back(question);
        Ok(())
    }

    pub fn clash_action(&mut self, action: Action) -> Result<()> {
        let Some(question) = self.clashes.front_mut() else { return Ok(()) };
        match action {
            Action::Row(row, choice) => question.set(row, choice),
            Action::All(choice) => question.all(choice),
            Action::Cancel => {
                self.clashes.pop_front();
                self.status = "Nothing was copied or moved".into();
            }
            Action::Go => {
                if let Some(question) = self.clashes.pop_front() {
                    let operation = question.answer();
                    if matches!(&operation, Operation::Place { items, .. } if items.is_empty()) {
                        self.status = "Everything was skipped".into();
                    } else {
                        self.run_operation(operation)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Enter and Esc; R, K and S for all of them, and the arrow keys for one after another.
    pub fn clash_key(&mut self, key: u16, m: Modifiers) -> Result<()> {
        let Some(question) = self.clashes.front_mut().filter(|_| !m.control && !m.alt) else { return Ok(()) };
        match key {
            0x0d => return self.clash_action(Action::Go),
            0x1b => return self.clash_action(Action::Cancel),
            0x52 => question.all(Choice::Replace),
            0x4b => question.all(Choice::Both),
            0x53 => question.all(Choice::Skip),
            0x26 | 0x28 => {
                if question.keys {
                    let last = question.rows.len().saturating_sub(1);
                    question.focus = if key == 0x26 { question.focus.saturating_sub(1) } else { (question.focus + 1).min(last) };
                }
                question.keys = true;
                let row = 48.0 * self.surface.scale();
                question.scroll.reveal(row * question.focus as f32, row * (question.focus + 1) as f32, Instant::now());
            }
            0x25 | 0x27 => {
                question.keys = true;
                if let Some(row) = question.rows.get(question.focus) {
                    let at = CHOICES.iter().position(|(choice, _)| *choice == row.choice).unwrap_or(0);
                    let to = if key == 0x25 { at.saturating_sub(1) } else { (at + 1).min(2) };
                    question.set(question.focus, CHOICES[to].0);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::undo;
    use std::{fs, path::PathBuf, time::{Duration, SystemTime}};
    use windows::Win32::Foundation::HWND;

    /// Something to draw.
    pub fn sample(several: bool, bin: bool) -> Question {
        const DAY: u64 = 864_000_000_000;
        let day = 134100000000000000;
        let of = |name: &str, stands, new: (u64, Option<u64>), old: (u64, Option<u64>), choice| Clash {
            from: format!(r"C:\Users\Alex\Work plans\{name}"),
            to: format!(r"C:\Users\Alex\Backup of plans\{name}"),
            stands,
            sides: [new, old],
            choice,
        };
        let mut rows = vec![
            of("Budget.xlsx", Some(Mark::Newer), (day, Some(18_400)), (day - DAY * 9, Some(18_100)), Choice::Replace),
            of("Roadmap.md", Some(Mark::Older), (day - DAY * 40, Some(4_100)), (day - DAY, Some(5_300)), Choice::Skip),
            of(r"Design\Cover with a rather long name for the front page.png", Some(Mark::Same), (day, Some(4_194_304)), (day, Some(4_194_304)), Choice::Skip),
            of("Notes", None, (day, None), (day - DAY * 3, Some(900)), Choice::Both),
        ];
        rows.truncate(if several { 4 } else { 1 });
        Question {
            destination: r"C:\Users\Alex\Backup of plans".into(),
            moving: false,
            bin,
            free: if several { vec![Placed { from: String::new(), to: String::new(), replaces: false }; 12] } else { Vec::new() },
            merged: Vec::new(),
            rows,
            claimed: HashSet::new(),
            focus: 1,
            keys: several && bin,
            scroll: Scroll::default(),
            actions: Vec::new(),
        }
    }

    struct Folders(PathBuf);
    impl Folders {
        fn new(name: &str) -> Result<Self> {
            let root = std::env::temp_dir().join(format!("glaze-clash-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join(r"from\Plans\Old"))?;
            fs::create_dir_all(root.join(r"to\Plans\Old"))?;
            Ok(Self(root))
        }
        fn at(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }
        fn write(&self, name: &str, words: &str, hours_ago: u64) -> Result<()> {
            fs::write(self.0.join(name), words)?;
            let time = SystemTime::now() - Duration::from_secs(hours_ago * 3600);
            Ok(fs::File::options().write(true).open(self.0.join(name))?.set_modified(time)?)
        }
        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.0.join(name)).unwrap_or_default()
        }
        fn copy(&self, names: &[&str], moving: bool) -> Operation {
            let paths = names.iter().map(|name| self.at(&format!(r"from\{name}"))).collect();
            Operation::Copy { paths, destination: self.at("to"), moving }
        }
        fn fill(&self) -> Result<()> {
            self.write(r"from\new.txt", "new", 1)?;
            for (folder, name, mine, theirs) in [("", "newer", 1, 5), ("", "older", 5, 1), (r"Plans\Old\", "deep", 1, 5)] {
                self.write(&format!(r"from\{folder}{name}.txt"), &format!("my {name}"), mine)?;
                self.write(&format!(r"to\{folder}{name}.txt"), &format!("their {name}"), theirs)?;
            }
            self.write(r"from\Plans\alone.txt", "alone", 1)
        }
    }
    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const ALL: [&str; 4] = ["new.txt", "newer.txt", "older.txt", "Plans"];

    fn choices(question: &Question) -> Vec<(String, Choice)> {
        let mut rows: Vec<_> = question.rows.iter().map(|row| (Path::new(&row.to).file_name().unwrap().to_string_lossy().into_owned(), row.choice)).collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    }

    #[test]
    fn only_names_already_taken_are_asked_about() -> Result<()> {
        let folders = Folders::new("asks")?;
        folders.fill()?;
        assert!(Question::about(&folders.copy(&["new.txt"], false)).is_none());
        let question = Question::about(&folders.copy(&ALL, false)).unwrap();
        // The newer ones are taken over. Folders of the same name become one.
        assert_eq!(choices(&question), [("deep.txt".into(), Choice::Replace), ("newer.txt".into(), Choice::Replace), ("older.txt".into(), Choice::Skip)]);
        assert_eq!((question.free.len(), question.merged.len()), (2, 2));
        assert_eq!(question.summary(), "2 new, 2 replaced, 1 skipped");
        // One alone was meant to go there, whatever its age.
        let question = Question::about(&folders.copy(&["older.txt"], false)).unwrap();
        assert_eq!(choices(&question), [("older.txt".into(), Choice::Replace)]);
        assert!(question.title().starts_with("“older.txt” is already in"));
        // Into itself, and beside the original: Windows knows what to say or do.
        let beside = Operation::Copy { paths: vec![folders.at(r"to\newer.txt")], destination: folders.at("to"), moving: false };
        let itself = Operation::Copy { paths: vec![folders.at("from")], destination: folders.at(r"from\Plans"), moving: false };
        assert!(Question::about(&beside).is_none() && Question::about(&itself).is_none());
        // A file where there is a folder can't take its place.
        folders.write(r"to\file", "file", 1)?;
        fs::create_dir(folders.at(r"from\file"))?;
        let mut question = Question::about(&folders.copy(&["file"], false)).unwrap();
        question.all(Choice::Replace);
        assert_eq!(choices(&question), [("file".into(), Choice::Both)]);
        Ok(())
    }

    #[test]
    fn each_item_goes_where_it_was_decided() -> Result<()> {
        let _sta = shell::Apartment::new()?;
        let folders = Folders::new("places")?;
        folders.fill()?;
        // As on a drive without a Recycle Bin.
        let run = |mut question: Question| {
            question.bin = false;
            let (result, back) = undo::perform(question.answer(), HWND::default(), None);
            result.map(|()| back)
        };
        let mut question = Question::about(&folders.copy(&["newer.txt", "older.txt"], false)).unwrap();
        question.set(1, Choice::Both);
        let back = run(question)?;
        assert_eq!((folders.read(r"to\newer.txt"), folders.read(r"to\older.txt")), ("my newer".into(), "their older".into()));
        assert_eq!(folders.read(r"to\older (2).txt"), "my older");
        // What was replaced there is gone, so only the other one can be taken back.
        assert!(matches!(back, Some(Operation::Delete { paths, permanent: false }) if paths == [folders.at(r"to\older (2).txt")]));

        // Something that came in the meantime stays as it is.
        let question = Question::about(&folders.copy(&["new.txt", "older.txt"], false)).unwrap();
        folders.write(r"to\new.txt", "just now", 0)?;
        run(question)?;
        assert_eq!((folders.read(r"to\new.txt"), folders.read(r"to\new (2).txt")), ("just now".into(), "new".into()));

        // A folder moved into one of its name leaves nothing behind, and goes back whole.
        let mut question = Question::about(&folders.copy(&["Plans"], true)).unwrap();
        question.all(Choice::Both);
        let back = run(question)?.expect("a way back");
        assert_eq!((folders.read(r"to\Plans\Old\deep (2).txt"), folders.read(r"to\Plans\alone.txt")), ("my deep".into(), "alone".into()));
        assert!(!Path::new(&folders.at(r"from\Plans")).exists());
        undo::perform(back, HWND::default(), None).0?;
        assert_eq!((folders.read(r"from\Plans\Old\deep.txt"), folders.read(r"to\Plans\Old\deep.txt")), ("my deep".into(), "their deep".into()));

        // One that is skipped keeps its folder.
        let mut question = Question::about(&folders.copy(&["Plans"], true)).unwrap();
        question.all(Choice::Skip);
        run(question)?;
        assert_eq!((folders.read(r"from\Plans\Old\deep.txt"), folders.read(r"to\Plans\alone.txt")), ("my deep".into(), "alone".into()));
        Ok(())
    }

    #[test]
    #[ignore = "uses the Recycle Bin"]
    fn what_was_replaced_comes_back() -> Result<()> {
        let _sta = shell::Apartment::new()?;
        let folders = Folders::new("bin")?;
        folders.fill()?;
        let empty = folders.at(r"from\Plans\Empty");
        fs::create_dir_all(&empty)?;
        fs::create_dir_all(folders.at(r"to\Plans\Empty"))?;
        let run = |operation| {
            let (result, back) = undo::perform(operation, HWND::default(), None);
            result.map(|()| back.expect("a way back"))
        };
        let state = || ["to\\newer.txt", "to\\older.txt", "to\\new.txt", "to\\Plans\\Old\\deep.txt", "from\\newer.txt", "from\\Plans\\Old\\deep.txt"].map(|name| folders.read(name));
        let before = state();
        for moving in [false, true] {
            let question = Question::about(&folders.copy(&ALL, moving)).unwrap();
            assert!(question.bin);
            let back = run(question.answer())?;
            let after = state();
            assert_eq!(after[..4], ["my newer", "their older", "new", "my deep"]);
            assert_eq!(after[4].is_empty(), moving);
            assert_ne!(Path::new(&empty).is_dir(), moving);
            let again = run(back)?;
            assert_eq!(state(), before);
            assert!(Path::new(&empty).is_dir());
            let back = run(again)?;
            assert_eq!(state(), after);
            run(back)?;
            assert_eq!(state(), before);
        }
        // Where the new one doesn't arrive, the old one is put back.
        let question = Question::about(&folders.copy(&["newer.txt"], false)).unwrap();
        let answer = question.answer();
        fs::remove_file(folders.at(r"from\newer.txt"))?;
        assert!(undo::perform(answer, HWND::default(), None).0.is_err());
        assert_eq!(folders.read(r"to\newer.txt"), "their newer");
        Ok(())
    }
}
