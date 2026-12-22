//! Glaze Notepad. Text files, with tabs.
mod agent;
mod app;
mod document;
mod editor;
mod search;
mod section;
mod view;

pub fn main() -> std::process::ExitCode {
    if let Some(code) = glaze_agent::serve(agent::answer) {
        return code;
    }
    let options = glaze_app::Options {
        single: None,
        title: "Notepad",
        size: (860.0, 640.0),
        min: (420, 300),
    };
    glaze_app::main(glaze_app::Process::Notepad, options, app::App::new)
}
