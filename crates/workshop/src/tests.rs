use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;
use crate::package::tests::pack;
use crate::texture::tests::plain;

/// A fresh folder for one test.
pub fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("glaze-workshop-{}", std::process::id())).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A Steam library with one Workshop item `id` made of `files`.
fn library(name: &str, id: &str, project: &Value, files: &[(&str, &[u8])]) -> (PathBuf, PathBuf) {
    let root = folder(name);
    let dir = ["steamapps", "workshop", "content", "431960", id].iter().fold(root.clone(), |dir, part| dir.join(part));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("project.json"), project.to_string()).unwrap();
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    (root, dir)
}

fn theme(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("theme.json")).unwrap()).unwrap()
}

#[test]
fn films_and_pages_stay_where_they_are() {
    let project = json!({ "title": " Night train ", "type": "Video", "file": "train.mp4", "preview": "preview.gif", "tags": ["Anime"] });
    let (root, dir) = library("film", "812345678", &project, &[("train.mp4", b"film"), ("preview.gif", b"GIF")]);
    let themes = root.join("themes");
    let roots = [root];
    let found = find(&roots);
    assert_eq!((found.len(), &found[0].title[..], found[0].kind), (1, "Night train", Kind::Video));
    let made = bring_in(&found[0], &roots, &themes).unwrap();
    assert_eq!(made, themes.join("workshop-812345678"));
    assert_eq!(theme(&made)["wallpaper"]["source"], json!(dir.join("train.mp4")));
    assert!(made.join("preview.gif").is_file());
    let origin = origin(&made).unwrap();
    assert_eq!((origin.dir, origin.missing.len()), (dir.clone(), 0));
    assert_eq!(origin.page.unwrap(), "https://steamcommunity.com/sharedfiles/filedetails/?id=812345678");

    // The user's changes stay when it is used again.
    let mut changed = theme(&made);
    changed["wallpaper"]["speed"] = json!(0.5);
    std::fs::write(made.join("theme.json"), changed.to_string()).unwrap();
    bring_in(&found[0], &roots, &themes).unwrap();
    assert_eq!(theme(&made), changed);
    std::fs::remove_file(dir.join("train.mp4")).unwrap();
    std::fs::remove_dir_all(&made).unwrap();
    assert!(bring_in(&found[0], &roots, &themes).is_err());
    assert_eq!(std::fs::read_dir(&themes).unwrap().count(), 0, "nothing half made is left");
}

#[test]
fn a_page_keeps_its_settings_and_a_preset_changes_them() {
    let project = json!({
        "title": "Visualizer", "type": "web", "file": "index.html",
        "general": {
            "supportsaudioprocessing": true,
            "localization": { "en-us": { "ui_bars": "Bars" } },
            "properties": { "bars": { "type": "slider", "text": "ui_bars", "min": 8, "max": 128, "value": 64, "order": 0 } },
        },
    });
    let (root, dir) = library("page", "900000001", &project, &[("index.html", b"<p>")]);
    let preset = dir.parent().unwrap().join("900000002");
    std::fs::create_dir_all(&preset).unwrap();
    std::fs::write(preset.join("project.json"), json!({ "title": "Few bars", "dependency": "900000001", "preset": { "bars": 16, "gone": 1 } }).to_string()).unwrap();
    let roots = [root.clone()];
    let bring = |id: &str| {
        let item = find(&roots).into_iter().find(|item| item.id() == id).unwrap();
        theme(&bring_in(&item, &roots, &root.join("themes")).unwrap())
    };
    let page = bring("900000001");
    assert_eq!(page["wallpaper"]["url"], json!(dir.join("index.html")));
    let engine = &page["wallpaper"]["wallpaper_engine"];
    assert_eq!((&engine["audio"], &engine["properties"]["bars"]["text"], &engine["properties"]["bars"]["value"]), (&json!(true), &json!("Bars"), &json!(64)));
    let few = bring("900000002");
    let made = root.join("themes").join("workshop-900000002");
    assert_eq!(settings(&made), [Setting { id: "bars".into(), label: "Bars".into(), control: Control::Slider { min: 8.0, max: 128.0, step: 0.01 }, value: json!(16.0) }]);
    let change = |id: &str, value: Option<Value>| set(&made, &Changes::from([(id.to_owned(), value)]), &roots);
    change("bars", Some(json!(500))).unwrap();
    assert_eq!(settings(&made)[0].value, 128.0, "no further than it goes");
    assert!(change("bars", Some(json!("many"))).is_err() && change("tone", None).is_err());
    change("bars", None).unwrap();
    assert_eq!(settings(&made)[0].value, 16.0);
    assert_eq!(few["name"], "Few bars");
    assert_eq!(few["wallpaper"]["wallpaper_engine"]["properties"]["bars"]["value"], 16);
}

