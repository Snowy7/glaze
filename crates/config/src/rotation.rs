use serde::{Deserialize, Serialize};

/// Changing the wallpaper by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rotation {
    /// Minutes a wallpaper stays. 0 never changes it.
    pub every: u32,
    pub from: RotateFrom,
    /// In a random order, each once before any comes back. Otherwise by name.
    pub shuffle: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RotateFrom {
    /// The hearts in Studio, or every wallpaper until there are two.
    #[default]
    Favorites,
    All,
}

impl Default for Rotation {
    fn default() -> Self {
        Self { every: 0, from: RotateFrom::default(), shuffle: true }
    }
}

impl Rotation {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}
