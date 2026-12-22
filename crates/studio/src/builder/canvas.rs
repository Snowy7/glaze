//! The canvas: pictures and models are moved and resized where they are, and the photo behind
//! them is dragged to show another part of itself. Positions are the stack contract's
//! `[left, top, width, height]`, as fractions of the screen.
use super::{Command, active, edit, raw, state, view};
use crate::{actions::Action, app::App, docs::Op, panel::Page, ui::B};
use glaze_ui::controls::{Behavior, Key, key};
use glaze_ui::{Button, Cursor, Event, Point, Rect, Rgba, Role};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// A corner handle's drawn side and the reach around it, in DIPs.
const HANDLE: f32 = 9.0;
const REACH: f32 = 10.0;
/// How near an edge has to be to a guide before it sticks, in DIPs.
const SNAP: f32 = 6.0;
/// How far the pointer travels before a press on the photo becomes a drag, in DIPs.
const SLOP: f32 = 4.0;
/// A layer never gets smaller than this part of the screen.
const SMALLEST: f64 = 0.02;
/// The room kept to the screen's edge by the Position menu, as a part of its height.
const MARGIN: f64 = 0.04;
/// Arrow keys and wheel notches this close together are one undo step.
const REPEAT: Duration = Duration::from_millis(900);

/// What the pointer is on, or is dragging.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Grab {
    /// A picture or a model, moved as a whole.
    Layer(usize),
    /// A corner of the selected layer: right side? bottom side?
    Corner(usize, bool, bool),
    /// The photo behind the layers.
    Photo,
}

#[derive(Debug)]
pub(super) struct Drag {
    canvas: Rect,
    start: Point,
    grab: Grab,
    path: String,
    /// The value to go back to, and the place the drag starts from.
    before: Value,
    from: [f64; 4],
    /// How far the photo reaches past the screen each way, in canvas pixels.
    spare: (f32, f32),
    /// False until the pointer has really moved.
    moved: bool,
    /// Where the layer stuck: across and down, as fractions of the screen.
    guides: [Option<f64>; 2],
}

/// The last nudge: its undo depth, its layer and when.
pub(super) type Nudge = (usize, usize, Instant);

/// The canvas takes the keyboard: arrows, plus and minus, Delete and Esc.
pub(super) fn focus_key() -> Key {
    key("builder-canvas")
}

pub(super) fn geometry(app: &App, area: Rect) -> Rect {
    crate::stage::frame(
        app,
        Rect::new(
            area.left + app.px(6.0),
            area.top + app.px(4.0),
            area.width() - app.px(12.0),
            area.height() - app.px(48.0),
        ),
    )
}

fn canvas(app: &App) -> Option<Rect> {
    if crate::panel::current_page(app) != Page::Create {
        return None;
    }
    Some(geometry(app, crate::view::regions(app).stage?))
}

/// A picture's own size, once it is decoded (its list thumbnail asks for the same one).
fn natural(app: &App, source: &Value) -> Option<(f32, f32)> {
    let path = active(app)?.dir.join(source.as_str()?);
    let mut images = app.images.borrow_mut();
    let image = images.get(&path, view::THUMB)?;
    let (w, h) = images.source_size(&image)?;
    Some((w as f32, h as f32))
}

/// Where a picture or model is drawn: the engine fits a picture inside its rect.
fn place(app: &App, canvas: Rect, layer: &Value) -> [f64; 4] {
    let n = |i: usize| layer["rect"][i].as_f64().unwrap_or(0.0);
    let rect = [n(0), n(1), n(2), n(3)];
    match (layer["kind"] == "image").then(|| natural(app, &layer["source"])).flatten() {
        Some(size) => fitted(rect, size, canvas.width() / canvas.height()),
        None => rect,
    }
}

