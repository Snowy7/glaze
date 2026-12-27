//! The board: drawing over the live screen, or over a white or a dark page. A clear window over
//! one display has the keyboard all the while; a small bar before it, which never takes it, has
//! the tools. Both are views of one [`Core`].
use crate::board_store::{Backdrop, Boards, Leaf, MOST};
use anyhow::{Context, Result};
use glaze_app::{
    Model, Overlay, Place, Window,
    glaze_ui::{
        Cursor, Event, Point, ShadowLevel, SurfaceId, TextRole,
        el::{self, Align, El, Handled, Justify, KeyCode, PointerEvent, PointerPhase, Tx, col, el, row, text, token},
        icons::Icon,
    },
    icons,
    marks::Paper,
    pad::{Pad, Page, Sheet, Tool, button},
    parts,
};
use glaze_desktop::{Monitor, monitor_infos};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        GWLP_HWNDPARENT, GetForegroundWindow, GetSystemMetrics, IsWindow, SM_CMONITORS, SM_CXSCREEN, SM_CXVIRTUALSCREEN,
        SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetForegroundWindow,
        SetWindowDisplayAffinity, SetWindowLongPtrW, WDA_EXCLUDEFROMCAPTURE,
    },
};

/// The bar's window, in design pixels: three rows of tools, and room for shadows and tooltips.
const WIDE: f32 = 640.0;
const HIGH: f32 = 196.0;
const AIR: f32 = 14.0;
/// A medium line.
const LINE: f32 = 3.0;
/// How long the hand rests before the drawing is written down.
const REST: Duration = Duration::from_millis(800);

/// What the board asks of the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Close,
    /// A picture of the display with what is drawn on it.
    Picture,
    NextDisplay,
}

/// What both windows show.
struct Core {
    boards: Boards,
    pad: Pad,
    /// The display it is on, in its pixels, and a design pixel there.
    size: (f32, f32),
    scale: f32,
    displays: usize,
    /// Clicks go to what is under the drawing.
    through: bool,
    /// Pictures can be taken: a recording has the screen otherwise.
    pictures: bool,
    /// Only what is drawn shows: a picture is being taken.
    clean: bool,
    /// The bar is in the hand.
    moving: bool,
    ask: Option<Ask>,
    /// Counts what the other window has to show, too.
    version: usize,
    /// When something was changed that isn't written down yet.
    changed: Option<Instant>,
}

impl Core {
    fn new(boards: Boards) -> Self {
        Self {
            boards,
            pad: Pad::new(Tool::Pen, false, LINE, 1.0),
            size: (1.0, 1.0),
            scale: 1.0,
            displays: 1,
            through: false,
            pictures: true,
            clean: false,
            moving: false,
            ask: None,
            version: 0,
            changed: None,
        }
    }
    fn leaf(&self) -> &Leaf {
        &self.boards.pages[self.boards.at]
    }
    /// Where the page's corner is on the display, and how large its pixels are there: a page begun
    /// on another display is shown whole.
    fn lies(&self) -> (Point, f32) {
        let (w, h) = self.leaf().size;
        if w < 1.0 || h < 1.0 {
            return (Point::new(0.0, 0.0), 1.0);
        }
        let k = (self.size.0 / w).min(self.size.1 / h);
        (Point::new((self.size.0 - w * k) / 2.0, (self.size.1 - h * k) / 2.0), k)
    }
    /// Another page is open, or it is on another display.
    fn fit(&mut self) {
        let size = self.size;
        let leaf = &mut self.boards.pages[self.boards.at];
        if leaf.page.marks.is_empty() {
            leaf.size = size;
        }
        let k = self.lies().1;
        self.pad.fit(LINE * self.scale / k, self.scale / k);
    }
    /// The tools' buttons, keys and the pointer all come through here.
    fn draw<R>(&mut self, change: impl FnOnce(&mut Pad, &mut Page) -> R) -> R {
        let result = change(&mut self.pad, &mut self.boards.pages[self.boards.at].page);
        self.touched();
        result
    }
    fn touched(&mut self) {
        self.version += 1;
        self.changed = Some(Instant::now());
    }
    fn undo(&mut self, back: bool) {
        self.draw(|pad, page| {
            pad.finish_text(page);
            if page.undo(back) {
                pad.let_go();
            }
        });
    }
    fn turn(&mut self, by: isize) {
        let to = self.boards.at.saturating_add_signed(by).min(self.boards.pages.len() - 1);
        self.draw(|pad, page| {
            pad.finish_text(page);
            pad.let_go();
        });
        self.boards.at = to;
        self.fit();
    }
    fn add(&mut self) {
        if self.boards.pages.len() < MOST {
            self.boards.pages.insert(self.boards.at + 1, Leaf::default());
            self.turn(1);
        }
    }
    fn clear(&mut self) {
        self.draw(|pad, page| {
            pad.let_go();
            let before = std::mem::take(&mut page.marks);
            page.keep(before);
        });
    }
    fn change_backdrop(&mut self) {
        self.boards.backdrop = self.boards.backdrop.next();
        self.touched();
    }
    /// Takes the open page away, while there are others.
    fn remove(&mut self) {
        if self.boards.pages.len() > 1 {
            self.boards.pages.remove(self.boards.at);
            self.boards.at = self.boards.at.min(self.boards.pages.len() - 1);
            self.pad.let_go();
            self.fit();
            self.touched();
        }
    }
    fn go_through(&mut self, through: bool) {
        self.draw(|pad, page| {
            pad.finish_text(page);
            pad.let_go();
        });
        self.through = through;
    }

