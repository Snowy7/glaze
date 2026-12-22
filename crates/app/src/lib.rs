//! What every Glaze app shares: one window host over stillkit's element tree, the person's own
//! look (live), and the few parts all of them use, so an app is only its state and its view.
//!
//! ```ignore
//! struct Notes { window: Window, text: String }
//! impl Model for Notes {
//!     type Message = ();
//!     fn window(&mut self) -> &mut Window { &mut self.window }
//!     fn view(&self) -> El<Self> { parts::page(parts::title_bar(self, "Notes"), text(..)) }
//! }
//! fn main() -> ExitCode {
//!     glaze_app::main(Process::Notes, Options { single: None, title: "Glaze Notes", size: (720.0, 520.0), min: (420, 320) }, |_, _| Ok(..))
//! }
//! ```
//!
//! Work that takes time runs on [`Handle::spawn`] and comes back through [`Model::message`], so
//! the window never waits for a disk, a codec or a process.
//!
//! Every app is also its own test tool, without a window or the desktop:
//! `--snap out.png`, `--tree out.json`, `--script steps.json`, `--size 1100x720`, `--scale 1.5`,
//! `--light` / `--dark`, `--at seconds` and `--reduced`. `--inactive` opens it without focus.

pub mod backdrop;
pub mod files;
pub mod drag;
pub mod glass;
mod host;
pub mod icons;
pub mod look;
pub mod media;
pub mod native;
pub mod ocr;
mod overlay;
pub mod parts;
pub mod picture;
mod pool;
mod underlay;
pub mod when;

pub use glaze_ui;
pub use glaze_telemetry::Process;
pub use host::{Handle, Model, Options, Window, Working, main, overlays};
pub use overlay::{Overlay, Place};
pub use pool::Pool;
pub use stillkit_kit as kit;
pub use underlay::Underlay;
