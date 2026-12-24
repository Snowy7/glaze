//! What the person's own agents can do with notes and documents.
use crate::{
    document::Document,
    library::{self, Note, Settings},
    open,
    print::{Printer, Work},
};
use anyhow::{Context, Result, bail, ensure};
use glaze_agent::{Answer, Call, SoFar};
use glaze_app::{files, when};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::SystemTime,
};

/// The most one answer carries, in characters.
const MOST: usize = 60_000;
/// Pages of a PDF read at a time: each is read by eye, so to speak.
const PAGES: usize = 8;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    #[serde(default)]
    words: String,
    limit: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    note: String,
    from: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    note: String,
    text: String,
    how: Option<How>,
}
#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum How {
    Add,
    Replace,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToPdf {
    note: String,
    to: Option<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    path: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Compare {
    left: String,
    right: String,
}

pub fn answer(call: &Call, _: SoFar) -> Result<Answer> {
    let folder = Settings::load().notes()?;
    let value = match call.tool.as_str() {
        "notes_find" => find(&folder, &call.read()?),
        "notes_read" => read(&folder, &call.read()?)?,
        "notes_write" => write(&folder, &call.read()?, recycle)?,
        "notes_pdf" => pdf(&folder, &call.read()?)?,
        "notes_open" => show(&folder, &call.read()?)?,
        "notes_compare" => {
            let ask: Compare = call.read()?;
            let left = Document::open(resolve(&folder, &ask.left)?)?;
            let right = resolve(&folder, &ask.right)?;
            let changes = crate::compare::disk(&left, &right)?;
            json!({"left": left.path, "right": right, "changes": changes})
        }
        _ => bail!("Unknown Notes tool."),
    };
    Ok(value.into())
}

fn find(folder: &Path, ask: &Find) -> Value {
    let notes = library::scan(folder, &[]);
    let found: Vec<(Note, String)> = if ask.words.trim().is_empty() {
        notes.into_iter().map(|n| (n.clone(), n.line)).collect()
    } else {
        library::search(&notes, &ask.words)
    };
    let shown: Vec<Value> = found
        .iter()
        .take(ask.limit.unwrap_or(20))
        .map(|(n, line)| json!({"note": n.name, "line": line, "tags": n.tags, "changed": moment(n.modified), "path": n.path}))
        .collect();
    json!({"folder": folder, "found": found.len(), "notes": shown})
}
fn moment(at: SystemTime) -> String {
    let t = when::local(at);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

/// The file somebody means by a note's name or by a full path.
fn resolve(folder: &Path, name: &str) -> Result<PathBuf> {
    let path = PathBuf::from(name);
    if path.is_absolute() {
        ensure!(path.is_file(), "There is no file {name}.");
        return Ok(path);
    }
    let notes = library::scan(folder, &[]);
    let note = library::find(&notes, name).with_context(|| format!("There is no note named “{name}”. notes_find lists them."))?;
    Ok(note.path.clone())
}

fn read(folder: &Path, ask: &Read) -> Result<Value> {
    let path = resolve(folder, &ask.note)?;
    let from = ask.from.unwrap_or(1).max(1);
    let opened = open::open(path.clone())?;
    let format = (!matches!(opened.kind, open::Kind::Fixed)).then(|| json!({
        "encoding": opened.doc.encoding.name(), "line_endings": opened.doc.ending.name(),
        "characters": opened.doc.text.chars().count(), "words": opened.doc.text.split_whitespace().count(),
        "unmarked_utf16": opened.doc.unmarked,
    }));
    let (text, pages) = open::text(opened, from - 1, PAGES)?;
    if let Some(pages) = pages {
        let last = (from + PAGES - 1).min(pages);
        return Ok(json!({"path": path, "pages": pages, "from": from, "text": text, "next": (last < pages).then_some(last + 1)}));
    }
    let lines = text.lines().count();
    let mut out = String::new();
    let mut next = None;
    for (i, line) in text.lines().enumerate().skip(from - 1) {
        if out.len() + line.len() > MOST && !out.is_empty() {
            next = Some(i + 1);
            break;
        }
        out.push_str(&line[..line.floor_char_boundary(MOST)]);
        out.push('\n');
    }
    Ok(json!({"path": path, "lines": lines, "from": from, "text": out, "next": next, "format": format}))
}

/// Writes only in the folder of notes. What is replaced goes to the Recycle Bin first.
fn write(folder: &Path, ask: &Write, recycle: impl Fn(PathBuf) -> Result<()>) -> Result<Value> {
    ensure!(!ask.text.trim().is_empty(), "There is nothing to write.");
    let notes = library::scan(folder, &[]);
    let old = library::find(&notes, &ask.note);
    let (path, done) = match (old, ask.how) {
        (Some(note), None) => bail!("“{}” exists. Choose `add` to write under it or `replace` to write it anew.", note.name),
        (Some(note), Some(how)) => {
            let mut doc = Document::open(note.path.clone())?;
            let text = if how == How::Add {
                format!("{}\n\n{}\n", doc.text.trim_end(), ask.text.trim_end())
            } else {
                let copy = files::free_name(note.path.parent().unwrap_or(folder), &format!("{} (before)", note.name), "md")?;
                fs::copy(&note.path, &copy)?;
                recycle(copy)?;
                ask.text.clone()
            };
            doc.text = Arc::new(text);
            doc.save(&note.path)?;
            (note.path.clone(), if how == How::Add { "added" } else { "replaced" })
        }
        (None, _) => {
            let mut parts: Vec<String> = ask.note.trim_end_matches(".md").split(['/', '\\']).map(library::name_of).collect();
            let name = parts.pop().context("Name the note.")?;
            let folder = parts.into_iter().take(8).fold(folder.to_owned(), |f, p| f.join(p));
            fs::create_dir_all(&folder)?;
            let path = files::free_name(&folder, &name, "md")?;
            let doc = Document { text: Arc::new(ask.text.clone()), ..Document::default() };
            doc.save(&path)?;
            (path, "new")
        }
    };
    Ok(json!({"note": path.file_stem().map(|n| n.to_string_lossy()), "path": path, "done": done}))
}
fn recycle(path: PathBuf) -> Result<()> {
    // SAFETY: this program answers one call on this thread and then ends.
    unsafe { windows::Win32::System::Ole::OleInitialize(None)? };
    files::recycle(Default::default(), &[path])?;
    Ok(())
}

/// Saves a note or a document as a PDF: beside it, or as the file that was named. Never over one.
fn pdf(folder: &Path, ask: &ToPdf) -> Result<Value> {
    let path = resolve(folder, &ask.note)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let to = match &ask.to {
        Some(to) => {
            ensure!(to.is_absolute() && to.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")), "Give a full path that ends in .pdf.");
            ensure!(to.parent().is_some_and(Path::is_dir), "There is no such folder.");
            ensure!(!to.exists(), "{} exists. Choose another name.", to.display());
            to.clone()
        }
        None => files::free_name(path.parent().unwrap_or(folder), &name, "pdf")?,
    };
    Work::Page(open::paper(&path)?).print(&Printer::file(&to)?, &name)?;
    Ok(json!({"path": path, "pdf": to, "pages": open::text(open::open(to.clone())?, 0, 0)?.1}))
}

fn show(folder: &Path, ask: &Open) -> Result<Value> {
    let path = if ask.path.is_empty() { PathBuf::from("--plain") } else { resolve(folder, &ask.path)? };
    Command::new(std::env::current_exe()?)
        // The window outlives the agent's request. Do not hold its reply pipe open.
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .arg("--inactive")
        .arg(&path)
        .spawn()?;
    Ok(json!({"opened": path}))
}

#[cfg(test)]
#[test]
fn agents_find_read_and_write_notes_and_never_lose_one() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("glaze-notes-agent-{}", std::process::id()));
    let kept = std::cell::RefCell::new(Vec::new());
    let bin = |p: PathBuf| {
        kept.borrow_mut().push(fs::read_to_string(&p)?);
        Ok(fs::remove_file(p)?)
    };
    let ask = |note: &str, text: &str, how| Write { note: note.into(), text: text.into(), how };
    let new = write(&folder, &ask("Work/Plan: spring", "# Plan\n\nPlant the #garden.", None), bin)?;
    assert_eq!(new["done"], "new");
    assert!(folder.join("Work").join("Plan spring.md").is_file());
    assert!(write(&folder, &ask("plan spring", "x", None), bin).is_err(), "not over a note without being told to");
    write(&folder, &ask("plan spring", "Water it.", Some(How::Add)), bin)?;
    let found = find(&folder, &Find { words: "water".into(), limit: None });
    assert_eq!((&found["found"], &found["notes"][0]["note"]), (&json!(1), &json!("Plan spring")));
    let all = read(&folder, &Read { note: "Plan spring".into(), from: Some(3) })?;
    assert_eq!(all["format"]["line_endings"], "CRLF");
    assert_eq!(all["format"]["encoding"], "UTF-8");
    assert_eq!(all["text"], "Plant the #garden.\n\nWater it.\n");
    write(&folder, &ask("Plan spring", "Anew.", Some(How::Replace)), bin)?;
    assert!(kept.borrow()[0].contains("Water it."));
    assert_eq!(read(&folder, &Read { note: "Plan spring".into(), from: None })?["text"], "Anew.\n");
    assert!(resolve(&folder, "nothing").is_err());
    // A PDF never lands on a file, or somewhere vague.
    let to = |to: PathBuf| pdf(&folder, &ToPdf { note: "Plan spring".into(), to: Some(to) }).is_err();
    fs::write(folder.join("there.pdf"), "x")?;
    assert!(to(folder.join("there.pdf")) && to("loose.pdf".into()) && to(folder.join("x.txt")) && to(folder.join("no/x.pdf")));
    fs::remove_dir_all(folder)?;
    Ok(())
}
