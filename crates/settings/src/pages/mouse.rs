//! The mouse and the touchpad, all through `SystemParametersInfo`.
use crate::{
    app::App,
    pages,
    setting::{Group, Kind, Setting},
    spi, ui,
};
use anyhow::{Context, Result};
use glaze_app::glaze_ui::icons::Icon;
use windows::Win32::UI::{Input::KeyboardAndMouse::GetDoubleClickTime, WindowsAndMessaging::*};

const LINES: [u32; 9] = [1, 2, 3, 4, 5, 6, 10, 15, u32::MAX];
const LINE_NAMES: &[&str] =
    &["1 line", "2 lines", "3 lines", "4 lines", "5 lines", "6 lines", "10 lines", "15 lines", "A whole page"];
/// Windows' own steps for a double click, in milliseconds.
const DOUBLE: (u32, u32) = (200, 900);

pub const GROUPS: &[Group] = &[
    Group {
        title: "Pointer",
        settings: &[
            Setting {
                id: "mouse-speed",
                label: "Pointer speed",
                detail: "",
                words: "mouse sensitivity cursor fast slow dpi",
                kind: Kind::Level(
                    || spi::number(SPI_GETMOUSESPEED).map(|speed| spi::share(speed, 1, 20)),
                    |level| spi::set_second(SPI_SETMOUSESPEED, spi::along(level, 1, 20)),
                    19,
                ),
            },
            Setting {
                id: "mouse-precision",
                label: "Enhance pointer precision",
                detail: "Fast movements go further than slow ones. Many people turn it off for games.",
                words: "mouse acceleration gaming",
                kind: Kind::Switch(
                    || spi::get(SPI_GETMOUSE, 0, [0u32; 3]).map(|speeds| speeds[2] != 0),
                    |on| spi::set(SPI_SETMOUSE, 0, if on { [6u32, 10, 1] } else { [0; 3] }),
                ),
            },
            Setting {
                id: "mouse-find",
                label: "Show the pointer when Ctrl is pressed",
                detail: "",
                words: "locate find cursor sonar circle",
                kind: Kind::Switch(|| spi::on(SPI_GETMOUSESONAR), |on| spi::set_second(SPI_SETMOUSESONAR, on.into())),
            },
            Setting {
                id: "mouse-hide",
                label: "Hide the pointer while typing",
                detail: "",
                words: "cursor vanish",
                kind: Kind::Switch(|| spi::on(SPI_GETMOUSEVANISH), |on| spi::set_second(SPI_SETMOUSEVANISH, on.into())),
            },
            Setting {
                id: "mouse-snap",
                label: "Move the pointer to the main button of a dialog",
                detail: "",
                words: "snap to default button",
                kind: Kind::Switch(
                    || spi::on(SPI_GETSNAPTODEFBUTTON),
                    |on| spi::set_first(SPI_SETSNAPTODEFBUTTON, on.into()),
                ),
            },
        ],
    },
    Group {
        title: "Buttons",
        settings: &[
            Setting {
                id: "mouse-main",
                label: "Main button",
                detail: "",
                words: "left handed right swap primary click",
                kind: Kind::Choice(
                    &["Left", "Right"],
                    // SAFETY: a plain query.
                    || Some((unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0).into()),
                    |at| spi::set_first(SPI_SETMOUSEBUTTONSWAP, at as u32),
                ),
            },
            Setting {
                id: "mouse-double",
                label: "Double-click speed",
                detail: "",
                words: "click fast slow",
                kind: Kind::Level(
                    // SAFETY: a plain query.
                    || Some(1.0 - spi::share(unsafe { GetDoubleClickTime() }, DOUBLE.0, DOUBLE.1)),
                    |level| spi::set_first(SPI_SETDOUBLECLICKTIME, spi::along(1.0 - level, DOUBLE.0, DOUBLE.1)),
                    14,
                ),
            },
            Setting {
                id: "mouse-lock",
                label: "Drag without holding the button",
                detail: "Hold it for a moment to pick something up, and click again to let go.",
                words: "click lock clicklock",
                kind: Kind::Switch(
                    || spi::on(SPI_GETMOUSECLICKLOCK),
                    |on| spi::set_second(SPI_SETMOUSECLICKLOCK, on.into()),
                ),
            },
        ],
    },
    Group {
        title: "Wheel",
        settings: &[
            Setting {
                id: "mouse-lines",
                label: "One turn of the wheel moves",
                detail: "",
                words: "scroll lines speed page",
                kind: Kind::Choice(
                    LINE_NAMES,
                    || spi::number(SPI_GETWHEELSCROLLLINES).map(|lines| pages::nearest(&LINES, lines)),
                    |at| spi::set_first(SPI_SETWHEELSCROLLLINES, LINES[at]),
                ),
            },
            Setting {
                id: "mouse-hover",
                label: "Scroll the window under the pointer",
                detail: "Even when another window is in front.",
                words: "inactive windows hover wheel",
                kind: Kind::Switch(
                    || spi::number(SPI_GETMOUSEWHEELROUTING).map(|to| to == MOUSEWHEEL_ROUTING_MOUSE_POS),
                    |on| spi::set_second(SPI_SETMOUSEWHEELROUTING, if on { MOUSEWHEEL_ROUTING_MOUSE_POS } else { 0 }),
                ),
            },
        ],
    },
    Group {
        title: "Touchpad",
        settings: &[
            Setting {
                id: "touchpad-speed",
                label: "Touchpad speed",
                detail: "",
                words: "trackpad sensitivity",
                kind: Kind::Level(
                    || Touchpad::read().map(|pad| spi::share(pad.speed, 1, 20)),
                    |level| Touchpad::change(|pad| pad.speed = spi::along(level, 1, 20)),
                    19,
                ),
            },
            Setting {
                id: "touchpad-tap",
                label: "Tap to click",
                detail: "",
                words: "trackpad touch",
                kind: Kind::Switch(|| Touchpad::has(TAP), |on| Touchpad::put(TAP, on)),
            },
            Setting {
                id: "touchpad-drag",
                label: "Tap twice and move to drag",
                detail: "",
                words: "trackpad multi-select",
                kind: Kind::Switch(|| Touchpad::has(TAP_AND_DRAG), |on| Touchpad::put(TAP_AND_DRAG, on)),
            },
            Setting {
                id: "touchpad-two",
                label: "Tap with two fingers to right-click",
                detail: "",
                words: "trackpad secondary",
                kind: Kind::Switch(|| Touchpad::has(TWO_FINGERS), |on| Touchpad::put(TWO_FINGERS, on)),
            },
            Setting {
                id: "touchpad-scroll",
                label: "Scroll with two fingers",
                detail: "",
                words: "trackpad pan",
                kind: Kind::Switch(|| Touchpad::has(PAN), |on| Touchpad::put(PAN, on)),
            },
            Setting {
                id: "touchpad-natural",
                label: "Content follows the fingers",
                detail: "Off, it goes the other way, as with a wheel.",
                words: "trackpad natural scrolling direction reverse",
                kind: Kind::Switch(
                    || Touchpad::has(REVERSED).map(|reversed| !reversed),
                    |on| Touchpad::put(REVERSED, !on),
                ),
            },
            Setting {
                id: "touchpad-zoom",
                label: "Pinch to zoom",
                detail: "",
                words: "trackpad",
                kind: Kind::Switch(|| Touchpad::has(ZOOM), |on| Touchpad::put(ZOOM, on)),
            },
            Setting {
                id: "touchpad-mouse",
                label: "Keep the touchpad on with a mouse connected",
                detail: "",
                words: "trackpad disable",
                kind: Kind::Switch(|| Touchpad::has(WITH_MOUSE), |on| Touchpad::put(WITH_MOUSE, on)),
            },
        ],
    },
];

