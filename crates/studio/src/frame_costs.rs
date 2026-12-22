//! What one frame of a drag costs, step by step. Run it from a release build:
//! `cargo test --release -p glaze-studio frame_costs -- --ignored --nocapture`

use std::time::{Duration, Instant};

use glaze_ui::controls::Behavior;
use glaze_ui::layered_app::LayeredApp;
use glaze_ui::{Button, DisplayList, Event, Kind, Op, Point, Pointer, Rect, Role, Surface, Ui};

use crate::app::App;
use crate::goldens::window_app;
use crate::panel::Page;

const SIZE: (u32, u32) = (1880, 1000);

fn at(x: f32, y: f32) -> Pointer {
    Pointer { at: Point::new(x, y), screen: (x as i32, y as i32) }
}

fn build(app: &mut App, ui: &mut Ui) -> DisplayList {
    let built = crate::view::build(app, ui);
    app.frame.targets = built.targets;
    app.frame.scrolls = built.scrolls;
    app.frame.regions = built.regions;
    app.frame.overlay_from = built.overlay_from;
    built.list
}

/// Runs `step` for each frame and prints the median cost of building and showing it.
fn measure(name: &str, app: &mut App, ui: &mut Ui, mut step: impl FnMut(&mut App, usize)) {
    let mut surface = Surface::new(Kind::App { min: (100, 100) }, "Frame costs", Role::Window).unwrap();
    surface.place((0, 0, SIZE.0 as i32, SIZE.1 as i32));
    let mut canvas = LayeredApp::new(&surface).unwrap();
    canvas.set_enabled(true);
    app.size = surface.client_size();
    let frame = |list: DisplayList| DisplayList {
        ops: vec![Op::RoundedClipped { rect: Rect::new(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32), radius: 8.0, ops: list.ops.into() }],
        ..Default::default()
    };
    for _ in 0..3 {
        let list = build(app, ui);
        canvas.present(&mut surface, ui, frame(list)).unwrap();
    }
    let (mut inputs, mut builds, mut shows) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..40 {
        let input = Instant::now();
        step(app, i);
        let start = Instant::now();
        let list = build(app, ui);
        let built = Instant::now();
        canvas.present(&mut surface, ui, frame(list)).unwrap();
        inputs.push(start - input);
        builds.push(built - start);
        shows.push(built.elapsed());
    }
    let mid = |times: &mut Vec<Duration>| { times.sort(); times[times.len() / 2].as_secs_f64() * 1000.0 };
    println!("{name:<28} input {:6.2} ms   build {:6.2} ms   show {:6.2} ms", mid(&mut inputs), mid(&mut builds), mid(&mut shows));
}

#[test]
#[ignore = "a measurement, not a check"]
fn frame_costs() {
    let mut ui = Ui::new().unwrap();
    ui.text.set_capacity(320);
    for page in [Page::Wallpapers, Page::Look, Page::Bars, Page::Widgets, Page::General] {
        let mut app = window_app(true, &ui, SIZE);
        app.panel.as_mut().unwrap().page = page.clone();
        measure(&format!("{page:?} hover"), &mut app, &mut ui, |app, i| {
            app.event(Event::Move(at(90.0, 150.0 + (i % 8) as f32 * 40.0)));
        });
        let slider = app.frame.targets.iter().find(|t| matches!(t.behavior, Behavior::Slider { .. })).map(|t| t.rect);
        if let Some(rect) = slider {
            let y = (rect.top + rect.bottom) / 2.0;
            app.event(Event::Press(at(rect.left + rect.width() * 0.3, y), Button::Left));
            measure(&format!("{page:?} slider"), &mut app, &mut ui, |app, i| {
                app.event(Event::Move(at(rect.left + rect.width() * (0.3 + 0.01 * i as f32), y)));
            });
        }
        if let Some(area) = app.frame.scrolls.last().copied() {
            let over = at((area.viewport.left + area.viewport.right) / 2.0, (area.viewport.top + area.viewport.bottom) / 2.0);
            measure(&format!("{page:?} scroll"), &mut app, &mut ui, |app, i| app.event(Event::Wheel(over, if i % 20 < 10 { -120 } else { 120 })));
        }
    }
}
