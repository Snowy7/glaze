//! "What's new" after an update: an opening and three steps in the first run's own screens. Each
//! new thing has its switch beside it, and nothing changes until one is flipped.

use super::{
    controls::{group, height, info_row, setting, text},
    first_run::{centered, ease, photo},
};
use crate::{
    actions::{Action, Bar},
    app::App,
    settings::Setting,
    theme::glyph,
    ui::{B, Col},
};
use glaze_ui::controls::{Align, key};
use glaze_ui::{Rect, Rgba};

/// Advance when a release brings things worth showing to people who already have Glaze.
pub const REVISION: u64 = 2;

/// The steps share the first run's overlay, after its own.
pub const OPENING: u8 = 16;
const BARS: u8 = 17;
const WALLPAPERS: u8 = 18;
pub const LAST: u8 = 19;

pub const STEPS: [u8; 3] = [BARS, WALLPAPERS, LAST];

pub fn due(docs: &crate::docs::Docs) -> bool {
    docs.get(crate::docs::DocId::Studio, "/whats_new_revision").and_then(serde_json::Value::as_u64).unwrap_or(0) < REVISION
}

pub fn copy(step: u8) -> (&'static str, &'static str) {
    match step {
        OPENING => (
            "What's new in Glaze",
            "A calmer dock and top bar, wallpapers from the internet, and less of Windows running along.",
        ),
        BARS => (
            "Out of the way",
            "Both bars move in step with your screen now. Choose what each one does while a window fills it.",
        ),
        WALLPAPERS => (
            "Five that move",
            "New live wallpapers. Pick one to see it on your desktop, and change its colors in Studio.",
        ),
        _ => (
            "Lighter",
            "Glaze needs little, and can switch off what you don't use of Windows. Nothing here is on until you say so.",
        ),
    }
}

pub fn next_label(step: u8) -> &'static str {
    match step {
        OPENING => "Take a look",
        LAST => "Done",
        _ => "Continue",
    }
}

/// The opening's three pictures.
const FEATURES: [(&str, &str); 3] = [
    ("Wallpapers from everywhere", "Photographs from the internet, and new live ones"),
    ("A dock that makes room", "Smooth, and gone while a window fills the screen"),
    ("Less of Windows", "See what its own apps take, and turn them off"),
];

/// The opening: the logo, the words, then three pictures and the button, one after another.
pub fn opening(app: &App, b: &mut B, full: Rect, t: f32) {
    let width = (full.width() - b.px(96.0)).min(b.px(1080.0));
    let left = full.left + (full.width() - width) / 2.0;
    let gap = b.px(24.0);
    let tile = (width - gap * 2.0) / 3.0;
    let tall = tile * 10.0 / 16.0 + b.px(64.0);
    let block = b.px(66.0 + 10.0 + 28.0 + 44.0) + tall + b.px(36.0 + 46.0 + 32.0);
    let mut y = full.top + ((full.height() - block) / 2.0).max(b.px(40.0));
    let (heading, sentence) = copy(OPENING);
    let a = ease(t, 0.3, 0.8);
    let rise = b.px(14.0) * (1.0 - a);
    centered(b, Rect::new(left, y + rise, width, b.px(66.0)), heading, 48.0, 700, b.p.ink1.with_alpha(a));
    y += b.px(66.0 + 10.0);
    let a = ease(t, 0.6, 0.8);
    centered(b, Rect::new(left, y + b.px(14.0) * (1.0 - a), width, b.px(28.0)), sentence, 17.0, 400, b.p.ink2.with_alpha(a));
    y += b.px(28.0 + 44.0);
    for i in 0..3 {
        let a = ease(t, 1.1 + i as f32 * 0.15, 0.7);
        let r = Rect::new(left + i as f32 * (tile + gap), y + b.px(18.0) * (1.0 - a), tile, tall);
        feature(app, b, r, a, i);
    }
    y += tall + b.px(36.0);
    if t >= 2.0 {
        let (w, h) = (b.px(196.0), height(b, 46.0));
        let at = Rect::new(full.left + (full.width() - w) / 2.0, y.min(full.bottom - h - b.px(48.0)), w, h);
        super::controls::button(b, at, next_label(OPENING), None, true, true, Action::FirstRunNext);
        centered(b, Rect::new(left, at.bottom + b.px(10.0), width, b.px(22.0)), "Nothing changes until you switch it on", 12.0, 400, b.p.ink3);
    }
}

