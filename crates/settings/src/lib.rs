//! Glaze Settings. The settings of Windows, in the place of its Settings app.
mod app;

pub fn main() -> std::process::ExitCode {
    let options = glaze_app::Options {
        single: Some("glaze.settings"),
        title: "Settings",
        size: (1040.0, 720.0),
        min: (560, 420),
    };
    glaze_app::main(glaze_app::Process::Settings, options, app::App::new)
}