    fn key(&mut self, key: KeyCode, tx: &Tx) -> bool {
        let mods = tx.modifiers();
        if !self.pad.is_typing() {
            let is = |letter| key == KeyCode::of(letter);
            let mut known = true;
            match key {
                KeyCode::PAGE_UP => self.turn(-1),
                KeyCode::PAGE_DOWN => self.turn(1),
                _ if mods.ctrl && is('Z') => self.undo(!mods.shift),
                _ if mods.ctrl && is('Y') => self.undo(false),
                _ if mods.ctrl && (is('C') || is('S')) => self.ask = Some(Ask::Picture),
                _ if !mods.ctrl && is('G') => self.change_backdrop(),
                _ if !mods.ctrl && is('M') => self.ask = Some(Ask::NextDisplay),
                _ => known = false,
            }
            if known {
                return true;
            }
        }
        if self.draw(|pad, page| pad.key(page, key, mods)) {
            return true;
        }
        if key == KeyCode::ESCAPE {
            self.ask = Some(Ask::Close);
        }
        key == KeyCode::ESCAPE
    }
}

/// The window drawn on.
pub struct Canvas {
    window: Window,
    core: Rc<RefCell<Core>>,
}

impl Canvas {
    fn pointer(&mut self, e: &PointerEvent, tx: &mut Tx) -> bool {
        tx.instant();
        let mut core = self.core.borrow_mut();
        let (origin, k) = core.lies();
        let at = Point::new((e.at.x * core.scale - origin.x) / k, (e.at.y * core.scale - origin.y) / k);
        // The bar shows nothing of a line that is still being drawn.
        if matches!(e.phase, PointerPhase::Hover | PointerPhase::Move) {
            let Core { pad, boards, .. } = &mut *core;
            return pad.pointer(&mut boards.pages[boards.at].page, e, at, tx);
        }
        core.draw(|pad, page| pad.pointer(page, e, at, tx))
    }
}

