//! The editor: crop and turn, light, and drawing on a picture. It also marks up screenshots.
use crate::{
    app::{Message, Photos},
    edit::{self, Changes, Light},
    frame::{self, Behind, Frame, PAPERS, SHAPES},
};
use glaze_app::{
    Handle, Window,
    glaze_ui::{
        Cursor, Image, Op, Point, Rect, Rgba, Role, TextRole,
        el::{
            self, Align, El, Handled, Justify, KeyCode, PointerEvent, PointerPhase, Tx, col, el, grid, row, text, token,
        },
        icons::Icon,
    },
    icons,
    kit::{Button, ButtonKind, Dialog, Segmented, Slider},
    marks::{self, Form, Grip, Mark, Paper, Shape},
    pad::{self, Pad, Sheet, Tool},
    parts::{self, TITLE, TitleBar},
    picture,
};
use std::{cell::RefCell, path::PathBuf, sync::Arc};

const PANEL: f32 = 272.0;
const MARGIN: f32 = 32.0;
/// The least the four modes need for their names, and the row they have in the panel.
const MODES: f32 = 264.0;
const MODES_HIGH: f32 = 40.0;
/// How near a press must be to take hold of the crop frame.
const REACH: f32 = 14.0;
const RATIOS: [(&str, Option<f32>); 6] = [
    ("Free", None),
    ("Square", Some(1.0)),
    ("4 : 3", Some(4.0 / 3.0)),
    ("Display", None),
    ("16 : 9", Some(16.0 / 9.0)),
    ("9 : 16", Some(9.0 / 16.0)),
];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Crop,
    Light,
    Draw,
    Frame,
}

/// The picture's marks for the tools, with the undo they share with every other change.
struct Drawing<'a> {
    changes: &'a mut Changes,
    undo: &'a mut Vec<Changes>,
    redo: &'a mut Vec<Changes>,
    sliding: &'a mut Option<usize>,
}
impl Sheet for Drawing<'_> {
    fn marks(&mut self) -> &mut Vec<Mark> {
        &mut self.changes.marks
    }
    fn keep(&mut self, before: Vec<Mark>) {
        let mut changes = self.changes.clone();
        changes.marks = before;
        remember(self.undo, self.redo, changes);
        *self.sliding = None;
    }
}
/// One more step to take back.
fn remember(undo: &mut Vec<Changes>, redo: &mut Vec<Changes>, before: Changes) {
    if undo.len() >= 80 {
        undo.remove(0);
    }
    undo.push(before);
    redo.clear();
}

type Preview = (Arc<Image>, Changes);
/// The blurred picture that lies behind itself, and what it was made of.
struct Soft {
    of: Arc<Image>,
    crop: Rect,
    image: Arc<Image>,
}

pub struct Editor {
    worker: Option<glaze_app::Pool<Preview>>,
    pub before: bool,
    display: f32,
    history: bool,
    /// Where it came from; `None` for a picture that was never a file.
    pub path: Option<PathBuf>,
    pub original: Arc<Image>,
    /// Small enough to change light while a slider moves.
    draft: Arc<Image>,
    /// The draft with its light and turn, as shown.
    shown: Arc<Image>,
    pub changes: Changes,
    undo: Vec<Changes>,
    redo: Vec<Changes>,
    /// Which slider the last undo step belongs to: one drag is one step.
    sliding: Option<usize>,
    mode: Mode,
    /// The desktop's wallpaper, once a frame may show it.
    desktop: Option<Arc<Image>>,
    soft: RefCell<Option<Soft>>,
    ratio: usize,
    /// What it is drawn on with.
    pad: Pad,
    /// The crop frame's grip, and the frame when it was taken.
    held: Option<(Grip, Rect)>,
    pub saving: bool,
    pub leaving: bool,
    pub checking: bool,
    pub proposals: Vec<glaze_app::ocr::Detail>,
}