/// `rect` cut down to a picture of `size`, on a screen `aspect` wide.
fn fitted([x, y, w, h]: [f64; 4], size: (f32, f32), aspect: f32) -> [f64; 4] {
    // The picture's width for a height of one, both as fractions of the screen.
    let ratio = f64::from(size.0 / size.1 / aspect);
    let (fw, fh) = if w / h > ratio { (h * ratio, h) } else { (w, w / ratio) };
    [x + (w - fw) / 2.0, y + (h - fh) / 2.0, fw, fh]
}

fn on_canvas(canvas: Rect, [x, y, w, h]: [f64; 4]) -> Rect {
    Rect::new(
        canvas.left + x as f32 * canvas.width(),
        canvas.top + y as f32 * canvas.height(),
        w as f32 * canvas.width(),
        h as f32 * canvas.height(),
    )
}

/// Pictures and models have a place; effects cover the screen.
fn placed(layer: &Value) -> bool {
    matches!(layer["kind"].as_str(), Some("image" | "model"))
}

/// The selected picture or model.
fn selected(app: &App) -> Option<(usize, Value)> {
    let i = active(app)?.selected?;
    let layer = raw(app)["wallpaper"]["layers"].get(i).filter(|l| placed(l))?.clone();
    Some((i, layer))
}

/// How far the photo reaches past the screen; `None` when there is nothing to drag into view.
fn spare(app: &App, canvas: Rect, base: &Value) -> Option<(f32, f32)> {
    if base["kind"] != "image" || !matches!(base["fit"].as_str(), None | Some("cover")) {
        return None;
    }
    let (w, h) = natural(app, &base["source"])?;
    let scale = (canvas.width() / w).max(canvas.height() / h);
    let spare = (w * scale - canvas.width(), h * scale - canvas.height());
    (spare.0 > 1.0 || spare.1 > 1.0).then_some(spare)
}

fn corners(b: Rect) -> [(bool, bool, Point); 4] {
    [
        (false, false, Point { x: b.left, y: b.top }),
        (true, false, Point { x: b.right, y: b.top }),
        (false, true, Point { x: b.left, y: b.bottom }),
        (true, true, Point { x: b.right, y: b.bottom }),
    ]
}

/// What a press at `at` takes hold of. The selected layer comes first, so one that lies under
/// another can still be moved.
fn grab(app: &App, canvas: Rect, at: Point) -> Option<Grab> {
    let value = raw(app);
    let layers = value["wallpaper"]["layers"].as_array()?;
    let shown = |i: usize| layers.get(i).filter(|l| placed(l) && l["enabled"] != false)
        .map(|l| on_canvas(canvas, place(app, canvas, l)));
    let chosen = active(app)?.selected.and_then(|i| Some((i, shown(i)?)));
    if let Some((i, r)) = chosen {
        let near = |p: Point| (p.x - at.x).abs() <= app.px(REACH) && (p.y - at.y).abs() <= app.px(REACH);
        if let Some((right, bottom, _)) = corners(r).into_iter().find(|(.., p)| near(*p)) {
            return Some(Grab::Corner(i, right, bottom));
        }
    }
    if !canvas.contains(at) {
        return None;
    }
    chosen.filter(|(_, r)| r.contains(at)).map(|(i, _)| i)
        .or_else(|| (0..layers.len()).rev().find(|&i| shown(i).is_some_and(|r| r.contains(at))))
        .map(Grab::Layer)
        .or_else(|| spare(app, canvas, &value["wallpaper"]["base"]).map(|_| Grab::Photo))
}

/// The pointer over the canvas, or `None` for the window's own.
pub fn cursor(app: &App) -> Option<Cursor> {
    canvas(app)?;
    let editor = active(app)?;
    let dragging = editor.canvas_drag.as_ref();
    Some(match dragging.map(|d| d.grab).or(editor.canvas_hover)? {
        Grab::Layer(_) => Cursor::Move,
        Grab::Corner(_, right, bottom) if right == bottom => Cursor::Resize,
        Grab::Corner(..) => Cursor::ResizeRising,
        Grab::Photo if dragging.is_some() => Cursor::Grabbing,
        Grab::Photo => Cursor::Grab,
    })
}

