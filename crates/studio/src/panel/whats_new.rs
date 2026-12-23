//! "What's new" after an update: an opening and three steps in the first run's own screens. Each
//! new thing has its switch beside it, and nothing changes until one is flipped.

use super::{
    controls::{group, height, info_row, setting, text},
    first_run::{centered, ease, photo},
    tokens::radius,
};
use crate::{
    actions::{Action, Edit},
    app::App,
    settings::Setting,
    theme::glyph,
    ui::{B, Col},
};
use glaze_ui::controls::{Align, Behavior, key};
use glaze_ui::{Point, Rect, Rgba};

/// Advance when a release brings things worth showing to people who already have Glaze.
pub const REVISION: u64 = 1;

/// The steps share the first run's overlay, after its own.
pub const OPENING: u8 = 16;
const APPS: u8 = 17;
const WINDOWS: u8 = 18;
pub const LAST: u8 = 19;

pub const STEPS: [u8; 3] = [APPS, WINDOWS, LAST];

pub fn due(docs: &crate::docs::Docs) -> bool {
    docs.get(crate::docs::DocId::Studio, "/whats_new_revision").and_then(serde_json::Value::as_u64).unwrap_or(0) < REVISION
}

pub fn copy(step: u8) -> (&'static str, &'static str) {
    match step {
        OPENING => (
            "What's new in Glaze",
            "Glaze can now take the place of Windows' own apps, keys and windows.",
        ),
        APPS => (
            "Apps of its own",
            "Settings, Notes, Clock, Calculator and System Tools are new. Switch on the ones that should open instead \
             of Windows' own. All of them are in the launcher either way.",
        ),
        WINDOWS => (
            "Keys and windows",
            "What Windows shows in the middle of your work, made to fit the rest of your desktop.",
        ),
        _ => (
            "Lighter",
            "Glaze's apps need much less memory than they did. These two go further, and start switched off.",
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
    ("Five new apps", "Settings, Notes, Clock, Calculator, System Tools"),
    ("Alt+Tab with live pictures", "And a small panel for the volume keys"),
    ("Open and save in Files", "In your browser and every other app"),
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
        0 => apps_picture(app, b, r),
        1 => switcher_picture(app, b, r),
        _ => dialog_picture(app, b, r),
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

/// Each app: its program, its switch, its name and what it does.
const REPLACES: [(&str, &str, &str, &str); 9] = [
    ("files", "experimental_files_default", "Files", "Folders, with Win+E"),
    ("settings", "replace_settings", "Settings", "Sixteen pages for the whole PC, with Win+I"),
    ("tasks", "replace_tasks", "Task Manager", "Programs, graphs and storage, with Ctrl+Shift+Esc"),
    ("notes", "replace_notes", "Notes", "Text, Markdown, PDF, Word, spreadsheets and e-books"),
    ("photos", "replace_photos", "Photos", "Pictures, with an editor"),
    ("media", "replace_media", "Media", "Music and films"),
    ("capture", "capture_shortcuts", "Capture", "Pictures, long pages, and recordings with sound"),
    ("clock", "replace_clock", "Clock", "Alarms that can wake the PC, timers and focus"),
    ("calculator", "replace_calculator", "Calculator", "Graphs, units and money, with the calculator key"),
];

pub fn choices(app: &App, b: &mut B, c: &mut Col, step: u8) {
    match step {
        APPS => {
            group(b, c, "", |b, c| super::editors::replace_switch(app, b, c, "Everything here and on the next page"));
            group(b, c, "", |b, c| {
                for (program, id, name, caption) in REPLACES {
                    let lead = b.px(44.0);
                    let row = c.y;
                    (c.x, c.w) = (c.x + lead, c.w - lead);
                    setting(app, b, c, id, name, caption);
                    (c.x, c.w) = (c.x - lead, c.w + lead);
                    let size = b.px(30.0);
                    icon(app, b, Rect::new(c.x, row + (c.y - row - size) / 2.0, size, size), program);
                }
            });
        }
        WINDOWS => cards(app, b, c),
        LAST => {
            let picture = Rect::new(c.x, c.y, c.w, b.px(150.0));
            super::controls::card_picture(b, picture, false, memory_picture);
            c.y = picture.bottom + b.px(16.0);
            group(b, c, "", |b, c| {
                for id in ["without_explorer", "experimental_file_index"] {
                    let s = Setting::get(id).unwrap();
                    setting(app, b, c, id, s.label, s.hint);
                }
            });
            group(b, c, "Already yours", |b, c| {
                info_row(b, c, glyph::GAUGE, "Smaller apps", "Files opens with 23 MB of memory instead of 33, and Photos with 29 instead of 60");
                info_row(b, c, glyph::CHECK, "Fewer freezes", "The bars and the apps no longer wait for slow drives or other programs");
                info_row(b, c, glyph::RESET, "Updates in one step", "Glaze closes its apps, updates and comes back by itself");
            });
        }
        _ => {}
    }
}

/// Four pictures, each a switch as a whole.
fn cards(app: &App, b: &mut B, c: &mut Col) {
    let cards: [(&str, &str, &str, fn(&App, &mut B, Rect)); 4] = [
        ("replace_switcher", "Window switcher", "Alt+Tab, with a live picture of every window", switcher_picture),
        ("replace_volume", "Volume keys", "A small panel over the dock", volume_picture),
        ("replace_file_dialogs", "Open and save windows", "Pick files in Files, from any app", dialog_picture),
        ("replace_search", "Search, Run, clipboard and emoji", "Win+S, Win+R, Win+V and Win+.", search_picture),
    ];
    let columns = if c.w < b.px(420.0) || b.t.text_scale > 1.0 { 1 } else { 2 };
    let gap = b.px(16.0);
    let width = (c.w - (columns - 1) as f32 * gap) / columns as f32;
    let words = height(b, 46.0);
    let row = width * 10.0 / 16.0 + b.px(8.0) + words + b.px(14.0);
    for (i, (id, name, caption, picture)) in cards.into_iter().enumerate() {
        let s = Setting::get(id).unwrap();
        let on = app.value(s).as_bool().unwrap_or(false);
        let k = key(("whats-new", id));
        let card = Rect::new(c.x + (i % columns) as f32 * (width + gap), c.y + (i / columns) as f32 * row, width, row - b.px(14.0));
        let pic = Rect::new(card.left, card.top, width, width * 10.0 / 16.0);
        let hot = b.hovered(k);
        super::controls::card_picture(b, pic, hot, |b, r| picture(app, b, r));
        if on {
            super::controls::card_selection(b, pic);
        }
        let top = super::controls::card_label_top(b, pic);
        let room = width - b.px(56.0);
        text(b, Rect::new(card.left, top, room, words * 0.5), name, 14.0, 600, b.p.ink1, Align::Start);
        text(b, Rect::new(card.left, top + words * 0.48, room, words * 0.44), caption, 12.0, 400, b.p.ink3, Align::Start);
        b.switch(
            k,
            Point::new(card.right - b.px(38.0), top + (words - b.px(20.0)) / 2.0),
            on,
            &format!("{name}: {caption}"),
            Action::Toggle(Edit::new(s.doc, s.path, name), on),
        );
        // The whole card answers for its switch.
        let visible = match b.clip_rect() {
            Some(clip) => card.intersects(&clip).then(|| Rect {
                left: card.left.max(clip.left),
                top: card.top.max(clip.top),
                right: card.right.min(clip.right),
                bottom: card.bottom.min(clip.bottom),
            }),
            None => Some(card),
        };
        if let (Some(target), Some(hit)) = (b.targets.last_mut(), b.list.hits.last_mut()) {
            // The switch keeps the outline switches have (`controls::boundaries`), not the card.
            let track = target.rect.inflate(-4.0 * b.s);
            (target.rect, target.visible) = (card, visible);
            target.behavior = Behavior::Click;
            hit.rect = visible.unwrap_or(Rect::new(card.left, card.top, 0.0, 0.0));
            b.stroke(track, b.px(radius::MEDIUM), b.px(1.0), b.p.edge.with_alpha(0.65));
        }
        b.focus_ring(k, card, b.px(radius::MEDIUM));
    }
    c.y += cards.len().div_ceil(columns) as f32 * row;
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

fn apps_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let (size, gap) = (56.0 * u, 22.0 * u);
    let rows: [&[&str]; 2] = [&["settings", "notes", "clock"], &["calculator", "tools"]];
    let top = r.top + (r.height() - size * 2.0 - gap) / 2.0;
    for (y, row) in rows.into_iter().enumerate() {
        let left = r.left + (r.width() - row.len() as f32 * (size + gap) + gap) / 2.0;
        for (x, program) in row.iter().enumerate() {
            icon(app, b, Rect::new(left + x as f32 * (size + gap), top + y as f32 * (size + gap), size, size), program);
        }
    }
}

fn switcher_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let panel = middle(r, 302.0 * u, 104.0 * u);
    plate(b, panel, 14.0, u);
    let width = 86.0 * u;
    for (i, (program, name)) in [("files", "Files"), ("notes", "Notes"), ("photos", "Photos")].into_iter().enumerate() {
        let x = panel.left + 11.0 * u + i as f32 * (width + 11.0 * u);
        let y = panel.top + 12.0 * u;
        if i == 1 {
            b.fill(Rect::new(x - 5.0 * u, y - 5.0 * u, width + 10.0 * u, 90.0 * u), 9.0 * u, LIFT);
            b.stroke(Rect::new(x - 5.0 * u, y - 5.0 * u, width + 10.0 * u, 90.0 * u), 9.0 * u, 1.5 * u, INK);
        }
        icon(app, b, Rect::new(x, y, 13.0 * u, 13.0 * u), program);
        label(b, Rect::new(x + 18.0 * u, y - u, width - 18.0 * u, 15.0 * u), name, 9.0, INK, Align::Start, u);
        let window = Rect::new(x, y + 20.0 * u, width, 58.0 * u);
        if program == "notes" {
            b.fill(window, 4.0 * u, Rgba::new(0.97, 0.97, 0.96, 1.0));
            for (line, length) in [0.5, 0.8, 0.72, 0.8, 0.4].into_iter().enumerate() {
                let thick = if line == 0 { 4.0 } else { 2.0 } * u;
                b.fill(
                    Rect::new(window.left + 8.0 * u, window.top + (9.0 + line as f32 * 9.0) * u, width * length, thick),
                    thick / 2.0,
                    Rgba::new(0.0, 0.0, 0.0, if line == 0 { 0.75 } else { 0.28 }),
                );
            }
        } else {
            page(app, b, window, i + 1);
        }
    }
}

fn volume_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let programs = ["files", "photos", "media", "notes", "settings"];
    let dock = Rect::new(r.left + (r.width() - 196.0 * u) / 2.0, r.bottom - 56.0 * u, 196.0 * u, 44.0 * u);
    plate(b, dock, 13.0, u);
    for (i, program) in programs.into_iter().enumerate() {
        icon(app, b, Rect::new(dock.left + (9.0 + i as f32 * 37.0) * u, dock.top + 7.0 * u, 30.0 * u, 30.0 * u), program);
    }
    let panel = Rect::new(r.left + (r.width() - 210.0 * u) / 2.0, dock.top - 52.0 * u, 210.0 * u, 38.0 * u);
    plate(b, panel, 19.0, u);
    b.icon(Rect::new(panel.left + 12.0 * u, panel.top, 18.0 * u, panel.height()), glyph::SOUND, 15.0 * u / b.s, INK);
    let track = Rect::new(panel.left + 42.0 * u, panel.top + 16.5 * u, 122.0 * u, 5.0 * u);
    b.fill(track, 2.5 * u, Rgba::new(1.0, 1.0, 1.0, 0.2));
    b.fill(Rect::new(track.left, track.top, track.width() * 0.6, track.height()), 2.5 * u, INK);
    label(b, Rect::new(track.right, panel.top, 34.0 * u, panel.height()), "60", 12.0, INK, Align::End, u);
}

fn dialog_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let window = middle(r, 280.0 * u, 168.0 * u);
    b.fill(window, 11.0 * u, Rgba::new(0.09, 0.10, 0.12, 0.97));
    b.stroke(window, 11.0 * u, u, EDGE);
    let side = 84.0 * u;
    for (i, (symbol, name)) in [(glyph::HOME, "Home"), (glyph::DESKTOP, "Desktop"), (glyph::FOLDER, "Downloads"), (glyph::PHOTO, "Pictures")]
        .into_iter()
        .enumerate()
    {
        let row = Rect::new(window.left + 7.0 * u, window.top + (10.0 + i as f32 * 21.0) * u, side - 10.0 * u, 18.0 * u);
        if i == 3 {
            b.fill(row, 5.0 * u, LIFT);
        }
        let ink = if i == 3 { INK } else { DIM };
        b.icon(Rect::new(row.left + 5.0 * u, row.top, 11.0 * u, row.height()), symbol, 10.0 * u / b.s, ink);
        label(b, Rect::new(row.left + 21.0 * u, row.top, row.width() - 22.0 * u, row.height()), name, 8.5, ink, Align::Start, u);
    }
    b.vline(window.left + side, window.top + u, window.bottom - u, EDGE);
    let left = window.left + side + 12.0 * u;
    let (w, h, gap) = (52.0 * u, 48.0 * u, 8.0 * u);
    for i in 0..6 {
        let tile = Rect::new(left + (i % 3) as f32 * (w + gap), window.top + 12.0 * u + (i / 3) as f32 * (h + gap), w, h);
        page(app, b, tile, i + 1);
        if i == 1 {
            b.stroke(tile.inflate(2.5 * u), 4.0 * u, 1.5 * u, INK);
        }
    }
    let open = Rect::new(window.right - 62.0 * u, window.bottom - 34.0 * u, 50.0 * u, 22.0 * u);
    b.fill(open, 11.0 * u, INK);
    label(b, open, "Open", 9.0, Rgba::new(0.05, 0.06, 0.08, 1.0), Align::Center, u);
    label(b, Rect::new(open.left - 56.0 * u, open.top, 50.0 * u, open.height()), "Cancel", 9.0, DIM, Align::Center, u);
}

