//! Marks on a picture or on the live screen: strokes, shapes, words, steps and covers, as Photos,
//! Capture and the board draw them with the tools of [`pad`](crate::pad). They are a list that
//! touches no pixels until [`drawn`]; their places are the canvas's own pixels.
use crate::picture;
use glaze_ui::{Cursor, DisplayList, Image, Op, Point, Rect, Rgba, TextStyle, Transform, Ui, VARIABLE, render};
use std::{f32::consts::TAU, sync::Arc};

pub const COLOURS: [(&str, Rgba); 9] = [
    ("Red", Rgba::new(0.93, 0.22, 0.21, 1.0)),
    ("Orange", Rgba::new(0.98, 0.55, 0.12, 1.0)),
    ("Yellow", Rgba::new(0.98, 0.80, 0.18, 1.0)),
    ("Green", Rgba::new(0.20, 0.72, 0.38, 1.0)),
    ("Blue", Rgba::new(0.18, 0.50, 0.96, 1.0)),
    ("Purple", Rgba::new(0.56, 0.34, 0.90, 1.0)),
    ("Pink", Rgba::new(0.94, 0.38, 0.66, 1.0)),
    ("Black", BLACK),
    ("White", Rgba::new(1.0, 1.0, 1.0, 1.0)),
];
pub const BLACK: Rgba = Rgba::new(0.07, 0.07, 0.08, 1.0);
/// How thick lines can be, in medium lines, and how large words then are: they differ less, for
/// the smallest must still be read.
pub const WIDTHS: [(&str, f32, f32); 6] = [
    ("Fine", 0.35, 0.6),
    ("Thin", 0.6, 0.78),
    ("Medium", 1.0, 1.0),
    ("Thick", 1.8, 1.5),
    ("Bold", 3.2, 2.3),
    ("Broad", 6.0, 3.6),
];
/// The one everything starts with.
pub const MEDIUM: usize = 2;

const HIGHLIGHT_ALPHA: f32 = 0.36;
/// A highlighter's width in lines.
const HIGHLIGHT: f32 = 5.5;
const SOFT: f32 = 0.17;
/// The points one stroke can have.
const LONGEST: usize = 4096;
/// What says that a mark is chosen: the same on every picture and in every look.
const HOLD: Rgba = Rgba::new(0.23, 0.53, 1.0, 1.0);

/// How wide a text mark's words are, in its text size: a mark is placed and picked up where
/// nothing can measure text. A little generous, by the semibold letters of [`VARIABLE`].
fn text_width(text: &str) -> f32 {
    text.chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | 'I' | '!' | ' ' | '.' | ',' | ':' | ';' | '\'' | '|' => 0.28,
            'f' | 't' | 'r' | 'J' | '1' | '(' | ')' | '[' | ']' | '-' | '/' | '\\' | '*' | '_' | '"' => 0.41,
            's' | 'z' | 'c' | 'x' | 'v' | 'L' | '?' => 0.50,
            'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.92,
            // Arabic letters join.
            '\u{600}'..='\u{6ff}' => 0.45,
            'A'..='Z' | '&' | '+' | '=' | '<' | '>' | '#' => 0.70,
            '\u{2e80}'.. => 1.05,
            _ => 0.59,
        })
        .sum()
}

/// A medium line on a picture of this size: it looks the same on a phone photo and on a small
/// screenshot.
pub fn line_width((w, h): (f32, f32)) -> f32 {
    (w.max(h) / 320.0).max(2.5)
}

/// What is made by dragging from one point to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Box,
    Ellipse,
    Diamond,
    Line,
    Arrow,
    /// Solid: nothing under it stays.
    Cover,
    Blur,
}
impl Form {
    /// Those that can become one another.
    pub const SHAPES: [Self; 5] = [Self::Box, Self::Ellipse, Self::Diamond, Self::Line, Self::Arrow];

    pub fn is_shape(self) -> bool {
        Self::SHAPES.contains(&self)
    }
    /// It has an inside to fill.
    pub fn closed(self) -> bool {
        matches!(self, Self::Box | Self::Ellipse | Self::Diamond)
    }
}

/// How a line runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Dash {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

/// What is inside a closed shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fill {
    #[default]
    None,
    /// Its colour, thin enough to see through.
    Soft,
    Solid,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Pen(Vec<Point>),
    Highlight(Vec<Point>),
    Form(Form, Point, Point),
    Text(Point, Arc<str>),
    Step(Point, usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub shape: Shape,
    pub colour: Rgba,
    /// The line's width. Words and steps have their size by it.
    pub width: f32,
    pub dash: Dash,
    pub fill: Fill,
}

/// What a chosen mark is resized by: its corners and sides, or a line's two ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    Start,
    End,
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
}
impl Handle {
    pub fn cursor(self) -> Cursor {
        match self {
            Self::Start | Self::End => Cursor::Crosshair,
            Self::NorthWest | Self::SouthEast => Cursor::Resize,
            Self::NorthEast | Self::SouthWest => Cursor::ResizeRising,
            Self::North | Self::South => Cursor::ResizeVertical,
            Self::East | Self::West => Cursor::ResizeHorizontal,
        }
    }
}

/// The number the next step gets.
pub fn next_step(marks: &[Mark]) -> usize {
    let number = |mark: &Mark| if let Shape::Step(_, n) = mark.shape { n } else { 0 };
    marks.iter().map(number).max().unwrap_or(0) + 1
}

/// The marks in the order they are drawn: blurs first. They are made from the picture itself, so
/// one over a cover would bring back what that covers.
pub fn ordered(marks: &[Mark]) -> impl DoubleEndedIterator<Item = (usize, &Mark)> {
    let these = move |blurs: bool| marks.iter().enumerate().filter(move |(_, mark)| mark.is_blur() == blurs);
    these(true).chain(these(false))
}

/// The mark seen at `at`, or no further from it than `tolerance`.
pub fn topmost(marks: &[Mark], at: Point, tolerance: f32) -> Option<usize> {
    ordered(marks).rev().find(|(_, mark)| mark.touches(at, tolerance)).map(|(i, _)| i)
}

/// The picture with the marks in its pixels. `full`: the size the marks count in.
pub fn drawn(picture: Arc<Image>, full: (f32, f32), marks: &[Mark]) -> anyhow::Result<Image> {
    let mut list = DisplayList::default();
    list.ops.push(Op::Image {
        rect: Rect::new(0.0, 0.0, full.0, full.1),
        image: picture.clone(),
        opacity: 1.0,
        source: None,
    });
    let paper = Paper { picture: Some(&picture), full, origin: Point::new(0.0, 0.0), k: 1.0 };
    for (_, mark) in ordered(marks) {
        mark.draw(&mut list.ops, &paper);
    }
    render(&mut Ui::new()?, &list, picture.width, picture.height)
}

