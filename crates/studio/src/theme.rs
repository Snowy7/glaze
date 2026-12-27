//! Studio's look: the person's Glaze theme on Studio's planes, a Windows contrast theme mapped
//! onto system colours, Windows' text size, and the icon glyphs (Segoe Fluent Icons).

use crate::docs::{DocId, Docs};
use crate::panel::tokens;
use glaze_bars::BarsConfig;
use glaze_config::Config;
use glaze_ui::controls::{Palette, Type};
use glaze_ui::{Rgba, Scheme};
use serde_json::Value;
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::w;

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub palette: Palette,
    pub ty: Type,
    /// The machine's own families, for when the theme names none.
    fonts: Type,
    /// The blur under the window, when the theme is glass.
    pub glass: Option<glaze_ui::GlassMaterial>,
    /// A Windows contrast theme is on: previews keep their colours inside a 1 px outline.
    pub contrast: bool,
}

/// Coalesce requests while a wallpaper is loading. Only the worker touches its files.
#[derive(Default)]
pub struct Resolver {
    send: Option<std::sync::mpsc::Sender<Inputs>>,
    previous: Option<(Value, Value, Option<String>)>,
    pub revision: u64,
    files: u64,
    /// A first answer is here.
    pub answered: bool,
}

struct Inputs {
    revision: u64,
    files: u64,
    config: Value,
    bars: Value,
    appearance: Option<String>,
}

impl Resolver {
    pub fn request(&mut self, docs: &Docs, theme: &Theme, inbox: std::sync::mpsc::Sender<crate::app::Msg>, thread: u32, reload: bool, force: bool) {
        let raw = &docs.doc(DocId::Config).raw;
        let mut config = serde_json::json!({});
        for key in ["look", "theme"] {
            if let Some(value) = raw.get(key) { config[key] = value.clone(); }
        }
        let bars = &docs.doc(DocId::Bars).raw;
        let appearance = docs.get(DocId::Studio, "/appearance").and_then(Value::as_str).map(str::to_owned);
        if !force && self.previous.as_ref().is_some_and(|(c, b, a)| c == &config && b == bars && a == &appearance) {
            return;
        }
        self.previous = Some((config.clone(), bars.clone(), appearance.clone()));
        self.revision += 1;
        self.files += u64::from(reload);
        let send = self.send.get_or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::channel::<Inputs>();
            let fonts = theme.fonts.clone();
            std::thread::spawn(move || {
                let mut cached = None;
                let mut wallpaper = None;
                let mut _external = None;
                while let Ok(mut input) = rx.recv() {
                    for newer in rx.try_iter() { input = newer; }
                    let config = Config::parse(&input.config.to_string()).unwrap_or_default();
                    let key = (input.files, config.theme.clone());
                    if cached.as_ref() != Some(&key) {
                        let dir = glaze_theme::locate(Some(&config.theme)).ok();
                        _external = dir.as_ref().and_then(|dir| {
                            // The regular watcher already covers user themes.
                            if dir.parent() == glaze_config::user_themes_dir().ok().as_deref() { return None; }
                            let tx = inbox.clone();
                            let name = config.theme.clone();
                            let folder = dir.clone();
                            glaze_ui::FileWatch::new(&dir.join(glaze_theme::MANIFEST), move || {
                                let (name, folder) = (name.clone(), folder.clone());
                                let _ = tx.send(crate::app::Msg::Finished(Box::new(move |app| {
                                    if crate::app::theme_name(&app.docs).as_deref().unwrap_or(glaze_theme::DEFAULT_THEME) == name {
                                        app.refresh_themes(&[folder]);
                                    }
                                })));
                                crate::wake(thread);
                            }).ok()
                        });
                        wallpaper = dir.and_then(|dir| glaze_theme::LoadedTheme::load(dir).ok());
                        cached = Some(key);
                    }
                    let bars = BarsConfig::parse(&input.bars.to_string()).unwrap_or_default();
                    let theme = Theme::resolve(fonts.clone(), &config, &bars, input.appearance.as_deref(), wallpaper.as_ref());
                    if inbox.send(crate::app::Msg::Resolved(input.revision, Box::new(theme))).is_err() { break; }
                    crate::wake(thread);
                }
            });
            tx
        });
        let _ = send.send(Inputs {
            revision: self.revision,
            files: self.files,
            config, bars: bars.clone(), appearance,
        });
    }
}

