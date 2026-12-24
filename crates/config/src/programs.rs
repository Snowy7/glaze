//! Glaze's own apps, and the tools of Windows each takes the place of. Everything of Glaze's that
//! opens a Windows tool goes by this table, so a button never opens a tool Glaze has itself.

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Program {
    Studio,
    Files,
    Photos,
    Media,
    Capture,
    Tasks,
    Settings,
    Notes,
    Calculator,
    Clock,
    /// Registry, events, devices and disks.
    Tools,
}

impl Program {
    pub const ALL: [Self; 11] = [
        Self::Studio,
        Self::Files,
        Self::Photos,
        Self::Media,
        Self::Capture,
        Self::Tasks,
        Self::Settings,
        Self::Notes,
        Self::Calculator,
        Self::Clock,
        Self::Tools,
    ];

    pub const fn exe(self) -> &'static str {
        match self {
            Self::Studio => "glaze-studio.exe",
            Self::Files => "glaze-files.exe",
            Self::Photos => "glaze-photos.exe",
            Self::Media => "glaze-media.exe",
            Self::Capture => "glaze-capture.exe",
            Self::Tasks => "glaze-tasks.exe",
            Self::Settings => "glaze-settings.exe",
            Self::Notes => "glaze-notes.exe",
            Self::Calculator => "glaze-calculator.exe",
            Self::Clock => "glaze-clock.exe",
            Self::Tools => "glaze-tools.exe",
        }
    }

    /// Where it is installed: beside the running program. `None` when it isn't.
    pub fn path(self) -> Option<PathBuf> {
        Some(std::env::current_exe().ok()?.with_file_name(self.exe())).filter(|path| path.is_file())
    }

    /// The app for something Windows opens with a tool of its own (`taskmgr.exe`,
    /// `ms-settings:display`), and what to show in it.
    pub fn in_place_of(target: &str) -> Option<(Self, Option<&str>)> {
        let target = target.trim();
        if let Some(page) = target.strip_prefix("ms-settings:") {
            // How the desktop looks is Studio's, all of it.
            if page.starts_with("personalization") || matches!(page, "themes" | "taskbar" | "colors") {
                return Some((Self::Studio, None));
            }
            // A page's own arguments (`appsfeatures-app?name`) are Windows' business.
            return Page::of(page).map(|_| (Self::Settings, Some(page).filter(|p| !p.is_empty())));
        }
        if target.eq_ignore_ascii_case("shell:RecycleBinFolder") {
            return Some((Self::Files, Some(target)));
        }
        let name = target.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
        // Ours by its own name, wherever it is installed.
        if let Some(own) = Self::ALL.into_iter().find(|app| app.exe() == name) {
            return Some((own, None));
        }
        Some(match name.strip_suffix(".exe").or_else(|| name.strip_suffix(".msc")).unwrap_or(&name) {
            "taskmgr" => (Self::Tasks, None),
            "notepad" => (Self::Notes, None),
            "ms-clock:" => (Self::Clock, None),
            "calc" | "calculator:" => (Self::Calculator, None),
            "regedit" => (Self::Tools, Some("registry")),
            "eventvwr" => (Self::Tools, Some("events")),
            "devmgmt" => (Self::Tools, Some("devices")),
            "diskmgmt" => (Self::Tools, Some("disks")),
            _ => return None,
        })
    }
}

/// The pages of Glaze's Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Home,
    Display,
    Sound,
    Network,
    Bluetooth,
    Power,
    Storage,
    Apps,
    Notifications,
    Mouse,
    Keyboard,
    Time,
    Access,
    Privacy,
    Updates,
    About,
}

impl Page {
    pub const ALL: [Self; 16] = [
        Self::Home,
        Self::Display,
        Self::Sound,
        Self::Network,
        Self::Bluetooth,
        Self::Power,
        Self::Storage,
        Self::Apps,
        Self::Notifications,
        Self::Mouse,
        Self::Keyboard,
        Self::Time,
        Self::Access,
        Self::Privacy,
        Self::Updates,
        Self::About,
    ];

    /// The pages of Windows Settings (`ms-settings:` names) it does the job of.
    pub const fn replaces(self) -> &'static [&'static str] {
        match self {
            Self::Home => &["", "home"],
            Self::Display => &["display", "nightlight"],
            Self::Sound => &["sound", "sound-devices", "apps-volume"],
            Self::Network => &["network", "network-status", "network-wifi", "network-ethernet", "network-airplanemode"],
            Self::Bluetooth => &["bluetooth", "connecteddevices"],
            Self::Power => &["powersleep", "batterysaver", "batterysaver-settings"],
            Self::Storage => &["storagesense", "disksandvolumes"],
            Self::Apps => &["appsfeatures", "startupapps"],
            Self::Notifications => &["notifications", "quiethours"],
            Self::Mouse => &["mousetouchpad", "easeofaccess-mousepointer", "easeofaccess-cursor"],
            Self::Keyboard => &["typing", "devices-typing", "keyboard"],
            Self::Time => &["dateandtime", "regionlanguage", "regionformatting"],
            Self::Access => &[
                "easeofaccess",
                "easeofaccess-display",
                "easeofaccess-visualeffects",
                "easeofaccess-keyboard",
                "easeofaccess-mouse",
                "easeofaccess-audio",
            ],
            Self::Privacy => &["privacy-webcam", "privacy-microphone", "privacy-location"],
            Self::Updates => &["windowsupdate"],
            Self::About => &["about"],
        }
    }

    /// The page that does the job of one of Windows Settings.
    pub fn of(windows: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.replaces().iter().any(|name| name.eq_ignore_ascii_case(windows)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_tools_have_an_app_of_ours_and_other_things_stay_theirs() {
        assert_eq!(Program::in_place_of("taskmgr.exe"), Some((Program::Tasks, None)));
        assert_eq!(Program::in_place_of(r"C:\Windows\System32\Taskmgr.exe"), Some((Program::Tasks, None)));
        assert_eq!(Program::in_place_of("glaze-files.exe"), Some((Program::Files, None)));
        assert_eq!(Program::in_place_of("devmgmt.msc"), Some((Program::Tools, Some("devices"))));
        assert_eq!(Program::in_place_of("ms-settings:"), Some((Program::Settings, None)));
        assert_eq!(Program::in_place_of("ms-settings:network-wifi"), Some((Program::Settings, Some("network-wifi"))));
        assert_eq!(Program::in_place_of("ms-settings:personalization-colors"), Some((Program::Studio, None)));
        for theirs in ["ms-settings:activation", "ms-settings:appsfeatures-app?x", "https://example.com", r"C:\notes.txt", ""] {
            assert_eq!(Program::in_place_of(theirs), None, "{theirs}");
        }
    }

    #[test]
    fn no_page_of_windows_has_two_of_ours() {
        let mut names: Vec<_> = Page::ALL.iter().flat_map(|page| page.replaces()).collect();
        let all = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all);
    }
}
