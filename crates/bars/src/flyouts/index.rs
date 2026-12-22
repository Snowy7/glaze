//! The launcher's app index: every app the Start menu lists, from `shell:AppsFolder` (packaged
//! apps by AUMID, and the Start Menu folders' shortcuts, user and common), with names, icons and
//! search keywords (a shortcut's target exe: "code" finds Visual Studio Code). Built on the `apps`
//! lane at low priority, cached in `%LOCALAPPDATA%\glaze\apps.json`, rebuilt when the Start Menu
//! folders change. Also what the launcher remembers (`launcher.json`: what was run, how often and
//! when) and the recent files (`%APPDATA%\Microsoft\Windows\Recent`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT,
    SHGetKnownFolderItem, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};

/// One app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    /// Its AppsFolder parsing name: an AUMID, or a known-folder path for a desktop app.
    pub id: String,
    pub name: String,
    /// What launches it: `shell:AppsFolder\<id>`.
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// More words a search matches (a shortcut's target exe).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// A packaged (Store) app.
    #[serde(default)]
    pub packaged: bool,
}

const CACHE_VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
struct Cache {
    version: u32,
    apps: Vec<App>,
}

/// The cached index, if it's there and of this version.
pub fn parse_cache(json: &str) -> Option<Vec<App>> {
    let cache: Cache = serde_json::from_str(json).ok()?;
    (cache.version == CACHE_VERSION).then_some(cache.apps)
}

pub fn cache_json(apps: &[App]) -> String {
    #[derive(Serialize)]
    struct Out<'a> {
        version: u32,
        apps: &'a [App],
    }
    serde_json::to_string(&Out {
        version: CACHE_VERSION,
        apps,
    })
    .unwrap_or_default()
}

/// Whether an AppsFolder entry is an app the launcher should list: not an uninstaller, a readme
/// or a web link (the Start Menu folders hold those too).
pub fn keep(id: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    let id = id.to_lowercase();
    let docs = [
        ".txt", ".chm", ".pdf", ".htm", ".html", ".rtf", ".md", ".url", ".ini",
    ];
    !name.is_empty()
        && !name.starts_with("uninstall")
        && !name.contains("uninstaller")
        && !id.starts_with("http:")
        && !id.starts_with("https:")
        && !docs.iter().any(|ext| id.ends_with(ext))
}

/// A Start Menu shortcut: its name (the file name) and its target exe's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub name: String,
    pub target: String,
}

/// Builds the index from the AppsFolder entries (`(id, name)`), adding each shortcut's target exe
/// as a keyword to the app of the same name. Sorted by name; one entry per id.
pub fn build(entries: Vec<(String, String)>, links: &[Link]) -> Vec<App> {
    let targets: HashMap<String, &str> = links
        .iter()
        .map(|l| (l.name.to_lowercase(), l.target.as_str()))
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut apps: Vec<App> = entries
        .into_iter()
        .filter(|(id, name)| keep(id, name) && seen.insert(id.to_lowercase()))
        .map(|(id, name)| {
            let mut keywords = Vec::new();
            if let Some(target) = targets.get(&name.to_lowercase())
                && !target.is_empty()
                && !name.to_lowercase().contains(&target.to_lowercase())
            {
                keywords.push((*target).to_owned());
            }
            App {
                path: format!(r"shell:AppsFolder\{id}"),
                packaged: id.contains('!'),
                keywords,
                icon: None,
                name,
                id,
            }
        })
        .collect();
    apps.sort_by_cached_key(|a| a.name.to_lowercase());
    apps
}

// --- What the launcher remembers ---------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recent {
    pub id: String,
    pub path: String,
    pub count: u32,
    /// Milliseconds since the epoch.
    pub last: u64,
}

/// A result chosen for what was typed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Learned {
    pub query: String,
    pub id: String,
    pub count: u32,
    /// Milliseconds since the epoch.
    pub last: u64,
}

/// A short name the person gave a result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alias {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub recent: Vec<Recent>,
    pub learned: Vec<Learned>,
    pub aliases: Vec<Alias>,
    /// Results that are never listed.
    pub hidden: Vec<String>,
}

/// How many runs, and how many choices for a text, are remembered.
const HISTORY: usize = 120;
const LEARNED: usize = 400;

