//! The tools marks are drawn with: the same in Capture, on the board and in Photos. A [`Pad`] is
//! what is in the hand. The marks lie on a [`Sheet`], which also remembers them for undo, and the
//! view that has both gives them to the tools' buttons through [`With`].
use crate::{
    icons,
    marks::{self, COLOURS, Dash, Fill, Form, Handle, MEDIUM, Mark, Paper, Shape, WIDTHS, ordered, topmost},
    parts,
};
use glaze_ui::{
    Button, Cursor, Image, Op, Point, Rect, Rgba, Role, TextRole,
    el::{self, Align, El, Justify, KeyCode, Modifiers, Paint, PointerEvent, PointerPhase, Tx, col, el, row, text, text_area, token},
    icons::Icon,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::Arc,
};

/// How near a handle a press takes hold of it, how near a mark, and how far a hand slips, all in
/// design pixels.
const REACH: f32 = 11.0;
const NEAR: f32 = 6.0;
const SLIP: f32 = 4.0;
/// A tool's button, and a colour's.
pub const TOOL: f32 = 30.0;
pub const COLOUR: f32 = 24.0;
/// What a highlighter begins with, among the [`COLOURS`].
const YELLOW: usize = 2;
/// What can be taken back.
const STEPS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pen,
    Highlight,
    Form(Form),
    Text,
    Step,
    Eraser,
}

/// The tools by their keys. Several shapes share one button: the first key in its hint.
const KEYS: [(char, Tool); 14] = [
    ('V', Tool::Select),
    ('P', Tool::Pen),
    ('H', Tool::Highlight),
    ('A', Tool::Form(Form::Arrow)),
    ('B', Tool::Form(Form::Box)),
    ('R', Tool::Form(Form::Box)),
    ('O', Tool::Form(Form::Ellipse)),
    ('D', Tool::Form(Form::Diamond)),
    ('L', Tool::Form(Form::Line)),
    ('T', Tool::Text),
    ('N', Tool::Step),
    ('U', Tool::Form(Form::Blur)),
    ('C', Tool::Form(Form::Cover)),
    ('E', Tool::Eraser),
];

/// What marks lie on.
pub trait Sheet {
    fn marks(&mut self) -> &mut Vec<Mark>;
    /// One step was made: how the marks were before it.
    fn keep(&mut self, before: Vec<Mark>);
}

/// A sheet with nothing but marks.
#[derive(Debug, Default)]
pub struct Page {
    pub marks: Vec<Mark>,
    back: VecDeque<Vec<Mark>>,
    forth: Vec<Vec<Mark>>,
}
impl Page {
    pub fn new(marks: Vec<Mark>) -> Self {
        Self { marks, ..Self::default() }
    }
    /// Takes the last step back, or makes it again.
    pub fn undo(&mut self, back: bool) -> bool {
        let Some(marks) = (if back { self.back.pop_back() } else { self.forth.pop() }) else { return false };
        let now = std::mem::replace(&mut self.marks, marks);
        if back { self.forth.push(now) } else { self.back.push_back(now) }
        true
    }
    pub fn can_undo(&self, back: bool) -> bool {
        if back { !self.back.is_empty() } else { !self.forth.is_empty() }
    }
}
impl Sheet for Page {
    fn marks(&mut self) -> &mut Vec<Mark> {
        &mut self.marks
    }
    fn keep(&mut self, before: Vec<Mark>) {
        if self.back.len() >= STEPS {
            self.back.pop_front();
        }
        self.back.push_back(before);
        self.forth.clear();
    }
}

/// Hands a view's pad and its sheet to one of the tools' buttons.
pub type With<M> = fn(&mut M, &mut dyn FnMut(&mut Pad, &mut dyn Sheet));

/// What a press is doing until it ends, and how the marks were before it.
enum Held {
    Drawing(Vec<Mark>),
    Moving(Vec<Mark>, Point),
    /// The mark by its handle.
    Resizing(Vec<Mark>, usize, Handle),
    Erasing(Vec<Mark>),
    /// A box round the marks to choose: its two corners, and what was chosen before.
    Choosing(Point, Point, Vec<usize>),
}

/// Words being typed: the mark they become, and the marks before when it was one already.
struct Typing {
    mark: Mark,
    text: String,
    before: Option<Vec<Mark>>,
}

/// Marks as they were last drawn, so that only what changed is made again.
#[derive(Default)]
struct Drawn {
    /// The size, corner, scale and picture they were drawn for.
    #[expect(clippy::type_complexity)]
    on: Option<((f32, f32), (f32, f32), f32, Option<Arc<Image>>)>,
    marks: VecDeque<(Mark, Op)>,
}

pub struct Pad {
    tool: Tool,
    /// The shape its button draws.
    form: Form,
    colour: usize,
    /// The highlighter has a colour of its own.
    light: usize,
    width: usize,
    dash: Dash,
    fill: Fill,
    /// There is a picture to hide parts of: the live screen has none.
    pictured: bool,
    /// A medium line, and a design pixel, in the sheet's own pixels.
    line: f32,
    scale: f32,
    chosen: Vec<usize>,
    /// The handle under the pointer, and whether a mark to take hold of is.
    hot: Option<Handle>,
    over: bool,
    held: Option<Held>,
    typing: Option<Typing>,
    drawn: RefCell<Drawn>,
}

/// Some buttons that belong together.
pub struct Group<M> {
    pub name: &'static str,
    /// How wide one of them is: a bar counts how much room they take.
    pub each: f32,
    pub items: Vec<El<M>>,
}