/// One of the opening's tiles: a picture that wipes in from the top, a name and one line.
fn feature(app: &App, b: &mut B, r: Rect, alpha: f32, index: usize) {
    if alpha <= 0.0 {
        return;
    }
    let pic = Rect::new(r.left, r.top, r.width(), r.width() * 10.0 / 16.0);
    let (name, line) = FEATURES[index];
    let start = b.list.ops.len();
    super::controls::card_picture(b, pic, false, |b, r| match index {
        0 => pages_picture(app, b, r),
        1 => dock_picture(app, b, r),
        _ => apps_picture(app, b, r),
    });
    if alpha < 1.0 {
        let ops = b.list.ops.split_off(start);
        b.list.ops.push(glaze_ui::Op::Clipped {
            rect: Rect::new(pic.left, pic.top, pic.width(), pic.height() * alpha),
            ops: ops.into(),
        });
    }
    let top = super::controls::card_label_top(b, pic) + b.px(4.0);
    let line_h = height(b, 22.0);
    text(b, Rect::new(r.left, top, r.width(), line_h), name, 15.0, 600, b.p.ink1.with_alpha(alpha), Align::Start);
    text(b, Rect::new(r.left, top + line_h, r.width(), line_h), line, 13.0, 400, b.p.ink2.with_alpha(alpha), Align::Start);
}

/// The live wallpapers that came with this version, by their folders.
const LIVE: [(&str, &str); 5] = [
    ("mesh-gradient", "Soft colors that drift into each other"),
    ("god-rays", "Light that turns slowly"),
    ("warp", "Folds of ink"),
    ("neuro-noise", "Glowing threads"),
    ("mesh-beach", "Sand, sun and shallow water"),
];

pub fn choices(app: &App, b: &mut B, c: &mut Col, step: u8) {
    match step {
        BARS => {
            for (bar, title) in [(Bar::Top, "Top bar"), (Bar::Dock, "Dock")] {
                group(b, c, title, |b, c| {
                    super::editors::full_window(app, b, c, bar);
                    if bar == Bar::Dock {
                        setting(app, b, c, "dock_extras", "After the apps", "Show Desktop and the Recycle Bin");
                    }
                });
            }
            group(b, c, "Already yours", |b, c| {
                info_row(b, c, glyph::BARS, "Every module shows up in the dock", "Add them in Studio, under Bars");
                info_row(b, c, glyph::DESKTOP, "Two screens, two answers", "Each decides for itself, and waits while you drag a window");
                info_row(b, c, glyph::CHECK, "Room for other programs", "Their small floating bars move beside the dock instead of behind it");
            });
        }
        WALLPAPERS => {
            let items = &app.library.items;
            let shown: Vec<_> =
                LIVE.iter().filter_map(|(id, line)| Some((items.iter().position(|w| w.id == *id)?, (*line).to_owned()))).collect();
            let picks: Vec<_> = shown
                .iter()
                .map(|&(i, _)| (items[i].name.as_str(), items[i].active && app.wallpaper_enabled(), Action::UseWallpaper(i)))
                .collect();
            let lines: Vec<_> = shown.iter().map(|(_, line)| line.clone()).collect();
            super::choosers::tiles(app, b, c, key("news-wallpapers"), 3, &picks, &lines, |b, i, r| photo(app, b, r, shown[i].0));
            group(b, c, "And many more", |b, c| {
                info_row(b, c, glyph::SEARCH, "Discover, under Wallpapers", "Wikimedia Commons\u{2019} featured photographs, Wallhaven, and Wallpaper Engine\u{2019}s Workshop");
            });
        }
        LAST => {
            let picture = Rect::new(c.x, c.y, c.w, b.px(150.0));
            super::controls::card_picture(b, picture, false, memory_picture);
            c.y = picture.bottom + b.px(16.0);
            group(b, c, "", |b, c| {
                super::editors::windows_apps_row(b, c);
                super::editors::replace_switch(app, b, c, "Files, Settings, Task Manager, Notes and more, instead of Windows' own");
                for id in ["without_explorer", "experimental_file_index"] {
                    let s = Setting::get(id).unwrap();
                    setting(app, b, c, id, s.label, s.hint);
                }
            });
            group(b, c, "Already yours", |b, c| {
                info_row(b, c, glyph::GAUGE, "Minimized apps rest", "One could keep a processor core busy until you opened it again");
                info_row(b, c, glyph::SEARCH, "Search says how far it is", "And shows what it has found so far, instead of nothing");
                info_row(b, c, glyph::CHECK, "More fits in every window", "A new Task Manager, and tighter rows in all the apps");
            });
        }
        _ => {}
    }
}

