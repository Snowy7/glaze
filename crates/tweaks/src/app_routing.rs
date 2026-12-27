//! Offers Glaze's apps to Windows for what they open: their file types, for "Open with" and the
//! default apps, and the keyboard's calculator key. Per user, and journaled before HKCU is touched,
//! one journal for each app: turning one off puts back what was there, unless it changed since.
//!
//! Windows gives a type nobody has claimed to an app that offers itself, and lets only the person
//! change one that has an app (`ms-settings:defaultapps`). Offering ours for a type another
//! program opens without having been chosen makes Windows ask which of the two to use, so those
//! are left out. What is opened from Glaze itself goes by [`ours`], whatever Windows' default is.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use glaze_config::programs::Program;
use windows::Win32::UI::Shell::{
    ASSOCF_NONE, ASSOCSTR, ASSOCSTR_APPID, ASSOCSTR_EXECUTABLE, ASSOCSTR_PROGID, AssocQueryStringW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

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
    /// The file types it is offered for.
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

// Never what a double click runs (`.bat`, `.cmd`, `.reg`): offering an app for one stops it.
const NOTES: Opener = opener!("Notes", "Document", "Notes, text, PDFs, documents and books", types!(
    "txt" "log" "md" "markdown" "ini" "cfg" "conf" "json" "xml" "yaml" "yml" "toml" "srt" "ps1"
    "pdf" "epub" "rtf" "docx" "pptx" "xlsx" "odt" "csv" "tsv"
));
const PHOTOS: Opener = opener!("Photos", "Picture", "Pictures, with editing", types!(
    "jpg" "jpeg" "jfif" "png" "webp" "gif" "heic" "heif" "avif" "bmp" "tif" "tiff" "ico"
));
const MEDIA: Opener = opener!("Media", "Media", "Music and video", types!(
    "mp3" "m4a" "flac" "wav" "ogg" "opus" "aac" "wma" "aiff" "aif" "mp4" "mkv" "mov" "webm" "avi" "m4v" "wmv"
));

const CLOCK: Opener = opener!("Clock", "Calendar", "Alarms, timers, world clocks and calendar files", types!("ics"));
/// The links Clock opens.
const CLOCK_LINKS: &str = r"Software\Glaze\Apps\Clock\Capabilities\URLAssociations";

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
        Program::Clock => Some(CLOCK),
        Program::Notes => Some(NOTES),
        Program::Photos => Some(PHOTOS),
        Program::Media => Some(MEDIA),
        _ => None,
    }
}

/// The app of Glaze's that opens the file at `path` in place of Windows' own: one the person put
/// in Windows' place, for a type no other program opens.
pub fn ours(path: &str) -> Option<Program> {
    let path = Path::new(path);
    let extension = format!(".{}", path.extension()?.to_str()?.to_ascii_lowercase());
    if !path.is_absolute() {
        return None;
    }
    let app = APPS.into_iter().find(|&app| {
        opener(app).is_some_and(|opener| opener.types.iter().any(|&(kind, _)| kind == extension))
    })?;
    let on = glaze_config::Config::load().is_ok_and(|config| config.replace.offers(app));
    (on && !others(&extension)).then_some(app)
}

/// Whether offering an app for `extension` leaves it with the program that opens it now.
fn free(extension: &str) -> bool {
    !others(extension) || chosen(extension)
}

/// Whether the person chose what opens `extension`.
fn chosen(extension: &str) -> bool {
    let kept = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{extension}");
    [r"UserChoiceLatest\ProgId", "UserChoice"].iter().any(|key| {
        matches!(Registry.read(&format!(r"{kept}\{key}"), "ProgId"), Ok(Some(Value::String(class))) if !class.is_empty())
    })
}

/// Whether a program that is neither Windows' own nor ours opens `extension`.
fn others(extension: &str) -> bool {
    let Some(class) = association(ASSOCSTR_PROGID, extension) else { return false };
    // Windows says "Unknown" when it would ask; its browser stands in where it has no viewer.
    if class == "Unknown" || class.starts_with("Glaze.") || class.starts_with("MSEdge") {
        return false;
    }
    if class.starts_with("AppX") {
        return !association(ASSOCSTR_APPID, extension).is_some_and(|app| app.contains("_8wekyb3d8bbwe!"));
    }
    !association(ASSOCSTR_EXECUTABLE, extension).is_some_and(|program| comes_with_windows(&program))
}

