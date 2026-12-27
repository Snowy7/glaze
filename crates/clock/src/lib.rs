//! Glaze Clock. Task Scheduler is the only thing waiting for a closed window.
mod agent;
mod app;
mod state;
mod tasks;
mod time;
mod view;

use std::process::ExitCode;

use glaze_integrations::calendar_links as links;
use windows::Win32::UI::WindowsAndMessaging::{
    IDOK, MB_ICONINFORMATION, MB_OK, MB_OKCANCEL, MB_SETFOREGROUND, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::{HSTRING, w};

fn say(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    // SAFETY: a dialog of its own; the text outlives it.
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Glaze"), style | MB_SETFOREGROUND) }
}

/// A page's button to follow a calendar led here. Any page can open such a link, so the person is
/// asked.
fn follow(link: &str) -> ExitCode {
    let from = link.split(['/', '?', '#']).nth(2).unwrap_or("this page");
    let question = format!("Follow this calendar from {from}? Its plans will show beside yours.");
    if say(&question, MB_OKCANCEL) != IDOK {
        return ExitCode::SUCCESS;
    }
    let said = match links::add(link) {
        Ok(calendar) => format!("{} is in your calendar now.", calendar.name),
        Err(e) => e.to_string(),
    };
    say(&said, MB_OK | MB_ICONINFORMATION);
    ExitCode::SUCCESS
}

/// What the bar's buttons ask for: `stop`, `toggle`, or minutes to add. Without a window.
fn change_timer(id: &str, change: &str) -> anyhow::Result<()> {
    let (id, now) = (id.parse()?, time::now());
    state::change(|clock| match change {
        "stop" => clock.item(id)?.stop(),
        "toggle" => clock.item(id)?.toggle(now),
        minutes => clock.item(id)?.add(minutes.parse()?),
    })
    .map(drop)
}

pub fn main() -> ExitCode {
    if let Some(code) = glaze_agent::serve(agent::answer) {
        return code;
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [timer, id, change] = &args[..]
        && timer == "--timer"
    {
        return match change_timer(id, change) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if let [link] = &args[..]
        && ["webcal:", "webcals:"].iter().any(|s| link.get(..s.len()).is_some_and(|start| start.eq_ignore_ascii_case(s)))
    {
        return follow(link);
    }
    let fixture = args
        .iter()
        .any(|s| matches!(s.as_str(), "--snap" | "--tree" | "--script" | "--fixture"));
    let ring = args.iter().any(|s| s == "--ring");
    if ring && !fixture && !args.iter().any(|s| s == "--inactive") {
        return ExitCode::FAILURE;
    }
    let options = glaze_app::Options {
        single: (!ring && !fixture).then_some("glaze.clock"),
        title: "Clock",
        size: if ring { (390., 245.) } else { (880., 620.) },
        min: (380, 240),
    };
    glaze_app::main(glaze_app::Process::Clock, options, move |args, h| {
        app::App::new(args, h, fixture)
    })
}