#[test]
fn what_cannot_be_shown_says_why() {
    let (root, dir) = library("program", "900000003", &json!({ "title": "Game", "type": "application", "file": "game.exe" }), &[]);
    let item = item(&dir).unwrap();
    let error = bring_in(&item, &[root.clone()], &root.join("themes")).unwrap_err().to_string();
    assert!(error.contains("program"), "{error}");
    for file in ["../outside.mp4", "C:/Windows/notepad.exe"] {
        std::fs::write(dir.join("project.json"), json!({ "type": "video", "file": file }).to_string()).unwrap();
        assert!(project::open(&dir).is_err(), "{file}");
    }
}

/// A layer's three files: its model, its material and its picture.
fn picture(name: &str, size: [u32; 2], color: [u8; 4], blending: &str) -> Vec<(String, Vec<u8>)> {
    vec![
        (format!("models/{name}.json"), json!({ "autosize": true, "material": format!("materials/{name}.json") }).to_string().into_bytes()),
        (format!("materials/{name}.json"), json!({ "passes": [{ "blending": blending, "shader": "genericimage2", "textures": [name] }] }).to_string().into_bytes()),
        (format!("materials/{name}.tex"), plain(size, color)),
    ]
}

/// Brings in a scene of `objects`, 1920 by 1080, with `files` in its package.
fn scene(name: &str, general: Value, objects: Value, mut files: Vec<(String, Vec<u8>)>) -> (PathBuf, Origin, String) {
    let mut all = json!({ "orthogonalprojection": { "width": 1920, "height": 1080 }, "clearcolor": "0.1 0.2 0.3" });
    all.as_object_mut().unwrap().extend(general.as_object().unwrap().clone());
    files.push(("scene.json".to_owned(), json!({ "general": all, "objects": objects }).to_string().into_bytes()));
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, bytes)| (&name[..], &bytes[..])).collect();
    let project = json!({ "title": name, "type": "scene", "file": "scene.json", "general": { "properties": { "rain": { "type": "bool", "value": false } } } });
    let (root, dir) = library(name, "900000010", &project, &[("scene.pkg", &pack(&files))]);
    let made = bring_in(&item(&dir).unwrap(), &[root.clone()], &root.join("themes")).unwrap();
    let code = std::fs::read_to_string(made.join("scene-1/scene.wgsl")).unwrap_or_default();
    let origin = origin(&made).unwrap();
    (made, origin, code)
}

/// Every effect Glaze has, on one layer, with a mask or flow map where it takes one.
fn all_effects() -> Value {
    let effect = |name: &str, textures: Value, settings: Value| {
        json!({ "file": format!("effects/{name}/effect.json"), "passes": [{ "textures": textures, "constantshadervalues": settings, "combos": { "PULSEALPHA": 1 } }] })
    };
    json!([
        effect("waterwaves", json!([null, "mask"]), json!({ "speed": 5, "scale": 200, "strength": 0.1, "direction": 1.2 })),
        effect("waterripple", json!([null, "mask"]), json!({ "ui_editor_properties_ripple_strength": 0.1, "scroll_speed": 0.2 })),
        effect("waterflow", json!([null, "mask"]), json!({ "speed": 0.5, "strength": 1 })),
        effect("shake", json!([null, "mask"]), json!({ "bounds": "0 0.8" })),
        effect("shake", json!([]), json!({ "direction": 1 })),
        effect("foliagesway", json!([null, "mask"]), json!({ "scale": 2, "power": 1 })),
        effect("pulse", json!([]), json!({ "tint_high": "1 0.8 0.6" })),
        effect("scroll", json!([]), json!({ "speedx": 0.1 })),
        effect("opacity", json!([null, "mask"]), json!({ "alpha": 0.9 })),
        effect("tint", json!([null, "mask"]), json!({ "color": "1 0.5 0", "alpha": 0.4 })),
        effect("iris", json!([null, "mask"]), json!({ "speed": 1 })),
        effect("spin", json!([null, "mask"]), json!({ "speed": 1 })),
        effect("spin", json!([]), json!({ "speed": 1 })),
        effect("transform", json!([]), json!({ "scale": "1.5 1.5", "angle": 0.2 })),
        effect("depthparallax", json!([null, "mask"]), json!({ "scale": "1 1" })),
    ])
}