/// What marks are drawn on, and where it lies.
#[derive(Clone, Copy)]
pub struct Paper<'a> {
    /// The picture under them, at any size: a blur is made from it. The live screen has none.
    pub picture: Option<&'a Arc<Image>>,
    /// The size the marks count in.
    pub full: (f32, f32),
    /// Where the canvas's corner goes, and how large its pixels are there.
    pub origin: Point,
    pub k: f32,
}
impl Paper<'_> {
    fn at(&self, p: Point) -> Point {
        Point::new(self.origin.x + p.x * self.k, self.origin.y + p.y * self.k)
    }
    /// Pixelation obscures an area visually. Use a solid cover for private information.
    fn hidden(&self, picture: &Image, area: Rect) -> Image {
        const CELL: f32 = 18.0;
        let shrunk = picture.width as f32 / self.full.0.max(1.0);
        let px = |v: f32| (v.max(0.0) * shrunk) as u32;
        let part =
            picture::crop(picture, px(area.left), px(area.top), px(area.width()).max(1), px(area.height()).max(1));
        let cells = |length: f32| ((length / CELL).round() as u32).clamp(2, 400);
        let mut small = picture::cover(&part, cells(area.width()), cells(area.height()));
        let mean = picture::cover(&part, 1, 1).pixels;
        for pixel in small.pixels.as_chunks_mut::<4>().0 {
            for (value, mean) in pixel.iter_mut().zip(&mean) {
                *value = ((u16::from(*value) * 3 + u16::from(*mean) * 2) / 5) as u8;
            }
        }
        small
    }
}

impl Shape {
    fn points(&mut self) -> Vec<&mut Point> {
        match self {
            Self::Pen(points) | Self::Highlight(points) => points.iter_mut().collect(),
            Self::Step(at, _) | Self::Text(at, _) => vec![at],
            Self::Form(_, a, b) => vec![a, b],
        }
    }

    pub fn place(&mut self, to: impl Fn(Point) -> Point) {
        for point in self.points() {
            *point = to(*point);
        }
    }

    pub fn shift(&mut self, dx: f32, dy: f32) {
        self.place(|p| Point::new(p.x + dx, p.y + dy));
    }

    /// The pointer moved on while drawing. With `even` (Shift) strokes and lines run straight, in
    /// steps of 45°, and the rest is as wide as high.
    pub fn extend(&mut self, to: Point, even: bool) {
        match self {
            Self::Pen(points) | Self::Highlight(points) if even => {
                points.truncate(1);
                let from = points.first().copied().unwrap_or(to);
                points.push(straight(from, to));
            }
            Self::Pen(points) | Self::Highlight(points) => {
                if points.len() < LONGEST && points.last().is_none_or(|last| distance(*last, to) >= 1.0) {
                    points.push(to);
                }
            }
            Self::Form(Form::Line | Form::Arrow, from, end) => *end = if even { straight(*from, to) } else { to },
            Self::Form(_, from, end) if even => {
                let (x, y) = (to.x - from.x, to.y - from.y);
                let side = x.abs().max(y.abs());
                *end = Point::new(from.x + side.copysign(x), from.y + side.copysign(y));
            }
            Self::Form(_, _, end) => *end = to,
            Self::Step(..) | Self::Text(..) => {}
        }
    }

    /// The stroke is done: without the points that say nothing, and what was meant to run along a
    /// row of words does. `slip` is how far a hand strays from where it wants to be.
    pub fn settle(&mut self, slip: f32) {
        if let Self::Highlight(points) = self
            && let [from, .., to] = points[..]
            && (to.x - from.x).abs() > (to.y - from.y).abs() * 12.0
            && points.iter().all(|p| (p.y - from.y).abs() <= slip * 6.0)
        {
            let y = points.iter().map(|p| p.y).sum::<f32>() / points.len() as f32;
            let across = points.iter().map(|p| p.x);
            let ends = (across.clone().fold(f32::MAX, f32::min), across.fold(f32::MIN, f32::max));
            *points = vec![Point::new(ends.0, y), Point::new(ends.1, y)];
        }
        if let Self::Pen(points) | Self::Highlight(points) = self {
            *points = simplified(points, slip);
        }
    }
}

impl Mark {
    pub fn new(shape: Shape, colour: Rgba, width: f32) -> Self {
        Self { shape, colour, width, dash: Dash::Solid, fill: Fill::None }
    }

    fn is_blur(&self) -> bool {
        matches!(self.shape, Shape::Form(Form::Blur, ..))
    }

    /// Whether it is nothing that was meant: no words, or a drag no longer than `slip`.
    pub fn is_speck(&self, slip: f32) -> bool {
        match &self.shape {
            Shape::Form(_, a, b) => distance(*a, *b) < slip,
            Shape::Text(_, text) => text.trim().is_empty(),
            _ => false,
        }
    }

    pub fn text_size(&self) -> f32 {
        self.width * 9.0
    }

    /// The shape it is, when it can become another.
    pub fn form(&self) -> Option<Form> {
        match self.shape {
            Shape::Form(form, ..) if form.is_shape() => Some(form),
            _ => None,
        }
    }

    /// Makes another shape of a shape. A line that lay flat becomes one with some height.
    pub fn become_form(&mut self, to: Form) {
        let least = self.width * 14.0;
        let Shape::Form(form, a, b) = &mut self.shape else { return };
        if !form.is_shape() || !to.is_shape() {
            return;
        }
        if to.closed() && !form.closed() {
            let mut area = between(*a, *b);
            let (wide, high) = ((least - area.width()).max(0.0) / 2.0, (least - area.height()).max(0.0) / 2.0);
            area = Rect { left: area.left - wide, right: area.right + wide, top: area.top - high, bottom: area.bottom + high };
            (*a, *b) = (Point::new(area.left, area.top), Point::new(area.right, area.bottom));
        }
        *form = to;
    }

    /// The box around all of it.
    pub fn bounds(&self) -> Rect {
        match &self.shape {
            Shape::Pen(points) => around(points).inflate(self.width),
            Shape::Highlight(points) => around(points).inflate(self.width * HIGHLIGHT / 2.0),
            Shape::Step(at, _) => Rect::new(at.x, at.y, 0., 0.).inflate(self.text_size() * 0.9),
            Shape::Text(at, text) => {
                let (size, (wide, high)) = (self.text_size(), plate_size(text));
                Rect::new(at.x - size * 0.28, at.y, size * wide, size * high)
            }
            Shape::Form(_, a, b) => between(*a, *b).inflate(self.width),
        }
    }

