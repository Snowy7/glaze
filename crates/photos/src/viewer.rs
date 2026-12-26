//! One picture at a time: zoom, pan, the strip of what is around it, and what the file knows.
use crate::{
    app::{Message, Photos},
    grid::filled,
    library::Photo,
    narrow,
    thumbs::Small,
};
use anyhow::Result;
use glaze_app::{
    Handle, Pool, Window, files,
    glaze_ui::{
        Cursor, Image, Point, Rect, Rgba, Role, TextRole,
        el::{
            self, Align, El, Justify, PointerEvent, PointerPhase, Transition, Tx, WheelEvent, col, el, row, text, token,
        },
        icons::Icon,
    },
    icons,
    kit::{Button, ButtonKind},
    parts::{self, TitleBar},
    picture::{self, Details},
    when,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

/// The row at the bottom, and what the tools at each of its ends get.
pub const FOOT: f32 = 68.0;
const ENDS: f32 = 156.0;
const INFO: f32 = 264.0;
/// In a window narrower than this the details lie over the picture instead of beside it.
const ROOM: f32 = 620.0;
const MARGIN: f32 = 0.0;
/// The strip's pictures, how tall the current one is, and how many go either side of it.
const SMALL: (f32, f32) = (32.0, 38.0);
const SMALL_GAP: f32 = 3.0;
const CURRENT: f32 = 46.0;
const AROUND: usize = 32;
/// The most a picture is enlarged, in screen pixels per picture pixel.
const CLOSEST: f32 = 16.0;
const ANIMATION: usize = 160 << 20;

/// An opened picture.
pub struct Opened {
    /// Large enough to fill the window it was opened for.
    pub image: Arc<Image>,
    /// The file's own size.
    pub size: (u32, u32),
    pub details: Details,
    /// The colors that stand out in it, from dark to light.
    colors: Vec<[u8; 3]>,
    /// Its moving pictures, when it is an animation.
    steps: Vec<(Arc<Image>, Duration)>,
}

pub struct Job {
    path: PathBuf,
    /// Device pixels it has to fill.
    stage: (u32, u32),
    /// All of its pixels, for looking closely.
    whole: bool,
}

/// Opens a file for a stage of that size.
fn open(job: &Job) -> Result<Opened> {
    let steps = picture::steps(&job.path, ANIMATION).unwrap_or_default();
    let picture = picture::open(&job.path)?;
    let (w, h) = (picture.size.0 as f32, picture.size.1 as f32);
    let k = (job.stage.0 as f32 / w).min(job.stage.1 as f32 / h).min(1.0);
    let image = if job.whole {
        picture.image
    } else {
        picture::fitted(picture.image, (w * k).ceil() as u32, (h * k).ceil() as u32)
    };
    let mut colors = picture::colors(&image, 5);
    colors.sort_by_key(|[r, g, b]| u32::from(*r) * 54 + u32::from(*g) * 183 + u32::from(*b) * 19);
    Ok(Opened {
        colors,
        image: Arc::new(image),
        size: picture.size,
        details: picture.details,
        steps: steps.into_iter().map(|s| (Arc::new(s.image), s.shown)).collect(),
    })
}

pub fn pool(handle: &Handle<Message>) -> Pool<Job> {
    Pool::new(handle, "glaze-open", 2, |job: Job, handle| {
        let result = open(&job).map_err(|e| glaze_app::explain(&e));
        handle.send(Message::Opened {
            path: job.path,
            whole: job.whole,
            result,
        });
    })
}

/// How a picture lies on the stage.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Zoom {
    /// Design pixels per picture pixel; `None` fits it to the stage.
    scale: Option<f32>,
    /// The picture's point in the stage's middle, while it is larger than the stage.
    middle: (f32, f32),
}