impl Model for Canvas {
    type Message = ();
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, (): ()) {}

    fn view(&self) -> El<Self> {
        let core = self.core.borrow();
        let (origin, k) = core.lies();
        let leaf = core.leaf();
        let paper = Paper { picture: None, full: leaf.size, origin, k };
        let mut ops = core.pad.draw(&leaf.page.marks, &paper);
        let mut ground = core.boards.backdrop.colour();
        if !core.clean {
            ops.extend(core.pad.draw_chosen(&leaf.page.marks, &paper, core.scale));
            // Where a window is quite clear, Windows gives clicks to what is under it.
            ground.a = ground.a.max(2.0 / 255.0);
        }
        let field = core.pad.field(
            |m: &mut Self, change| m.core.borrow_mut().draw(|pad, page| change(pad, page)),
            (origin.x / core.scale, origin.y / core.scale),
            k / core.scale,
        );
        el().key("board")
            .w_full()
            .h_full()
            .label("Board")
            .focus_ring(false)
            .cursor(core.pad.cursor())
            .on_pointer(Self::pointer)
            .on_wheel(|m: &mut Self, e, _| m.core.borrow_mut().draw(|pad, page| pad.wheel(page, e.delta)))
            .on_key(|m: &mut Self, key, tx| if m.core.borrow_mut().key(key, tx) { Handled::Yes } else { Handled::No })
            .child(
                el::paint(move |f, rect, _| {
                    f.fill(rect, 0.0, ground);
                    ops.iter().for_each(|op| f.push(op.clone()));
                })
                .absolute(0.0, 0.0)
                .w_full()
                .h_full(),
            )
            .children(field)
    }
}

/// The window with the tools.
pub struct Bar {
    window: Window,
    core: Rc<RefCell<Core>>,
}

impl Bar {
    fn act(change: impl Fn(&mut Core) + 'static) -> impl Fn(&mut Self) + 'static {
        move |m| change(&mut m.core.borrow_mut())
    }
    fn grip() -> El<Self> {
        el().key("grip")
            .w(18.0)
            .h(30.0)
            .align(Align::Center)
            .justify(Justify::Center)
            .cursor(Cursor::Move)
            .label("Move the bar")
            .on_pointer(|m: &mut Self, e, _| {
                m.core.borrow_mut().moving = matches!(e.phase, PointerPhase::Down | PointerPhase::Move);
                true
            })
            .child(el::icon(icons::GRIP).size(14.0).color(token::SECONDARY))
    }
}

impl Model for Bar {
    type Message = ();
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, (): ()) {}

