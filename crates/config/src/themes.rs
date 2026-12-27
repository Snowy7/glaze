//! The ready-made themes: whole looks with a palette, a glass and a shape, and the wallpaper each
//! was made for. Studio shows them as cards (its `panel/themes.rs`) and the launcher lists them.
//!
//! The named palettes are their projects' own published colors (a title bar or line shade is
//! derived where a palette has none); THIRD-PARTY-NOTICES.md lists their licenses.

use crate::look::{Apps, Scheme, ShapeLook, Style, TextLook, WindowsLayer};
use crate::{Backdrop, Color, Corners, Look, Paint};

/// Colors are `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub style: Style,
    /// Bars, widgets, menus and windows; their title bars; their lines; their text.
    pub surface: u32,
    pub title: u32,
    pub line: u32,
    pub text: u32,
    pub accent: u32,
    /// Other colors of the palette, for the card's picture and Windows Terminal.
    pub more: [u32; 4],
    pub clarity: f32,
    pub corners: f32,
    /// The wallpaper it was made for, by id. Empty keeps the one on the desktop.
    pub wallpaper: &'static str,
}

#[rustfmt::skip]
const fn theme(
    id: &'static str, name: &'static str, style: Style, [surface, title, line, text]: [u32; 4], accent: u32,
    more: [u32; 4], (clarity, corners): (f32, f32), wallpaper: &'static str,
) -> Theme {
    Theme { id, name, style, surface, title, line, text, accent, more, clarity, corners, wallpaper }
}

use Style::{Fluent, Liquid, Mono, Oneui, Solid};

