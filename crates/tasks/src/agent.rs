//! What the person's own agents can ask of Task Manager (`glaze_agent`, `--agent`), behind the
//! same checks as its own buttons: never Windows' processes, Glaze's, or another person's.
use crate::{
    action, rows,
    sample::{Kind, Sample, Sampler, Task, Usage},
    startup::{self, Startup},
};
use anyhow::{Context, Result, bail, ensure};
use glaze_agent::{Answer, Call, SoFar};
use glaze_app::{ask, files::size};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};

pub fn answer(call: &Call, so_far: SoFar) -> Result<Answer> {
    match call.tool.as_str() {
        "programs" => Ok(programs(&*sample()?, &call.read()?).into()),
        "program_end" => end(call, so_far),
        "startup_programs" => {
            let rows: Vec<_> = startup::list()?.iter().map(startup_row).collect();
            Ok(json!({"programs": rows}).into())
        }
        "startup_change" => startup_change(&call.read()?),
        other => bail!("Task Manager has no tool {other}."),
    }
}

/// How busy everything is needs two looks, a second apart.
fn sample() -> Result<Arc<Sample>> {
    let mut sampler = Sampler::default();
    sampler.read(None)?;
    std::thread::sleep(Duration::from_secs(1));
    sampler.read(None)
}

/// An app's processes together, as its row shows them.
struct Group<'a> {
    tasks: Vec<&'a Task>,
    usage: Usage,
}