fn search_picture(app: &App, b: &mut B, r: Rect) {
    super::specimens::backdrop(app, b, r);
    let u = r.width() / 330.0;
    let panel = middle(r, 236.0 * u, 152.0 * u);
    plate(b, panel, 14.0, u);
    let field = Rect::new(panel.left + 10.0 * u, panel.top + 10.0 * u, panel.width() - 20.0 * u, 28.0 * u);
    b.fill(field, 9.0 * u, LIFT);
    b.icon(Rect::new(field.left + 9.0 * u, field.top, 13.0 * u, field.height()), glyph::SEARCH, 12.0 * u / b.s, DIM);
    label(b, Rect::new(field.left + 30.0 * u, field.top, field.width() - 36.0 * u, field.height()), "no", 11.0, INK, Align::Start, u);
    for (i, (program, name)) in [("notes", "Notes"), ("clock", "Clock · now in Tokyo"), ("tasks", "Task Manager")].into_iter().enumerate() {
        let row = Rect::new(field.left, field.bottom + (6.0 + i as f32 * 33.0) * u, field.width(), 30.0 * u);
        if i == 0 {
            b.fill(row, 8.0 * u, LIFT);
        }
        icon(app, b, Rect::new(row.left + 7.0 * u, row.top + 5.0 * u, 20.0 * u, 20.0 * u), program);
        label(b, Rect::new(row.left + 36.0 * u, row.top, row.width() - 40.0 * u, row.height()), name, 10.5, if i == 0 { INK } else { DIM }, Align::Start, u);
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
        let ui = glaze_ui::Ui::new().unwrap();
        let mut app = crate::goldens::window_app(true, &ui, (1280, 800));
        assert!(due(&app.docs));
        app.overlay = Some(Overlay::FirstRun { step: OPENING, starter: None, taskbar: 0 });
        let before = [DocId::Config, DocId::Bars, DocId::Widgets].map(|doc| app.docs.doc(doc).raw.clone());
        for step in STEPS {
            app.run(Action::FirstRunNext);
            assert!(matches!(app.overlay, Some(Overlay::FirstRun { step: s, .. }) if s == step));
        }
        app.run(Action::Panel(super::super::Command::FirstRunBack));
        assert!(matches!(app.overlay, Some(Overlay::FirstRun { step: WINDOWS, .. })));
        app.run(Action::FirstRunNext);
        app.run(Action::FirstRunNext);
        assert!(app.overlay.is_none() && !due(&app.docs));
        assert_eq!(before, [DocId::Config, DocId::Bars, DocId::Widgets].map(|doc| app.docs.doc(doc).raw.clone()));
        // About shows it again.
        app.run(Action::Panel(super::super::Command::Introduce(OPENING)));
        assert!(matches!(app.overlay, Some(Overlay::FirstRun { step: OPENING, .. })));
    }
}