// Pictures ----------------------------------------------------------------------------------
// Drawn in units of a 330-wide picture, so they look the same on every screen.

const PLATE: Rgba = Rgba::new(0.07, 0.08, 0.10, 0.88);
const LIFT: Rgba = Rgba::new(1.0, 1.0, 1.0, 0.09);
const EDGE: Rgba = Rgba::new(1.0, 1.0, 1.0, 0.12);
const INK: Rgba = Rgba::new(1.0, 1.0, 1.0, 0.94);
const DIM: Rgba = Rgba::new(1.0, 1.0, 1.0, 0.58);

/// A label inside a picture, `size` in the picture's own units.
fn label(b: &mut B, r: Rect, words: &str, size: f32, ink: Rgba, align: Align, unit: f32) {
    text(b, r, words, size * unit / b.s, 500, ink, align);
}

fn plate(b: &mut B, r: Rect, radius: f32, unit: f32) {
    b.fill(r, radius * unit, PLATE);
    b.stroke(r, radius * unit, unit, EDGE);
}

/// `r`'s middle, `w` by `h`.
fn middle(r: Rect, w: f32, h: f32) -> Rect {
    Rect::new(r.left + (r.width() - w) / 2.0, r.top + (r.height() - h) / 2.0, w, h)
}

/// A Glaze app's own icon.
pub(super) fn icon(app: &App, b: &mut B, r: Rect, program: &str) {
    let side = r.width().ceil() as u32;
    let image = if app.fixture {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../assets/logo/png/{program}-256.png"));
        app.images.borrow_mut().get(&file, (side, side))
    } else {
        let file = std::env::current_exe().unwrap_or_default().with_file_name(format!("glaze-{program}.exe"));
        super::icons::image_at(app, &file.to_string_lossy(), side)
    };
    match image {
        Some(image) => crate::stage::image_cover(b, r, &image, 1.0),
        None => b.fill(r, r.width() * 0.25, LIFT),
    }
}

/// Another wallpaper, as the content of a window.
fn page(app: &App, b: &mut B, r: Rect, index: usize) {
    let shown = super::first_run::wallpapers(app);
    b.fill(r, 0.0, LIFT);
    if let Some(&i) = shown.get(index % shown.len().max(1)) {
        photo(app, b, r, i);
    }
}

/// Six wallpapers side by side.
fn pages_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let (w, h, gap) = (88.0 * u, 56.0 * u, 11.0 * u);
    let left = r.left + (r.width() - 3.0 * w - 2.0 * gap) / 2.0;
    let top = r.top + (r.height() - 2.0 * h - gap) / 2.0;
    for i in 0..6 {
        let tile = Rect::new(left + (i % 3) as f32 * (w + gap), top + (i / 3) as f32 * (h + gap), w, h);
        page(app, b, tile, i + 1);
        if i == 1 {
            b.stroke(tile.inflate(3.0 * u), 4.0 * u, 1.5 * u, INK);
        }
    }
}

/// The dock below a window that leaves it room.
fn dock_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let window = Rect::new(r.left + (r.width() - 236.0 * u) / 2.0, r.top + 20.0 * u, 236.0 * u, 112.0 * u);
    plate(b, window, 10.0, u);
    page(app, b, Rect::new(window.left + 10.0 * u, window.top + 22.0 * u, 100.0 * u, 80.0 * u), 2);
    for (line, length) in [0.7, 1.0, 0.9, 1.0, 0.5].into_iter().enumerate() {
        let thick = if line == 0 { 5.0 } else { 3.0 } * u;
        let ink = if line == 0 { INK } else { DIM };
        b.fill(Rect::new(window.left + 122.0 * u, window.top + (28.0 + line as f32 * 14.0) * u, 100.0 * u * length, thick), thick / 2.0, ink);
    }
    let programs = ["files", "photos", "media", "notes", "settings"];
    let dock = Rect::new(r.left + (r.width() - 196.0 * u) / 2.0, r.bottom - 56.0 * u, 196.0 * u, 44.0 * u);
    plate(b, dock, 13.0, u);
    for (i, program) in programs.into_iter().enumerate() {
        icon(app, b, Rect::new(dock.left + (9.0 + i as f32 * 37.0) * u, dock.top + 7.0 * u, 30.0 * u, 30.0 * u), program);
    }
}