fn groups(sample: &Sample) -> Vec<Group<'_>> {
    let mut found: HashMap<_, Group> = HashMap::new();
    for task in &sample.tasks {
        let info = &task.info;
        // Windows hides the path of its own; those are one program each by name.
        let what = if info.path.is_empty() { &info.name } else { &info.path };
        let key = (what.to_lowercase(), info.user.as_str(), info.session);
        let group = found.entry(key).or_insert_with(|| Group { tasks: Vec::new(), usage: Usage::default() });
        group.tasks.push(task);
        group.usage.add(task.usage);
    }
    found.into_values().collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Programs {
    #[serde(default)]
    sort: Sort,
    limit: Option<usize>,
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Sort {
    #[default]
    Cpu,
    Memory,
    Disk,
    Gpu,
}

fn percent(value: f64) -> Value {
    json!(format!("{value:.1}%"))
}
fn rate(value: f64) -> Value {
    json!(format!("{}/s", size(value.max(0.) as u64)))
}

fn programs(sample: &Sample, input: &Programs) -> Value {
    let mut groups = groups(sample);
    groups.sort_by(|a, b| {
        let by = |g: &Group| match input.sort {
            Sort::Cpu => g.usage.cpu.unwrap_or(0.),
            Sort::Memory => g.usage.memory as f64,
            Sort::Disk => g.usage.io.unwrap_or(0.),
            Sort::Gpu => g.usage.gpu.unwrap_or(0.),
        };
        by(b).total_cmp(&by(a))
    });
    let rows: Vec<_> = groups.iter().take(input.limit.unwrap_or(15).clamp(1, 100)).map(program).collect();
    let devices: Vec<_> = sample
        .devices
        .iter()
        .map(|d| match d.kind {
            Kind::Disk => {
                let busy = d.facts.iter().find(|(name, _)| name == "Active").map(|(_, busy)| busy);
                json!({"disk": d.name, "busy": busy, "read": rate(d.read), "write": rate(d.write)})
            }
            Kind::Network => json!({"network": d.name, "receive": rate(d.read), "send": rate(d.write)}),
            Kind::Gpu => json!({"gpu": d.name, "busy": percent(d.value)}),
        })
        .collect();
    json!({
        "processor": sample.cpu.map(percent),
        "memory": {"used": size(sample.physical.saturating_sub(sample.free)), "of": size(sample.physical)},
        "devices": devices,
        "programs": rows,
        "programs_in_all": groups.len(),
    })
}

fn program(group: &Group) -> Value {
    let task = group.tasks.iter().find(|t| t.window.is_some()).unwrap_or(&group.tasks[0]);
    let usage = group.usage;
    let mut row = json!({"name": task.info.name, "cpu": usage.cpu.map(percent), "memory": size(usage.memory)});
    if let Some(io) = usage.io.filter(|io| *io >= 1024.) {
        row["disk"] = rate(io);
    }
    if let Some(gpu) = usage.gpu.filter(|gpu| *gpu >= 0.1) {
        row["gpu"] = percent(gpu);
    }
    match group.tasks.as_slice() {
        [one] => row["pid"] = json!(one.id.0),
        more => row["processes"] = json!(more.len()),
    }
    if rows::status(task) != "Running" {
        row["status"] = json!(rows::status(task));
    }
    if group.tasks.iter().any(|t| stays(t)) {
        row["can_end"] = json!(false);
    }
    row
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct End {
    name: String,
    pid: Option<u32>,
    why: Option<String>,
}

fn end(call: &Call, so_far: SoFar) -> Result<Answer> {
    let input: End = call.read()?;
    let sample = sample()?;
    let tasks = chosen(&sample, &input)?;
    let info = &tasks[0].info;
    if !call.trusted {
        so_far(json!({"waiting_for": "the person's answer, in a window on their screen"}));
        let mut usage = Usage::default();
        tasks.iter().for_each(|t| usage.add(t.usage));
        let shown = tasks.iter().find_map(|t| t.window.as_ref()).map_or(&info.name, |(_, title)| title);
        let question = ask::Question {
            title: format!("{} wants to end {}", call.who(), info.name),
            why: input.why,
            items: vec![(shown.clone(), info.path.clone(), size(usage.memory))],
            note: "What it has not saved is lost.".into(),
            yes: format!("End {}", info.name),
        };
        match ask::ask(call.who(), question)? {
            ask::Reply::Yes => {}
            ask::Reply::No => return Ok(json!({"ended": false, "answer": "The person said no. Do not ask again."}).into()),
            ask::Reply::Nobody => return Ok(json!({"ended": false, "answer": "The person did not answer."}).into()),
        }
    }
    action::end(&tasks)?;
    Ok(json!({"ended": info.name, "processes": tasks.len()}).into())
}

/// The person may end Explorer and other parts of Windows by hand; an agent may not.
fn stays(task: &Task) -> bool {
    task.info.protected || task.info.windows
}

fn chosen(sample: &Sample, input: &End) -> Result<Vec<Task>> {
    let name = input.name.trim().to_lowercase();
    let named = |t: &Task| {
        let own = t.info.name.to_lowercase();
        own == name || own.strip_suffix(".exe") == Some(&name)
    };
    let mut found: Vec<_> = groups(sample).into_iter().filter(|g| g.tasks.iter().any(|t| named(t))).collect();
    if let Some(pid) = input.pid {
        found.iter_mut().for_each(|g| g.tasks.retain(|t| t.id.0 == pid));
        found.retain(|g| !g.tasks.is_empty());
    }
    let group = match found.as_slice() {
        [] => bail!("{} is not running{}.", input.name, input.pid.map_or(String::new(), |p| format!(" as {p}"))),
        [one] => one,
        more => {
            let pids: Vec<_> = more.iter().map(|g| format!("{} ({})", g.tasks[0].id.0, g.tasks[0].info.path)).collect();
            bail!("Several programs are called that. Say which by pid: {}.", pids.join(", "));
        }
    };
    ensure!(
        !group.tasks.iter().any(|t| stays(t)),
        "{} belongs to Windows, Glaze or another person, and stays.",
        input.name
    );
    Ok(group.tasks.iter().map(|t| (*t).clone()).collect())
}

fn startup_row(item: &Startup) -> Value {
    let mut row = json!({"name": item.name, "on": item.enabled, "by": item.publisher, "for": rows::scope(item), "how": item.source});
    if let Some(image) = &item.image {
        row["program"] = json!(image);
    }
    row
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartupChange {
    name: String,
    on: bool,
}

fn startup_change(input: &StartupChange) -> Result<Answer> {
    let all = startup::list()?;
    let found: Vec<_> = all.iter().filter(|s| s.name.eq_ignore_ascii_case(&input.name)).collect();
    let item = match found.as_slice() {
        [] => bail!("Nothing called {:?} starts with Windows. See startup_programs.", input.name),
        [one] => one,
        _ => bail!("Several programs are registered as {:?}. The person can choose in Task Manager.", input.name),
    };
    let now = item.enabled.context("Windows manages this one itself.")?;
    if now != input.on {
        item.toggle()?;
    }
    Ok(json!({"name": item.name, "on": input.on, "before": now}).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{Id, Info};

    fn task(pid: u32, name: &str, cpu: f64, protected: bool) -> Task {
        Task {
            id: Id(pid, 1),
            info: Arc::new(Info { name: name.into(), path: format!(r"C:\Apps\{name}"), user: "me".into(), protected, ..Default::default() }),
            usage: Usage { cpu: Some(cpu), memory: 1 << 20, ..Default::default() },
            ..Default::default()
        }
    }

    #[test]
    fn programs_come_by_app_and_only_the_persons_own_can_end() {
        let mut explorer = task(12, "explorer.exe", 0., false);
        explorer.info = Arc::new(Info { windows: true, ..(*explorer.info).clone() });
        let sample = Sample {
            tasks: vec![task(10, "browser.exe", 3., false), task(11, "browser.exe", 4., false), task(4, "lsass.exe", 5., true), explorer],
            ..Default::default()
        };
        let value = programs(&sample, &Programs { sort: Sort::Cpu, limit: None });
        assert_eq!(value["programs"][0]["name"], "browser.exe");
        assert_eq!(value["programs"][0]["cpu"], "7.0%");
        assert_eq!(value["programs"][0]["processes"], 2);
        assert_eq!(value["programs"][1]["can_end"], false);

        let end = |name: &str, pid| chosen(&sample, &End { name: name.into(), pid, why: None });
        assert_eq!(end("Browser", None).unwrap().len(), 2);
        assert_eq!(end("browser.exe", Some(11)).unwrap()[0].id.0, 11);
        assert!(end("browser.exe", Some(4)).is_err());
        assert!(end("lsass.exe", None).is_err() && end("explorer.exe", None).is_err());
        assert!(end("nothing", None).is_err());
    }
}
