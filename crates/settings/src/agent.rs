//! What the person's own agents can read and change here (`glaze_agent`, `--agent`): the same
//! table of settings as the pages. What a wrong value could make hard to undo is not in it.
use crate::{
    find, lane, pages,
    setting::{self, Setting, Value},
};
use anyhow::{Context, Result, ensure};
use glaze_agent::{Answer, Call, SoFar};
use glaze_config::programs::Page;
use serde::Deserialize;
use serde_json::{Value as Json, json};

pub fn answer(call: &Call, _: SoFar) -> Result<Answer> {
    lane::com();
    match call.tool.as_str() {
        "windows_settings" => list(&call.read()?),
        "windows_setting_change" => change(&call.read()?),
        other => anyhow::bail!("Settings has no tool {other}."),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    #[serde(default)]
    query: String,
}

fn line(page: Page, setting: &Setting, value: Value) -> Json {
    let mut line = json!({
        "id": setting.id,
        "name": setting.label,
        "page": pages::name(page),
        "value": setting.to_json(value),
    });
    if !setting.detail.is_empty() {
        line["about"] = setting.detail.into();
    }
    match setting.kind {
        setting::Kind::Choice(options, ..) => line["choices"] = json!(options),
        setting::Kind::Level(..) => line["choices"] = json!("0 to 100"),
        _ => {}
    }
    line
}

fn list(ask: &Find) -> Result<Answer> {
    let found: Vec<_> = setting::all()
        .filter(|(page, setting)| find::matches(&ask.query, *page, setting.label, setting.words))
        .filter_map(|(page, setting)| Some(line(page, setting, setting.read()?)))
        .collect();
    Ok(json!({"settings": found}).into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    id: String,
    value: Json,
}

fn change(ask: &Change) -> Result<Answer> {
    let (page, setting) = setting::all()
        .find(|(_, setting)| setting.id == ask.id)
        .with_context(|| format!("There is no setting {}. windows_settings lists them.", ask.id))?;
    let before = setting.read().with_context(|| format!("This PC has no “{}”.", setting.label))?;
    let new = setting.from_json(&ask.value)?;
    setting.write(new)?;
    let now = setting.read().unwrap_or(new);
    ensure!(now != before || now == new, "Windows kept “{}” as it was.", setting.label);
    let mut answer = line(page, setting, now);
    answer["before"] = setting.to_json(before);
    Ok(answer.into())
}