#[rustfmt::skip]
pub static THEMES: [Theme; 30] = [
    theme("clear-night", "Clear Night", Liquid, [0x1c2230, 0x151a25, 0x3a4358, 0xeef2f8], 0x9db8ff, [0xf0b48a, 0x8fd0c8, 0xc9a7e8, 0x7f9cc8], (0.5, 22.0), "high-peak-night"),
    theme("clear-day", "Clear Day", Liquid, [0xf4f8fc, 0xe6eef7, 0xc4d2e2, 0x1b2733], 0x0a6fd6, [0xf2b33d, 0x2aa58a, 0xe0675c, 0x7a6ae0], (0.4, 22.0), "low-poly-lake"),
    theme("catppuccin-mocha", "Catppuccin Mocha", Oneui, [0x1e1e2e, 0x181825, 0x45475a, 0xcdd6f4], 0xcba6f7, [0xf38ba8, 0xfab387, 0xa6e3a1, 0x89b4fa], (0.2, 20.0), "waterfall-dusk"),
    theme("tokyo-night", "Tokyo Night", Fluent, [0x1a1b26, 0x16161e, 0x3b4261, 0xc0caf5], 0x7aa2f7, [0xf7768e, 0xff9e64, 0x9ece6a, 0xbb9af7], (0.25, 10.0), "nexus"),
    theme("nord", "Nord", Fluent, [0x2e3440, 0x272c36, 0x434c5e, 0xeceff4], 0x88c0d0, [0xbf616a, 0xebcb8b, 0xa3be8c, 0xb48ead], (0.2, 8.0), "high-peak-snow"),
    theme("rose-pine-dawn", "Ros\u{e9} Pine Dawn", Liquid, [0xfaf4ed, 0xf2e9e1, 0xdfdad9, 0x464261], 0xb4637a, [0xea9d34, 0x56949f, 0x286983, 0x907aa9], (0.2, 20.0), "scarlet-tree-day"),
    theme("neon-dusk", "Neon Dusk", Liquid, [0x1d1440, 0x150e30, 0x4a3a85, 0xf3ecff], 0x4ff0ff, [0xff5f8f, 0xb98cff, 0x8ff5c8, 0xffd166], (0.35, 24.0), "scarlet-tree-night"),
    theme("gruvbox-dark", "Gruvbox Dark", Solid, [0x282828, 0x1d2021, 0x504945, 0xebdbb2], 0xfabd2f, [0xfb4934, 0xfe8019, 0xb8bb26, 0x83a598], (0.0, 6.0), "honeywave"),
    theme("catppuccin-latte", "Catppuccin Latte", Oneui, [0xeff1f5, 0xe6e9ef, 0xbcc0cc, 0x4c4f69], 0x8839ef, [0xd20f39, 0xfe640b, 0x40a02b, 0x1e66f5], (0.15, 20.0), "waterfall-day"),
    theme("everforest-dark", "Everforest Dark", Oneui, [0x2d353b, 0x232a2e, 0x475258, 0xd3c6aa], 0xa7c080, [0xe67e80, 0xe69875, 0x83c092, 0x7fbbb3], (0.15, 18.0), "paper-pines"),
    theme("kanagawa-wave", "Kanagawa Wave", Solid, [0x1f1f28, 0x181820, 0x54546d, 0xdcd7ba], 0x7e9cd8, [0xe46876, 0xffa066, 0x98bb6c, 0x957fb8], (0.0, 10.0), "great-wave"),
    theme("dracula", "Dracula", Solid, [0x282a36, 0x21222c, 0x44475a, 0xf8f8f2], 0xbd93f9, [0xff5555, 0xffb86c, 0x50fa7b, 0xff79c6], (0.0, 12.0), "violet-fans"),
    theme("rose-pine", "Ros\u{e9} Pine", Oneui, [0x191724, 0x12101b, 0x403d52, 0xe0def4], 0xebbcba, [0xeb6f92, 0xf6c177, 0x9ccfd8, 0xc4a7e7], (0.2, 22.0), "nuvole-night"),
    theme("prism", "Prism", Fluent, [0x17181f, 0x101117, 0x33343f, 0xf2f2f7], 0xc77dff, [0x58d0ff, 0xffb454, 0xff7ab2, 0x6ee7a8], (0.3, 14.0), "neon-edges"),
    theme("solarized-light", "Solarized Light", Fluent, [0xfdf6e3, 0xf5eedb, 0xd8d2bf, 0x586e75], 0x268bd2, [0xdc322f, 0xb58900, 0x859900, 0x6c71c4], (0.15, 8.0), "tide-line"),
    theme("one-dark", "One Dark", Solid, [0x282c34, 0x21252b, 0x3e4451, 0xabb2bf], 0x61afef, [0xe06c75, 0xe5c07b, 0x98c379, 0xc678dd], (0.0, 8.0), "flow-night"),
    theme("catppuccin-macchiato", "Catppuccin Macchiato", Liquid, [0x24273a, 0x1e2030, 0x494d64, 0xcad3f5], 0x8aadf4, [0xed8796, 0xf5a97f, 0xa6da95, 0xc6a0f6], (0.3, 20.0), "coast-night"),
    theme("github-light", "GitHub Light", Fluent, [0xffffff, 0xf6f8fa, 0xd1d9e0, 0x1f2328], 0x0969da, [0xd1242f, 0xbc4c00, 0x1a7f37, 0x8250df], (0.1, 8.0), "first-ice"),
    theme("flexoki-dark", "Flexoki Dark", Mono, [0x100f0f, 0x1c1b1a, 0x343331, 0xcecdc3], 0xda702c, [0xd14d41, 0xd0a215, 0x879a39, 0x4385be], (0.1, 6.0), "ember-stripes"),
    theme("rose-pine-moon", "Ros\u{e9} Pine Moon", Liquid, [0x232136, 0x1c1a2c, 0x44415a, 0xe0def4], 0xc4a7e7, [0xeb6f92, 0xf6c177, 0x9ccfd8, 0xea9a97], (0.3, 22.0), "lantern-rain"),
    theme("gruvbox-light", "Gruvbox Light", Solid, [0xfbf1c7, 0xf2e5bc, 0xd5c4a1, 0x3c3836], 0xaf3a03, [0x9d0006, 0xb57614, 0x79740e, 0x076678], (0.0, 6.0), "desert-outpost"),
    theme("tokyo-night-storm", "Tokyo Night Storm", Liquid, [0x24283b, 0x1f2335, 0x3b4261, 0xc0caf5], 0xbb9af7, [0xf7768e, 0xe0af68, 0x1abc9c, 0x7aa2f7], (0.3, 18.0), "ice-cave"),
    theme("solarized-dark", "Solarized Dark", Fluent, [0x002b36, 0x073642, 0x2a5561, 0xeee8d5], 0x2aa198, [0xdc322f, 0xb58900, 0x859900, 0x268bd2], (0.15, 8.0), "pearl-petals"),
    theme("everforest-light", "Everforest Light", Oneui, [0xfdf6e3, 0xefebd4, 0xe0dcc7, 0x5c6a72], 0x3a94c5, [0xf85552, 0xf57d26, 0x8da101, 0xdf69ba], (0.1, 18.0), "jungle-outpost"),
    theme("rainy-night", "Rainy Night", Liquid, [0x141a24, 0x0e131b, 0x36404f, 0xf0f3f7], 0xffb86b, [0x6fb7ff, 0xff7a6b, 0x7ed6b2, 0xb7a1ff], (0.45, 20.0), "rain-city"),
    theme("oxocarbon", "Oxocarbon", Mono, [0x161616, 0x0f0f0f, 0x393939, 0xf2f4f8], 0xbe95ff, [0xee5396, 0x42be65, 0x3ddbd9, 0x78a9ff], (0.1, 4.0), "dark-ridges"),
    theme("flexoki-light", "Flexoki Light", Mono, [0xfffcf0, 0xf2f0e5, 0xdad8ce, 0x100f0f], 0x205ea6, [0xaf3029, 0xad8301, 0x66800b, 0x5e409d], (0.1, 8.0), "golden-fold"),
    theme("kanagawa-dragon", "Kanagawa Dragon", Mono, [0x181616, 0x12120f, 0x393836, 0xc5c9c5], 0xc4746e, [0xb6927b, 0xc4b28a, 0x8a9a7b, 0x8ba4b0], (0.1, 4.0), "pixel-fire"),
    theme("kanagawa-lotus", "Kanagawa Lotus", Solid, [0xf2ecbc, 0xe7dba0, 0xd5cea3, 0x43436c], 0x4d699b, [0xc84053, 0xcc6d00, 0x6f894e, 0x624c83], (0.0, 10.0), "great-wave"),
    theme("paper", "Paper", Mono, [0xfafafa, 0xf0f0f2, 0xd8d8dc, 0x1d1d1f], 0x48484c, [0x8e8e93, 0xaeaeb2, 0x636366, 0xc7c7cc], (0.1, 12.0), "light-ridges"),
];

