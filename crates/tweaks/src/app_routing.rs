//! Offers Glaze's apps to Windows for what they open: their file types, for "Open with" and the
//! default apps, and the keyboard's calculator key. Per user, and journaled before HKCU is touched,
//! one journal for each app: turning one off puts back what was there, unless it changed since.
//!
//! Windows lets only the person make an app the default for a type (`ms-settings:defaultapps`), so
//! this makes ours a choice there.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use glaze_config::programs::Program;

use crate::folder_routing::announce;
use crate::palette::local_dir;
use crate::registry::Registry;
use crate::undo::{Store, Undo, Value, Write};

/// A file type, and the key that lists who else can open it.
type Type = (&'static str, &'static str);

macro_rules! types {
    ($($extension:literal)*) => {
        &[$((concat!(".", $extension), concat!(r"Software\Classes\.", $extension, r"\OpenWithProgids"))),*]
    };
}

/// What Windows is told about an app that opens files.
struct Opener {
    /// The class of its files.
    class: &'static str,
    class_key: &'static str,
    icon_key: &'static str,
    command_key: &'static str,
    /// Its name in Windows' default apps, which also names its capabilities.
    name: &'static str,
    capabilities: &'static str,
    associations: &'static str,
    about: &'static str,
    /// What its files are called.
    kind: &'static str,
    types: &'static [Type],
}