impl Pad {
    pub fn new(tool: Tool, pictured: bool, line: f32, scale: f32) -> Self {
        Self {
            tool,
            form: Form::Box,
            colour: 0,
            light: YELLOW,
            width: MEDIUM,
            dash: Dash::Solid,
            fill: Fill::None,
            pictured,
            line,
            scale,
            chosen: Vec::new(),
            hot: None,
            over: false,
            held: None,
            typing: None,
            drawn: RefCell::default(),
        }
    }
    /// How large a medium line and a design pixel are in the sheet's pixels.
    pub fn fit(&mut self, line: f32, scale: f32) {
        (self.line, self.scale) = (line, scale);
    }
    pub fn tool(&self) -> Tool {
        self.tool
    }
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }
    pub fn is_typing(&self) -> bool {
        self.typing.is_some()
    }
    pub fn has_chosen(&self) -> bool {
        !self.chosen.is_empty()
    }
    /// The last mark, as if it had just been drawn: for a picture of the drawing.
    pub fn choose_last(&mut self, marks: &[Mark]) {
        self.chosen = marks.len().checked_sub(1).into_iter().collect();
    }
    /// Lets go of everything: the marks are others now.
    pub fn let_go(&mut self) {
        self.chosen.clear();
        (self.hot, self.over, self.held, self.typing) = (None, false, None, None);
    }

    /// A line's width, or the size of words.
    fn thick(&self, words: bool) -> f32 {
        let (_, line, size) = WIDTHS[self.width];
        self.line * if words { size } else { line }
    }
    fn ink(&self) -> usize {
        if self.tool == Tool::Highlight { self.light } else { self.colour }
    }
    fn mark(&self, shape: Shape) -> Mark {
        let words = matches!(shape, Shape::Text(..) | Shape::Step(..));
        let mut mark = Mark::new(shape, COLOURS[self.ink()].1, self.thick(words));
        if let Shape::Form(form, ..) = mark.shape {
            mark.dash = if form.is_shape() { self.dash } else { Dash::Solid };
            mark.fill = if form.closed() { self.fill } else { Fill::None };
            // Dark hides as well as any, and doesn't look like something drawn.
            if form == Form::Cover && self.colour == 0 {
                mark.colour = marks::BLACK;
            }
        } else if matches!(mark.shape, Shape::Pen(..)) {
            mark.dash = self.dash;
        }
        mark
    }

    /// Changes the marks in one step, if it changes anything.
    fn change(&mut self, on: &mut dyn Sheet, how: impl FnOnce(&mut Self, &mut Vec<Mark>)) {
        let before = on.marks().clone();
        how(self, on.marks());
        if *on.marks() != before {
            on.keep(before);
        }
    }
    /// Changes the chosen marks, or the words being typed.
    fn restyle(&mut self, on: &mut dyn Sheet, how: impl Fn(&mut Mark)) {
        if let Some(typing) = &mut self.typing {
            how(&mut typing.mark);
        } else if !self.chosen.is_empty() {
            self.change(on, |pad, marks| {
                for index in &pad.chosen {
                    if let Some(mark) = marks.get_mut(*index) {
                        how(mark);
                    }
                }
            });
        }
    }

    pub fn take(&mut self, on: &mut dyn Sheet, tool: Tool) {
        self.finish_text(on);
        self.tool = tool;
        if let Tool::Form(form) = tool
            && form.is_shape()
            && form != Form::Arrow
        {
            self.form = form;
        }
        if tool != Tool::Select {
            self.chosen.clear();
            self.hot = None;
        }
    }
    pub fn colour(&mut self, on: &mut dyn Sheet, index: usize) {
        if self.tool == Tool::Highlight { self.light = index } else { self.colour = index }
        self.restyle(on, |mark| mark.colour = COLOURS[index].1);
    }
    pub fn thickness(&mut self, on: &mut dyn Sheet, index: usize) {
        self.width = index;
        let (line, words) = (self.thick(false), self.thick(true));
        self.restyle(on, |mark| {
            mark.width = if matches!(mark.shape, Shape::Text(..) | Shape::Step(..)) { words } else { line };
        });
    }
    /// The wheel makes lines thinner or thicker.
    pub fn wheel(&mut self, on: &mut dyn Sheet, delta: f32) -> bool {
        let next = if delta > 0.0 { (self.width + 1).min(WIDTHS.len() - 1) } else { self.width.saturating_sub(1) };
        let changes = next != self.width;
        if changes {
            self.thickness(on, next);
        }
        changes
    }
    fn dash(&mut self, on: &mut dyn Sheet, dash: Dash) {
        self.dash = dash;
        self.restyle(on, |mark| mark.dash = dash);
    }
    fn fill(&mut self, on: &mut dyn Sheet, fill: Fill) {
        self.fill = fill;
        self.restyle(on, |mark| {
            if mark.form().is_some_and(Form::closed) {
                mark.fill = fill;
            }
        });
    }
    /// The chosen shapes become this one. With none chosen it is what is drawn next.
    fn shape(&mut self, on: &mut dyn Sheet, form: Form) {
        if self.chosen.is_empty() {
            self.take(on, Tool::Form(form));
        } else {
            self.restyle(on, |mark| mark.become_form(form));
            self.hot = None;
        }
    }
    pub fn remove(&mut self, on: &mut dyn Sheet) -> bool {
        let chosen = std::mem::take(&mut self.chosen);
        self.hot = None;
        self.change(on, |_, marks| {
            let mut index = 0..;
            marks.retain(|_| index.next().is_some_and(|i| !chosen.contains(&i)));
        });
        !chosen.is_empty()
    }
    /// A second one of each chosen mark, a little to the side.
    fn double(&mut self, on: &mut dyn Sheet) {
        let by = 14.0 * self.scale;
        self.change(on, |pad, marks| {
            pad.chosen.sort_unstable();
            let mut more: Vec<Mark> = pad.chosen.iter().filter_map(|i| marks.get(*i).cloned()).collect();
            more.iter_mut().for_each(|mark| mark.shape.shift(by, by));
            pad.chosen = (marks.len()..marks.len() + more.len()).collect();
            marks.extend(more);
        });
    }
    /// The chosen marks before all others, or behind them.
    fn order(&mut self, on: &mut dyn Sheet, front: bool) {
        self.change(on, |pad, marks| {
            let mut index = 0..;
            let (theirs, others): (Vec<_>, Vec<_>) =
                marks.drain(..).partition(|_| index.next().is_some_and(|i| pad.chosen.contains(&i)));
            let first = if front { others.len() } else { 0 };
            pad.chosen = (first..first + theirs.len()).collect();
            marks.extend(if front { others.into_iter().chain(theirs) } else { theirs.into_iter().chain(others) });
        });
    }

    /// Words become a mark once there are some.
    pub fn finish_text(&mut self, on: &mut dyn Sheet) {
        let Some(Typing { mut mark, text, before }) = self.typing.take() else { return };
        if let Shape::Text(_, words) = &mut mark.shape {
            *words = text.trim().into();
        }
        let was = before.clone().unwrap_or_else(|| on.marks().clone());
        if !mark.is_speck(0.0) {
            on.marks().push(mark);
        }
        // Words that were opened and left as they were are where they were, too.
        if let Some(before) = before
            && before.len() == on.marks().len()
            && on.marks().iter().all(|mark| before.contains(mark))
        {
            *on.marks() = before;
        } else if *on.marks() != was {
            on.keep(was);
        }
    }
    /// Types into the words at `index`, or new ones at `at`.
    fn type_at(&mut self, on: &mut dyn Sheet, index: Option<usize>, at: Point, tx: &mut Tx) {
        self.chosen.clear();
        self.hot = None;
        let words = index.filter(|i| matches!(on.marks()[*i].shape, Shape::Text(..)));
        self.typing = Some(match words {
            Some(index) => {
                let before = on.marks().clone();
                let mark = on.marks().remove(index);
                let text = if let Shape::Text(_, text) = &mark.shape { text.to_string() } else { String::new() };
                Typing { mark, text, before: Some(before) }
            }
            None => {
                let mut mark = self.mark(Shape::Text(at, "".into()));
                mark.shape.shift(0.0, -mark.text_size() * 0.75);
                Typing { mark, text: String::new(), before: None }
            }
        });
        tx.focus(FIELD);
    }

    /// The pointer on the sheet: `at` is in its own pixels. Says whether anything looks different.
    pub fn pointer(&mut self, on: &mut dyn Sheet, e: &PointerEvent, at: Point, tx: &mut Tx) -> bool {
        match e.phase {
            PointerPhase::Hover => {
                if self.held.is_some() {
                    return false;
                }
                let hot = self.handle(on.marks(), at).map(|(_, handle)| handle);
                let over = self.tool == Tool::Select && topmost(on.marks(), at, NEAR * self.scale).is_some();
                let changed = (hot, over) != (self.hot, self.over);
                (self.hot, self.over) = (hot, over);
                return changed;
            }
            PointerPhase::Down if self.held.is_some() => return false,
            PointerPhase::Down if e.button == Button::Right => {
                if self.typing.is_some() {
                    self.finish_text(on);
                } else {
                    self.change(on, |pad, marks| pad.erase(marks, at));
                }
            }
            PointerPhase::Down if e.button == Button::Left => self.press(on, e, at, tx),
            PointerPhase::Down => return false,
            PointerPhase::Move if self.held.is_some() => self.drag(on.marks(), at, e.mods.shift),
            PointerPhase::Up if self.held.is_some() => {
                // The last stretch may come with the release itself.
                self.drag(on.marks(), at, e.mods.shift);
                self.release(on);
            }
            PointerPhase::Cancel if self.held.is_some() => self.release(on),
            _ => return false,
        }
        true
    }

    /// A press at `at` would take hold of the chosen mark's handle.
    pub fn on_handle(&self, marks: &[Mark], at: Point) -> bool {
        self.handle(marks, at).is_some()
    }
    /// The one chosen mark's handle at `at`.
    fn handle(&self, marks: &[Mark], at: Point) -> Option<(usize, Handle)> {
        let [index] = self.chosen[..] else { return None };
        Some((index, marks.get(index)?.handle(at, REACH * self.scale)?))
    }

    fn erase(&mut self, marks: &mut Vec<Mark>, at: Point) {
        if let Some(index) = topmost(marks, at, NEAR * self.scale) {
            marks.remove(index);
            self.chosen.clear();
            self.hot = None;
        }
    }

    fn press(&mut self, on: &mut dyn Sheet, e: &PointerEvent, at: Point, tx: &mut Tx) {
        let typed = self.typing.is_some();
        self.finish_text(on);
        let before = on.marks().clone();
        if let Some((index, handle)) = self.handle(&before, at) {
            self.held = Some(Held::Resizing(before, index, handle));
            return;
        }
        let hit = topmost(&before, at, NEAR * self.scale);
        // Ctrl moves things without putting the tool away.
        let shape = match if e.mods.ctrl { Tool::Select } else { self.tool } {
            Tool::Select => {
                match hit {
                    Some(index) if e.clicks >= 2 && matches!(before[index].shape, Shape::Text(..)) => {
                        return self.type_at(on, Some(index), at, tx);
                    }
                    Some(index) if e.mods.shift => match self.chosen.iter().position(|i| *i == index) {
                        Some(place) => _ = self.chosen.remove(place),
                        None => self.chosen.push(index),
                    },
                    Some(index) => {
                        if !self.chosen.contains(&index) {
                            self.chosen = vec![index];
                        }
                        self.held = Some(Held::Moving(before, at));
                    }
                    None => {
                        let chosen = std::mem::take(&mut self.chosen);
                        self.held = Some(Held::Choosing(at, at, if e.mods.shift { chosen } else { vec![] }));
                    }
                }
                return;
            }
            Tool::Eraser => {
                self.erase(on.marks(), at);
                self.held = Some(Held::Erasing(before));
                return;
            }
            // A press beside the words being typed ends them, rather than starting others.
            Tool::Text => {
                if !typed {
                    self.type_at(on, hit, at, tx);
                }
                return;
            }
            Tool::Pen => Shape::Pen(vec![at]),
            Tool::Highlight => Shape::Highlight(vec![at]),
            Tool::Step => Shape::Step(at, marks::next_step(&before)),
            Tool::Form(form) => Shape::Form(form, at, at),
        };
        self.chosen.clear();
        self.hot = None;
        on.marks().push(self.mark(shape));
        self.held = Some(Held::Drawing(before));
    }

    fn drag(&mut self, marks: &mut Vec<Mark>, at: Point, even: bool) {
        match &mut self.held {
            Some(Held::Drawing(_)) => {
                if let Some(mark) = marks.last_mut() {
                    mark.shape.extend(at, even);
                }
            }
            Some(Held::Moving(before, from)) => {
                let (mut dx, mut dy) = (at.x - from.x, at.y - from.y);
                // Shift keeps it on its row or its column.
                if even {
                    if dx.abs() > dy.abs() { dy = 0.0 } else { dx = 0.0 }
                }
                for index in self.chosen.iter().filter(|i| **i < before.len()) {
                    marks[*index] = before[*index].clone();
                    marks[*index].shape.shift(dx, dy);
                }
            }
            Some(Held::Resizing(before, index, handle)) => marks[*index] = before[*index].resized(*handle, at, even),
            Some(Held::Erasing(_)) => self.erase(marks, at),
            Some(Held::Choosing(from, to, had)) => {
                *to = at;
                let area = marks::between(*from, at);
                let inside = marks.iter().enumerate().filter(|(i, mark)| had.contains(i) || mark.within(area));
                self.chosen = inside.map(|(i, _)| i).collect();
            }
            None => {}
        }
    }

    fn release(&mut self, on: &mut dyn Sheet) {
        let before = match self.held.take() {
            Some(Held::Drawing(before)) => {
                let marks = on.marks();
                if marks.pop_if(|mark| mark.is_speck(SLIP * self.scale)).is_none()
                    && let Some(mark) = marks.last_mut()
                {
                    mark.shape.settle(0.6 * self.scale);
                    // A shape can be put right at once.
                    if matches!(mark.shape, Shape::Form(..)) {
                        self.chosen = vec![marks.len() - 1];
                    }
                }
                before
            }
            Some(Held::Moving(before, _) | Held::Resizing(before, ..) | Held::Erasing(before)) => before,
            Some(Held::Choosing(..)) | None => return,
        };
        if *on.marks() != before {
            on.keep(before);
        }
    }

    /// A key while drawing. Undo, and what Escape leaves, are the view's own.
    pub fn key(&mut self, on: &mut dyn Sheet, key: KeyCode, mods: Modifiers) -> bool {
        if self.typing.is_some() {
            // What was typed stays: Undo is there for whoever didn't want it.
            if key == KeyCode::ESCAPE {
                self.finish_text(on);
            }
            return key == KeyCode::ESCAPE;
        }
        // Something is in the hand.
        if self.held.is_some() {
            return true;
        }
        let far = if mods.shift { 10.0 } else { 1.0 } * self.scale;
        let by = match key {
            KeyCode::LEFT => Some((-far, 0.0)),
            KeyCode::RIGHT => Some((far, 0.0)),
            KeyCode::UP => Some((0.0, -far)),
            KeyCode::DOWN => Some((0.0, far)),
            _ => None,
        };
        match key {
            KeyCode::ESCAPE if self.has_chosen() => {
                self.chosen.clear();
                self.hot = None;
            }
            KeyCode::DELETE | KeyCode::BACKSPACE => return self.remove(on),
            _ if let Some((dx, dy)) = by.filter(|_| self.has_chosen()) => {
                self.restyle(on, |mark| mark.shape.shift(dx, dy));
            }
            _ if mods.ctrl && key == KeyCode::of('D') && self.has_chosen() => self.double(on),
            _ if mods.ctrl && key == KeyCode::of('A') => {
                self.take(on, Tool::Select);
                self.chosen = (0..on.marks().len()).collect();
            }
            _ if mods.ctrl || mods.alt => return false,
            _ if key == KeyCode::of('F') => {
                let next = [Fill::Soft, Fill::Solid, Fill::None][self.look(on.marks()).fill as usize];
                self.fill(on, next);
            }
            KeyCode(digit @ 0x31..=0x39) if usize::from(digit - 0x31) < COLOURS.len() => {
                self.colour(on, usize::from(digit - 0x31));
            }
            _ => match KEYS.into_iter().find(|(letter, _)| key == KeyCode::of(*letter)) {
                Some((_, tool)) if self.has(tool) => self.take(on, tool),
                _ => return false,
            },
        }
        true
    }

    fn has(&self, tool: Tool) -> bool {
        self.pictured || !matches!(tool, Tool::Form(Form::Blur | Form::Cover))
    }

    pub fn cursor(&self) -> Cursor {
        match (&self.held, self.hot, self.tool) {
            (Some(Held::Resizing(_, _, handle)), ..) => handle.cursor(),
            (None, Some(handle), _) => handle.cursor(),
            (Some(Held::Moving(..)), ..) => Cursor::Move,
            (None, None, Tool::Select) if self.over => Cursor::Move,
            (_, _, Tool::Select) => Cursor::Arrow,
            (_, _, Tool::Text) => Cursor::Text,
            _ => Cursor::Crosshair,
        }
    }

    /// The marks, as far as they changed since the last time.
    pub fn draw(&self, marks: &[Mark], paper: &Paper) -> Vec<Op> {
        let mut drawn = self.drawn.borrow_mut();
        let on = ((paper.origin.x, paper.origin.y), paper.full, paper.k, paper.picture.cloned());
        let same = drawn.on.as_ref().is_some_and(|was| {
            (was.0, was.1, was.2) == (on.0, on.1, on.2)
                && was.3.as_ref().map(Arc::as_ptr) == on.3.as_ref().map(Arc::as_ptr)
        });
        let mut old = std::mem::take(&mut drawn.marks);
        if !same {
            old.clear();
            drawn.on = Some(on);
        }
        let drawing = matches!(self.held, Some(Held::Drawing(_)));
        let mut ops = Vec::new();
        for (index, mark) in ordered(marks) {
            // What is being drawn stays in pieces: only its last ones are new.
            if drawing && index + 1 == marks.len() {
                mark.draw(&mut ops, paper);
                continue;
            }
            let known = old.iter().position(|(known, _)| known == mark).and_then(|at| old.remove(at));
            let kept = known.unwrap_or_else(|| {
                let mut pieces = Vec::new();
                mark.draw(&mut pieces, paper);
                let all = pieces.iter().map(Op::bounds).reduce(Rect::union);
                let rect = all.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0)).inflate(1.0);
                (mark.clone(), Op::Clipped { rect, ops: pieces.into() })
            });
            ops.push(kept.1.clone());
            drawn.marks.push_back(kept);
        }
        ops
    }

    /// What says which marks are chosen. `ui` is the screen's scale.
    pub fn draw_chosen(&self, marks: &[Mark], paper: &Paper, ui: f32) -> Vec<Op> {
        let mut ops = Vec::new();
        if matches!(self.held, Some(Held::Moving(..))) {
            return ops;
        }
        let hot = if let Some(Held::Resizing(_, _, handle)) = self.held { Some(handle) } else { self.hot };
        for mark in self.chosen.iter().filter_map(|i| marks.get(*i)) {
            mark.draw_chosen(&mut ops, paper, ui, self.chosen.len() == 1, hot);
        }
        if let Some(Held::Choosing(a, b, _)) = self.held {
            ops.extend(marks::draw_choosing(a, b, paper, ui));
        }
        ops
    }
}

