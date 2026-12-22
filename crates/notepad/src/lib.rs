//! Glaze Notepad. Text files, with tabs.
mod app;

pub fn main() -> std::process::ExitCode {
    let options = glaze_app::Options {
        single: None,
        title: "Notepad",
        size: (860.0, 640.0),
        min: (420, 300),
    };
    glaze_app::main(glaze_app::Process::Notepad, options, app::App::new)
}
