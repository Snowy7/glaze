//! `project.json`: what a wallpaper is called, what kind it is and what can be set on it.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value};

use crate::package::{inside, parse};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Video,
    Web,
    Scene,
    /// A program of its own. Glaze doesn't run those from the Workshop.
    Program,
}

/// A wallpaper of the Wallpaper Engine library, where it lies.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub dir: PathBuf,
    pub title: String,
    pub kind: Kind,
    pub preview: Option<PathBuf>,
    pub tags: Vec<String>,
}

impl Item {
    /// Its folder's name: the Workshop's number, or the user's own name for it.
    pub fn id(&self) -> String {
        self.dir.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// Its page in the Workshop.
    pub fn page(&self) -> Option<String> {
        let id = self.id();
        (id.len() > 5 && id.bytes().all(|b| b.is_ascii_digit())).then(|| format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}"))
    }
}

/// What it takes to show a wallpaper.
#[derive(Debug)]
pub struct Project {
    pub item: Item,
    /// The film, page or scene itself.
    pub file: PathBuf,
    /// Its settings with the values they have now, by id.
    pub properties: Map<String, Value>,
    /// The page listens to what is playing.
    pub audio: bool,
}

pub const FILE: &str = "project.json";

/// The kind and preview are enough to list it; [`open`] reads the rest.
pub fn item(dir: &Path) -> Result<Item> {
    list(dir, &read(dir)?)
}

fn list(dir: &Path, json: &Value) -> Result<Item> {
    let kind = match json["type"].as_str().unwrap_or("").to_lowercase().as_str() {
        "video" => Kind::Video,
        "web" => Kind::Web,
        "scene" => Kind::Scene,
        "application" => Kind::Program,
        // A set of values for another wallpaper.
        "" if json["dependency"].is_string() => item(&beside(dir, json)?)?.kind,
        other => bail!("wallpapers of the kind {other:?} aren't known"),
    };
    let text = |key: &str| json[key].as_str().map(str::trim).filter(|text| !text.is_empty());
    Ok(Item {
        dir: dir.to_owned(),
        title: text("title").map_or_else(|| dir.file_name().unwrap_or_default().to_string_lossy().into_owned(), str::to_owned),
        kind,
        preview: text("preview").and_then(|name| inside(dir, name)).filter(|path| path.is_file()),
        tags: json["tags"].as_array().into_iter().flatten().filter_map(|tag| tag.as_str().map(str::to_owned)).collect(),
    })
}

fn read(dir: &Path) -> Result<Value> {
    let path = dir.join(FILE);
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    parse(&bytes).with_context(|| format!("in {}", path.display()))
}

/// The wallpaper a preset is for, which lies beside it.
fn beside(dir: &Path, json: &Value) -> Result<PathBuf> {
    let id = json["dependency"].as_str().unwrap_or("");
    let found = dir.parent().and_then(|all| inside(all, id)).filter(|other| other != dir && other.join(FILE).is_file());
    found.with_context(|| format!("it needs the wallpaper {id}, which isn't here"))
}

pub fn open(dir: &Path) -> Result<Project> {
    let json = read(dir)?;
    let item = list(dir, &json)?;
    if !json["type"].is_string() {
        let mut project = open(&beside(dir, &json)?)?;
        for (id, value) in json["preset"].as_object().into_iter().flatten() {
            if let Some(property) = project.properties.get_mut(id).and_then(Value::as_object_mut) {
                property.insert("value".to_owned(), value.clone());
            }
        }
        project.item = Item { preview: item.preview.or(project.item.preview), ..item };
        return Ok(project);
    }
    let name = json["file"].as_str().context("it doesn't name its file")?;
    let file = inside(dir, name).with_context(|| format!("{name:?} isn't a file of it"))?;
    let general = &json["general"];
    let words = &general["localization"]["en-us"];
    let mut properties = general["properties"].as_object().cloned().unwrap_or_default();
    for property in properties.values_mut() {
        label(property, words);
        for option in property["options"].as_array_mut().into_iter().flatten() {
            label(option, words);
        }
    }
    Ok(Project { item, file, properties, audio: general["supportsaudioprocessing"].as_bool() == Some(true) })
}

/// Puts plain English in `text` and `label`: they can name a translation, and can hold HTML.
fn label(of: &mut Value, words: &Value) {
    for key in ["text", "label"] {
        if let Some(text) = of.get(key).and_then(Value::as_str) {
            let known = words[text].as_str().unwrap_or(text);
            let known = match known {
                "ui_browse_properties_scheme_color" => "Color",
                other => other,
            };
            of[key] = Value::String(plain(known));
        }
    }
}

/// `text` without its HTML.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in text.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => {
                tag = false;
                out.push(' ');
            }
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    let out = [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")].iter().fold(out, |text, (from, to)| text.replace(from, to));
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_plain_english() {
        let words = serde_json::json!({ "ui_speed": "<b>Speed</b> &amp; <small>pace</small><br/>" });
        let mut property = serde_json::json!({ "text": "ui_speed", "options": [] });
        label(&mut property, &words);
        assert_eq!(property["text"], "Speed & pace");
        assert_eq!(plain("a < b"), "a");
        assert_eq!(plain("5 > 3"), "5 > 3");
    }
}
