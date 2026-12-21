//! What is left in the corner after a capture: a look at it, and what one may want next. It
//! never takes the keyboard, and goes by itself unless the pointer is on it.
use glaze_app::{
    Model, Window,
    glaze_ui::{
        Cursor, Image, Role, Rgba, ShadowLevel, TextRole,
        el::{self, Align, El, Justify, Paint, Transition, col, el, row, text, token},
        icons::Icon,
    },
    parts,
};
use std::{path::PathBuf, sync::Arc, time::Duration};

/// The card's window: the card, and room around it for its shadow and its way in.
pub const SIZE: (f32, f32) = (348.0, 296.0);
const MARGIN: f32 = 24.0;
const LOOK: (f32, f32) = (276.0, 172.0);
const STAYS: Duration = Duration::from_secs(6);

/// How large a capture is on the card, in device pixels: all of it, and never enlarged.
pub fn look_size(w: f32, h: f32, scale: f32) -> (u32, u32) {
    let k = (LOOK.0 * scale / w).min(LOOK.1 * scale / h).min(1.0);
    ((w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Edit,
    Copy,
    Reveal,
    Delete,
}

pub struct Card {
    window: Window,
    /// The capture at the card's size.
    small: Option<Arc<Image>>,
    /// What happened to it, in a few words.
    line: Arc<str>,
    pub saved: Option<PathBuf>,
    pub act: Option<Act>,
    shown: bool,
    hover: bool,
}

impl Card {
    pub fn new(small: Option<Image>) -> Self {
        Self {
            window: Window::default(),
            small: small.map(Arc::new),
            line: "Saving…".into(),
            saved: None,
            act: None,
            shown: false,
            hover: false,
        }
    }
    pub fn show(&mut self) {
        self.shown = true;
    }
    pub fn leave(&mut self) {
        self.shown = false;
    }
    /// It is on its way out, or gone.
    pub fn left(&self) -> bool {
        !self.shown
    }
    pub fn hover(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.hover, on) != on
    }
    pub fn say(&mut self, line: impl Into<Arc<str>>) {
        self.line = line.into();
    }
}

impl Model for Card {
    type Message = ();
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, (): ()) {}
    fn view(&self) -> El<Self> {
        let root = el().w_full().h_full();
        if !self.shown {
            return root;
        }
        let tool = |glyph, label, act: Act| {
            parts::tool(glyph, label, move |m: &mut Self| m.act = Some(act))
        };
        let look = match &self.small {
            Some(small) => el()
                .key("look")
                .w(LOOK.0)
                .h(LOOK.1)
                .radius(8.0)
                .clip()
                .fill(parts::STAGE)
                .align(Align::Center)
                .justify(Justify::Center)
                .role(Role::Button)
                .label("Edit the capture")
                .cursor(Cursor::Hand)
                .on_press(|m: &mut Self| m.act = Some(Act::Edit))
                .child(
                    el::image(small.clone())
                        .w(small.width as f32 / self.window.scale().max(1.0))
                        .h(small.height as f32 / self.window.scale().max(1.0)),
                ),
            None => el(),
        };
        let mut foot = row().h(40.0).gap(2.0).align(Align::Center).child(
            text(self.line.clone())
                .font(TextRole::Callout)
                .color(token::SECONDARY)
                .wrap(2)
                .grow(1.0)
                .min_w(0.0)
                .pad_x(4.0),
        );
        if self.small.is_some() {
            foot = foot.child(tool(Icon::Edit, "Edit", Act::Edit)).child(tool(Icon::Copy, "Copy", Act::Copy));
        }
        if self.saved.is_some() {
            foot = foot
                .child(tool(Icon::Folder, "Show in folder", Act::Reveal))
                .child(tool(Icon::Delete, "Delete", Act::Delete));
        }
        foot = foot.child(parts::tool(Icon::Close, "Close", Self::leave));
        let mut card = col()
            .key("card")
            .absolute(MARGIN, SIZE.1 - MARGIN - if self.small.is_some() { 232.0 } else { 60.0 })
            .w(LOOK.0 + 24.0)
            .pad(12.0)
            .gap(8.0)
            .radius(14.0)
            .fill(Paint::Theme(|t| t.color.elevated.with_alpha(1.0)))
            .border(1.0, Rgba::new(0.5, 0.5, 0.5, 0.18))
            .shadow_level(ShadowLevel::Popover)
            .transition(Transition::slide(40.0, 0.0))
            .children(self.small.is_some().then_some(look))
            .child(foot);
        if !self.hover {
            card = card.child(el().key("stays").absolute(0.0, 0.0).on_timeout(STAYS, Self::leave));
        }
        root.child(card)
    }
}

/// The seconds left before the screen freezes, large enough to read from across the desk.
pub struct Countdown {
    window: Window,
    pub left: u8,
    pub cancelled: bool,
}
impl Countdown {
    pub const SIZE: (f32, f32) = (132.0, 132.0);
    pub fn new(left: u8) -> Self {
        Self { window: Window::default(), left, cancelled: false }
    }
}
impl Model for Countdown {
    type Message = ();
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, (): ()) {}
    fn view(&self) -> El<Self> {
        let white = |a| Rgba::new(1.0, 1.0, 1.0, a);
        let label = format!("Capturing in {}. Press to cancel.", self.left);
        col()
            .key("count")
            .radius(28.0)
            .align(Align::Center)
            .justify(Justify::Center)
            .fill(Rgba::new(0.08, 0.08, 0.09, 0.9))
            .role(Role::Button)
            .label(label)
            .on_press(|m: &mut Self| m.cancelled = true)
            .child(text(self.left.to_string()).text_size(52.0).weight(600).color(white(1.0)))
            .child(text("Click to cancel").font(TextRole::Footnote).color(white(0.6)))
    }
}