impl Zoom {
    /// The largest scale that shows all of it without enlarging it.
    fn fit(stage: (f32, f32), size: (f32, f32), pixel: f32) -> f32 {
        let (w, h) = ((stage.0 - MARGIN * 2.0).max(1.0), (stage.1 - MARGIN * 2.0).max(1.0));
        (w / size.0).min(h / size.1).min(pixel)
    }
    /// Where the picture goes, and its scale. `pixel` is one screen pixel in design pixels.
    fn place(self, stage: (f32, f32), size: (f32, f32), pixel: f32) -> (Rect, f32) {
        let k = self.scale.unwrap_or_else(|| Self::fit(stage, size, pixel));
        let axis = |stage: f32, length: f32, middle: f32| {
            if length <= stage {
                (stage - length) / 2.0
            } else {
                (stage / 2.0 - middle * k).clamp(stage - length, 0.0)
            }
        };
        let (w, h) = (size.0 * k, size.1 * k);
        let (x, y) = (axis(stage.0, w, self.middle.0), axis(stage.1, h, self.middle.1));
        (Rect::new(x, y, w, h), k)
    }
    /// Keeps the stored middle where the picture really is, so a drag back moves at once.
    fn settle(&mut self, stage: (f32, f32), size: (f32, f32), pixel: f32) {
        let (rect, k) = self.place(stage, size, pixel);
        self.middle = ((stage.0 / 2.0 - rect.left) / k, (stage.1 / 2.0 - rect.top) / k);
    }
    /// Goes to scale `to` with the picture's point under `at` staying under it.
    fn go(&mut self, to: f32, at: Point, stage: (f32, f32), size: (f32, f32), pixel: f32) {
        let fit = Self::fit(stage, size, pixel);
        let to = to.clamp(fit, (pixel * CLOSEST).max(fit));
        let (rect, k) = self.place(stage, size, pixel);
        if to <= fit * 1.001 {
            *self = Self::default();
            return;
        }
        let under = ((at.x - rect.left) / k, (at.y - rect.top) / k);
        self.middle = (
            under.0 + (stage.0 / 2.0 - at.x) / to,
            under.1 + (stage.1 / 2.0 - at.y) / to,
        );
        self.scale = Some(to);
        self.settle(stage, size, pixel);
    }
}

pub struct Viewer {
    pub photos: Vec<Photo>,
    pub at: usize,
    /// Pictures from the library go back to it; one opened from elsewhere is all there is.
    pub from_library: bool,
    zoom: Zoom,
    pub info: bool,
    /// The words in a picture, for the details. Empty while they are read and when there are none.
    pub inside: Option<(PathBuf, String)>,
    opened: Vec<(PathBuf, Arc<Opened>)>,
    asked: HashSet<(PathBuf, bool)>,
    failed: Option<(PathBuf, String)>,
    /// The current one takes long enough to say so.
    slow: bool,
    step: usize,
    previous_size: Option<(u32, u32)>,
    pub compare: bool,
    pub slideshow: bool,
    pub keyboard: bool,
    pub words: Option<Vec<glaze_app::ocr::Word>>,
    selection: Option<(usize, usize)>,
    highlighted: Option<usize>,
    awake: bool,
    moved: u32,
}

