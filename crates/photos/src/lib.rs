//! Glaze Photos. `glaze-photos` shows the library, `glaze-photos <file or folder>` opens one,
//! `--edit <file>` goes straight to the editor, and `--capture` reads a picture from standard
//! input into it (how Capture hands over what was never saved). With `--frame` after either the
//! picture is on a background already.
mod actions;
mod agent;
mod app;
mod edit;
mod editor;
mod export;
mod frame;
mod grid;
mod library;
mod narrow;
mod shapes;
mod thumbs;
mod viewer;

pub fn main() -> std::process::ExitCode {
    if let Some(code) = glaze_agent::serve(agent::answer) {
        return code;
    }
    let options = glaze_app::Options {
        single: None,
        title: "Photos",
        size: (1120.0, 740.0),
        min: (600, 330),
    };
    glaze_app::main(glaze_app::Process::Photos, options, app::Photos::new)
}
