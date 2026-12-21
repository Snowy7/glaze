//! Icons the shared set doesn't have, from Lucide (ISC licence, as the rest) on its 24-unit grid.
use glaze_ui::icons::{Icon, IconPath};

macro_rules! icons {
    ($($(#[$doc:meta])* $name:ident = $d:literal;)*) => {
        $($(#[$doc])* pub const $name: Icon = Icon::Path(&IconPath { name: stringify!($name), d: $d });)*
    };
}
icons! {
    CROP = "M6 2v14a2 2 0 0 0 2 2h14M18 22V8a2 2 0 0 0-2-2H2";
    TURN_LEFT = "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5";
    TURN_RIGHT = "M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8M21 3v5h-5";
    FLIP = "M3 7l5 5-5 5V7ZM21 7l-5 5 5 5V7ZM12 20v2M12 14v2M12 8v2M12 2v2";
    HIGHLIGHTER = "M9 11l-6 6v3h9l3-3M22 12l-4.6 4.6a2 2 0 0 1-2.8 0l-5.2-5.2a2 2 0 0 1 0-2.8L14 4";
    ARROW = "M10 5H19V14M19 5L5 19";
    SQUARE = "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z";
    TEXT = "M4 7V4h16v3M9 20h6M12 4v16";
    /// A checkerboard: what it hides can't be read.
    BLUR = "M4 4h4v4H4ZM16 4h4v4h-4ZM10 10h4v4h-4ZM4 16h4v4H4ZM16 16h4v4h-4Z";
    FULL_SCREEN = "M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3";
    LEAVE_FULL_SCREEN = "M8 3v3a2 2 0 0 1-2 2H3M21 8h-3a2 2 0 0 1-2-2V3M3 16h3a2 2 0 0 1 2 2v3M16 21v-3a2 2 0 0 1 2-2h3";
    MAXIMIZE = "M7 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Z";
    /// The window that was behind shows at the corner: back to its own size.
    RESTORE = "M7 9h6a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2ZM9.5 5H17a2 2 0 0 1 2 2v7.5";
    SAVE = "M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7M7 3v4a1 1 0 0 0 1 1h7";
}
