//! The frozen screen: drag for an area, click for the window under the pointer, or use the bar.
//! One of these covers each display; they share one session.
use glaze_app::{
    Model, Window,
    glaze_ui::{
        Cursor, Image, Op, Point, Rect, Rgba, ShadowLevel, TextRole,
        el::{
            self, Align, El, Handled, KeyCode, PointerEvent, PointerPhase, Tx, el, row, text, token,
        },
        icons::Icon,
    },
    parts,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

use crate::screen::Display;

/// Seconds to wait before freezing the screen again, for menus that close when clicked away from.
const DELAYS: [u8; 3] = [3, 5, 10];
/// Less than this and the hand slipped: it was a click.
const SLIP: f32 = 5.0;

/// How a session ends, or starts over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Choice {
    /// Part of a display, in its device pixels.
    Area(usize, Rect),
    Everything,
    /// Freeze the screen again after this many seconds.
    Later(u8),
    /// Freeze it again now, with or without the pointer.
    Pointer(bool),
    Cancel,
}

/// What the displays' pickers share.
#[derive(Default)]
pub struct Session {
    pub choice: Option<Choice>,
    /// The display the pointer is on: it has the bar.
    pub here: usize,
    pub with_pointer: bool,
    pub displays: usize,
}

pub struct Picker {
    window: Window,
    session: Rc<RefCell<Session>>,
    index: usize,
    display: Rc<Display>,
    /// The pointer, and where a press began, in device pixels.
    at: Option<Point>,
    pressed: Option<Point>,
}

impl Picker {
    /// `pointer` is where it is on the desktop, for the display it is on.
    pub fn new(
        session: Rc<RefCell<Session>>,
        index: usize,
        display: Rc<Display>,
        pointer: Option<(i32, i32)>,
    ) -> Self {
        let at = pointer.map(|(x, y)| Point::new((x - display.at.0) as f32, (y - display.at.1) as f32));
        Self { window: Window::default(), session, index, display, at, pressed: None }
    }
    /// The pointer is on another display now.
    pub fn left(&mut self) {
        (self.at, self.pressed) = (None, None);
    }
    /// The area being dragged out, once it is more than a slip.
    fn dragged(&self) -> Option<Rect> {
        let (from, to) = (self.pressed?, self.at?);
        ((to.x - from.x).hypot(to.y - from.y) >= SLIP * self.display.scale)
            .then(|| area(from, to, self.display.size()))
    }
    /// The window under the pointer, or the display when there is none.
    fn under(&self) -> Option<Rect> {
        let at = self.at?;
        let window = self.display.windows.iter().find(|w| w.contains(at)).copied();
        Some(window.unwrap_or(self.display.whole()))
    }
    fn choose(&self, choice: Choice) {
        self.session.borrow_mut().choice = Some(choice);
    }
    fn whole(&self) -> Choice {
        Choice::Area(self.index, self.display.whole())
    }
}

/// The whole pixels two corners span, both included, inside the display.
fn area(a: Point, b: Point, (w, h): (f32, f32)) -> Rect {
    let axis = |a: f32, b: f32, limit: f32| {
        let (low, high) = (a.min(b).floor().max(0.0), (a.max(b).floor() + 1.0).min(limit));
        (low, (high - low).max(1.0))
    };
    let ((x, w), (y, h)) = (axis(a.x, b.x, w), axis(a.y, b.y, h));
    Rect::new(x, y, w, h)
}

impl Model for Picker {
    type Message = ();
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, (): ()) {}

    fn view(&self) -> El<Self> {
        let dragged = self.dragged();
        let bright = dragged.or_else(|| self.under().filter(|_| self.pressed.is_none()));
        let picture = self.display.image.clone();
        let (scale, at) = (self.display.scale, self.at.filter(|_| dragged.is_some()));
        let zoomed = at.map(|at| Arc::new(magnified(&picture, at, (TIMES * scale).round() as u32)));
        let mut root = el()
            .key("screen")
            .w_full()
            .h_full()
            .cursor(Cursor::Crosshair)
            .on_pointer(pointer)
            .on_key(keys)
            .child(
                el::paint(move |f, rect, _| {
                    f.push(Op::Image { rect, image: picture.clone(), opacity: 1.0, source: None });
                    f.push(Op::Fill { rect, radius: 0.0, color: Rgba::new(0.0, 0.0, 0.0, 0.42) });
                    let Some(area) = bright else { return };
                    // The chosen part on top as it is, so only its own pixels change as it grows.
                    f.push(Op::Image { rect: area, image: picture.clone(), opacity: 1.0, source: Some(area) });
                    let line = (1.5 * scale).round().max(1.0);
                    let edge = area.inflate(line / 2.0).intersect(rect.inflate(-line / 2.0));
                    f.push(Op::Stroke { rect: edge, radius: 0.0, width: line, color: Rgba::new(1.0, 1.0, 1.0, 0.95) });
                })
                .absolute(0.0, 0.0)
                .w_full()
                .h_full(),
            );
        if let Some(area) = dragged {
            root = root.child(badge(area, scale, self.display.size()));
        }
        if let (Some(at), Some(image)) = (at, zoomed) {
            root = root.child(loupe(at, image, scale, self.display.size()));
        }
        let session = self.session.borrow();
        if session.here == self.index && self.pressed.is_none() {
            root = root.child(bar(&session, self.display.size().0 / scale));
        }
        root
    }
}

