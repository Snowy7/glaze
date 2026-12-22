//! The settings the launcher finds: Windows' own pages, and every setting in Studio.

/// Studio's settings, one a line: id, label, place, search words, separated by tabs. Written by
/// Studio's `the_launcher_knows_every_setting` test (`GLAZE_BLESS=1`), which fails when it is stale.
const STUDIO: &str = include_str!("studio_settings.txt");

pub struct StudioSetting {
    pub id: &'static str,
    pub label: &'static str,
    /// Where it is in Studio, as its last step ("Dock").
    pub place: &'static str,
    pub words: &'static str,
}

pub fn studio() -> impl Iterator<Item = StudioSetting> {
    STUDIO.lines().filter_map(|line| {
        let mut parts = line.split('\t');
        Some(StudioSetting {
            id: parts.next()?,
            label: parts.next()?,
            place: parts.next()?,
            words: parts.next()?,
        })
    })
}

/// Windows Settings pages: name, `ms-settings:` page, search words.
pub const PAGES: &[(&str, &str, &[&str])] = &[
    (
        "Display",
        "display",
        &[
            "screen",
            "resolution",
            "scale",
            "monitor",
            "refresh rate",
            "hdr",
        ],
    ),
    (
        "Night light",
        "nightlight",
        &["blue light", "warm", "evening"],
    ),
    (
        "Graphics",
        "display-advancedgraphics",
        &[
            "gpu",
            "graphics preference",
            "hags",
            "hardware accelerated gpu scheduling",
            "mpo",
            "windowed game optimizations",
        ],
    ),
    (
        "Sound",
        "sound",
        &["audio", "speakers", "microphone", "output", "input"],
    ),
    (
        "Sound devices",
        "sound-devices",
        &["audio devices", "speakers", "headphones"],
    ),
    ("Volume mixer", "apps-volume", &["app volume", "mixer"]),
    (
        "Notifications",
        "notifications",
        &["toasts", "do not disturb", "alerts"],
    ),
    ("Focus", "quiethours", &["focus assist", "do not disturb"]),
    (
        "Power & battery",
        "powersleep",
        &["sleep", "battery", "power mode", "screen timeout"],
    ),
    (
        "Battery saver",
        "batterysaver",
        &["energy saver", "battery"],
    ),
    (
        "Storage",
        "storagesense",
        &["disk", "space", "cleanup", "storage sense"],
    ),
    (
        "Dev Drive / Disks & volumes",
        "disksandvolumes",
        &["developer drive", "refs", "vhd", "dev drive", "build cache"],
    ),
    (
        "Multitasking",
        "multitasking",
        &["snap", "virtual desktops", "alt tab"],
    ),
    ("Activation", "activation", &["product key", "license"]),
    ("Troubleshoot", "troubleshoot", &["fix", "problems"]),
    (
        "Recovery",
        "recovery",
        &["reset", "restore", "advanced startup"],
    ),
    ("Projecting to this PC", "project", &["miracast", "cast"]),
    (
        "Clipboard",
        "clipboard",
        &["clipboard history", "copy", "paste"],
    ),
    (
        "About",
        "about",
        &["system info", "pc name", "specs", "version"],
    ),
    (
        "Bluetooth & devices",
        "bluetooth",
        &["devices", "pair", "headphones"],
    ),
    (
        "Printers & scanners",
        "printers",
        &["printer", "scanner", "print"],
    ),
    (
        "Mouse",
        "mousetouchpad",
        &["pointer", "cursor speed", "scroll"],
    ),
    ("Touchpad", "devices-touchpad", &["trackpad", "gestures"]),
    ("Typing", "typing", &["autocorrect", "text suggestions"]),
    ("Pen & Windows Ink", "pen", &["stylus"]),
    ("AutoPlay", "autoplay", &["removable drives"]),
    ("USB", "usb", &["usb notifications"]),
    ("Mobile devices", "mobile-devices", &["phone", "phone link"]),
    (
        "Network & internet",
        "network-status",
        &["internet", "connection", "network"],
    ),
    ("Wi-Fi", "network-wifi", &["wireless", "wlan", "hotspot"]),
    ("Ethernet", "network-ethernet", &["wired", "lan", "cable"]),
    ("VPN", "network-vpn", &["vpn connection"]),
    (
        "Mobile hotspot",
        "network-mobilehotspot",
        &["tethering", "share connection"],
    ),
    ("Airplane mode", "network-airplanemode", &["flight mode"]),
    ("Proxy", "network-proxy", &["proxy server"]),
    (
        "Personalization",
        "personalization",
        &["look", "appearance"],
    ),
    (
        "Background",
        "personalization-background",
        &["wallpaper", "desktop picture"],
    ),
    (
        "Colors",
        "colors",
        &[
            "dark mode",
            "light mode",
            "accent",
            "theme color",
            "transparency",
        ],
    ),
    (
        "Themes",
        "themes",
        &["theme", "cursor", "icons", "desktop icons"],
    ),
    (
        "Lock screen",
        "lockscreen",
        &["lock screen picture", "spotlight"],
    ),
    (
        "Start",
        "personalization-start",
        &["start menu", "recommended"],
    ),
    (
        "Taskbar",
        "taskbar",
        &["tray", "system tray", "taskbar alignment"],
    ),
    ("Fonts", "fonts", &["typeface"]),
    (
        "Installed apps",
        "appsfeatures",
        &["uninstall", "programs", "remove app"],
    ),
    (
        "Default apps",
        "defaultapps",
        &["default browser", "open with", "file associations"],
    ),
    (
        "Startup apps",
        "startupapps",
        &["startup", "run at login", "autostart"],
    ),
    ("Optional features", "optionalfeatures", &["features"]),
    ("Your info", "yourinfo", &["account", "profile picture"]),
    (
        "Email & accounts",
        "emailandaccounts",
        &["email", "accounts"],
    ),
    (
        "Sign-in options",
        "signinoptions",
        &["password", "pin", "windows hello", "face", "fingerprint"],
    ),
    (
        "Other users",
        "otherusers",
        &["family", "users", "add user"],
    ),
    (
        "Date & time",
        "dateandtime",
        &["clock", "time zone", "date"],
    ),
    (
        "Language & region",
        "regionlanguage",
        &["language", "region", "locale", "format"],
    ),
    (
        "Keyboard",
        "keyboard",
        &["input method", "keyboard layout", "ime"],
    ),
    ("Speech", "speech", &["voice", "dictation"]),
    (
        "Game Bar",
        "gaming-gamebar",
        &["xbox game bar", "recording"],
    ),
    ("Game Mode", "gaming-gamemode", &["gaming", "performance"]),
    (
        "Captures",
        "gaming-gamedvr",
        &[
            "background capture",
            "game dvr",
            "record what happened",
            "recording",
        ],
    ),
    (
        "Text size",
        "easeofaccess-display",
        &["accessibility", "bigger text", "zoom"],
    ),
    (
        "Color filters",
        "easeofaccess-colorfilter",
        &["color blind", "grayscale"],
    ),
    (
        "Contrast themes",
        "easeofaccess-highcontrast",
        &["high contrast"],
    ),
    ("Narrator", "easeofaccess-narrator", &["screen reader"]),
    ("Magnifier", "easeofaccess-magnifier", &["zoom", "magnify"]),
    ("Privacy & security", "privacy", &["permissions"]),
    (
        "Location",
        "privacy-location",
        &["gps", "location services", "wi-fi location"],
    ),
    ("Camera", "privacy-webcam", &["webcam permissions"]),
    ("Microphone", "privacy-microphone", &["mic permissions"]),
    (
        "Notification access",
        "privacy-notifications",
        &["notification listener"],
    ),
    (
        "Windows Update",
        "windowsupdate",
        &["update", "upgrade", "patch"],
    ),
    (
        "Update history",
        "windowsupdate-history",
        &["updates installed"],
    ),
    (
        "Windows Security",
        "windowsdefender",
        &["antivirus", "defender", "firewall", "virus"],
    ),
    ("Backup", "backup", &["onedrive", "sync"]),
    ("Find my device", "findmydevice", &["lost", "locate"]),
    (
        "For developers",
        "developers",
        &["developer mode", "sudo", "terminal", "long paths"],
    ),
];
