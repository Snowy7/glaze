//! Notes: whatever is written down. Notes of your own, text and code to edit, and documents,
//! books, tables and PDFs to read.
mod agent;
mod app;
mod block;
mod clip;
mod code;
mod document;
mod editor;
mod grid;
mod html;
mod library;
mod markdown;
mod markup;
mod office;
mod open;
mod page;
mod pdf;
mod print;
mod rtf;
mod search;
mod section;
mod sheet;
mod spell;
mod style;
mod view;

pub fn main() -> std::process::ExitCode {
    if let Some(code) = glaze_agent::serve(agent::answer) {
        return code;
    }
    let options = glaze_app::Options {
        single: None,
        title: "Notes",
        size: (1080.0, 740.0),
        min: (420, 300),
    };
    glaze_app::main(glaze_app::Process::Notes, options, app::App::new)
}
