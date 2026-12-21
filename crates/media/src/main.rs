//! Glaze Media: native audio and video player.
//! `glaze-media` opens the start screen, `glaze-media <file...>` plays immediately, and
//! `--fixture <empty|start|video|video-clean|video-queue|video-pip|music|music-no-art|music-long|error-codec|error-missing|error-corrupt>`
//! renders deterministic states headlessly.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod engine;
mod icons;
mod meta;
mod probe;
mod queue;
mod smtc;
mod store;
mod subtitles;
mod view;

fn main() -> std::process::ExitCode {
    let options = glaze_app::Options {
        single: Some("glaze.media"),
        title: "Media",
        size: (1120.0, 680.0),
        min: (360, 202),
    };
    glaze_app::main(glaze_app::Process::Media, options, app::Media::new)
}
