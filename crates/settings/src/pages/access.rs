//! Help with seeing, hearing and typing.
use crate::{
    app::App,
    pages,
    reg::Flag,
    setting::{Group, Kind, Setting},
    spi, ui,
};
use anyhow::Result;
use glaze_app::glaze_ui::icons::Icon;
use windows::Win32::UI::{Accessibility::*, WindowsAndMessaging::*};

const CARET: [u32; 5] = [1, 2, 3, 5, 10];
const TRAILS: [u32; 4] = [0, 3, 5, 7];

pub const GROUPS: &[Group] = &[
    Group {
        title: "Seeing",
        settings: &[
            Setting {
                id: "animations",
                label: "Animations",
                detail: "Off, windows and menus appear at once, in Glaze too.",
                words: "motion reduce effects transitions",
                kind: Kind::Switch(
                    || spi::on(SPI_GETCLIENTAREAANIMATION),
                    |on| spi::set_second(SPI_SETCLIENTAREAANIMATION, on.into()),
                ),
            },
            Setting {
                id: "transparency",
                label: "See-through surfaces in Windows' own apps",
                detail: "",
                words: "transparency effects acrylic mica blur",
                kind: Kind::Flag(Flag::new(
                    r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                    "EnableTransparency",
                    true,
                )),
            },
            Setting {
                id: "scrollbars",
                label: "Always show scroll bars",
                detail: "",
                words: "hide automatically",
                kind: Kind::Flag(Flag {
                    key: r"Control Panel\Accessibility",
                    name: "DynamicScrollbars",
                    on: 0,
                    off: 1,
                    unset: false,
                }),
            },
            Setting {
                id: "caret-width",
                label: "Width of the text cursor",
                detail: "",
                words: "caret thickness insertion point",
                kind: Kind::Choice(
                    &["1 px", "2 px", "3 px", "5 px", "10 px"],
                    || spi::number(SPI_GETCARETWIDTH).map(|width| pages::nearest(&CARET, width)),
                    |at| spi::set_second(SPI_SETCARETWIDTH, CARET[at]),
                ),
            },
            Setting {
                id: "pointer-trails",
                label: "Pointer trails",
                detail: "",
                words: "mouse cursor tail",
                kind: Kind::Choice(
                    &["Off", "Short", "Medium", "Long"],
                    || spi::number(SPI_GETMOUSETRAILS).map(|trails| pages::nearest(&TRAILS, trails)),
                    |at| spi::set_first(SPI_SETMOUSETRAILS, TRAILS[at]),
                ),
            },
        ],
    },
    Group {
        title: "Hearing",
        settings: &[Setting {
            id: "sound-flash",
            label: "Flash the screen when a sound plays",
            detail: "For the sounds Windows makes itself.",
            words: "visual alerts sentry deaf",
            kind: Kind::Switch(
                || sentry().map(|flash| flash.dwFlags.0 & SSF_SOUNDSENTRYON.0 != 0),
                |on| match sentry() {
                    Some(mut flash) => {
                        put(&mut flash.dwFlags.0, SSF_SOUNDSENTRYON.0, on);
                        flash.iWindowsEffect = SSWF_DISPLAY;
                        spi::set(SPI_SETSOUNDSENTRY, flash.cbSize, flash)
                    }
                    None => Ok(()),
                },
            ),
        }],
    },
    Group {
        title: "Typing",
        settings: &[
            Setting {
                id: "sticky-keys",
                label: "Sticky keys",
                detail: "Press the keys of a shortcut one after another instead of together.",
                words: "modifier shift ctrl alt",
                kind: Kind::Switch(|| sticky(SKF_STICKYKEYSON), |on| set_sticky(SKF_STICKYKEYSON, on)),
            },
            Setting {
                id: "sticky-shortcut",
                label: "Pressing Shift five times turns sticky keys on",
                detail: "Turn it off if games or typing set it off by accident.",
                words: "popup shortcut annoying gaming",
                kind: Kind::Switch(|| sticky(SKF_HOTKEYACTIVE), |on| set_sticky(SKF_HOTKEYACTIVE, on)),
            },
            Setting {
                id: "filter-keys",
                label: "Filter keys",
                detail: "Ignore keys pressed very briefly or again and again.",
                words: "slow repeat bounce",
                kind: Kind::Switch(
                    || filter().map(|keys| keys.dwFlags & FKF_FILTERKEYSON != 0),
                    |on| match filter() {
                        Some(mut keys) => {
                            put(&mut keys.dwFlags, FKF_FILTERKEYSON, on);
                            spi::set(SPI_SETFILTERKEYS, keys.cbSize, keys)
                        }
                        None => Ok(()),
                    },
                ),
            },
            Setting {
                id: "toggle-keys",
                label: "Play a sound for Caps Lock, Num Lock and Scroll Lock",
                detail: "",
                words: "toggle keys beep",
                kind: Kind::Switch(
                    || toggle().map(|keys| keys.dwFlags & TKF_TOGGLEKEYSON != 0),
                    |on| match toggle() {
                        Some(mut keys) => {
                            put(&mut keys.dwFlags, TKF_TOGGLEKEYSON, on);
                            spi::set(SPI_SETTOGGLEKEYS, keys.cbSize, keys)
                        }
                        None => Ok(()),
                    },
                ),
            },
            Setting {
                id: "key-cues",
                label: "Underline the letters that open menus",
                detail: "",
                words: "access keys keyboard cues alt",
                kind: Kind::Switch(|| spi::on(SPI_GETKEYBOARDCUES), |on| spi::set_second(SPI_SETKEYBOARDCUES, on.into())),
            },
        ],
    },
];