    /// The box its handles are on: that of a shape goes through its line.
    pub fn frame(&self) -> Rect {
        match &self.shape {
            Shape::Form(_, a, b) => between(*a, *b),
            _ => self.bounds(),
        }
    }

    /// Its handles, corners before sides. A side shorter than `least` has none.
    pub fn handles(&self, least: f32) -> Vec<(Handle, Point)> {
        match &self.shape {
            Shape::Form(Form::Line | Form::Arrow, a, b) => return vec![(Handle::Start, *a), (Handle::End, *b)],
            Shape::Step(..) => return Vec::new(),
            _ => {}
        }
        let (b, c) = (self.frame(), self.frame().center());
        let mut handles = vec![
            (Handle::NorthWest, Point::new(b.left, b.top)),
            (Handle::NorthEast, Point::new(b.right, b.top)),
            (Handle::SouthEast, Point::new(b.right, b.bottom)),
            (Handle::SouthWest, Point::new(b.left, b.bottom)),
        ];
        // Words only grow as a whole.
        if matches!(self.shape, Shape::Text(..)) {
            return handles;
        }
        if b.width() >= least {
            handles.extend([(Handle::North, Point::new(c.x, b.top)), (Handle::South, Point::new(c.x, b.bottom))]);
        }
        if b.height() >= least {
            handles.extend([(Handle::East, Point::new(b.right, c.y)), (Handle::West, Point::new(b.left, c.y))]);
        }
        handles
    }