    fn view(&self) -> El<Self> {
        let core = self.core.borrow();
        let tool = |key: &'static str, icon: Icon, hint: String| button(key, hint, false, el::icon(icon).size(16.0));
        let close = tool("close", Icon::Close, "Close (Esc). The drawing stays for next time".into())
            .on_press(Self::act(|core| core.ask = Some(Ask::Close)));
        let line = || row().w_full().gap(2.0).align(Align::Center);
        let panel = if core.through {
            col().child(
                line()
                    .child(Self::grip())
                    .child(text("Clicks go through").font(TextRole::Callout).color(token::SECONDARY).pad_x(4.0))
                    .child(
                        row()
                            .key("draw")
                            .h(30.0)
                            .pad_x(10.0)
                            .gap(6.0)
                            .radius(8.0)
                            .align(Align::Center)
                            .role(glaze_app::glaze_ui::Role::Button)
                            .label("Draw again")
                            .fill(token::FILL)
                            .on_press(Self::act(|core| core.go_through(false)))
                            .child(el::icon(Icon::Edit).size(15.0))
                            .child(text("Draw again").font(TextRole::Callout)),
                    )
                    .child(close),
            )
        } else {
            let (marks, pages, at) = (&core.leaf().page.marks, core.boards.pages.len(), core.boards.at);
            let pad = |m: &mut Self, change: &mut dyn FnMut(&mut Pad, &mut dyn Sheet)| {
                m.core.borrow_mut().draw(|pad, page| change(pad, page));
            };
            let undo = |key, icon, hint: &str, back: bool| {
                let can = core.leaf().page.can_undo(back);
                parts::enabled(tool(key, icon, hint.into()).on_press(Self::act(move |core| core.undo(back))), can)
            };
            let page = |key, icon, hint: &str, by: isize, can: bool| {
                let turn = tool(key, icon, hint.into()).w(24.0).on_press(Self::act(move |core| core.turn(by)));
                parts::enabled(turn, can)
            };
            let turning = (pages > 1).then(|| {
                row()
                    .align(Align::Center)
                    .child(page("before", Icon::ChevronLeft, "The page before (Page Up)", -1, at > 0))
                    .child(text(format!("{} / {pages}", at + 1)).font(TextRole::Callout).color(token::SECONDARY))
                    .child(page("after", Icon::ChevronRight, "The next page (Page Down)", 1, at + 1 < pages))
            });
            let first = line()
                .child(Self::grip())
                .children(core.pad.tools(pad))
                .child(parts::rule())
                .child(undo("undo", Icon::Undo, "Undo (Ctrl+Z)", true))
                .child(undo("redo", icons::TURN_RIGHT, "Redo (Ctrl+Y)", false))
                .child(el().grow(1.0))
                .children(turning)
                .children((pages < MOST).then(|| {
                    tool("add", Icon::Add, "Another page".into()).on_press(Self::act(Core::add))
                }))
                .child(parts::rule())
                .child(
                    tool("through", icons::THROUGH, "Let clicks through, and keep the drawing (Tab)".into())
                        .on_press(Self::act(|core| core.go_through(true))),
                )
                .children(core.pictures.then(|| {
                    tool("picture", Icon::Camera, "Take a picture of it (Ctrl+C)".into())
                        .on_press(Self::act(|core| core.ask = Some(Ask::Picture)))
                }))
                .child(close);
            let ground = core.boards.backdrop;
            let swatch = el().size(16.0).radius(4.0).border(1.5, token::LABEL).fill(ground.colour());
            let behind = button("behind", format!("Behind it: {} (G)", ground.name()), false, swatch).on_press(Self::act(Core::change_backdrop));
            let empty = marks.is_empty();
            let clear = if empty && pages > 1 {
                tool("clear", Icon::Delete, "Take this page away".into()).on_press(Self::act(Core::remove))
            } else {
                parts::enabled(
                    tool("clear", Icon::Delete, "Clear the page".into()).on_press(Self::act(Core::clear)),
                    !empty,
                )
            };
            let display = (core.displays > 1).then(|| {
                tool("display", Icon::Desktop, "To the next display (M)".into())
                    .on_press(Self::act(|core| core.ask = Some(Ask::NextDisplay)))
            });
            // Colours and thicknesses are always there; what only some marks have comes below.
            let (always, some): (Vec<_>, Vec<_>) = core
                .pad
                .options(marks, pad)
                .into_iter()
                .partition(|group| matches!(group.name, "Color" | "Thickness" | "Size"));
            let groups = |groups: Vec<glaze_app::pad::Group<Self>>| {
                groups.into_iter().map(|group| row().gap(2.0).align(Align::Center).children(group.items).child(parts::rule()))
            };
            let second = line()
                .pad_x(4.0)
                .children(groups(always))
                .child(el().grow(1.0))
                .child(behind)
                .child(clear)
                .children(display);
            let third = (!some.is_empty()).then(|| line().pad_x(4.0).children(groups(some)));
            col().w_full().gap(4.0).child(first).child(second).children(third)
        };
        let panel = panel
            .key("panel")
            .pad(6.0)
            .radius(14.0)
            .fill(el::Paint::Theme(|t| t.color.elevated.with_alpha(1.0)))
            .shadow_level(ShadowLevel::Popover)
            .cursor(Cursor::Arrow)
            .on_pointer(|_, _, _| true);
        col().pad(AIR).align(Align::Center).child(panel)
    }
}

pub struct Board {
    canvas: Overlay<Canvas>,
    bar: Overlay<Bar>,
    core: Rc<RefCell<Core>>,
    display: Monitor,
    bar_at: Place,
    /// How far from the bar's corner it was taken.
    held: Option<(i32, i32)>,
    /// The displays as they were last seen, and what of the core was last shown.
    desk: [i32; 7],
    seen: usize,
    through: bool,
    /// The window that had the keyboard before.
    before: HWND,
    path: PathBuf,
}

