//! Kit-only browser layout. The row range is computed before building paint operations: a
//! 100,000-entry folder produces the same amount of drawing work as a small folder.
use crate::{
    app::*,
    model::{self, View},
    shell, tabs,
};
use anyhow::Result;
use glaze_ui::{
    icons::{Icon, IconPath},
    *,
};
use std::time::Instant;

const PREVIEW_ICON: Icon = Icon::Path(&IconPath {
    name: "files-preview",
    d: "M4 4H20Q22 4 22 6V18Q22 20 20 20H4Q2 20 2 18V6Q2 4 4 4ZM14 4V20M6 9H10M6 13H9",
});
const SCISSORS: Icon = Icon::Path(&IconPath {
    name: "files-cut",
    d: "M9 6A3 3 0 1 1 3 6A3 3 0 1 1 9 6ZM9 18A3 3 0 1 1 3 18A3 3 0 1 1 9 18ZM8 8L21 21M8 16L21 3",
});

/// Keep these symbols local to the display list. Opening a tab never waits for
/// an image worker or swaps a placeholder for a shell thumbnail.
fn location_icon(f: &mut Frame<'_>, rect: Rect, icon: Icon, size: f32) {
    let ink = match icon {
        _ if f.theme.style == Style::Mono => f.theme.color.label,
        Icon::Pin | Icon::Home => f.theme.color.accent,
        tabs::DRIVE => f.theme.color.secondary,
        _ => {
            let (dark, light) = match icon {
                Icon::Folder => ([255, 200, 87], [182, 108, 0]),
                Icon::Download => ([86, 217, 166], [0, 128, 92]),
                Icon::Music | Icon::Video => ([245, 153, 186], [179, 46, 103]),
                Icon::Photo => ([197, 160, 255], [120, 64, 193]),
                _ => ([114, 188, 255], [22, 107, 195]),
            };
            Rgba::rgb8(if f.theme.dark() { dark } else { light }, 1.0)
        }
    };
    f.icon(rect, icon, size, ink);
}

pub fn column_widths(app: &App, width: f32) -> [f32; 4] {
    let s = app.surface.scale();
    let widths = if app.preferences.widths.len() == 4
        && app
            .preferences
            .widths
            .iter()
            .all(|w| (59.0..=16384.0).contains(w))
    {
        std::array::from_fn(|i| app.preferences.widths[i] * s)
    } else if width < 700.0 * s {
        let size = (width * 0.16).max(76.0 * s);
        [width * 0.56 - size, width * 0.24, width * 0.20, size]
    } else {
        [width - 470.0 * s, 190.0 * s, 170.0 * s, 110.0 * s]
    };
    fit_columns(widths, width, s)
}

/// Transfer space across one separator. Fitting all four widths again mid-drag
/// makes the handle trail the cursor when the preview pane is open.
pub fn resize_columns(mut widths: [f32; 4], i: usize, delta: f32) -> [f32; 4] {
    let lo = 60.0 - widths[i];
    let hi = widths[i + 1] - 60.0;
    if lo <= hi {
        let change = delta.clamp(lo, hi);
        widths[i] += change;
        widths[i + 1] -= change;
    }
    widths
}

/// Shrink only the slack above each column's minimum. Saved widths can exceed
/// the client after opening Preview, but the name icon and padding still need space.
fn fit_columns(widths: [f32; 4], width: f32, scale: f32) -> [f32; 4] {
    let min = (60.0 * scale).min(width / 4.0);
    let widths = widths.map(|w| w.max(min));
    let extra = (widths.iter().sum::<f32>() - 4.0 * min).max(1.0);
    let ratio = ((width - 4.0 * min) / extra).min(1.0);
    let mut edge = 0.0_f32;
    widths.map(|w| {
        let start = edge.round();
        edge += min + (w - min) * ratio;
        edge.round() - start
    })
}

fn fit_image(slot: Rect, width: u32, height: u32) -> Rect {
    let scale = slot.width().min(slot.height()) / width.max(height).max(1) as f32;
    slot.place(
        (width as f32 * scale).round().max(1.0),
        (height as f32 * scale).round().max(1.0),
        Align::Center,
        Align::Center,
    )
}

fn caption(f: &mut Frame<'_>, area: Rect, name: &str, color: Rgba) {
    let role = TextRole::Callout;
    let font = f.font(role);
    let line = f.line(role);
    // Short names are common. Avoid a second DirectWrite layout just to wrap them.
    if f.text.measure(name, &font).0 <= area.width() {
        f.text_in(area.take_top(line, 0.0).0, name, role, color, Align::Center);
        return;
    }
    for (index, text) in f
        .text
        .lines(name, &font, area.width(), 2)
        .iter()
        .enumerate()
    {
        let row = Rect::new(
            area.left,
            area.top + index as f32 * line,
            area.width(),
            line,
        );
        f.text_in(row, text, role, color, Align::Center);
    }
}

fn field(
    f: &mut Frame<'_>,
    well: Rect,
    value: &TextField,
    placeholder: &str,
    active: bool,
    icon: Option<Icon>,
) -> Rect {
    let empty = value.text().unwrap_or_default().is_empty();
    let mut inner = f.field_frame(well, placeholder, empty, active, icon);
    if icon == Some(Icon::Search) && !empty {
        let (clear, text) = inner.take_right(f.px(26.0), f.px(4.0));
        inner = text;
        f.quiet_icon_button(
            CLEAR_SEARCH,
            clear.inset(Insets::xy(0.0, f.px(6.0))),
            Icon::Close,
            "Clear search (Esc)",
            true,
            false,
        );
    }
    let line = f.line(TextRole::Body).min(inner.height());
    let inner = Rect::new(
        inner.left,
        (inner.top + (inner.height() - line) / 2.0).round(),
        inner.width(),
        line,
    );
    value.set_rect(inner);
    f.push(Op::TextField {
        rect: inner,
        field: value.clone(),
        revision: value.revision(),
    });
    if active && let Some(caret) = value.caret() {
        f.fill(caret, 0.0, f.theme.color.label);
    }
    inner
}