#[test]
fn every_effect_blend_and_particle_makes_a_shader_that_compiles() {
    let mut files = picture("back", [16, 9], [200, 10, 10, 255], "normal");
    files.extend(picture("mask", [8, 8], [255, 128, 0, 255], "translucent"));
    let system = |renderer: &str| {
        json!({
            "emitter": [{ "name": "boxrandom", "distancemax": "960 20 0", "rate": 30 }],
            "initializer": [
                { "name": "lifetimerandom", "min": 4, "max": 8 }, { "name": "sizerandom", "min": 4, "max": 12 },
                { "name": "velocityrandom", "min": "-20 -200 0", "max": "20 -100 0" }, { "name": "colorrandom", "min": "200 200 255", "max": "255 255 255" },
                { "name": "rotationrandom" },
            ],
            "operator": [{ "name": "alphafade", "fadeintime": 0.2, "fadeouttime": 0.7 }],
            "renderer": [{ "name": renderer }], "maxcount": 200, "material": "materials/mask.json",
        })
    };
    files.push(("particles/snow.json".to_owned(), system("sprite").to_string().into_bytes()));
    files.push(("particles/rain.json".to_owned(), system("spritetrail").to_string().into_bytes()));
    let mut objects = vec![
        json!({ "id": 1, "image": "models/back.json", "origin": "960 540 0", "size": "1920 1080", "scale": "1 1 1", "parallaxDepth": "0.2 0.2", "effects": all_effects() }),
        json!({ "id": 2, "image": "models/util/composelayer.json", "origin": "500 500 0", "size": "300 200", "effects": all_effects() }),
        json!({ "id": 3, "image": "models/util/fullscreenlayer.json", "effects": [{ "file": "effects/waterwaves/effect.json", "passes": [{}] }] }),
        json!({ "id": 4, "particle": "particles/snow.json", "origin": "960 1080 0", "instanceoverride": { "alpha": 0.5, "count": 2 } }),
        json!({ "id": 5, "particle": "particles/rain.json", "origin": "960 1080 0", "parallaxDepth": "1 1" }),
    ];
    objects.extend((0..32).map(|mode| json!({ "image": "models/util/solidlayer.json", "size": "10 10", "origin": "10 10", "colorBlendMode": mode, "alpha": 0.5, "color": "1 0 0", "angles": "0 0 0.5" })));
    let (made, origin, code) = scene("everything", json!({ "cameraparallax": true }), json!(objects), files);
    assert_eq!(origin.missing, Vec::<String>::new());
    assert!(code.contains("pointer()"));
    // Two layers of the same picture, and three masks to a picture: at most fifteen in all.
    assert!(theme(&made)["wallpaper"]["images"].as_array().unwrap().len() <= 15);
}

#[test]
fn a_still_scene_is_drawn_once_and_hidden_layers_stay_out() {
    let mut files = picture("back", [16, 9], [200, 10, 10, 255], "normal");
    files.extend(picture("tree", [4, 8], [0, 255, 0, 128], "translucent"));
    let objects = json!([
        { "id": 1, "image": "models/back.json", "origin": "960 540 0", "size": "1920 1080" },
        { "id": 2, "image": "models/tree.json", "origin": "100 50 0", "alignment": "bottomleft" },
        { "id": 3, "image": "models/tree.json", "origin": "0 0 0", "visible": { "user": "rain", "value": true } },
        { "id": 4, "image": "models/tree.json", "origin": "0 0 0", "parent": 3 },
        { "id": 5, "image": "models/tree.json", "origin": "10 0 0", "parent": 2, "effects": [{ "file": "effects/shine/effect.json", "passes": [] }] },
        { "id": 6, "sound": ["sounds/wind.mp3"] },
        { "id": 7, "image": "models/gone.json" },
    ]);
    let (made, origin, code) = scene("still", json!({}), objects, files);
    assert_eq!(origin.missing, ["some layers", "sound", "the shine effect"]);
    assert!(!code.contains("paper.time") && !code.contains("mouse"), "nothing moves");
    assert_eq!(code.matches("fn sum").count(), 4, "the clear color and three layers");
    // Held by its lower left corner: 4 by 8, from 100, 50.
    assert!(code.contains("vec2f(102.0, 54.0)"), "{code}");
    assert!(code.contains("vec2f(110.0, 50.0)"), "a child stands on its parent: {code}");
    assert_eq!(theme(&made)["wallpaper"]["images"].as_array().unwrap().len(), 2, "one picture is kept once");
}