/// "640 × 360" by the area's corner, inside the display.
fn badge(area: Rect, scale: f32, (w, h): (f32, f32)) -> El<Picker> {
    let label = format!("{} × {}", area.width(), area.height());
    let (width, height) = (label.chars().count() as f32 * 7.6 + 20.0, 26.0);
    let x = (area.left / scale).min(w / scale - width - 8.0).max(8.0);
    let below = area.bottom / scale + 8.0;
    let y = if below + height + 8.0 <= h / scale { below } else { (area.bottom / scale - height - 8.0).max(8.0) };
    row()
        .absolute(x, y)
        .w(width)
        .h(height)
        .radius(7.0)
        .align(Align::Center)
        .justify(el::Justify::Center)
        .fill(Rgba::new(0.08, 0.08, 0.09, 0.92))
        .child(text(label).font(TextRole::Callout).color(Rgba::new(1.0, 1.0, 1.0, 1.0)))
}

/// The magnifier shows this many pixels each way, each this many design pixels large.
const SEEN: u32 = 15;
const TIMES: f32 = 8.0;

/// The pixels around the pointer, each a clear square `times` across.
fn magnified(picture: &Image, at: Point, times: u32) -> Image {
    let side = SEEN * times;
    let half = i64::from(SEEN / 2);
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let from = (at.x as i64 + i64::from(x / times) - half, at.y as i64 + i64::from(y / times) - half);
            let inside = (0..i64::from(picture.width)).contains(&from.0) && (0..i64::from(picture.height)).contains(&from.1);
            pixels.extend(if inside { picture.pixel(from.0 as u32, from.1 as u32) } else { [20, 20, 20, 255] });
        }
    }
    Image { width: side, height: side, pixels }
}

/// A close look at the corner being placed.
fn loupe(at: Point, image: Arc<Image>, scale: f32, (w, h): (f32, f32)) -> El<Picker> {
    let side = image.width as f32 / scale;
    let gap = 22.0;
    let place = |at: f32, limit: f32| {
        let after = at / scale + gap;
        if after + side + 8.0 <= limit / scale { after } else { at / scale - gap - side }
    };
    let one = side / SEEN as f32;
    let middle = side / 2.0 - one / 2.0;
    el().absolute(place(at.x, w), place(at.y, h))
        .size(side)
        .radius(10.0)
        .shadow_level(ShadowLevel::Raised)
        .child(el::image(image).size(side).radius(10.0).absolute(0.0, 0.0))
        .child(el().size(side).radius(10.0).absolute(0.0, 0.0).border(1.5, Rgba::new(1.0, 1.0, 1.0, 0.9)))
        .child(el().absolute(middle, middle).size(one).border(1.0, Rgba::new(1.0, 0.25, 0.25, 1.0)))
}

fn bar(session: &Session, width: f32) -> El<Picker> {
    const WIDE: f32 = 592.0;
    let labelled = |key: &'static str, glyph: Icon, label: String, hint: &'static str| {
        row()
            .key(key)
            .h(36.0)
            .pad_x(12.0)
            .gap(8.0)
            .radius(9.0)
            .align(Align::Center)
            .role(glaze_app::glaze_ui::Role::Button)
            .label(label.clone())
            .tooltip(hint)
            .cursor(Cursor::Arrow)
            .child(el::icon(glyph).size(17.0).color(token::LABEL))
            .child(text(label).color(token::LABEL))
    };
    let mut tools = row()
        .align(Align::Center)
        .gap(2.0)
        .child(
            text("Drag an area or click a window").color(token::SECONDARY).grow(1.0).min_w(0.0),
        )
        .child(
            labelled("display", Icon::Desktop, "Display".into(), "This whole display (Enter)")
                .on_press(|m: &mut Picker| m.choose(m.whole())),
        );
    if session.displays > 1 {
        tools = tools.child(
            labelled("everything", Icon::Layers, "All".into(), "Every display (Ctrl+A)")
                .on_press(|m: &mut Picker| m.choose(Choice::Everything)),
        );
    }
    let delays = DELAYS.iter().map(|seconds| {
        let seconds = *seconds;
        row()
            .key(format!("later/{seconds}"))
            .size(36.0)
            .radius(9.0)
            .align(Align::Center)
            .justify(el::Justify::Center)
            .role(glaze_app::glaze_ui::Role::Button)
            .label(format!("In {seconds} seconds"))
            .tooltip(format!("Take it in {seconds} seconds"))
            .cursor(Cursor::Arrow)
            .on_press(move |m: &mut Picker| m.choose(Choice::Later(seconds)))
            .child(text(format!("{seconds}s")).color(token::LABEL))
    });
    let with = session.with_pointer;
    tools = tools
        .child(parts::rule())
        .children(delays)
        .child(parts::rule())
        .child(
            parts::chosen(
                parts::tool(Icon::Pointer, "Show the pointer", move |m: &mut Picker| m.choose(Choice::Pointer(!with))),
                with,
            )
            .cursor(Cursor::Arrow),
        )
        .child(parts::tool(Icon::Close, "Cancel (Esc)", |m: &mut Picker| m.choose(Choice::Cancel)).cursor(Cursor::Arrow));
    tools
        .key("bar")
        .absolute((width - WIDE) / 2.0, 24.0)
        .w(WIDE)
        .h(52.0)
        .pad_x(16.0)
        .radius(14.0)
        .fill(el::Paint::Theme(|t| t.color.elevated.with_alpha(1.0)))
        .shadow_level(ShadowLevel::Popover)
        .cursor(Cursor::Arrow)
        // A press on the bar beside its buttons isn't one on the screen under it.
        .on_pointer(|_, _, _| false)
}