impl Theme {
    pub fn initial(docs: &Docs, fonts: Type) -> Self {
        let dark = match docs.get(DocId::Studio, "/appearance").and_then(Value::as_str) {
            Some("light") => false,
            Some("dark") => true,
            _ => !windows_light(),
        };
        let contrast = contrast();
        let mut ty = fonts.clone();
        ty.text_scale = text_scale();
        Self { contrast: contrast.is_some(), palette: contrast.unwrap_or_else(|| tokens::palette(dark)), ty, fonts, glass: None }
    }

    fn resolve(fonts: Type, config: &Config, bars: &BarsConfig, appearance: Option<&str>, wallpaper: Option<&glaze_theme::LoadedTheme>) -> Self {
        let mut ty = fonts.clone();
        ty.text_scale = text_scale();
        if let Some(palette) = contrast() {
            return Self { palette, ty, fonts, glass: None, contrast: true };
        }
        let scheme = match appearance {
            Some("light") => Some(Scheme::Light),
            Some("dark") => Some(Scheme::Dark),
            _ => None,
        };
        let look = glaze_app::look::resolve_with(config, bars, scheme, wallpaper);
        // Studio measured the kit's own family with the right optical sizes; take only another one.
        if !look.font.family.starts_with("Segoe UI Variable") {
            ty.text = look.font.family.clone();
            ty.display = look.font.family.clone();
        }
        ty.text_scale = (ty.text_scale * config.look.text.size.unwrap_or(1.0)).clamp(1.0, 2.25);
        Self { palette: tokens::themed(&look), ty, fonts, glass: look.glass, contrast: false }
    }

    /// A fixed look for golden images: no machine settings.
    #[cfg(test)]
    pub fn fixed(dark: bool, text: &glaze_ui::Text) -> Self {
        let ty = Type::new(text);
        Self { palette: tokens::palette(dark), fonts: ty.clone(), ty, glass: None, contrast: false }
    }
}

fn dword(key: windows::core::PCWSTR, name: windows::core::PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    // SAFETY: a DWORD read into a local of the stated size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(value)
}

/// Apps use the light theme (Settings › Personalization › Colors).
pub fn windows_light() -> bool {
    dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("AppsUseLightTheme"),
    )
    .is_none_or(|v| v != 0)
}

/// Windows' text size (Accessibility › Text size), 1..=2.25.
fn text_scale() -> f32 {
    dword(w!("Software\\Microsoft\\Accessibility"), w!("TextScaleFactor"))
        .map_or(1.0, |v| (v as f32 / 100.0).clamp(1.0, 2.25))
}

/// The tokens of an active contrast theme, from its system colours.
fn contrast() -> Option<Palette> {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: a documented query into a sized local struct.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&raw mut hc).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if ok.is_err() || !hc.dwFlags.contains(HCF_HIGHCONTRASTON) {
        return None;
    }
    let sys = |index| {
        // SAFETY: a system colour query.
        let c = unsafe { GetSysColor(index) };
        Rgba::rgb8([c as u8, (c >> 8) as u8, (c >> 16) as u8], 1.0)
    };
    Some(Palette::contrast(
        sys(COLOR_WINDOW),
        sys(COLOR_WINDOWTEXT),
        sys(COLOR_HIGHLIGHT),
        sys(COLOR_GRAYTEXT),
        sys(COLOR_BTNFACE),
    ))
}

/// The icons used across Studio: the kit's vectors, and Segoe Fluent Icons for the caption
/// buttons (Windows' own).
pub mod glyph {
    use glaze_ui::controls::Glyph;
    use glaze_ui::icons::Icon;

    const fn i(icon: Icon) -> Glyph {
        Glyph::Icon(icon)
    }