impl Editor {
    pub fn new(path: Option<PathBuf>, image: Image, mode: Mode) -> Self {
        let changes = Changes::new((image.width, image.height));
        let original = Arc::new(image);
        let line = marks::line_width(changes.size);
        let draft = if original.width.max(original.height) > 2400 {
            Arc::new(picture::fitted((*original).clone(), 1200, 1200))
        } else {
            original.clone()
        };
        Self {
            worker: None,
            before: false,
            display: 16. / 9.,
            history: false,
            path,
            shown: draft.clone(),
            draft,
            original,
            changes,
            undo: Vec::new(),
            redo: Vec::new(),
            sliding: None,
            mode,
            desktop: None,
            soft: RefCell::default(),
            ratio: 0,
            pad: Pad::new(Tool::Pen, true, line, 1.0),
            held: None,
            saving: false,
            checking: false,
            proposals: vec![],
            leaving: false,
        }
    }
    pub fn attach(&mut self, h: &Handle<Message>, window: &Window) {
        self.worker = Some(glaze_app::Pool::new(
            h,
            "photo-preview",
            1,
            |(draft, changes): Preview, h| {
                let image = changes.develop(&draft);
                h.send(Message::Developed(draft, changes, image));
            },
        ));
        if let Some((x, y, w, h)) = window.placed() {
            use windows::Win32::{Foundation::POINT, Graphics::Gdi::*};
            // SAFETY: only queries the geometry of the monitor containing Photos.
            unsafe {
                let monitor = MonitorFromPoint(
                    POINT {
                        x: x + w / 2,
                        y: y + h / 2,
                    },
                    MONITOR_DEFAULTTONEAREST,
                );
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut info).as_bool() {
                    let r = info.rcMonitor;
                    self.display = (r.right - r.left) as f32 / (r.bottom - r.top).max(1) as f32;
                }
            }
        }
    }
    pub fn enter(&mut self, mode: Mode, handle: &Handle<Message>) {
        self.finish_text();
        self.pad.let_go();
        self.mode = mode;
        if mode == Mode::Frame && self.desktop.is_none() {
            handle.spawn("photo-desktop", |h| {
                if let Some(image) = frame::desktop() {
                    h.send(Message::Desktop(Arc::new(image)));
                }
            });
        }
    }
    /// Puts some marks in, for a picture of the drawing.
    pub fn sample(&mut self) {
        let scale = marks::line_width(self.changes.size) / 3.0;
        self.changes.marks = pad::samples(self.changes.crop, scale);
        self.pad.choose_last(&self.changes.marks);
    }
    pub fn has_desktop(&mut self, image: Arc<Image>) {
        self.desktop = Some(image);
    }
    /// Puts the picture on a background, or changes that. `slider`: which one is being dragged.
    pub fn frame(&mut self, slider: Option<usize>, how: impl FnOnce(&mut Frame)) {
        if slider.is_none() || self.sliding != slider {
            self.step();
            self.sliding = slider;
        }
        how(self.changes.frame.get_or_insert_default());
    }
    /// The picture blurred, as it lies behind itself.
    fn soft(&self) -> Arc<Image> {
        let (picture, crop) = (&self.shown, self.changes.crop);
        let mut kept = self.soft.borrow_mut();
        if let Some(soft) = kept.as_ref().filter(|soft| Arc::ptr_eq(&soft.of, picture) && soft.crop == crop) {
            return soft.image.clone();
        }
        let k = picture.width as f32 / self.changes.size.0;
        let px = |v: f32| (v * k) as u32;
        let part = picture::crop(picture, px(crop.left), px(crop.top), px(crop.width()), px(crop.height()));
        let image = Arc::new(frame::soft(&part));
        *kept = Some(Soft { of: picture.clone(), crop, image: image.clone() });
        image
    }
    pub fn developed(&mut self, draft: &Arc<Image>, changes: &Changes, image: Image) {
        if Arc::ptr_eq(&self.draft, draft) && self.changes.same_pixels(changes) {
            self.shown = Arc::new(image);
        }
    }
    fn ratio_value(&self) -> Option<f32> {
        if self.ratio == 3 {
            Some(self.display)
        } else {
            RATIOS[self.ratio].1
        }
    }
    pub fn reviewing(&self) -> bool {
        self.checking || !self.proposals.is_empty()
    }
    pub fn is_changed(&self) -> bool {
        self.changes != Changes::new((self.original.width, self.original.height)) || self.pad.is_typing()
    }
    /// Remembers how things are before a change.
    fn step(&mut self) {
        remember(&mut self.undo, &mut self.redo, self.changes.clone());
        self.sliding = None;
    }
    /// Gives the pad the marks to work on.
    fn drawing<T>(&mut self, how: impl FnOnce(&mut Pad, &mut Drawing) -> T) -> T {
        let Self { pad, changes, undo, redo, sliding, .. } = self;
        how(pad, &mut Drawing { changes, undo, redo, sliding })
    }
    pub fn check(&mut self, handle: &Handle<Message>) {
        self.finish_text();
        self.checking = true;
        self.proposals.clear();
        let (original, changes) = (self.original.clone(), self.changes.clone());
        handle.spawn("private-details", move |h| {
            let image = changes.develop(&original);
            let result = glaze_app::ocr::read(&image).map(|words| glaze_app::ocr::private(&words));
            h.send(Message::Private(original, changes, result));
        });
    }
    pub fn accepts(&self, image: &Arc<Image>) -> bool {
        Arc::ptr_eq(&self.original, image)
    }
    fn covers(&self) -> impl Iterator<Item = Mark> + '_ {
        self.proposals.iter().filter(|d| d.selected).map(|d| {
            let b = d.bounds;
            let (from, to) = (Point::new(b.left, b.top), Point::new(b.right, b.bottom));
            Mark::new(Shape::Form(Form::Cover, from, to), marks::BLACK, 1.)
        })
    }
    fn apply_covers(&mut self) {
        let covers: Vec<_> = self.covers().collect();
        if !covers.is_empty() {
            self.step();
            self.changes.marks.extend(covers);
        }
        self.proposals.clear();
    }
    fn develop(&mut self) {
        self.proposals.clear();
        if let Some(pool) = &self.worker {
            pool.keep(0);
            if !self.changes.leaves_pixels() {
                let mut changes = self.changes.clone();
                changes.marks.clear();
                pool.push((self.draft.clone(), changes));
                return;
            }
        }
        self.shown = if self.changes.leaves_pixels() {
            self.draft.clone()
        } else {
            Arc::new(self.changes.develop(&self.draft))
        };
    }
    pub fn undo(&mut self, back: bool) {
        self.pad.let_go();
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some(changes) = from.pop() {
            to.push(std::mem::replace(&mut self.changes, changes));
            self.sliding = None;
            self.develop();
        }
    }
    fn turn(&mut self, how: impl Fn(&mut Changes)) {
        self.finish_text();
        self.step();
        how(&mut self.changes);
        self.develop();
    }
    fn light(&mut self, index: usize, value: f32) {
        if self.sliding != Some(index) {
            self.step();
            self.sliding = Some(index);
        }
        match index {
            4 => self.changes.light.auto = value,
            5 => self.changes.angle = value,
            _ => *self.changes.light.values()[index].1 = value,
        }
        self.develop();
    }
    fn set_ratio(&mut self, index: usize) {
        self.ratio = index;
        if let Some(ratio) = self.ratio_value() {
            self.step();
            self.changes.crop = edit::shaped(self.changes.crop, ratio, self.changes.size);
        }
    }
    pub fn finish_text(&mut self) {
        self.drawing(|pad, on| pad.finish_text(on));
    }
    /// Makes the finished picture on a worker.
    pub fn finish(
        &mut self,
        handle: &Handle<Message>,
        then: impl FnOnce(anyhow::Result<Image>, &Handle<Message>) + Send + 'static,
    ) {
        self.finish_text();
        self.saving = true;
        let (changes, original, desktop) = (self.changes.clone(), self.original.clone(), self.desktop.clone());
        handle.spawn("glaze-finish", move |handle| then(changes.finish(&original, desktop), handle));
    }
    /// The part of the picture on show: all of it while cropping.
    fn area(&self) -> Rect {
        if self.mode == Mode::Crop {
            self.changes.whole()
        } else {
            self.changes.crop
        }
    }
    /// The frame, where it shows: a crop is of the picture alone.
    fn framed(&self) -> Option<&Frame> {
        self.changes.frame.as_ref().filter(|_| self.mode != Mode::Crop)
    }
    /// Where the canvas and that part of the picture on it go on the stage, and their scale. They
    /// are the same without a frame.
    fn place(&self, window: &Window) -> (Rect, Rect, f32) {
        let (w, h) = stage_size(window);
        let area = (self.area().width(), self.area().height());
        let (canvas, picture) =
            self.framed().map_or((area, Rect::new(0.0, 0.0, area.0, area.1)), |frame| frame.place(area));
        let room = ((w - MARGIN * 2.0).max(1.0), (h - MARGIN * 2.0).max(1.0));
        // A small screenshot is enlarged a little, so there is something to draw on.
        let k = (room.0 / canvas.0).min(room.1 / canvas.1).min(2.0 / window.scale().max(1.0));
        let (width, height) = (canvas.0 * k, canvas.1 * k);
        let (left, top) = ((w - width) / 2.0, (h - height) / 2.0);
        let inner = Rect::new(left + picture.left * k, top + picture.top * k, area.0 * k, area.1 * k);
        (Rect::new(left, top, width, height), inner, k)
    }
}