pub fn draw(app: &mut App, ui: &mut Ui) -> Result<()> {
    app.update_preview()?;
    let ((width, height), ready) = app.prepare_backdrop();
    if width == 0 || height == 0 {
        return Ok(());
    }
    let radius = glaze_ui::app_window::corner_radius(app.surface.hwnd());
    let list = compose(app, ui, width, height, radius, ready);
    if app.glass_active {
        app.layered.present(&mut app.surface, ui, list)?;
    } else {
        app.surface
            .present(ui, app.surface.origin(), (width, height), list)?;
    }
    app.record_window_geometry((width, height), radius, app.surface.scale());
    app.painted();
    app.place_preview_handler();
    app.request_images();
    Ok(())
}

pub(crate) fn compose(
    app: &mut App,
    ui: &mut Ui,
    width: u32,
    height: u32,
    radius: f32,
    ready: bool,
) -> DisplayList {
    let bounds = Rect::new(0.0, 0.0, width as f32, height as f32);
    let s = app.surface.scale();
    let now = Instant::now();
    let px = |value: f32| (value * s).round();
    let theme = &app.theme;
    let color = theme.color;
    let mut f = Frame::new(&mut ui.text, theme, s, &app.interaction);
    if let Some(surface) = f.surface_shaped(bounds, radius, ready) {
        // A uniformly bright window stays bright even when fully blurred. Keep
        // enough of the Files surface behind text, including during DWM moves.
        let base = if theme.dark() { 0.56 } else { 0.40 };
        let strength = base + (1.0 - base) * 0.6 * surface.material.tint.a;
        f.fill(bounds, radius, surface.material.tint.with_alpha(strength));
    }
    let (title, rest) = bounds.take_top(px(50.0), 0.0);
    let (navigation, rest) = rest.take_top(px(56.0), 0.0);
    let (status, body) = rest.take_bottom(px(32.0), 0.0);
    let (sidebar, main) = body.take_left(px(200.0), 0.0);
    let (commands, main) = main.take_top(px(54.0), 0.0);
    let (preview, main) = if app.preferences.preview {
        main.take_right(
            px(360.0).min((main.width() * 0.34).max(px(258.0))).round(),
            0.0,
        )
    } else {
        (Rect::default(), main)
    };
    let inset = px(16.0);

    // Our title area keeps native drag, resize, Aero Snap and caption button semantics.
    f.icon(
        Rect::new(px(18.0), title.top, px(26.0), title.height()),
        Icon::Folder,
        21.0,
        color.accent,
    );
    f.text_in(
        Rect::new(px(52.0), title.top, px(48.0), title.height()),
        "Files",
        TextRole::Headline,
        color.label,
        Align::Start,
    );
    let (buttons, title_space) = title.take_right(px(138.0), px(64.0));
    let tabs = title_space.take_left(px(104.0), 0.0).1;
    let mut chrome = vec![(title, Chrome::Caption)];
    for (index, id, icon, label, kind) in [
        (0, MINIMIZE, Icon::Remove, "Minimize", Chrome::Minimize),
        (1, MAXIMIZE, glaze_app::icons::MAXIMIZE, "Maximize", Chrome::Maximize),
        (2, CLOSE, Icon::Close, "Close", Chrome::Close),
    ] {
        let rect = Rect::new(
            buttons.left + px(46.0) * index as f32,
            buttons.top,
            px(46.0),
            buttons.height(),
        );
        f.quiet_icon_button(id, rect, icon, label, true, false);
        chrome.push((rect, kind));
    }
    app.surface.set_chrome(&chrome);

    let tab_area = tabs.inset(Insets::xy(0.0, px(7.0)));
    let overflow = app.tabs.len() as f32 * px(142.0) + px(38.0) > tab_area.width();
    let available = tab_area.width() - px(if overflow { 76.0 } else { 38.0 });
    let visible_tabs = app
        .tabs
        .len()
        .min((available / px(142.0)).floor().max(1.0) as usize);
    let first_tab = app
        .active_tab
        .saturating_sub(visible_tabs - 1)
        .min(app.tabs.len() - visible_tabs);
    let tab_width = (available / visible_tabs as f32).min(px(212.0)).floor();
    for (index, tab) in app
        .tabs
        .iter()
        .enumerate()
        .skip(first_tab)
        .take(visible_tabs)
    {
        let rect = Rect::new(
            tab_area.left + tab_width * (index - first_tab) as f32,
            tab_area.top,
            tab_width - px(4.0),
            tab_area.height(),
        );
        let id = TAB + index as u32;
        let selected = index == app.active_tab;
        if selected {
            f.fill(rect, px(8.0), color.fill);
            let mark = rect
                .take_bottom(px(3.0), 0.0)
                .0
                .inset(Insets::xy(px(14.0), 0.0));
            f.fill(mark, px(2.0), color.accent);
        } else if index > first_tab && index != app.active_tab + 1 {
            f.separator_v(
                rect.top + px(9.0),
                rect.bottom - px(9.0),
                rect.left - px(2.0),
            );
        }
        f.wash(id, rect, px(8.0), true);
        let (icon, name) = tab.presentation(&app.sidebar);
        let (close, label) = rect
            .inset(Insets::xy(px(5.0), 0.0))
            .take_right(px(26.0), px(4.0));
        let (symbol, label) = label.take_left(px(30.0), px(3.0));
        location_icon(&mut f, symbol, icon, 18.0);
        f.text_in(
            label,
            name,
            if selected {
                TextRole::Headline
            } else {
                TextRole::Body
            },
            if selected {
                color.label
            } else {
                color.secondary
            },
            Align::Start,
        );
        f.hit(
            id,
            rect,
            Role::Tab,
            name,
            true,
            Some(index == app.active_tab),
        );
        f.quiet_icon_button(
            TAB_CLOSE + index as u32,
            close.inset(Insets::xy(0.0, px(5.0))),
            Icon::Close,
            "Close tab (Ctrl+W)",
            true,
            false,
        );
    }
    let new = Rect::new(
        tab_area.left + tab_width * visible_tabs as f32,
        tab_area.top,
        px(34.0),
        tab_area.height(),
    );
    f.quiet_icon_button(
        NEW_TAB,
        new,
        Icon::Add,
        "New tab (Ctrl+T)",
        app.tabs.len() < 32,
        false,
    );
    if overflow {
        f.quiet_icon_button(
            TAB_LIST,
            new.offset(px(38.0), 0.0),
            Icon::ChevronDown,
            "Show all tabs",
            true,
            false,
        );
    }

    let nav = navigation.inset(Insets::xy(px(16.0), px(9.0)));
    let (moves, nav) = nav.take_left(px(156.0), px(12.0));
    for (index, id, icon, label, enabled) in [
        (
            0,
            BACK,
            Icon::ChevronLeft,
            "Back (Alt+Left)",
            app.history.can_back() || app.return_to_current().is_some(),
        ),
        (
            1,
            FORWARD,
            Icon::ChevronRight,
            "Forward (Alt+Right)",
            app.history.can_forward(),
        ),
        (
            2,
            UP,
            Icon::ChevronUp,
            "Up (Alt+Up)",
            app.location.as_ref().is_some_and(|l| l.parent.is_some()),
        ),
        (3, REFRESH, Icon::Refresh, "Refresh (F5)", !app.loading),
    ] {
        let rect = Rect::new(
            moves.left + px(40.0) * index as f32,
            moves.top,
            px(36.0),
            moves.height(),
        );
        f.quiet_icon_button(id, rect, icon, label, enabled, false);
    }
    let (search, address) = nav.take_right(px(260.0).min(nav.width() * 0.36), px(12.0));
    f.hit(
        SEARCH,
        search,
        Role::TextInput,
        "Search all (Ctrl+E) or this folder (Ctrl+Shift+F)",
        true,
        None,
    );
    let search_inner = field(
        &mut f,
        search,
        &app.search,
        "Search files",
        app.field == Field::Search,
        Some(Icon::Search),
    );
    let address_inner;
    let mut crumbs = Vec::new();
    f.hit(
        ADDRESS,
        address,
        Role::TextInput,
        "Address (Ctrl+L)",
        true,
        None,
    );
    if app.field == Field::Address {
        address_inner = field(
            &mut f,
            address,
            &app.address,
            "Folder path or shell: location",
            true,
            None,
        );
    } else {
        address_inner = f.field_frame(address, "", false, false, None);
        let (symbol, trail) = address_inner.take_left(px(26.0), px(4.0));
        let current = &app.tabs[app.active_tab];
        let (icon, _) = current.presentation(&app.sidebar);
        location_icon(&mut f, symbol, icon, 17.0);
        if let Some(location) = &app.location {
            // Measure from the leaf to preserve it even behind an unusually long parent.
            let mut visible = Vec::new();
            let mut room = trail.width();
            let font = f.font(TextRole::Body);
            for (name, path) in breadcrumbs(location).into_iter().rev() {
                let width = f.text.measure(&name, &font).0.ceil() + px(18.0);
                if !visible.is_empty() && width > room {
                    break;
                }
                visible.push((name, path, width.min(room)));
                room -= width + px(18.0);
            }
            let mut x = trail.left;
            for (name, path, w) in visible.into_iter().rev() {
                if !crumbs.is_empty() {
                    f.icon(
                        Rect::new(x, trail.top, px(18.0), trail.height()),
                        Icon::ChevronRight,
                        12.0,
                        color.tertiary,
                    );
                    x += px(18.0);
                }
                let rect =
                    Rect::new(x, trail.top, w, trail.height()).inset(Insets::xy(0.0, px(4.0)));
                let id = CRUMB + crumbs.len() as u32;
                f.wash(id, rect, px(5.0), true);
                f.text_in(
                    rect.inset(Insets::xy(px(8.0), 0.0)),
                    &name,
                    TextRole::Body,
                    color.label,
                    Align::Start,
                );
                f.hit(id, rect, Role::Button, &name, true, None);
                crumbs.push(path);
                x += w;
            }
        } else {
            f.text_in(
                trail,
                &current.path,
                TextRole::Body,
                color.secondary,
                Align::Start,
            );
        }
    }

    f.separator(body.left, body.right, body.top);
    f.separator(status.left, status.right, status.top);
    f.fill(sidebar, 0.0, color.well.with_alpha(color.well.a * 0.65));
    f.separator_v(sidebar.top, sidebar.bottom, sidebar.right);
    let (side_title, side_list) = sidebar
        .inset(Insets::xy(px(10.0), px(10.0)))
        .take_top(px(32.0), px(4.0));
    f.text_in(
        side_title.inset(Insets::xy(px(12.0), 0.0)),
        "Places",
        TextRole::Subheadline,
        color.secondary,
        Align::Start,
    );
    let side_h = px(36.0);
    let side_offset = app.sidebar_scroll.offset(now);
    f.scroll(side_list, &app.sidebar_scroll, now, |f, origin| {
        for index in
            model::visible_range(app.sidebar.len(), side_offset, side_list.height(), side_h)
        {
            let (name, path, icon) = &app.sidebar[index];
            let rect = Rect::new(
                origin.x,
                origin.y + index as f32 * side_h,
                side_list.width(),
                side_h - px(2.0),
            );
            let current = &app.tabs[app.active_tab].path;
            let selected = current.eq_ignore_ascii_case(path)
                || (*icon == tabs::COMPUTER && shell::is_this_pc(current));
            let id = SIDEBAR + index as u32;
            if selected {
                f.fill(rect, px(6.0), color.accent_wash);
                f.fill(
                    rect.place(px(3.0), px(18.0), Align::Start, Align::Center),
                    px(2.0),
                    color.accent,
                );
            }
            f.wash(id, rect, px(6.0), true);
            let inner = rect.inset(Insets::xy(px(10.0), 0.0));
            let inner = if *icon == tabs::DRIVE {
                inner.take_left(px(13.0), 0.0).1
            } else {
                inner
            };
            let (symbol, label) = inner.take_left(px(24.0), px(9.0));
            location_icon(f, symbol, *icon, 17.0);
            f.text_in(
                label,
                name,
                if selected {
                    TextRole::Headline
                } else {
                    TextRole::Body
                },
                color.label,
                Align::Start,
            );
            f.hit(id, rect, Role::ListBoxOption, name, true, Some(selected));
        }
        app.sidebar.len() as f32 * side_h
    });

    let this_pc = app.drive_tiles();
    let command_inner = commands.inset(Insets::xy(inset, px(10.0)));
    let (more, rest) = command_inner.take_right(px(34.0), px(6.0));
    let (preview_button, rest) = rest.take_right(px(100.0), px(16.0));
    let (modes, mut actions) = rest.take_right(px(158.0), px(10.0));
    if this_pc {
        f.text_in(
            actions,
            "Devices and drives",
            TextRole::Title3,
            color.label,
            Align::Start,
        );
    } else {
        let new_width = f.button_size("New folder", true).0;
        let (new, remaining) = actions.take_left(new_width, px(12.0));
        let writable = !app.busy && app.location.as_ref().is_some_and(|l| l.filesystem);
        if remaining.width() >= px(190.0) {
            actions = remaining;
            f.button(
                NEW,
                new,
                "New folder",
                Some(Icon::Add),
                ButtonKind::Plain,
                writable,
            );
        } else {
            let (new, remaining) = actions.take_left(px(34.0), px(12.0));
            actions = remaining;
            f.quiet_icon_button(
                NEW,
                new,
                Icon::Add,
                "New folder (Ctrl+Shift+N)",
                writable,
                false,
            );
        }
        f.separator_v(
            actions.top + px(7.0),
            actions.bottom - px(7.0),
            actions.left - px(6.0),
        );
        for (id, icon, label, enabled) in [
            (CUT, SCISSORS, "Cut (Ctrl+X)", app.can_modify_selection()),
            (
                COPY,
                Icon::Copy,
                "Copy (Ctrl+C)",
                !app.selection.items.is_empty(),
            ),
            (
                PASTE,
                Icon::Clipboard,
                "Paste (Ctrl+V)",
                writable && clipboard_has_files(),
            ),
            (
                RENAME,
                Icon::Edit,
                "Rename (F2)",
                app.can_rename_selection(),
            ),
            (
                DELETE,
                Icon::Delete,
                "Recycle (Delete)",
                app.can_modify_selection(),
            ),
        ] {
            let (rect, rest) = actions.take_left(px(36.0), px(2.0));
            actions = rest;
            f.quiet_icon_button(id, rect, icon, label, enabled && !app.busy, false);
        }
        f.segmented(
            DETAILS,
            modes,
            &["Details", "Icons"],
            usize::from(app.preferences.view == View::Icons),
        );
        f.separator_v(
            modes.top + px(6.0),
            modes.bottom - px(6.0),
            modes.right + px(8.0),
        );
    }
    let on = app.preferences.preview;
    if on {
        f.fill(preview_button, px(6.0), color.accent_wash);
    }
    f.wash(PREVIEW, preview_button, px(6.0), true);
    let (symbol, label) = preview_button
        .inset(Insets::xy(px(10.0), 0.0))
        .take_left(px(20.0), px(6.0));
    f.icon(
        symbol,
        PREVIEW_ICON,
        18.0,
        if on { color.accent } else { color.secondary },
    );
    f.text_in(
        label,
        "Preview",
        TextRole::Callout,
        color.label,
        Align::Start,
    );
    f.hit(
        PREVIEW,
        preview_button,
        Role::Switch,
        "Preview pane (Alt+P)",
        true,
        Some(on),
    );
    f.quiet_icon_button(MORE, more, Icon::More, "More actions", true, false);
    f.separator(commands.left, commands.right, commands.bottom);

    let details = !this_pc && app.preferences.view == View::Details;
    let (heading, content) = main.take_top(px(if details { 40.0 } else { 8.0 }), 0.0);
    let content = content.inset(Insets::xy(inset, px(3.0)));
    let widths = column_widths(app, content.width());
    let mut boundaries = Vec::new();
    if details {
        f.separator(
            heading.left + inset,
            heading.right - inset,
            heading.bottom - px(1.0),
        );
        let mut x = heading.left + inset;
        let modified = if widths[1] < px(120.0) {
            "Date"
        } else {
            "Date modified"
        };
        for (index, name) in ["Name", modified, "Type", "Size"].into_iter().enumerate() {
            let rect = Rect::new(
                x,
                heading.top + px(4.0),
                widths[index],
                heading.height() - px(8.0),
            );
            let label = if app.sort.column as usize == index {
                format!("{name}  {}", if app.sort.descending { "↓" } else { "↑" })
            } else {
                name.into()
            };
            let id = HEADER + index as u32;
            f.wash(id, rect, px(5.0), true);
            let size_column = index == 3;
            let mut label_rect = rect.inset(Insets::xy(px(10.0), 0.0));
            if size_column {
                label_rect.right -= px(4.0);
            }
            f.text_in(
                label_rect,
                &label,
                TextRole::Subheadline,
                color.secondary,
                if size_column {
                    Align::End
                } else {
                    Align::Start
                },
            );
            f.hit(id, rect, Role::Button, &label, true, None);
            x += widths[index];
            if index < 3 {
                boundaries.push(x);
            }
        }
    }

    let mut rows = Vec::new();
    let mut size_tooltip = None;
    let indexed = app.indexed && !app.query_text.is_empty();
    let max_exact = if indexed {
        app.shown
            .iter()
            .filter(|e| e.directory)
            .filter_map(|e| e.size.and_then(model::Size::exact))
            .max()
    } else {
        app.sizes
            .values()
            .copied()
            .filter_map(model::Size::exact)
            .max()
    }
    .unwrap_or(1)
    .max(1);
    let (row_height, columns) = if this_pc {
        (
            px(100.0),
            (content.width() / px(300.0)).floor().max(1.0) as usize,
        )
    } else if app.preferences.view == View::Details {
        let subtitle = if indexed {
            f.line(TextRole::Footnote)
        } else {
            0.0
        };
        (
            px(34.0).max(f.line(TextRole::Body) + subtitle + px(10.0)),
            1,
        )
    } else {
        (
            px(96.0) + 2.0 * f.line(TextRole::Callout),
            (content.width() / px(120.0)).floor().max(1.0) as usize,
        )
    };
    let count = app.shown.len().div_ceil(columns);
    let old_offset = app.scroll.offset(now);
    app.scroll
        .set_extent(count as f32 * row_height, content.height());
    if (columns != app.geometry.grid_columns || row_height != app.geometry.row)
        && app.geometry.row > 0.0
        && !app.shown.is_empty()
    {
        let first = (old_offset / app.geometry.row).floor() as usize * app.geometry.grid_columns;
        let anchor = app
            .selection
            .focus
            .filter(|&i| {
                let y = (i / app.geometry.grid_columns.max(1)) as f32 * app.geometry.row;
                y + app.geometry.row > old_offset && y < old_offset + app.geometry.viewport.height()
            })
            .unwrap_or(first);
        let top = (anchor / columns) as f32 * row_height;
        app.scroll.reset();
        app.scroll.scroll_by(top, false, now);
    }
    let offset = app.scroll.offset(now);
    let icon_size = app.icon_size();
    let alternate = px(if details { 72.0 } else { 20.0 }) as i32;
    if app.shown.is_empty() {
        if let Some(error) = &app.error {
            f.empty(
                content,
                Some(Icon::Warning),
                "Couldn’t open this location",
                Some(error),
            );
        } else if app.loading {
            f.empty(
                content,
                Some(Icon::Folder),
                "Opening folder…",
                Some("Files will appear as they arrive."),
            );
        } else if !app.query_text.is_empty() {
            f.empty(
                content,
                Some(Icon::Search),
                "No matching files",
                Some("Try another name, or clear the search."),
            );
        } else {
            f.empty(
                content,
                Some(Icon::Folder),
                "This folder is empty",
                Some("Create a folder or paste files here."),
            );
        }
    }
    f.scroll(content, &app.scroll, now, |f, origin| {
        for row in model::visible_range(count, offset, content.height(), row_height) {
            for column in 0..columns {
                let index = row * columns + column;
                let Some(entry) = app.shown.get(index) else {
                    break;
                };
                let cell_width = content.width() / columns as f32;
                let left = (origin.x + column as f32 * cell_width).round();
                let right = (origin.x + (column + 1) as f32 * cell_width).round();
                let rect = Rect::new(
                    left,
                    (origin.y + row as f32 * row_height).round(),
                    right - left,
                    row_height - px(2.0),
                );
                rows.push((index, rect.intersect(content)));
                let id = ITEM + index as u32;
                let selected = app.selection.items.contains(&index);
                if selected {
                    f.fill(rect, px(5.0), color.accent_wash);
                }
                f.wash(id, rect, px(5.0), true);
                if app.selection.focus == Some(index) && app.interaction.focus_visible {
                    f.focus_ring(id, rect, px(5.0));
                }
                let decoration = app.decorations.get(entry, icon_size, alternate);
                let name = decoration.map_or(entry.name.as_str(), |d| d.name.as_str());
                let label_color = if entry.hidden {
                    color.secondary
                } else {
                    color.label
                };
                let image = decoration.and_then(|d| d.image.as_ref());
                let placeholder = |f: &mut Frame<'_>, slot, size| {
                    if entry.directory {
                        location_icon(f, slot, tabs::identity(&entry.path, &app.sidebar).0, size);
                    } else {
                        f.icon(slot, Icon::File, size, color.secondary);
                    }
                };
                if this_pc {
                    let inner = rect.inset(Insets::xy(px(14.0), px(12.0)));
                    let (slot, text) = inner.take_left(px(36.0), px(14.0));
                    let icon_rect = slot.place(px(32.0), px(32.0), Align::Center, Align::Center);
                    if let Some(image) = image {
                        f.push(Op::Image {
                            rect: fit_image(icon_rect, image.width, image.height),
                            image: image.clone(),
                            opacity: 1.0,
                            source: None,
                        });
                    } else {
                        placeholder(f, icon_rect, 30.0);
                    }
                    f.text_in(
                        Rect::new(text.left, text.top, text.width(), px(26.0)),
                        name,
                        TextRole::Body,
                        label_color,
                        Align::Start,
                    );
                    if shell::drive_root(&entry.path) {
                        let space = app.drive_spaces.get(&entry.path);
                        let bar = Rect::new(text.left, text.top + px(34.0), text.width(), px(5.0));
                        f.fill(bar, px(2.0), color.fill);
                        if let Some(Some(space)) = space {
                            f.fill(
                                Rect::new(
                                    bar.left,
                                    bar.top,
                                    bar.width() * space.used(),
                                    bar.height(),
                                ),
                                px(2.0),
                                if space.used() >= 0.9 {
                                    color.destructive
                                } else {
                                    color.accent
                                },
                            );
                        }
                        let label = match space {
                            Some(Some(space)) => space.label(),
                            Some(None) => "Space unavailable".into(),
                            None => "Checking space…".into(),
                        };
                        f.text_in(
                            Rect::new(text.left, text.top + px(44.0), text.width(), px(22.0)),
                            &label,
                            TextRole::Footnote,
                            color.secondary,
                            Align::Start,
                        );
                    }
                } else if app.preferences.view == View::Details {
                    let icon_rect = rect.inset(Insets::xy(px(8.0), 0.0)).place(
                        px(20.0),
                        px(20.0),
                        Align::Start,
                        Align::Center,
                    );
                    if let Some(image) = image {
                        f.push(Op::Image {
                            rect: fit_image(icon_rect, image.width, image.height),
                            image: image.clone(),
                            opacity: if entry.hidden { 0.6 } else { 1.0 },
                            source: None,
                        });
                    } else {
                        placeholder(f, icon_rect, 18.0);
                    }
                    let name_rect = Rect::new(
                        rect.left + px(38.0),
                        rect.top,
                        widths[0] - px(48.0),
                        rect.height(),
                    );
                    // Indexed hits can share a filename. Show the parent before the
                    // user has to open one to discover which copy it is.
                    if indexed && let Some(parent) = std::path::Path::new(&entry.path).parent() {
                        let (title, subtitle) = name_rect
                            .inset(Insets::xy(0.0, px(4.0)))
                            .take_top(f.line(TextRole::Body), 0.0);
                        f.text_in(title, name, TextRole::Body, label_color, Align::Start);
                        f.text_in(
                            subtitle,
                            &parent.to_string_lossy(),
                            TextRole::Footnote,
                            color.secondary,
                            Align::Start,
                        );
                    } else {
                        f.text_in(name_rect, name, TextRole::Body, label_color, Align::Start);
                    }
                    let mut x = rect.left + widths[0];
                    let modified = shell::modified_label(entry.modified);
                    let date = if widths[1] < px(135.0) {
                        modified
                            .split_once(' ')
                            .map_or(modified.as_str(), |(date, _)| date)
                    } else {
                        &modified
                    };
                    f.text_in(
                        Rect::new(x + px(10.0), rect.top, widths[1] - px(20.0), rect.height()),
                        date,
                        TextRole::Callout,
                        color.secondary,
                        Align::Start,
                    );
                    x += widths[1];
                    let kind = decoration
                        .filter(|d| !d.kind.is_empty())
                        .map_or(entry.kind.as_str(), |d| d.kind.as_str());
                    // Prefer the actual extension over a clipped, localized file type.
                    let extension = (widths[2] < px(121.0) && !entry.directory)
                        .then(|| std::path::Path::new(&entry.path).extension())
                        .flatten()
                        .and_then(|ext| ext.to_str())
                        .filter(|ext| !ext.is_empty() && ext.len() <= 8)
                        .map(str::to_ascii_uppercase);
                    f.text_in(
                        Rect::new(x + px(10.0), rect.top, widths[2] - px(20.0), rect.height()),
                        extension.as_deref().unwrap_or(kind),
                        TextRole::Callout,
                        color.secondary,
                        Align::Start,
                    );
                    x += widths[2];
                    let size = model::Size::resolve(
                        entry.size,
                        app.sizes.get(&entry.path).copied(),
                        app.indexed && !app.query_text.is_empty(),
                    );
                    let size_rect =
                        Rect::new(x + px(3.0), rect.top, widths[3] - px(17.0), rect.height());
                    if entry.directory
                        && let Some(bytes) = size.and_then(model::Size::exact)
                    {
                        let bar = ((widths[3] - px(24.0))
                            * (bytes as f64 / max_exact as f64).min(1.0) as f32)
                            .max(px(2.0));
                        f.fill(
                            Rect::new(x + px(10.0), rect.bottom - px(5.0), bar, px(2.0)),
                            px(1.0),
                            color.accent.with_alpha(0.28),
                        );
                    }
                    if size == Some(model::Size::Excluded) && app.interaction.hover == Some(id) {
                        size_tooltip = Some(size_rect.intersect(content));
                    }
                    f.text_in(
                        size_rect,
                        &size.map(model::Size::label).unwrap_or_default(),
                        TextRole::Callout,
                        if size == Some(model::Size::Excluded) {
                            color.tertiary
                        } else {
                            color.secondary
                        },
                        Align::End,
                    );
                } else {
                    let inner = rect.inset(Insets::xy(px(7.0), px(8.0)));
                    let (slot, label) = inner.take_top(px(72.0), px(6.0));
                    if let Some(image) = image {
                        f.push(Op::Image {
                            rect: fit_image(slot, image.width, image.height),
                            image: image.clone(),
                            opacity: if entry.hidden { 0.6 } else { 1.0 },
                            source: None,
                        });
                    } else {
                        placeholder(f, slot, 48.0);
                    }
                    caption(f, label, name, label_color);
                }
                f.hit(id, rect, Role::ListBoxOption, name, true, Some(selected));
            }
        }
        count as f32 * row_height
    });
    if let Some(Drag::Rubber { start, now, .. }) = &app.drag {
        let rubber = Rect {
            left: start.x.min(now.x),
            right: start.x.max(now.x),
            top: start.y.min(now.y),
            bottom: start.y.max(now.y),
        }
        .intersect(content);
        f.fill(rubber, 0.0, color.accent_wash);
    }

    let status_inner = status.inset(Insets::xy(px(18.0), 0.0));
    let n = app.shown.len();
    let suffix = if n == 1 { "" } else { "s" };
    let count = if !app.query_text.is_empty() {
        format!(
            "{n} result{suffix} · {}",
            if app.indexed {
                "Indexed files"
            } else {
                "This folder"
            }
        )
    } else if app.loading {
        format!("{n} item{suffix} · Loading…")
    } else {
        format!("{n} item{suffix}")
    };
    let selected = if app.selection.items.is_empty() {
        String::new()
    } else {
        let total = model::Size::total(
            app.selection
                .items
                .iter()
                .filter_map(|i| app.shown.get(*i))
                .map(|e| {
                    model::Size::resolve(
                        e.size,
                        app.sizes.get(&e.path).copied(),
                        app.indexed && !app.query_text.is_empty(),
                    )
                }),
        );
        format!(
            "  ·  {} selected · {}",
            app.selection.items.len(),
            total.label()
        )
    };
    let message = app.error.as_ref().filter(|_| !app.shown.is_empty());
    let text = message.map_or(app.status.as_str(), String::as_str);
    let (notice, counts) = if text.is_empty() {
        (Rect::default(), status_inner)
    } else {
        let width = f.text.measure(text, &f.font(TextRole::Footnote)).0.ceil();
        status_inner.take_right(width.min(status_inner.width() * 0.55), px(16.0))
    };
    f.text_in(
        counts,
        &format!("{count}{selected}"),
        TextRole::Footnote,
        color.secondary,
        Align::Start,
    );
    if !text.is_empty() {
        f.text_in(
            notice,
            text,
            TextRole::Footnote,
            if message.is_some() {
                color.destructive
            } else {
                color.secondary
            },
            Align::End,
        );
    }

    let mut preview_body = Rect::default();
    if app.preferences.preview && !app.quick_look {
        preview_body = preview_panel(&mut f, app, preview, now, false);
    }
    if app.quick_look {
        f.fill(bounds, 0.0, color.shadow.with_alpha(0.46));
        let panel = bounds.inset(Insets::xy(px(64.0), px(40.0)));
        f.fill(panel, px(14.0), color.elevated.with_alpha(1.0));
        f.list.hits.clear();
        preview_body = preview_panel(&mut f, app, panel, now, true);
    } else if let Some(rect) = size_tooltip {
        f.tooltip(
            rect,
            "Not indexed (excluded)",
            bounds.inset(Insets::all(px(8.0))),
        );
    } else if let Some(hit) = app
        .interaction
        .hover
        .and_then(|id| f.list.hits.iter().find(|h| h.id == id))
        .cloned()
        && !hit.label.is_empty()
    {
        let tip = match hit.id {
            DETAILS => Some("Details (Ctrl+Shift+6)"),
            ICONS => Some("Icons (Ctrl+Shift+2)"),
            id if id < HEADER || (TAB_CLOSE..TAB_CLOSE + 32).contains(&id) => {
                Some(hit.label.as_ref())
            }
            id if (TAB..TAB + 32).contains(&id) => app
                .tabs
                .get((id - TAB) as usize)
                .map(|tab| tab.path.as_str()),
            id if indexed && id >= ITEM => app
                .shown
                .get((id - ITEM) as usize)
                .map(|entry| entry.path.as_str()),
            _ => None,
        };
        if let Some(tip) = tip {
            let text = f
                .text
                .fit(tip, &f.font(TextRole::Footnote), bounds.width() - px(48.0));
            f.tooltip(hit.rect, &text, bounds.inset(Insets::all(px(8.0))));
        }
    }
    let mut edit = Rect::default();
    if matches!(app.field, Field::Rename(_) | Field::NewFolder) {
        f.fill(bounds, 0.0, color.shadow.with_alpha(0.30));
        let panel = bounds.place(
            px(440.0),
            px(if app.error.is_some() { 214.0 } else { 182.0 }),
            Align::Center,
            Align::Center,
        );
        f.fill(panel, px(14.0), color.elevated);
        let inner = panel.inset(Insets::all(px(22.0)));
        let (heading, inner) = inner.take_top(px(32.0), px(10.0));
        f.text_in(
            heading,
            if app.field == Field::NewFolder {
                "New folder"
            } else {
                "Rename"
            },
            TextRole::Title3,
            color.label,
            Align::Start,
        );
        let (well, mut buttons) = inner.take_top(px(38.0), px(16.0));
        edit = field(&mut f, well, &app.editor, "Name", true, None);
        f.hit(EDIT_FIELD, well, Role::TextInput, "Name", true, None);
        if let Some(error) = &app.error {
            let (notice, rest) = buttons.take_top(px(24.0), px(8.0));
            f.text_in(
                notice,
                error,
                TextRole::Footnote,
                color.destructive,
                Align::Start,
            );
            buttons = rest;
        }
        let (save, remaining) = buttons.take_right(px(96.0), px(8.0));
        let cancel = remaining.take_right(px(86.0), 0.0).0;
        f.button(
            SUBMIT,
            save,
            if app.field == Field::NewFolder {
                "Create"
            } else {
                "Save"
            },
            None,
            ButtonKind::Filled,
            true,
        );
        f.button(CANCEL, cancel, "Cancel", None, ButtonKind::Plain, true);
        // Modal hits exclude the obscured file list.
        f.list
            .hits
            .retain(|h| h.id == SUBMIT || h.id == CANCEL || h.id == EDIT_FIELD);
    }
    app.geometry = Geometry {
        tabs,
        preview: preview_body,
        preview_pane: preview,
        viewport: content,
        address: address_inner,
        search: search_inner,
        edit,
        columns: boundaries,
        rows,
        crumbs,
        row: row_height,
        grid_columns: columns,
    };
    f.list.focus = match app.field {
        Field::Address => Some(ADDRESS),
        Field::Search => Some(SEARCH),
        Field::Rename(_) | Field::NewFolder => Some(EDIT_FIELD),
        Field::None => app.selection.focus.map(|index| ITEM + index as u32),
    }
    .filter(|id| f.list.hits.iter().any(|hit| hit.id == *id));
    let mut list = f.list;
    // All content, including caption hover and opaque panels, shares the glass contour.
    list.ops = vec![Op::RoundedClipped {
        rect: bounds,
        radius,
        ops: list.ops.into(),
    }];
    list
}