impl History {
    /// Remembers a run: counted, moved to the front; the oldest fall off.
    pub fn record(&mut self, id: &str, path: &str, now: u64) {
        let count = match self.recent.iter().position(|r| r.id == id) {
            Some(at) => self.recent.remove(at).count,
            None => 0,
        };
        self.recent.insert(
            0,
            Recent {
                id: id.to_owned(),
                path: path.to_owned(),
                count: count.saturating_add(1),
                last: now,
            },
        );
        self.recent.truncate(HISTORY);
    }

    /// Remembers that `id` was chosen for `query`; the least recent choices fall off.
    pub fn learn(&mut self, query: &str, id: &str, now: u64) {
        let count = match self.learned.iter().position(|l| l.query == query && l.id == id) {
            Some(at) => self.learned.remove(at).count,
            None => 0,
        };
        self.learned.insert(0, Learned { query: query.into(), id: id.into(), count: count.saturating_add(1), last: now });
        self.learned.truncate(LEARNED);
    }

    /// Gives `id` the short name `name`, which belongs to one result only. An empty one takes
    /// it away.
    pub fn name(&mut self, id: &str, name: &str) {
        self.aliases.retain(|a| a.id != id && a.name != name);
        if !name.is_empty() {
            self.aliases.push(Alias { id: id.into(), name: name.into() });
        }
    }

    /// Forgets that `id` was ever chosen.
    pub fn forget(&mut self, id: &str) {
        self.recent.retain(|r| r.id != id);
        self.learned.retain(|l| l.id != id);
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        let text = serde_json::to_string_pretty(self).unwrap_or_default() + "\n";
        if let Err(e) = crate::files::write_atomic(path, text.as_bytes()) {
            log::warn!("launcher: not saving the history: {e:#}");
        }
    }
}

/// The signed-in user's display name ("Ada Lovelace"), else their account name.
pub fn user_name() -> String {
    use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
    let mut buffer = [0u16; 256];
    let mut len = buffer.len() as u32;
    // SAFETY: the buffer and its length outlive the call.
    let ok = unsafe {
        GetUserNameExW(
            NameDisplay,
            Some(windows::core::PWSTR(buffer.as_mut_ptr())),
            &mut len,
        )
    };
    let name = ok
        .then(|| String::from_utf16_lossy(&buffer[..len as usize]))
        .filter(|n| !n.trim().is_empty());
    name.or_else(|| std::env::var("USERNAME").ok())
        .unwrap_or_else(|| "User".into())
}

pub fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

// --- Building it (on the apps lane) -------------------------------------------------------------

/// The apps lane's state: COM, WIC for icons, and where icons go.
pub struct Builder {
    wic: Option<IWICImagingFactory>,
    icons: PathBuf,
}

impl Builder {
    /// Runs on the lane: COM (shell items want an STA) at background priority.
    pub fn new(icons: PathBuf) -> Self {
        // SAFETY: COM for this thread, kept for its life; lowering our own thread's priority.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
        // SAFETY: plain COM creation.
        let wic = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .inspect_err(|e| log::warn!("launcher: no icons (WIC): {e}"))
            .ok();
        let _ = std::fs::create_dir_all(&icons);
        Self { wic, icons }
    }

    /// Enumerates the apps, names them and draws their icons (cached on disk by path).
    pub fn build(&self) -> Vec<App> {
        let started = std::time::Instant::now();
        let mut items = HashMap::new();
        let entries: Vec<(String, String)> = apps_folder()
            .into_iter()
            .map(|(id, name, item)| {
                items.insert(id.clone(), item);
                (id, name)
            })
            .collect();
        let (links, shortcuts) = start_menu_links();
        let mut apps = build(entries, &links);
        if let Some(wic) = &self.wic {
            for app in &mut apps {
                let source = shortcut_for(&shortcuts, &app.id, &app.name);
                let key = match source {
                    Some(shortcut) => format!(
                        "{}:{}:{}",
                        app.id,
                        crate::icons::file_cache_name(&shortcut.path),
                        crate::icons::file_cache_name(&shortcut.target)
                    ),
                    None => app.path.to_lowercase(),
                };
                // Windows can provide custom artwork on a shortcut, even when
                // several launch targets share one executable.
                let read = |item: &IShellItem| crate::icons::icon(item, &key, wic, &self.icons);
                app.icon = source
                    .filter(|_| !app.packaged)
                    .and_then(|s| crate::icons::shell_item(&s.path))
                    .as_ref()
                    .and_then(read)
                    .or_else(|| items.get(&app.id).and_then(read))
                    .or_else(|| {
                        source
                            .and_then(|s| crate::icons::shell_item(&s.target))
                            .as_ref()
                            .and_then(read)
                    });
            }
        }
        log::info!(
            "launcher: {} apps indexed in {:?}",
            apps.len(),
            started.elapsed()
        );
        apps
    }