// ---- What it looks like -------------------------------------------------------------------

/// The key of the field words are typed in.
const FIELD: &str = "typing";

/// How the next mark will be, or how the chosen ones are.
struct Look {
    colour: Option<usize>,
    width: Option<usize>,
    dash: Dash,
    fill: Fill,
    form: Option<Form>,
    /// Which of these it has at all.
    inked: bool,
    lined: bool,
    dashed: bool,
    closed: bool,
}

impl Pad {
    fn look(&self, marks: &[Mark]) -> Look {
        let chosen: Vec<&Mark> = self.chosen.iter().filter_map(|i| marks.get(*i)).collect();
        let typing = self.typing.as_ref().map(|typing| &typing.mark);
        let Some(first) = typing.or(chosen.first().copied()) else {
            let form = if let Tool::Form(form) = self.tool { Some(form) } else { None };
            return Look {
                colour: Some(self.ink()),
                width: Some(self.width),
                dash: self.dash,
                fill: self.fill,
                form: form.filter(|form| form.is_shape()),
                inked: form != Some(Form::Blur),
                lined: !matches!(form, Some(Form::Blur | Form::Cover)),
                dashed: self.tool == Tool::Pen || form.is_some_and(Form::is_shape),
                closed: form.is_some_and(Form::closed),
            };
        };
        let any = |is: fn(&Mark) -> bool| typing.into_iter().chain(chosen.iter().copied()).any(is);
        let words = matches!(first.shape, Shape::Text(..) | Shape::Step(..));
        let size = |i: &usize| (self.line * if words { WIDTHS[*i].2 } else { WIDTHS[*i].1 } - first.width).abs();
        Look {
            colour: COLOURS.iter().position(|(_, colour)| *colour == first.colour),
            width: (0..WIDTHS.len()).min_by(|a, b| size(a).total_cmp(&size(b))),
            dash: first.dash,
            fill: first.fill,
            form: first.form(),
            inked: any(|mark| !matches!(mark.shape, Shape::Form(Form::Blur, ..))),
            lined: any(|mark| !matches!(mark.shape, Shape::Form(Form::Blur | Form::Cover, ..))),
            dashed: any(|mark| matches!(mark.shape, Shape::Pen(..)) || mark.form().is_some()),
            closed: any(|mark| mark.form().is_some_and(Form::closed)),
        }
    }

