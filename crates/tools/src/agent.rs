use crate::{devices, disks, events, registry};
use anyhow::{Result, bail};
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

pub fn answer(call: &Call, _: SoFar) -> Result<Answer> {
    Ok(match call.tool.as_str() {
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