impl Viewer {
    pub fn new(photos: Vec<Photo>, at: usize, from_library: bool) -> Self {
        Self {
            photos,
            at,
            from_library,
            zoom: Zoom::default(),
            info: false,
            inside: None,
            opened: Vec::new(),
            asked: HashSet::new(),
            failed: None,
            slow: false,
            step: 0,
            previous_size: None,
            compare: false,
            slideshow: false,
            keyboard: false,
            words: None,
            selection: None,
            highlighted: None,
            awake: true,
            moved: 0,
        }
    }
    pub fn photo(&self) -> Option<&Photo> {
        self.photos.get(self.at)
    }
    pub fn current(&self) -> Option<&Arc<Opened>> {
        let path = &self.photo()?.path;
        self.opened.iter().find(|(p, _)| p == path).map(|(_, opened)| opened)
    }
    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        let words = self.words.as_ref()?;
        Some(glaze_app::ocr::text(&words[a.min(b)..=a.max(b)]))
    }
    pub fn clear_text(&mut self) {
        self.words = None;
        self.highlighted = None;
        self.selection = None;
    }
    fn stage(&self, window: &Window) -> (f32, f32) {
        let (w, h) = window.size();
        let width = w - self.beside(w);
        (if self.compare { width / 2. } else { width }, h)
    }
    /// What the details take of a window's width.
    fn beside(&self, width: f32) -> f32 {
        if self.info && width >= ROOM { INFO } else { 0.0 }
    }
    /// Asks for what the current picture still needs, then for its neighbours.
    pub fn load(&mut self, window: &Window, pool: &Pool<Job>) {
        let stage = self.stage(window);
        let scale = window.scale();
        let device = ((stage.0 * scale) as u32, (stage.1 * scale) as u32);
        // The newest job goes first, so the current picture is asked for last.
        for at in [self.at.wrapping_sub(1), self.at + 1, self.at] {
            let Some(photo) = self.photos.get(at) else { continue };
            let opened = self.opened.iter().find(|(p, _)| *p == photo.path);
            let whole = match opened {
                None => false,
                Some((_, opened))
                    if (at == self.at || self.compare)
                        && (opened.image.width as u64 * opened.image.height as u64)
                            < picture::MAX_PIXELS * 99 / 100 =>
                {
                    let size = (opened.size.0 as f32, opened.size.1 as f32);
                    let drawn = self.zoom.place(stage, size, 1.0 / scale).0.width() * scale;
                    if opened.image.width as f32 >= drawn.min(size.0) * 0.98 {
                        continue;
                    }
                    true
                }
                Some(_) => continue,
            };
            let failed = self.failed.as_ref().is_some_and(|(p, _)| *p == photo.path);
            if !failed && self.asked.insert((photo.path.clone(), whole)) {
                pool.push(Job {
                    path: photo.path.clone(),
                    stage: device,
                    whole,
                });
            }
        }
        for job in pool.keep(4) {
            self.asked.remove(&(job.path, job.whole));
        }
    }
    pub fn take(&mut self, path: PathBuf, whole: bool, result: Result<Opened, String>) {
        self.asked.remove(&(path.clone(), whole));
        match result {
            Ok(opened) => {
                if self.photo().is_some_and(|p| p.path == path)
                    && self.previous_size.take().is_some_and(|old| old != opened.size)
                {
                    self.fit();
                }
                self.opened.retain(|(p, _)| *p != path);
                self.opened.push((path, Arc::new(opened)));
            }
            Err(why) => self.failed = Some((path, why)),
        }
        let near = self.at.saturating_sub(1)..(self.at + 2).min(self.photos.len());
        let near = &self.photos[near];
        self.opened.retain(|(p, _)| near.iter().any(|photo| photo.path == *p));
    }
    pub fn go(&mut self, to: usize) {
        if to < self.photos.len() && to != self.at {
            self.previous_size = self.current().map(|o| o.size).or(self.previous_size);
            self.at = to;
            self.clear_text();
            if let Some(size) = self.current().map(|o| o.size)
                && self.previous_size.take().is_some_and(|old| old != size)
            {
                self.fit();
            }
            self.wake();
            self.failed = None;
            self.slow = false;
            self.step = 0;
        }
    }
    /// Takes a picture out of the strip. Returns whether any are left.
    pub fn remove(&mut self, path: &Path) -> bool {
        if let Some(index) = self.photos.iter().position(|p| p.path == path) {
            self.photos.remove(index);
            self.compare = false;
            self.clear_text();
            if index < self.at || self.at == self.photos.len() {
                self.at = self.at.saturating_sub(1);
            }
            self.zoom = Zoom::default();
            self.step = 0;
        }
        !self.photos.is_empty()
    }
    /// Puts a picture into the strip again, and shows it.
    pub fn put(&mut self, at: usize, photo: Photo) {
        let at = at.min(self.photos.len());
        self.photos.insert(at, photo);
        self.compare = false;
        if at <= self.at {
            self.at += 1;
        }
        self.go(at);
    }
    fn size(&self) -> Option<(f32, f32)> {
        self.current().map(|o| (o.size.0 as f32, o.size.1 as f32))
    }
    /// Zooms by `factor`, around a point on the stage or its middle.
    pub fn zoom(&mut self, factor: f32, at: Option<Point>, window: &Window) {
        let Some(size) = self.size() else { return };
        let (stage, pixel) = (self.stage(window), 1.0 / window.scale());
        let k = self.zoom.place(stage, size, pixel).1;
        let at = at.unwrap_or(Point::new(stage.0 / 2.0, stage.1 / 2.0));
        self.zoom.go(k * factor, at, stage, size, pixel);
    }
    pub fn fit(&mut self) {
        self.zoom = Zoom::default();
    }
    /// One picture pixel to one screen pixel; again, back to fitting.
    pub fn actual(&mut self, at: Option<Point>, window: &Window) {
        if self.zoom.scale.is_some() {
            return self.fit();
        }
        let Some(size) = self.size() else { return };
        let (stage, pixel) = (self.stage(window), 1.0 / window.scale());
        let at = at.unwrap_or(Point::new(stage.0 / 2.0, stage.1 / 2.0));
        // Already at full size: look closer instead, so a double click always does something.
        let to = if Zoom::fit(stage, size, pixel) >= pixel * 0.99 {
            pixel * 2.0
        } else {
            pixel
        };
        self.zoom.go(to, at, stage, size, pixel);
    }
    fn pan(&mut self, dx: f32, dy: f32, window: &Window) {
        let Some(size) = self.size() else { return };
        let (stage, pixel) = (self.stage(window), 1.0 / window.scale());
        let k = self.zoom.place(stage, size, pixel).1;
        self.zoom.middle.0 -= dx / k;
        self.zoom.middle.1 -= dy / k;
        self.zoom.settle(stage, size, pixel);
    }
    pub fn suspend(&mut self) {
        self.opened.clear();
        self.asked.clear();
        self.step = 0;
    }
    pub fn wake(&mut self) -> bool {
        self.moved = self.moved.wrapping_add(1);
        !std::mem::replace(&mut self.awake, true)
    }
}