/// A line that stays readable over any picture: white, on a soft dark edge.
fn outline(b: &mut B, r: Rect, width: f32) {
    b.stroke(r.inflate(b.px(0.5)), 0.0, b.px(width + 1.0), Rgba::new(0.0, 0.0, 0.0, 0.35));
    b.stroke(r, 0.0, b.px(width), Rgba::new(1.0, 1.0, 1.0, 0.95));
}

pub(super) fn overlay(app: &App, b: &mut B, canvas: Rect) {
    if crate::panel::current_page(app) != Page::Create {
        return;
    }
    let editor = active(app).unwrap();
    b.hit(
        focus_key(),
        canvas,
        Role::Pane,
        "Wallpaper. Arrow keys move the selected picture, plus and minus resize it.",
        Action::None,
        Behavior::Click,
    );
    b.focus_ring(focus_key(), canvas, b.px(view::CANVAS_RADIUS));
    b.list.ops.push(glaze_ui::Op::Clip { rect: canvas.inflate(b.px(HANDLE)) });
    let layers = raw(app)["wallpaper"]["layers"].clone();
    let at = |i: usize| layers.get(i).filter(|l| placed(l)).map(|l| on_canvas(canvas, place(app, canvas, l)));
    let drag = editor.canvas_drag.as_ref().filter(|d| d.moved);
    if let Some(Grab::Layer(i)) = editor.canvas_hover.filter(|_| drag.is_none())
        && editor.selected != Some(i)
        && let Some(r) = at(i)
    {
        outline(b, r, 1.0);
    }
    if let Some(r) = editor.selected.and_then(at) {
        outline(b, r, 1.5);
        let side = b.px(HANDLE);
        for (.., p) in corners(r) {
            let handle = Rect::new(p.x - side / 2.0, p.y - side / 2.0, side, side);
            b.fill(handle.inflate(b.px(1.0)), b.px(3.0), Rgba::new(0.0, 0.0, 0.0, 0.35));
            b.fill(handle, b.px(2.0), Rgba::new(1.0, 1.0, 1.0, 1.0));
        }
    }
    if let Some(drag) = drag {
        let line = |b: &mut B, r: Rect| b.fill(r, 0.0, Rgba::new(1.0, 1.0, 1.0, 0.75));
        // Thirds help place a photo; guides show what a layer has stuck to.
        let thirds = [Some(1.0 / 3.0), Some(2.0 / 3.0)];
        let (across, down) = if drag.grab == Grab::Photo { (thirds, thirds) } else {
            ([drag.guides[0], None], [drag.guides[1], None])
        };
        for x in across.into_iter().flatten() {
            line(b, Rect::new(canvas.left + x as f32 * (canvas.width() - b.px(1.0)), canvas.top, b.px(1.0), canvas.height()));
        }
        for y in down.into_iter().flatten() {
            line(b, Rect::new(canvas.left, canvas.top + y as f32 * (canvas.height() - b.px(1.0)), canvas.width(), b.px(1.0)));
        }
    }
    b.list.ops.push(glaze_ui::Op::Unclip);
}