    /// The nearest handle within `reach`.
    pub fn handle(&self, p: Point, reach: f32) -> Option<Handle> {
        let near = self.handles(reach * 2.5).into_iter().map(|(handle, at)| (handle, distance(p, at)));
        near.filter(|(_, d)| *d <= reach).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(handle, _)| handle)
    }

    /// The line it is drawn with, and whether that comes back to where it began.
    fn outline(&self) -> Option<(Vec<Point>, bool)> {
        Some(match &self.shape {
            Shape::Pen(points) => (smooth(points, self.width), false),
            Shape::Form(Form::Line | Form::Arrow, a, b) => (vec![*a, *b], false),
            Shape::Form(Form::Box, a, b) => (rounded(between(*a, *b), self.width * 1.5), true),
            Shape::Form(Form::Ellipse, a, b) => {
                let r = between(*a, *b);
                let (c, rx, ry) = (r.center(), r.width() / 2.0, r.height() / 2.0);
                let steps = (std::f32::consts::PI * (2.0 * rx.max(ry)).sqrt()).ceil().clamp(24.0, 180.0);
                let at = |i: usize| (i as f32 / steps * TAU).sin_cos();
                ((0..steps as usize).map(at).map(|(sin, cos)| Point::new(c.x + rx * cos, c.y + ry * sin)).collect(), true)
            }
            Shape::Form(Form::Diamond, a, b) => {
                let (r, c) = (between(*a, *b), between(*a, *b).center());
                let tips = [(c.x, r.top), (r.right, c.y), (c.x, r.bottom), (r.left, c.y)];
                (tips.map(|(x, y)| Point::new(x, y)).into(), true)
            }
            _ => return None,
        })
    }

    /// The two short lines at the end of an arrow.
    fn head(&self) -> Option<[Point; 2]> {
        let Shape::Form(Form::Arrow, a, b) = self.shape else { return None };
        // A thin arrow's is larger than its line asks for, a thick one's smaller.
        let long = (5.5 * self.width.powf(0.8)).max(self.width * 3.0).min(distance(a, b) * 0.6);
        let angle = (b.y - a.y).atan2(b.x - a.x) + std::f32::consts::PI;
        Some([-0.52f32, 0.52].map(|side| Point::new(b.x + long * (angle + side).cos(), b.y + long * (angle + side).sin())))
    }

    fn inside(&self, p: Point) -> bool {
        let Shape::Form(form, a, b) = self.shape else { return false };
        let (r, c) = (between(a, b), between(a, b).center());
        let (x, y) = ((p.x - c.x).abs() / (r.width() / 2.0).max(0.5), (p.y - c.y).abs() / (r.height() / 2.0).max(0.5));
        match form {
            Form::Ellipse => x * x + y * y <= 1.0,
            Form::Diamond => x + y <= 1.0,
            _ => x <= 1.0 && y <= 1.0,
        }
    }

    /// Whether `p` is on it, or no further from it than `tolerance`. A shape that isn't filled is
    /// only its line.
    pub fn touches(&self, p: Point, tolerance: f32) -> bool {
        if !self.bounds().inflate(tolerance + self.width * 3.0).contains(p) {
            return false;
        }
        match &self.shape {
            Shape::Highlight(points) => far(points, false, p) <= self.width * HIGHLIGHT / 2.0 + tolerance,
            Shape::Text(..) => self.bounds().inflate(tolerance / 2.0).contains(p),
            Shape::Step(at, _) => distance(p, *at) <= self.text_size() * 0.9 + tolerance / 2.0,
            Shape::Form(Form::Cover | Form::Blur, a, b) => between(*a, *b).inflate(tolerance / 2.0).contains(p),
            _ => {
                let near = self.width / 2.0 + tolerance;
                let head = |tips: [Point; 2]| {
                    let Shape::Form(_, _, end) = self.shape else { return false };
                    tips.iter().any(|tip| apart(p, end, *tip) <= near)
                };
                self.outline().is_some_and(|(line, closed)| far(&line, closed, p) <= near)
                    || self.head().is_some_and(head)
                    || self.fill != Fill::None && self.inside(p)
            }
        }
    }

    /// Whether all of it lies in `area`.
    pub fn within(&self, area: Rect) -> bool {
        let b = self.frame();
        b.left >= area.left && b.right <= area.right && b.top >= area.top && b.bottom <= area.bottom
    }

    /// It, with `handle` dragged to `to`. With `even` (Shift) corners keep its proportions, and
    /// lines run in steps of 45°.
    pub fn resized(&self, handle: Handle, to: Point, even: bool) -> Self {
        let mut next = self.clone();
        let was = self.frame();
        match &mut next.shape {
            Shape::Form(Form::Line | Form::Arrow, a, b) => {
                let (moved, other) = if handle == Handle::Start { (a, *b) } else { (b, *a) };
                let to = if even { straight(other, to) } else { to };
                if distance(to, other) >= 1.0 {
                    *moved = to;
                }
            }
            Shape::Form(_, a, b) => {
                let r = resize_rect(was, handle, to, even, 4.0, true);
                (*a, *b) = (Point::new(r.left, r.top), Point::new(r.right, r.bottom));
            }
            Shape::Pen(points) | Shape::Highlight(points) => {
                let r = resize_rect(was, handle, to, even, 4.0, false);
                let along = |v: f32, from: f32, length: f32| if length > 0.5 { (v - from) / length } else { 0.5 };
                for p in points {
                    let (u, v) = (along(p.x, was.left, was.width()), along(p.y, was.top, was.height()));
                    *p = Point::new(r.left + u * r.width(), r.top + v * r.height());
                }
            }
            Shape::Text(at, _) => {
                // The corner across from the handle stays.
                let west = matches!(handle, Handle::NorthWest | Handle::SouthWest);
                let north = matches!(handle, Handle::NorthWest | Handle::NorthEast);
                let still = Point::new(if west { was.right } else { was.left }, if north { was.bottom } else { was.top });
                let k = ((to.x - still.x).abs() / was.width()).max((to.y - still.y).abs() / was.height());
                next.width = (self.width * k).clamp(0.8, 400.0);
                let k = next.width / self.width;
                let left = if west { still.x - was.width() * k } else { still.x };
                let top = if north { still.y - was.height() * k } else { still.y };
                *at = Point::new(left + next.width * 9.0 * 0.28, top);
            }
            Shape::Step(..) => {}
        }
        next
    }

    pub fn draw(&self, ops: &mut Vec<Op>, paper: &Paper) {
        let to = |p: Point| paper.at(p);
        let (color, width) = (self.colour, self.width * paper.k);
        match &self.shape {
            Shape::Highlight(points) => {
                let points: Vec<Point> = smooth(points, self.width * HIGHLIGHT).into_iter().map(to).collect();
                highlight(&points, (width * HIGHLIGHT).max(6.0), color, ops);
            }
            Shape::Pen(..) | Shape::Form(Form::Box | Form::Ellipse | Form::Diamond | Form::Line | Form::Arrow, ..) => {
                self.draw_inside(ops, paper);
                let Some((mut line, closed)) = self.outline() else { return };
                line.iter_mut().for_each(|p| *p = to(*p));
                match self.shape {
                    // One stroke has cleaner corners than a line in pieces.
                    Shape::Form(Form::Box, a, b) if self.dash == Dash::Solid => {
                        let rect = between(to(a), to(b));
                        ops.push(Op::Stroke { rect, radius: corner(rect, width * 1.5), width, color });
                    }
                    _ => run(&line, closed, width, color, self.dash, ops),
                }
                if let (Some(tips), Shape::Form(_, _, end)) = (self.head(), &self.shape) {
                    run(&[to(tips[0]), to(*end), to(tips[1])], false, width, color, Dash::Solid, ops);
                }
            }
            Shape::Text(at, text) => {
                let size = self.text_size() * paper.k;
                let at = to(*at);
                let mut style = TextStyle::new(VARIABLE, size);
                style.weight = 600;
                let (wide, high) = plate_size(text);
                ops.push(Op::Fill {
                    rect: Rect::new(at.x - size * 0.28, at.y, size * wide, size * high),
                    color: plate(color),
                    radius: size * 0.25,
                });
                for (i, line) in text.split('\n').enumerate() {
                    let y = at.y + size * LEADING * i as f32;
                    ops.push(Op::Text {
                        // Never cut, should the font's letters be wider than thought.
                        rect: Rect::new(at.x, y, size * (wide * 1.5 + 1.0), size * 1.5),
                        text: line.into(),
                        style: style.clone(),
                        color,
                    });
                }
            }
            Shape::Step(at, n) => {
                let size = self.text_size() * paper.k;
                let at = to(*at);
                ops.push(dot(at, size * 1.8, color));
                let ink = if luma(color) > 0.58 { 0. } else { 1. };
                let mut style = TextStyle::new(VARIABLE, size);
                style.weight = 700;
                let label = n.to_string();
                ops.push(Op::Text {
                    rect: Rect::new(at.x - size * 0.29 * label.len() as f32, at.y - size * 0.75, size * 2., size * 1.5),
                    text: label.into(),
                    style,
                    color: Rgba::new(ink, ink, ink, 1.),
                });
            }
            Shape::Form(Form::Cover, a, b) => ops.push(Op::Fill {
                rect: between(to(*a), to(*b)),
                radius: 0.,
                color: color.with_alpha(1.),
            }),
            Shape::Form(Form::Blur, a, b) => {
                let area = between(*a, *b).intersect(Rect::new(0.0, 0.0, paper.full.0, paper.full.1));
                if let Some(picture) = paper.picture.filter(|_| !area.is_empty()) {
                    ops.push(Op::Image {
                        rect: between(to(Point::new(area.left, area.top)), to(Point::new(area.right, area.bottom))),
                        image: Arc::new(paper.hidden(picture, area)),
                        opacity: 1.0,
                        source: None,
                    });
                }
            }
        }
    }

    fn draw_inside(&self, ops: &mut Vec<Op>, paper: &Paper) {
        let Shape::Form(form, a, b) = self.shape else { return };
        let color = match self.fill {
            Fill::None => return,
            Fill::Soft => self.colour.with_alpha(SOFT),
            Fill::Solid => self.colour,
        };
        let rect = between(paper.at(a), paper.at(b));
        // A circle, or a square on its corner, stretched to the box.
        const UNIT: f32 = 100.0;
        let stretched = |turn: f32, side: f32, radius: f32| {
            let (c, scale) = (rect.center(), (rect.width() / 2.0 / UNIT, rect.height() / 2.0 / UNIT));
            let turned = Transform::new(Point::new(0., 0.), turn, (1., 1.), (0., 0.));
            Op::Transformed {
                transform: Transform::new(Point::new(0., 0.), 0., scale, (c.x, c.y)).compose(turned),
                ops: Arc::from([Op::Fill { rect: Rect::new(-side, -side, side * 2., side * 2.), radius, color }]),
            }
        };
        ops.push(match form {
            Form::Box => Op::Fill { rect, radius: corner(rect, self.width * paper.k * 1.5), color },
            Form::Ellipse => stretched(0., UNIT, UNIT),
            Form::Diamond => stretched(std::f32::consts::FRAC_PI_4, UNIT * std::f32::consts::FRAC_1_SQRT_2, 0.),
            _ => return,
        });
    }

    /// Says that it is chosen. `ui` is the screen's scale; with `handles` it can be resized by
    /// them, and `hot` is the one under the pointer.
    pub fn draw_chosen(&self, ops: &mut Vec<Op>, paper: &Paper, ui: f32, handles: bool, hot: Option<Handle>) {
        if let Shape::Form(Form::Line | Form::Arrow, a, b) = self.shape {
            let width = self.width * paper.k + 6.0 * ui;
            ops.push(Op::Line { from: paper.at(a), to: paper.at(b), width, color: HOLD.with_alpha(0.24) });
        } else {
            let b = self.frame();
            let (from, to) = (paper.at(Point::new(b.left, b.top)), paper.at(Point::new(b.right, b.bottom)));
            ops.push(Op::Stroke { rect: between(from, to), radius: 0.0, width: ui.max(1.0), color: HOLD });
        }
        for (handle, at) in self.handles(30.0 * ui / paper.k).into_iter().filter(|_| handles) {
            let (at, size) = (paper.at(at), if hot == Some(handle) { 12.0 } else { 9.0 } * ui);
            ops.push(dot(at, size + 3.0 * ui, HOLD));
            ops.push(dot(at, size, Rgba::new(1.0, 1.0, 1.0, 1.0)));
        }
    }
}