/// The color `0xRRGGBB`.
pub fn color(rgb: u32) -> Color {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color([r, g, b])
}

impl Theme {
    pub fn dark(&self) -> bool {
        color(self.surface).luminance() < 0.179
    }

    /// The person's look with this theme over it: their font, icons, pointers and app rules stay.
    pub fn look(&self, now: &Look) -> Look {
        let paint = |rgb| Paint::Color(color(rgb));
        let mut look = Look {
            style: Some(self.style),
            appearance: Some(if self.dark() { Scheme::Dark } else { Scheme::Light }),
            accent: Some(paint(self.accent)),
            text: TextLook { tone: None, ..now.text.clone() },
            shape: ShapeLook { corners: Some(self.corners), edge: now.shape.edge },
            windows: WindowsLayer {
                accent: Some(Some(paint(self.accent))),
                border: Some(Some(paint(self.line))),
                caption: Some(Some(color(self.title))),
                caption_text: Some(Some(color(self.text))),
                corners: Some(Some(if self.corners < 8.0 { Corners::Small } else { Corners::Round })),
                backdrop: Some(Some(if self.style == Solid || self.style == Mono { Backdrop::None } else { Backdrop::Mica })),
                accent_on_taskbar: now.windows.accent_on_taskbar,
                accent_on_title_bars: now.windows.accent_on_title_bars,
                apps: Some(if self.dark() { Apps::Dark } else { Apps::Light }),
                cursors: now.windows.cursors.clone(),
            },
            apps: now.apps.clone(),
            ..Look::default()
        };
        look.material.tint = Some(paint(self.surface));
        look.material.clarity = Some(self.clarity);
        look
    }

    /// Whether the desktop has this theme's look now.
    pub fn on(&self, look: &Look) -> bool {
        let paint = |rgb| Some(Paint::Color(color(rgb)));
        look.style == Some(self.style) && look.material.tint == paint(self.surface) && look.accent == paint(self.accent)
    }
}