pub fn view(m: &Photos, viewer: &Viewer) -> El<Photos> {
    let full = m.window.is_fullscreen();
    let (w, h) = m.window.size();
    let (width, _) = viewer.stage(&m.window);
    let mut root = el()
        .w_full()
        .h_full()
        .child(stage(m, viewer, false).absolute(0., 0.).w(width).h(h));
    if viewer.compare {
        root = root.child(stage(m, viewer, true).absolute(width, 0.).w(width).h(h));
    }
    if viewer.info {
        root = root.child(info(viewer).absolute(w - INFO, 0.).h(h));
    }
    if viewer.slideshow
        && viewer.photos.len() > 1
        && m.menu.is_none()
        && m.review.is_none()
        && m.export.is_none()
        && viewer.current().is_some()
    {
        root = root.child(el().absolute(0., 0.).key(format!("slide/{}", viewer.at)).on_timeout(
            Duration::from_secs(5),
            |m: &mut Photos| {
                if let Some(v) = &m.viewer {
                    m.show((v.at + 1) % v.photos.len());
                }
            },
        ));
    }
    let hold = viewer.info
        || viewer.keyboard
        || m.menu.is_some()
        || viewer.words.is_some()
        || m.review.is_some()
        || m.export.is_some()
        || !m.notes.is_empty();
    if !viewer.awake && !hold {
        return root;
    }
    let top = if full {
        leave_bar(viewer)
    } else {
        title(m, viewer).floating().build(m.window.is_maximized())
    };
    root = root.child(top.absolute(0., 0.).w(w).transition(Transition::fade()));
    // Details over the picture reach over the strip too.
    if !viewer.info || w >= ROOM {
        let bottom = w - viewer.beside(w);
        root = root
            .child(footer(m, viewer).key("foot").absolute(0., h - FOOT).w(bottom).h(FOOT).transition(Transition::fade()));
    }
    if !hold {
        let moved = viewer.moved;
        root = root.child(el().key(format!("rest/{moved}")).absolute(0., 0.).on_timeout(
            Duration::from_secs(2),
            move |m: &mut Photos| {
                if let Some(v) = &mut m.viewer
                    && v.moved == moved
                {
                    v.awake = false;
                }
            },
        ));
    }
    root
}

fn position(viewer: &Viewer) -> String {
    format!("{} of {}", viewer.at + 1, viewer.photos.len())
}

fn title(m: &Photos, viewer: &Viewer) -> TitleBar<Photos> {
    // What there is room for: the name, and the tools that have a key or are in the menu too.
    let width = m.window.size().0;
    let (named, all) = (width >= 520.0, width >= 420.0);
    let name = viewer.photo().map(Photo::name).filter(|_| named).unwrap_or_default();
    let mut title = TitleBar::new(name);
    title = if viewer.from_library {
        title.leading(parts::tool(
            Icon::ChevronLeft,
            "Back to the library (Esc)",
            Photos::leave,
        ))
    } else {
        title.leading(parts::tool(Icon::Grid, "Show the library", Photos::leave))
    };
    if viewer.photos.len() > 1 && named {
        title = title.detail(position(viewer));
    }
    let ready = viewer.current().is_some_and(|o| o.steps.is_empty());
    let edit = if all {
        let edit = Button::new("Edit").key("edit").kind(ButtonKind::Gray).icon(Icon::Edit);
        edit.disabled(!ready).on_press(Photos::edit).build().h(28.0)
    } else {
        parts::enabled(parts::tool(Icon::Edit, "Edit", Photos::edit), ready)
    };
    let star = viewer.photo().map(|photo| {
        let on = m.library.favorites.contains(&photo.path);
        let path = photo.path.clone();
        let tool = parts::tool(
            Icon::Heart,
            if on { "Remove from favorites" } else { "Add to favorites" },
            move |m: &mut Photos| m.star(path.clone()),
        );
        parts::chosen(tool, on)
    });
    let roomy = width >= 820.0;
    title = title.trailing(edit);
    for tool in star.into_iter().chain([parts::tool(Icon::Copy, "Copy (Ctrl+C)", Photos::copy)]).filter(|_| roomy) {
        title = title.trailing(tool);
    }
    title = title.trailing(parts::chosen(
        parts::tool(Icon::Info, "Details (I)", Photos::toggle_info),
        viewer.info,
    ));
    if all {
        title = title.trailing(parts::tool(
            icons::FULL_SCREEN,
            "Full screen (F11)",
            |m: &mut Photos| {
                m.window.toggle_fullscreen();
            },
        ));
    }
    title
        .trailing(parts::tool(
            Icon::Delete,
            "Move to the Recycle Bin (Delete)",
            Photos::delete_current,
        ))
        .trailing(parts::tool(Icon::More, "More", |m: &mut Photos| {
            let at = (m.window.size().0 - 380.0, parts::ISLAND + 12.0);
            m.menu = m.viewer.as_ref().and_then(Viewer::photo).map(|p| (p.path.clone(), at));
        }))
}

