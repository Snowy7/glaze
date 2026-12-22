//! What this PC is.
use crate::{admin, app::App, reg::{self, Hive}, ui};
use anyhow::Result;
use glaze_app::{files::size, glaze_ui::icons::Icon, kit::TextField, picture};
use windows::Win32::{
    Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW},
    System::SystemInformation::{
        GetNativeSystemInfo, GetPhysicallyInstalledSystemMemory, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX, PROCESSOR_ARCHITECTURE_ARM64, SYSTEM_INFO,
    },
};
use windows::core::PCWSTR;

const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const BIOS: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
const NAME: &str = r"SYSTEM\CurrentControlSet\Control\ComputerName";

#[derive(Clone, Default)]
pub struct Facts {
    pub name: String,
    /// The name after the next restart, when it is another.
    next: Option<String>,
    pub windows: String,
    build: String,
    model: String,
    pub processor: String,
    pub graphics: Vec<String>,
    /// What is in the PC, and what Windows leaves of it for programs.
    pub memory: u64,
    usable: u64,
    kind: &'static str,
    installed: Option<u64>,
    up: u64,
}

pub fn read() -> Facts {
    let version = |name| reg::text(Hive::Machine, VERSION, name);
    let build = version("CurrentBuild").unwrap_or_default();
    // Windows 11 still says it is Windows 10 here.
    let edition = version("ProductName").unwrap_or_else(|| "Windows".into());
    let eleven = build.parse::<u32>().is_ok_and(|build| build >= 22_000);
    let edition = if eleven { edition.replace("Windows 10", "Windows 11") } else { edition };
    let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let mut system = SYSTEM_INFO::default();
    // SAFETY: plain queries into structures that outlive them.
    let (up, arm, installed) = unsafe {
        let _ = GlobalMemoryStatusEx(&mut memory);
        // Virtual PCs may not say it.
        let mut installed = 0;
        let _ = GetPhysicallyInstalledSystemMemory(&mut installed);
        GetNativeSystemInfo(&mut system);
        let arm = system.Anonymous.Anonymous.wProcessorArchitecture == PROCESSOR_ARCHITECTURE_ARM64;
        (GetTickCount64() / 60_000, arm, installed * 1024)
    };
    let board = |name| {
        reg::text(Hive::Machine, BIOS, name)
            .filter(|text| !["To Be Filled", "Default string", "System "].iter().any(|empty| text.starts_with(empty)))
    };
    let name = reg::text(Hive::Machine, &format!(r"{NAME}\ActiveComputerName"), "ComputerName").unwrap_or_default();
    Facts {
        next: reg::text(Hive::Machine, &format!(r"{NAME}\ComputerName"), "ComputerName")
            .filter(|next| !next.eq_ignore_ascii_case(&name)),
        name,
        windows: format!("{edition} {}", version("DisplayVersion").unwrap_or_default()).trim().into(),
        build: format!("{build}.{}", reg::number(Hive::Machine, VERSION, "UBR").unwrap_or(0)),
        model: [
            board("SystemManufacturer").or_else(|| board("BaseBoardManufacturer")),
            board("SystemProductName").or_else(|| board("BaseBoardProduct")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" "),
        processor: reg::text(Hive::Machine, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString")
            .map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default(),
        graphics: graphics(),
        memory: installed.max(memory.ullTotalPhys),
        usable: memory.ullTotalPhys,
        kind: if arm { "64-bit ARM" } else { "64-bit" },
        // A FILETIME since Windows 10.
        installed: reg::long(Hive::Machine, VERSION, "InstallTime"),
        up,
    }
}

fn graphics() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for at in 0.. {
        let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        // SAFETY: the structure outlives the call and has its size.
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), at, &mut device, 0) }.as_bool() {
            break;
        }
        let name = super::wide(&device.DeviceString);
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn up(minutes: u64) -> String {
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, minutes) => format!("{minutes} min"),
        (0, hours, minutes) => format!("{hours} h {minutes} min"),
        (1, hours, _) => format!("1 day {hours} h"),
        (days, hours, _) => format!("{days} days {hours} h"),
    }
}