/// The box dragged round marks to choose them.
pub fn draw_choosing(a: Point, b: Point, paper: &Paper, ui: f32) -> [Op; 2] {
    let rect = between(paper.at(a), paper.at(b));
    [
        Op::Fill { rect, radius: 0.0, color: HOLD.with_alpha(0.12) },
        Op::Stroke { rect, radius: 0.0, width: ui.max(1.0), color: HOLD },
    ]
}

/// What words lie on, so that they are read on anything.
pub fn plate(ink: Rgba) -> Rgba {
    let edge = if luma(ink) > 0.5 { 0.07 } else { 1.0 };
    Rgba::new(edge, edge, edge, 0.93)
}

/// How far apart lines of words are, in text sizes.
pub const LEADING: f32 = 1.3;

/// How wide and high the plate under words is, in text sizes.
fn plate_size(text: &str) -> (f32, f32) {
    let wide = text.split('\n').map(text_width).fold(0.0, f32::max);
    (wide + 0.56, 1.5 + LEADING * text.matches('\n').count() as f32)
}

/// A line through `points`, solid or in pieces, with round ends.
fn run(points: &[Point], closed: bool, width: f32, color: Rgba, dash: Dash, ops: &mut Vec<Op>) {
    let first = points.first().copied();
    let all = points.iter().copied().chain(first.filter(|_| closed && points.len() > 2));
    let all: Vec<Point> = all.collect();
    let (on, off) = match dash {
        // Lines end square: a dot at each point joins them.
        Dash::Solid => {
            ops.extend(first.map(|p| dot(p, width, color)));
            for pair in all.windows(2) {
                ops.push(Op::Line { from: pair[0], to: pair[1], width, color });
                if width > 1.6 {
                    ops.push(dot(pair[1], width, color));
                }
            }
            return;
        }
        Dash::Dashed => (width * 2.2 + 4.0, width * 2.2 + 3.0),
        Dash::Dotted => (0.0, width * 1.9 + 1.0),
    };
    let length: f32 = all.windows(2).map(|p| distance(p[0], p[1])).sum();
    // The pieces come out even, so a closed line has no seam and an open one ends as it began.
    let whole = if closed { length } else { length - on };
    let k = whole.max(0.0) / ((whole / (on + off)).round().max(1.0) * (on + off));
    let (on, off) = (on * k.clamp(0.5, 2.0), off * k.clamp(0.5, 2.0));
    let (mut drawing, mut left) = if on > 0.0 { (true, on) } else { (false, off) };
    ops.push(dot(all[0], width, color));
    for pair in all.windows(2) {
        let (mut from, long) = (pair[0], distance(pair[0], pair[1]));
        let mut gone = 0.0;
        while long - gone > left {
            gone += left;
            let to = towards(pair[0], pair[1], gone / long);
            if drawing && left > 0.0 {
                ops.push(Op::Line { from, to, width, color });
            }
            // The end of a dash, or the start of the next.
            if !(closed && distance(to, all[0]) < 0.5) {
                ops.push(dot(to, width, color));
            }
            drawing = !drawing;
            left = if drawing { on } else { off };
            if left <= 0.0 {
                (drawing, left) = (false, off);
            }
            from = to;
        }
        if drawing && long > gone {
            ops.push(Op::Line { from, to: pair[1], width, color });
            ops.push(dot(pair[1], width, color));
        }
        left -= long - gone;
    }
    if !closed && !drawing {
        ops.push(dot(all[all.len() - 1], width, color));
    }
}

/// A stroke as the hand meant it: gentle bends are drawn wide, sharp ones barely rounded.
fn smooth(points: &[Point], width: f32) -> Vec<Point> {
    let Some((first, last)) = points.first().zip(points.last()) else { return vec![] };
    let mut out = vec![*first];
    for [a, b, c] in points.array_windows().copied() {
        let (ab, bc) = (distance(a, b), distance(b, c));
        if ab < 0.01 || bc < 0.01 {
            continue;
        }
        let turn = ((b.x - a.x) * (c.x - b.x) + (b.y - a.y) * (c.y - b.y)) / (ab * bc);
        let most = if turn < 0.5 { width } else { width * 16.0 };
        let (before, after) = ((ab / 2.0).min(most), (bc / 2.0).min(most));
        let (from, to) = (towards(b, a, before / ab), towards(b, c, after / bc));
        let steps = ((before + after) * (1.0 - turn).max(0.0).sqrt() * 0.8).ceil().clamp(1.0, 8.0) as usize;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let p = towards(towards(from, b, t), towards(b, to, t), t);
            if out.last().is_none_or(|last| distance(*last, p) > 0.05) {
                out.push(p);
            }
        }
    }
    if points.len() > 1 {
        out.push(*last);
    }
    out
}

fn corner(rect: Rect, radius: f32) -> f32 {
    radius.min(rect.width() / 4.0).min(rect.height() / 4.0)
}

/// The outline of a box with round corners.
fn rounded(rect: Rect, radius: f32) -> Vec<Point> {
    let r = corner(rect, radius);
    let corners = [(rect.right - r, rect.top + r), (rect.right - r, rect.bottom - r), (rect.left + r, rect.bottom - r), (rect.left + r, rect.top + r)];
    let turn = |(quarter, (x, y)): (usize, (f32, f32))| {
        (0..=4).map(move |i| {
            let (sin, cos) = ((quarter as f32 - 1.0 + i as f32 / 4.0) * TAU / 4.0).sin_cos();
            Point::new(x + r * cos, y + r * sin)
        })
    };
    corners.into_iter().enumerate().flat_map(turn).collect()
}

