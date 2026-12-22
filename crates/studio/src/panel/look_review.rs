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
