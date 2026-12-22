//! Pictures of the Look page's preview in many combinations, for reviewing by eye.
use crate::actions::{Action, Edit};
use crate::docs::DocId;
use crate::panel::{Command, Page};
use glaze_ui::{Ui, golden};
use serde_json::{Value, json};

#[test]
#[ignore = "writes review pictures"]
fn render_look_matrix() {
    let out = std::path::PathBuf::from(std::env::var_os("GLAZE_STUDIO_WINDOW_SHOTS").unwrap());
    let mut ui = Ui::new().unwrap();
    for style in ["liquid", "oneui", "solid", "fluent", "mono"] {
        for appearance in ["dark", "light"] {
            for (name, accent, tint) in [
                ("plain", Value::Null, Value::Null),
                ("navy", json!("#1e2a5a"), Value::Null),
                ("white", json!("#f5f5f5"), Value::Null),
                ("darktint", json!("#c88d3c"), json!("#101418")),
                ("lighttint", json!("#c88d3c"), json!("#f0ead8")),
            ] {
                let mut app = crate::goldens::window_app(true, &ui, (1280, 800));
                app.run(Action::Panel(Command::Open(Page::Look)));
                for (path, value) in [("/look/style", json!(style)), ("/look/appearance", json!(appearance)), ("/look/accent", accent), ("/look/material/tint", tint)] {
                    if !value.is_null() {
                        app.set(&Edit::new(DocId::Config, path, "Look"), value);
                    }
                }
                app.toast = None;
                let image = crate::goldens::shot(&mut app, &mut ui);
                golden::write(&image, &out.join(format!("look-{style}-{appearance}-{name}.png"))).unwrap();
            }
        }
    }
}

/// The color card over the pages that open it.
#[test]
#[ignore = "writes the color card's pictures to GLAZE_STUDIO_WINDOW_SHOTS"]
fn render_color_card() {
    let out = std::path::PathBuf::from(std::env::var_os("GLAZE_STUDIO_WINDOW_SHOTS").unwrap());
    let mut ui = Ui::new().unwrap();
    for (name, dark, page, path, scroll, rgb) in [
        ("tint-dark", true, Page::Look, "/look/material/tint", 330.0, false),
        ("accent-dark", true, Page::Look, "/look/accent", 700.0, true),
        ("accent-light", false, Page::Look, "/look/accent", 700.0, false),
        ("windows-light", false, Page::Windows, "/look/windows/border", 420.0, false),
    ] {
        let mut app = crate::goldens::window_app(dark, &ui, (1280, 800));
        app.set(&Edit::new(DocId::Studio, "/recent_colors", "Recent"), json!(["#2f6feb", "#c88d3c", "#13a38c"]));
        app.run(Action::Panel(Command::Open(page)));
        let edit = Edit::new(DocId::Config, path, if path.ends_with("tint") { "Glass color" } else { "Highlight color" });
        app.set(&edit, json!("#2f6feb"));
        app.toast = None;
        crate::goldens::shot(&mut app, &mut ui);
        let area = *app.frame.scrolls.last().unwrap();
        app.nav.scroll.insert(area.key, scroll);
        app.run(Action::Panel(Command::PickColor(edit)));
        if rgb {
            app.run(Action::Panel(Command::Color(super::color_card::Command::Format)));
        }
        app.input.focus = None;
        // The wallpaper's colors come with its picture, which decodes on a worker.
        for _ in 0..40 {
            crate::goldens::shot(&mut app, &mut ui);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let image = crate::goldens::shot(&mut app, &mut ui);
        golden::write(&image, &out.join(format!("color-{name}.png"))).unwrap();
    }
}
