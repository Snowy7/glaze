//! The preview window, the shell on the other desktop and its independent watchdog.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod catalog;
mod native;
mod view;
mod workspace;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|arg| arg == "--watchdog") {
        return match guard(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let shell = args.first().is_some_and(|arg| arg == "--workspace");
    if shell && args.len() != 3 {
        return ExitCode::FAILURE;
    }
    let options = glaze_app::Options {
        single: None,
        title: if shell {
            "Glaze Desktop"
        } else {
            "Desktop Preview"
        },
        size: (880.0, 610.0),
        min: (760, 480),
    };
    let exit = glaze_app::main(glaze_app::Process::Session, options, app::App::new);
    if shell && workspace::validate(&args[1], std::process::id()).is_ok() {
        let _ = workspace::back(&args[1]);
    }
    exit
}

fn guard(args: &[String]) -> anyhow::Result<()> {
    let [_, name, host, shell, hwnd] = args else {
        anyhow::bail!("Invalid watchdog arguments")
    };
    workspace::watchdog(name, host.parse()?, shell.parse()?, hwnd.parse()?)
}
