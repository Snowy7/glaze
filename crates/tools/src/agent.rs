use crate::{
    app::Page,
    system::{self, Action, Entry},
};
use crate::{devices, disks, events, registry};
use anyhow::{Context, Result, bail, ensure};
use glaze_agent::{Answer, Call, SoFar};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    path: String,
    name: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Devices {
    hidden: bool,
    problems: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inspect {
    page: Page,
    lookup: Option<String>,
    find: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    page: Page,
    action: Action,
    id: String,
    value: Option<String>,
    index: Option<usize>,
}

pub fn answer(call: &Call, so_far: SoFar) -> Result<Answer> {
    Ok(match call.tool.as_str() {
        "system_list" => {
            let Inspect { page, lookup, find } = call.read()?;
            ensure!(
                matches!(
                    page,
                    Page::Variables
                        | Page::Hosts
                        | Page::Scheduled
                        | Page::Connections
                        | Page::Startup
                        | Page::Fonts
                ),
                "Choose a system page."
            );
            let mut rows = system::list(page)?;
            if let Some(ip) = lookup {
                ensure!(
                    page == Page::Connections && rows.iter().any(|i| i.original == ip),
                    "Choose a current connection."
                );
                return Ok(json!({"name":system::lookup(&ip)?}).into());
            }
            if let Some(find) = find {
                let q = find.to_lowercase();
                rows.retain(|i| {
                    format!("{} {} {}", i.name, i.summary, i.detail)
                        .to_lowercase()
                        .contains(&q)
                });
            }
            json!({"items":rows})
        }
        "system_change" => {
            use glaze_app::ask;
            let Edit {
                page,
                action,
                id,
                value,
                index,
            } = call.read()?;
            ensure!(
                matches!(
                    page,
                    Page::Variables | Page::Hosts | Page::Scheduled | Page::Startup | Page::Fonts
                ),
                "Choose a changeable page."
            );
            let item = if page == Page::Fonts && action == Action::Install {
                Entry {
                    name: id,
                    ..Default::default()
                }
            } else {
                let rows = system::list(page)?;
                if let Some(item) = rows.into_iter().find(|i| i.id == id) {
                    item
                } else if action == Action::Save && page == Page::Variables {
                    let (scope, name) = id.split_once('/').context("Use You/name or PC/name.")?;
                    ensure!(matches!(scope, "You" | "PC"), "Choose You or PC.");
                    Entry {
                        name: name.into(),
                        summary: scope.into(),
                        id,
                        ..Default::default()
                    }
                } else if action == Action::Save && page == Page::Hosts {
                    Entry {
                        name: id,
                        ..Default::default()
                    }
                } else {
                    bail!("Refresh the list and choose an item.")
                }
            };
            ensure!(action != Action::Save || value.is_some(), "Enter a value.");
            let change = system::plan(
                page,
                item,
                action,
                value.unwrap_or_default(),
                index.unwrap_or(0),
            )?;
            so_far(json!({"waiting_for":"confirmation"}));
            let question = ask::Question {
                title: format!("{} wants to change {}", call.who(), page.title()),
                items: change
                    .description()
                    .lines()
                    .map(|s| (s.to_string(), String::new(), String::new()))
                    .collect(),
                note: if change.admin() {
                    "Windows may ask for administrator approval.".into()
                } else {
                    String::new()
                },
                yes: action.label().into(),
                why: None,
            };
            if ask::ask(call.who(), question)? != ask::Reply::Yes {
                return Ok(json!({"applied":false}).into());
            }
            crate::admin::Task::System(change).run()?;
            json!({"applied":true})
        }
        "registry_read" => {
            let Read { path, name } = call.read()?;
            let path = registry::canonical(&path)?;
            let key = registry::read(&path)?;
            let values: Vec<_> = key
                .values
                .iter()
                .filter(|v| {
                    name.as_ref()
                        .is_none_or(|n| n.eq_ignore_ascii_case(&v.name))
                })
                .map(|v| json!({"name":v.name,"type":v.kind(),"data":v.display()}))
                .collect();
            json!({"path":path,"keys":key.keys,"values":values})
        }
        "events_find" => json!({"events":events::find(call.read()?)?}),
        "devices" => {
            let input: Devices = call.read()?;
            let mut all = devices::list(input.hidden)?;
            all.retain(|d| !input.problems || d.code != 0);
            json!({"devices":all})
        }
        "disks" => {
            let _: Empty = call.read()?;
            json!({"disks":disks::list()?})
        }
        other => bail!("System Tools has no tool {other}."),
    }
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_read_parameters_are_accepted() {
        for name in ["registry_read", "events_find", "devices", "disks"] {
            let call = Call {
                tool: name.into(),
                input: json!({"delete":true}),
                who: String::new(),
                trusted: true,
            };
            assert!(answer(&call, &|_| {}).is_err());
        }
    }
}
