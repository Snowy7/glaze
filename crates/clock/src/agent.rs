use crate::{
    state::{self, Item},
    time,
};
use anyhow::{Result, bail, ensure};
use glaze_agent::{Answer, Call, SoFar};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Set {
    command: String,
}

pub fn answer(call: &Call, _: SoFar) -> Result<Answer> {
    let now = time::now();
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
    Ok(serde_json::json!({"now_ms":now,"reminders":clock.items,"stopwatch_ms":clock.watch.at(now),
        "running":clock.watch.started.is_some(),"laps_ms":clock.watch.laps,"cities":clock.cities,"missed":clock.missed}).into())
}