fn stage_size(window: &Window) -> (f32, f32) {
    let (w, h) = window.size();
    ((w - PANEL).max(1.0), (h - TITLE).max(1.0))
}

pub fn view(m: &Photos, editor: &Editor) -> El<Photos> {
    let modes = Segmented::new("Edit", ["Crop", "Light", "Draw", "Frame"], editor.mode as usize)
        .key("mode")
        .disabled(editor.reviewing())
        .on_change(|m: &mut Photos, index| {
            if let Some(editor) = &mut m.editor {
                editor.enter([Mode::Crop, Mode::Light, Mode::Draw, Mode::Frame][index], &m.handle);
            }
        })
        .build();
    let name = editor
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map_or("Screenshot".into(), |n| n.to_string_lossy().into_owned());
    let undo = |glyph, label, back: bool, there: bool| {
        parts::enabled(
            parts::tool(glyph, label, move |m: &mut Photos| {
                if let Some(editor) = &mut m.editor {
                    editor.undo(back);
                }
            }),
            there,
        )
    };
    let wide = m.window.size().0;
    let compact = wide < 930.;
    // Beside the tools in the title there is room for the modes only from here on.
    let (above, beside) = if wide < 830. { (None, Some(modes)) } else { (Some(modes), None) };
    let mut title = TitleBar::new(if compact { String::new() } else { name })
        .leading(parts::tool(Icon::ChevronLeft, "Leave the editor (Esc)", Photos::leave));
    if let Some(modes) = above {
        title = title.centre(row().w(if compact { MODES } else { 320. }).child(modes.w_full()));
    }
    let title = title
        .trailing(undo(Icon::Undo, "Undo (Ctrl+Z)", true, !editor.undo.is_empty()))
        .trailing(undo(Icon::Redo, "Redo (Ctrl+Y)", false, !editor.redo.is_empty()))
        .trailing(parts::enabled(
            parts::tool(Icon::Copy, "Copy (Ctrl+C)", Photos::copy),
            !editor.reviewing(),
        ))
        .trailing(
            Button::new(if editor.saving { "Saving…" } else { "Save a copy" })
                .key("save")
                .disabled(editor.saving || editor.reviewing())
                .on_press(Photos::save_copy)
                .build(),
        );
    let mut panel = match editor.mode {
        Mode::Crop => crop_panel(editor),
        Mode::Light => light_panel(editor),
        Mode::Draw => draw_panel(editor),
        Mode::Frame => frame_panel(editor, m.window.scale()),
    };
    if !editor.reviewing() {
        panel.push(
            Button::new(if editor.history {
                "Hide history".into()
            } else {
                format!("History   {}", editor.undo.len())
            })
            .kind(ButtonKind::Gray)
            .key("history")
            .disabled(editor.undo.is_empty() && !editor.history)
            .on_press(|m: &mut Photos| {
                if let Some(e) = &mut m.editor {
                    e.history = !e.history;
                }
            })
            .build(),
        );
        if editor.history {
            for (i, state) in editor.undo.iter().enumerate().rev() {
                let name = if i == 0 {
                    "Original"
                } else {
                    state.description(&editor.undo[i - 1])
                };
                panel.push(
                    Button::new(format!("{i}   {name}"))
                        .kind(ButtonKind::Gray)
                        .on_press(move |m: &mut Photos| {
                            if let Some(e) = &mut m.editor {
                                while e.undo.len() > i {
                                    e.undo(true);
                                }
                            }
                        })
                        .build(),
                );
            }
        }
        panel.push(
            text("Hold Space to see the original")
                .font(TextRole::Callout)
                .color(token::SECONDARY),
        );
    }
    let body = row()
        .h_full()
        .child(stage(m, editor).grow(1.0).min_w(0.0).h_full())
        .child(
            col()
                .w(PANEL)
                .h_full()
                .fill(parts::SIDE)
                .children(beside.map(|modes| row().h(MODES_HIGH).min_h(MODES_HIGH).align(Align::End).justify(Justify::Center).child(modes.w(MODES))))
                .child(
                    col()
                        .key(format!("panel/{:?}", editor.mode))
                        .grow(1.0)
                        .min_h(0.0)
                        .pad(20.0)
                        .gap(if m.window.size().1 < 540. { 9. } else { 12. })
                        .scroll(el::Axis::Vertical)
                        .children(panel),
                ),
        );
    parts::page(&m.window, title, body).overlay(
        Dialog::new(
            "Discard your changes?",
            "The picture itself hasn't been touched.",
            |m: &mut Photos| {
                if let Some(editor) = &mut m.editor {
                    editor.leaving = false;
                }
            },
        )
        .key("discard")
        .confirm("Discard", |m: &mut Photos| m.close_editor())
        .destructive(true)
        .build()
        .open(editor.leaving),
    )
}