impl Board {
    /// Opens it on the display with its corner at `on`, else on the one the pointer is on.
    pub fn open(on: Option<(i32, i32)>) -> Result<Self> {
        let displays = monitor_infos();
        let at = on.unwrap_or_else(crate::screen::pointer);
        let display = displays.iter().find(|d| holds(d, at)).or(displays.first()).context("There is no display")?.clone();
        let path = glaze_bars::files::local("boards.json")?;
        let core = Rc::new(RefCell::new(Core::new(Boards::read(&path))));
        let (whole, bar_at) = settle(&mut core.borrow_mut(), &display, displays.len());
        // SAFETY: a query.
        let before = unsafe { GetForegroundWindow() };
        let canvas = Overlay::new("Board", true, Canvas { window: Window::default(), core: core.clone() }, whole)?;
        let bar = Overlay::new("Board tools", false, Bar { window: Window::default(), core: core.clone() }, bar_at)?;
        // SAFETY: both are this thread's own windows. An owned window is always before its owner,
        // and what is captured of the screen has the drawing without the tools.
        unsafe {
            SetWindowLongPtrW(bar.hwnd(), GWLP_HWNDPARENT, canvas.hwnd().0 as isize);
            if let Err(error) = SetWindowDisplayAffinity(bar.hwnd(), WDA_EXCLUDEFROMCAPTURE) {
                log::warn!("the board's tools will be in pictures: {error}");
            }
        }
        Ok(Self { canvas, bar, core, display, bar_at, held: None, desk: desk(), seen: 0, through: false, before, path })
    }

    pub fn owns(&self, id: SurfaceId) -> bool {
        [self.canvas.id(), self.bar.id()].contains(&id)
    }
    pub fn input(&mut self, id: SurfaceId, event: &Event) {
        if matches!(event, Event::Close) {
            self.core.borrow_mut().ask = Some(Ask::Close);
        } else if id == self.bar.id() {
            self.bar.handle(event);
        } else if matches!(event, Event::Key(vk) if KeyCode(*vk) == KeyCode::TAB) {
            // Not a key for the view, where Tab goes from field to field.
            self.core.borrow_mut().go_through(true);
        } else {
            self.canvas.handle(event);
        }
    }
    /// Its shortcut again: back to drawing where clicks go through, else it closes. Says whether it
    /// stays.
    pub fn again(&mut self) -> bool {
        let through = self.core.borrow().through;
        if through {
            self.draw();
        }
        through
    }
    pub fn draw(&mut self) {
        self.core.borrow_mut().go_through(false);
    }
    /// Gives it the keyboard back, after something else had the screen.
    pub fn focus(&self) {
        if !self.through {
            self.canvas.focus();
        }
    }
    /// While a recording runs there are no pictures.
    pub fn pictures(&mut self, on: bool) {
        let mut core = self.core.borrow_mut();
        if core.pictures != on {
            core.pictures = on;
            core.version += 1;
        }
    }
    /// Only the drawing itself, for a picture of the screen.
    pub fn clean(&mut self, clean: bool) -> Result<()> {
        self.core.borrow_mut().clean = clean;
        self.canvas.update(|_| {});
        self.canvas.frame().map(drop)
    }
    /// Whether it is on the display that has this point of the desktop.
    pub fn is_on(&self, at: (i32, i32)) -> bool {
        holds(&self.display, at)
    }
    /// The display it is on.
    pub fn display(&self) -> &Monitor {
        &self.display
    }

    fn go(&mut self, displays: &[Monitor], to: Monitor) -> Result<()> {
        let (whole, bar_at) = settle(&mut self.core.borrow_mut(), &to, displays.len());
        (self.display, self.bar_at) = (to, bar_at);
        self.canvas.place(whole)?;
        self.bar.place(bar_at)
    }
    fn write(&mut self) {
        if self.core.borrow_mut().changed.take().is_some()
            && let Err(error) = self.core.borrow().boards.write(&self.path)
        {
            log::warn!("keeping the board: {error:#}");
        }
    }

