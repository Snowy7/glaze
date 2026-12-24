//! What is installed, and taking it off again.
use crate::{
    app::App,
    reg::{self, Hive},
    ui,
};
use anyhow::{Context, Result, ensure};
use glaze_app::{
    files::size,
    glaze_ui::{Image, el, icons::Icon},
    kit::{SearchField, Segmented},
    picture,
};
use glaze_bars::{flyouts::index, system};
use glaze_config::programs::Program;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};
use windows::{
    Management::Deployment::{PackageManager, PackageTypes},
    Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED},
        System::Threading::{INFINITE, WaitForSingleObject},
        UI::{
            Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, PCWSTR},
};

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
/// As many as show before the person asks for all of them.
const FEW: usize = 40;

#[derive(Clone, Debug, PartialEq)]
enum Remove {
    /// The program's own uninstaller, and the registry key that goes with it.
    Command(String, Hive, String),
    /// A Store app, by its package's full name.
    Package(String),
    Windows,
    Protected,
}

#[derive(Clone)]
pub struct Installed {
    name: String,
    publisher: String,
    version: String,
    /// Bytes, when its installer said.
    size: u64,
    /// The day it was installed, as `20261223`.
    day: u32,
    /// A file with its icon, or its place in the shell's list of apps.
    icon: Option<String>,
    remove: Remove,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Order {
    #[default]
    Name,
    Size,
    Newest,
}
const ORDERS: [(Order, &str); 3] = [(Order::Name, "Name"), (Order::Size, "Size"), (Order::Newest, "Newest")];

#[derive(Default)]
pub struct Apps {
    list: Option<Vec<Installed>>,
    filter: String,
    order: Order,
    all: bool,
    icons: HashMap<String, Arc<Image>>,
    removing: Option<String>,
}

/// What Windows calls an app with this id. `None` for its own parts and what is gone.
pub fn shown_name(id: &str) -> Option<String> {
    static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        index::apps_folder().into_iter().map(|(id, name, _)| (id.to_lowercase(), name)).collect()
    });
    names.get(&id.to_lowercase()).cloned().or_else(|| {
        let path = Path::new(id);
        let program = path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("exe"));
        (program && path.is_absolute()).then(|| path.file_stem()?.to_str().map(str::to_owned)).flatten()
    })
}

/// Programs that brought an uninstaller.
fn programs(hive: Hive, found: &mut Vec<Installed>) {
    for id in reg::children(hive, UNINSTALL) {
        let key = format!(r"{UNINSTALL}\{id}");
        let text = |name| reg::text(hive, &key, name).filter(|text| !text.trim().is_empty());
        let part = reg::number(hive, &key, "SystemComponent") == Some(1) || text("ParentKeyName").is_some();
        let (Some(name), Some(command), false) = (text("DisplayName"), text("UninstallString"), part) else { continue };
        found.push(Installed {
            name,
            publisher: text("Publisher").unwrap_or_default(),
            version: text("DisplayVersion").unwrap_or_default(),
            size: u64::from(reg::number(hive, &key, "EstimatedSize").unwrap_or(0)) << 10,
            day: text("InstallDate").and_then(|day| day.parse().ok()).unwrap_or(0),
            icon: text("DisplayIcon").map(|icon| icon_file(&icon).to_owned()),
            remove: Remove::Command(command, hive, key),
        });
    }
}

