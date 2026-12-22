//! Glaze Task Manager. --performance opens the resource graphs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod action;
mod agent;
mod app;
mod counters;
mod fixture;
mod glaze;
mod indexing;
mod lookup;
mod performance;
mod rows;
mod sample;
mod services;
mod startup;
mod view;
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    if let Some(code) = glaze_agent::serve(agent::answer) {
        return code;
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|s| s == "--service") {
        return match services::parse(&args)
            .and_then(|(verb, name)| Ok(services::execute(verb, name)?))
        {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let options = glaze_app::Options {
        single: Some("glaze.tasks"),
        title: "Task Manager",
        size: if args.iter().any(|a| a == "--small") {
            (560., 510.)
        } else {
            (1120., 740.)
        },
        min: (480, 410),
    };
    glaze_app::main(glaze_app::Process::Tasks, options, app::App::new)
}
