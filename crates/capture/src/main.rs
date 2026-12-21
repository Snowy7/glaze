//! Glaze Capture. `glaze-capture` freezes the screen to pick an area, a window or a display;
//! `--display` takes the display the pointer is on at once, `--delay <seconds>` waits first.
//! Print Screen and Win+Shift+S start it when the person has said so (Studio, Settings, Capture).
//!
//! `--fixture picker|card <picture>` draws one of its views from a picture instead of the
//! screen, with the shared headless flags (see `glaze_app`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod card;
mod picker;
mod screen;
mod session;

use glaze_app::{Options, Process, picture};
use std::{cell::RefCell, process::ExitCode, rc::Rc, sync::Arc};

fn main() -> ExitCode {
    let mut args = std::env::args().skip_while(|arg| arg != "--fixture").skip(1);
    let options = |size| Options { single: None, title: "Capture", size, min: (100, 100) };
    let open = |path: &str| -> anyhow::Result<_> { Ok(picture::open(path.as_ref())?.image) };
    match args.next().as_deref() {
        Some("picker") => glaze_app::main(Process::Capture, options((1280.0, 720.0)), |args, _| {
            let image = open(args.last().map_or("", String::as_str))?;
            let (w, h) = (image.width as f32, image.height as f32);
            // Two windows, one over the other, to point at.
            let windows = [(0.52, 0.2, 0.4, 0.5), (0.1, 0.12, 0.6, 0.7)]
                .map(|(x, y, across, down)| glaze_app::glaze_ui::Rect::new((x * w).round(), (y * h).round(), (across * w).round(), (down * h).round()))
                .into();
            let display = screen::Display { at: (0, 0), scale: w / 1280.0, image: Arc::new(image), windows };
            let session = picker::Session { displays: 2, ..Default::default() };
            Ok(picker::Picker::new(Rc::new(RefCell::new(session)), 0, Rc::new(display), None))
        }),
        Some("card") => glaze_app::main(Process::Capture, options(card::SIZE), |args, _| {
            let image = open(args.last().map_or("", String::as_str))?;
            let mut card = card::Card::new(Some(session::small(&image, 1.0)));
            card.saved = Some("Screenshot.png".into());
            card.say("Copied and saved");
            card.show();
            Ok(card)
        }),
        _ => session::main(),
    }
}
