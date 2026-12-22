//! The user's own Wallpaper Engine library, for Glaze: finds the wallpapers they have and turns
//! one into a theme folder. Films and pages stay where they are and are shown as they are; a 2D
//! scene becomes a shader with its layers beside it ([`scene`]). Wallpaper Engine doesn't have to
//! run, and nothing of it is changed or passed on.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

mod effects;
mod package;
mod project;
mod scene;
mod settings;
mod texture;
mod values;

pub use project::{Item, Kind, item};
pub use settings::{Changes, Control, Setting, set, settings};

/// Wallpaper Engine's number on Steam.
const APP: &str = "431960";

/// Says where a theme folder came from.
pub const ORIGIN: &str = "workshop.json";

/// Goes up when scenes come out better, so that they are made again.
const VERSION: u64 = 1;

/// Every wallpaper in the Steam libraries `roots`: from the Workshop, made by the user, and those
/// that come with Wallpaper Engine.
pub fn find(roots: &[PathBuf]) -> Vec<Item> {
    let folders = roots.iter().flat_map(|root| {
        let apps = root.join("steamapps");
        let engine = apps.join("common").join("wallpaper_engine").join("projects");
        [apps.join("workshop").join("content").join(APP), engine.join("myprojects"), engine.join("defaultprojects")]
    });
    let dirs = folders.filter_map(|all| std::fs::read_dir(all).ok()).flatten().filter_map(|entry| Some(entry.ok()?.path()));
    let mut items: Vec<Item> = dirs
        .filter(|dir| dir.join(project::FILE).is_file())
        .filter_map(|dir| project::item(&dir).inspect_err(|e| log::info!("workshop: {}: {e:#}", dir.display())).ok())
        .collect();
    items.sort_by_key(|item| item.title.to_lowercase());
    items
}

/// The wallpaper a dropped or named `path` belongs to: its folder, or a file in it.
pub fn at(path: &Path) -> Option<Item> {
    let named = |name: &str| path.file_name().is_some_and(|file| file.eq_ignore_ascii_case(name));
    let dir = if path.is_dir() { path } else if named(project::FILE) || named("scene.pkg") { path.parent()? } else { return None };
    dir.join(project::FILE).is_file().then(|| project::item(dir).ok()).flatten()
}

/// Wallpaper Engine's own files, where it is installed: scenes can use its pictures.
fn assets(roots: &[PathBuf]) -> Option<PathBuf> {
    roots.iter().map(|root| root.join("steamapps").join("common").join("wallpaper_engine").join("assets")).find(|dir| dir.is_dir())
}

/// The theme folder `item` gets in `themes`.
pub fn folder(item: &Item) -> String {
    let id: String = item.id().chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    format!("workshop-{}", id.trim_matches('-'))
}

/// What a theme folder made here came from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Origin {
    pub page: Option<String>,
    pub dir: PathBuf,
    /// What of it Glaze doesn't show.
    pub missing: Vec<String>,
}

pub fn origin(theme: &Path) -> Option<Origin> {
    let json: Value = serde_json::from_slice(&std::fs::read(theme.join(ORIGIN)).ok()?).ok()?;
    Some(Origin {
        page: json["page"].as_str().map(str::to_owned),
        dir: json["folder"].as_str()?.into(),
        missing: json["missing"].as_array().into_iter().flatten().filter_map(|what| what.as_str().map(str::to_owned)).collect(),
    })
}

/// Makes `item` a theme in the folder `themes` and returns the theme's folder. One that is there
/// already is kept with the user's changes, unless a newer Glaze can make a better one.
pub fn bring_in(item: &Item, roots: &[PathBuf], themes: &Path) -> Result<PathBuf> {
    let to = themes.join(folder(item));
    if to.join(glaze_theme::MANIFEST).is_file() {
        let mut made = Made::read(&to).with_context(|| format!("{} is another wallpaper", to.display()))?;
        if made.scene().is_some() && made.record["version"].as_u64() != Some(VERSION) {
            made.draw(&to, roots)?;
        }
        return Ok(to);
    }
    let project = project::open(&item.dir)?;
    // Made beside its place and then moved there, so that a half-made one is never seen.
    let part = themes.join(format!(".draft-{}", folder(item)));
    clear(&part)?;
    std::fs::create_dir_all(&part).with_context(|| format!("creating {}", part.display()))?;
    let made = fill(&part, &project, roots).and_then(|()| {
        clear(&to)?;
        std::fs::rename(&part, &to).with_context(|| format!("moving it to {}", to.display()))
    });
    if made.is_err() {
        let _ = clear(&part);
    }
    made.map(|()| to)
}

/// Deletes a folder this crate made.
fn clear(dir: &Path) -> Result<()> {
    if dir.is_dir() {
        std::fs::remove_dir_all(dir).with_context(|| format!("clearing {}", dir.display()))?;
    }
    Ok(())
}

/// A theme folder made here: its `theme.json`, and what it was made from.
struct Made {
    theme: Value,
    record: Value,
}

impl Made {
    fn read(dir: &Path) -> Result<Self> {
        let json = |name: &str| -> Result<Value> { Ok(serde_json::from_slice(&std::fs::read(dir.join(name))?)?) };
        Ok(Self { theme: json(glaze_theme::MANIFEST)?, record: json(ORIGIN)? })
    }

