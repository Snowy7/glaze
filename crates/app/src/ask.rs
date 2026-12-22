//! The question a person gets before one of their agents does what cannot simply be put back:
//! a small window above everything, which never takes the keyboard from what they are doing.
use crate::{Handle, Model, Options, Window, host, parts};
use anyhow::Result;
use glaze_ui::{
    TextRole,
    el::{self, Align, El, Justify, col, icon, row, text, token},
    icons::Icon,
};
use std::{cell::Cell, rc::Rc, time::Duration};
use stillkit_kit::{Button, ButtonKind};

/// How long the question stands before no answer means no.
const PATIENCE: Duration = Duration::from_secs(240);
const WIDTH: f32 = 460.0;
const ROW: f32 = 40.0;

/// The list's height: past five items half of the next one shows that it scrolls.
fn tall(items: usize) -> f32 {
    if items > 5 { 5.5 * ROW } else { items as f32 * ROW }
}

/// What is asked, in the person's own terms.
#[derive(Debug, Clone, Default)]
pub struct Question {
    /// "Claude Code wants to move 3 items to the Recycle Bin".
    pub title: String,
    /// The agent's own reason. Shown as its words, since nobody checked them.
    pub why: Option<String>,
    /// Everything it is about, all of it: a name, where it is, and how much.
    pub items: Vec<(String, String, String)>,
    /// What happens after a yes, such as how to take it back.
    pub note: String,
    /// The button that says yes, by what it does.
    pub yes: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    Yes,
    No,
    /// They closed it, or were not there.
    Nobody,
}

struct Asking {
    window: Window,
    question: Question,
    who: String,
    reply: Rc<Cell<Reply>>,
}

/// Asks, and waits for the answer. For a process without another window.
pub fn ask(who: &str, question: Question) -> Result<Reply> {
    let reply = Rc::new(Cell::new(Reply::Nobody));
    let options = Options { single: None, title: "Glaze", size: size(&question), min: (WIDTH as u32, 160) };
    let (who, answer) = (who.to_owned(), reply.clone());
    host::ask(options, move |handle: Handle<()>| {
        // Not a timer of the view: those stand still while nothing moves.
        std::thread::spawn(move || {
            std::thread::sleep(PATIENCE);
            handle.send(());
        });
        let mut window = Window::default();
        window.set_topmost(true);
        Asking { window, question, who, reply: answer }
    })?;
    Ok(reply.get())
}

fn size(question: &Question) -> (f32, f32) {
    let rows = tall(question.items.len());
    // About so many letters fit a line; what is left over goes above the buttons.
    let lines = |text: &str, letters: usize, most: usize| (text.chars().count() / letters + 1).min(most) as f32;
    let why = question.why.as_ref().map_or(0.0, |why| lines(why, 46, 2) * 20.0 + 12.0);
    (WIDTH, 126.0 + lines(&question.title, 44, 3) * 22.0 + why + lines(&question.note, 62, 2) * 18.0 + rows)
}

impl Asking {
    fn answer(&mut self, reply: Reply) {
        self.reply.set(reply);
        self.window.close();
    }
}

impl Model for Asking {
    type Message = ();

    fn window(&mut self) -> &mut Window {
        &mut self.window
    }

    fn message(&mut self, (): ()) {
        self.window.close();
    }

    fn view(&self) -> El<Self> {
        let q = &self.question;
        let items = q.items.iter().enumerate().map(|(i, (name, place, amount))| {
            row()
                .key(format!("item/{i}"))
                .h(ROW)
                .gap(12.0)
                .align(Align::Center)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(text(name.clone()))
                        .child(text(place.clone()).font(TextRole::Footnote).color(token::SECONDARY)),
                )
                .child(text(amount.clone()).font(TextRole::Callout).color(token::SECONDARY))
        });
        col()
            .pad(24.0)
            .gap(12.0)
            .child(
                // Drags the window, which has no title bar: it has nothing to minimize or enlarge.
                row().key(parts::CAPTION).gap(14.0).align(Align::Center).child(icon(Icon::Sparkles).size(24.0).color(token::ACCENT)).child(
                    text(q.title.clone()).font(TextRole::Title3).wrap(3).grow(1.0).min_w(0.0),
                ),
            )
            .children(q.why.as_ref().map(|why| {
                text(format!("{} says: “{}”", self.who, why.trim())).wrap(2).color(token::SECONDARY)
            }))
            .child(
                col()
                    .key("items")
                    .scroll(el::Axis::Vertical)
                    .h(tall(q.items.len()))
                    .children(items),
            )
            .child(text(q.note.clone()).font(TextRole::Callout).wrap(2).color(token::SECONDARY))
            .child(el::el().grow(1.0))
            .child(
                row()
                    .gap(8.0)
                    .justify(Justify::End)
                    .child(
                        Button::new("Don’t allow")
                            .kind(ButtonKind::Gray)
                            .key("no")
                            .on_press(|m: &mut Self| m.answer(Reply::No))
                            .build(),
                    )
                    .child(Button::new(q.yes.clone()).key("yes").on_press(|m: &mut Self| m.answer(Reply::Yes)).build()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glaze_ui::Scheme;

    /// Set `GLAZE_SNAPS` to a folder to see it.
    #[test]
    fn it_says_everything_and_only_a_press_means_yes() -> Result<()> {
        let items = |n: usize| {
            (0..n).map(|i| (format!("Setup {i}.exe"), r"C:\Users\me\Downloads".to_owned(), "1.2 GB".to_owned())).collect()
        };
        for (name, scheme, count) in [("light", Scheme::Light, 2), ("dark", Scheme::Dark, 12)] {
            let question = Question {
                title: format!("Claude Code wants to move {count} items to the Recycle Bin"),
                why: Some("Old installers in Downloads that were already used.".into()),
                items: items(count),
                note: "14.4 GB. You can put them back from the Recycle Bin.".into(),
                yes: format!("Move {count} items"),
            };
            let size = size(&question);
            let reply = Rc::new(Cell::new(Reply::Nobody));
            let model = Asking { window: Window::default(), question, who: "Claude Code".into(), reply: reply.clone() };
            let mut rt = host::still(model, scheme, size)?;
            if let Some(dir) = std::env::var_os("GLAZE_SNAPS") {
                std::fs::write(std::path::Path::new(&dir).join(format!("ask-{name}.png")), el::png(&rt.snap()?))?;
            }
            let bottom = rt.find("yes").expect("the buttons are there").bottom;
            assert!(bottom <= size.1 - 20.0, "{bottom} of {}", size.1);
            assert_eq!(reply.get(), Reply::Nobody);
            assert!(rt.click("yes"));
            rt.frame(Duration::ZERO);
            assert_eq!(reply.get(), Reply::Yes);
        }
        Ok(())
    }
}