fn label(name: &'static str) -> El<Photos> {
    text(name)
        .font(TextRole::Subheadline)
        .color(token::SECONDARY)
        .role(Role::Heading)
        .label(name)
}

/// A labelled choice in a grid of them.
fn choice(
    key: String,
    name: &'static str,
    on: bool,
    inside: El<Photos>,
    press: impl Fn(&mut Editor) + 'static,
) -> El<Photos> {
    let cell = col()
        .key(key)
        .h(40.0)
        .radius(8.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .role(Role::Button)
        .label(name)
        .selected(on)
        .cascade_ink()
        .on_press(move |m: &mut Photos| {
            if let Some(editor) = &mut m.editor {
                press(editor);
            }
        })
        .child(inside);
    cell.fill(if on { parts::CHOSEN } else { token::FILL })
        .color(token::LABEL)
}

fn crop_panel(editor: &Editor) -> Vec<El<Photos>> {
    let ratios = RATIOS.iter().enumerate().map(|(i, (name, _))| {
        choice(
            format!("ratio/{i}"),
            name,
            i == editor.ratio,
            text(*name).font(TextRole::Callout),
            move |e| e.set_ratio(i),
        )
    });
    let turn = |glyph, name, how: fn(&mut Changes)| {
        choice(
            format!("turn/{name}"),
            name,
            false,
            el::icon(glyph).size(18.0),
            move |e| e.turn(how),
        )
        .tooltip(name)
    };
    let (w, h) = (
        editor.changes.crop.width().round(),
        editor.changes.crop.height().round(),
    );
    vec![
        label("Shape"),
        grid(3).gap(8.0).children(ratios),
        el().h(4.0),
        label("Turn"),
        grid(3)
            .gap(8.0)
            .child(turn(icons::TURN_LEFT, "Turn left", |c| c.turn(false)))
            .child(turn(icons::TURN_RIGHT, "Turn right", |c| c.turn(true)))
            .child(turn(icons::FLIP, "Mirror", Changes::flip)),
        el().h(4.0),
        text(format!("{w} × {h}")).color(token::SECONDARY),
        row()
            .align(Align::Center)
            .gap(12.)
            .child(straighten_dial(editor))
            .child(
                col()
                    .gap(4.)
                    .grow(1.)
                    .child(text("Straighten"))
                    .child(text(format!("{:.1}°", editor.changes.angle)).color(token::SECONDARY)),
            )
            .child(parts::enabled(
                parts::tool(Icon::Refresh, "Reset angle", |m: &mut Photos| {
                    if let Some(e) = &mut m.editor {
                        e.light(5, 0.);
                    }
                }),
                editor.changes.angle != 0. && editor.changes.marks.is_empty(),
            )),
    ]
}

fn frame_panel(editor: &Editor, s: f32) -> Vec<El<Photos>> {
    let now = editor.changes.frame;
    // Its look, or nothing for the picture alone.
    let swatch = |name: &'static str, on: bool, look: El<Photos>, behind: Option<Behind>| {
        el().key(format!("behind/{name}"))
            .h(44.0)
            .pad(3.0)
            .radius(11.0)
            .border(2.0, if on { token::ACCENT } else { Rgba::TRANSPARENT.into() })
            .role(Role::RadioButton)
            .label(name)
            .tooltip(name)
            .checked(on)
            .on_press(move |m: &mut Photos| {
                if let Some(editor) = &mut m.editor {
                    match behind {
                        Some(behind) => editor.frame(None, |frame| frame.behind = behind),
                        None if editor.changes.frame.is_some() => {
                            editor.step();
                            editor.changes.frame = None;
                        }
                        None => {}
                    }
                }
            })
            .child(look.w_full().h_full().radius(8.0))
    };
    let image = |image: Arc<Image>| {
        el::paint(move |f, rect, _| {
            f.push(Op::RoundedImage {
                rect,
                source: Some(frame::middle(&image, rect.width() / rect.height())),
                image: image.clone(),
                opacity: 1.0,
                radius: 8.0 * s,
            });
        })
    };
    let is = |behind| now.is_some_and(|frame| frame.behind == behind);
    let none = row()
        .fill(token::FILL)
        .align(Align::Center)
        .justify(Justify::Center)
        .color(token::SECONDARY)
        .child(text("None").font(TextRole::Callout));
    let mut behind = vec![
        swatch("None", now.is_none(), none, None),
        swatch("The picture, blurred", is(Behind::Itself), image(editor.soft()), Some(Behind::Itself)),
    ];
    if let Some(desktop) = &editor.desktop {
        behind.push(swatch("Your desktop", is(Behind::Desktop), image(desktop.clone()), Some(Behind::Desktop)));
    }
    behind.extend(PAPERS.iter().enumerate().map(|(i, paper)| {
        let look = el().fill(el::Paint::Linear { stops: &paper.stops, angle: frame::SLANT }).border(1.0, token::SEPARATOR);
        swatch(paper.name, is(Behind::Paper(i)), look, Some(Behind::Paper(i)))
    }));
    let mut rows = vec![label("Background"), grid(4).gap(4.0).children(behind)];
    let Some(frame) = now else {
        rows.push(
            text("Gives a screenshot room, soft corners and a shadow, to show it to others.")
                .font(TextRole::Callout)
                .color(token::SECONDARY)
                .wrap(4),
        );
        return rows;
    };
    let shapes = SHAPES.iter().enumerate().map(|(i, (name, _))| {
        choice(format!("canvas/{i}"), name, i == frame.shape, text(*name).font(TextRole::Callout), move |e| {
            e.frame(None, |frame| frame.shape = i);
        })
    });
    rows.extend([el().h(4.0), label("Shape"), grid(3).gap(8.0).children(shapes), el().h(4.0)]);
    let set: [fn(&mut Frame, f32); 3] = [|f, v| f.room = v, |f, v| f.corners = v, |f, v| f.shadow = v];
    let values = [("Room", frame.room), ("Corners", frame.corners), ("Shadow", frame.shadow)];
    for (i, ((name, value), set)) in values.into_iter().zip(set).enumerate() {
        rows.push(
            col()
                .gap(2.0)
                .child(
                    row().align(Align::Center).child(text(name).grow(1.0)).child(
                        text(format!("{:.0}", value * 100.0)).font(TextRole::Callout).color(token::SECONDARY),
                    ),
                )
                .child(
                    Slider::new(name, value)
                        .key(format!("frame/{i}"))
                        .step(0.01)
                        .on_change(move |m: &mut Photos, value| {
                            if let Some(editor) = &mut m.editor {
                                // After those of the light.
                                editor.frame(Some(10 + i), |frame| set(frame, value));
                            }
                        })
                        .build(),
                ),
        );
    }
    let ((w, h), _) = frame.place((editor.changes.crop.width().round(), editor.changes.crop.height().round()));
    rows.push(text(format!("{w} × {h}")).color(token::SECONDARY));
    rows
}

