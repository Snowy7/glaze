//! Installed widgets and plugins: the user's folders first, then the bundled
//! ones; the first folder with a given id wins.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::layout::Instance;
use crate::manifest::{PLUGIN_MANIFEST, PluginManifest, Preset, Setting, WidgetManifest};

/// The setting that keeps a widget above the windows. Every widget has it but those made to be
/// there. It lives among an instance's settings, where an older Glaze passes over it.
pub const ON_TOP: &str = "on_top";

pub struct Installed {
    pub manifest: WidgetManifest,
}

/// Every installed widget, by id.
#[derive(Default)]
pub struct Registry {
    pub widgets: BTreeMap<String, Installed>,
}

/// Where plugins live: `%APPDATA%\glaze\plugins`, then the bundled `plugins/`.
pub fn plugin_roots() -> Vec<PathBuf> {
    roots(
        crate::files::user("plugins").ok(),
        crate::files::bundled_plugins(),
    )
}

fn roots(user: Option<PathBuf>, bundled: Option<PathBuf>) -> Vec<PathBuf> {
    user.into_iter()
        .chain(bundled)
        .filter(|dir| dir.is_dir())
        .collect()
}

impl Installed {
    /// Whether this widget stands above the windows: made for it, or told to.
    pub fn floats(&self, instance: &Instance) -> bool {
        self.manifest.preset == Preset::Overlay
            || instance.settings.get(ON_TOP).and_then(Value::as_bool).unwrap_or(false)
    }
}

impl Registry {
    pub fn get(&self, id: &str) -> Option<&Installed> {
        self.widgets.get(id)
    }

    /// Whether this one stands above the windows ([`Installed::floats`]).
    pub fn floats(&self, instance: &Instance) -> bool {
        self.get(&instance.widget).is_some_and(|installed| installed.floats(instance))
    }

    /// The installed widget that replaced `old` (its manifest's `replaces`), with the settings
    /// an instance of `old` gets. None while `old` itself is installed: a folder wins.
    pub fn replacement(&self, old: &str) -> Option<(&str, &Map<String, Value>)> {
        if self.widgets.contains_key(old) {
            return None;
        }
        self.widgets.iter().find_map(|(id, installed)| {
            let settings = installed.manifest.replaces.get(old)?;
            Some((id.as_str(), settings))
        })
    }
}

/// Finds an installed plugin by id, reading its manifest from disk.
pub fn find_plugin(id: &str) -> Option<(PluginManifest, PathBuf)> {
    let roots = plugin_roots();
    roots.iter().map(|root| root.join(id)).find_map(|dir| {
        if !dir.join(PLUGIN_MANIFEST).is_file() {
            return None;
        }
        PluginManifest::load(&dir)
            .inspect_err(|e| log::warn!("{e:#}"))
            .ok()
            .map(|manifest| (manifest, dir))
    })
}