impl Facts {
    pub fn memory(&self) -> String {
        format!("{} GB", (self.memory as f64 / (1u64 << 30) as f64).round())
    }
    fn lines(&self) -> Vec<(&'static str, String)> {
        let mut lines = vec![
            ("Windows", format!("{}, build {}", self.windows, self.build)),
            ("Model", self.model.clone()),
            ("Processor", self.processor.clone()),
            ("Memory", format!("{} ({} usable)", self.memory(), size(self.usable))),
            ("Graphics", self.graphics.join("\n")),
            ("Kind", self.kind.into()),
            ("Windows installed", self.installed.map(super::moment).unwrap_or_default()),
            ("Running for", up(self.up)),
            ("Glaze", env!("CARGO_PKG_VERSION").into()),
        ];
        lines.retain(|(_, value)| !value.is_empty());
        lines
    }
}

pub fn load(app: &mut App) {
    app.read("about", read, |app, facts| app.state.about = Some(facts));
}

fn rename(app: &mut App, name: &str) {
    let name = name.trim().to_owned();
    if !admin::allowed_name(&name) {
        app.notice = Some("A PC’s name has up to 15 letters, numbers and hyphens, and is not only numbers.".into());
        return;
    }
    app.state.new_name = None;
    app.change("name", move || -> Result<()> { admin::ask(&["rename", &name]).map(|_| ()) });
}

pub fn view(app: &App) -> Vec<ui::V> {
    let Some(facts) = &app.state.about else { return vec![ui::waiting("Reading…")] };
    let row = ui::Row::new("This PC’s name").detail(match &facts.next {
        Some(next) => format!("{}, and {next} after the next restart", facts.name),
        None => facts.name.clone(),
    });
    let name = match &app.state.new_name {
        Some(new) => {
            let typed = new.clone();
            row.end(
                app,
                ui::buttons([
                    TextField::new("")
                        .placeholder("New name")
                        .key(ui::control("This PC’s name"))
                        .value(new.clone())
                        .max_len(15)
                        .select_all_on_focus()
                        .on_input(|app: &mut App, text| app.state.new_name = Some(text.into()))
                        .on_submit(|app: &mut App, text| rename(app, text))
                        .build()
                        .w(170.0),
                    ui::button("Cancel", |app| app.state.new_name = None),
                    ui::main_button("Rename", move |app| rename(app, &typed)),
                ]),
            )
        }
        None => {
            let old = facts.name.clone();
            row.button(app, "Rename…", move |app| {
                app.state.new_name = Some(old.clone());
                app.window.focus(ui::control("This PC’s name"));
            })
        }
    };
    let lines = facts.lines();
    let text: String = lines.iter().map(|(name, value)| format!("{name}: {}\n", value.replace('\n', ", "))).collect();
    let rows = lines.into_iter().map(|(name, value)| ui::Row::new(name).fact(app, value));
    let parts = [
        ui::group("", [name]),
        ui::group("", rows),
        Some(ui::buttons([ui::button("Copy all of this", move |app| {
            let text = text.clone();
            app.window.modal(move |owner| {
                if let Err(error) = picture::copy_text(owner, &text) {
                    log::warn!("copying: {error:#}");
                }
            });
        })])),
        ui::group(
            "",
            [
                ui::windows(app, "Activation and product key", "", "activation"),
                ui::windows(app, "Reset this PC and other ways to recover", "", "recovery"),
                ui::Row::new("Devices and their drivers").icon(Icon::Cpu).link(app, Icon::ChevronRight, |app| {
                    if !glaze_bars::system::open_app(glaze_config::programs::Program::Tools, &["devices"]) {
                        app.window.modal(|owner| ui::shell_open(owner, "devmgmt.msc", ""));
                    }
                }),
            ],
        ),
    ];
    parts.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_time_reads_like_people_say_it() {
        assert_eq!(up(7), "7 min");
        assert_eq!(up(125), "2 h 5 min");
        assert_eq!(up(1500), "1 day 1 h");
        assert_eq!(up(5 * 1440 + 61), "5 days 1 h");
    }

    #[test]
    fn this_pc_says_what_it_is() {
        let facts = read();
        assert!(facts.windows.starts_with("Windows"), "{}", facts.windows);
        assert!(!facts.name.is_empty() && !facts.processor.is_empty() && facts.memory > 0);
    }
}