    pub const HOME: Glyph = i(Icon::Home);
    pub const WALLPAPERS: Glyph = i(Icon::Photo);
    pub const LOOK: Glyph = i(Icon::Palette);
    pub const THEMES: Glyph = i(Icon::Layers);
    pub const COLOR: Glyph = i(Icon::Droplet);
    pub const WIDGETS: Glyph = i(Icon::Apps);
    pub const BARS: Glyph = i(Icon::PanelTop);
    pub const INTEGRATIONS: Glyph = i(Icon::Plug);
    pub const SETTINGS: Glyph = i(Icon::Settings);
    pub const SEARCH: Glyph = i(Icon::Search);
    pub const MINIMIZE: Glyph = Glyph::Font('\u{E921}');
    pub const MAXIMIZE: Glyph = Glyph::Font('\u{E922}');
    pub const RESTORE: Glyph = Glyph::Font('\u{E923}');
    pub const CLOSE: Glyph = i(Icon::Close);
    pub const CAPTION_CLOSE: Glyph = Glyph::Font('\u{E8BB}');
    pub const UNDO: Glyph = i(Icon::Undo);
    pub const REDO: Glyph = i(Icon::Redo);
    pub const EYE: Glyph = i(Icon::Eye);
    pub const PAUSE: Glyph = i(Icon::Pause);
    pub const PLAY: Glyph = i(Icon::Play);
    pub const RESET: Glyph = i(Icon::Refresh);
    pub const ADD: Glyph = i(Icon::Add);
    pub const CHECK: Glyph = i(Icon::Check);
    pub const CHEVRON_RIGHT: Glyph = i(Icon::ChevronRight);
    pub const CHEVRON_LEFT: Glyph = i(Icon::ChevronLeft);
    pub const CHEVRON_DOWN: Glyph = i(Icon::ChevronDown);
    pub const ALERT: Glyph = i(Icon::Warning);
    pub const ROTATE: Glyph = i(Icon::Repeat);
    pub const INFO: Glyph = i(Icon::Info);
    pub const COPY: Glyph = i(Icon::Copy);
    pub const DELETE: Glyph = i(Icon::Delete);
    pub const FOLDER: Glyph = i(Icon::Folder);
    pub const FILE: Glyph = i(Icon::File);
    pub const APP: Glyph = i(Icon::Window);
    pub const MONITOR: Glyph = i(Icon::Desktop);
    pub const MOVE: Glyph = i(Icon::Move);
    pub const GRIP: Glyph = i(Icon::Grip);
    pub const CLOCK: Glyph = i(Icon::Clock);
    pub const CALENDAR: Glyph = i(Icon::Calendar);
    pub const MUSIC: Glyph = i(Icon::Music);
    pub const BELL: Glyph = i(Icon::Bell);
    pub const CLOUD: Glyph = i(Icon::Cloud);
    pub const KEYBOARD: Glyph = i(Icon::Keyboard);
    pub const GAUGE: Glyph = i(Icon::Gauge);
    pub const WRENCH: Glyph = i(Icon::Wrench);
    pub const DESKTOP: Glyph = i(Icon::Desktop);
    pub const SLIDERS: Glyph = i(Icon::Controls);
    pub const PLACE: Glyph = i(Icon::Location);
    pub const IMAGE: Glyph = i(Icon::Photo);
    pub const VIDEO: Glyph = i(Icon::Video);
    pub const SHADER: Glyph = i(Icon::Sparkles);
    pub const SCENE: Glyph = i(Icon::Package);
    pub const LAYERS: Glyph = i(Icon::Layers);
    pub const SOUND: Glyph = i(Icon::Volume(3));
    pub const START: Glyph = i(Icon::Apps);
    pub const POWER: Glyph = i(Icon::Power);
    pub const WIFI: Glyph = i(Icon::Wifi(3));
    pub const BATTERY: Glyph = i(Icon::Battery(7));
    pub const NOTES: Glyph = i(Icon::Notes);
    pub const TODO: Glyph = i(Icon::Tasks);
    pub const WEATHER: Glyph = i(Icon::CloudSun);
    pub const CHIP: Glyph = i(Icon::Cpu);
    pub const TIMER: Glyph = i(Icon::Timer);
    pub const QUOTE: Glyph = i(Icon::Quote);
    pub const RSS: Glyph = i(Icon::Feed);
    pub const COIN: Glyph = i(Icon::Activity);
    pub const HEATMAP: Glyph = i(Icon::Grid);
    pub const PHOTO: Glyph = i(Icon::Photo);
    pub const TOGGLES: Glyph = i(Icon::Toggle);
    pub const LAUNCH: Glyph = i(Icon::Rocket);
    pub const STAR: Glyph = i(Icon::Star);
    pub const EDIT: Glyph = i(Icon::Edit);
}
