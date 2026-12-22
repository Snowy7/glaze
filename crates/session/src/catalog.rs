//! Start menu shortcuts and small bits of user artwork. All disk and COM work is off-thread.
use crate::app::Message;
use crate::workspace::Target;
use anyhow::{Result, ensure};
use glaze_app::{
    Handle, Pool, files,
    glaze_ui::{Image, icons::Icon},
    picture,
};
use glaze_bars::jump_list::{self, Launch};
use glaze_desktop::desktop_view::Com;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use windows::{
    Win32::UI::{Shell::*, WindowsAndMessaging::*},
    core::{HSTRING, PCWSTR},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Return,
    Refresh,
    Switch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Window(Target),
    Group(Target, usize),
    File(String, PathBuf, bool),
    Action(Action),
    App(String, PathBuf, Option<&'static str>),
}
impl Item {
    pub fn title(&self) -> &str {
        match self {
            Self::Group(t, _) => &t.app,
            Self::File(name, ..) => name,
            Self::Action(Action::Return) => "Return to Windows",
            Self::Action(Action::Refresh) => "Refresh apps and windows",
            Self::Action(Action::Switch) => "Switch windows",
            Self::Window(window) => &window.title,
            Self::App(title, ..) => title,
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Group(..) => "Windows",
            Self::File(_, _, true) => "Folder",
            Self::File(..) => "File",
            Self::Action(_) => "Action",
            Self::Window(_) => "Window",
            Self::App(..) => "Application",
        }
    }
}

pub fn ranked(windows: &[Target], apps: &[Item], query: &str) -> Vec<Item> {
    let query = query.trim().to_lowercase();
    let mut prefix = vec![];
    let mut rest = vec![];
    for item in windows
        .iter()
        .cloned()
        .map(Item::Window)
        .chain(apps.iter().cloned())
    {
        let name = item.title().to_lowercase();
        if name.starts_with(&query) {
            prefix.push(item);
        } else if name.contains(&query)
            || matches!(&item,Item::Window(t) if t.app.to_lowercase().contains(&query))
        {
            rest.push(item);
        }
    }
    prefix.extend(rest);
    prefix
}

pub const TOOLS: [(&str, &str, Icon); 6] = [
    ("Files", "files", Icon::Folder),
    ("Capture", "capture", Icon::Camera),
    ("Photos", "photos", Icon::Images),
    ("Media", "media", Icon::Play),
    ("Task Manager", "tasks", Icon::Gauge),
    ("Settings", "studio", Icon::Settings),
];

pub fn tool(title: &str, id: &str) -> Result<Item> {
    let mut path = std::env::current_exe()?;
    path.set_file_name(format!("glaze-{id}.exe"));
    Ok(Item::App(
        title.into(),
        path,
        (id == "studio").then_some("--settings"),
    ))
}

pub fn programs() -> Vec<Item> {
    let _com = Com::init();
    let mut seen = HashSet::new();
    let mut apps = vec![];
    for root in [FOLDERID_Programs, FOLDERID_CommonPrograms]
        .iter()
        .filter_map(files::known)
    {
        let mut todo = vec![root.clone()];
        while let Some(dir) = todo.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if kind.is_dir() {
                    use std::os::windows::fs::MetadataExt;
                    if entry
                        .metadata()
                        .is_ok_and(|m| m.file_attributes() & 0x400 == 0)
                    {
                        todo.push(path);
                    }
                } else if kind.is_file()
                    && path
                        .extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("lnk"))
                {
                    let title = path.file_stem().unwrap_or_default().to_string_lossy();
                    if !title.to_lowercase().starts_with("uninstall")
                        && seen.insert(
                            path.strip_prefix(&root)
                                .unwrap_or(&path)
                                .to_string_lossy()
                                .to_lowercase(),
                        )
                    {
                        apps.push(Item::App(title.into_owned(), path, None));
                    }
                }
            }
        }
    }
    for (name, id, _) in TOOLS {
        if let Ok(app) = tool(name, id)
            && let Item::App(_, path, _) = &app
            && path.is_file()
        {
            apps.retain(|item| !item.title().eq_ignore_ascii_case(name));
            apps.push(app);
        }
    }
    apps.sort_by_cached_key(|item| item.title().to_lowercase());
    apps
}