    /// The tools. Those for hiding parts of a picture are there where there is one.
    pub fn tools<M: 'static>(&self, with: With<M>) -> Vec<El<M>> {
        let all = [
            (Tool::Pen, Icon::Edit, "Pen (P)"),
            (Tool::Highlight, icons::HIGHLIGHTER, "Highlighter (H)"),
            (Tool::Form(Form::Arrow), icons::ARROW, "Arrow (A)"),
            (Tool::Form(self.form), glyph(self.form), "Shapes (B, O, D, L)"),
            (Tool::Text, icons::TEXT, "Text (T)"),
            (Tool::Step, icons::STEP, "Numbered step (N)"),
            (Tool::Form(Form::Blur), icons::BLUR, "Blur (U). A solid cover hides for good"),
            (Tool::Form(Form::Cover), icons::COVER, "Solid cover (C): nothing under it stays"),
            (Tool::Eraser, icons::ERASER, "Eraser (E), or the right button"),
            (Tool::Select, icons::SELECT, "Choose and move (V), or hold Ctrl"),
        ];
        let there = all.into_iter().filter(|(tool, ..)| self.has(*tool));
        let button = |(tool, icon, hint): (Tool, Icon, &'static str)| {
            button(hint, hint, tool == self.tool, el::icon(icon).size(16.0))
                .on_press(move |m| with(m, &mut |pad, on| pad.take(on, tool)))
        };
        there.map(button).collect()
    }

    /// What can be chosen about the tool in the hand, or about the chosen marks.
    pub fn options<M: 'static>(&self, marks: &[Mark], with: With<M>) -> Vec<Group<M>> {
        let look = self.look(marks);
        let mut groups = Vec::new();
        if look.inked {
            groups.push(Group { name: "Color", each: COLOUR, items: self.colours(look.colour, with) });
        }
        if look.lined {
            let words = matches!(self.tool, Tool::Text | Tool::Step) && self.chosen.is_empty();
            let items = WIDTHS.iter().enumerate().map(|(i, (name, line, _))| {
                let high = (1.6 + line * 1.9).round();
                let sample = el().w(16.0).h(high).radius(high / 2.0).fill(token::LABEL);
                button(name, format!("{name} (wheel)"), look.width == Some(i), sample)
                    .on_press(move |m| with(m, &mut |pad, on| pad.thickness(on, i)))
            });
            groups.push(Group { name: if words { "Size" } else { "Thickness" }, each: TOOL, items: items.collect() });
        }
        if let Some(form) = look.form {
            let names = ["Box (B)", "Ellipse (O)", "Diamond (D)", "Line (L)", "Arrow (A)"];
            let items = Form::SHAPES.into_iter().zip(names).map(|(shape, name)| {
                button(name, name, shape == form, el::icon(glyph(shape)).size(16.0))
                    .on_press(move |m| with(m, &mut |pad, on| pad.shape(on, shape)))
            });
            groups.push(Group { name: "Shape", each: TOOL, items: items.collect() });
        }
        if look.dashed {
            let kinds = [
                (Dash::Solid, icons::SOLID, "Solid line"),
                (Dash::Dashed, icons::DASHED, "Dashed line"),
                (Dash::Dotted, icons::DOTTED, "Dotted line"),
            ];
            let items = kinds.into_iter().map(|(dash, icon, name)| {
                button(name, name, look.dash == dash, el::icon(icon).size(16.0))
                    .on_press(move |m| with(m, &mut |pad, on| pad.dash(on, dash)))
            });
            groups.push(Group { name: "Line", each: TOOL, items: items.collect() });
        }
        if look.closed {
            let soft = Paint::Theme(|t| t.color.label.with_alpha(t.color.label.a * 0.3));
            let kinds: [(Fill, &str, Paint); 3] = [
                (Fill::None, "Not filled (F)", Rgba::TRANSPARENT.into()),
                (Fill::Soft, "Filled lightly (F)", soft),
                (Fill::Solid, "Filled (F)", token::LABEL),
            ];
            let items = kinds.into_iter().map(|(fill, name, ink)| {
                let sample = el().size(14.0).radius(3.5).border(1.5, token::LABEL).fill(ink);
                button(name, name, look.fill == fill, sample)
                    .on_press(move |m| with(m, &mut |pad, on| pad.fill(on, fill)))
            });
            groups.push(Group { name: "Fill", each: TOOL, items: items.collect() });
        }
        if self.has_chosen() {
            type Act = fn(&mut Pad, &mut dyn Sheet);
            let acts: [(&str, Icon, Act); 4] = [
                ("One more (Ctrl+D)", Icon::Copy, |pad, on| pad.double(on)),
                ("To the front", icons::TO_FRONT, |pad, on| pad.order(on, true)),
                ("To the back", icons::TO_BACK, |pad, on| pad.order(on, false)),
                ("Delete", Icon::Delete, |pad, on| _ = pad.remove(on)),
            ];
            let items = acts.into_iter().map(|(name, icon, act)| {
                button(name, name, false, el::icon(icon).size(16.0)).on_press(move |m| with(m, &mut |pad, on| act(pad, on)))
            });
            groups.push(Group { name: "Selected", each: TOOL, items: items.collect() });
        }
        groups
    }

    /// The [options](Self::options) under each other, each under its name: for a panel.
    pub fn panel<M: 'static>(&self, marks: &[Mark], with: With<M>) -> El<M> {
        col().gap(12.0).children(self.options(marks, with).into_iter().map(|group| {
            let name = text(group.name).font(TextRole::Footnote).color(token::SECONDARY);
            col().key(group.name).gap(5.0).child(name).child(row().w_full().gap(2.0).flow_wrap().children(group.items))
        }))
    }

    fn colours<M: 'static>(&self, chosen: Option<usize>, with: With<M>) -> Vec<El<M>> {
        let colour = |(i, (name, colour)): (usize, &(&'static str, Rgba))| {
            let on = chosen == Some(i);
            el().key(*name)
                .size(COLOUR)
                .radius(COLOUR / 2.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .role(Role::RadioButton)
                .label(*name)
                .tooltip(format!("{name} ({})", i + 1))
                .checked(on)
                .border(2.0, if on { token::ACCENT } else { Rgba::TRANSPARENT.into() })
                .on_press(move |m| with(m, &mut |pad, on| pad.colour(on, i)))
                .child(el().size(15.0).radius(7.5).fill(*colour).border(1.0, token::SEPARATOR))
        };
        COLOURS.iter().enumerate().map(colour).collect()
    }

    /// The colour and the thickness in the hand, as a dot: for a button that shows the rest.
    pub fn sample<M>(&self, marks: &[Mark]) -> El<M> {
        let look = self.look(marks);
        let size = 8.0 + look.width.unwrap_or(MEDIUM) as f32 * 2.0;
        let colour = COLOURS[look.colour.unwrap_or(self.ink())].1;
        el().size(size).radius(size / 2.0).fill(colour).border(1.0, token::SEPARATOR)
    }

    /// The field for the words being typed, on what they will lie on. `origin` is where the sheet's
    /// corner is in the view, and `k` how large its pixels are there, in design pixels.
    pub fn field<M: 'static>(&self, with: With<M>, origin: (f32, f32), k: f32) -> Vec<El<M>> {
        let Some(Typing { mark, text, .. }) = &self.typing else { return vec![] };
        let Shape::Text(at, _) = mark.shape else { return vec![] };
        let size = (mark.text_size() * k).max(9.0);
        // As wide as what is typed, with room for the next letter.
        let shown = Mark { shape: Shape::Text(at, format!("{text}mm").into()), ..mark.clone() };
        let wide = (shown.bounds().width() * k).max(size * 4.0);
        let (x, y) = (origin.0 + at.x * k, origin.1 + at.y * k);
        let lines = text.matches('\n').count() as f32 + 1.0;
        let high = size * (1.5 + marks::LEADING * (lines - 1.0));
        let plate = el().absolute(x - size * 0.28, y).w(wide).h(high).radius(size * 0.25).fill(marks::plate(mark.colour));
        // Enter begins another line, as in other whiteboards. Escape, Ctrl+Enter or a press beside it ends.
        let field = text_area(FIELD)
            .value(text.as_str())
            .label("Text")
            .placeholder("Text")
            .weight(600)
            .text_size(size)
            .focus_ring(false)
            .color(mark.colour)
            .leading(marks::LEADING)
            .pad(0.0)
            .absolute(x, y + size * (1.5 - marks::LEADING) / 2.0)
            .w(wide)
            // With room for the next line, so that beginning it scrolls nothing away.
            .h(size * marks::LEADING * (lines + 1.0))
            .on_input(move |m, typed| {
                with(m, &mut |pad, _| {
                    if let Some(typing) = &mut pad.typing {
                        typing.text = typed.into();
                    }
                });
            })
            .on_submit(move |m, _| with(m, &mut |pad, on| pad.finish_text(on)));
        vec![plate, field]
    }
}

