//! Glaze Calculator. Sums, units, money and dates.
mod app;

pub fn main() -> std::process::ExitCode {
    let options = glaze_app::Options {
        single: None,
        title: "Calculator",
        size: (360.0, 560.0),
        min: (320, 460),
    };
    glaze_app::main(glaze_app::Process::Calculator, options, app::App::new)
}