/// The nearest guide (a screen edge or its middle) to any of `lines`, as (how far off, guide).
fn stick(lines: &[f64], within: f64) -> Option<(f64, f64)> {
    lines.iter()
        .flat_map(|line| [0.0, 0.5, 1.0].map(|guide| (guide - line, guide)))
        .filter(|(off, _)| off.abs() <= within)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

/// Where the drag's layer goes with the pointer at `at`, and the guides it stuck to.
fn moved(drag: &Drag, at: Point, snap: f32) -> (Value, [Option<f64>; 2]) {
    let by = [
        f64::from((at.x - drag.start.x) / drag.canvas.width()),
        f64::from((at.y - drag.start.y) / drag.canvas.height()),
    ];
    let within = [f64::from(snap / drag.canvas.width()), f64::from(snap / drag.canvas.height())];
    let [x, y, w, h] = drag.from;
    match drag.grab {
        Grab::Photo => {
            // The photo follows the pointer, so the part in view moves the other way.
            let pan = |focus: f64, by: f32, spare: f32| if spare > 1.0 { (focus - f64::from(by / spare)).clamp(0.0, 1.0) } else { focus };
            (json!([pan(x, at.x - drag.start.x, drag.spare.0), pan(y, at.y - drag.start.y, drag.spare.1)]), [None; 2])
        }
        Grab::Layer(_) => {
            // Some of it always stays on the screen, to be dragged back.
            let mut to = [(x + by[0]).clamp(SMALLEST - w, 1.0 - SMALLEST), (y + by[1]).clamp(SMALLEST - h, 1.0 - SMALLEST)];
            let mut guides = [None; 2];
            for (axis, size) in [w, h].into_iter().enumerate() {
                if let Some((off, guide)) = stick(&[to[axis], to[axis] + size / 2.0, to[axis] + size], within[axis]) {
                    to[axis] += off;
                    guides[axis] = Some(guide);
                }
            }
            (json!([to[0], to[1], w, h]), guides)
        }
        Grab::Corner(_, right, bottom) => {
            // The opposite corner stays; the shape is kept, so the larger pull decides.
            let grow = |pull: f64, size: f64, forward: bool| (size + if forward { pull } else { -pull }) / size;
            let mut scale = grow(by[0], w, right).max(grow(by[1], h, bottom));
            let edge = |scale: f64, axis: usize| {
                let (start, size, forward) = [(x, w, right), (y, h, bottom)][axis];
                if forward { start + size * scale } else { start + size * (1.0 - scale) }
            };
            let mut guides = [None; 2];
            for axis in 0..2 {
                if let Some((off, guide)) = stick(&[edge(scale, axis)], within[axis]) {
                    let (size, forward) = [(w, right), (h, bottom)][axis];
                    scale += if forward { off } else { -off } / size;
                    guides[axis] = Some(guide);
                    break;
                }
            }
            let scale = scale.max(SMALLEST / w.min(h));
            let (nw, nh) = (w * scale, h * scale);
            (json!([if right { x } else { x + w - nw }, if bottom { y } else { y + h - nh }, nw, nh]), guides)
        }
    }
}

fn update(app: &mut App, at: Point) {
    let (slop, snap) = (app.px(SLOP), app.px(SNAP));
    let editor = state(app);
    let doc = editor.doc;
    let drag = editor.canvas_drag.as_mut().unwrap();
    if !drag.moved && (at.x - drag.start.x).hypot(at.y - drag.start.y) < slop {
        return;
    }
    drag.moved = true;
    let (value, guides) = moved(drag, at, snap);
    drag.guides = guides;
    let op = Op { doc, path: drag.path.clone(), value: Some(value) };
    if let Err(error) = app.docs.live(&[op]) {
        app.alert(format!("Position: {error:#}"));
    }
    app.input.pointer = Some(at);
    app.dirty = true;
}

pub(super) fn event(app: &mut App, event: &Event) -> bool {
    let Some(editor) = active(app) else {
        return false;
    };
    if let Some(drag) = &editor.canvas_drag {
        let label = if drag.grab == Grab::Photo { "Move photo" } else { "Position layer" };
        match event {
            Event::Move(p) => update(app, p.at),
            Event::Release(p, Button::Left) => {
                update(app, p.at);
                state(app).canvas_drag = None;
                if let Err(error) = app.docs.commit_live(label) {
                    app.alert(format!("Position: {error:#}"));
                }
                release(app);
            }
            Event::CaptureLost | Event::Key(0x1B) => {
                let drag = state(app).canvas_drag.take().unwrap();
                let doc = active(app).unwrap().doc;
                if drag.moved {
                    let _ = app.docs.live(&[Op { doc, path: drag.path, value: Some(drag.before) }]);
                    let _ = app.docs.commit_live(label);
                    let _ = app.docs.preview_live(doc);
                }
                release(app);
            }
            _ => return false,
        }
        return true;
    }
    match event {
        Event::Move(p) => hover(app, Some(p.at)),
        Event::Leave => hover(app, None),
        Event::Wheel(p, delta) => {
            let Some(canvas) = canvas(app) else { return false };
            let Some((i, layer)) = selected(app) else { return false };
            if !on_canvas(canvas, place(app, canvas, &layer)).contains(p.at) {
                return false;
            }
            resize(app, i, 1.06_f64.powf(f64::from(*delta) / 120.0));
            return true;
        }
        Event::Press(p, Button::Left) => return press(app, p.at),
        _ => {}
    }
    false
}

fn hover(app: &mut App, at: Option<Point>) {
    let now = canvas(app).zip(at).and_then(|(canvas, at)| grab(app, canvas, at));
    if state(app).canvas_hover != now {
        state(app).canvas_hover = now;
        app.dirty = true;
    }
}

fn press(app: &mut App, at: Point) -> bool {
    let Some(canvas) = canvas(app) else { return false };
    let grabbed = grab(app, canvas, at);
    if grabbed.is_none() && !canvas.contains(at) {
        return false;
    }
    app.blur_field();
    app.input.focus = Some(focus_key());
    app.input.focus_visible = false;
    app.dirty = true;
    // A press beside the pictures lets go of the selected one; an effect stays open.
    if !matches!(grabbed, Some(Grab::Layer(_) | Grab::Corner(..))) && selected(app).is_some() {
        state(app).selected = None;
    }
    let Some(grab) = grabbed else { return true };
    let value = raw(app);
    let (path, before, from, spare) = match grab {
        Grab::Layer(i) | Grab::Corner(i, ..) => {
            state(app).selected = Some(i);
            let layer = &value["wallpaper"]["layers"][i];
            (format!("/wallpaper/layers/{i}/rect"), layer["rect"].clone(), place(app, canvas, layer), (0.0, 0.0))
        }
        Grab::Photo => {
            let base = &value["wallpaper"]["base"];
            let focus = |i: usize| base["focus"][i].as_f64().unwrap_or(0.5);
            (
                "/wallpaper/base/focus".into(),
                base["focus"].clone(),
                [focus(0), focus(1), 0.0, 0.0],
                spare(app, canvas, base).unwrap_or_default(),
            )
        }
    };
    state(app).canvas_drag = Some(Drag { canvas, start: at, grab, path, before, from, spare, moved: false, guides: [None; 2] });
    if let Some(window) = app.window {
        // SAFETY: only this editor's own HWND captures this drag.
        unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(window);
        }
    }
    true
}