fn straighten_dial(editor: &Editor) -> El<Photos> {
    use std::f32::consts::PI;
    let limit = 0.75 * PI;
    let angle = editor.changes.angle;
    let theta = angle * limit / 15.;
    let locked = !editor.changes.marks.is_empty();
    let adjust = |m: &mut Photos, v: f32| {
        if let Some(e) = &mut m.editor
            && e.changes.marks.is_empty()
        {
            let value = (v.clamp(-15., 15.) * 10.).round() / 10.;
            if value != e.changes.angle {
                e.light(5, value);
            }
        }
    };
    el().size(60.)
        .key("straighten")
        .role(Role::Slider)
        .label("Straighten")
        .range(-15., 15., 0.1, angle as f64)
        .value(format!("{angle:.1}°"))
        .focusable()
        .tooltip(if locked {
            "Undo marks to adjust the angle"
        } else {
            "Drag to straighten or use the arrow keys"
        })
        .disabled(locked)
        .on_drag(move |m, x, y| {
            let r = (x - 0.5).atan2(0.5 - y);
            if (x - 0.5).hypot(y - 0.5) > 0.12 {
                adjust(m, r * 15. / limit);
            }
        })
        .on_key(move |m, key, tx| {
            let step = if tx.modifiers().shift { 1. } else { 0.1 };
            let value = match key {
                KeyCode::LEFT | KeyCode::DOWN => angle - step,
                KeyCode::RIGHT | KeyCode::UP => angle + step,
                KeyCode::HOME => 0.,
                _ => return Handled::No,
            };
            adjust(m, value);
            Handled::Yes
        })
        .child(
            el::arc(0.)
                .size(52.)
                .absolute(4., 4.)
                .arc_angle(-limit)
                .arc_span(0.75)
                .stroke(4.)
                .track(token::FILL),
        )
        .child(el().absolute(29., 11.).w(2.).h(7.).radius(1.).fill(token::TERTIARY))
        .child(
            el().absolute(25. + 24. * theta.sin(), 25. - 24. * theta.cos())
                .size(10.)
                .radius(5.)
                .fill(if locked { token::TERTIARY } else { token::ACCENT }),
        )
}