#[test]
fn a_scene_is_made_again_with_other_settings() {
    let files = [picture("back", [16, 9], [200, 10, 10, 255], "normal"), picture("drop", [2, 2], [0, 0, 255, 128], "translucent")].concat();
    let objects = json!([
        { "id": 1, "image": "models/back.json", "origin": "960 540 0", "size": "1920 1080" },
        { "id": 2, "image": "models/drop.json", "origin": "100 50 0", "visible": { "user": "rain", "value": false } },
    ]);
    let (made, _, code) = scene("settings", json!({}), objects, files);
    assert_eq!(settings(&made), [Setting { id: "rain".into(), label: "rain".into(), control: Control::Switch, value: json!(false) }]);
    assert_eq!(code.matches("fn sum").count(), 2);
    // The user's own name for it stays.
    let mut mine = theme(&made);
    mine["name"] = json!("Mine");
    std::fs::write(made.join("theme.json"), mine.to_string()).unwrap();
    set(&made, &Changes::from([("rain".to_owned(), Some(json!(true)))]), &[]).unwrap();
    let now = theme(&made);
    assert_eq!((&now["name"], &now["wallpaper"]["source"], settings(&made)[0].value.clone()), (&json!("Mine"), &json!("scene-2/scene.wgsl"), json!(true)));
    assert_eq!(std::fs::read_to_string(made.join("scene-2/scene.wgsl")).unwrap().matches("fn sum").count(), 3);
    assert!(!made.join("scene-1").exists());
    glaze_theme::LoadedTheme::load(&made).unwrap();
}

#[test]
fn a_scene_of_many_layers_makes_do_with_fifteen_pictures() {
    let mut files = Vec::new();
    let mut objects = Vec::new();
    for i in 0..40u32 {
        files.extend(picture(&format!("layer{i}"), [4, 4], [i as u8, 0, 0, 255], "translucent"));
        // Every second one moves, so it can't be joined with its neighbors.
        let effects = if i > 10 && i % 2 == 0 { json!([{ "file": "effects/scroll/effect.json", "passes": [] }]) } else { json!([]) };
        objects.push(json!({ "image": format!("models/layer{i}.json"), "origin": "100 100", "size": format!("{} 40", 40 + i), "effects": effects }));
    }
    let (made, origin, _) = scene("many", json!({}), json!(objects), files);
    assert_eq!(origin.missing, ["some small layers"]);
    assert_eq!(theme(&made)["wallpaper"]["images"].as_array().unwrap().len(), 15);
}

#[test]
fn joined_layers_look_as_they_did_apart() {
    // Red over the clear color, half covered by half-clear green.
    let red = crate::texture::read(&plain([2, 2], [255, 0, 0, 255])).unwrap();
    assert_eq!(red.pixels().unwrap().at([0.5, 0.5]), [1.0, 0.0, 0.0, 1.0]);
    let mut files = Vec::new();
    let mut objects = Vec::new();
    for i in 0..16 {
        files.extend(picture(&format!("p{i}"), [2, 2], if i == 15 { [0, 255, 0, 128] } else { [255, 0, 0, 255] }, "translucent"));
        objects.push(json!({ "image": format!("models/p{i}.json"), "origin": if i == 15 { "1440 540" } else { "960 540" }, "size": if i == 15 { "960 1080" } else { "1920 1080" } }));
    }
    let (made, origin, _) = scene("joined", json!({}), json!(objects), files);
    assert_eq!(origin.missing.len(), 0);
    let images = theme(&made)["wallpaper"]["images"].as_array().unwrap().len();
    assert_eq!(images, 1);
    let png = std::fs::read(made.join("scene-1/layer-1.png")).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut data).unwrap();
    let at = |x: usize| data[(500 * 1920 + x) * 4..][..4].to_vec();
    assert_eq!(at(200), [255, 0, 0, 255]);
    assert_eq!(at(1500), [127, 128, 0, 255]);
}

#[test]
fn a_scene_around_a_film_is_that_film() {
    let mut files = picture("film", [16, 9], [0; 4], "normal");
    files[2].1 = crate::texture::tests::build("TEXB0003", 0, 32, [16, 9], [16, 9], Some(-1), None, b"\0\0\0\x18ftypmp42");
    let (made, origin, _) = scene("film-scene", json!({}), json!([{ "image": "models/film.json", "origin": "960 540", "size": "1920 1080" }]), files);
    assert_eq!(theme(&made)["wallpaper"], json!({ "kind": "video", "source": "scene-1/film.mp4" }));
    assert!(origin.missing.is_empty() && made.join("scene-1/film.mp4").is_file());
}

/// Brings in a real item to look at: `GLAZE_WORKSHOP=<its folder>;<where themes go>`.
#[test]
#[ignore = "needs an item"]
fn bring_in_one() {
    let given = std::env::var("GLAZE_WORKSHOP").unwrap();
    let (dir, themes) = given.split_once(';').unwrap();
    let item = item(Path::new(dir)).unwrap();
    std::fs::create_dir_all(themes).unwrap();
    let made = bring_in(&item, &[], Path::new(themes)).unwrap();
    println!("{} is in {}, without {:?}", item.title, made.display(), origin(&made).unwrap().missing);
}