/// Store apps, without the frameworks and Windows' own parts.
fn packages(found: &mut Vec<Installed>) -> windows::core::Result<()> {
    let apps: HashMap<String, String> = index::apps_folder()
        .into_iter()
        .filter_map(|(id, ..)| Some((id.split_once('!')?.0.to_lowercase(), id)))
        .collect();
    for package in PackageManager::new()?
        .FindPackagesByUserSecurityIdWithPackageTypes(&HSTRING::new(), PackageTypes::Main)?
    {
        if !package.SignatureKind().is_ok_and(|kind| kind != windows::ApplicationModel::PackageSignatureKind::System)
            || !package.IsFramework().is_ok_and(|is| !is) || !package.IsResourcePackage().is_ok_and(|is| !is) {
            continue;
        }
        let id = package.Id()?;
        // One without an entry in Start is a part of something else.
        let Some(app) = apps.get(&id.FamilyName()?.to_string().to_lowercase()) else { continue };
        let version = id.Version()?;
        found.push(Installed {
            name: package.DisplayName()?.to_string(),
            publisher: package.PublisherDisplayName().map(|name| name.to_string()).unwrap_or_default(),
            version: format!("{}.{}.{}", version.Major, version.Minor, version.Build),
            size: 0,
            day: package.InstalledDate().map(|at| day(at.UniversalTime)).unwrap_or(0),
            icon: Some(format!(r"shell:AppsFolder\{app}")),
            remove: if super::windows_apps::packages::allowed(&id.FamilyName()?.to_string()).is_some() {
                Remove::Windows
            } else if matches!(id.PublisherId()?.to_string().as_str(), "8wekyb3d8bbwe" | "cw5n1h2txyewy") {
                Remove::Protected
            } else {
                Remove::Package(id.FullName()?.to_string())
            },
        });
    }
    Ok(())
}

fn day(ticks: i64) -> u32 {
    let at = super::local(ticks as u64);
    u32::from(at.wYear) * 10_000 + u32::from(at.wMonth) * 100 + u32::from(at.wDay)
}

fn read() -> Vec<Installed> {
    let mut found = Vec::new();
    for hive in [Hive::Machine, Hive::Machine32, Hive::User] {
        programs(hive, &mut found);
    }
    if let Err(error) = packages(&mut found) {
        log::warn!("listing Store apps: {error}");
    }
    found.retain(|app| !app.name.is_empty() && !app.name.starts_with("ms-resource:"));
    let mut seen = HashSet::new();
    found.retain(|app| seen.insert((app.name.to_lowercase(), app.version.clone())));
    found
}

/// The file in `"C:\Program Files\App\app.exe",0`.
fn icon_file(text: &str) -> &str {
    let text = text.trim();
    let file = match text.rsplit_once(',') {
        Some((file, number)) if number.trim().parse::<i32>().is_ok() => file,
        _ => text,
    };
    file.trim_matches('"')
}

/// The program and its words in an uninstaller's command, which often has no quotes.
fn split(command: &str) -> (String, String) {
    let command = command.trim();
    if let Some((program, words)) = command.strip_prefix('"').and_then(|rest| rest.split_once('"')) {
        return (program.into(), words.trim().into());
    }
    let end = command.to_ascii_lowercase().find(".exe").map(|at| at + 4);
    let end = end.or_else(|| command.find(' ')).unwrap_or(command.len());
    let (program, words) = command.split_at(end);
    let mut words = words.trim().to_owned();
    // `/I` opens the installer's own choices; the button says uninstall.
    if program.to_ascii_lowercase().trim_end_matches(".exe").ends_with("msiexec") {
        words = words.replacen("/I{", "/X{", 1).replacen("/i{", "/X{", 1);
    }
    (program.into(), words)
}