fn leave_bar(viewer: &Viewer) -> El<Photos> {
    let name = viewer.photo().map(Photo::name).unwrap_or_default();
    let name = row()
        .gap(10.0)
        .child(text(name).font(TextRole::Headline).min_w(0.0))
        .child(text(position(viewer)).font(TextRole::Footnote).color(token::SECONDARY));
    row()
        .h(parts::ISLAND + 16.0)
        .pad_x(8.0)
        .align(Align::Center)
        .child(parts::island(name).pad_x(12.0).min_w(0.0))
        .child(el().w(8.0).grow(1.0))
        .child(parts::island(row().child(parts::tool(
            icons::LEAVE_FULL_SCREEN,
            "Leave full screen (Esc)",
            |m: &mut Photos| {
                m.window.toggle_fullscreen();
            },
        ))))
}

fn stage(m: &Photos, viewer: &Viewer, other: bool) -> El<Photos> {
    let mut stage = el()
        .key(if other { "comparison" } else { "stage" })
        .clip()
        .fill(parts::STAGE)
        .on_pointer(pointer)
        .on_wheel(wheel)
        .on_context_menu(move |m: &mut Photos, x, y| {
            m.menu = m
                .viewer
                .as_ref()
                .and_then(|v| v.photos.get(if other { 1usize.saturating_sub(v.at) } else { v.at }))
                .map(|p| (p.path.clone(), (x, y)));
        });
    let Some(photo) = viewer.photos.get(if other {
        1usize.saturating_sub(viewer.at)
    } else {
        viewer.at
    }) else {
        return stage;
    };
    if let Some((_, why)) = viewer.failed.as_ref().filter(|(p, _)| *p == photo.path) {
        return stage.child(parts::empty(
            Icon::Photo,
            "This picture can't be shown",
            why.clone(),
            None,
        ));
    }
    let Some(opened) = viewer
        .opened
        .iter()
        .find(|(path, _)| *path == photo.path)
        .map(|(_, o)| o)
    else {
        return stage.child(if viewer.slow {
            col()
                .w_full()
                .h_full()
                .align(Align::Center)
                .justify(Justify::Center)
                .child(text("Opening…").color(token::SECONDARY))
        } else {
            el().key(format!("wait/{}", photo.path.display())).on_timeout(
                Duration::from_millis(400),
                |m: &mut Photos| {
                    if let Some(viewer) = &mut m.viewer {
                        viewer.slow = true;
                    }
                },
            )
        });
    };
    let size = (opened.size.0 as f32, opened.size.1 as f32);
    let room = viewer.stage(&m.window);
    let mut zoom = viewer.zoom;
    if other && let Some(primary) = viewer.size() {
        let pixel = 1. / m.window.scale();
        zoom.middle = (zoom.middle.0 * size.0 / primary.0, zoom.middle.1 * size.1 / primary.1);
        zoom.scale = zoom
            .scale
            .map(|s| s * Zoom::fit(room, size, pixel) / Zoom::fit(room, primary, pixel));
    }
    let (rect, _) = zoom.place(room, size, 1.0 / m.window.scale());
    let image = match opened.steps.get(viewer.step) {
        Some((image, _)) => image.clone(),
        None => opened.image.clone(),
    };
    if rect.width() > room.0 || rect.height() > room.1 {
        stage = stage.cursor(Cursor::Grab);
    }
    stage = stage.child(
        el::image(image)
            .key(format!("picture/{}", photo.path.display()))
            .role(Role::Image)
            .label(photo.name())
            .absolute(rect.left, rect.top)
            .w(rect.width())
            .h(rect.height())
            .animate()
            .transition(Transition::fade()),
    );
    if !other && let Some(words) = &viewer.words {
        stage = stage.cursor(Cursor::Text);
        let highlighted = viewer.highlighted;
        let selected = viewer.selection;
        let boxes: Vec<_> = words
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                if highlighted != Some(i) && !selected.is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&i)) {
                    return None;
                }
                let b = w.bounds;
                Some(Rect::new(
                    rect.left + b.left * rect.width() / size.0,
                    rect.top + b.top * rect.height() / size.1,
                    b.width() * rect.width() / size.0,
                    b.height() * rect.height() / size.1,
                ))
            })
            .collect();
        for b in boxes {
            stage = stage.child(
                el().absolute(b.left, b.top)
                    .w(b.width())
                    .h(b.height())
                    .fill(el::Paint::Theme(|t| t.color.accent.with_alpha(0.35))),
            );
        }
    }
    if !other && let Some((_, shown)) = opened.steps.get(viewer.step) {
        let next = (viewer.step + 1) % opened.steps.len();
        stage = stage.child(el().key(format!("step/{}", viewer.step)).absolute(0.0, 0.0).on_timeout(
            *shown,
            move |m: &mut Photos| {
                if let Some(viewer) = &mut m.viewer {
                    viewer.step = next;
                }
            },
        ));
    }
    if viewer.compare || !viewer.awake || viewer.words.is_some() {
        return stage;
    }
    let side = |glyph, label, x: f32, by: isize, there: bool| {
        there.then(|| {
            parts::tool(glyph, label, move |m: &mut Photos| m.step(by))
                .size(44.0)
                .radius(22.0)
                .fill(parts::FLOATING)
                .shadow()
                .absolute(x, room.1 / 2.0 - 22.0)
        })
    };
    stage
        .children(side(Icon::ChevronLeft, "Previous (Left)", 14.0, -1, viewer.at > 0))
        .children(side(
            Icon::ChevronRight,
            "Next (Right)",
            room.0 - 58.0,
            1,
            viewer.at + 1 < viewer.photos.len(),
        ))
}

