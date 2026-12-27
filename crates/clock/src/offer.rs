//! The small window that asks before plans from elsewhere join the person's own: a calendar to
//! follow, from a page's "Subscribe" button, or those in a calendar file, such as an invitation.
//! Any page can open such a link, so nothing is read from it before the person says yes.
use anyhow::Result;
use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};
use glaze_app::{
    Handle, Model, Options, Window,
    glaze_ui::{
        TextRole,
        el::{self, Align, Axis, El, Handled, Justify, KeyCode, col, icon, row, text, token},
        icons::Icon,
    },
    kit::{Button, ButtonKind},
    parts, when,
};
use glaze_config::agenda::Event;
use glaze_integrations::{
    calendar_file::{self as file, Plan},
    calendar_links as links,
};
use std::{path::Path, process::ExitCode};

const WIDTH: f32 = 420.0;
const ROW: f32 = 44.0;

/// What was opened, if Clock asks about it: a calendar's link, or a calendar file.
pub enum Offer {
    /// A calendar to follow, by its link.
    Follow(String),
    /// What a file has planned, to add.
    Add(Vec<Plan>),
}

impl Offer {
    /// `None` for an argument that is neither. A link comes from pages that offer a calendar.
    pub fn read(arg: &str) -> Option<Result<Self>> {
        if ["webcal:", "webcals:"].iter().any(|scheme| arg.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme))) {
            return Some(Ok(Self::Follow(arg.to_owned())));
        }
        let path = Path::new(arg);
        let calendar = path.is_absolute() && path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("ics"));
        calendar.then(|| file::read(path).map(Self::Add))
    }
}

enum Step {
    Asking(Offer),
    Reading,
    /// What came of it: a title and what to know about it.
    Done(String, String),
}

struct Asking {
    window: Window,
    handle: Handle<Result<String, String>>,
    step: Step,
}

/// Asks about `offer` and does it after a yes; says so if it couldn't be read.
pub fn window(offer: Result<Offer>) -> ExitCode {
    let rows = match &offer {
        Ok(Offer::Add(plans)) => plans.len(),
        _ => 0,
    };
    let height = if rows > 0 { 142.0 + tall(rows) } else { 190.0 };
    let options = Options { single: None, title: "Calendar", size: (WIDTH, height), min: (WIDTH as u32, 190) };
    let step = match offer {
        Ok(offer) => Step::Asking(offer),
        Err(why) => Step::Done("There is nothing to add".into(), glaze_app::explain(&why)),
    };
    glaze_app::main(glaze_app::Process::Clock, options, move |_, handle| {
        let mut window = Window::default();
        window.focus("yes");
        Ok(Asking { window, handle, step })
    })
}

/// The list's height: past five plans half of the next one shows that it scrolls.
fn tall(plans: usize) -> f32 {
    if plans > 5 { 5.5 * ROW } else { plans as f32 * ROW }
}

fn count(plans: usize) -> String {
    if plans == 1 { "1 plan".into() } else { format!("{plans} plans") }
}

/// "Monday, 28 December 2026 at 09:00, and 51 more times".
fn times(times: &[Event]) -> String {
    let Some(first) = times.first() else { return String::new() };
    let day = |day: NaiveDate| when::day(day.year() as u16, day.month() as u16, day.day() as u16);
    let mut said = first.date.parse().map_or_else(|_| first.date.clone(), day);
    if let Ok(time) = NaiveTime::parse_from_str(&first.time, "%H:%M") {
        said = format!("{said} at {}", when::of_day(time.hour(), time.minute(), None));
    }
    match times.len() - 1 {
        0 => said,
        // Whole days in a row are one plan over many days.
        more if first.time.is_empty() => format!("{said}, {} days", more + 1),
        1 => format!("{said}, and once more"),
        more => format!("{said}, and {more} more times"),
    }
}

impl Asking {
    fn accept(&mut self) {
        self.step = match std::mem::replace(&mut self.step, Step::Reading) {
            Step::Asking(Offer::Follow(link)) => {
                self.handle.spawn("follow", move |handle| {
                    handle.send(links::add(&link).map(|calendar| calendar.name).map_err(|e| glaze_app::explain(&e)));
                });
                Step::Reading
            }
            Step::Asking(Offer::Add(plans)) => match file::add(plans) {
                Ok(_) => return self.window.close(),
                Err(e) => Step::Done("It could not be added".into(), glaze_app::explain(&e)),
            },
            _ => return self.window.close(),
        }
    }
}

