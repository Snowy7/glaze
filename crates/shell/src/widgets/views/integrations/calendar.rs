//! Account controls wrap the calendar's existing month/agenda renderer.
use crate::integrations::calendar::*;
use crate::widgets::views::Ctx;
use glaze_integrations::Data;
use glaze_ui::{Align, ButtonKind, Rect, TextRole, icons::Icon, layout::SizeClass};

pub(crate) fn controls(c: &mut Ctx, r: Rect) -> Rect {
    if c.m.event_draft.is_some() {
        return r;
    }
    let class = SizeClass::of(c.rect.width() / c.s(), c.rect.height() / c.s());
    let expanded = c.m.integration.calendar.show_sources;
    let (footer, body) = r.take_bottom(
        c.px(if class == SizeClass::Compact {
            20.0
        } else {
            24.0
        }),
        c.px(5.0),
    );
    let (refresh, label) = footer.take_right(c.px(24.0), c.px(3.0));
    c.f.button(
        SOURCES,
        label,
        if expanded {
            "Back to calendar"
        } else {
            "Calendars"
        },
        Some(if expanded {
            Icon::ChevronLeft
        } else {
            Icon::Calendar
        }),
        ButtonKind::Plain,
        true,
    );
    c.f.icon_button(
        REFRESH,
        refresh,
        Icon::Refresh,
        22.0,
        "Refresh calendars",
        false,
    );
    if !expanded {
        return body;
    }
    let busy = c.m.integration.calendar.busy();
    let notice = c.m.integration.calendar.notice.clone();
    let (sources, linked) = match &c.m.integration.snapshot.data {
        Some(Data::Calendar(s)) => (s.sources.clone(), s.linked.clone()),
        _ => Default::default(),
    };
    // The calendar, how it is, its button and the one that ends it.
    let mut rows = Vec::new();
    let windows = sources.get("Windows").map_or("Off", String::as_str);
    let unread = windows == "Off" || windows.starts_with("Unavailable");
    rows.push(("On this PC", windows, unread.then_some((WINDOWS, "Read")), None));
    rows.extend(linked.iter().map(|(name, state)| (name.as_str(), state.as_str(), None, None)));
    for (name, key, id, disconnect) in [
        ("Google Calendar", "Google", GOOGLE, DISCONNECT_GOOGLE),
        ("Microsoft / Outlook", "Microsoft", MICROSOFT, DISCONNECT_MICROSOFT),
    ] {
        if let Some(state) = sources.get(key) {
            rows.push((name, state.as_str(), Some((id, "Connect")), (state != "Not connected").then_some((disconnect, key))));
        }
    }
    let color = c.color();
    let row = c.px(48.0);
    let height = (row + c.px(5.0)) * rows.len() as f32 + c.px(if notice.is_some() { 98.0 } else { 80.0 });
    c.scroll(body, height, |c, origin| {
        let mut y = origin;
        for (name, status, button, end) in rows {
            let at = Rect::new(body.left, y, body.width(), row);
            let wide = match button {
                Some(_) if class == SizeClass::Large => 100.0,
                Some(_) => 78.0,
                None => 0.0,
            };
            let (action, title) = at.take_right(c.px(wide), c.px(4.0));
            let (title, detail) = title.take_top(c.px(20.0), 0.0);
            c.f.text_in(title, name, TextRole::Callout, color.label, Align::Start);
            c.f.text_in(
                detail,
                status,
                TextRole::Caption,
                color.tertiary,
                Align::Start,
            );
            y += row + c.px(5.0);
            let Some((id, label)) = button else { continue };
            let mut at = action.place(action.width(), c.px(28.0), Align::Center, Align::Center);
            if let Some((disconnect, key)) = end {
                let (remove, rest) = at.take_right(c.px(22.0), c.px(3.0));
                c.f.icon_button(disconnect, remove, Icon::Close, 18.0, &format!("Disconnect {key}"), false);
                at = rest;
            }
            c.f.button(id, at, label, None, ButtonKind::Tinted, !busy);
        }
        c.f.button(ADD, Rect::new(body.left, y, body.width(), c.px(28.0)), "Add a calendar…", None, ButtonKind::Tinted, true);
        y += c.px(36.0);
        c.f.paragraph(
            body.left,
            y,
            body.width(),
            notice.as_deref().unwrap_or(
                "Shown beside your own plans. They can only be changed where they are from.",
            ),
            TextRole::Caption,
            if notice.is_some() {
                color.warning
            } else {
                color.tertiary
            },
            if notice.is_some() { 3 } else { 2 },
        );
    });
    Rect::new(0.0, 0.0, 0.0, 0.0)
}
