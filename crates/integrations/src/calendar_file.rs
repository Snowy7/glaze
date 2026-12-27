//! A calendar file somebody opens, such as the invitation in an email or a concert's "Add to
//! calendar": its plans go into the person's own, one for each time they take place.

use crate::{calendar, ics};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone, Utc};
use glaze_config::agenda::{Agenda, Event};
use std::path::Path;

/// More than any invitation; whole calendars are followed instead (`calendar_links`).
const LIMIT: u64 = 4 * 1024 * 1024;
/// How far ahead a plan that repeats is written down.
const DAYS: i64 = 366;
/// A plan over many days is on each of them, up to a month.
const LONGEST: usize = 31;

/// What takes place, once or more often.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub title: String,
    pub times: Vec<Event>,
}

/// The plans in the file that aren't over yet nor already in the agenda, the next one first.
pub fn read(path: &Path) -> Result<Vec<Plan>> {
    let size = std::fs::metadata(path).context("The file can't be opened.")?.len();
    ensure!(size <= LIMIT, "This is a whole calendar. Follow it by its link in Studio's settings instead.");
    let plans = plans(&std::fs::read(path).context("The file can't be opened.")?, Local::now())?;
    ensure!(!plans.is_empty(), "Everything in this file is over.");
    let new = without_known(plans, &Agenda::load()?);
    ensure!(!new.is_empty(), "It is already in your calendar.");
    Ok(new)
}

/// Puts them into the person's agenda: all of them, or none if there is no room.
pub fn add(plans: Vec<Plan>) -> Result<Agenda> {
    let mut times = plans.into_iter().flat_map(|plan| plan.times);
    Agenda::change(|agenda| times.try_for_each(|time| agenda.put(time).map(drop))).map(|(agenda, ())| agenda)
}

fn plans(file: &[u8], now: DateTime<Local>) -> Result<Vec<Plan>> {
    let today = now.date_naive().and_time(NaiveTime::MIN);
    let from = Local.from_local_datetime(&today).earliest().unwrap_or(now).with_timezone(&Utc);
    let mut found = ics::read(file, from, from + Duration::days(DAYS))?.events;
    found.sort_by_key(|e| e.start_ms);
    let mut plans: Vec<(String, Plan)> = Vec::new();
    for e in found {
        // As the agenda keeps it, to find it there again.
        let title: String = e.title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
        let title = if title.is_empty() { "Untitled plan".to_owned() } else { title };
        let link = calendar::call(&e.call, [&e.place, &e.about]);
        let event = |date: String, time: String| Event { title: title.clone(), date, time, link: link.clone(), ..Event::default() };
        let times: Vec<_> = match e.days {
            Some((first, after)) => first.iter_days().take_while(|day| *day < after).skip_while(|day| *day < today.date()).take(LONGEST)
                .map(|day| event(day.to_string(), String::new())).collect(),
            None => {
                let start = DateTime::from_timestamp_millis(e.start_ms).unwrap_or_default().with_timezone(&Local);
                vec![event(start.format("%Y-%m-%d").to_string(), start.format("%H:%M").to_string())]
            }
        };
        match plans.iter_mut().find(|(uid, plan)| !uid.is_empty() && *uid == e.uid && plan.title == title) {
            Some((_, plan)) => plan.times.extend(times),
            None => plans.push((e.uid, Plan { title, times })),
        }
    }
    Ok(plans.into_iter().map(|(_, plan)| plan).filter(|plan| !plan.times.is_empty()).collect())
}

/// Leaves out of `plans` what `agenda` already has at the same time.
fn without_known(plans: Vec<Plan>, agenda: &Agenda) -> Vec<Plan> {
    let known = |new: &Event| agenda.events.iter().any(|e| (&e.title, &e.date, &e.time) == (&new.title, &new.date, &new.time));
    let new = plans.into_iter().map(|mut plan| {
        plan.times.retain(|time| !known(time));
        plan
    });
    new.filter(|plan| !plan.times.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:a\nSUMMARY:Choir\nLOCATION:https://meet.google.com/abc-defg-hij\nDTSTART:20260105T180000\nRRULE:FREQ=WEEKLY;COUNT=4\nEND:VEVENT\n\
        BEGIN:VEVENT\nUID:b\nSUMMARY:Trip\nDTSTART;VALUE=DATE:20260110\nDTEND;VALUE=DATE:20260113\nEND:VEVENT\n\
        BEGIN:VEVENT\nUID:c\nSUMMARY:Long ago\nDTSTART:20250105T180000\nEND:VEVENT\nEND:VCALENDAR\n";

    #[test]
    fn an_opened_file_gives_what_is_still_ahead_and_not_there_yet() {
        let now = Local.with_ymd_and_hms(2026, 1, 11, 12, 0, 0).unwrap();
        let found = plans(FILE.as_bytes(), now).unwrap();
        let told = |plans: &[Plan]| -> Vec<String> {
            plans.iter().flat_map(|p| p.times.iter().map(|t| format!("{} {} {}", p.title, t.date, t.time).trim().to_owned())).collect()
        };
        assert_eq!(told(&found), ["Trip 2026-01-11", "Trip 2026-01-12", "Choir 2026-01-12 18:00", "Choir 2026-01-19 18:00", "Choir 2026-01-26 18:00"]);
        assert_eq!(found[1].times[0].link, "https://meet.google.com/abc-defg-hij");
        let mut agenda = Agenda::default();
        agenda.put(found[1].times[0].clone()).unwrap();
        for day in &found[0].times {
            agenda.put(day.clone()).unwrap();
        }
        assert_eq!(told(&without_known(found, &agenda)), ["Choir 2026-01-19 18:00", "Choir 2026-01-26 18:00"]);
    }
}
