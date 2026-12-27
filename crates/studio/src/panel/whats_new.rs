//! "What's new" after an update: an opening and a few steps in the first run's own screens. Each
//! new thing has its switch beside it, and nothing changes until one is flipped. Whoever skipped a
//! version sees that one's steps after the newest.

use super::{
    controls::{group, height, info_row, setting, switch_row, text},
    first_run::{centered, ease, photo},
};
use crate::{
    actions::{Action, Bar},
    app::App,
    settings::Setting,
    theme::glyph,
    ui::{B, Col},
};
use glaze_ui::controls::Align;
use glaze_ui::{Rect, Rgba};

/// Advance when a release brings things worth showing to people who already have Glaze.
pub const REVISION: u64 = 4;

/// The steps share the first run's overlay, after its own.
pub const OPENING: u8 = 16;
const DESKTOP: u8 = 17;
const APPS: u8 = 18;
// 0.7.0's, revision 3.
const WINDOWS: u8 = 19;
const WORDS: u8 = 20;
const CLOSER: u8 = 21;

pub const STEPS: [u8; 5] = [DESKTOP, APPS, WINDOWS, WORDS, CLOSER];

fn seen(docs: &crate::docs::Docs) -> u64 {
    docs.get(crate::docs::DocId::Studio, "/whats_new_revision").and_then(serde_json::Value::as_u64).unwrap_or(0)
}

pub fn due(docs: &crate::docs::Docs) -> bool {
    seen(docs) < REVISION
}

/// The steps after the opening: this version's, and 0.7.0's for whoever comes from before it.
pub fn steps(docs: &crate::docs::Docs) -> &'static [u8] {
    if seen(docs) < 3 { &STEPS } else { &STEPS[..2] }
}

pub fn is_last(docs: &crate::docs::Docs, step: u8) -> bool {
    steps(docs).last() == Some(&step)
}

pub fn copy(step: u8) -> (&'static str, &'static str) {
    match step {
        OPENING => (
            "What's new in Glaze",
            "Photos made anew, a board to draw over your screen, and widgets that share a place.",
        ),
        DESKTOP => (
            "On the desktop",
            "Widgets do more in less room, and calendars come by their link.",
        ),
        APPS => (
            "In the apps",
            "Files asks before it replaces anything, and screenshots open sooner.",
        ),
        WINDOWS => (
            "In their place",
            "Let windows arrange themselves, or put them where you want with the Windows key.",
        ),
        WORDS => (
            "Less typing",
            "Say it, keep it as a snippet, or draw it on a screenshot. What you say never leaves this PC.",
        ),
        _ => (
            "Closer at hand",
            "The bar and the dock do more where you already are, and the app you use goes first.",
        ),
    }
}

pub fn next_label(docs: &crate::docs::Docs, step: u8) -> &'static str {
    match step {
        OPENING => "Take a look",
        step if is_last(docs, step) => "Done",
        _ => "Continue",
    }
}