fn pointer(m: &mut Photos, e: &PointerEvent, tx: &mut Tx) -> bool {
    let Some(viewer) = &mut m.viewer else { return false };
    if let (Some(words), Some(size)) = (&viewer.words, viewer.size()) {
        let (rect, k) = viewer.zoom.place(viewer.stage(&m.window), size, 1. / m.window.scale());
        let p = Point::new((e.local.x - rect.left) / k, (e.local.y - rect.top) / k);
        let index = words.iter().position(|w| w.bounds.inflate(2.).contains(p));
        match e.phase {
            PointerPhase::Hover => return std::mem::replace(&mut viewer.highlighted, index) != index,
            PointerPhase::Down => {
                viewer.selection = index.map(|i| (i, i));
                return true;
            }
            PointerPhase::Move => {
                if let (Some((a, b)), Some(i)) = (viewer.selection, index)
                    && i != b
                {
                    viewer.selection = Some((a, i));
                    return true;
                }
                return false;
            }
            _ => return false,
        }
    }
    match e.phase {
        PointerPhase::Hover => std::mem::take(&mut viewer.keyboard) | viewer.wake(),
        PointerPhase::Down if e.clicks == 2 => {
            viewer.actual(Some(e.local), &m.window);
            m.load_viewer();
            true
        }
        PointerPhase::Move => {
            tx.instant();
            viewer.pan(e.delta.x, e.delta.y, &m.window);
            true
        }
        _ => false,
    }
}

fn wheel(m: &mut Photos, w: &WheelEvent, _: &mut Tx) -> bool {
    let Some(viewer) = &mut m.viewer else { return false };
    viewer.zoom(1.2f32.powf(w.delta), Some(w.local), &m.window);
    m.load_viewer();
    true
}