fn pointer(m: &mut Picker, e: &PointerEvent, tx: &mut Tx) -> bool {
    tx.instant();
    let scale = m.display.scale;
    let at = Point::new(e.at.x * scale, e.at.y * scale);
    match e.phase {
        PointerPhase::Hover => {
            m.session.borrow_mut().here = m.index;
            let before = m.under();
            m.at = Some(at);
            return m.under() != before;
        }
        PointerPhase::Down if e.button == glaze_app::glaze_ui::Button::Right => m.choose(Choice::Cancel),
        PointerPhase::Down => (m.at, m.pressed) = (Some(at), Some(at)),
        PointerPhase::Move => m.at = Some(at),
        PointerPhase::Up => {
            m.at = Some(at);
            if let Some(area) = m.dragged().or_else(|| m.under().filter(|_| m.pressed.is_some())) {
                m.choose(Choice::Area(m.index, area));
            }
            m.pressed = None;
        }
        PointerPhase::Cancel => m.pressed = None,
    }
    true
}

fn keys(m: &mut Picker, key: KeyCode, tx: &mut Tx) -> Handled {
    match key {
        // Out of the drag first, then out of the capture.
        KeyCode::ESCAPE if m.pressed.take().is_some() => {}
        KeyCode::ESCAPE => m.choose(Choice::Cancel),
        KeyCode::ENTER => m.choose(m.whole()),
        _ if tx.modifiers().ctrl && key == KeyCode::of('A') => m.choose(Choice::Everything),
        _ => return Handled::No,
    }
    Handled::Yes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(windows: Vec<Rect>) -> Picker {
        let image = Image { width: 400, height: 300, pixels: vec![128; 400 * 300 * 4] };
        let display = Display { at: (0, 0), scale: 2.0, image: Arc::new(image), windows };
        Picker::new(Rc::default(), 0, Rc::new(display), None)
    }

    #[test]
    fn an_area_is_whole_pixels_inside_the_display_whichever_way_it_is_dragged() {
        let size = (400.0, 300.0);
        let area = |a: (f32, f32), b: (f32, f32)| area(Point::new(a.0, a.1), Point::new(b.0, b.1), size);
        assert_eq!(area((10.2, 20.8), (19.5, 29.1)), Rect::new(10.0, 20.0, 10.0, 10.0));
        assert_eq!(area((19.5, 29.1), (10.2, 20.8)), Rect::new(10.0, 20.0, 10.0, 10.0));
        assert_eq!(area((390.0, 290.0), (900.0, -50.0)), Rect::new(390.0, 0.0, 10.0, 291.0));
    }

    #[test]
    fn a_click_takes_the_front_window_and_the_display_where_there_is_none() {
        let (front, back) = (Rect::new(50.0, 50.0, 100.0, 100.0), Rect::new(0.0, 0.0, 200.0, 200.0));
        let mut p = picker(vec![front, back]);
        for (at, expected) in [((60.0, 60.0), front), ((10.0, 10.0), back), ((390.0, 290.0), p.display.whole())] {
            p.at = Some(Point::new(at.0, at.1));
            assert_eq!(p.under(), Some(expected));
        }
        // A hand that shakes while clicking hasn't dragged.
        p.pressed = Some(Point::new(60.0, 60.0));
        p.at = Some(Point::new(66.0, 60.0));
        assert_eq!(p.dragged(), None);
        p.at = Some(Point::new(80.0, 70.0));
        assert_eq!(p.dragged(), Some(Rect::new(60.0, 60.0, 21.0, 11.0)));
        let loupe = magnified(&p.display.image, Point::new(0.0, 0.0), 8);
        assert_eq!((loupe.pixel(0, 0)[0], loupe.pixel(119, 119)[0]), (20, 128));
    }
}
