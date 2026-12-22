//! Glaze Calculator. Sums, units, money and dates.
mod agent;
mod app;
mod engine;
mod graph;
mod programmer;
mod sheet;
mod view;

pub fn main() -> std::process::ExitCode {
    if let Some(code) = glaze_agent::serve(agent::answer) {
        return code;
    }
    let options = glaze_app::Options {
        single: None,
        title: "Calculator",
        size: (360.0, 560.0),
        min: (320, 460),
    };
    glaze_app::main(glaze_app::Process::Calculator, options, app::App::new)
}