    /// Draws both. Returns when to look again, and what the process is to do.
    pub fn step(&mut self) -> Result<(Option<Instant>, Option<Ask>)> {
        // A display came, went, or has another size.
        let desk = desk();
        if desk != self.desk {
            self.desk = desk;
            let displays = monitor_infos();
            let same = displays.iter().find(|d| d.device == self.display.device);
            if let Some(to) = same.or(displays.iter().find(|d| d.primary)).or(displays.first()).cloned() {
                self.go(&displays, to)?;
            }
        }
        let mut wake = [self.canvas.frame()?, self.bar.frame()?];
        let version = self.core.borrow().version;
        if version != self.seen {
            self.seen = version;
            self.canvas.update(|_| {});
            self.bar.update(|_| {});
            wake = [self.canvas.frame()?, self.bar.frame()?];
        }
        if self.core.borrow().moving {
            let (x, y) = crate::screen::pointer();
            let (dx, dy) = *self.held.get_or_insert((x - self.bar_at.at.0, y - self.bar_at.at.1));
            self.bar_at.at = inside(&self.display, self.bar_at, (x - dx, y - dy));
            self.bar.place(self.bar_at)?;
        } else {
            self.held = None;
        }
        let through = self.core.borrow().through;
        if through != std::mem::replace(&mut self.through, through) {
            self.canvas.click_through(through);
            if !through {
                self.canvas.focus();
            } else {
                // SAFETY: a window that is gone is left alone.
                unsafe {
                    if IsWindow(Some(self.before)).as_bool() {
                        let _ = SetForegroundWindow(self.before);
                    }
                }
            }
        }
        // Written down once the hand rests: not in the middle of a line.
        let (changed, held) = (self.core.borrow().changed, self.core.borrow().pad.is_held());
        let write_at = changed.filter(|_| !held).map(|at| at + REST);
        if write_at.is_some_and(|at| at <= Instant::now()) {
            self.write();
        }
        let ask = self.core.borrow_mut().ask.take();
        if ask == Some(Ask::NextDisplay) {
            let displays = monitor_infos();
            let now = displays.iter().position(|d| d.device == self.display.device).unwrap_or(0);
            if displays.len() > 1 {
                let to = displays[(now + 1) % displays.len()].clone();
                self.go(&displays, to)?;
            }
            return Ok((Some(Instant::now()), None));
        }
        let wake = wake.into_iter().flatten().chain(write_at.filter(|at| *at > Instant::now())).min();
        Ok((wake, ask))
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        self.core.borrow_mut().draw(|pad, page| pad.finish_text(page));
        self.write();
    }
}

fn holds(display: &Monitor, (x, y): (i32, i32)) -> bool {
    let r = display.rect;
    (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y)
}

/// Fits the drawing to a display. Where both windows go there.
fn settle(core: &mut Core, display: &Monitor, displays: usize) -> (Place, Place) {
    let (rect, scale) = (display.rect, display.dpi as f32 / 96.0);
    (core.size, core.scale, core.displays) = ((rect.width as f32, rect.height as f32), scale, displays);
    core.draw(|pad, page| {
        pad.finish_text(page);
        pad.let_go();
    });
    core.changed = None;
    core.fit();
    let whole = Place { at: (rect.x, rect.y), size: (rect.width as u32, rect.height as u32), scale };
    let size = ((WIDE * scale).min(rect.width as f32) as u32, (HIGH * scale) as u32);
    let at = (display.work.x + (display.work.width - size.0 as i32) / 2, display.work.y);
    (whole, Place { at, size, scale })
}

/// Where the bar's window can be so that the bar stays on the display.
fn inside(display: &Monitor, bar: Place, (x, y): (i32, i32)) -> (i32, i32) {
    let (r, air) = (display.rect, (AIR * bar.scale) as i32);
    let one = (56.0 * bar.scale) as i32;
    let (least, most) = (r.x - air, r.x + r.width - bar.size.0 as i32 + air);
    (x.clamp(least, most.max(least)), y.clamp(r.y - air, r.y + r.height - one))
}

/// What changes when displays do.
fn desk() -> [i32; 7] {
    [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_CXSCREEN, SM_CYSCREEN, SM_CMONITORS]
        // SAFETY: queries.
        .map(|which| unsafe { GetSystemMetrics(which) })
}

