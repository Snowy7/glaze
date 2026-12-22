//! Glaze Media: native audio and video player.
//! `glaze-media` opens the start screen, `glaze-media <file...>` plays immediately, and
//! `--fixture` renders synthetic states headlessly. See Media::apply_fixture for names.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod chapters;
mod covers;
mod engine;
mod icons;
mod library;
mod meta;
mod mini;
mod music;
mod panel;
mod probe;
mod queue;
mod smtc;
mod store;
mod subtitles;
mod translate;
mod video;
mod view;

fn main() -> std::process::ExitCode {
    let options = glaze_app::Options {
        single: Some("glaze.media"),
        title: "Media",
        size: (1120.0, 680.0),
        min: (360, 76),
    };
    glaze_app::main(glaze_app::Process::Media, options, app::Media::new)
}
