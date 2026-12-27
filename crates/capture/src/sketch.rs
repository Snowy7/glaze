//! Marking up a capture on the frozen screen, before it is copied: the chosen area stays bright,
//! its edges can still be moved, and a bar beside it has the tools. Everything counts in the
//! display's own pixels.
use crate::picker::Picker;
use glaze_app::{
    glaze_ui::{
        Button as Mouse, Cursor, Image, Op, Point, Rect, Rgba, ShadowLevel,
        el::{self, Align, El, Handled, Justify, KeyCode, PointerEvent, PointerPhase, Tx, row},
        icons::Icon,
    },
    kit::{Button, Popover},
    marks::{self, Grip, Mark, Paper},
    pad::{Pad, Page, Sheet, Tool, button},
    parts,
};
use std::sync::Arc;

/// How near an edge a press takes hold of it, and the size of the dots that say so.
const REACH: f32 = 6.0;
const DOT: f32 = 7.0;
/// The bar with the tools, and how far it stays from the area.
const BAR: f32 = 44.0;
const WIDE: f32 = 532.0;
const APART: f32 = 12.0;

pub struct Sketch {
    pub area: Rect,
    /// The display's size and scale.
    screen: (f32, f32),
    scale: f32,
    pad: Pad,
    page: Page,
    /// The area's edge under the pointer, and the one in the hand with the area before.
    near: Option<Grip>,
    edge: Option<(Grip, Rect)>,
    /// The panel with colours, thicknesses and the like is open.
    styling: bool,
}

/// What a key or a press on the bar asks of the capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    /// Keep the capture as it is.
    Done,
    /// Choose another area.
    Back,
}

/// Hands the pad and its page to one of the tools' buttons.
fn with(m: &mut Picker, change: &mut dyn FnMut(&mut Pad, &mut dyn Sheet)) {
    m.sketching(|sketch| change(&mut sketch.pad, &mut sketch.page));
}

impl Sketch {
    pub fn new(area: Rect, screen: (f32, f32), scale: f32) -> Self {
        let mut sketch = Self {
            area,
            screen,
            scale,
            pad: Pad::new(Tool::Pen, true, 0.0, scale),
            page: Page::default(),
            near: None,
            edge: None,
            styling: false,
        };
        sketch.fit();
        sketch
    }
    /// A large area has thicker lines.
    fn fit(&mut self) {
        let line = marks::line_width((self.area.width(), self.area.height())).max(2.5 * self.scale);
        self.pad.fit(line, self.scale);
    }

    /// The marks, from the area's corner.
    pub fn finish(mut self) -> Vec<Mark> {
        self.pad.finish_text(&mut self.page);
        for mark in &mut self.page.marks {
            mark.shape.shift(-self.area.left, -self.area.top);
        }
        self.page.marks
    }

    fn undo(&mut self, back: bool) {
        self.pad.finish_text(&mut self.page);
        if self.page.undo(back) {
            self.pad.let_go();
        }
    }

    /// The wheel over the area makes the lines thinner or thicker.
    pub fn wheel(&mut self, delta: f32) -> bool {
        self.pad.wheel(&mut self.page, delta)
    }

    fn grip(&self, at: Point) -> Option<Grip> {
        marks::grip(self.area, at, REACH * self.scale)
    }

    pub fn cursor(&self) -> Cursor {
        match self.edge.map(|(grip, _)| grip).or(self.near) {
            Some((0, 0)) => self.pad.cursor(),
            Some((_, 0)) => Cursor::ResizeHorizontal,
            Some((0, _)) => Cursor::ResizeVertical,
            Some((x, y)) if x == y => Cursor::Resize,
            Some(_) => Cursor::ResizeRising,
            // A chosen mark may reach out of the area.
            None if self.pad.is_held() => self.pad.cursor(),
            None => Cursor::Arrow,
        }
    }

    /// Whether its edge is being moved: the size is worth a word then, and the tools are not.
    pub fn resizing(&self) -> bool {
        self.edge.is_some()
    }