    /// The recent documents, newest first, with icons: the shortcuts in `Recent` whose target
    /// is a document that still exists ([`recent_document`]). Protocol activations
    /// (`ms-screenclip:…`), folders, programs and system files are left out; each file shows
    /// once, by its own name, with its own icon.
    pub fn recent_files(&self, limit: usize) -> Vec<RecentFile> {
        let Some(dir) =
            std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Recent"))
        else {
            return Vec::new();
        };
        let mut links: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
            })
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        links.sort_by_key(|f| std::cmp::Reverse(f.0));
        let noise = [std::env::var_os("WINDIR"), std::env::var_os("TEMP")]
            .into_iter()
            .flatten()
            .map(|d| d.to_string_lossy().to_lowercase())
            .collect::<Vec<_>>();
        let mut seen = std::collections::HashSet::new();
        links
            .into_iter()
            .filter_map(|(modified, link)| {
                let target = link_target(&link)?;
                let lower = target.to_string_lossy().to_lowercase();
                let keep = recent_document(&target)
                    && !noise.iter().any(|dir| lower.starts_with(dir.as_str()))
                    && seen.insert(lower.clone());
                keep.then_some((modified, link, target, lower))
            })
            .take(limit)
            .map(|(modified, link, target, lower)| {
                let shown = target.display().to_string();
                let icon = self.wic.as_ref().and_then(|wic| {
                    let item = crate::icons::shell_item(&shown)?;
                    crate::icons::icon(&item, &lower, wic, &self.icons)
                });
                RecentFile {
                    name: target
                        .file_name()
                        .map_or_else(|| shown.clone(), |n| n.to_string_lossy().into_owned()),
                    at: modified
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as u64),
                    icon,
                    path: link.display().to_string(),
                }
            })
            .collect()
    }
}

/// Whether a recent shortcut's target is a document worth recommending: an existing file
/// with an extension that isn't a program, a shortcut or a system/temporary file.
pub fn recent_document(target: &Path) -> bool {
    const NOT_DOCUMENTS: &[&str] = &[
        "exe", "com", "bat", "cmd", "msi", "msix", "appx", "dll", "sys", "lnk", "url", "tmp",
        "temp", "log", "etl", "ini", "dat", "bin", "cab", "cat", "inf", "reg", "db", "lock",
    ];
    let Some(ext) = target.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    !NOT_DOCUMENTS.iter().any(|n| ext.eq_ignore_ascii_case(n))
        && target.is_absolute()
        && std::fs::metadata(target).is_ok_and(|m| m.is_file())
}

