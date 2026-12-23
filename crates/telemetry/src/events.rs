use serde::{Deserialize, Serialize};

macro_rules! closed {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
    };
}
closed!(Process {
    Core,
    Shell,
    Wallpaper,
    Studio,
    Files,
    Photos,
    Capture,
    Media,
    Tasks,
    Settings,
    Notes,
    Calculator,
    Clock,
    Tools,
    Session,
    Plugins,
    Index,
    AppStyler,
    NativeHost,
    Guard,
    Ctl,
    Compat,
    Assistant
});
impl Process {
    /// By the name of its program: "glaze-files".
    pub(crate) fn of_program(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        match name.strip_prefix("glaze-")? {
            "styler" => Some(Self::AppStyler),
            other => serde_json::from_value(other.replace('-', "_").into()).ok(),
        }
    }
}
// Who noticed: the program itself, or Windows, which also sees what a program can't say.
closed!(SeenBy { Glaze, Windows });
closed!(App {
    Files,
    Photos,
    Capture,
    Media,
    Tasks,
    Studio,
    Settings,
    Notes,
    Calculator,
    Clock,
    Tools
});
closed!(Feature {
    Bars,
    Widgets,
    Wallpaper,
    Files,
    Photos,
    Capture,
    Media,
    Tasks,
    Plugins,
    DesktopMenu,
    BoobyMode,
    Launcher,
    Assistant,
    Agents,
    Theme,
    WallpaperChosen,
    WallpaperAdded,
    WallpaperMade,
    Workshop,
    Rotation,
    WidgetAdded,
    EditMode,
    FileSearch,
    FileOperation,
    StorageMap,
    ScreenRecording,
    ColorPicker,
    InPlaceOfWindows
});
closed!(HealthCause {
    RepeatedVisibility,
    SurfaceRecreation,
    ZOrderFight,
    GlassFlip,
    DisplayChange,
    Unknown
});
closed!(Surface {
    Glass,
    Widget,
    Bar,
    Wallpaper
});
closed!(ConfigFile {
    Config,
    Bars,
    Widgets,
    Studio,
    Plugins
});
closed!(KeyClass {
    Privacy,
    Display,
    Appearance,
    Features,
    Unknown
});
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Plugin {
    Hello,
    HelloTs,
    Weather,
    Discord,
    T3,
    Docker,
    Tailscale,
    Obs,
    Grok,
    Rss,
    ThirdParty,
}
impl Plugin {
    pub fn from_id(id: &str) -> Self {
        match id {
            "hello" => Self::Hello,
            "hello-ts" => Self::HelloTs,
            "weather" => Self::Weather,
            "discord" => Self::Discord,
            "t3" => Self::T3,
            "docker" => Self::Docker,
            "tailscale" => Self::Tailscale,
            "obs" => Self::Obs,
            "grok" => Self::Grok,
            "rss" => Self::Rss,
            _ => Self::ThirdParty,
        }
    }
}
closed!(Orientation {
    Landscape,
    Portrait,
    LandscapeFlipped,
    PortraitFlipped,
    Unknown
});
closed!(GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Microsoft,
    Other
});

