#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

include!("../start.rs");

fn main() -> std::process::ExitCode {
    start(windows::core::s!("glaze_calculator"))
}
