//! A pinned picture and its independently clickable way back from click-through.
use anyhow::Result;
use glaze_app::{
    Model, Overlay, Place, Window,
    glaze_ui::{
        Button, Cursor, Event, Image, ShadowLevel, SurfaceId,
        el::{self, El, Handled, KeyCode, PointerPhase, token},
        icons::Icon,
        screen_at,
    },
    kit::{Menu, MenuItem},
};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Copy)]
pub enum Action {
    Copy,
    Save,
    Through,
    Close,
}

pub struct Pin {
    window: Window,
    pub image: Arc<Image>,
    zoom: f32,
    limit: f32,
    opacity: f32,
    menu: Option<(f32, f32)>,
    action: Option<Action>,
    shift: (i32, i32),
    note: Option<String>,
}

const PAD: f32 = 18.;
impl Pin {
    pub fn new(image: Arc<Image>) -> Self {
        let zoom = (520. / image.width as f32).min(360. / image.height as f32).min(1.);
        Self {
            image,
            zoom,
            limit: 4.,
            window: Window::default(),
            opacity: 1.,
            menu: None,
            action: None,
            shift: (0, 0),
            note: None,
        }
    }

    fn size(&self, scale: f32) -> (u32, u32) {
        let length = |n: u32| (n as f32 * self.zoom + 2. * PAD * scale).round() as u32;
        (
            length(self.image.width).max((250. * scale) as u32),
            length(self.image.height).max((248. * scale) as u32),
        )
    }
}

impl Model for Pin {
    type Message = ();
    fn message(&mut self, _: ()) {}
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn view(&self) -> El<Self> {
        let act = |title, glyph, action| {
            MenuItem::new(title)
                .icon(glyph)
                .on_press(move |p: &mut Pin| p.action = Some(action))
        };
        let menu = Menu::new()
            .item(act("Copy", Icon::Copy, Action::Copy))
            .item(act("Save a copy", Icon::Download, Action::Save))
            .item(
                MenuItem::new("Actual size")
                    .icon(Icon::Resize)
                    .on_press(|p: &mut Pin| p.zoom = p.limit.min(1.)),
            )
            .item(act("Click through", Icon::Pointer, Action::Through))
            .item(act("Close", Icon::Close, Action::Close).shortcut("Esc"))
            .on_dismiss(|p: &mut Pin| p.menu = None);
        let scale = self.window.scale().max(1.);
        let (width, height) = self.window.size();
        let w = self.image.width as f32 * self.zoom / scale;
        let h = self.image.height as f32 * self.zoom / scale;
        el::el()
            .on_key(|p: &mut Pin, k, _| {
                match k {
                    KeyCode::ESCAPE if p.menu.is_none() => p.action = Some(Action::Close),
                    KeyCode::LEFT => p.shift.0 -= 1,
                    KeyCode::RIGHT => p.shift.0 += 1,
                    KeyCode::UP => p.shift.1 -= 1,
                    KeyCode::DOWN => p.shift.1 += 1,
                    _ => return Handled::No,
                }
                Handled::Yes
            })
            .child(
                el::image(self.image.clone())
                    .key("pin")
                    .w(w)
                    .h(h)
                    .absolute((width - w) / 2., (height - h) / 2.)
                    .cursor(Cursor::Move)
                    .shadow_level(ShadowLevel::Raised)
                    .opacity(self.opacity)
                    .tooltip("Drag to move · Wheel to resize · Ctrl+wheel for opacity")
                    .on_pointer(|p: &mut Pin, e, _| {
                        if e.phase != PointerPhase::Down {
                            return false;
                        }
                        match e.button {
                            Button::Middle => p.action = Some(Action::Close),
                            Button::Right => p.menu = Some((e.at.x, e.at.y)),
                            _ => return false,
                        }
                        true
                    })
                    .on_context_menu(|p, x, y| p.menu = Some((x, y)))
                    .on_wheel(|p, e, _| {
                        if e.mods.ctrl {
                            p.opacity = (p.opacity + e.delta * 0.08).clamp(0.12, 1.);
                        } else {
                            p.zoom = (p.zoom * 1.12_f32.powf(e.delta)).clamp(0.02, p.limit);
                        }
                        true
                    }),
            )
            .overlay(self.menu.map(|(x, y)| menu.overlay().at(x, y)))
            .children(self.note.as_ref().map(|line| {
                el::text(line.clone())
                    .absolute(18., 18.)
                    .color(token::LABEL)
                    .fill(token::SURFACE)
                    .pad(8.)
                    .radius(8.)
                    .on_timeout(std::time::Duration::from_secs(4), |p: &mut Pin| p.note = None)
            }))
    }
}

#[derive(Default)]
struct Restore(Window, bool);
impl Model for Restore {
    type Message = ();
    fn message(&mut self, _: ()) {}
    fn window(&mut self) -> &mut Window {
        &mut self.0
    }
    fn view(&self) -> El<Self> {
        glaze_app::kit::Button::new("Unlock picture")
            .icon(Icon::Lock)
            .on_press(|m: &mut Self| m.1 = true)
            .build()
            .fill(token::SURFACE)
            .radius(10.)
    }
}