fn light_panel(editor: &Editor) -> Vec<El<Photos>> {
    let mut light = editor.changes.light;
    let mut rows = Vec::new();
    rows.push(
        row()
            .align(Align::Center)
            .child(
                Button::new("Auto")
                    .kind(ButtonKind::Gray)
                    .key("auto")
                    .on_press(|m: &mut Photos| {
                        if let Some(e) = &mut m.editor {
                            e.light(4, 1.);
                        }
                    })
                    .build(),
            )
            .child(text(format!("Strength   {:.0}%", light.auto * 100.)).color(token::SECONDARY))
            .justify(Justify::Between),
    );
    rows.push(
        Slider::new("Auto strength", light.auto)
            .key("strength")
            .on_change(|m: &mut Photos, v| {
                if let Some(e) = &mut m.editor {
                    e.light(4, v);
                }
            })
            .build(),
    );
    rows.push(
        grid(3).gap(5.).children(
            [
                (
                    "Soft",
                    Light {
                        contrast: -0.15,
                        saturation: -0.10,
                        exposure: 0.08,
                        ..Light::default()
                    },
                ),
                (
                    "Warm",
                    Light {
                        warmth: 0.42,
                        exposure: 0.04,
                        ..Light::default()
                    },
                ),
                (
                    "Mono",
                    Light {
                        saturation: -1.,
                        contrast: 0.19,
                        ..Light::default()
                    },
                ),
            ]
            .into_iter()
            .map(|(name, preset)| {
                choice(
                    format!("look/{name}"),
                    name,
                    light == preset,
                    text(name).font(TextRole::Callout),
                    move |e| e.turn(|c| c.light = preset),
                )
            }),
        ),
    );
    for (i, (name, value)) in light.values().into_iter().enumerate() {
        let value = *value;
        let shown = (value * 100.0).round();
        rows.push(
            col()
                .gap(2.0)
                .child(
                    row().align(Align::Center).child(text(name).grow(1.0)).child(
                        text(if shown == 0.0 {
                            "0".into()
                        } else {
                            format!("{shown:+.0}")
                        })
                        .font(TextRole::Callout)
                        .color(token::SECONDARY),
                    ),
                )
                .child(
                    Slider::new(name, (value + 1.0) / 2.0)
                        .key(format!("light/{i}"))
                        .step(0.005)
                        .from_middle()
                        .on_change(move |m: &mut Photos, value| {
                            if let Some(editor) = &mut m.editor {
                                // The middle holds a little, so nothing is an easy place to stop.
                                let value = value * 2.0 - 1.0;
                                editor.light(i, if value.abs() < 0.03 { 0.0 } else { value });
                            }
                        })
                        .build(),
                ),
        );
    }
    let plain = editor.changes.light == Light::default();
    rows.push(
        Button::new("Reset")
            .key("reset-light")
            .kind(ButtonKind::Gray)
            .disabled(plain)
            .on_press(|m: &mut Photos| {
                if let Some(editor) = &mut m.editor {
                    editor.turn(|c| c.light = Light::default());
                }
            })
            .build(),
    );
    rows
}

fn draw_panel(editor: &Editor) -> Vec<El<Photos>> {
    // The tools in two rows, each with its key; what each of them can be is under it.
    let mut rows = vec![grid(5).gap(2.0).children(editor.pad.tools(with).into_iter().map(|tool| tool.w_full()))];
    if editor.pad.tool() == Tool::Form(Form::Blur) {
        rows.push(
            text("Blur can be reversed. Use Solid cover for private details.")
                .wrap(3)
                .color(token::SECONDARY),
        );
    }
    rows.push(editor.pad.panel(&editor.changes.marks, with));
    if editor.proposals.is_empty() {
        rows.push(
            Button::new(if editor.checking {
                "Reading text…"
            } else {
                "Cover private details"
            })
            .kind(ButtonKind::Gray)
            .key("privacy")
            .icon(Icon::Lock)
            .disabled(editor.checking)
            .on_press(|m: &mut Photos| {
                if let Some(e) = &mut m.editor {
                    e.check(&m.handle);
                }
            })
            .build(),
        );
    }
    if !editor.proposals.is_empty() {
        rows.clear();
        rows.push(label("Cover private details"));
        rows.push(
            text("Check each box on the picture. Some details may be missed.")
                .wrap(3)
                .color(token::SECONDARY),
        );
        for (i, d) in editor.proposals.iter().enumerate() {
            rows.push(
                glaze_app::kit::Checkbox::new(format!("{}  {}", i + 1, d.kind), d.selected)
                    .key(format!("cover/{i}"))
                    .on_toggle(move |m: &mut Photos| {
                        if let Some(d) = m.editor.as_mut().and_then(|e| e.proposals.get_mut(i)) {
                            d.selected = !d.selected;
                        }
                    })
                    .build(),
            );
        }
        rows.push(
            Button::new("Apply covers")
                .key("apply-covers")
                .disabled(!editor.proposals.iter().any(|d| d.selected))
                .on_press(|m: &mut Photos| {
                    if let Some(e) = &mut m.editor {
                        e.apply_covers();
                    }
                })
                .build(),
        );
        rows.push(
            Button::new("Cancel")
                .kind(ButtonKind::Gray)
                .on_press(|m: &mut Photos| {
                    if let Some(e) = &mut m.editor {
                        e.proposals.clear();
                    }
                })
                .build(),
        );
        return rows;
    }
    rows
}

/// The pad and the marks of the picture in the editor.
fn with(m: &mut Photos, how: &mut dyn FnMut(&mut Pad, &mut dyn Sheet)) {
    if let Some(editor) = &mut m.editor {
        editor.drawing(|pad, on| how(pad, on));
    }
}

