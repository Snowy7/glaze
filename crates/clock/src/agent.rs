use crate::{
    state::{self, Item},
    time,
};
use anyhow::{Context, Result, bail, ensure};
use glaze_agent::{Answer, Call, SoFar};
use glaze_config::agenda::Agenda;
use glaze_integrations::calendar::{self, Snapshot};
use glaze_integrations::calendar_file;
use glaze_integrations::calendar_links as links;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Set {
    command: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase", tag = "do", deny_unknown_fields)]
enum Plan {
    Event { title: String, date: Option<String>, time: Option<String> },
    Todo { title: String },
    Tick { id: u64 },
    Remove { id: u64 },
    Follow { link: String },
    Unfollow { calendar: String },
    Import { file: PathBuf },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    /// How far to look in the calendars that are followed.
    #[serde(default)]
    days: u32,
}

/// The calendars followed by their link, never the link itself, and what they have planned from now
/// until `days` on; those are asked now, all at once.
fn followed(days: u32) -> Vec<Value> {
    let list = links::list();
    let now = std::time::SystemTime::now().into();
    let until = now + chrono::TimeDelta::days(days.min(366).into());
    let read = |index: usize| {
        let linked = &list[index];
        let mut said = json!({"calendar": linked.id, "name": linked.name});
        if days > 0 {
            match links::events(linked, index, now, until) {
                Ok(events) => {
                    let plans = calendar::view_events(&Snapshot { events, ..Default::default() });
                    let told = |plan: &Value| json!({"title": plan["title"], "date": plan["date"], "time": plan["time"], "link": plan["link"]});
                    said["events"] = plans.iter().map(told).collect();
                }
                Err(e) => said["error"] = e.to_string().into(),
            }
        }
        said
    };
    std::thread::scope(|scope| {
        let read = &read;
        let asked: Vec<_> = (0..list.len()).map(|index| scope.spawn(move || read(index))).collect();
        asked.into_iter().filter_map(|answer| answer.join().ok()).collect()
    })
}

/// The shared list of plans and things to do (`glaze_config::agenda`).
fn plan(call: &Call, now: i64) -> Result<Agenda> {
    let today = time::local(now, &time::here())?.date().format("%Y-%m-%d").to_string();
    let plan: Plan = call.read()?;
    match &plan {
        Plan::Follow { link } => {
            links::add(link)?;
            return Agenda::load();
        }
        Plan::Unfollow { calendar } => {
            ensure!(links::list().iter().any(|c| c.id == *calendar), "No such calendar. agenda_read lists them.");
            links::remove(calendar)?;
            return Agenda::load();
        }
        Plan::Import { file } => {
            ensure!(file.is_absolute(), "Give the file's whole path.");
            return calendar_file::add(calendar_file::read(file)?);
        }
        _ => {}
    }
    let (agenda, ()) = Agenda::change(|a| match &plan {
        Plan::Event { title, date, time } => a.add_event(title, date.as_deref().unwrap_or(&today), time.as_deref().unwrap_or("")).map(|_| ()),
        Plan::Todo { title } => a.add_todo(title).map(|_| ()),
        Plan::Tick { id } => a.tick(*id, &today),
        Plan::Remove { id } => a.remove(*id),
        Plan::Follow { .. } | Plan::Unfollow { .. } | Plan::Import { .. } => Ok(()),
    })?;
    Ok(agenda)
}

pub fn answer(call: &Call, _: SoFar) -> Result<Answer> {
    let now = time::now();
    let agenda = match call.tool.as_str() {
        "agenda_read" => Some(Agenda::load()?),
        "agenda_change" => Some(plan(call, now).context("agenda_change")?),
        _ => None,
    };
    if let Some(Agenda { events, todos, .. }) = agenda {
        let days = if call.tool == "agenda_read" { call.read::<Read>()?.days } else { 0 };
        return Ok(json!({"events": events, "todos": todos, "calendars": followed(days)}).into());
    }
    let clock = match call.tool.as_str() {
        "clock_read" => state::read()?,
        "clock_set" => {
            let Set { command } = call.read()?;
            ensure!(command.len() <= 256, "Use a shorter name.");
            state::change(|c| {
                if let Some(id) = command.strip_prefix("stop ") {
                    let item = c.item(id.parse()?)?;
                    if item.due.is_some() {
                        item.toggle(now)?
                    }
                    return Ok(());
                }
                match command.as_str() {
                    "focus" => c.save(Item::focus(0), now),
                    "stopwatch" => {
                        if c.watch.started.is_none() {
                            c.watch.toggle(now)
                        }
                        Ok(())
                    }
                    "pause" => {
                        if c.watch.started.is_some() {
                            c.watch.toggle(now)
                        }
                        Ok(())
                    }
                    _ => c.save(Item::parse(&command)?, now),
                }
            })?
        }
        _ => bail!("Unknown Clock tool."),
    };
    Ok(json!({"now_ms":now,"reminders":clock.items,"stopwatch_ms":clock.watch.at(now),
        "running":clock.watch.started.is_some(),"laps_ms":clock.watch.laps,"cities":clock.cities,"missed":clock.missed}).into())
}