/// Some marks in `area`, for a picture of the drawing.
pub fn samples(area: Rect, scale: f32) -> Vec<Mark> {
    let p = |x: f32, y: f32| Point::new(area.left + area.width() * x, area.top + area.height() * y);
    let wave = |i: u8| p(0.1 + f32::from(i) * 0.02, 0.84 + (f32::from(i) * 0.7).sin() * 0.05);
    let mark = |shape, colour: usize, width: usize| Mark::new(shape, COLOURS[colour].1, 3.0 * scale * WIDTHS[width].1);
    let mut marks = vec![
        mark(Shape::Highlight(vec![p(0.08, 0.2), p(0.5, 0.2)]), 2, MEDIUM),
        mark(Shape::Form(Form::Box, p(0.1, 0.34), p(0.36, 0.66)), 4, MEDIUM),
        mark(Shape::Form(Form::Arrow, p(0.4, 0.5), p(0.6, 0.5)), 0, 3),
        mark(Shape::Form(Form::Ellipse, p(0.42, 0.62), p(0.58, 0.92)), 6, 1),
        mark(Shape::Pen((0..14).map(wave).collect()), 3, 3),
        mark(Shape::Text(p(0.64, 0.12), "Like this".into()), 0, 1),
        mark(Shape::Step(p(0.1, 0.34), 1), 4, 1),
        mark(Shape::Form(Form::Diamond, p(0.64, 0.3), p(0.9, 0.72)), 3, MEDIUM),
    ];
    (marks[1].fill, marks[3].dash, marks[7].fill) = (Fill::Soft, Dash::Dashed, Fill::Solid);
    marks
}