fn stage(m: &Photos, editor: &Editor) -> El<Photos> {
    if editor.before {
        return el()
            .fill(parts::STAGE)
            .pad(MARGIN)
            .child(el::image(editor.draft.clone()).w_full().h_full());
    }
    let (canvas, frame, k) = editor.place(&m.window);
    let area = editor.area();
    let s = m.window.scale();
    // Counted from the window's corner, as it is painted: marks that stay as they were aren't
    // made again then.
    let top = TITLE * s;
    let device = |r: Rect| Rect::new(r.left * s, r.top * s + top, r.width() * s, r.height() * s);
    let mut under = Vec::new();
    let mut radius = 0.0;
    if let Some(set) = editor.framed() {
        let back = match set.behind {
            Behind::Itself => Some(editor.soft()),
            Behind::Desktop => editor.desktop.clone(),
            Behind::Paper(_) => None,
        };
        set.draw(&mut under, device(canvas), device(frame), back);
        radius = set.radius(frame);
    }
    let paper = Paper {
        picture: Some(&editor.shown),
        full: editor.changes.size,
        origin: Point::new((frame.left - area.left * k) * s, (frame.top - area.top * k) * s + top),
        k: k * s,
    };
    let mut ops = editor.pad.draw(&editor.changes.marks, &paper);
    if editor.mode == Mode::Draw {
        for mark in editor.covers() {
            mark.draw(&mut ops, &paper);
        }
    }
    // Marks end where the picture does.
    let cut = device(frame);
    let mut over = vec![Op::RoundedClipped {
        rect: cut,
        radius: radius * s,
        ops: ops.into(),
    }];
    if editor.mode == Mode::Draw {
        over.extend(editor.pad.draw_chosen(&editor.changes.marks, &paper, s));
    }
    if editor.mode == Mode::Crop {
        let c = editor.changes.crop;
        let crop = Rect::new(
            paper.origin.x + c.left * paper.k,
            paper.origin.y + c.top * paper.k,
            c.width() * paper.k,
            c.height() * paper.k,
        );
        crop_frame(
            &mut over,
            cut,
            crop,
            s,
            editor.held.is_some() || editor.changes.angle.abs() > 0.01,
        );
    }
    let layer = |ops: Vec<Op>| {
        el::paint(move |f, rect, _| {
            for op in &ops {
                let mut op = op.clone();
                if (rect.left, rect.top) != (0.0, top) {
                    op.translate(rect.left, rect.top - top);
                }
                f.push(op);
            }
        })
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
    };
    let size = (editor.changes.size.0 * k, editor.changes.size.1 * k);
    let typing = (frame.left - area.left * k, frame.top - area.top * k);
    el()
        .key("canvas")
        .clip()
        .fill(parts::STAGE)
        .cursor(match editor.mode {
            Mode::Light | Mode::Frame => Cursor::Arrow,
            Mode::Crop => Cursor::Move,
            Mode::Draw => editor.pad.cursor(),
        })
        .on_pointer(pointer)
        .on_wheel(|m: &mut Photos, e, _| {
            let editor = m.editor.as_mut().filter(|e| e.mode == Mode::Draw && !e.reviewing());
            editor.is_some_and(|editor| editor.drawing(|pad, on| pad.wheel(on, e.delta)))
        })
        .children((!under.is_empty()).then(|| layer(under)))
        .child(
            el().absolute(frame.left, frame.top)
                .w(frame.width())
                .h(frame.height())
                .radius(radius)
                .clip()
                .child(
                    el::image(editor.shown.clone())
                        .role(Role::Image)
                        .label("The picture as edited")
                        .absolute(-area.left * k, -area.top * k)
                        .w(size.0)
                        .h(size.1),
                ),
        )
        .child(layer(over))
        .children(editor.pad.field(with, typing, k))
}

/// The frame that stays, with what goes away darkened. Everything is in device pixels.
fn crop_frame(ops: &mut Vec<Op>, all: Rect, crop: Rect, s: f32, held: bool) {
    let shade = Rgba::new(0.0, 0.0, 0.0, 0.55);
    let white = Rgba::new(1.0, 1.0, 1.0, 1.0);
    for rect in [
        Rect {
            bottom: crop.top,
            ..all
        },
        Rect {
            top: crop.bottom,
            ..all
        },
        Rect {
            top: crop.top,
            bottom: crop.bottom,
            right: crop.left,
            ..all
        },
        Rect {
            top: crop.top,
            bottom: crop.bottom,
            left: crop.right,
            ..all
        },
    ] {
        if !rect.is_empty() {
            ops.push(Op::Fill {
                rect,
                radius: 0.0,
                color: shade,
            });
        }
    }
    ops.push(Op::Stroke {
        rect: crop,
        radius: 0.0,
        width: s.max(1.0),
        color: white.with_alpha(0.9),
    });
    if held {
        for third in [1.0, 2.0] {
            let (x, y) = (
                crop.left + crop.width() * third / 3.0,
                crop.top + crop.height() * third / 3.0,
            );
            let line = |from, to| Op::Line {
                from,
                to,
                width: s.max(1.0),
                color: white.with_alpha(0.45),
            };
            ops.push(line(Point::new(x, crop.top), Point::new(x, crop.bottom)));
            ops.push(line(Point::new(crop.left, y), Point::new(crop.right, y)));
        }
    }
    let (thick, long) = (3.0 * s, (20.0 * s).min(crop.width() / 3.0).min(crop.height() / 3.0));
    let mut bar = |x: f32, y: f32, w: f32, h: f32| {
        ops.push(Op::Fill {
            rect: Rect::new(x, y, w, h),
            radius: thick / 2.0,
            color: white,
        });
    };
    for (x, inward) in [(crop.left, 1.0f32), (crop.right, -1.0)] {
        for (y, down) in [(crop.top, 1.0f32), (crop.bottom, -1.0)] {
            // Each corner is an L outside the frame.
            let (ox, oy) = (x - inward * thick / 2.0, y - down * thick / 2.0);
            bar(ox.min(ox + inward * long), oy - thick / 2.0, long, thick);
            bar(ox - thick / 2.0, oy.min(oy + down * long), thick, long);
        }
    }
}