    fn write(&self, dir: &Path) -> Result<()> {
        // The record first: the theme is what others follow.
        for (name, value) in [(ORIGIN, &self.record), (glaze_theme::MANIFEST, &self.theme)] {
            let part = dir.join(format!("{name}.part"));
            std::fs::write(&part, serde_json::to_vec_pretty(value)?).and_then(|()| std::fs::rename(&part, dir.join(name))).with_context(|| format!("writing {name}"))?;
        }
        Ok(())
    }

    /// The folder in the theme's that holds the scene. `None` when it isn't one, or was made
    /// something else in the editor since.
    fn scene(&self) -> Option<&str> {
        let source = self.theme["wallpaper"]["source"].as_str()?;
        source.split_once('/').map(|(folder, _)| folder).filter(|folder| folder.starts_with(SCENE))
    }

    /// Its settings: a page's are in its theme, a scene's beside what was made with them.
    fn properties(&mut self) -> Option<&mut Map<String, Value>> {
        let scene = self.scene().is_some();
        let properties = if scene { self.record.get_mut("properties") } else { self.theme.pointer_mut("/wallpaper/wallpaper_engine/properties") };
        properties?.as_object_mut()
    }

    /// The folder of the wallpaper it was made from.
    fn from(&self) -> Result<&Path> {
        self.record["folder"].as_str().map(Path::new).context("it doesn't say where it is from")
    }

    /// Makes the scene again, with the settings it has now.
    fn draw(&mut self, dir: &Path, roots: &[PathBuf]) -> Result<()> {
        let mut project = project::open(self.from()?)?;
        for (id, property) in self.properties().into_iter().flatten() {
            if let Some(own) = project.properties.get_mut(id) {
                own["value"] = property["value"].clone();
            }
        }
        let before = self.scene().map(str::to_owned);
        let drawn = draw(dir, &project, roots)?;
        self.theme["wallpaper"] = drawn.wallpaper;
        self.record = record(&project, drawn.missing, drawn.properties);
        self.write(dir)?;
        if let Some(before) = before {
            let _ = clear(&dir.join(before));
        }
        Ok(())
    }
}

/// What the folder of a scene in its theme's folder starts with; a number follows.
const SCENE: &str = "scene-";

struct Drawn {
    wallpaper: Value,
    missing: BTreeSet<String>,
    /// The settings that change something in it.
    properties: Map<String, Value>,
}

/// Makes the scene of `project` in a new folder in `to`.
fn draw(to: &Path, project: &project::Project, roots: &[PathBuf]) -> Result<Drawn> {
    let files = package::Files::of(project.file.parent().unwrap_or(&project.item.dir), assets(roots).as_deref())?;
    let name = project.file.file_name().unwrap_or_default().to_string_lossy();
    let values = project.properties.iter().filter_map(|(id, property)| Some((id.clone(), property.get("value")?.clone()))).collect();
    let scene = scene::build(&files, &files.json(&name)?, values)?;
    let folder = (1u32..).map(|n| format!("{SCENE}{n}")).find(|name| !to.join(name).exists()).context("no free folder name")?;
    std::fs::create_dir_all(to.join(&folder))?;
    let write = |name: &str, bytes: &[u8]| std::fs::write(to.join(&folder).join(name), bytes).with_context(|| format!("writing {name}"));
    let wallpaper = match &scene.film {
        Some(film) => {
            write("film.mp4", film)?;
            json!({ "kind": "video", "source": format!("{folder}/film.mp4") })
        }
        None => {
            write("scene.wgsl", scene.code.as_bytes())?;
            for (name, bytes) in &scene.images {
                write(name, bytes)?;
            }
            let images: Vec<Value> = scene.images.iter().enumerate().map(|(i, (name, _))| json!({ "source": format!("{folder}/{name}"), "binding": i * 2 + 1 })).collect();
            json!({ "kind": "shader", "source": format!("{folder}/scene.wgsl"), "images": images, "fps": scene.fps })
        }
    };
    let properties = project.properties.iter().filter(|(id, _)| scene.used.contains(*id)).map(|(id, property)| (id.clone(), property.clone())).collect();
    Ok(Drawn { wallpaper, missing: scene.missing, properties })
}

fn record(project: &project::Project, missing: BTreeSet<String>, properties: Map<String, Value>) -> Value {
    let item = &project.item;
    json!({ "version": VERSION, "page": item.page(), "folder": item.dir, "missing": missing, "properties": properties })
}

fn fill(to: &Path, project: &project::Project, roots: &[PathBuf]) -> Result<()> {
    let item = &project.item;
    let there = || if project.file.is_file() { Ok(()) } else { bail!("{} is missing", project.file.display()) };
    let (mut missing, mut properties) = (BTreeSet::new(), Map::new());
    let wallpaper = match item.kind {
        Kind::Video => {
            there()?;
            json!({ "kind": "video", "source": project.file })
        }
        Kind::Web => {
            there()?;
            json!({ "kind": "web", "url": project.file, "interactive": true, "wallpaper_engine": { "audio": project.audio, "properties": project.properties } })
        }
        Kind::Program => bail!("it is a program, and Glaze doesn't run programs from the Workshop"),
        Kind::Scene => {
            let drawn = draw(to, project, roots)?;
            (missing, properties) = (drawn.missing, drawn.properties);
            drawn.wallpaper
        }
    };
    if let Some(preview) = &item.preview {
        let kind = preview.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        std::fs::copy(preview, to.join(format!("preview.{kind}")))?;
    }
    let theme = json!({ "name": item.title, "wallpaper": wallpaper });
    Made { theme, record: record(project, missing, properties) }.write(to)?;
    glaze_theme::LoadedTheme::load(to).map(drop)
}

#[cfg(test)]
mod tests;