/// Runs the uninstaller and waits until the program is off the list, or its window is closed.
fn uninstall(remove: &Remove) -> Result<()> {
    let (command, hive, key) = match remove {
        Remove::Windows | Remove::Protected => anyhow::bail!("Review this in Windows’ own apps."),
        Remove::Package(name) => {
            let done = PackageManager::new()?.RemovePackageAsync(&HSTRING::from(name))?.join()?;
            let why = done.ErrorText()?.to_string();
            ensure!(why.is_empty(), "Windows did not remove it: {why}");
            return Ok(());
        }
        Remove::Command(command, hive, key) => (command, *hive, key),
    };
    let (program, words) = split(command);
    let (program, words) = (HSTRING::from(program), HSTRING::from(words));
    let mut start = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(words.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call, and the process handle is closed here.
    unsafe {
        if let Err(error) = ShellExecuteExW(&mut start) {
            ensure!(error.code() != ERROR_CANCELLED.to_hresult(), "Nothing changed: Windows did not get your permission.");
            return Err(error).context("Its uninstaller did not start");
        }
        if !start.hProcess.is_invalid() {
            WaitForSingleObject(start.hProcess, INFINITE);
            let _ = CloseHandle(start.hProcess);
        }
    }
    // Many uninstallers go on from a copy of themselves.
    for _ in 0..60 {
        if reg::text(hive, key, "UninstallString").is_none() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}

pub fn load(app: &mut App) {
    app.read("apps", read, |app, found| {
        let missing: Vec<_> = found
            .iter()
            .filter_map(|one| one.icon.clone())
            .filter(|icon| !app.state.apps.icons.contains_key(icon))
            .collect();
        app.state.apps.list = Some(found);
        app.handle.spawn("app-icons", move |handle| {
            for some in missing.chunks(12) {
                let read: Vec<_> = some
                    .iter()
                    .filter_map(|file| Some((file.clone(), Arc::new(picture::icon(Path::new(file), 32)?))))
                    .collect();
                handle.send(Box::new(move |app: &mut App| app.state.apps.icons.extend(read)));
            }
        });
    });
}

/// Store apps go without a word of their own, so Settings asks; the others' uninstallers do.
fn ask(app: &mut App, one: &Installed) {
    let (name, what) = (one.name.clone(), one.remove.clone());
    let remove = move |app: &mut App| {
        let what = what.clone();
        app.state.apps.removing = Some(name.clone());
        app.slow("uninstall", move || uninstall(&what), |app, done| {
            app.state.apps.removing = None;
            if let Err(error) = done {
                app.fail(&error);
            }
            app.load();
        });
    };
    match one.remove {
        Remove::Windows => app.windows_apps(true),
        Remove::Protected => return,
        Remove::Command(..) => remove(app),
        Remove::Package(_) => {
            app.confirm(&format!("Uninstall {}?", one.name), "The app and what it keeps on this PC go away.", "Uninstall", remove)
        }
    }
}

/// What shows, in the order asked for.
fn sorted<'a>(list: &'a [Installed], filter: &str, order: Order) -> Vec<&'a Installed> {
    let filter = filter.trim().to_lowercase();
    let mut shown: Vec<_> = list
        .iter()
        .filter(|app| app.name.to_lowercase().contains(&filter) || app.publisher.to_lowercase().contains(&filter))
        .collect();
    shown.sort_by_cached_key(|app| {
        let first = match order {
            Order::Name => 0,
            Order::Size => app.size,
            Order::Newest => app.day.into(),
        };
        (std::cmp::Reverse(first), app.name.to_lowercase())
    });
    shown
}

fn row(app: &App, one: &Installed) -> ui::V {
    let state = &app.state.apps;
    let mut facts = vec![one.publisher.clone(), one.version.clone()];
    if one.day >= 19000101 && one.day <= 99991231 {
        facts.push(format!("Installed {:04}-{:02}-{:02}", one.day / 10000, one.day / 100 % 100, one.day % 100));
    }
    if one.size > 0 {
        facts.push(size(one.size));
    }
    facts.retain(|fact| !fact.is_empty());
    let image = one.icon.as_ref().and_then(|icon| state.icons.get(icon));
    let lead = match image {
        Some(image) => el::image(image.clone()).size(26.0),
        None => el::icon(Icon::Apps).size(26.0).color(el::token::TERTIARY),
    };
    let line = ui::Row::new(one.name.clone())
        .key(format!("app/{}/{}", one.name, one.version))
        .detail(facts.join(" · "))
        .lead(lead);
    if state.removing.as_ref() == Some(&one.name) {
        return line.fact(app, "Uninstalling…");
    }
    if one.remove == Remove::Windows {
        return line.button(app, "Review", |app| app.windows_apps(true));
    }
    if one.remove == Remove::Protected {
        return line.fact(app, "Managed by Windows");
    }
    let one = one.clone();
    let label = format!("Uninstall {}", one.name);
    line.end(app, ui::button("Uninstall", move |app| ask(app, &one)).label(label))
}