/// A highlighter's stroke as pictures of a part each: where it crosses itself it is no darker, as
/// lines drawn one over the other would be.
fn highlight(points: &[Point], width: f32, color: Rgba, ops: &mut Vec<Op>) {
    const TILE: i32 = 256;
    let radius = width / 2.0;
    let box_of = |a: Point, b: Point| {
        let r = between(a, b).inflate(radius + 1.0);
        [r.left.floor() as i32, r.top.floor() as i32, r.right.ceil() as i32, r.bottom.ceil() as i32]
    };
    let lines: Vec<_> = match points {
        [] => return,
        [only] => vec![(*only, *only)],
        _ => points.windows(2).map(|p| (p[0], p[1])).collect(),
    };
    let lines: Vec<_> = lines.into_iter().map(|(a, b)| (a, b, box_of(a, b))).collect();
    let all = lines.iter().map(|(_, _, r)| *r).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
    let Some([left, top, right, bottom]) = all else { return };
    for ty in top.div_euclid(TILE)..=(bottom - 1).div_euclid(TILE) {
        for tx in left.div_euclid(TILE)..=(right - 1).div_euclid(TILE) {
            let tile = [(tx * TILE).max(left), (ty * TILE).max(top), ((tx + 1) * TILE).min(right), ((ty + 1) * TILE).min(bottom)];
            let (w, h) = ((tile[2] - tile[0]) as usize, (tile[3] - tile[1]) as usize);
            let mut cover: Vec<u8> = Vec::new();
            for (a, b, r) in &lines {
                let (x0, y0) = (r[0].max(tile[0]), r[1].max(tile[1]));
                let (x1, y1) = (r[2].min(tile[2]), r[3].min(tile[3]));
                if x0 >= x1 || y0 >= y1 {
                    continue;
                }
                if cover.is_empty() {
                    cover = vec![0; w * h];
                }
                for y in y0..y1 {
                    let row = (y - tile[1]) as usize * w;
                    for x in x0..x1 {
                        let far = apart(Point::new(x as f32 + 0.5, y as f32 + 0.5), *a, *b);
                        let is = ((radius + 0.5 - far).clamp(0.0, 1.0) * 255.0) as u8;
                        let at = &mut cover[row + (x - tile[0]) as usize];
                        *at = is.max(*at);
                    }
                }
            }
            if cover.iter().all(|c| *c == 0) {
                continue;
            }
            let pixel = |c: u8| {
                let a = f32::from(c) * HIGHLIGHT_ALPHA;
                [color.b * a, color.g * a, color.r * a, a].map(|v| v.round() as u8)
            };
            let table: [[u8; 4]; 256] = std::array::from_fn(|c| pixel(c as u8));
            ops.push(Op::Image {
                rect: Rect::new(tile[0] as f32, tile[1] as f32, w as f32, h as f32),
                image: Arc::new(Image {
                    width: w as u32,
                    height: h as u32,
                    pixels: cover.iter().flat_map(|c| table[usize::from(*c)]).collect(),
                }),
                opacity: 1.0,
                source: None,
            });
        }
    }
}

fn dot(at: Point, width: f32, color: Rgba) -> Op {
    Op::Fill { rect: Rect::new(at.x - width / 2.0, at.y - width / 2.0, width, width), radius: width / 2.0, color }
}

fn luma(c: Rgba) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

pub fn distance(a: Point, b: Point) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// The point `t` of the way from `a` to `b`.
fn towards(a: Point, b: Point, t: f32) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// As far from `from` as `to` is, in the nearest direction of eight.
fn straight(from: Point, to: Point) -> Point {
    let step = std::f32::consts::FRAC_PI_4;
    let (sin, cos) = (((to.y - from.y).atan2(to.x - from.x) / step).round() * step).sin_cos();
    let long = distance(from, to);
    Point::new(from.x + long * cos, from.y + long * sin)
}

/// How far `p` is from the line between `a` and `b`.
fn apart(p: Point, a: Point, b: Point) -> f32 {
    let (x, y) = (b.x - a.x, b.y - a.y);
    let long = x * x + y * y;
    let t = if long < 1e-8 { 0.0 } else { (((p.x - a.x) * x + (p.y - a.y) * y) / long).clamp(0.0, 1.0) };
    distance(p, Point::new(a.x + t * x, a.y + t * y))
}

/// How far `p` is from a line through `points`.
fn far(points: &[Point], closed: bool, p: Point) -> f32 {
    let back = points.last().zip(points.first()).filter(|_| closed || points.len() == 1);
    let pieces = points.windows(2).map(|pair| (&pair[0], &pair[1])).chain(back);
    pieces.map(|(a, b)| apart(p, *a, *b)).fold(f32::INFINITY, f32::min)
}

/// The fewest of `points` a line through is never further than `slip` from the rest (Ramer,
/// Douglas and Peucker's way).
fn simplified(points: &[Point], slip: f32) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    (keep[0], keep[points.len() - 1]) = (true, true);
    let mut left = vec![(0, points.len() - 1)];
    while let Some((from, to)) = left.pop() {
        let away = |i: usize| apart(points[i], points[from], points[to]);
        let Some(most) = (from + 1..to).max_by(|a, b| away(*a).total_cmp(&away(*b))) else { continue };
        if away(most) > slip {
            keep[most] = true;
            left.extend([(from, most), (most, to)]);
        }
    }
    points.iter().zip(keep).filter_map(|(p, keep)| keep.then_some(*p)).collect()
}

fn around(points: &[Point]) -> Rect {
    let boxes = points.iter().map(|p| Rect::new(p.x, p.y, 0.0, 0.0));
    boxes.reduce(Rect::union).unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0))
}