fn pointer(m: &mut Photos, e: &PointerEvent, tx: &mut Tx) -> bool {
    let Some(editor) = &mut m.editor else { return false };
    if editor.reviewing() {
        return false;
    }
    if editor.before {
        return false;
    }
    let (_, frame, k) = editor.place(&m.window);
    let area = editor.area();
    let at = Point::new(
        (e.local.x - frame.left) / k + area.left,
        (e.local.y - frame.top) / k + area.top,
    );
    match editor.mode {
        Mode::Light | Mode::Frame => false,
        Mode::Draw => {
            if e.phase == PointerPhase::Move {
                tx.instant();
            }
            let line = marks::line_width(editor.changes.size);
            editor.drawing(|pad, on| {
                pad.fit(line, 1.0 / k);
                pad.pointer(on, e, at, tx)
            })
        }
        Mode::Crop => match e.phase {
            PointerPhase::Hover => false,
            PointerPhase::Down => {
                let Some(grip) = marks::grip(editor.changes.crop, at, REACH / k) else { return false };
                editor.step();
                editor.held = Some((grip, editor.changes.crop));
                true
            }
            PointerPhase::Move => {
                let Some((grip, start)) = editor.held else { return false };
                tx.instant();
                let travel = e.travel();
                let ratio = editor.ratio_value();
                let by = (travel.x / k, travel.y / k);
                editor.changes.crop = marks::drag(start, grip, by, ratio, editor.changes.size);
                true
            }
            PointerPhase::Up | PointerPhase::Cancel => {
                if editor.held.take().is_none() {
                    return false;
                }
                // A press that changed nothing isn't a step to undo.
                if editor.undo.last() == Some(&editor.changes) {
                    editor.undo.pop();
                }
                true
            }
        },
    }
}

pub fn keys(m: &mut Photos, key: KeyCode, tx: &mut Tx) -> Handled {
    let mods = tx.modifiers();
    let Some(editor) = &mut m.editor else {
        return Handled::No;
    };
    if editor.reviewing() {
        if key == KeyCode::ESCAPE {
            editor.proposals.clear();
            return Handled::Yes;
        }
        return Handled::No;
    }
    let letter = |c| key == KeyCode::of(c);
    let busy = editor.pad.is_typing() || editor.pad.is_held();
    if key == KeyCode::SPACE && !busy {
        editor.before = true;
    } else if editor.mode == Mode::Draw && editor.drawing(|pad, on| pad.key(on, key, mods)) {
        // One of the tools took it.
    } else if key == KeyCode::ESCAPE {
        m.leave();
    } else if !mods.ctrl {
        return Handled::No;
    } else if letter('Z') {
        editor.undo(!mods.shift);
    } else if letter('Y') {
        editor.undo(false);
    } else if letter('C') {
        m.copy();
    } else if letter('S') {
        m.save_copy();
    } else {
        return Handled::No;
    }
    Handled::Yes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        let image = Image {
            width: 200,
            height: 100,
            pixels: [90, 90, 90, 255].repeat(200 * 100),
        };
        Editor::new(None, image, Mode::Draw)
    }

    #[test]
    fn private_covers_are_opt_in_and_undo_together() {
        use glaze_app::ocr::{Word, private};
        let mut e = editor();
        let words: Vec<_> = [
            "a@example.com",
            "4111 1111 1111 1111",
            "4111 1111 1111 1112",
            "+1-202-555-0188",
            "token:",
            "ghp_example",
        ]
        .into_iter()
        .enumerate()
        .map(|(line, s)| Word {
            line,
            text: s.into(),
            bounds: Rect::new(20., line as f32 * 16., 80., 12.),
        })
        .collect();
        e.proposals = private(&words);
        assert_eq!(e.proposals.len(), 5);
        assert!(!e.is_changed());
        e.proposals[0].selected = false;
        e.apply_covers();
        assert_eq!(e.changes.marks.len(), 4);
        let result = e.changes.finish(&e.original, None).unwrap();
        assert_eq!(result.pixel(40, 6), e.original.pixel(40, 6));
        assert!(result.pixel(40, 22)[0] < 32);
        e.undo(true);
        assert!(!e.is_changed());
    }

    #[test]
    fn a_slider_drag_is_one_step_and_undo_returns_the_untouched_picture() {
        let mut e = editor();
        for value in [0.1, 0.2, 0.4] {
            e.light(0, value);
        }
        e.light(1, 0.3);
        assert_eq!(e.undo.len(), 2);
        assert_ne!(e.shown.pixels, e.draft.pixels);
        e.undo(true);
        assert_eq!((e.changes.light.exposure, e.changes.light.contrast), (0.4, 0.0));
        e.undo(true);
        assert!(!e.is_changed());
        assert_eq!(e.shown.pixels, e.draft.pixels);
        e.undo(false);
        assert_eq!(e.changes.light.exposure, 0.4);
    }

    #[test]
    fn marks_and_other_changes_are_taken_back_one_after_the_other() {
        let mut e = editor();
        let box_ = Mark::new(Shape::Form(Form::Box, Point::new(20., 20.), Point::new(90., 60.)), marks::BLACK, 3.);
        e.light(0, 0.2);
        e.drawing(|_, on| {
            let before = on.marks().clone();
            on.marks().push(box_.clone());
            on.keep(before);
        });
        // The same slider again is a step of its own after a mark.
        e.light(0, 0.4);
        assert_eq!((e.undo.len(), e.undo[2].description(&e.undo[1])), (3, "Markup"));
        e.undo(true);
        assert_eq!((e.changes.light.exposure, e.changes.marks.len()), (0.2, 1));
        e.undo(true);
        assert_eq!((e.changes.light.exposure, e.changes.marks.len()), (0.2, 0));
        e.undo(false);
        assert_eq!(e.changes.marks, [box_]);
    }
}
