//! glaze-shell as a library. The `glaze-shell` binary (`main.rs`) runs the shell from these
//! modules; Studio links the same code to draw its previews with the shell's own views
//! ([`preview`], plans/native/studio-redesign.md D3), so a preview can never drift from the
//! desktop.

pub mod apps;
mod awake;
pub mod bars;
mod bitmap;
pub mod cycles;
pub mod desktop_menu;
pub mod flyouts;
pub mod glass;
pub mod inbox;
pub mod integrations;
pub mod jiggle;
pub mod look;
pub mod overlay_client;
pub mod preview;
pub mod reports;
pub mod studio_pick;
mod web;
pub mod widgets;