const MOUSEWHEEL_ROUTING_MOUSE_POS: u32 = 2;

/// `TOUCHPAD_PARAMETERS_V1` of winuser.h (Windows 11 24H2), which the bindings don't have yet.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Touchpad {
    version: u32,
    contacts: u32,
    legacy: i32,
    /// What there is.
    status: u32,
    /// What the person chose.
    chosen: u32,
    sensitivity: i32,
    speed: u32,
    feedback: u32,
    force: u32,
    zone: [u32; 2],
}
const GET_TOUCHPAD: SYSTEM_PARAMETERS_INFO_ACTION = SYSTEM_PARAMETERS_INFO_ACTION(0xAE);
const SET_TOUCHPAD: SYSTEM_PARAMETERS_INFO_ACTION = SYSTEM_PARAMETERS_INFO_ACTION(0xAF);
const PRESENT: u32 = 1;
const WITH_MOUSE: u32 = 1;
const TAP: u32 = 1 << 2;
const TAP_AND_DRAG: u32 = 1 << 3;
const TWO_FINGERS: u32 = 1 << 4;
const PAN: u32 = 1 << 7;
const ZOOM: u32 = 1 << 8;
const REVERSED: u32 = 1 << 9;

impl Touchpad {
    const SIZE: u32 = size_of::<Self>() as u32;
    /// `None` without a touchpad, or on a Windows too old to say.
    fn read() -> Option<Self> {
        spi::get(GET_TOUCHPAD, Self::SIZE, Self { version: 1, ..Self::default() }).filter(|pad| pad.status & PRESENT != 0)
    }
    fn has(bit: u32) -> Option<bool> {
        Self::read().map(|pad| pad.chosen & bit != 0)
    }
    fn change(with: impl FnOnce(&mut Self)) -> Result<()> {
        let mut pad = Self::read().context("This PC has no touchpad that Windows can set.")?;
        with(&mut pad);
        spi::set(SET_TOUCHPAD, Self::SIZE, pad)
    }
    fn put(bit: u32, on: bool) -> Result<()> {
        Self::change(|pad| if on { pad.chosen |= bit } else { pad.chosen &= !bit })
    }
}

pub fn view(app: &App) -> Vec<ui::V> {
    let mut parts: Vec<_> = ui::groups(app, GROUPS).collect();
    parts.extend(ui::group(
        "",
        [ui::Row::new("How the pointer looks")
            .detail("Its style, size and color are part of your theme, in Studio.")
            .icon(Icon::Palette)
            .link(app, Icon::ChevronRight, |_| pages::studio())],
    ));
    parts
}