fn glyph(form: Form) -> Icon {
    match form {
        Form::Box => icons::SQUARE,
        Form::Ellipse => icons::ELLIPSE,
        Form::Diamond => icons::DIAMOND,
        Form::Line => icons::LINE,
        Form::Arrow => icons::ARROW,
        Form::Cover => icons::COVER,
        Form::Blur => icons::BLUR,
    }
}

/// One small button of a bar of tools.
pub fn button<M>(key: &'static str, hint: impl Into<Arc<str>>, on: bool, inside: El<M>) -> El<M> {
    let hint = hint.into();
    let button = row()
        .key(key)
        .size(TOOL)
        .radius(8.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .role(Role::Button)
        .label(hint.clone())
        .tooltip(hint)
        .color(token::LABEL)
        .cascade_ink();
    parts::chosen(button, on).child(inside)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }
    fn event(phase: PointerPhase, at: Point, mods: Modifiers, clicks: u8) -> PointerEvent {
        PointerEvent {
            phase,
            button: Button::Left,
            at,
            local: at,
            delta: Point::new(0.0, 0.0),
            origin: at,
            size: (1000.0, 800.0),
            mods,
            clicks,
        }
    }
    /// A pad with its page, and a hand.
    struct Desk(Pad, Page);
    impl Desk {
        fn new(tool: Tool) -> Self {
            Self(Pad::new(tool, true, 3.0, 1.0), Page::default())
        }
        fn drag_with(&mut self, mods: Modifiers, path: &[(f32, f32)]) {
            let mut tx = Tx::default();
            let last = path.len() - 1;
            for (i, (x, y)) in path.iter().enumerate() {
                let phase = if i == 0 { PointerPhase::Down } else { PointerPhase::Move };
                self.0.pointer(&mut self.1, &event(phase, at(*x, *y), mods, 1), at(*x, *y), &mut tx);
                if i == last {
                    self.0.pointer(&mut self.1, &event(PointerPhase::Up, at(*x, *y), mods, 1), at(*x, *y), &mut tx);
                }
            }
        }
        fn drag(&mut self, path: &[(f32, f32)]) {
            self.drag_with(Modifiers::default(), path);
        }
        fn key(&mut self, key: KeyCode) -> bool {
            self.0.key(&mut self.1, key, Modifiers::default())
        }
        fn right(&mut self, x: f32, y: f32) {
            let mut e = event(PointerPhase::Down, at(x, y), Modifiers::default(), 1);
            e.button = Button::Right;
            self.0.pointer(&mut self.1, &e, at(x, y), &mut Tx::default());
        }
    }

    #[test]
    fn a_click_draws_nothing_and_a_drag_is_one_step() {
        let mut desk = Desk::new(Tool::Form(Form::Box));
        desk.drag(&[(20.0, 20.0)]);
        assert!(desk.1.marks.is_empty() && !desk.1.can_undo(true));
        desk.drag(&[(20.0, 20.0), (60.0, 50.0), (220.0, 120.0)]);
        assert_eq!((desk.1.marks.len(), desk.0.chosen.clone()), (1, vec![0]));
        // Its corner can be taken at once, with the tool still in the hand.
        desk.drag(&[(220.0, 120.0), (320.0, 220.0)]);
        assert_eq!(desk.1.marks[0].frame(), Rect::new(20.0, 20.0, 300.0, 200.0));
        assert!(desk.1.undo(true));
        assert_eq!(desk.1.marks[0].frame(), Rect::new(20.0, 20.0, 200.0, 100.0));
        assert!(desk.1.undo(true) && desk.1.marks.is_empty() && !desk.1.undo(true));
        assert!(desk.1.undo(false) && desk.1.marks.len() == 1);
    }

    #[test]
    fn the_right_button_takes_away_one_mark_and_leaves_the_cover_under_it() {
        let mut desk = Desk::new(Tool::Form(Form::Cover));
        desk.drag(&[(0.0, 0.0), (300.0, 300.0)]);
        assert!(desk.key(KeyCode::of('P')));
        desk.drag(&[(50.0, 50.0), (150.0, 60.0), (250.0, 50.0)]);
        desk.right(150.0, 59.0);
        assert_eq!(desk.1.marks.len(), 1);
        assert!(matches!(desk.1.marks[0].shape, Shape::Form(Form::Cover, ..)));
    }

    #[test]
    fn chosen_marks_move_change_and_go_together() {
        let mut desk = Desk::new(Tool::Form(Form::Box));
        desk.drag(&[(10.0, 10.0), (60.0, 60.0)]);
        desk.drag(&[(110.0, 10.0), (160.0, 60.0)]);
        assert!(desk.key(KeyCode::of('V')));
        // A box round both, then one of them taken by its edge.
        desk.drag(&[(0.0, 0.0), (400.0, 400.0)]);
        assert_eq!(desk.0.chosen, [0, 1]);
        desk.drag(&[(10.0, 35.0), (30.0, 45.0)]);
        assert_eq!(desk.1.marks[1].frame(), Rect::new(130.0, 20.0, 50.0, 50.0));
        assert!(desk.key(KeyCode::of('5')) && desk.key(KeyCode::of('F')));
        assert!(desk.1.marks.iter().all(|mark| mark.colour == COLOURS[4].1 && mark.fill == Fill::Soft));
        let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
        assert!(desk.0.key(&mut desk.1, KeyCode::of('D'), ctrl));
        assert_eq!((desk.1.marks.len(), desk.0.chosen.clone()), (4, vec![2, 3]));
        assert!(desk.key(KeyCode::DELETE) && desk.1.marks.len() == 2);
        assert!(!desk.key(KeyCode::DELETE), "nothing is chosen any more");
        // Ctrl takes hold of something without putting the tool away.
        assert!(desk.key(KeyCode::of('P')));
        desk.drag_with(ctrl, &[(30.0, 45.0), (30.0, 145.0)]);
        assert_eq!((desk.1.marks.len(), desk.1.marks[0].frame().top), (2, 120.0));
    }

    #[test]
    fn words_become_a_mark_and_can_be_opened_again() {
        let mut desk = Desk::new(Tool::Text);
        desk.drag(&[(50.0, 50.0)]);
        assert!(desk.0.is_typing());
        desk.0.finish_text(&mut desk.1);
        assert!(desk.1.marks.is_empty() && !desk.1.can_undo(true), "nothing was typed");
        desk.drag(&[(50.0, 50.0)]);
        desk.0.typing.as_mut().unwrap().text = " Here ".into();
        assert!(!desk.key(KeyCode::of('P')), "letters are typed, not tools");
        // A press beside them ends them.
        desk.drag(&[(400.0, 400.0)]);
        assert!(!desk.0.is_typing());
        assert!(matches!(&desk.1.marks[0].shape, Shape::Text(_, text) if &**text == "Here"));
        // Opened and closed again without a change is no step.
        desk.drag(&[(60.0, 52.0)]);
        assert!(desk.0.is_typing() && desk.1.marks.is_empty());
        desk.0.finish_text(&mut desk.1);
        assert_eq!((desk.1.marks.len(), desk.1.back.len()), (1, 1));
        desk.drag(&[(60.0, 52.0)]);
        desk.0.typing.as_mut().unwrap().text = "There".into();
        assert!(desk.key(KeyCode::ESCAPE) && !desk.0.is_typing());
        assert!(matches!(&desk.1.marks[0].shape, Shape::Text(_, text) if &**text == "There"));
    }

    #[test]
    fn a_mark_that_did_not_change_is_not_drawn_again() {
        let mut desk = Desk::new(Tool::Highlight);
        desk.drag(&[(50.0, 50.0), (120.0, 90.0), (300.0, 40.0)]);
        desk.drag(&[(50.0, 250.0), (120.0, 290.0), (300.0, 240.0)]);
        let paper = Paper { picture: None, full: (1000.0, 800.0), origin: at(0.0, 0.0), k: 1.0 };
        let pieces = |ops: &[Op]| -> Vec<*const Op> {
            ops.iter().map(|op| if let Op::Clipped { ops, .. } = op { ops.as_ptr() } else { std::ptr::null() }).collect()
        };
        let first = desk.0.draw(&desk.1.marks, &paper);
        desk.1.marks[0].shape.shift(5.0, 0.0);
        let second = desk.0.draw(&desk.1.marks, &paper);
        assert_eq!(pieces(&first)[1], pieces(&second)[1]);
        assert_ne!(pieces(&first)[0], pieces(&second)[0]);
    }
}