fn release(app: &mut App) {
    if app.window.is_some() {
        // SAFETY: paired with the editor's SetCapture above.
        let _ = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture() };
    }
    app.dirty = true;
}

/// Puts a layer at `rect`; quick repeats are one undo step.
fn nudge(app: &mut App, i: usize, rect: [f64; 4], label: &str) {
    let depth = app.docs.undo_count();
    app.set(&edit(app, format!("/wallpaper/layers/{i}/rect"), label), json!(rect));
    let now = Instant::now();
    let repeats = state(app).nudge.take()
        .is_some_and(|(at, layer, since)| at == depth && layer == i && now - since < REPEAT);
    if repeats {
        app.docs.coalesce_last_pick(depth);
    }
    state(app).nudge = Some((app.docs.undo_count(), i, now));
}

/// Scales the selected layer around its middle.
fn resize(app: &mut App, i: usize, by: f64) {
    let Some((canvas, layer)) = canvas(app).zip(raw(app)["wallpaper"]["layers"].get(i).cloned()) else { return };
    let [x, y, w, h] = place(app, canvas, &layer);
    let by = by.max(SMALLEST / w.min(h)).min(4.0 / w.max(h));
    nudge(app, i, [x + w * (1.0 - by) / 2.0, y + h * (1.0 - by) / 2.0, w * by, h * by], "Resize layer");
}