fn preview_panel(f: &mut Frame<'_>, app: &App, area: Rect, now: Instant, large: bool) -> Rect {
    let s = app.surface.scale();
    let px = |v: f32| (v * s).round();
    let color = f.theme.color;
    if !large {
        f.fill(area, 0.0, color.well);
        f.separator_v(area.top, area.bottom, area.left);
    }
    let entry = app.preview_entry();
    let area = area.inset(Insets::xy(px(16.0), px(10.0)));
    let (heading, rest) = area.take_top(px(32.0), px(12.0));
    let (close, mut label) = heading.take_right(px(if large { 108.0 } else { 32.0 }), px(4.0));
    if !large && entry.is_some_and(|e| !e.directory) {
        let (expand, remaining) = label.take_right(px(32.0), px(6.0));
        label = remaining;
        f.quiet_icon_button(
            LOOK_OPEN,
            expand,
            Icon::Resize,
            "Quick look (Space)",
            true,
            false,
        );
    }
    let title = if large {
        entry.map_or("Quick look", |e| e.name.as_str())
    } else {
        let (symbol, text) = label.take_left(px(20.0), px(8.0));
        f.icon(symbol, PREVIEW_ICON, 17.0, color.secondary);
        label = text;
        "Preview"
    };
    f.text_in(label, title, TextRole::Headline, color.label, Align::Start);
    if large {
        let (previous, tail) = close.take_left(px(32.0), px(4.0));
        let (next, close) = tail.take_left(px(32.0), px(4.0));
        f.quiet_icon_button(
            LOOK_PREVIOUS,
            previous,
            Icon::ChevronLeft,
            "Previous file",
            true,
            false,
        );
        f.quiet_icon_button(
            LOOK_NEXT,
            next,
            Icon::ChevronRight,
            "Next file",
            true,
            false,
        );
        f.quiet_icon_button(
            LOOK_CLOSE,
            close,
            Icon::Close,
            "Close quick look (Space/Esc)",
            true,
            false,
        );
    } else {
        f.quiet_icon_button(
            PREVIEW_CLOSE,
            close,
            Icon::Close,
            "Close preview pane (Alt+P)",
            true,
            false,
        );
    }
    f.separator(heading.left, heading.right, heading.bottom + px(6.0));
    let Some(entry) = entry else {
        let empty = rest.place(rest.width(), px(124.0), Align::Center, Align::Center);
        let count = app.selection.items.len();
        if count > 1 {
            f.empty(
                empty,
                Some(Icon::Layers),
                &format!("{count} items selected"),
                Some("Select one item to preview it."),
            );
        } else {
            f.empty(
                empty,
                Some(PREVIEW_ICON),
                "Select an item",
                Some("See a file preview or folder details here."),
            );
        }
        return Rect::default();
    };
    let (footer, stage) = rest.take_bottom(px(if large { 26.0 } else { 78.0 }), px(10.0));
    let body = if large {
        stage
    } else {
        f.fill(stage, px(8.0), color.surface.with_alpha(0.65));
        stage.inset(Insets::all(px(12.0)))
    };
    let (metadata, info) = if large {
        (Rect::default(), footer)
    } else {
        footer.take_top(px(50.0), px(2.0))
    };
    if !large {
        let (name, details) = metadata.take_top(px(26.0), 0.0);
        f.text_in(
            name,
            &entry.name,
            TextRole::Headline,
            color.label,
            Align::Start,
        );
        let size = model::Size::resolve(
            entry.size,
            app.sizes.get(&entry.path).copied(),
            app.indexed && !app.query_text.is_empty(),
        );
        let kind = if shell::drive_root(&entry.path) {
            "Drive"
        } else {
            &entry.kind
        };
        let detail = if let Some(Some(space)) = app.drive_spaces.get(&entry.path) {
            space.label()
        } else if let Some(size) = size {
            format!("{kind}  ·  {}", size.label())
        } else {
            kind.to_owned()
        };
        f.text_in(
            details,
            &detail,
            TextRole::Callout,
            color.secondary,
            Align::Start,
        );
    }
    let modified = shell::modified_label(entry.modified);
    let hint = match &app.preview_content {
        Some(crate::preview::Content::Text {
            truncated: true, ..
        }) => "First 64 KB".to_owned(),
        _ if !modified.is_empty() => format!("Modified {modified}"),
        _ => entry.path.clone(),
    };
    f.text_in(
        info,
        &hint,
        TextRole::Footnote,
        color.secondary,
        Align::Start,
    );
    if entry.directory {
        let (icon, _) = tabs::identity(&entry.path, &app.sidebar);
        location_icon(f, body, icon, 56.0);
        return body;
    }
    match &app.preview_content {
        Some(crate::preview::Content::Image(image)) => {
            let scale = (body.width() / image.width as f32)
                .min(body.height() / image.height as f32)
                .min(1.0);
            let rect = body.place(
                (image.width as f32 * scale).round(),
                (image.height as f32 * scale).round(),
                Align::Center,
                Align::Center,
            );
            f.push(Op::Image {
                rect,
                image: image.clone(),
                opacity: 1.0,
                source: None,
            });
        }
        Some(crate::preview::Content::Text { lines, .. }) => {
            let line = px(20.0);
            let style = TextStyle::new("Cascadia Mono", px(12.0));
            let character = f.text.measure("M", &style).0.max(1.0);
            let columns = ((body.width() - px(6.0)) / character).floor().max(1.0) as usize;
            let mut cache = app.preview_wrapped.borrow_mut();
            if cache.0 != columns || (cache.1.is_empty() && !lines.is_empty()) {
                cache.1 = crate::preview::wrapped(lines, columns);
                cache.0 = columns;
            }
            let wrapped = &cache.1;
            app.preview_scroll
                .set_extent(wrapped.len() as f32 * line, body.height());
            let offset = app.preview_scroll.offset(now);
            f.scroll(body, &app.preview_scroll, now, |f, origin| {
                for i in model::visible_range(wrapped.len(), offset, body.height(), line) {
                    f.push(Op::Text {
                        rect: Rect::new(origin.x, origin.y + i as f32 * line, body.width(), line),
                        text: wrapped[i].clone().into(),
                        style: style.clone(),
                        color: color.label,
                    });
                }
                wrapped.len() as f32 * line
            });
        }
        Some(crate::preview::Content::Other) => {
            f.empty(
                body,
                Some(Icon::File),
                "No preview available",
                Some("Open this file with its default app."),
            );
        }
        Some(crate::preview::Content::Error(error)) => {
            f.empty(
                body,
                Some(Icon::Warning),
                "Couldn’t preview this file",
                Some(error),
            );
        }
        None => {
            f.empty(body, Some(Icon::Photo), "Loading preview…", None);
        }
    }
    body
}