pub fn open(path: &Path, args: Option<&'static str>) -> Result<()> {
    let _com = Com::init();
    let args = args.map(HSTRING::from);
    let parameters = args.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    // SAFETY: launch a discovered shortcut or a sibling app, never the query string.
    let result = unsafe {
        ShellExecuteW(
            None,
            None,
            &HSTRING::from(path),
            parameters,
            None,
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        result.0 as isize > 32,
        "Couldn’t open that app. Press F5 to refresh."
    );
    Ok(())
}

pub struct Art {
    jobs: Pool<PathBuf>,
    icons: RefCell<HashMap<PathBuf, Option<Arc<Image>>>>,
}
impl Art {
    pub fn new(handle: &Handle<Message>) -> Self {
        Self {
            jobs: Pool::new(handle, "session-icons", 2, |path: PathBuf, h| {
                let _com = Com::init();
                let image = jump_list::icon(&Launch::Item(path.to_string_lossy().into_owned()), 48)
                    .map(|i| {
                        Arc::new(Image {
                            width: i.width,
                            height: i.height,
                            pixels: i.pixels.clone(),
                        })
                    });
                h.send(Message::Icon(path, image));
            }),
            icons: RefCell::default(),
        }
    }
    pub fn get(&self, path: &Path) -> Option<Arc<Image>> {
        let mut icons = self.icons.borrow_mut();
        if let Some(image) = icons.get(path) {
            return image.clone();
        }
        if icons.len() >= 160 {
            icons.clear();
        }
        icons.insert(path.into(), None);
        self.jobs.push(path.into());
        for stale in self.jobs.keep(48) {
            icons.remove(&stale);
        }
        None
    }
    pub fn put(&self, path: PathBuf, image: Option<Arc<Image>>) {
        if let Some(slot) = self.icons.borrow_mut().get_mut(&path) {
            *slot = image;
        }
    }
}

fn glaze_picture() -> Option<Image> {
    let config = glaze_config::Config::load().ok()?;
    if !config.wallpaper_enabled {
        return None;
    }
    let theme =
        glaze_theme::LoadedTheme::load(glaze_theme::locate(Some(&config.theme)).ok()?).ok()?;
    if let glaze_theme::Wallpaper::Image(image) = theme.theme.wallpaper
        && let Ok(p) = picture::open(&theme.dir.join(image.source))
    {
        return Some(p.image);
    }
    ["preview.jpg", "preview.png"]
        .iter()
        .find_map(|path| picture::open(&theme.dir.join(path)).ok().map(|p| p.image))
}

fn windows_picture() -> Option<Image> {
    let mut path = [0u16; 32768];
    // SAFETY: Windows writes up to path.len() wide characters.
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            path.len() as u32,
            Some(path.as_mut_ptr().cast()),
            Default::default(),
        )
    }
    .ok()?;
    let end = path.iter().position(|u| *u == 0)?;
    picture::open(Path::new(&String::from_utf16_lossy(&path[..end])))
        .ok()
        .map(|p| p.image)
}

pub fn wallpaper(fixture: bool) -> Option<Arc<Image>> {
    let image = if fixture {
        picture::open(Path::new("themes/rain-city/preview.jpg"))
            .ok()?
            .image
    } else {
        glaze_picture().or_else(windows_picture)?
    };
    Some(Arc::new(picture::fitted(image, 1920, 1080)))
}

pub fn files_matching(query: &str) -> Option<Vec<Item>> {
    let response = glaze_index::pipe::request(
        &glaze_index::Request::Search {
            query: query.to_owned(),
            limit: 30,
        },
        250,
    )
    .ok()?;
    if response.error.is_some() {
        return None;
    }
    Some(
        response
            .hits
            .into_iter()
            .filter_map(|hit| {
                let path = PathBuf::from(hit.path);
                path.is_absolute()
                    .then_some(Item::File(hit.name, path, hit.directory))
            })
            .collect(),
    )
}

/// Preserve Z order, grouping only when windows would spill onto another page.
pub fn overview(windows: &[Target], capacity: usize, group: Option<&str>) -> Vec<Item> {
    if let Some(name) = group {
        return windows
            .iter()
            .filter(|w| w.app == name)
            .cloned()
            .map(Item::Window)
            .collect();
    }
    let mut count = HashMap::new();
    if windows.len() > capacity {
        for w in windows {
            *count.entry(&w.app).or_insert(0) += 1;
        }
    }
    let mut seen = HashSet::new();
    windows
        .iter()
        .filter_map(|w| {
            let n = count.get(&w.app).copied().unwrap_or(1);
            if n == 1 {
                Some(Item::Window(w.clone()))
            } else if seen.insert(&w.app) {
                Some(Item::Group(w.clone(), n))
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_opens_the_settings_page_in_the_sibling_studio() -> Result<()> {
        let (label, id, _) = TOOLS.into_iter().find(|t| t.0 == "Settings").unwrap();
        let path = std::env::current_exe()?.with_file_name("glaze-studio.exe");
        assert_eq!(
            tool(label, id)?,
            Item::App(label.into(), path, Some("--settings"))
        );
        Ok(())
    }
    #[test]
    fn search_ranks_prefixes_then_substrings_and_keeps_windows_first() {
        let windows = [
            Target {
                app: "Editor".into(),
                title: "Paper notes".into(),
                hwnd: 1,
                pid: 2,
            },
            Target {
                app: "Editor".into(),
                title: "Notes".into(),
                hwnd: 3,
                pid: 4,
            },
        ];
        let apps = [Item::App("Notepad".into(), PathBuf::new(), None)];
        let result = ranked(&windows, &apps, " NoT ");
        assert_eq!(
            result.iter().map(Item::title).collect::<Vec<_>>(),
            ["Notes", "Notepad", "Paper notes"]
        );
        assert!(ranked(&windows, &apps, "absent").is_empty());
        assert_eq!(ranked(&windows, &apps, "editor").len(), 2);
        assert!(matches!(
            overview(&windows, 1, None).as_slice(),
            [Item::Group(_, 2)]
        ));
        assert_eq!(
            overview(&windows, 1, Some("Editor")),
            overview(&windows, 2, None)
        );
    }
}