/// Built-ins are compiled settings schemas, never executable HTML. Studio uses the same schemas.
pub fn builtins() -> Registry {
    let mut widgets = BTreeMap::new();
    let manifest = WidgetManifest::parse(include_str!("catalog/calendar.json"), "calendar")
        .expect("built-in schema");
    widgets.insert("calendar".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/clock.json"), "clock")
        .expect("built-in schema");
    widgets.insert("clock".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/countdown.json"), "countdown")
        .expect("built-in schema");
    widgets.insert("countdown".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/crypto.json"), "crypto")
        .expect("built-in schema");
    widgets.insert("crypto".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/heatmap.json"), "heatmap")
        .expect("built-in schema");
    widgets.insert("heatmap".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/launcher.json"), "launcher")
        .expect("built-in schema");
    widgets.insert("launcher".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/media-pill.json"), "media-pill")
        .expect("built-in schema");
    widgets.insert("media-pill".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/notes.json"), "notes")
        .expect("built-in schema");
    widgets.insert("notes".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/now-playing.json"), "now-playing")
        .expect("built-in schema");
    widgets.insert("now-playing".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/photo.json"), "photo")
        .expect("built-in schema");
    widgets.insert("photo".into(), Installed { manifest });
    let manifest =
        WidgetManifest::parse(include_str!("catalog/quick-toggles.json"), "quick-toggles")
            .expect("built-in schema");
    widgets.insert("quick-toggles".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/quote.json"), "quote")
        .expect("built-in schema");
    widgets.insert("quote".into(), Installed { manifest });
    let manifest =
        WidgetManifest::parse(include_str!("catalog/rss.json"), "rss").expect("built-in schema");
    widgets.insert("rss".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(
        include_str!("catalog/system-monitor.json"),
        "system-monitor",
    )
    .expect("built-in schema");
    widgets.insert("system-monitor".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/timer.json"), "timer")
        .expect("built-in schema");
    widgets.insert("timer".into(), Installed { manifest });
    let manifest =
        WidgetManifest::parse(include_str!("catalog/todo.json"), "todo").expect("built-in schema");
    widgets.insert("todo".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/weather.json"), "weather")
        .expect("built-in schema");
    widgets.insert("weather".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/steam.json"), "steam")
        .expect("built-in schema");
    widgets.insert("steam".into(), Installed { manifest });
    let manifest = WidgetManifest::parse(include_str!("catalog/epic.json"), "epic")
        .expect("built-in schema");
    widgets.insert("epic".into(), Installed { manifest });
    for (id, definition) in crate::custom::catalog() {
        match definition.manifest(&id) {
            Ok(manifest) => { widgets.insert(id, Installed { manifest }); }
            Err(error) => log::warn!("Custom widget {id}: {error}"),
        }
    }
    for (id, manifest) in component_faces() {
        widgets.entry(id).or_insert(Installed { manifest });
    }
    for Installed { manifest } in widgets.values_mut() {
        if manifest.preset == Preset::Desktop && manifest.setting(ON_TOP).is_none() {
            manifest.settings.push(Setting::Boolean {
                key: ON_TOP.into(),
                label: "Stay on top".into(),
                group: None,
                faces: None,
                when: BTreeMap::new(),
                default: false,
            });
        }
    }
    Registry { widgets }
}

/// Every WebAssembly component plugin's faces as widgets `<plugin>--<face>` (docs/plugins.md), so
/// the "+" picker, sizing and Studio treat them like any widget; the shell draws them as
/// `Widget::Plugin`. User installs shadow bundled ones.
fn component_faces() -> Vec<(String, WidgetManifest)> {
    let mut out: Vec<(String, WidgetManifest)> = Vec::new();
    let dirs = plugin_roots().into_iter().filter_map(|root| std::fs::read_dir(root).ok()).flat_map(|d| d.flatten().map(|e| e.path()));
    for dir in dirs.filter(|d| d.join(PLUGIN_MANIFEST).is_file()) {
        let Ok(plugin) = PluginManifest::load(&dir) else { continue };
        if plugin.component.is_none() {
            continue;
        }
        for face in &plugin.faces {
            let id = format!("{}--{}", plugin.id, face.id);
            if out.iter().any(|(known, _)| *known == id) {
                continue;
            }
            let size = &face.size;
            let manifest = serde_json::json!({
                "id": id,
                "name": format!("{} · {}", plugin.name, face.name),
                "description": format!("From the {} plugin", plugin.name),
                "category": "Plugins",
                "size": { "default": size.default, "min": size.min.unwrap_or(size.default), "max": size.max },
                // The face's options are the widget's settings: Studio's form and the widget's
                // Options… menu edit them per instance (docs/plugins.md, "Face options").
                "settings": face.options,
            });
            match serde_json::from_value::<WidgetManifest>(manifest) {
                Ok(manifest) => out.push((id, manifest)),
                Err(e) => log::warn!("plugin {} face {}: {e}", plugin.id, face.id),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// A face's `options` become its widget's settings: they parse as the settings schema, fill
    /// their defaults, refuse bad values and persist in the instance's `settings`.
    #[test]
    fn every_widget_can_stay_on_top() {
        use serde_json::json;
        let registry = builtins();
        assert_eq!(registry.get("media-pill").unwrap().manifest.setting(ON_TOP), None, "it always is");
        let mut instance: Instance = serde_json::from_value(json!({
            "instance": "clock-1", "widget": "clock", "monitor": "", "cell": [0, 0], "size": [6, 4],
        })).unwrap();
        assert!(!registry.floats(&instance));
        instance.settings = registry.get("clock").unwrap().manifest
            .check_settings(Map::from_iter([(ON_TOP.to_owned(), json!(true))])).unwrap();
        assert!(registry.floats(&instance));
    }

    #[test]
    fn face_options_parse_default_and_persist_as_widget_settings() {
        use crate::layout::Layout;
        use serde_json::{Map, json};
        let t3: serde_json::Value = serde_json::from_str(include_str!("../../../plugins/t3/plugin.json")).unwrap();
        let running = t3["faces"].as_array().unwrap().iter().find(|f| f["id"] == "running").unwrap();
        // The same JSON `component_faces` builds.
        let manifest: crate::manifest::WidgetManifest = serde_json::from_value(json!({
            "id": "t3--running", "name": "T3 · Running now", "description": "From the T3 plugin", "category": "Plugins",
            "size": { "default": [8, 5], "min": [4, 3], "max": [12, 10] }, "settings": running["options"],
        }))
        .unwrap();
        let keys: Vec<&str> = manifest.settings.iter().map(|s| s.key()).collect();
        assert_eq!(keys, ["show-subagents", "show-finished", "max-items"]);
        let saved = Map::from_iter([("show-subagents".to_owned(), json!(false)), ("variant".to_owned(), json!("running"))]);
        let resolved = manifest.resolve_settings(&saved);
        assert_eq!(resolved["show-subagents"], json!(false), "a saved value wins");
        assert_eq!(resolved["show-finished"], json!(true), "a missing one is its default");
        assert_eq!(resolved["max-items"].as_f64(), Some(20.0));
        assert!(manifest.check_settings(Map::from_iter([("show-subagents".to_owned(), json!("yes"))])).is_err());
        assert!(manifest.check_settings(Map::from_iter([("nope".to_owned(), json!(1))])).is_err());
        // Stored in the instance's settings, beside what was there.
        let dir = std::env::temp_dir().join(format!("glaze-face-options-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("widgets.json");
        let mut layout = Layout::starter(r"\\.\DISPLAY1", 40, 20, &[("t3--running", [8, 5])]);
        let id = layout.instances[0].instance.clone();
        assert!(crate::manifest::valid_id(&id), "{id}");
        layout.instances[0].settings = saved.clone();
        let checked = manifest.check_settings(Map::from_iter([("max-items".to_owned(), json!(8))])).unwrap();
        layout.set_settings(&id, checked).unwrap();
        layout.save(&path).unwrap();
        let back = Layout::load(&path).unwrap();
        assert_eq!(back.instances[0].settings["max-items"].as_f64(), Some(8.0));
        assert_eq!(back.instances[0].settings["variant"], json!("running"), "other keys are kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_size_from_min_to_max_is_allowed_one_cell_at_a_time() {
        for installed in super::builtins().widgets.values() {
            let manifest = &installed.manifest;
            // Custom widgets (registered here too) may leave max open or skip the category.
            let max = manifest.size.max.unwrap_or([16; 2]);
            let compiled = ["clock", "calendar", "weather", "notes", "heatmap"];
            if compiled.contains(&manifest.id.as_str()) {
                assert!(manifest.category.is_some(), "{} has a picker category", manifest.id);
            }
            let sizes: Vec<_> = manifest.size.sizes([16; 2]).collect();
            assert!(sizes.contains(&manifest.size.default));
            let span = (max[0] - manifest.size.min[0] + 1) * (max[1] - manifest.size.min[1] + 1);
            assert_eq!(sizes.len() as u32, span, "{}: dense", manifest.id);
            for size in sizes {
                assert_eq!(manifest.fit_size(size.map(f64::from), size), Some(size));
                assert_eq!(manifest.clamp_size(size), size);
            }
        }
        let registry = super::builtins();
        let weather = &registry.get("weather").unwrap().manifest;
        assert_eq!(weather.fit_size([10.0, 12.0], [8, 10]), Some([8, 10]));
        assert_eq!(weather.fit_size([4.0, 4.0], [2, 2]), None);
        assert_eq!(weather.clamp_size([1, 1]), weather.size.min);
    }
    use super::*;
    #[test]
    fn every_builtin_schema_and_replacement_survives_without_html() {
        let registry = builtins();
        // Plugin faces and user widgets are optional; only the native catalog is guaranteed.
        for id in [
            "calendar", "clock", "countdown", "crypto", "heatmap", "launcher", "media-pill",
            "notes", "now-playing", "photo", "quick-toggles", "quote", "rss", "system-monitor",
            "timer", "todo", "weather",
        ] {
            assert!(registry.get(id).is_some(), "missing native widget: {id}");
        }
        assert_eq!(registry.replacement("analog-clock").unwrap().0, "clock");
        assert_eq!(
            registry
                .get("notes")
                .unwrap()
                .manifest
                .resolve_settings(&Map::new())["fontScale"]
                .as_f64(),
            Some(1.0)
        );
    }
}