/// The strip, with the zoom beside it.
fn footer(m: &Photos, viewer: &Viewer) -> El<Photos> {
    let k = viewer.size().map(|size| {
        viewer
            .zoom
            .place(viewer.stage(&m.window), size, 1.0 / m.window.scale())
            .1
            * m.window.scale()
    });
    let percent = k.map_or(String::new(), |k| format!("{:.0}%", k * 100.0));
    let zoom = parts::island(
        row()
            .child(parts::tool(Icon::Remove, "Zoom out (−)", |m: &mut Photos| {
                m.zoom(1.0 / 1.4)
            }))
            .child(
                row()
                    .key("zoom")
                    .w(54.0)
                    .h(28.0)
                    .radius(8.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .role(Role::Button)
                    .label("Fit or full size")
                    .tooltip("Fit or full size (0, 1)")
                    .on_press(|m: &mut Photos| m.actual())
                    .child(text(percent).font(TextRole::Callout).color(token::LABEL)),
            )
            .child(parts::tool(Icon::Add, "Zoom in (+)", |m: &mut Photos| m.zoom(1.4))),
    );
    let looking = parts::island(
        row()
            .child(parts::chosen(
                parts::tool(Icon::Notes, "Select text (T)", Photos::read_text),
                viewer.words.is_some(),
            ))
            .child(parts::tool(
                if viewer.slideshow { Icon::Pause } else { Icon::Play },
                "Slideshow (Space)",
                Photos::slideshow,
            )),
    );
    let whole = m.window.size().0;
    let width = (whole - viewer.beside(whole) - ENDS * 2.0).max(0.0);
    let end = || row().w(ENDS).pad_x(10.0);
    row()
        .align(Align::Center)
        .child(end().child(looking))
        .child(strip(m, viewer, width).w(width).h(CURRENT + 8.0))
        .child(end().justify(Justify::End).children(k.is_some().then_some(zoom)))
}

/// What is around the current picture, which stays in the middle in its own shape.
fn strip(m: &Photos, viewer: &Viewer, width: f32) -> El<Photos> {
    if viewer.photos.len() < 2 {
        return el();
    }
    m.small.tick();
    let scale = m.window.scale();
    let first = viewer.at.saturating_sub(AROUND);
    let last = (viewer.at + AROUND + 1).min(viewer.photos.len());
    let step = SMALL.0 + SMALL_GAP;
    let shape = viewer.photo().map_or(1.0, |photo| m.library.shapes.of(photo));
    let wide = (CURRENT * shape).round().clamp(SMALL.0, CURRENT * 2.0);
    let left = (width - wide) / 2.0 - viewer.at as f32 * step;
    let tiles = (first..last).map(|index| {
        let photo = &viewer.photos[index];
        let here = index == viewer.at;
        let (w, h) = if here { (wide, CURRENT) } else { SMALL };
        // Those behind the current one make room for it.
        let x = index as f32 * step + if index > viewer.at { wide - SMALL.0 } else { 0.0 };
        let mut tile = el()
            .key(format!("strip/{}", photo.path.display()))
            .absolute(x, (CURRENT - h) / 2.0 + 4.0)
            .w(w)
            .h(h)
            .radius(4.0)
            .fill(el::Paint::Theme(|t| t.color.surface.with_alpha(0.6)))
            .role(Role::Button)
            .label(photo.name())
            .selected(here)
            .skip_tab()
            .opacity(if here { 1.0 } else { 0.78 })
            .hovered(|e| e.opacity(1.0))
            .on_press(move |m: &mut Photos| m.show(index));
        if let Small::Ready(image) = m.small.get(&photo.path, ((w * scale).ceil() as u32, (h * scale).ceil() as u32)) {
            tile = tile.child(filled(image, w, h, 4.0));
        }
        tile
    });
    el().clip().child(
        el().key("strip")
            .absolute(left, 0.0)
            .h_full()
            .w(viewer.photos.len() as f32 * step + wide)
            .animate()
            .children(tiles),
    )
}

/// What the file knows, what stands out in it and what is written on it.
fn info(viewer: &Viewer) -> El<Photos> {
    let mut panel = col()
        .key("info")
        .w(INFO)
        .h_full()
        .fill(token::SURFACE)
        .pad_x(16.0)
        .gap(16.0)
        .label("Details")
        .scroll(el::Axis::Vertical)
        // Under the window's buttons.
        .child(el().h(parts::ISLAND + 8.0));
    let Some(photo) = viewer.photo() else { return panel };
    let small = |said: String| text(said).wrap(3).font(TextRole::Footnote).color(token::SECONDARY).selectable();
    let group = |title: &'static str| {
        col().gap(3.0).child(text(title).font(TextRole::Footnote).color(token::TERTIARY).role(Role::Heading).label(title))
    };
    let at = when::local(photo.changed);
    panel = panel.child(
        col()
            .gap(2.0)
            .child(text(photo.name()).wrap(3).font(TextRole::Headline).selectable())
            .child(small(format!("{}, {}", when::date(&at), when::time(&at)))),
    );
    let opened = viewer.current();
    let bytes = files::size(photo.bytes);
    let size = opened.map_or(bytes.clone(), |o| format!("{} × {}, {bytes}", o.size.0, o.size.1));
    let folder = photo.path.parent().unwrap_or(Path::new(""));
    let path = photo.path.clone();
    panel = panel.child(
        group("Picture").child(text(size).selectable()).child(
            small(format!("{} in {}", narrow::kind(&photo.path), short(folder)))
                .key("show-in-folder")
                .role(Role::Button)
                .label("Show in folder")
                .tooltip(format!("Show in {}", folder.display()))
                .on_press(move |m: &mut Photos| m.reveal(path.clone())),
        ),
    );
    if let Some((camera, settings)) = opened.and_then(|o| camera(&o.details)) {
        panel = panel.child(
            group("Camera")
                .child(text(camera).wrap(2).selectable())
                .children((!settings.is_empty()).then(|| small(settings))),
        );
    }
    if let Some(opened) = opened.filter(|o| !o.colors.is_empty()) {
        panel = panel.child(group("Colors").gap(6.0).child(row().gap(4.0).children(opened.colors.iter().map(|rgb| {
            let [r, g, b] = *rgb;
            let code = format!("#{r:02X}{g:02X}{b:02X}");
            let copied = code.clone();
            el().grow(1.0)
                .key(format!("color/{code}"))
                .h(24.0)
                .radius(5.0)
                .fill(Rgba::new(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0))
                .role(Role::Button)
                .label(format!("Copy {code}"))
                .tooltip(format!("Copy {code}"))
                .on_press(move |m: &mut Photos| m.copy_words(copied.clone()))
        }))));
    }
    if let Some((_, words)) = viewer.inside.as_ref().filter(|(path, words)| *path == photo.path && !words.is_empty()) {
        let copied = words.clone();
        panel = panel.child(
            group("Words inside")
                .gap(6.0)
                .child(
                    col().fill(token::FILL).radius(7.0).pad_x(10.0).pad_y(8.0).child(
                        text(words.clone()).font(TextRole::Callout).wrap(WORDS).selectable(),
                    ),
                )
                .child(
                    row().child(
                        Button::new("Copy")
                            .key("copy-words")
                            .kind(ButtonKind::Gray)
                            .on_press(move |m: &mut Photos| m.copy_words(copied.clone()))
                            .build(),
                    ),
                ),
        );
    }
    panel.child(el().h(8.0))
}

