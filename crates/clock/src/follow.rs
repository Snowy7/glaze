//! The small window behind a page's "Subscribe" button: whether to follow its calendar, and what
//! came of it. Any page can open such a link, so nothing is read before the person says yes.
use glaze_app::{
    Handle, Model, Options, Window,
    glaze_ui::{
        TextRole,
        el::{self, Align, El, Handled, Justify, KeyCode, col, icon, row, text, token},
        icons::Icon,
    },
    kit::{Button, ButtonKind},
    parts,
};
use glaze_integrations::calendar_links as links;
use std::process::ExitCode;

/// A `webcal:` link, by which pages offer a calendar to follow.
pub fn is_link(arg: &str) -> bool {
    ["webcal:", "webcals:"].iter().any(|scheme| arg.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
}

enum Step {
    Asking,
    Reading,
    /// The calendar's name, or why there is none.
    Done(Result<String, String>),
}

struct Follow {
    window: Window,
    handle: Handle<Result<String, String>>,
    link: String,
    step: Step,
}

/// Asks about `link` and follows it after a yes.
pub fn window(link: String) -> ExitCode {
    let options = Options { single: None, title: "Follow a calendar", size: (420.0, 190.0), min: (420, 190) };
    glaze_app::main(glaze_app::Process::Clock, options, move |_, handle| {
        let mut window = Window::default();
        window.focus("yes");
        Ok(Follow { window, handle, link, step: Step::Asking })
    })
}

impl Follow {
    fn read(&mut self) {
        self.step = Step::Reading;
        let link = self.link.clone();
        self.handle.spawn("follow", move |handle| {
            handle.send(links::add(&link).map(|calendar| calendar.name).map_err(|e| glaze_app::explain(&e)));
        });
    }
}

impl Model for Follow {
    type Message = Result<String, String>;

    fn window(&mut self) -> &mut Window {
        &mut self.window
    }

    fn message(&mut self, read: Self::Message) {
        self.step = Step::Done(read);
        self.window.focus("yes");
    }

    fn view(&self) -> El<Self> {
        let from = self.link.split(['/', '?', '#']).nth(2).unwrap_or("this page");
        let (title, note, yes) = match &self.step {
            Step::Asking => (
                "Follow this calendar?".to_owned(),
                format!("From {from}. Its plans show beside yours, and you can remove it in Settings at any time."),
                Some("Follow"),
            ),
            Step::Reading => ("Reading the calendar…".to_owned(), format!("From {from}"), None),
            Step::Done(Ok(name)) => {
                (format!("You now follow “{name}”"), "Its plans are in the calendar, the widget and the reminders.".to_owned(), Some("Done"))
            }
            Step::Done(Err(why)) => ("This calendar can’t be followed".to_owned(), why.clone(), Some("Close")),
        };
        let asking = matches!(self.step, Step::Asking);
        // Only a calendar's own name can need a second line, which is kept free for it.
        let long = title.chars().count() > 34;
        let no = |label| Button::new(label).kind(ButtonKind::Gray).key("no").on_press(|m: &mut Self| m.window.close()).build();
        let yes = yes.map(|label| {
            let press = |m: &mut Self| if matches!(m.step, Step::Asking) { m.read() } else { m.window.close() };
            Button::new(label).key("yes").on_press(press).build()
        });
        col()
            .pad(24.0)
            .gap(10.0)
            .on_key(|m: &mut Self, key, _| {
                if key != KeyCode::ESCAPE {
                    return Handled::No;
                }
                m.window.close();
                Handled::Yes
            })
            // Drags the window, which has no title bar: it has nothing to minimize or enlarge.
            .child(
                row()
                    .key(parts::CAPTION)
                    .drags_window()
                    .gap(12.0)
                    .align(Align::Start)
                    .child(icon(Icon::Calendar).size(22.0).color(token::ACCENT))
                    .child(text(title).font(TextRole::Title3).wrap(if long { 2 } else { 1 }).grow(1.0).min_w(0.0)),
            )
            .child(text(note).wrap(3).color(token::SECONDARY))
            .child(el::el().grow(1.0))
            .child(
                row()
                    .gap(8.0)
                    .justify(Justify::End)
                    .children((asking || yes.is_none()).then(|| no("Cancel")))
                    .children(yes),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::is_link;

    #[test]
    fn only_calendar_links_are_asked_about() {
        assert!(is_link("webcal://example.org/a.ics"));
        assert!(is_link("WEBCALS://example.org/a.ics"));
        assert!(!is_link("https://example.org/a.ics"));
        assert!(!is_link("--ring"));
    }
}