/// Error text uses a deliberately small diagnostic vocabulary. Unknown words are removed,
/// including names, paths, URLs, secrets and quoted content. This fails closed for novel text.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct Scrubbed(String);
impl From<String> for Scrubbed {
    fn from(value: String) -> Self {
        Self::new(&value)
    }
}
impl Scrubbed {
    pub fn new(text: &str) -> Self {
        const WORDS: &[&str] = &[
            "panic",
            "panicked",
            "failed",
            "error",
            "device",
            "lost",
            "surface",
            "glass",
            "create",
            "creation",
            "invalid",
            "handle",
            "access",
            "denied",
            "out",
            "of",
            "memory",
            "timeout",
            "thread",
            "main",
            "unnamed",
            "assertion",
            "left",
            "right",
            "index",
            "bounds",
            "overflow",
            "unwrap",
            "none",
            "some",
            "result",
            "called",
            "on",
            "value",
            "at",
            "in",
            "the",
            "a",
            "is",
            "not",
            "was",
            "unavailable",
            "disconnected",
            "render",
            "gpu",
            "dxgi",
            "d3d12",
            "widget",
            "bar",
            "wallpaper",
            "glaze",
            "core",
            "shell",
            "studio",
            "plugins",
            "files",
            "photos",
            "capture",
            "media",
            "tasks",
            "paint",
            "draw",
            "update",
            "run",
        ];
        // Quotes are removed before tokenization; punctuation-bearing tokens never pass.
        let mut quote = None;
        let mut clean = String::new();
        for c in text.chars().take(4096) {
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                    clean.push(' ');
                }
            } else if c == '"' || c == '\'' || c == '`' {
                quote = Some(c);
                clean.push(' ');
            } else {
                clean.push(c);
            }
        }
        let user = std::env::var("USERNAME").unwrap_or_default();
        Self(
            clean
                .split_whitespace()
                .take(96)
                .map(|word| {
                    let word = word
                        .trim_matches(|c: char| matches!(c, ',' | '.' | ':' | '(' | ')' | '!'))
                        .to_ascii_lowercase();
                    if WORDS.contains(&word.as_str()) && !user.eq_ignore_ascii_case(&word) {
                        word
                    } else {
                        "[redacted]".into()
                    }
                })
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct ThreadName(String);
impl From<String> for ThreadName {
    fn from(name: String) -> Self {
        match name.as_str() {
            "main"
            | "health"
            | "audio"
            | "backdrop"
            | "desktop-events"
            | "desktop-menu-hook"
            | "desktop-menu-shell"
            | "desktop-state"
            | "desktop-view"
            | "epoch"
            | "fetch"
            | "files-directory-watch"
            | "files-drive-space"
            | "files-folders"
            | "files-images"
            | "files-operation"
            | "files-preview"
            | "files-sizes"
            | "glass-hover"
            | "glaze-app-styler"
            | "glaze-reports"
            | "glaze-telemetry"
            | "icons"
            | "index-catchup"
            | "index-game"
            | "index-parent"
            | "index-volumes"
            | "integration-action"
            | "jump-list"
            | "launch"
            | "launcher-folder"
            | "media"
            | "native"
            | "native events"
            | "notification-consent"
            | "open"
            | "pick-file"
            | "pipe"
            | "pipe http"
            | "plugins err"
            | "plugins in"
            | "plugins out"
            | "process"
            | "slideshow-decode"
            | "snapshot"
            | "stdin"
            | "studio-history"
            | "toast"
            | "tray"
            | "tray-host"
            | "tray-names"
            | "user-info"
            | "video decode"
            | "widget-data"
            | "window-events"
            | "windows-style"
            | "win-events"
            | "winkey"
            | "ws"
            | "ws send" => Self(name),
            _ => Self("unnamed".into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Frame(String);
impl TryFrom<String> for Frame {
    type Error = &'static str;
    fn try_from(symbol: String) -> Result<Self, Self::Error> {
        // "glaze_apps+0x12ab34": a program or library of ours or of Windows and a place in it.
        // `glaze_desktop::health` never names another.
        let place = |(module, offset): (&str, &str)| {
            (1..=60).contains(&module.len())
                && module.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.".contains(&c))
                && (1..=12).contains(&offset.len())
                && offset.bytes().all(|c| c.is_ascii_hexdigit())
        };
        if matches!(symbol.as_str(), "driver" | "other") || symbol.split_once("+0x").is_some_and(place) {
            Ok(Self(symbol))
        } else {
            Err("not a place in our code")
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "RawSource")]
pub struct Source {
    file: String,
    line: u32,
}
#[derive(Deserialize)]
struct RawSource {
    file: String,
    line: u32,
}
impl From<RawSource> for Source {
    fn from(raw: RawSource) -> Self {
        Self::new(&raw.file, raw.line)
    }
}
impl Source {
    pub(crate) fn new(file: &str, line: u32) -> Self {
        let file = file.replace('\\', "/");
        let relative = file.find("crates/").map(|at| &file[at..]);
        let own = relative.filter(|s| {
            s.contains("/src/")
                && s.ends_with(".rs")
                && !s.contains("..")
                && s.chars().all(|c| c.is_ascii_alphanumeric() || "_-/.".contains(c))
        });
        Self {
            file: own.unwrap_or("external").to_owned(),
            line,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Display {
    pub width: u32,
    pub height: u32,
    pub scale_percent: u32,
    pub refresh_millihz: Option<u32>,
    pub x: i32,
    pub y: i32,
    pub orientation: Orientation,
    pub hdr: Option<bool>,
}

macro_rules! events {
    ($($variant:ident { $($field:ident: $ty:ty),+ $(,)? }),+ $(,)?) => {
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(tag = "event", content = "fields", rename_all = "snake_case")]
        pub enum Event { $($variant { $($field: $ty),+ }),+ }

        #[cfg(test)]
        pub(crate) const SCHEMA: &[(&str, &[&str])] = &[
            $((stringify!($variant), &[$(stringify!($field)),+])),+
        ];
    }
}
events! {
    Install { upgrade: bool },
    Heartbeat { features: Vec<Feature>, widget_count: u32, plugin_count: u32 },
    AppOpened { app: App },
    FeatureUsed { feature: Feature },
    Panic { process: Process, message: Scrubbed, location: Option<Source>, thread: ThreadName, frames: Vec<Frame> },
    Crashed { process: Process, code: u32, stack: Vec<Frame>, seen_by: SeenBy },
    Froze { process: Process, milliseconds: u32, over: bool, stack: Vec<Frame>, seen_by: SeenBy },
    Problem { process: Process, error: bool, source: Source, code: Option<i32> },
    ChildRestarted { process: Process, code: Option<i32> },
    SurfaceFailed { surface: Surface, hresult: i32 },
    DeviceLost { hresult: i32 },
    PluginTrapped { plugin: Plugin },
    ConfigRejected { file: ConfigFile, key_class: KeyClass },
    Displays { display_count: u32, displays: Vec<Display>, primary_index: Option<u32>, gpu_vendor: GpuVendor, gpu_model: u32, moved_widgets: u32, healed_widgets: u32 },
    WidgetHealth { hide_show_count: u32, surface_recreation_count: u32, z_order_fight_count: u32, glass_flip_count: u32, display_rebuild_count: u32, window_seconds: u32, display_count: u32, cause: HealthCause },
}

impl Event {
    pub fn is_error(&self) -> bool {
        // Adding an event requires an explicit decision about which switch authorizes it.
        match self {
            Self::Install { .. }
            | Self::Heartbeat { .. }
            | Self::AppOpened { .. }
            | Self::FeatureUsed { .. }
            | Self::Displays { .. } => false,
            Self::Panic { .. }
            | Self::Crashed { .. }
            | Self::Froze { .. }
            | Self::Problem { .. }
            | Self::ChildRestarted { .. }
            | Self::SurfaceFailed { .. }
            | Self::DeviceLost { .. }
            | Self::PluginTrapped { .. }
            | Self::ConfigRejected { .. }
            | Self::WidgetHealth { .. } => true,
        }
    }
    pub(crate) fn allowed(&self, privacy: glaze_config::PrivacyConfig) -> bool {
        if self.is_error() {
            privacy.shares_errors()
        } else {
            privacy.shares_usage()
        }
    }
}