impl Model for Asking {
    type Message = Result<String, String>;

    fn window(&mut self) -> &mut Window {
        &mut self.window
    }

    fn message(&mut self, read: Self::Message) {
        self.step = match read {
            Ok(name) => {
                Step::Done(format!("You now follow “{name}”"), "Its plans are in the calendar, the widget and the reminders.".into())
            }
            Err(why) => Step::Done("This calendar can’t be followed".into(), why),
        };
        self.window.focus("yes");
    }

    fn view(&self) -> El<Self> {
        let (title, note, no, yes) = match &self.step {
            Step::Asking(Offer::Follow(link)) => {
                let from = link.split(['/', '?', '#']).nth(2).unwrap_or("this page");
                let note = format!("From {from}. Its plans show beside yours, and you can remove it in Settings at any time.");
                ("Follow this calendar?".to_owned(), note, true, Some("Follow"))
            }
            Step::Asking(Offer::Add(plans)) => (format!("Add {} to your calendar?", count(plans.len())), String::new(), true, Some("Add")),
            Step::Reading => ("Reading the calendar…".to_owned(), String::new(), true, None),
            Step::Done(title, note) => (title.clone(), note.clone(), false, Some("Done")),
        };
        // Only a calendar's own name can need a second line, which is kept free for it.
        let long = title.chars().count() > 34;
        let mut body = col()
            .pad(24.0)
            .gap(10.0)
            .on_key(|m: &mut Self, key, _| {
                if key != KeyCode::ESCAPE {
                    return Handled::No;
                }
                m.window.close();
                Handled::Yes
            })
            // Drags the window, which has no title bar: it has nothing to minimize or enlarge.
            .child(
                row()
                    .key(parts::CAPTION)
                    .drags_window()
                    .gap(12.0)
                    .align(Align::Start)
                    .child(icon(Icon::Calendar).size(22.0).color(token::ACCENT))
                    .child(text(title).font(TextRole::Title3).wrap(if long { 2 } else { 1 }).grow(1.0).min_w(0.0)),
            );
        if let Step::Asking(Offer::Add(plans)) = &self.step {
            let rows = plans.iter().enumerate().map(|(i, plan)| {
                col()
                    .key(format!("plan/{i}"))
                    .h(ROW)
                    .justify(Justify::Center)
                    .child(text(plan.title.clone()))
                    .child(text(times(&plan.times)).font(TextRole::Footnote).color(token::SECONDARY))
            });
            body = body.child(col().key("plans").scroll(Axis::Vertical).h(tall(plans.len())).children(rows));
        } else {
            body = body.child(text(note).wrap(3).color(token::SECONDARY));
        }
        let no = no.then(|| Button::new("Cancel").kind(ButtonKind::Gray).key("no").on_press(|m: &mut Self| m.window.close()).build());
        let yes = yes.map(|label| Button::new(label).key("yes").on_press(|m: &mut Self| m.accept()).build());
        body.child(el::el().grow(1.0)).child(row().gap(8.0).justify(Justify::End).children(no).children(yes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_calendar_links_and_files_are_asked_about() {
        assert!(matches!(Offer::read("WEBCALS://example.org/a.ics"), Some(Ok(Offer::Follow(_)))));
        assert!(matches!(Offer::read(r"C:\nowhere\invite.ICS"), Some(Err(_))));
        assert!(Offer::read("https://example.org/a.ics").is_none());
        assert!(Offer::read("--ring").is_none());
    }

    #[test]
    fn a_plan_says_when_and_how_often() {
        let at = |date: &str, time: &str| Event { date: date.into(), time: time.into(), ..Event::default() };
        assert!(times(&[at("2026-12-28", "")]).contains("2026"));
        assert!(times(&[at("2026-12-28", ""), at("2026-12-29", "")]).ends_with(", 2 days"));
        assert!(times(&[at("2026-12-28", "09:00"), at("2027-01-04", "09:00")]).ends_with(", and once more"));
        assert!(times(&[at("2026-12-28", "09:00"), at("2027-01-04", "09:00"), at("2027-01-11", "09:00")]).ends_with(", and 2 more times"));
    }
}
