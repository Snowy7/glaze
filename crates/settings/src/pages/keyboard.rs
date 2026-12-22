//! Typing: how keys repeat, and the layouts to type with.
use crate::{
    app::App,
    pages,
    reg::{self, Flag, Hive},
    setting::{Group, Kind, Setting},
    spi, ui,
};
use glaze_app::glaze_ui::icons::Icon;
use glaze_bars::flyouts::language::{self, Layout};
use windows::Win32::UI::WindowsAndMessaging::*;

const INPUT: &str = r"Software\Microsoft\Input\Settings";
/// The text cursor's rhythm, in milliseconds.
const BLINK: (u32, u32) = (200, 1200);

pub const GROUPS: &[Group] = &[
    Group {
        title: "Holding a key",
        settings: &[
            Setting {
                id: "key-delay",
                label: "Starts to repeat after",
                detail: "",
                words: "repeat delay hold",
                kind: Kind::Choice(
                    &["A very short time", "A short time", "A longer time", "A long time"],
                    || spi::number(SPI_GETKEYBOARDDELAY).map(|delay| delay as usize),
                    |at| spi::set_first(SPI_SETKEYBOARDDELAY, at as u32),
                ),
            },
            Setting {
                id: "key-speed",
                label: "Repeats this fast",
                detail: "",
                words: "repeat rate speed",
                kind: Kind::Level(
                    || spi::number(SPI_GETKEYBOARDSPEED).map(|speed| spi::share(speed, 0, 31)),
                    |level| spi::set_first(SPI_SETKEYBOARDSPEED, spi::along(level, 0, 31)),
                    31,
                ),
            },
            Setting {
                id: "caret-blink",
                label: "The text cursor blinks this fast",
                detail: "",
                words: "caret blink rate",
                kind: Kind::Level(
                    || {
                        let saved = reg::text(Hive::User, r"Control Panel\Desktop", "CursorBlinkRate")?;
                        let time = saved.parse().ok()?;
                        Some(1.0 - spi::share(time, BLINK.0, BLINK.1))
                    },
                    |level| {
                        let time = spi::along(1.0 - level, BLINK.0, BLINK.1);
                        // SAFETY: a plain call. It lasts until signing out, so the value is kept too.
                        unsafe { SetCaretBlinkTime(time) }?;
                        reg::set_text(Hive::User, r"Control Panel\Desktop", "CursorBlinkRate", &time.to_string())
                    },
                    10,
                ),
            },
        ],
    },
    Group {
        title: "While typing",
        settings: &[
            Setting {
                id: "text-suggestions",
                label: "Suggest words",
                detail: "In Windows’ own apps and a few others.",
                words: "text prediction autocomplete",
                kind: Kind::Flag(Flag::new(INPUT, "EnableHwkbTextPrediction", false)),
            },
            Setting {
                id: "autocorrect",
                label: "Correct misspelled words",
                detail: "",
                words: "autocorrect spelling",
                kind: Kind::Flag(Flag::new(INPUT, "EnableHwkbAutocorrection2", false)),
            },
        ],
    },
];

#[derive(Clone, Default)]
pub struct Layouts {
    used: Vec<Layout>,
    /// The ones Windows could add.
    spare: Vec<(String, String)>,
}

fn read() -> Layouts {
    let used = language::layouts();
    Layouts { spare: language::spare(&used).into_iter().map(|layout| (layout.id, layout.name)).collect(), used }
}

pub fn load(app: &mut App) {
    app.read("layouts", read, |app, found| app.state.layouts = found);
}

pub fn view(app: &App) -> Vec<ui::V> {
    let Layouts { used, spare } = &app.state.layouts;
    let mut rows: Vec<_> = used
        .iter()
        .map(|layout| {
            let row = ui::Row::new(layout.language.clone())
                .key(format!("layout/{}", layout.id))
                .detail(layout.layout.clone())
                .icon(Icon::Keyboard);
            // Windows keeps one, and so do we.
            if used.len() < 2 {
                return row.plain(app);
            }
            let layout = layout.clone();
            row.button(app, "Remove", move |app| {
                let layout = layout.clone();
                app.change("layout", move || language::uninstall(&layout).map_err(anyhow::Error::msg));
            })
        })
        .collect();
    rows.extend(ui::finder(app, "Add a keyboard", "Switch between them with Win + Space.", "Add…", "Language or layout", spare, |app, id| {
        let id = id.to_owned();
        app.change("layout", move || language::install(&id).map_err(anyhow::Error::msg));
    }));
    let mut parts: Vec<_> = ui::groups(app, GROUPS).collect();
    parts.splice(0..0, ui::group("Keyboards", rows));
    parts.extend(ui::group(
        "",
        [ui::Row::new("Sticky keys, filter keys and other help with typing")
            .icon(Icon::Accessibility)
            .link(app, Icon::ChevronRight, |app| app.go(pages::Page::Access))],
    ));
    parts
}