    /// `at`: in the display's pixels.
    pub fn pointer(&mut self, e: &PointerEvent, at: Point, tx: &mut Tx) -> bool {
        if let Some((grip, before)) = self.edge {
            if matches!(e.phase, PointerPhase::Move | PointerPhase::Up) {
                let travel = e.travel();
                let by = (travel.x * self.scale, travel.y * self.scale);
                let area = marks::drag(before, grip, by, None, self.screen);
                let (x, y) = (area.left.round(), area.top.round());
                self.area = Rect::new(x, y, (area.right.round() - x).max(1.0), (area.bottom.round() - y).max(1.0));
            }
            if matches!(e.phase, PointerPhase::Up | PointerPhase::Cancel) {
                self.edge = None;
                self.fit();
            }
            return true;
        }
        // The handles of a chosen mark come before the area's edge.
        let grip = if self.pad.on_handle(&self.page.marks, at) { Some((0, 0)) } else { self.grip(at) };
        match e.phase {
            PointerPhase::Hover => {
                let moved = std::mem::replace(&mut self.near, grip) != grip;
                return self.pad.pointer(&mut self.page, e, at, tx) || moved;
            }
            PointerPhase::Down if e.button == Mouse::Left && grip != Some((0, 0)) => {
                self.pad.finish_text(&mut self.page);
                self.edge = grip.map(|grip| (grip, self.area));
            }
            _ => return self.pad.pointer(&mut self.page, e, at, tx),
        }
        true
    }

    pub fn key(&mut self, key: KeyCode, tx: &mut Tx) -> (Handled, Option<Leave>) {
        let mods = tx.modifiers();
        if key == KeyCode::ESCAPE && std::mem::take(&mut self.styling) {
            return (Handled::Yes, None);
        }
        if !self.pad.is_typing() {
            match key {
                KeyCode::ENTER => return (Handled::Yes, Some(Leave::Done)),
                _ if mods.ctrl && key == KeyCode::of('C') => return (Handled::Yes, Some(Leave::Done)),
                _ if mods.ctrl && key == KeyCode::of('Z') => {
                    self.undo(!mods.shift);
                    return (Handled::Yes, None);
                }
                _ if mods.ctrl && key == KeyCode::of('Y') => {
                    self.undo(false);
                    return (Handled::Yes, None);
                }
                _ => {}
            }
        }
        match self.pad.key(&mut self.page, key, mods) {
            true => (Handled::Yes, None),
            false if key == KeyCode::ESCAPE => (Handled::Yes, Some(Leave::Back)),
            false => (Handled::No, None),
        }
    }

    /// The marks and the dots on the area's edge, over the frozen picture.
    pub fn draw(&self, picture: &Arc<Image>) -> Vec<Op> {
        let paper = Paper { picture: Some(picture), full: self.screen, origin: Point::new(0.0, 0.0), k: 1.0 };
        let marks = &self.page.marks;
        let mut ops = vec![Op::Clipped { rect: self.area, ops: self.pad.draw(marks, &paper).into() }];
        let size = (DOT * self.scale).round();
        let middle = self.area.center();
        for x in [self.area.left, middle.x, self.area.right] {
            for y in [self.area.top, middle.y, self.area.bottom] {
                if (x, y) == (middle.x, middle.y) {
                    continue;
                }
                let dot = Rect::new((x - size / 2.0).round(), (y - size / 2.0).round(), size, size);
                let edge = Rgba::new(0.0, 0.0, 0.0, 0.35);
                ops.push(Op::Fill { rect: dot.inflate(self.scale), radius: size / 2.0 + self.scale, color: edge });
                ops.push(Op::Fill { rect: dot, radius: size / 2.0, color: Rgba::new(1.0, 1.0, 1.0, 1.0) });
            }
        }
        ops.extend(self.pad.draw_chosen(marks, &paper, self.scale));
        ops
    }

    /// The words being typed, where they will be.
    pub fn typing(&self) -> Vec<El<Picker>> {
        self.pad.field(with, (0.0, 0.0), 1.0 / self.scale)
    }