/// Lines of a picture's words in the details; the rest can still be copied.
const WORDS: usize = 12;

/// The end of a folder's path, as far as it says something: "Pictures › Trips".
fn short(folder: &Path) -> String {
    let mut parts: Vec<_> = folder.iter().rev().take(2).map(|part| part.to_string_lossy()).collect();
    parts.retain(|part| part != "\\");
    parts.reverse();
    parts.join(" › ")
}

/// What took it, and how: "ƒ/1.8 · 1/120 s · ISO 64 · 24 mm".
fn camera(d: &Details) -> Option<(String, String)> {
    let exposure = d.exposure.filter(|s| *s > 0.0).map(|s| {
        if s < 0.5 {
            format!("1/{:.0} s", 1.0 / s)
        } else {
            format!("{s:.1} s")
        }
    });
    let settings: Vec<String> = [
        d.aperture.map(|f| format!("ƒ/{f:.1}")),
        exposure,
        d.iso.map(|iso| format!("ISO {iso}")),
        d.focal.map(|mm| format!("{mm:.0} mm")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if d.camera.is_none() && settings.is_empty() {
        return None;
    }
    Some((
        d.camera.clone().unwrap_or_else(|| "Camera".into()),
        settings.join(" · "),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: (f32, f32) = (1000.0, 600.0);
    const SIZE: (f32, f32) = (4000.0, 3000.0);

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_and_out_ends_at_the_fit() {
        let mut zoom = Zoom::default();
        let (rect, fit) = zoom.place(STAGE, SIZE, 1.0);
        assert!(rect.top >= MARGIN - 0.01 && (rect.center().x - 500.0).abs() < 0.01);
        let at = Point::new(620.0, 250.0);
        let under = |zoom: Zoom| {
            let (rect, k) = zoom.place(STAGE, SIZE, 1.0);
            ((at.x - rect.left) / k, (at.y - rect.top) / k)
        };
        let before = under(zoom);
        for _ in 0..5 {
            let k = zoom.place(STAGE, SIZE, 1.0).1;
            zoom.go(k * 1.5, at, STAGE, SIZE, 1.0);
        }
        let after = under(zoom);
        assert!(
            (before.0 - after.0).abs() < 1.0 && (before.1 - after.1).abs() < 1.0,
            "{before:?} {after:?}"
        );
        zoom.go(0.0001, at, STAGE, SIZE, 1.0);
        assert_eq!(zoom, Zoom::default());
        assert_eq!(zoom.place(STAGE, SIZE, 1.0).1, fit);
        // Small pictures are never enlarged to fit.
        assert_eq!(Zoom::fit(STAGE, (32.0, 32.0), 0.5), 0.5);
    }

    #[test]
    fn a_picture_never_leaves_a_gap_at_the_edge_and_drags_back_at_once() {
        let mut zoom = Zoom::default();
        zoom.go(1.0, Point::new(0.0, 0.0), STAGE, SIZE, 1.0);
        zoom.middle = (-9000.0, 9000.0);
        zoom.settle(STAGE, SIZE, 1.0);
        let (rect, _) = zoom.place(STAGE, SIZE, 1.0);
        assert_eq!((rect.left, rect.bottom), (0.0, 600.0));
        zoom.middle.0 += 10.0;
        assert_eq!(zoom.place(STAGE, SIZE, 1.0).0.left, -10.0);
    }

    #[test]
    fn deleting_moves_on_to_the_next_picture() {
        let photo = |name: &str| Photo {
            path: name.into(),
            changed: std::time::SystemTime::UNIX_EPOCH,
            bytes: 0,
        };
        let mut viewer = Viewer::new(["a", "b", "c"].map(photo).into(), 1, true);
        assert!(viewer.remove(Path::new("b")));
        assert_eq!(viewer.photo().unwrap().name(), "c");
        assert!(viewer.remove(Path::new("c")));
        assert_eq!(viewer.photo().unwrap().name(), "a");
        assert!(!viewer.remove(Path::new("a")));
        let details = Details {
            exposure: Some(1.0 / 120.0),
            iso: Some(64),
            ..Details::default()
        };
        assert_eq!(camera(&details), Some(("Camera".into(), "1/120 s · ISO 64".into())));
        assert_eq!(camera(&Details::default()), None);
    }
}
