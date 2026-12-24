//! The disks, and Windows' own cleaning of them.
use crate::{
    app::App,
    pages,
    reg::{self, Flag, Hive},
    setting::{Group, Kind, Setting},
    ui,
};
use glaze_app::{files::size, glaze_ui::icons::Icon, kit::Progress};
use glaze_bars::system;
use glaze_config::programs::Program;
use windows::{
    Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW},
    core::HSTRING,
};

const SENSE: &str = r"Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy";
const RUNS: [u32; 4] = [1, 7, 30, 0];
const KEEPS: [u32; 5] = [0, 1, 14, 30, 60];

/// After how many days something is cleaned: a switch and a number in the registry.
fn keeps(switch: &str, days: &str) -> Option<usize> {
    let on = reg::number(Hive::User, SENSE, switch) == Some(1);
    Some(if on { pages::nearest(&KEEPS, reg::number(Hive::User, SENSE, days).unwrap_or(30)) } else { 0 })
}
fn set_keeps(switch: &str, days: &str, at: usize) -> anyhow::Result<()> {
    reg::set_number(Hive::User, SENSE, days, KEEPS[at])?;
    reg::set_number(Hive::User, SENSE, switch, (at > 0).into())
}

pub const GROUPS: &[Group] = &[Group {
    title: "Automatic cleaning",
    settings: &[
        Setting {
            id: "storage-sense",
            label: "Let Windows clean up by itself",
            detail: "Temporary files of Windows and apps, and what you choose here.",
            words: "storage sense temp free space",
            kind: Kind::Flag(Flag::new(SENSE, "01", false)),
        },
        Setting {
            id: "storage-runs",
            label: "How often",
            detail: "",
            words: "storage sense schedule",
            kind: Kind::Choice(
                &["Every day", "Every week", "Every month", "When space is low"],
                || Some(pages::nearest(&RUNS, reg::number(Hive::User, SENSE, "2048").unwrap_or(0))),
                |at| reg::set_number(Hive::User, SENSE, "2048", RUNS[at]),
            ),
        },
        Setting {
            id: "storage-bin",
            label: "Empty the Recycle Bin of things older than",
            detail: "",
            words: "trash deleted files",
            kind: Kind::Choice(
                &["Never", "1 day", "14 days", "30 days", "60 days"],
                || keeps("08", "256"),
                |at| set_keeps("08", "256", at),
            ),
        },
        Setting {
            id: "storage-downloads",
            label: "Delete downloads not opened for",
            detail: "",
            words: "downloads folder old files",
            kind: Kind::Choice(
                &["Never", "1 day", "14 days", "30 days", "60 days"],
                || keeps("32", "512"),
                |at| set_keeps("32", "512", at),
            ),
        },
    ],
}];

#[derive(Clone)]
pub struct Drive {
    /// `C:\`
    root: String,
    pub name: String,
    system: String,
    pub free: u64,
    pub total: u64,
    removable: bool,
    /// Windows is on it, so a full one slows down the PC.
    pub windows: bool,
}

pub fn drives() -> Vec<Drive> {
    // SAFETY: a plain query.
    let letters = unsafe { GetLogicalDrives() };
    let windows = std::env::var("SystemDrive").unwrap_or_default();
    (0..26)
        .filter(|bit| letters & (1 << bit) != 0)
        .filter_map(|bit| {
            let letter = (b'A' + bit as u8) as char;
            let root = format!(r"{letter}:\");
            let path = HSTRING::from(&root);
            let (mut free, mut total) = (0, 0);
            let (mut name, mut system) = ([0u16; 64], [0u16; 32]);
            // SAFETY: every buffer outlives its call. A drive without a disk answers with an error.
            unsafe {
                let kind = GetDriveTypeW(&path);
                // Fixed (3) and removable (2): network drives can take seconds to answer.
                if !(2..=3).contains(&kind) {
                    return None;
                }
                GetDiskFreeSpaceExW(&path, None, Some(&mut total), Some(&mut free)).ok()?;
                let _ = GetVolumeInformationW(&path, Some(&mut name), None, None, None, Some(&mut system));
                let read = |text: &[u16]| {
                    String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())])
                };
                let (name, system) = (read(&name), read(&system));
                let name = if name.is_empty() { "Local disk".into() } else { name };
                let name = format!("{name} ({letter}:)");
                let windows = !windows.is_empty() && root.starts_with(&windows);
                Some(Drive { name, root, system, free, total, removable: kind == 2, windows })
            }
        })
        .collect()
}

pub fn load(app: &mut App) {
    app.read("drives", drives, |app, found| app.state.drives = Some(found));
}

pub fn view(app: &App) -> Vec<ui::V> {
    let Some(drives) = &app.state.drives else { return vec![ui::waiting("Looking at the disks…")] };
    let rows = drives.iter().map(|drive| {
        let used = drive.total.saturating_sub(drive.free);
        let root = drive.root.clone();
        let full = used as f32 / drive.total.max(1) as f32;
        let kind = if drive.removable { "removable, " } else { "" };
        ui::Row::new(drive.name.clone())
            .detail(format!("{} free of {} · {kind}{}", size(drive.free), size(drive.total), drive.system))
            .icon(if drive.removable { Icon::Plug } else { super::DISK })
            .below(Progress::new(format!("{} used", drive.name), full).build())
            .button(app, "See what takes space", move |app| {
                if !system::open_app(Program::Files, &["--storage", &root]) {
                    app.notice = Some("Glaze Files is not installed.".into());
                }
            })
    });
    let mut parts = Vec::from_iter(ui::group("Disks", rows));
    parts.extend(ui::groups(app, GROUPS));
    parts.extend(ui::group(
        "",
        [
            ui::windows(app, "Cleanup recommendations", "Review temporary files before deleting them", "storagerecommendations"),
            ui::windows(app, "Where new things are saved", "Apps, documents, music, pictures and videos", "savelocations"),
            ui::Row::new("Partitions, letters and formatting").icon(super::DISK).link(app, Icon::ChevronRight, |app| {
                if !system::open_app(Program::Tools, &["disks"]) {
                    app.windows_page("disksandvolumes");
                }
            }),
        ],
    ));
    parts
}