fn resize_rect(
    orig: Rect,
    handle: Handle,
    pointer: Point,
    keep_aspect: bool,
    min_size: f32,
    allow_flip: bool,
) -> Rect {
    let clamp_edge = |anchor: f32, moved: f32, default_sign: f32| -> (f32, f32) {
        let delta = moved - anchor;
        let final_delta = if allow_flip {
            let sign = if delta.abs() < 1e-3 {
                default_sign
            } else {
                delta.signum()
            };
            sign * delta.abs().max(min_size)
        } else {
            default_sign * (delta * default_sign).max(min_size)
        };
        let other = anchor + final_delta;
        (anchor.min(other), anchor.max(other))
    };

    match handle {
        Handle::West => {
            let (l, r) = clamp_edge(orig.right, pointer.x, -1.0);
            Rect::new(l, orig.top, r - l, orig.height())
        }
        Handle::East => {
            let (l, r) = clamp_edge(orig.left, pointer.x, 1.0);
            Rect::new(l, orig.top, r - l, orig.height())
        }
        Handle::North => {
            let (t, b) = clamp_edge(orig.bottom, pointer.y, -1.0);
            Rect::new(orig.left, t, orig.width(), b - t)
        }
        Handle::South => {
            let (t, b) = clamp_edge(orig.top, pointer.y, 1.0);
            Rect::new(orig.left, t, orig.width(), b - t)
        }
        Handle::NorthWest | Handle::NorthEast | Handle::SouthEast | Handle::SouthWest => {
            let (ax, ay, sx_def, sy_def) = match handle {
                Handle::NorthWest => (orig.right, orig.bottom, -1.0, -1.0),
                Handle::NorthEast => (orig.left, orig.bottom, 1.0, -1.0),
                Handle::SouthEast => (orig.left, orig.top, 1.0, 1.0),
                _ => (orig.right, orig.top, -1.0, 1.0),
            };
            if !keep_aspect {
                let (l, r) = clamp_edge(ax, pointer.x, sx_def);
                let (t, b) = clamp_edge(ay, pointer.y, sy_def);
                return Rect::new(l, t, r - l, b - t);
            }
            let raw_dx = pointer.x - ax;
            let raw_dy = pointer.y - ay;
            let ow = orig.width().max(1.0);
            let oh = orig.height().max(1.0);
            let sx = if allow_flip {
                if raw_dx.abs() < 1e-3 { sx_def } else { raw_dx.signum() }
            } else {
                sx_def
            };
            let sy = if allow_flip {
                if raw_dy.abs() < 1e-3 { sy_def } else { raw_dy.signum() }
            } else {
                sy_def
            };
            let min_scale = (min_size / ow).max(min_size / oh);
            let ax_mag = if allow_flip { raw_dx.abs() } else { (raw_dx * sx_def).max(0.0) };
            let ay_mag = if allow_flip { raw_dy.abs() } else { (raw_dy * sy_def).max(0.0) };
            let scale = (ax_mag / ow).max(ay_mag / oh).max(min_scale);
            let dx = sx * ow * scale;
            let dy = sy * oh * scale;
            let (l, r) = (ax.min(ax + dx), ax.max(ax + dx));
            let (t, b) = (ay.min(ay + dy), ay.max(ay + dy));
            Rect::new(l, t, r - l, b - t)
        }
        Handle::Start | Handle::End => orig,
    }
}

/// The box two opposite corners make, whichever way round.
pub fn between(a: Point, b: Point) -> Rect {
    Rect::new(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs())
}

/// What a press on the crop frame takes hold of: a direction per axis, both 0 for all of it.
pub type Grip = (i8, i8);

/// The part of the frame `area` within `reach` of `p`. Corners win over sides.
pub fn grip(area: Rect, p: Point, reach: f32) -> Option<Grip> {
    if !area.inflate(reach).contains(p) {
        return None;
    }
    let side = |v: f32, low: f32, high: f32| {
        if (v - low).abs() <= reach && (v - low).abs() <= (v - high).abs() {
            -1
        } else if (v - high).abs() <= reach {
            1
        } else {
            0
        }
    };
    Some((side(p.x, area.left, area.right), side(p.y, area.top, area.bottom)))
}

