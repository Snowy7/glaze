//! Media-specific icons on Lucide's 24-unit grid (ISC licence), matching stillkit's icon set.
use glaze_app::glaze_ui::icons::{Icon, IconPath};

macro_rules! icons {
    ($($name:ident = $d:literal;)*) => {
        $(pub const $name: Icon = Icon::Path(&IconPath { name: concat!("media-", stringify!($name)), d: $d });)*
    };
}

icons! {
    CAPTIONS = "M3 5h18a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2ZM7 15h4M15 15h2M7 11h2M13 11h4";
    PIP = "M21 9V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v10c0 1.1.9 2 2 2h4M12 13h10v7H12Z";
    QUEUE = "M12 12H3M16 6H3M12 18H3M16 12l5 3-5 3v-6Z";
    REPEAT_ONE = "M17 2l4 4-4 4M3 11v-1a4 4 0 0 1 4-4h14M7 22l-4-4 4-4M21 13v1a4 4 0 0 1-4 4H3M11 10h1v4";
    AUDIO_TRACK = "M2 10v3M6 6v11M10 3v18M14 8v7M18 5v13M22 10v3";
    REPLAY = "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5";
}