/// The opening's three pictures.
const FEATURES: [(&str, &str); 3] = [
    ("Photos in their own shapes", "With years to drag through at the side"),
    ("Draw over anything", "Ctrl+Alt+Shift+B, and your screen is a board"),
    ("Several widgets in one place", "Stack them, and turn the wheel for the next"),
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
        super::controls::button(b, at, next_label(&app.docs, OPENING), None, true, true, Action::FirstRunNext);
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
        0 => photos_picture(app, b, r),
        1 => board_picture(app, b, r),
        _ => stack_picture(app, b, r),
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

pub fn choices(app: &App, b: &mut B, c: &mut Col, step: u8) {
    let offer = |b: &mut B, c: &mut Col, id: &'static str| {
        let s = Setting::get(id).unwrap();
        setting(app, b, c, id, s.label, s.hint);
    };
    match step {
        DESKTOP => {
            group(b, c, "", |b, c| offer(b, c, "terminal_colors"));
            group(b, c, "Already yours", |b, c| {
                info_row(b, c, glyph::EDIT, "One set of drawing tools", "On the board, on a screenshot before you keep it, and in Photos. Marks can be moved and changed later");
                info_row(b, c, glyph::LAYERS, "Widgets that share a place", "Drag one onto another with Ctrl held, then turn the wheel or click a dot to see the next");
                info_row(b, c, glyph::EYE, "A widget on top of your windows", "Right-click it and choose Stay on top. It steps aside for films and games");
                info_row(b, c, glyph::CALENDAR, "Calendars by their link", "Google, Outlook, iCloud or a school's, without an account. Under Calendars in Studio's settings");
                info_row(b, c, glyph::KEYBOARD, "Typed in the wrong language?", "Win+Backspace types the last words again with the next keyboard");
            });
        }
        APPS => {
            group(b, c, "When you record your screen", |b, c| {
                for id in ["record_clicks", "record_zoom"] {
                    offer(b, c, id);
                }
            });
            group(b, c, "Already yours", |b, c| {
                info_row(b, c, glyph::PHOTO, "Photos, made anew", "Pictures in their own shapes, a line of months to drag through, and Undo after deleting");
                info_row(b, c, glyph::CHECK, "Files asks once", "When names already exist, you see both and choose. What is replaced comes back with Ctrl+Z");
                info_row(b, c, glyph::SEARCH, "Two folders, compared", "Open them side by side in Files and press Compare, then copy what is missing");
                info_row(b, c, glyph::SOUND, "Quiet, from the launcher", "\"mute spotify\" or \"volume chrome 40\"");
            });
        }
        WINDOWS => {
            let arranged = super::editors::tiling(app, b, c);
            group(b, c, "With the Windows key", |b, c| {
                offer(b, c, "arrange_drag");
                // Windows that arrange themselves have arrows of their own.
                if !arranged {
                    offer(b, c, "arrange_keys");
                }
            });
            group(b, c, "Already yours", |b, c| {
                info_row(b, c, glyph::LAYERS, "Window layouts", "Type \"layout\" in the launcher to save which windows are where, and to bring them back");
                info_row(b, c, glyph::EYE, "A window that stays on top", "Small and live: right-click an app in the dock, or choose Live in Capture");
            });
        }
        WORDS => {
            group(b, c, "", |b, c| {
                for id in ["dictation_shortcut", "capture_markup", "capture_shelf"] {
                    offer(b, c, id);
                }
            });
            group(b, c, "Already yours", |b, c| {
                info_row(b, c, glyph::KEYBOARD, "Snippets that unfold", "Give one a short like ;addr and type that anywhere. In Studio, under Bars, Start menu");
                info_row(b, c, glyph::SEARCH, "Words inside pictures and PDFs", "Type a word from a screenshot in the launcher or in Photos, or text: and a word in Files");
                info_row(b, c, glyph::VIDEO, "Recordings, written down", "Right-click a sound or video file in Files");
                info_row(b, c, glyph::CALENDAR, "Plans by typing them", "\"dentist friday 15:30\" in the launcher, or \"tea 5 min\" for a timer");
            });
        }
        CLOSER => {
            group(b, c, "", |b, c| {
                let on = super::editors::module_shown(app, "live", Bar::Top);
                switch_row(b, c, "What matters now, in the top bar", "The song, a timer, a message or the next plan. A click opens your day", on,
                    Some(Action::Panel(super::Command::ConnectionModule("live".into(), Bar::Top, !on))));
                offer(b, c, "dock_app_wheel");
                offer(b, c, "dock_folders");
            });
            group(b, c, "Already on", |b, c| offer(b, c, "foreground_first"));
            group(b, c, "Already yours", |b, c| {
                info_row(b, c, glyph::SOUND, "Sound, Wi-Fi and screens in place", "Change a device in quick settings, or arrange your screens by dragging them");
                info_row(b, c, glyph::SEARCH, "Alt+Tab finds a window", "Type a few letters of its name while it is open");
                info_row(b, c, glyph::UNDO, "Files takes things back", "Ctrl+Z after a rename, a move or a copy, and names are changed where they stand");
                info_row(b, c, glyph::CHECK, "Scrolling that keeps up", "As far as in your browser, and as smooth as your screen");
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

/// Photos' rows, each picture in its own shape, and the line of years beside them.
fn photos_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let window = Rect::new(r.left + 16.0 * u, r.top + 16.0 * u, r.width() - 32.0 * u, r.height() - 32.0 * u);
    plate(b, window, 11.0, u);
    let gap = 4.0 * u;
    let rows = Rect::new(window.left + 10.0 * u, window.top + 10.0 * u, window.width() - 50.0 * u, window.height() - 20.0 * u);
    let tall = (rows.height() - gap * 2.0) / 3.0;
    let mut index = 0;
    for (row, shares) in [&[0.42, 0.24, 0.34][..], &[0.3, 0.7], &[0.36, 0.4, 0.24]].into_iter().enumerate() {
        let wide = rows.width() - gap * (shares.len() - 1) as f32;
        let mut x = rows.left;
        for share in shares {
            page(app, b, Rect::new(x, rows.top + row as f32 * (tall + gap), wide * share, tall), index);
            x += wide * share + gap;
            index += 1;
        }
    }
    let line = Rect::new(rows.right + 8.0 * u, rows.top, window.right - rows.right - 16.0 * u, rows.height());
    for (i, year) in ["2026", "2025", "2024", "2023"].into_iter().enumerate() {
        let y = line.top + i as f32 * (line.height() - 14.0 * u) / 3.0;
        label(b, Rect::new(line.left, y, line.width(), 14.0 * u), year, 9.0, if i == 1 { INK } else { DIM }, Align::End, u);
    }
}

/// A widget in front, the edges of two behind it, and the dots that say which one shows.
fn stack_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let card = Rect::new(r.left + (r.width() - 178.0 * u) / 2.0, r.top + 48.0 * u, 178.0 * u, 126.0 * u);
    for (up, inset, alpha) in [(22.0, 24.0, 0.45), (11.0, 12.0, 0.65)] {
        let behind = Rect::new(card.left + inset * u, card.top - up * u, card.width() - 2.0 * inset * u, 40.0 * u);
        b.fill(behind, 13.0 * u, Rgba::new(PLATE.r, PLATE.g, PLATE.b, alpha));
        b.stroke(behind, 13.0 * u, u, EDGE);
    }
    b.fill(card, 15.0 * u, Rgba::new(PLATE.r, PLATE.g, PLATE.b, 1.0));
    b.stroke(card, 15.0 * u, u, EDGE);
    let row = |line: f32, tall: f32| Rect::new(card.left + 16.0 * u, card.top + line * u, card.width() - 48.0 * u, tall * u);
    label(b, row(13.0, 18.0), "To-do", 13.0, INK, Align::Start, u);
    for (i, (what, done)) in [("Water the plants", false), ("Call the harbour", false), ("Buy milk", true)].into_iter().enumerate() {
        let r = row(42.0 + i as f32 * 24.0, 18.0);
        let ring = Rect::new(r.left, r.top + 3.0 * u, 12.0 * u, 12.0 * u);
        if done { b.fill(ring, 6.0 * u, DIM) } else { b.stroke(ring, 6.0 * u, u, DIM) }
        label(b, Rect::new(r.left + 20.0 * u, r.top, r.width(), r.height()), what, 11.5, if done { DIM } else { INK }, Align::Start, u);
    }
    for i in 0..3 {
        let tall = if i == 1 { 14.0 } else { 5.0 };
        let above = [0.0, 10.0, 29.0][i];
        let dot = Rect::new(card.right - 14.0 * u, card.top + (46.0 + above) * u, 5.0 * u, tall * u);
        b.fill(dot, 2.5 * u, if i == 1 { INK } else { DIM });
    }
}

/// A window with things drawn over it, and the colors and lines to draw with.
fn board_picture(app: &App, b: &mut B, r: Rect) {
    use glaze_app::marks::{COLOURS, Fill, Form, Mark, Paper, Shape, WIDTHS};
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::new(r.left + x * u, r.top + y * u, w * u, h * u);
    plate(b, at(40.0, 58.0, 250.0, 124.0), 11.0, u);
    label(b, at(54.0, 66.0, 200.0, 18.0), "Quarterly numbers", 11.5, INK, Align::Start, u);
    for (i, tall) in [30.0, 44.0, 36.0, 58.0, 72.0].into_iter().enumerate() {
        b.fill(at(62.0 + i as f32 * 28.0, 170.0 - tall, 16.0, tall), 3.0 * u, if i == 4 { INK } else { LIFT });
    }
    let p = |x: f32, y: f32| glaze_ui::Point::new(x, y);
    let round = |i: u8| {
        let turn = f32::from(i) / 22.0 * std::f32::consts::TAU * 1.06 - 1.9;
        p(182.0 + turn.cos() * (19.0 + f32::from(i) * 0.12), 134.0 + turn.sin() * 46.0)
    };
    let mut marks = [
        Mark::new(Shape::Pen((0..=22).map(round).collect()), COLOURS[0].1, 3.0),
        Mark::new(Shape::Form(Form::Arrow, p(236.0, 118.0), p(208.0, 126.0)), COLOURS[0].1, 3.0),
        Mark::new(Shape::Form(Form::Box, p(222.0, 76.0), p(282.0, 112.0)), COLOURS[4].1, 2.4),
    ];
    marks[2].fill = Fill::Soft;
    let paper = Paper { picture: None, full: (330.0, 206.0), origin: p(r.left, r.top), k: u };
    marks.iter().for_each(|mark| mark.draw(&mut b.list.ops, &paper));
    label(b, at(222.0, 85.0, 60.0, 18.0), "Best yet", 11.5, INK, Align::Center, u);
    plate(b, at(76.0, 16.0, 178.0, 28.0), 9.0, u);
    for (i, colour) in [0, 2, 3, 4, 5].into_iter().enumerate() {
        b.fill(at(88.0 + i as f32 * 17.0, 25.0, 10.0, 10.0), 5.0 * u, COLOURS[colour].1);
    }
    b.stroke(at(85.0, 22.0, 16.0, 16.0), 8.0 * u, 1.4 * u, INK);
    for (i, (_, line, _)) in WIDTHS.iter().take(4).enumerate() {
        let tall = 1.4 + line * 1.6;
        b.fill(at(181.0 + i as f32 * 17.0, 30.0 - tall / 2.0, 11.0, tall), tall * u / 2.0, if i == 2 { INK } else { DIM });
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
        app.panel.as_mut().unwrap().page = super::super::Page::FirstRun;
        let before = [DocId::Config, DocId::Bars, DocId::Widgets].map(|doc| app.docs.doc(doc).raw.clone());
        // Somebody from before 0.7.0 sees its steps too.
        assert_eq!(steps(&app.docs), STEPS);
        for step in STEPS {
            // Enter is the main button.
            crate::goldens::shot(&mut app, &mut ui);
            app.key_with(0x0D, (false, false, false));
            assert!(matches!(app.overlay, Some(Overlay::FirstRun { step: s, .. }) if s == step));
        }
        app.run(Action::Panel(super::super::Command::FirstRunBack));
        assert!(matches!(app.overlay, Some(Overlay::FirstRun { step: WORDS, .. })));
        app.run(Action::FirstRunNext);
        app.run(Action::FirstRunNext);
        assert!(app.overlay.is_none() && !due(&app.docs));
        assert_eq!(steps(&app.docs), [DESKTOP, APPS]);
        assert_eq!(before, [DocId::Config, DocId::Bars, DocId::Widgets].map(|doc| app.docs.doc(doc).raw.clone()));
        // About shows it again.
        app.run(Action::Panel(super::super::Command::Introduce(OPENING)));
        assert!(matches!(app.overlay, Some(Overlay::FirstRun { step: OPENING, .. })));
    }
}
