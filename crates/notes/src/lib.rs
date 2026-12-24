//! Notes: whatever is written down. Notes of your own, text and code to edit, and documents,
//! books, tables and PDFs to read.
mod agent;
mod app;
mod block;
mod clip;
mod code;
mod compare;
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
    // The shared instance brings its window forward. Background requests and
    // tabs dragged into a separate window must remain independent.
    let separate = std::env::args().skip(1).take_while(|a| a != "--").any(|a| a == "--inactive" || a == "--separate");
    let options = glaze_app::Options {
        single: (!separate).then_some("glaze.notes"),
        title: "Notes",
        size: (1080.0, 740.0),
        min: (420, 300),
    };
    glaze_app::main(glaze_app::Process::Notes, options, app::App::new)
}
