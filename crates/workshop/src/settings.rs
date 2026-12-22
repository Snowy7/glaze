//! What can be set on a wallpaper that was brought in, and setting it. A page is told its settings
//! when it starts; a scene is made again with them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

use crate::values::{list, number, word};
use crate::{Made, project};

/// How a setting is set, and what it takes.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Switch,
    Slider { min: f64, max: f64, step: f64 },
    /// Values and what they are called.
    Choice(Vec<(Value, String)>),
    /// `#rrggbb`.
    Color,
    Text,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub id: String,
    pub label: String,
    pub control: Control,
    pub value: Value,
}

/// The settings of the wallpaper in the theme folder `theme`, in its own order.
pub fn settings(theme: &Path) -> Vec<Setting> {
    let Ok(mut made) = Made::read(theme) else { return Vec::new() };
    let mut all: Vec<_> = made
        .properties()
        .into_iter()
        .flatten()
        .filter_map(|(id, property)| Some((["order", "index"].iter().find_map(|key| property[key].as_f64()).unwrap_or(0.0), setting(id, property)?)))
        .collect();
    all.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    all.into_iter().map(|(_, setting)| setting).collect()
}

/// Headings, notes and pickers for files have nothing to set here.
fn setting(id: &str, property: &Value) -> Option<Setting> {
    let value = &property["value"];
    let (control, value) = match property["type"].as_str()? {
        "bool" => (Control::Switch, json!(value.as_bool().or_else(|| Some(number(value)? != 0.0)).unwrap_or(false))),
        "slider" => {
            let (min, max) = range(property);
            let step = property["step"].as_f64().filter(|step| *step > 0.0).unwrap_or(if property["fraction"] == false { 1.0 } else { 0.01 });
            (Control::Slider { min, max, step }, json!(number(value).map_or(min, |n| f64::from(n).clamp(min, max))))
        }
        "combo" => {
            let options = property["options"].as_array()?.iter().map(|option| {
                (option["value"].clone(), option["label"].as_str().map_or_else(|| word(&option["value"]), str::to_owned))
            });
            (Control::Choice(options.collect()), value.clone())
        }
        "color" => {
            let hex: String = list::<3>(value)?.iter().map(|part| format!("{:02x}", (part.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
            (Control::Color, json!(format!("#{hex}")))
        }
        "textinput" => (Control::Text, json!(word(value))),
        _ => return None,
    };
    let label = property["text"].as_str().filter(|text| !text.is_empty()).unwrap_or(id);
    Some(Setting { id: id.to_owned(), label: label.to_owned(), control, value })
}

fn range(property: &Value) -> (f64, f64) {
    let min = property["min"].as_f64().unwrap_or(0.0);
    (min, property["max"].as_f64().filter(|max| *max > min).unwrap_or(min + 1.0))
}

/// `value` as the wallpaper has it for its setting `property`.
fn written(property: &Value, value: &Value) -> Result<Value> {
    let takes = |what: &str| format!("it takes {what}, not {value}");
    Ok(match property["type"].as_str().unwrap_or_default() {
        "bool" => json!(value.as_bool().with_context(|| takes("true or false"))?),
        "slider" => {
            let (min, max) = range(property);
            json!(value.as_f64().with_context(|| takes(&format!("a number from {min} to {max}")))?.clamp(min, max))
        }
        "combo" => {
            let options = || property["options"].as_array().into_iter().flatten().map(|option| &option["value"]);
            options().find(|option| word(option) == word(value)).cloned().with_context(|| takes(&format!("one of {}", options().map(word).collect::<Vec<_>>().join(", "))))?
        }
        "color" => {
            let part = |hex: &str, at: usize| Some(f32::from(u8::from_str_radix(hex.get(at..at + 2)?, 16).ok()?) / 255.0);
            let hex = value.as_str().and_then(|text| text.strip_prefix('#')).filter(|hex| hex.len() == 6);
            let color = hex.and_then(|hex| Some([part(hex, 0)?, part(hex, 2)?, part(hex, 4)?])).with_context(|| takes("a color such as #2f6feb"))?;
            json!(color.map(|part| format!("{part:.5}")).join(" "))
        }
        "textinput" => json!(value.as_str().with_context(|| takes("text"))?),
        other => bail!("a setting of the kind {other:?} can't be set here"),
    })
}

/// Settings to change, by id. `None` is what the wallpaper's maker chose.
pub type Changes = BTreeMap<String, Option<Value>>;

/// Sets `changes` on the wallpaper in the theme folder `theme`. A page gets them in its theme, and
/// a scene is made again. `roots` are the Steam libraries.
pub fn set(theme: &Path, changes: &Changes, roots: &[PathBuf]) -> Result<()> {
    // Two at once would write over each other.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut made = Made::read(theme)?;
    let first = match changes.values().any(Option::is_none) {
        true => project::open(made.from()?)?.properties,
        false => Map::new(),
    };
    let mut changed = false;
    let properties = made.properties().context("it has no settings")?;
    for (id, value) in changes {
        let property = properties.get_mut(id).with_context(|| format!("it has no setting {id:?}"))?;
        let value = match value {
            Some(value) => written(property, value).with_context(|| id.clone())?,
            None => first.get(id).map_or(Value::Null, |property| property["value"].clone()),
        };
        if property["value"] != value {
            property["value"] = value;
            changed = true;
        }
    }
    match changed {
        true if made.scene().is_some() => made.draw(theme, roots),
        true => made.write(theme),
        false => Ok(()),
    }
}