fn put(flags: &mut u32, bit: u32, on: bool) {
    if on { *flags |= bit } else { *flags &= !bit }
}

fn sentry() -> Option<SOUNDSENTRYW> {
    let size = size_of::<SOUNDSENTRYW>() as u32;
    spi::get(SPI_GETSOUNDSENTRY, size, SOUNDSENTRYW { cbSize: size, ..Default::default() })
}
fn sticky_keys() -> Option<STICKYKEYS> {
    let size = size_of::<STICKYKEYS>() as u32;
    spi::get(SPI_GETSTICKYKEYS, size, STICKYKEYS { cbSize: size, ..Default::default() })
}
fn sticky(bit: STICKYKEYS_FLAGS) -> Option<bool> {
    sticky_keys().map(|keys| keys.dwFlags.0 & bit.0 != 0)
}
fn set_sticky(bit: STICKYKEYS_FLAGS, on: bool) -> Result<()> {
    let Some(mut keys) = sticky_keys() else { return Ok(()) };
    put(&mut keys.dwFlags.0, bit.0, on);
    spi::set(SPI_SETSTICKYKEYS, keys.cbSize, keys)
}
fn filter() -> Option<FILTERKEYS> {
    let size = size_of::<FILTERKEYS>() as u32;
    spi::get(SPI_GETFILTERKEYS, size, FILTERKEYS { cbSize: size, ..Default::default() })
}
fn toggle() -> Option<TOGGLEKEYS> {
    let size = size_of::<TOGGLEKEYS>() as u32;
    spi::get(SPI_GETTOGGLEKEYS, size, TOGGLEKEYS { cbSize: size, ..Default::default() })
}

pub fn view(app: &App) -> Vec<ui::V> {
    let mut parts: Vec<_> = ui::groups(app, GROUPS).collect();
    let tool = |label: &str, detail: &str, glyph, exe: &'static str| {
        ui::Row::new(label.to_owned()).detail(detail.to_owned()).icon(glyph).button(app, "Open", move |app| {
            app.window.modal(move |owner| ui::shell_open(owner, exe, ""));
        })
    };
    parts.extend(ui::group(
        "Tools",
        [
            tool("Magnifier", "Win + Plus, and Win + Escape to close it", Icon::Search, "magnify.exe"),
            tool("Narrator", "Reads the screen aloud: Win + Ctrl + Enter", Icon::Speaker, "narrator.exe"),
            tool("On-screen keyboard", "Win + Ctrl + O", Icon::Keyboard, "osk.exe"),
        ],
    ));
    parts.extend(ui::group(
        "",
        [
            ui::windows(app, "Text size", "Makes the text of Windows and many apps larger", "easeofaccess-display"),
            ui::windows(app, "Contrast themes and color filters", "", "easeofaccess-highcontrast"),
            ui::windows(app, "Live captions and voice access", "", "easeofaccess-closedcaptioning"),
        ],
    ));
    parts
}