/// A shortcut's file target, as written (case kept); `None` for a protocol or a virtual item
/// (an `ms-screenclip:` activation has no file path).
fn link_target(link: &Path) -> Option<PathBuf> {
    use windows::Win32::System::Com::{IPersistFile, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};
    // SAFETY: COM calls on an object we create; the buffer outlives the call.
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        shell
            .cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(link.as_os_str()), STGM_READ)
            .ok()?;
        let mut buffer = [0u16; 1024];
        shell.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let target = String::from_utf16_lossy(&buffer[..len]);
        (!target.is_empty()).then(|| PathBuf::from(target))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecentFile {
    pub name: String,
    /// The shortcut in Recent, which opens the file.
    pub path: String,
    /// Last used, ms since the epoch.
    pub at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

fn display(item: &IShellItem, how: windows::Win32::UI::Shell::SIGDN) -> Option<String> {
    // SAFETY: COM call; the returned string is ours to free.
    unsafe {
        let name = item.GetDisplayName(how).ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        text.filter(|t| !t.is_empty())
    }
}

/// Every entry of `shell:AppsFolder`: its parsing name, display name and item.
pub fn apps_folder() -> Vec<(String, String, IShellItem)> {
    let mut out = Vec::new();
    // SAFETY: COM calls on objects we own; `next` gets one item at a time.
    unsafe {
        let Ok(folder) =
            SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
        else {
            log::warn!("launcher: no AppsFolder");
            return out;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
            return out;
        };
        loop {
            let mut next = [None];
            let mut fetched = 0u32;
            if items.Next(&mut next, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = next[0].take() else { break };
            if let (Some(id), Some(name)) = (
                display(&item, SIGDN_PARENTRELATIVEPARSING),
                display(&item, SIGDN_NORMALDISPLAY),
            ) {
                out.push((id, name, item));
            }
        }
    }
    out
}

/// The Start Menu folders (user and common) the index follows.
pub fn start_menu_dirs() -> Vec<PathBuf> {
    crate::icons::start_menu_dirs()
}

struct Shortcut {
    name: String,
    id: Option<String>,
    path: String,
    target: String,
}

fn shortcut_for<'a>(links: &'a [Shortcut], id: &str, name: &str) -> Option<&'a Shortcut> {
    let mut exact = links
        .iter()
        .filter(|l| l.id.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(id)));
    if let Some(first) = exact.next() {
        if exact.next().is_none() {
            return Some(first);
        }
        return None;
    }
    let mut by_name = links
        .iter()
        .filter(|l| l.id.is_none() && l.name.eq_ignore_ascii_case(name));
    by_name.next().filter(|_| by_name.next().is_none())
}