macro_rules! opener {
    ($app:literal, $kind:literal, $about:literal, $types:expr) => {
        Opener {
            class: concat!("Glaze.", $app),
            class_key: concat!(r"Software\Classes\Glaze.", $app),
            icon_key: concat!(r"Software\Classes\Glaze.", $app, r"\DefaultIcon"),
            command_key: concat!(r"Software\Classes\Glaze.", $app, r"\shell\open\command"),
            name: concat!("Glaze ", $app),
            capabilities: concat!(r"Software\Glaze\Apps\", $app, r"\Capabilities"),
            associations: concat!(r"Software\Glaze\Apps\", $app, r"\Capabilities\FileAssociations"),
            about: $about,
            kind: $kind,
            types: $types,
        }
    };
}

const NOTES: Opener = opener!("Notes", "Document", "Notes, text, PDFs, documents and books", types!(
    "txt" "log" "md" "markdown" "ini" "cfg" "conf" "json" "xml" "yaml" "yml" "toml" "srt" "reg" "ps1" "bat" "cmd"
    "pdf" "epub" "rtf" "docx" "pptx" "xlsx" "odt" "csv" "tsv"
));
const PHOTOS: Opener = opener!("Photos", "Picture", "Pictures, with editing", types!(
    "jpg" "jpeg" "jfif" "png" "webp" "gif" "heic" "heif" "avif" "bmp" "tif" "tiff" "ico"
));
const MEDIA: Opener = opener!("Media", "Media", "Music and video", types!(
    "mp3" "m4a" "flac" "wav" "ogg" "opus" "aac" "wma" "aiff" "aif" "mp4" "mkv" "mov" "webm" "avi" "m4v" "wmv"
));

/// The key Windows runs for the keyboard's calculator button (`APPCOMMAND_LAUNCH_APP2`).
const CALCULATOR_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AppKey\18";

/// The apps that can be offered.
pub const APPS: [Program; 5] = [Program::Notes, Program::Photos, Program::Media, Program::Calculator, Program::Clock];

/// The name Windows' default apps know `app` by.
pub fn registered_name(app: Program) -> Option<&'static str> {
    opener(app).map(|opener| opener.name)
}

fn opener(app: Program) -> Option<Opener> {
    match app {
        Program::Clock => Some(Opener {
            associations: r"Software\Glaze\Apps\Clock\Capabilities\URLAssociations",
            ..opener!("Clock", "Clock link", "Alarms, timers and world clocks", &[])
        }),
        Program::Notes => Some(NOTES),
        Program::Photos => Some(PHOTOS),
        Program::Media => Some(MEDIA),
        _ => None,
    }
}

fn writes(app: Program, executable: &Path) -> Result<Vec<Write>> {
    let path = executable.to_str().context("The app's path is not Unicode")?;
    ensure!(!path.contains(['"', '\0']), "invalid executable path");
    let text = |key, name, value: String| Write { key, name, value: Value::String(value) };
    if app == Program::Calculator {
        return Ok(vec![text(CALCULATOR_KEY, "ShellExecute", path.to_owned())]);
    }
    let clock = app == Program::Clock;
    let Some(app) = opener(app) else { bail!("{app:?} has no files of its own") };
    let mut writes = vec![
        text(app.class_key, "", app.kind.into()),
        text(app.icon_key, "", format!("\"{path}\",0")),
        text(app.command_key, "", format!("\"{path}\" \"%1\"")),
        text(app.capabilities, "ApplicationName", app.name.into()),
        text(app.capabilities, "ApplicationDescription", app.about.into()),
        text(app.capabilities, "ApplicationIcon", format!("\"{path}\",0")),
        text(r"Software\RegisteredApplications", app.name, app.capabilities.into()),
    ];
    if clock {
        writes.push(text(app.class_key, "URL Protocol", String::new()));
        writes.push(text(app.associations, "ms-clock", app.class.to_owned()));
    }
    for &(extension, openers) in app.types {
        writes.push(text(app.associations, extension, app.class.into()));
        writes.push(text(openers, app.class, String::new()));
    }
    Ok(writes)
}

/// Offers `app`, installed at `executable`, or takes the offer back (which works without it).
/// Whether anything changed.
pub fn set(app: Program, offered: bool, executable: &Path) -> Result<bool> {
    let journal = local_dir()?.join(format!("undo-{}.json", app.exe().trim_end_matches(".exe")));
    let changed = apply(Registry, journal, app, offered, executable)?;
    if changed {
        announce();
    }
    Ok(changed)
}

fn apply<S: Store>(store: S, journal: PathBuf, app: Program, offered: bool, executable: &Path) -> Result<bool> {
    let mut undo = Undo::new(store, journal, Duration::ZERO);
    if !offered {
        return undo.restore_if_unchanged();
    }
    ensure!(executable.is_file(), "{} is not installed", executable.display());
    undo.apply(&writes(app, executable)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::tests::{Memory, Scratch};

    #[test]
    fn an_offer_is_taken_back_whole_and_leaves_other_apps_alone() {
        let scratch = Scratch::new("app-routing");
        std::fs::create_dir_all(&scratch.0).unwrap();
        let exe = scratch.0.join("glaze-notes.exe");
        std::fs::write(&exe, []).unwrap();
        let mut registry = Memory::default();
        let openers = r"Software\Classes\.txt\OpenWithProgids";
        registry.write(openers, "other.editor", &Value::String(String::new())).unwrap();
        let set = |app, on| {
            let journal = scratch.0.join(format!("undo-{app:?}.json"));
            apply(registry.clone(), journal, app, on, &exe).unwrap()
        };
        assert!(!set(Program::Notes, false), "nothing was offered yet");
        assert!(set(Program::Notes, true) && !set(Program::Notes, true));
        assert!(set(Program::Calculator, true));
        assert_eq!(registry.read(openers, "Glaze.Notes").unwrap(), Some(Value::String(String::new())));
        assert_eq!(
            registry.read(r"Software\RegisteredApplications", "Glaze Notes").unwrap(),
            Some(Value::String(r"Software\Glaze\Apps\Notes\Capabilities".into()))
        );
        assert!(set(Program::Notes, false));
        assert_eq!(registry.read(openers, "Glaze.Notes").unwrap(), None);
        assert_eq!(registry.read(openers, "other.editor").unwrap(), Some(Value::String(String::new())));
        assert!(!registry.has_key(r"Software\Classes\Glaze.Notes\shell\open\command"));
        assert!(registry.read(CALCULATOR_KEY, "ShellExecute").unwrap().is_some(), "each app has its own journal");
    }

    #[test]
    fn a_missing_app_is_never_offered() {
        let scratch = Scratch::new("app-routing-missing");
        let journal = scratch.journal();
        assert!(apply(Memory::default(), journal.clone(), Program::Photos, true, Path::new("missing.exe")).is_err());
        assert!(!journal.exists());
    }
}