pub fn view(app: &App) -> Vec<ui::V> {
    let state = &app.state.apps;
    let more = ui::group(
        "",
        [
            ui::Row::new(super::windows_apps::TITLE).icon(Icon::Grid).detail("Background work, replacements and removal")
                .link(app, Icon::ChevronRight, |app| app.windows_apps(false)),
            ui::Row::new("Programs that start with Windows").icon(Icon::Power).link(app, Icon::ChevronRight, |app| {
                if !system::open_app(Program::Tasks, &["--startup"]) {
                    app.windows_page("startupapps");
                }
            }),
            ui::windows(app, "Default apps", "What opens links and each kind of file", "defaultapps"),
            ui::windows(app, "Optional features", "Parts of Windows to add or take away", "optionalfeatures"),
        ],
    );
    let Some(list) = &state.list else {
        return more.into_iter().chain([ui::waiting("Listing what is installed…")]).collect();
    };
    let shown = sorted(list, &state.filter, state.order);
    let count = shown.len();
    let few = if state.all || !state.filter.is_empty() { count } else { FEW };
    let at = ORDERS.iter().position(|(order, _)| *order == state.order).unwrap_or(0);
    let tools = el::row().w_full().gap(12.0).align(el::Align::Center).children([
        SearchField::new("")
            .placeholder("Find an app")
            .key("apps/find")
            .value(state.filter.clone())
            .on_input(|app: &mut App, text| app.state.apps.filter = text.into())
            .build()
            .grow(1.0)
            .min_w(120.0),
        Segmented::new("Sort by", ORDERS.map(|(_, name)| name), at)
            .key("apps/sort")
            .on_change(|app: &mut App, at| app.state.apps.order = ORDERS[at].0)
            .build()
            .w(230.0),
    ]);
    let rows = shown.iter().take(few).map(|one| row(app, one));
    let mut parts: Vec<_> = more.into_iter().chain([tools]).chain(ui::group(&format!("{count} installed"), rows)).collect();
    if count == 0 {
        parts.push(ui::note("No app has that name."));
    } else if few < count {
        parts.push(ui::buttons([ui::button(&format!("Show all {count}"), |app| app.state.apps.all = true)]));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstallers_start_with_their_own_words() {
        let words = |command| {
            let (program, words) = split(command);
            format!("{program}|{words}")
        };
        assert_eq!(words(r#""C:\Program Files\A b\unins000.exe" /SILENT"#), r"C:\Program Files\A b\unins000.exe|/SILENT");
        assert_eq!(words(r"C:\Program Files\A b\Uninst.EXE /x 1"), r"C:\Program Files\A b\Uninst.EXE|/x 1");
        assert_eq!(words("MsiExec.exe /I{12-34}"), "MsiExec.exe|/X{12-34}");
        assert_eq!(words("msiexec /i{12-34}"), "msiexec|/X{12-34}");
        assert_eq!(icon_file(r#""C:\a,b\c.exe",-3"#), r"C:\a,b\c.exe");
        assert_eq!(icon_file(r"C:\a,b\c.ico"), r"C:\a,b\c.ico");
    }

    #[test]
    fn apps_sort_and_filter() {
        let one = |name: &str, size, day| Installed {
            name: name.into(),
            publisher: "Maker".into(),
            version: String::new(),
            size,
            day,
            icon: None,
            remove: Remove::Package(name.into()),
        };
        let list = [one("beta", 5, 3), one("Alpha", 9, 1), one("gamma", 0, 2)];
        let names = |filter, order| sorted(&list, filter, order).iter().map(|app| app.name.as_str()).collect::<Vec<_>>().join(" ");
        assert_eq!(names("", Order::Name), "Alpha beta gamma");
        assert_eq!(names("", Order::Size), "Alpha beta gamma");
        assert_eq!(names("", Order::Newest), "beta gamma Alpha");
        assert_eq!(names(" GAM", Order::Name), "gamma");
        assert_eq!(names("maker", Order::Name), "Alpha beta gamma");
    }
}