pub struct Floating {
    pub id: usize,
    pub pane: Overlay<Pin>,
    restore: Option<Overlay<Restore>>,
    place: Place,
    grab: Option<(i32, i32)>,
    pub busy: bool,
    pub closed: bool,
}

impl Floating {
    pub fn new(id: usize, image: Arc<Image>, mut place: Place) -> Result<Self> {
        let mut pin = Pin::new(image);
        let (l, t, r, b) = screen_at(place.at.0, place.at.1).work;
        // Bound layered window memory. Actual size may extend beyond the monitor.
        pin.limit = (4096. / pin.image.width.max(pin.image.height) as f32).clamp(0.02, 4.);
        pin.zoom = (pin.zoom * place.scale).min(pin.limit);
        place.size = pin.size(place.scale);
        place.at = ((l + r - place.size.0 as i32) / 2, (t + b - place.size.1 as i32) / 2);
        let pane = Overlay::new("Pinned picture", false, pin, place)?;
        pane.focus_on_click();
        Ok(Self {
            id,
            pane,
            place,
            restore: None,
            grab: None,
            busy: false,
            closed: false,
        })
    }
    pub fn visible(&self, on: bool) {
        self.pane.visible(on && !self.closed);
        if let Some(r) = &self.restore {
            r.visible(on && !self.closed);
        }
    }
    pub fn input(&mut self, id: SurfaceId, event: &Event) {
        if let Some(r) = &mut self.restore
            && r.id() == id
        {
            r.handle(event);
        }
        if id != self.pane.id() {
            return;
        }
        match event {
            Event::Press(p, Button::Left) if self.pane.touch(|p| p.menu.is_none()) => {
                self.grab = Some((p.screen.0 - self.place.at.0, p.screen.1 - self.place.at.1))
            }
            Event::Move(p) => {
                if let Some((x, y)) = self.grab {
                    self.place.at = (p.screen.0 - x, p.screen.1 - y);
                }
            }
            Event::Release(..) | Event::CaptureLost => self.grab = None,
            Event::Close => self.closed = true,
            _ => {}
        }
        self.pane.handle(event);
    }
    pub fn say(&mut self, line: String) {
        self.pane.update(|p| p.note = Some(line));
        self.busy = false;
    }
    pub fn frame(&mut self) -> Result<(Option<Instant>, Option<Action>)> {
        let mut wake = self.pane.frame()?;
        if let Some(r) = &mut self.restore {
            wake = r.frame()?.into_iter().chain(wake).min();
            if r.touch(|p| p.1) {
                self.pane.click_through(false);
                self.restore = None;
            }
        }
        let (x, y) = self.place.at;
        let (w, h) = self.place.size;
        let (l, t, r, b) = screen_at(x + w as i32 / 2, y + h as i32 / 2).work;
        let scale = self.place.scale;
        let (size, shift, action) = self
            .pane
            .touch(|p| (p.size(scale), std::mem::take(&mut p.shift), p.action.take()));
        let axis = |pos: i32, old: u32, new: u32, by: i32, start: i32, end: i32| {
            let far = end - new as i32;
            (pos + (old as i32 - new as i32) / 2 + by).clamp(start.min(far), start.max(far))
        };
        self.place.at = (axis(x, w, size.0, shift.0, l, r), axis(y, h, size.1, shift.1, t, b));
        self.place.size = size;
        self.pane.place(self.place)?;
        match action {
            Some(Action::Close) => {
                self.closed = true;
                self.visible(false);
            }
            Some(Action::Through) => {
                let place = Place {
                    at: (self.place.at.0.max(l) + 12, self.place.at.1.max(t) + 12),
                    size: ((168. * scale) as u32, (38. * scale) as u32),
                    scale,
                };
                self.restore = Some(Overlay::new("Unlock picture", false, Restore::default(), place)?);
                self.pane.click_through(true);
            }
            _ if !self.busy => return Ok((wake, action)),
            _ => {}
        }
        Ok((wake, None))
    }
}

#[test]
fn the_pin_preserves_shape_and_keyboard_nudges_by_one_pixel() -> Result<()> {
    use glaze_app::glaze_ui::{Scheme, el::Runtime};
    use std::time::Duration;
    let pin = Pin::new(Arc::new(Image {
        width: 480,
        height: 270,
        pixels: vec![255; 480 * 270 * 4],
    }));
    let size = pin.size(1.);
    let mut rt = Runtime::new(
        pin,
        |p| p.view().w_full().h_full(),
        glaze_app::look::load(Some(Scheme::Light)),
        size,
        1.,
    )?;
    rt.frame(Duration::ZERO);
    rt.key(KeyCode::RIGHT.0);
    rt.frame(Duration::ZERO);
    assert_eq!(rt.state().shift, (1, 0));
    let (w, h) = rt.state().size(1.);
    assert_eq!((w - 36, h - 36), (480, 270));
    Ok(())
}