/// What can be done on the canvas right now, in a sentence.
pub(super) fn hint(app: &App, canvas: Rect) -> &'static str {
    if selected(app).is_some() {
        "Drag to move it, or a corner to resize it. The arrow keys nudge it."
    } else if crate::panel::current_page(app) == Page::Create && spare(app, canvas, &raw(app)["wallpaper"]["base"]).is_some() {
        "Drag the photo to choose the part you see."
    } else {
        "Drop a picture or a video here to change the background."
    }
}

/// The canvas's own keys, while it has the keyboard.
pub(super) fn on_key(app: &mut App, vk: u16, shift: bool) -> bool {
    if app.input.focus != Some(focus_key()) {
        return false;
    }
    let Some((i, layer)) = selected(app) else { return false };
    let Some(canvas) = canvas(app) else { return false };
    let step = if shift { 0.05 } else { 0.005 };
    let (dx, dy) = match vk {
        0x25 => (-step, 0.0),
        0x26 => (0.0, -step),
        0x27 => (step, 0.0),
        0x28 => (0.0, step),
        0xBB | 0x6B => { resize(app, i, 1.05); return true }
        0xBD | 0x6D => { resize(app, i, 1.0 / 1.05); return true }
        0x1B => { state(app).selected = None; return true }
        _ => return false,
    };
    let [x, y, w, h] = place(app, canvas, &layer);
    // The same distance on screen both ways.
    let dy = dy * f64::from(canvas.width() / canvas.height());
    nudge(app, i, [x + dx, y + dy, w, h], "Position layer");
    true
}

/// The nine places of the Position menu, by column and row.
pub(super) const PLACES: [[&str; 3]; 3] =
    [["Top left", "Top", "Top right"], ["Left", "Center", "Right"], ["Bottom left", "Bottom", "Bottom right"]];

/// Where a layer of this size sits for one of [`PLACES`].
fn spot([.., w, h]: [f64; 4], column: u8, row: u8, aspect: f64) -> [f64; 4] {
    let along = |at: u8, size: f64, margin: f64| match at {
        0 => margin,
        1 => (1.0 - size) / 2.0,
        _ => 1.0 - size - margin,
    };
    [along(column, w, MARGIN / aspect), along(row, h, MARGIN), w, h]
}

/// The Position menu for layer `i`: its current place in words, and what it offers.
pub(super) fn places(app: &App, i: usize) -> Option<(&'static str, Vec<crate::actions::MenuItem>)> {
    use crate::actions::MenuItem;
    let canvas = canvas(app)?;
    let aspect = f64::from(canvas.width() / canvas.height());
    let now = place(app, canvas, raw(app)["wallpaper"]["layers"].get(i)?);
    let near = |to: [f64; 4]| now.iter().zip(to).all(|(a, b)| (a - b).abs() < 0.002);
    let mut shown = "Where you put it";
    let mut menu = Vec::new();
    for (row, names) in PLACES.iter().enumerate() {
        for (column, name) in names.iter().enumerate() {
            let (column, row) = (column as u8, row as u8);
            let on = near(spot(now, column, row, aspect));
            if on {
                shown = name;
            }
            menu.push(MenuItem::choice(*name, on, view::action(Command::Place(i, column, row))));
        }
        menu.push(MenuItem::Separator);
    }
    let full = now[2] > 0.998 || now[3] > 0.998;
    if full && shown == "Center" {
        shown = "Whole screen";
    }
    menu.push(MenuItem::new("As big as the screen", view::action(Command::Fill(i))));
    Some((shown, menu))
}

