//! Settings › Time & calendar › Calendars: those followed by their link
//! (`glaze_integrations::calendar_links`). The shell sees the list change and reads them itself.

use std::cell::RefCell;

use glaze_integrations::calendar_links::{self as links, Linked};
use glaze_ui::Rect;

use crate::actions::{Action, FieldId};
use crate::app::App;
use crate::panel::controls;
use crate::ui::{B, Col};

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Follows what is typed in the field.
    Add,
    Remove(String),
    /// The link of one that was just removed.
    Back(String),
}

#[derive(Debug, Default)]
pub struct State {
    /// As the page read it last; read again once it is empty.
    list: RefCell<Option<Vec<Linked>>>,
    adding: bool,
    error: Option<String>,
}

impl State {
    pub fn read_again(&mut self) {
        *self.list.get_mut() = None;
        self.error = None;
    }
}

fn state(app: &mut App) -> &mut State {
    &mut app.panel.as_mut().unwrap().calendars
}

pub fn run(app: &mut App, command: Command) {
    if app.fixture {
        return;
    }
    match command {
        Command::Add => {
            app.blur_field();
            let link = app.text(&FieldId::CalendarLink).trim().to_owned();
            if !link.is_empty() {
                add(app, link);
            }
        }
        Command::Back(link) => add(app, link),
        Command::Remove(id) => app.work(move || links::remove(&id), |app, removed| {
            state(app).read_again();
            match removed {
                Ok(link) => app.toast("Calendar removed", link.map(|link| ("Undo".into(), Action::Panel(crate::panel::Command::Calendars(Command::Back(link)))))),
                Err(e) => state(app).error = Some(e.to_string()),
            }
            app.dirty = true;
        }),
    }
}

fn add(app: &mut App, link: String) {
    if std::mem::replace(&mut state(app).adding, true) {
        return;
    }
    state(app).error = None;
    app.dirty = true;
    app.work(move || links::add(&link), |app, added| {
        state(app).adding = false;
        state(app).read_again();
        match added {
            Ok(_) => {
                app.texts.remove(&FieldId::CalendarLink);
            }
            Err(e) => state(app).error = Some(e.to_string()),
        }
        app.dirty = true;
    });
}

pub fn group(app: &App, b: &mut B, c: &mut Col) {
    let state = &app.panel.as_ref().unwrap().calendars;
    let command = |command| Action::Panel(crate::panel::Command::Calendars(command));
    controls::group(b, c, "Calendars", |b, c| {
        crate::ui::anchor(app, "calendars", c.view, c.y);
        let mut list = state.list.borrow_mut();
        let list = list.get_or_insert_with(|| {
            if app.fixture {
                ["Family", "Football"].map(|name| Linked { id: name.into(), name: name.into() }).into()
            } else {
                links::list()
            }
        });
        for calendar in list {
            controls::action_row(b, c, &calendar.name, "", "Remove", true, command(Command::Remove(calendar.id.clone())));
        }
        c.y += b.px(4.0);
        let width = b.measure("Add", &controls::font(b, 13.0, 500)).0 + b.px(32.0);
        let r = Rect::new(c.x, c.y, c.w, controls::height(b, 34.0));
        let input = Rect::new(r.left, r.top, r.width() - width - b.px(8.0), r.height());
        crate::ui::text_field(app, b, input, FieldId::CalendarLink, None, "Paste a calendar's link", "", "A calendar's link");
        let ready = !state.adding && !app.text(&FieldId::CalendarLink).trim().is_empty();
        controls::button(b, Rect::new(r.right - width, r.top, width, r.height()), "Add", None, true, ready, command(Command::Add));
        c.y = r.bottom + b.px(6.0);
        controls::notice(b, c, match &state.error {
            _ if state.adding => "Reading the calendar…",
            Some(error) => error,
            None => "The private link Google, Outlook, iCloud, a school or a club gives for other programs (iCal). Its plans show beside yours and you are reminded of them.",
        });
    });
}
