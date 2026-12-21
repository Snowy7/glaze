//! Production shell renderer with synthetic data only.
use super::*;

#[test]
fn discord_plugin_size_sheet_and_native_action_hits() {
    use views::plugin::{ACTION, action_at};
    let faces: Value = serde_json::from_str(include_str!("../golden/faces.json")).unwrap();
    let mut ui = Ui::new().unwrap();
    // A square synthetic portrait exercises clipping as well as the initials fallback.
    let mut portrait = DisplayList::default();
    for (rect, radius, color) in [
        (Rect::new(0.0, 0.0, 32.0, 32.0), 0.0, [129, 167, 172]),
        (Rect::new(4.0, 21.0, 24.0, 24.0), 12.0, [49, 69, 92]),
        (Rect::new(8.0, 4.0, 16.0, 17.0), 8.0, [54, 43, 42]),
        (Rect::new(10.0, 9.0, 12.0, 13.0), 6.0, [235, 184, 148]),
        (Rect::new(9.0, 5.0, 12.0, 7.0), 3.5, [54, 43, 42]),
    ] {
        portrait.ops.push(Op::Fill {
            rect: Rect::new(rect.left * 2.0, rect.top * 2.0, rect.width() * 2.0, rect.height() * 2.0),
            radius: radius * 2.0,
            color: Rgba::rgb8(color, 1.0),
        });
    }
    views::plugin::canvas::put_image(909_090, render(&mut ui, &portrait, 64, 64).unwrap());
    for (id, file) in [("main", "sizes"), ("call", "call"), ("chats", "chats")] {
        let mut sheet = DisplayList::default();
        let (width, height) = (2020, 3784);
        sheet.ops.push(Op::Fill {
            rect: Rect::new(0.0, 0.0, width as f32, height as f32),
            radius: 0.0,
            color: Rgba::rgb8([24, 29, 36], 1.0),
        });
        for (i, state) in [
            "empty",
            "no-id",
            "windows",
            "notifications",
            "six",
            "denied",
            "connecting",
            "idle",
            "one",
            "many",
            "readonly",
        ]
        .iter()
        .enumerate()
        {
            let y = 344.0 * i as f32;
            sheet.ops.push(Op::Text {
                rect: Rect::new(20.0, y + 4.0, 700.0, 22.0),
                text: format!("{id}  /  {state}").into(),
                style: TextStyle::new("Segoe UI Variable", 14.0),
                color: Rgba::rgb8([210, 222, 238], 1.0),
            });
            for light in [false, true] {
                let tokens = if light {
                    Tokens {
                        colors: glaze_ui::Colors::new(false, [0, 120, 215]),
                        ..Tokens::default()
                    }
                } else {
                    Tokens::default()
                };
                for (class, size, x) in [
                    ("small", (180, 132), 16.0),
                    ("medium", (330, 220), 210.0),
                    ("large", (440, 300), 554.0),
                ] {
                    let face = &faces[id][*state][class];
                    let decoded: glaze_plugin_sdk::Face =
                        serde_json::from_value(face.clone()).unwrap();
                    let mut m = model(
                        face,
                        match id {
                            "main" => "Discord · Home",
                            "call" => "Discord · Call",
                            _ => "Discord · Chats",
                        },
                    );
                    m.data["icon"] = if id == "call" {
                        "headphones"
                    } else {
                        "message"
                    }
                    .into();
                    if class == "medium" {
                        let narrow = draw_with(&mut ui, &m, (150, 150), &tokens);
                        assert!(narrow.hits.iter().all(|h| h.rect.left >= 0.0 && h.rect.top >= 0.0
                            && h.rect.right <= 150.0 && h.rect.bottom <= 150.0), "{id}/{state} at 150 px");
                    }
                    let list = draw_with(&mut ui, &m, size, &tokens);
                    assert!(
                        list.damage(&draw_with(&mut ui, &m, size, &tokens))
                            .is_none()
                    );
                    for hit in &list.hits {
                        assert!(
                            hit.rect.left >= 0.0
                                && hit.rect.top >= 0.0
                                && hit.rect.right <= size.0 as f32 + 0.5
                                && hit.rect.bottom <= size.1 as f32 + 0.5,
                            "{id}/{class}: {} {:?}",
                            hit.label,
                            hit.rect
                        );
                        if hit.id >= ACTION {
                            assert!(action_at(&decoded, hit.id).is_some());
                        }
                        if *state == "readonly"
                            && matches!(hit.label.as_ref(), "Unmute" | "Deafen" | "Leave call")
                        {
                            assert!(!hit.enabled);
                        }
                    }
                    if *state == "empty" {
                        assert!(
                            list.hits
                                .iter()
                                .any(|h| h.label.as_ref() == "Connect Discord")
                        );
                    }
                    if matches!(*state, "no-id" | "notifications") {
                        assert!(!list.hits.iter().any(|hit| hit.label.starts_with("Connect")));
                    }
                    if *state == "many" && id == "chats" {
                        let hit = list.hits.iter().find(|h| h.label.as_ref() == "Unpin chat").unwrap();
                        let center = glaze_ui::Point::new((hit.rect.left + hit.rect.right) / 2.0, (hit.rect.top + hit.rect.bottom) / 2.0);
                        let button = list.hit_at(center).unwrap();
                        assert_eq!(action_at(&decoded, button.id), Some(views::plugin::Hit::Action("unpin:0".into())));
                    }
                    if *state == "many" && id == "call" {
                        for (label, action) in [("Unmute", "mute"), ("Deafen", "deafen"), ("Leave call", "leave")] {
                            let hit = list.hits.iter().find(|h| h.label.as_ref() == label);
                            if class == "small" && action != "mute" {
                                assert!(hit.is_none());
                            } else {
                                let hit = hit.unwrap();
                                assert!(hit.rect.width() >= 32.0 && hit.rect.height() >= 32.0);
                                assert_eq!(action_at(&decoded, hit.id), Some(views::plugin::Hit::Action(action.into())));
                            }
                        }
                    }
                    let rect = Rect::new(
                        x + if light { 1010.0 } else { 0.0 },
                        y + 30.0,
                        size.0 as f32,
                        size.1 as f32,
                    );
                    let bg = if light { [219, 225, 233] } else { [44, 52, 64] };
                    sheet.ops.push(Op::Fill {
                        rect,
                        radius: 22.0,
                        color: Rgba::rgb8(bg, 1.0),
                    });
                    sheet.ops.push(Op::Image {
                        rect,
                        image: Arc::new(render(&mut ui, &list, size.0, size.1).unwrap()),
                        opacity: 1.0,
                        source: None,
                    });
                }
            }
        }
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../plugins/discord/golden/{file}.png"));
        golden::check(&render(&mut ui, &sheet, width, height).unwrap(), &path).unwrap();
    }
    views::plugin::canvas::drop_image(909_090);
}