/// The canvas or the bar with some marks, without a screen under them.
fn sample(size: (f32, f32)) -> Rc<RefCell<Core>> {
    let mut core = Core::new(Boards { backdrop: Backdrop::White, ..Boards::default() });
    (core.size, core.displays) = (size, 2);
    core.fit();
    core.boards.pages.push(Leaf::default());
    core.draw(|pad, page| {
        let area = glaze_app::glaze_ui::Rect::new(0.0, 0.0, size.0, size.1);
        page.marks = glaze_app::pad::samples(area.inflate(-size.1 * 0.1), 1.0);
        pad.choose_last(&page.marks);
    });
    Rc::new(RefCell::new(core))
}
pub const BAR: (f32, f32) = (WIDE, HIGH);
pub fn sample_canvas(size: (f32, f32)) -> Canvas {
    Canvas { window: Window::default(), core: sample(size) }
}
pub fn sample_bar(through: bool) -> Bar {
    let core = sample((1280.0, 720.0));
    core.borrow_mut().through = through;
    Bar { window: Window::default(), core }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glaze_app::glaze_ui::{Button, Pointer, Rect, el::Runtime};

    fn monitor(device: &str, rect: (i32, i32, i32, i32), dpi: u32) -> Monitor {
        let rect = glaze_desktop::Rect { x: rect.0, y: rect.1, width: rect.2, height: rect.3 };
        Monitor { device: device.into(), rect, work: rect, dpi, primary: true }
    }

    #[test]
    fn a_page_is_shown_whole_on_a_display_of_another_size() {
        let mut core = Core::new(Boards::default());
        settle(&mut core, &monitor("a", (0, 0, 2000, 1000), 96), 2);
        assert_eq!(core.lies(), (Point::new(0.0, 0.0), 1.0));
        core.draw(|_, page| page.marks = glaze_app::pad::samples(Rect::new(0.0, 0.0, 2000.0, 1000.0), 1.0));
        settle(&mut core, &monitor("b", (2000, 0, 1000, 1000), 96), 2);
        assert_eq!(core.lies(), (Point::new(0.0, 250.0), 0.5));
        // A new page has all of the display it is begun on.
        core.add();
        assert_eq!((core.lies().1, core.boards.at, core.leaf().size), (1.0, 1, (1000.0, 1000.0)));
        core.remove();
        assert_eq!((core.boards.pages.len(), core.leaf().page.marks.len()), (1, 8));
        core.clear();
        assert!(core.leaf().page.marks.is_empty());
        core.undo(true);
        assert_eq!(core.leaf().page.marks.len(), 8);
    }

    #[test]
    fn a_line_is_drawn_and_the_bar_fits_its_window() {
        let size = (1000.0, 700.0);
        let core = sample(size);
        core.borrow_mut().draw(|pad, _| pad.let_go());
        let place = |size: (f32, f32)| Place { at: (-30000, -30000), size: (size.0 as u32, size.1 as u32), scale: 1.0 };
        let canvas = Canvas { window: Window::default(), core: core.clone() };
        let mut canvas = Overlay::new("Board test", false, canvas, place(size)).unwrap();
        let at = |x: f32, y: f32| Pointer { at: Point::new(x, y), screen: (x as i32 - 30000, y as i32 - 30000) };
        let had = core.borrow().leaf().page.marks.len();
        for event in [
            Event::Move(at(20.0, 20.0)),
            Event::Press(at(20.0, 20.0), Button::Left),
            Event::Move(at(60.0, 40.0)),
            Event::Release(at(90.0, 30.0), Button::Left),
        ] {
            canvas.handle(&event);
            canvas.frame().unwrap();
        }
        assert_eq!(core.borrow().leaf().page.marks.len(), had + 1);
        // Everything of the bar is inside its window, also with all it can have.
        for through in [false, true] {
            let mut bar =
                Runtime::new(sample_bar(through), Bar::view, glaze_app::look::load(None), (WIDE as u32, HIGH as u32), 1.0)
                    .unwrap();
            bar.frame(Duration::ZERO);
            let panel = bar.find("panel").expect("the panel");
            assert!(panel.left >= 0.0 && panel.right <= WIDE && panel.bottom <= HIGH - 30.0, "{panel:?}");
        }
    }
}