fn start_menu_links() -> (Vec<Link>, Vec<Shortcut>) {
    let mut links = Vec::new();
    let mut shortcuts = Vec::new();
    let mut dirs = start_menu_dirs();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                use std::os::windows::fs::MetadataExt;
                if path
                    .symlink_metadata()
                    .is_ok_and(|m| m.file_attributes() & 0x400 == 0)
                {
                    dirs.push(path);
                }
            } else if path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
            {
                let text = path.display().to_string();
                let (target, id) = crate::icons::resolve_link(&text);
                if let Some(target) = target.filter(|t| t.ends_with(".exe")) {
                    let name = crate::apps::file_stem(&text);
                    shortcuts.push(Shortcut {
                        name: name.clone(),
                        id,
                        path: text,
                        target: target.clone(),
                    });
                    links.push(Link {
                        name,
                        target: crate::apps::file_stem(&target),
                    });
                }
            }
        }
    }
    (links, shortcuts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real index of this machine: `cargo nextest run -p glaze-bars --run-ignored only
    /// real_index`. Reads the shell only (icons go to a temporary folder).
    #[test]
    #[ignore = "reads this machine's Start menu"]
    fn real_index() {
        let dir = crate::files::local("icons-test").unwrap();
        let builder = Builder::new(dir.clone());
        let started = std::time::Instant::now();
        let apps = builder.build();
        let packaged = apps.iter().filter(|a| a.packaged).count();
        let with_icons = apps.iter().filter(|a| a.icon.is_some()).count();
        println!(
            "{} apps ({packaged} packaged, {with_icons} with icons) in {:?}",
            apps.len(),
            started.elapsed()
        );
        for app in apps.iter().take(400) {
            println!("  {} | {} | {:?}", app.name, app.id, app.keywords);
        }
        assert!(apps.len() > 10);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn entry(id: &str, name: &str) -> (String, String) {
        (id.into(), name.into())
    }

    #[test]
    fn art_is_never_guessed_across_profiles_or_ambiguous_shortcuts() {
        let shortcut = |id: Option<&str>| Shortcut {
            name: "Editor".into(),
            id: id.map(String::from),
            path: String::new(),
            target: String::new(),
        };
        let links = [shortcut(Some("Editor.work")), shortcut(Some("Editor.home"))];
        assert!(shortcut_for(&links, "editor.work", "Editor").is_some());
        assert!(shortcut_for(&links, "editor.unknown", "Editor").is_none());
        assert!(shortcut_for(&[shortcut(None), shortcut(None)], "Editor", "Editor").is_none());
    }

    #[test]
    fn the_index_keeps_apps_and_drops_the_rest() {
        let entries = vec![
            entry("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Terminal"),
            entry(
                r"{6D809377-6AF0-444B-8957-A3773F02200E}\Code\Code.exe",
                "Visual Studio Code",
            ),
            entry(
                r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\App\unins000.exe",
                "Uninstall App",
            ),
            entry(r"C:\Program Files\App\README.txt", "Read me"),
            entry("https://example.com/", "Example website"),
            entry(
                "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
                "Terminal (again)",
            ),
            entry("Microsoft.Windows.Explorer", "File Explorer"),
        ];
        let links = [
            Link {
                name: "Visual Studio Code".into(),
                target: "Code".into(),
            },
            Link {
                name: "Microsoft Edge".into(),
                target: "msedge".into(),
            },
        ];
        let mut entries = entries;
        entries.push(entry("MSEdge", "Microsoft Edge"));
        let apps = build(entries, &links);
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "File Explorer",
                "Microsoft Edge",
                "Terminal",
                "Visual Studio Code"
            ]
        );
        assert_eq!(apps[1].keywords, ["msedge"], "the exe's name is a keyword");
        assert_eq!(
            apps[3].keywords,
            Vec::<String>::new(),
            "\"code\" is in the name already"
        );
        assert!(apps[2].packaged && !apps[0].packaged);
        assert_eq!(
            apps[2].path,
            r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"
        );
    }

    #[test]
    fn the_cache_round_trips_and_refuses_other_versions() {
        let apps = build(vec![entry("A!App", "Alpha")], &[]);
        let json = cache_json(&apps);
        assert_eq!(parse_cache(&json), Some(apps));
        assert_eq!(parse_cache(r#"{ "version": 0, "apps": [] }"#), None);
        assert_eq!(parse_cache("not json"), None);
        assert_eq!(
            parse_cache(
                &serde_json::json!({
                    "version": CACHE_VERSION, "apps": [{"id":"x","name":"X","path":"p"}]
                })
                .to_string()
            )
            .map(|a| a.len()),
            Some(1),
            "optional fields may be missing"
        );
    }

    #[test]
    fn the_history_counts_and_keeps_the_newest_first() {
        let mut history = History::default();
        history.record("a", "pa", 1);
        history.record("b", "pb", 2);
        history.record("a", "pa", 3);
        let order: Vec<(&str, u32, u64)> = history
            .recent
            .iter()
            .map(|r| (r.id.as_str(), r.count, r.last))
            .collect();
        assert_eq!(order, [("a", 2, 3), ("b", 1, 2)]);
        for i in 0..=HISTORY {
            history.record(&format!("x{i}"), "p", 10 + i as u64);
        }
        assert_eq!(history.recent.len(), HISTORY);
        assert_eq!(history.recent[0].id, format!("x{HISTORY}"));
        for i in 0..=LEARNED {
            history.learn("x", &format!("x{i}"), i as u64);
        }
        history.learn("x", "x9", 9_000);
        assert_eq!((history.learned.len(), history.learned[0].id.as_str(), history.learned[0].count), (LEARNED, "x9", 2));
        history.forget("x9");
        assert!(history.learned.iter().all(|l| l.id != "x9") && history.recent.iter().all(|r| r.id != "x9"));
    }

    #[test]
    fn a_short_name_belongs_to_one_result() {
        let mut history = History::default();
        history.name("photoshop", "ps");
        history.name("powershell", "ps");
        assert_eq!(history.aliases, [Alias { id: "powershell".into(), name: "ps".into() }]);
        history.name("powershell", "");
        assert!(history.aliases.is_empty());
    }

    #[test]
    fn only_existing_documents_are_recommended() {
        let dir = std::env::temp_dir().join(format!("glaze-recent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["Budget.xlsx", "setup.exe", "LICENSE", "trace.etl"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let kept: Vec<_> = [
            "Budget.xlsx",
            "setup.exe",
            "LICENSE",
            "trace.etl",
            "gone.docx",
        ]
        .into_iter()
        .filter(|n| recent_document(&dir.join(n)))
        .collect();
        assert_eq!(kept, ["Budget.xlsx"]);
        assert!(!recent_document(&dir), "a folder isn't a document");
        assert!(!recent_document(Path::new("ms-screenclip:?source=HotKey")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