pub(super) fn put(app: &mut App, i: usize, column: u8, row: u8) {
    let Some((canvas, layer)) = canvas(app).zip(raw(app)["wallpaper"]["layers"].get(i).cloned()) else { return };
    let to = spot(place(app, canvas, &layer), column, row, f64::from(canvas.width() / canvas.height()));
    app.set(&edit(app, format!("/wallpaper/layers/{i}/rect"), "Position layer"), json!(to));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drag(grab: Grab, from: [f64; 4]) -> Drag {
        Drag {
            canvas: Rect::new(50.0, 100.0, 800.0, 400.0),
            start: Point { x: 250.0, y: 200.0 },
            grab,
            path: String::new(),
            before: Value::Null,
            from,
            spare: (200.0, 0.0),
            moved: true,
            guides: [None; 2],
        }
    }

    fn close(value: &Value, want: [f64; 4]) {
        for (i, want) in want.into_iter().enumerate() {
            assert!((value[i].as_f64().unwrap() - want).abs() < 1e-4, "{value} is not {want:?} at {i}");
        }
    }

    #[test]
    fn a_layer_follows_the_pointer_and_sticks_to_the_middle_and_the_edges() {
        let d = drag(Grab::Layer(0), [0.2, 0.1, 0.3, 0.2]);
        let (value, guides) = moved(&d, Point { x: 290.0, y: 260.0 }, 6.0);
        close(&value, [0.25, 0.25, 0.3, 0.2]);
        assert_eq!(guides, [None; 2]);
        // Its middle is 0.005 (4 px) from the screen's.
        let (value, guides) = moved(&d, Point { x: 366.0, y: 260.0 }, 6.0);
        close(&value, [0.35, 0.25, 0.3, 0.2]);
        assert_eq!(guides, [Some(0.5), None]);
        // Far outside, a sliver stays to drag it back by.
        let (value, _) = moved(&d, Point { x: -900.0, y: 260.0 }, 6.0);
        assert!((value[0].as_f64().unwrap() - (SMALLEST - 0.3)).abs() < 1e-6);
    }

    #[test]
    fn a_corner_keeps_the_shape_and_the_opposite_corner() {
        let d = drag(Grab::Corner(0, false, false), [0.2, 0.2, 0.4, 0.4]);
        let (value, _) = moved(&d, Point { x: 290.0, y: 220.0 }, 0.0);
        close(&value, [0.25, 0.25, 0.35, 0.35]);
        let d = drag(Grab::Corner(0, true, true), [0.2, 0.2, 0.4, 0.4]);
        let (value, guides) = moved(&d, Point { x: 568.0, y: 200.0 }, 6.0);
        close(&value, [0.2, 0.2, 0.8, 0.8]);
        assert_eq!(guides, [Some(1.0), None]);
        let (value, _) = moved(&d, Point { x: -900.0, y: -900.0 }, 0.0);
        close(&value, [0.2, 0.2, SMALLEST, SMALLEST]);
    }

    #[test]
    fn a_photo_moves_with_the_pointer_only_where_it_is_cropped() {
        let d = drag(Grab::Photo, [0.5, 0.5, 0.0, 0.0]);
        // 200 px are hidden across, none down.
        assert_eq!(moved(&d, Point { x: 300.0, y: 390.0 }, 6.0).0, json!([0.25, 0.5]));
        assert_eq!(moved(&d, Point { x: -900.0, y: 0.0 }, 6.0).0, json!([1.0, 0.5]));
    }

    #[test]
    fn a_picture_is_outlined_where_the_engine_fits_it() {
        // A square picture in a full-screen rect on a 2:1 screen takes the middle half.
        let [x, y, w, h] = fitted([0.0, 0.0, 1.0, 1.0], (512.0, 512.0), 2.0);
        assert_eq!([x, y, w, h], [0.25, 0.0, 0.5, 1.0]);
    }
}