fn comes_with_windows(program: &str) -> bool {
    let program = program.to_ascii_lowercase();
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_ascii_lowercase();
    !windows.is_empty() && program.starts_with(&format!(r"{windows}\"))
        || [r"\windows media player\", r"\windows nt\", r"\windows photo viewer\"].iter().any(|own| program.contains(own))
}

/// Before taking away Windows Notepad, require an actual text editor executable.
/// A shell placeholder or the inbox Notepad launcher does not count.
pub fn text_editor() -> Option<PathBuf> {
    let path = PathBuf::from(association(ASSOCSTR_EXECUTABLE, ".txt")?);
    let class = association(ASSOCSTR_PROGID, ".txt")?;
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    if !path.is_absolute() || !path.is_file() || class == "Unknown" || class.starts_with("AppX")
        || matches!(name.as_str(), "notepad.exe" | "openwith.exe" | "applicationframehost.exe"
            | "rundll32.exe" | "explorer.exe" | "launchwinapp.exe")
    {
        return None;
    }
    Some(path)
}

fn association(what: ASSOCSTR, extension: &str) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = text.len() as u32;
    // SAFETY: the buffer holds `size` characters and outlives the call, like the extension.
    unsafe {
        AssocQueryStringW(ASSOCF_NONE, what, &HSTRING::from(extension), PCWSTR::null(), Some(PWSTR(text.as_mut_ptr())), &mut size)
    }
    .ok()
    .ok()?;
    let end = text.iter().position(|&c| c == 0)?;
    String::from_utf16(&text[..end]).ok().filter(|text| !text.is_empty())
}

fn writes(app: Program, executable: &Path, free: impl Fn(&str) -> bool) -> Result<Vec<Write>> {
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
        writes.push(text(CLOCK_LINKS, "ms-clock", app.class.to_owned()));
        // A page's button to follow a calendar.
        for scheme in ["webcal", "webcals"].into_iter().filter(|scheme| free(scheme)) {
            writes.push(text(CLOCK_LINKS, scheme, app.class.to_owned()));
        }
    }
    for &(extension, openers) in app.types.iter().filter(|(extension, _)| free(extension)) {
        writes.push(text(app.associations, extension, app.class.into()));
        writes.push(text(openers, app.class, String::new()));
    }
    Ok(writes)
}

/// Offers `app`, installed at `executable`, or takes the offer back (which works without it).
/// Whether anything changed.
pub fn set(app: Program, offered: bool, executable: &Path) -> Result<bool> {
    let journal = local_dir()?.join(format!("undo-{}.json", app.exe().trim_end_matches(".exe")));
    let changed = apply(Registry, journal, app, offered, executable, free)?;
    if changed {
        announce();
    }
    Ok(changed)
}

fn apply<S: Store>(
    store: S,
    journal: PathBuf,
    app: Program,
    offered: bool,
    executable: &Path,
    free: impl Fn(&str) -> bool,
) -> Result<bool> {
    let mut undo = Undo::new(store, journal, Duration::ZERO);
    if !offered {
        return undo.restore_if_unchanged();
    }
    ensure!(executable.is_file(), "{} is not installed", executable.display());
    // Types that are no longer offered go back to what they were.
    undo.transition(&writes(app, executable, free)?, || ())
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
            apply(registry.clone(), journal, app, on, &exe, |_| true).unwrap()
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
    fn a_type_another_program_opens_is_not_offered_and_is_given_back() {
        let scratch = Scratch::new("app-routing-others");
        std::fs::create_dir_all(&scratch.0).unwrap();
        let exe = scratch.0.join("glaze-notes.exe");
        std::fs::write(&exe, []).unwrap();
        let registry = Memory::default();
        let offered = |extension| registry.read(&format!(r"Software\Classes\{extension}\OpenWithProgids"), "Glaze.Notes").unwrap().is_some();
        let set = |free: fn(&str) -> bool| apply(registry.clone(), scratch.journal(), Program::Notes, true, &exe, free).unwrap();
        assert!(set(|_| true) && offered(".md") && offered(".txt"));
        assert!(set(|extension| extension != ".md"));
        assert!(!offered(".md") && offered(".txt"));
        assert!(!set(|extension| extension != ".md"));
    }

    #[test]
    fn windows_programs_are_told_from_the_persons_own() {
        let windows = std::env::var("SystemRoot").unwrap();
        assert!(comes_with_windows(&format!(r"{windows}\System32\NOTEPAD.EXE")));
        assert!(comes_with_windows(r"C:\Program Files (x86)\Windows Media Player\wmplayer.exe"));
        assert!(!comes_with_windows(r"C:\Program Files\Microsoft Office\root\Office16\EXCEL.EXE"));
        assert!(!others(".glaze-nobody") && !chosen(".glaze-nobody"));
        for address in ["https://example.com/a.pdf", "a.txt", r"C:\a", r"C:\run.bat", r"C:\import.reg"] {
            assert_eq!(ours(address), None, "{address}");
        }
    }

    #[test]
    fn a_missing_app_is_never_offered() {
        let scratch = Scratch::new("app-routing-missing");
        let journal = scratch.journal();
        assert!(apply(Memory::default(), journal.clone(), Program::Photos, true, Path::new("missing.exe"), |_| true).is_err());
        assert!(!journal.exists());
    }
}