/// Windows' apps with what each takes, and their switches.
fn apps_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let panel = middle(r, 262.0 * u, 158.0 * u);
    plate(b, panel, 13.0, u);
    for (i, (name, takes, on)) in [("Phone Link", 0.95, false), ("Widgets", 0.4, false), ("Edge", 0.75, true), ("Tips", 0.2, false)].into_iter().enumerate() {
        let row = Rect::new(panel.left + 16.0 * u, panel.top + (11.0 + i as f32 * 34.0) * u, panel.width() - 32.0 * u, 34.0 * u);
        label(b, Rect::new(row.left, row.top, 86.0 * u, row.height()), name, 10.5, INK, Align::Start, u);
        let bar = Rect::new(row.left + 90.0 * u, row.top + 15.0 * u, 96.0 * u, 4.0 * u);
        b.fill(bar, 2.0 * u, LIFT);
        b.fill(Rect::new(bar.left, bar.top, bar.width() * takes, bar.height()), 2.0 * u, if on { INK } else { DIM });
        let switch = Rect::new(row.right - 28.0 * u, row.top + 9.0 * u, 28.0 * u, 16.0 * u);
        b.fill(switch, 8.0 * u, if on { INK } else { Rgba::new(1.0, 1.0, 1.0, 0.2) });
        let knob = if on { switch.right - 14.0 * u } else { switch.left + 2.0 * u };
        b.fill(Rect::new(knob, switch.top + 2.0 * u, 12.0 * u, 12.0 * u), 6.0 * u, if on { Rgba::new(0.05, 0.06, 0.08, 1.0) } else { INK });
    }
}

/// What our test PC used right after signing in (docs/no-explorer.md).
fn memory_picture(b: &mut B, r: Rect) {
    let x = r.left + b.px(20.0);
    let width = r.width() - b.px(40.0);
    text(b, Rect::new(x, r.top + b.px(14.0), width, b.px(20.0)), "Memory in use after signing in, on our test PC", 12.0, 500, b.p.ink3, Align::Start);
    for (i, (name, megabytes, ink)) in [("Windows alone", 2014.0_f32, b.p.ink3), ("Glaze, without Explorer", 1718.0, b.p.ink1)].into_iter().enumerate() {
        let y = r.top + b.px(44.0 + i as f32 * 48.0);
        text(b, Rect::new(x, y, width, b.px(18.0)), name, 13.0, 500, b.p.ink1, Align::Start);
        text(b, Rect::new(x, y, width, b.px(18.0)), &format!("{:.1} GB", megabytes / 1000.0), 13.0, 500, b.p.ink1, Align::End);
        let track = Rect::new(x, y + b.px(24.0), width, b.px(8.0));
        b.fill(track, b.px(4.0), b.p.fill);
        b.fill(Rect::new(x, track.top, width * megabytes / 2014.0, track.height()), b.px(4.0), ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Overlay;
    use crate::docs::DocId;

    #[test]
    fn an_update_shows_what_is_new_once_and_changes_only_what_is_switched_on() {
        let mut ui = glaze_ui::Ui::new().unwrap();
        let mut app = crate::goldens::window_app(true, &ui, (1280, 800));
        assert!(due(&app.docs));
        app.overlay = Some(Overlay::FirstRun { step: OPENING, starter: None, taskbar: 0 });
        let before = [DocId::Config, DocId::Bars, DocId::Widgets].map(|doc| app.docs.doc(doc).raw.clone());
        for step in STEPS {
            // Enter is the main button.
            crate::goldens::shot(&mut app, &mut ui);
            app.key_with(0x0D, (false, false, false));
            assert!(matches!(app.overlay, Some(Overlay::FirstRun { step: s, .. }) if s == step));
        }
        app.run(Action::Panel(super::super::Command::FirstRunBack));
        assert!(matches!(app.overlay, Some(Overlay::FirstRun { step: WALLPAPERS, .. })));
        app.run(Action::FirstRunNext);
        app.run(Action::FirstRunNext);
        assert!(app.overlay.is_none() && !due(&app.docs));
        assert_eq!(before, [DocId::Config, DocId::Bars, DocId::Widgets].map(|doc| app.docs.doc(doc).raw.clone()));
        // About shows it again.
        app.run(Action::Panel(super::super::Command::Introduce(OPENING)));
        assert!(matches!(app.overlay, Some(Overlay::FirstRun { step: OPENING, .. })));
    }
}