    /// The tools and what to do with it: under the area, or where there is room.
    pub fn bar(&self) -> El<Picker> {
        let screen = (self.screen.0 / self.scale, self.screen.1 / self.scale);
        let (left, right) = (self.area.left / self.scale, self.area.right / self.scale);
        let (under, over) = (self.area.bottom / self.scale + APART, self.area.top / self.scale - APART - BAR);
        let y = if under + BAR + 8.0 <= screen.1 {
            under
        } else if over >= 8.0 {
            over
        } else {
            self.area.bottom / self.scale - APART - BAR
        };
        let marks = &self.page.marks;
        let options = el::popover(Popover::new(self.pad.panel(marks, with)).build().key("options"))
            .open(self.styling)
            .align(Align::Center)
            .on_dismiss(|m: &mut Picker| m.sketching(|s| s.styling = false));
        let style = button("style", "Color, thickness and more", self.styling, self.pad.sample(marks))
            .on_press(|m: &mut Picker| m.sketching(|s| s.styling = !s.styling))
            .overlay(options);
        let undo = button("undo", "Undo (Ctrl+Z)", false, el::icon(Icon::Undo).size(16.0))
            .on_press(|m: &mut Picker| m.sketching(|s| s.undo(true)));
        let close = button("back", "Choose another area (Esc)", false, el::icon(Icon::Close).size(16.0))
            .on_press(|m: &mut Picker| m.leave(Leave::Back));
        let done = Button::new("Done")
            .key("done")
            .on_press(|m: &mut Picker| m.leave(Leave::Done))
            .build()
            .tooltip("Keep it (Enter)");
        let wide = WIDE.min(screen.0 - 16.0);
        let x = ((left + right - wide) / 2.0).min(screen.0 - wide - 8.0).max(8.0);
        row()
            .key("marks")
            .absolute(x.round(), y.round())
            .w(wide)
            .h(BAR)
            .pad_x(8.0)
            .gap(2.0)
            .radius(14.0)
            .align(Align::Center)
            .justify(Justify::Between)
            .fill(el::Paint::Theme(|t| t.color.elevated.with_alpha(1.0)))
            .shadow_level(ShadowLevel::Popover)
            .cursor(Cursor::Arrow)
            // A press beside its buttons isn't one on the picture under it.
            .on_pointer(|_, _, _| true)
            .children(self.pad.tools(with))
            .child(parts::rule())
            .child(style)
            .child(parts::enabled(undo, self.page.can_undo(true)))
            .child(close)
            .child(done)
    }

    /// Puts some marks in, for a picture of the drawing.
    pub fn sample(&mut self, styling: bool) {
        self.page.marks = glaze_app::pad::samples(self.area, self.scale);
        self.pad.choose_last(&self.page.marks);
        self.styling = styling;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glaze_app::marks::{Form, Shape};

    fn event(phase: PointerPhase, at: Point, from: Point) -> PointerEvent {
        PointerEvent {
            phase,
            button: Mouse::Left,
            at,
            local: at,
            delta: Point::new(0.0, 0.0),
            origin: from,
            size: (1000.0, 500.0),
            mods: Default::default(),
            clicks: 1,
        }
    }

    #[test]
    fn marks_count_from_the_area_whose_edge_can_still_be_moved() {
        let mut s = Sketch::new(Rect::new(100.0, 50.0, 200.0, 100.0), (1000.0, 500.0), 1.0);
        let mut tx = Tx::default();
        let mut drag = |s: &mut Sketch, from: (f32, f32), to: (f32, f32)| {
            let (from, to) = (Point::new(from.0, from.1), Point::new(to.0, to.1));
            for (phase, at) in [(PointerPhase::Down, from), (PointerPhase::Move, to), (PointerPhase::Up, to)] {
                s.pointer(&event(phase, at, from), at, &mut tx);
            }
        };
        assert_eq!(s.key(KeyCode::of('A'), &mut Tx::default()).0, Handled::Yes);
        drag(&mut s, (120.0, 60.0), (180.0, 90.0));
        drag(&mut s, (300.0, 100.0), (400.0, 100.0));
        assert_eq!(s.area, Rect::new(100.0, 50.0, 300.0, 100.0));
        // Outside of it nothing is drawn.
        drag(&mut s, (600.0, 300.0), (700.0, 400.0));
        assert_eq!(s.page.marks.len(), 1);
        s.undo(true);
        assert!(s.page.marks.is_empty());
        s.undo(false);
        // Escape lets go of the arrow first.
        drag(&mut s, (150.0, 70.0), (190.0, 90.0));
        assert_eq!(s.key(KeyCode::ESCAPE, &mut Tx::default()).1, None);
        assert_eq!(s.key(KeyCode::ESCAPE, &mut Tx::default()).1, Some(Leave::Back));
        let marks = s.finish();
        assert_eq!(marks[0].shape, Shape::Form(Form::Arrow, Point::new(20.0, 10.0), Point::new(80.0, 40.0)));
    }
}
