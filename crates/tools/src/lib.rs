//! Glaze System Tools. The registry, events, devices and disks, each a page.
mod app;

pub fn main() -> std::process::ExitCode {
    let options = glaze_app::Options {
        single: Some("glaze.tools"),
        title: "System Tools",
        size: (1120.0, 740.0),
        min: (640, 440),
    };
    glaze_app::main(glaze_app::Process::Tools, options, app::App::new)
}