fn breadcrumbs(location: &shell::Location) -> Vec<(String, String)> {
    if !location.filesystem {
        return vec![(location.name.clone(), location.path.clone())];
    }
    let path = std::path::Path::new(&location.path);
    let mut current = std::path::PathBuf::new();
    let mut result: Vec<(String, String)> = Vec::new();
    for component in path.components() {
        current.push(component);
        if matches!(component, std::path::Component::RootDir) {
            if let Some(last) = result.last_mut() {
                last.1 = current.to_string_lossy().into_owned();
            }
            continue;
        }
        result.push((
            component.as_os_str().to_string_lossy().into_owned(),
            current.to_string_lossy().into_owned(),
        ));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resized_detail_columns_stay_inside_the_viewport_without_losing_icon_space() {
        let narrow = [200.0, 120.0, 90.0, 80.0];
        assert_eq!(resize_columns(narrow, 0, 40.0), [240.0, 80.0, 90.0, 80.0]);
        assert_eq!(resize_columns(narrow, 2, 99.0), [200.0, 120.0, 110.0, 60.0]);
        let widths = fit_columns([75.0, 700.0, 700.0, 400.0], 927.0, 1.25);
        assert_eq!(widths[0], 75.0);
        assert_eq!(widths.iter().sum::<f32>(), 927.0);
        assert!(widths.iter().all(|w| w.fract() == 0.0));
    }

    #[test]
    fn shell_images_keep_aspect_and_snap_to_the_center_of_the_slot() {
        for size in [20.0, 25.0, 32.0, 72.0, 90.0, 108.0] {
            let slot = Rect::new(17.0, 31.0, size + 35.0, size);
            for (width, height) in [(80, 40), (32, 32), (10, 30)] {
                let image = fit_image(slot, width, height);
                assert_eq!(image.width().max(image.height()), size);
                assert!((image.center().x - slot.center().x).abs() <= 0.5);
                assert!((image.center().y - slot.center().y).abs() <= 0.5);
                let expected = size * width.min(height) as f32 / width.max(height) as f32;
                assert!((image.width().min(image.height()) - expected).abs() <= 0.5);
            }
        }
    }

    #[test]
    fn grid_wrap_centers_each_caption_line_independently_at_fractional_dpi() {
        let mut ui = Ui::new().unwrap();
        let theme = Theme::new(Style::Liquid, Scheme::Dark, glaze_ui::theme::SYSTEM_BLUE);
        let interaction = Interaction::default();
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut f = Frame::new(&mut ui.text, &theme, scale, &interaction);
            let font = f.font(TextRole::Callout);
            let line = f.line(TextRole::Callout);
            let width = f.text.measure("University ", &font).0.ceil() + 1.0;
            let area = Rect::new(14.0, 10.0, width, line * 2.0);
            caption(&mut f, area, "University labs", theme.color.label);
            let lines = f
                .list
                .ops
                .iter()
                .filter_map(|op| match op {
                    Op::Text { rect, .. } => Some(*rect),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(lines.len(), 2);
            for (index, rect) in lines.iter().enumerate() {
                assert!((rect.center().x - area.center().x).abs() <= 0.51);
                let y = area.top + line * (index as f32 + 0.5);
                assert!((rect.center().y - y).abs() <= 0.51);
            }
        }
    }
}