/// The frame after its grip moved by `dx, dy`: inside the picture, never tiny, and in shape
/// when `ratio` (width over height) asks for one. What is across from the grip stays put.
pub fn drag(start: Rect, (gx, gy): Grip, (dx, dy): (f32, f32), ratio: Option<f32>, (w, h): (f32, f32)) -> Rect {
    const LEAST: f32 = 8.0;
    let mut area = start;
    match (gx, gy) {
        (0, 0) => {
            let dx = dx.clamp(-start.left, (w - start.right).max(-start.left));
            let dy = dy.clamp(-start.top, (h - start.bottom).max(-start.top));
            return start.offset(dx, dy);
        }
        _ => {
            match gx {
                -1 => area.left = (start.left + dx).min(start.right - LEAST).max(0.0),
                1 => area.right = (start.right + dx).max(start.left + LEAST).min(w),
                _ => {}
            }
            match gy {
                -1 => area.top = (start.top + dy).min(start.bottom - LEAST).max(0.0),
                1 => area.bottom = (start.bottom + dy).max(start.top + LEAST).min(h),
                _ => {}
            }
        }
    }
    let Some(ratio) = ratio else { return area };
    let wide = area.width().max(area.height() * ratio);
    let size = match (gx, gy) {
        (_, 0) => (area.width(), area.width() / ratio),
        (0, _) => (area.height() * ratio, area.height()),
        _ => (wide, wide / ratio),
    };
    // How far it can grow with its far side, or its middle, where it is.
    let room = |grip: i8, low: f32, high: f32, limit: f32| match grip {
        -1 => high,
        1 => limit - low,
        _ => ((low + high) / 2.0).min(limit - (low + high) / 2.0) * 2.0,
    };
    let k = (room(gx, start.left, start.right, w) / size.0)
        .min(room(gy, start.top, start.bottom, h) / size.1)
        .min(1.0);
    let (width, height) = (size.0 * k, size.1 * k);
    let from = |grip: i8, low: f32, high: f32, length: f32| match grip {
        -1 => high - length,
        1 => low,
        _ => (low + high - length) / 2.0,
    };
    Rect::new(
        from(gx, start.left, start.right, width),
        from(gy, start.top, start.bottom, height),
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }
    fn mark(shape: Shape) -> Mark {
        Mark::new(shape, COLOURS[0].1, 4.0)
    }

    #[test]
    fn a_text_mark_is_as_wide_as_its_words() {
        let mut ui = Ui::new().unwrap();
        let mut style = TextStyle::new(VARIABLE, 100.0);
        style.weight = 600;
        for words in ["Hello", "illicit fill", "WWW MMM", "Click here first, then Save", "2026-12-26 (07:48)", "مرحبا بالعالم", "日本語"] {
            let real = ui.text.measure(words, &style).0 / 100.0;
            let thought = text_width(words);
            assert!(thought > real * 0.98 && thought < real * 1.3 + 0.1, "{words}: {thought} for {real}");
        }
        let [one, two] = ["Hello", "Hi\nHello"].map(|words| mark(Shape::Text(p(0.0, 0.0), words.into())));
        assert!((two.bounds().width() - one.bounds().width()).abs() < 0.01);
        assert!((two.bounds().height() - one.bounds().height() - LEADING * one.text_size()).abs() < 0.01);
    }

    #[test]
    fn shift_keeps_strokes_straight_and_boxes_even() {
        let (from, to) = (p(10.0, 10.0), p(110.0, 14.0));
        let mut arrow = Shape::Form(Form::Arrow, from, from);
        arrow.extend(to, true);
        assert!(matches!(arrow, Shape::Form(_, _, end) if (end.y - 10.0).abs() < 0.01 && end.x > 110.0));
        let mut square = Shape::Form(Form::Box, from, from);
        square.extend(p(-20.0, 15.0), true);
        assert_eq!(square, Shape::Form(Form::Box, from, p(-20.0, 40.0)));
        let mut pen = Shape::Pen(vec![from, p(20.0, 30.0), p(60.0, 9.0)]);
        pen.extend(to, true);
        assert!(matches!(&pen, Shape::Pen(points) if points.len() == 2 && (points[1].y - 10.0).abs() < 0.01));
    }

    #[test]
    fn a_highlight_along_a_row_of_words_runs_straight_and_a_drawn_one_stays() {
        let mut row = Shape::Highlight((0..40).map(|i| p(i as f32 * 5.0, 50.0 + (i % 3) as f32)).collect());
        row.settle(0.7);
        assert!(matches!(&row, Shape::Highlight(points) if points.len() == 2 && points[0].y == points[1].y));
        let mut ring = Shape::Highlight((0..40).map(|i| p(50.0 * (i as f32 / 6.0).cos(), 50.0 * (i as f32 / 6.0).sin())).collect());
        ring.settle(0.7);
        assert!(matches!(&ring, Shape::Highlight(points) if points.len() > 8));
    }

    #[test]
    fn what_is_seen_on_top_is_taken_first_and_a_blur_brings_nothing_back() {
        let area = |form, a: f32, b: f32| mark(Shape::Form(form, p(a, a), p(b, b)));
        let marks = [area(Form::Cover, 0.0, 50.0), area(Form::Blur, 10.0, 60.0), area(Form::Box, 0.0, 100.0)];
        assert_eq!(ordered(&marks).map(|(i, _)| i).collect::<Vec<_>>(), [1, 0, 2]);
        assert_eq!(topmost(&marks, p(20.0, 20.0), 3.0), Some(0));
        assert_eq!(topmost(&marks, p(55.0, 55.0), 3.0), Some(1));
        // A box is only its line, until it is filled.
        assert_eq!(topmost(&marks, p(80.0, 80.0), 3.0), None);
        assert_eq!(topmost(&marks, p(99.0, 40.0), 3.0), Some(2));
        let filled = Mark { fill: Fill::Soft, ..marks[2].clone() };
        assert!(filled.touches(p(80.0, 80.0), 3.0));
    }

    #[test]
    fn a_shape_is_resized_by_its_handles_and_becomes_another() {
        let mut shape = mark(Shape::Form(Form::Box, p(100.0, 100.0), p(200.0, 160.0)));
        assert_eq!(shape.handle(p(201.0, 159.0), 10.0), Some(Handle::SouthEast));
        assert_eq!(shape.handle(p(150.0, 100.0), 10.0), Some(Handle::North));
        let even = shape.resized(Handle::SouthEast, p(300.0, 180.0), true);
        assert_eq!(even.frame(), Rect::new(100.0, 100.0, 200.0, 120.0));
        assert_eq!(shape.resized(Handle::East, p(40.0, 130.0), false).frame(), Rect::new(40.0, 100.0, 60.0, 60.0));
        shape.become_form(Form::Diamond);
        assert_eq!((shape.form(), shape.frame()), (Some(Form::Diamond), Rect::new(100.0, 100.0, 100.0, 60.0)));
        let mut flat = mark(Shape::Form(Form::Line, p(50.0, 200.0), p(250.0, 200.0)));
        flat.become_form(Form::Ellipse);
        assert_eq!(flat.frame(), Rect::new(50.0, 172.0, 200.0, 56.0));
        // Words grow as a whole, away from the corner that stays.
        let words = mark(Shape::Text(p(20.0, 20.0), "Hello".into()));
        let was = words.frame();
        let larger = words.resized(Handle::NorthWest, p(was.right - was.width() * 2.0, was.top), false).frame();
        assert!((larger.right - was.right).abs() < 0.1 && (larger.bottom - was.bottom).abs() < 0.1);
        assert!((larger.width() - was.width() * 2.0).abs() < 0.1);
    }

    #[test]
    fn a_stroke_keeps_its_shape_with_far_fewer_points() {
        let drawn: Vec<Point> = (0..=80).map(|i| p(i as f32 * 2.0, 10.0)).chain([p(160.0, 90.0)]).collect();
        let kept = simplified(&drawn, 0.7);
        assert_eq!(kept, [p(0.0, 10.0), p(160.0, 10.0), p(160.0, 90.0)]);
        // The corner stays one: the line there is never further off than it is wide.
        assert!(far(&smooth(&kept, 4.0), false, p(160.0, 10.0)) < 4.0);
        assert!(smooth(&kept, 4.0).iter().all(|at| far(&kept, false, *at) < 2.0));
    }

    #[test]
    fn a_dashed_line_ends_as_it_began_and_a_closed_one_has_no_seam() {
        let pieces = |closed: bool, dash| {
            let mut ops = vec![];
            run(&[p(0.0, 0.0), p(200.0, 0.0), p(200.0, 80.0)], closed, 3.0, HOLD, dash, &mut ops);
            ops
        };
        let ends = |ops: &[Op]| {
            let ends = ops.iter().filter_map(|op| if let Op::Line { to, .. } = op { Some(*to) } else { None });
            ends.map(|to| distance(to, p(200.0, 80.0))).fold(f32::MAX, f32::min)
        };
        assert!(ends(&pieces(false, Dash::Dashed)) < 0.6);
        assert!(pieces(false, Dash::Dotted).iter().all(|op| matches!(op, Op::Fill { .. })));
        let length: f32 = pieces(true, Dash::Dashed).iter().map(|op| if let Op::Line { from, to, .. } = op { distance(*from, *to) } else { 0.0 }).sum();
        assert!((180.0..320.0).contains(&length), "about half of it is drawn: {length}");
    }

    #[test]
    fn a_highlight_is_no_darker_where_it_crosses_itself() {
        let mut ops = vec![];
        highlight(&[p(300.0, 40.0), p(200.0, 40.0), p(200.0, 80.0), p(250.0, 80.0), p(250.0, 20.0)], 20.0, HOLD, &mut ops);
        assert_eq!(ops.len(), 2, "one picture on either side of 256");
        let mut most = 0;
        for op in &ops {
            let Op::Image { image, .. } = op else { panic!() };
            most = most.max(image.pixels.iter().skip(3).step_by(4).copied().max().unwrap());
        }
        assert_eq!(most, (HIGHLIGHT_ALPHA * 255.0).round() as u8);
    }
}
