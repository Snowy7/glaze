use crate::{
    app::App,
    catalog::{self, Item},
};
use glaze_app::{
    Window,
    glaze_ui::{
        Image, Role, TextRole,
        el::{
            self, Align, El, Handled, Justify, KeyCode, Paint, TextAlign, Tx, col, icon, row, text,
            token,
        },
        icons::Icon,
    },
    kit::{Button, ButtonKind, Dialog, Menu, MenuItem},
    parts::{self, TitleBar},
    when,
};
use std::{sync::Arc, time::SystemTime};

const PANEL: Paint = Paint::Theme(|theme| theme.color.surface.with_alpha(0.94));

fn line<M>() -> El<M> {
    el::el().w_full().h(1.).fill(token::SEPARATOR)
}
fn cap<M>(key: &'static str) -> El<M> {
    row()
        .h(24.)
        .pad_x(8.)
        .radius(6.)
        .align(Align::Center)
        .fill(token::FILL)
        .child(text(key).font(TextRole::Footnote))
}
fn shortcut(label: &'static str, key: &'static str) -> El<App> {
    row()
        .align(Align::Center)
        .gap(5.)
        .child(text(label).grow(1.).color(token::SECONDARY))
        .children(["Ctrl", "Alt", key].map(cap))
}

pub fn row_key(i: usize) -> String {
    format!("result/{i}")
}

/// Window titles can contain a whole document heading. Keep complete words in
/// the list, with the original title available for search and in the tooltip.
fn window_title(title: &str) -> El<App> {
    let title = title.to_owned();
    el::paint(move |frame, rect, _| {
        let font = frame.font(TextRole::Body);
        let mut label = frame.text.fit(&title, &font, rect.width());
        if let Some(prefix) = label.strip_suffix('…')
            && title
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with(char::is_alphanumeric))
            && let Some((words, _)) = prefix.rsplit_once(char::is_whitespace)
        {
            label = format!("{}…", words.trim_end()).into();
        }
        frame.text_in(
            rect,
            &label,
            TextRole::Body,
            frame.theme.color.label,
            glaze_app::glaze_ui::layout::Align::Start,
        );
    })
    .w(0.)
    .h(24.)
    .grow(1.)
}

pub fn preview(m: &App) -> El<App> {
    let running = m.running();
    let compact = m.window.size().1 < 550.;
    let gap = if compact { 12. } else { 20. };
    let mut actions = row().align(Align::Center).gap(10.).child(
        Button::new(if m.busy {
            "Please wait…"
        } else if running {
            "Resume session"
        } else {
            "Start session"
        })
        .key("start")
        .disabled(m.busy)
        .on_press(|m: &mut App| {
            if m.running() {
                m.start()
            } else {
                m.confirm = true
            }
        })
        .build()
        .h(38.)
        .pad_x(20.),
    );
    if running {
        actions = actions.child(
            Button::new("End session")
                .key("end")
                .kind(ButtonKind::Gray)
                .disabled(m.busy)
                .on_press(|m: &mut App| m.end(false))
                .build()
                .h(38.),
        );
    }
    let mut main = col().w(424.).gap(gap).align(Align::Start)
        .child(icon(Icon::Desktop).size(if compact {34.} else {44.}).color(token::ACCENT))
        .child(col().gap(8.).w_full()
            .child(text(if running {"Your session"}else{"A separate desktop"}).font(TextRole::Title1))
            .child(text(if running {
                "Your apps stay open when you return to Windows. Close them on the other desktop to end this session."
            } else {
                "Open a second desktop with its own Glaze launcher. Your Windows desktop and apps stay open here."
            }).w_full().wrap(4).color(token::SECONDARY)))
        .child(actions);
    if let Some(note) = &m.note {
        main = main.child(
            text(note.clone())
                .wrap(4)
                .w_full()
                .color(parts::DANGER)
                .font(TextRole::Callout),
        );
    }
    let shortcuts = col()
        .w_full()
        .gap(9.)
        .child(shortcut("Return to Windows", "End"))
        .child(shortcut("Show Glaze", "Home"));
    let warning = "Experimental. Save your work first. A lock screen or a Windows restriction can prevent your return.";
    main = main.child(line()).child(shortcuts).child(
        text(warning)
            .w_full()
            .wrap(4)
            .font(TextRole::Footnote)
            .color(token::SECONDARY),
    );
    let mut body = row()
        .w_full()
        .h_full()
        .align(Align::Center)
        .justify(Justify::Center)
        .gap(if m.window.size().0 >= 900. { 64. } else { 30. })
        .pad_x(28.)
        .child(main);
    if running {
        let n = m.windows.len();
        let mut open = col()
            .gap(10.)
            .w((m.window.size().0 - 515.).clamp(210., 360.))
            .h(if compact { 288. } else { 352. })
            .child(
                text(match n {
                    0 => "Open windows".into(),
                    1 => "1 open window".into(),
                    _ => format!("{n} open windows"),
                })
                .font(TextRole::Headline)
                .h(22.),
            );
        open = if n == 0 {
            open.child(
                text("No apps are open. You can end this session.")
                    .wrap(3)
                    .color(token::SECONDARY),
            )
        } else {
            open.child(
                el::variable_list("windows", &m.rows, |i| {
                    let title = &m.windows[i].title;
                    row()
                        .h(32.)
                        .align(Align::Center)
                        .gap(10.)
                        .child(icon(Icon::Window).size(16.).color(token::SECONDARY))
                        .child(
                            window_title(title)
                                .role(Role::Label)
                                .label(title.clone())
                                .tooltip(title.clone()),
                        )
                })
                .w_full()
                .h(0.)
                .grow(1.),
            )
        };
        body = body.child(open);
    }
    let confirm = m.confirm.then(|| {
        let detail = "Ctrl+Alt+End returns to Windows. Ctrl+Alt+Home shows Glaze. The desktop uses your account without Explorer. Some apps may open here instead.";
        Dialog::new("Start a separate desktop?",detail,|m:&mut App|m.confirm=false)
            .confirm("Start session",App::start).build()
    });
    parts::page(&m.window, TitleBar::new("Desktop Preview"), body)
        .on_key(keys)
        .overlay(confirm)
}

fn background<M>(window: &Window, wallpaper: &Option<Arc<Image>>) -> El<M> {
    let mut base = col().w_full().h_full().fill(token::SURFACE);
    if let Some(picture) = wallpaper {
        let (w, h) = window.size();
        let factor = (w / picture.width as f32).max(h / picture.height as f32);
        let (iw, ih) = (
            picture.width as f32 * factor,
            picture.height as f32 * factor,
        );
        base = base.child(
            el::image(picture.clone())
                .w(iw)
                .h(ih)
                .absolute((w - iw) / 2., (h - ih) / 2.),
        );
    }
    base
}

fn back<M: 'static>(press: fn(&mut M)) -> El<M> {
    Button::new("Return to Windows")
        .key("return")
        .icon(Icon::ChevronLeft)
        .on_press(press)
        .build()
        .tooltip("Return to Windows (Ctrl+Alt+End)")
}

pub fn side<M: 'static>(
    window: &Window,
    wallpaper: &Option<Arc<Image>>,
    home: fn(&mut M),
    return_home: fn(&mut M),
) -> El<M> {
    background(window, wallpaper)
        .align(Align::Center)
        .justify(Justify::End)
        .pad_y(28.)
        .child(
            row()
                .pad(8.)
                .gap(8.)
                .radius(16.)
                .fill(PANEL)
                .child(
                    Button::new("Show Glaze")
                        .key("home")
                        .kind(ButtonKind::Gray)
                        .on_press(home)
                        .build(),
                )
                .child(back(return_home)),
        )
}

fn bar(m: &App) -> El<App> {
    let now = if m.fixture {
        windows::Win32::Foundation::SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDay: 21,
            wHour: 10,
            wMinute: 42,
            ..Default::default()
        }
    } else {
        when::local(SystemTime::now())
    };
    let mut bar = row()
        .w_full()
        .h(58.)
        .pad_x(16.)
        .gap(14.)
        .align(Align::Center)
        .fill(PANEL)
        .child(
            text(when::time(&now))
                .font(TextRole::Headline)
                .tooltip(when::date(&now)),
        );
    let max = ((m.window.size().0 - 340.) / 150.).clamp(1., 7.) as usize;
    let mut windows = row().align(Align::Center).min_w(0.).grow(1.).gap(4.);
    for (i, window) in m.windows.iter().take(max).enumerate() {
        let item = Item::Window(window.clone());
        let menu = item.clone();
        windows = windows.child(
            row()
                .key(format!("bar/{i}"))
                .h(32.)
                .pad_x(10.)
                .gap(8.)
                .max_w(192.)
                .min_w(0.)
                .align(Align::Center)
                .radius(8.)
                .role(Role::Button)
                .label(window.title.clone())
                .tooltip(window.title.clone())
                .on_press(move |m: &mut App| m.open(&item))
                .on_context_menu(move |m: &mut App, x, y| m.menu = Some((menu.clone(), x, y)))
                .child(icon(Icon::Window).size(16.).color(token::SECONDARY))
                .child(
                    text(window.title.split(" — ").next().unwrap_or_default())
                        .min_w(0.)
                        .font(TextRole::Callout),
                ),
        );
    }
    if m.windows.len() > max {
        windows = windows.child(
            Button::new(format!("+{}", m.windows.len() - max))
                .key("more")
                .kind(ButtonKind::Gray)
                .on_press(|m: &mut App| {
                    m.query.clear();
                    m.rank(true);
                    m.window.focus("search");
                })
                .build()
                .tooltip("Search all open windows"),
        );
    }
    bar = bar.child(parts::rule()).child(windows);
    bar.child(back(App::back))
}

fn result(m: &App, i: usize) -> El<App> {
    let item = &m.items[i];
    let glyph = match item {
        Item::Window(_) => icon(Icon::Window),
        Item::App(_, path, _) => m
            .art
            .as_ref()
            .and_then(|art| art.get(path))
            .map(el::image)
            .unwrap_or_else(|| icon(Icon::Apps)),
    };
    let hit = item.clone();
    let menu = hit.clone();
    let chosen = i == m.selected;
    let mut r = row()
        .key(row_key(i))
        .h(46.)
        .align(Align::Center)
        .pad_x(14.)
        .gap(13.)
        .radius(9.)
        .role(Role::Button)
        .label(item.title())
        .selected(chosen)
        .tooltip(item.title())
        .skip_tab()
        .on_press(move |m: &mut App| m.open(&hit))
        .on_context_menu(move |m: &mut App, x, y| m.menu = Some((menu.clone(), x, y)))
        .child(glyph.size(23.).color(if chosen {
            token::ACCENT
        } else {
            token::SECONDARY
        }))
        .child(match item {
            Item::Window(_) => window_title(item.title()),
            Item::App(..) => text(item.title())
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .font(TextRole::Body),
        })
        .child(
            text(item.kind())
                .min_w(84.)
                .text_align(TextAlign::End)
                .font(TextRole::Footnote)
                .color(token::SECONDARY),
        );
    if chosen {
        r = r.fill(parts::CHOSEN);
    }
    r
}

fn search(m: &App) -> El<App> {
    let mut field = el::text_input("search")
        .h(40.)
        .min_w(0.)
        .grow(1.)
        .pad_x(8.)
        .font(TextRole::Title3)
        .select_all_on_focus()
        .placeholder("Search apps and windows")
        .value(m.query.clone())
        .on_input(|m: &mut App, s| {
            m.query = s.into();
            m.rank(true);
            m.note = None;
        })
        .on_submit(|m: &mut App, _| {
            if let Some(item) = m.items.get(m.selected).cloned() {
                m.open(&item);
            }
        })
        .on_key(navigate);
    if !m.items.is_empty() {
        field = field.active_descendant(row_key(m.selected));
    }
    let header = row()
        .h(52.)
        .align(Align::Center)
        .gap(8.)
        .pad_x(10.)
        .child(icon(Icon::Search).size(22.).color(token::SECONDARY))
        .child(field)
        .child(parts::tool(
            Icon::Refresh,
            "Refresh apps and windows (F5)",
            App::reload,
        ));
    let body = if m.items.is_empty() {
        let label = if m.loading {
            "Loading apps…"
        } else if m.query.is_empty() {
            "No apps yet. Press F5 to refresh."
        } else {
            "No matches. Try a different name."
        };
        col()
            .align(Align::Center)
            .justify(Justify::Center)
            .child(text(label).color(token::SECONDARY))
    } else {
        el::variable_list("results", &m.rows, |i| result(m, i))
    };
    let mut footer = row()
        .h(40.)
        .pad_x(6.)
        .gap(4.)
        .align(Align::Center)
        .children(catalog::TOOLS.into_iter().map(|(label, id, glyph)| {
            parts::tool(glyph, label, move |m: &mut App| {
                match catalog::tool(label, id) {
                    Ok(item) => m.open(&item),
                    Err(why) => m.note = Some(why.to_string()),
                }
            })
        }))
        .child(el::el().grow(1.));
    if let Some(note) = &m.note {
        footer = footer.child(
            text(note.clone())
                .min_w(0.)
                .wrap(2)
                .color(parts::DANGER)
                .font(TextRole::Footnote)
                .tooltip(note.clone()),
        );
    } else {
        footer = footer
            .child(cap("↑"))
            .child(cap("↓"))
            .child(
                text("Select")
                    .color(token::SECONDARY)
                    .font(TextRole::Footnote),
            )
            .child(el::el().w(6.))
            .child(cap("Enter"))
            .child(
                text("Open")
                    .color(token::SECONDARY)
                    .font(TextRole::Footnote),
            );
    }
    // Leave whole rows between the tools and the field, even at minimum height.
    let rows = ((m.window.size().1 - 244.) / 46.).floor().clamp(2., 8.);
    let height = 142. + rows * 46.;
    col()
        .w((m.window.size().0 - 48.).clamp(400., 700.))
        .h(height)
        .pad(12.)
        .gap(6.)
        .radius(22.)
        .shadow()
        .fill(PANEL)
        .child(header)
        .child(line())
        .child(body.w_full().h(0.).grow(1.))
        .child(line())
        .child(footer)
}

pub fn launcher(m: &App) -> El<App> {
    // Loading wallpaper inserts a sibling. Keep the search field's identity
    // stable so a late image cannot steal keyboard focus or interrupt typing.
    background(&m.window, &m.wallpaper)
        .child(bar(m).key("bar"))
        .child(
            col()
                .key("launcher")
                .w_full()
                .h(0.)
                .grow(1.)
                .align(Align::Center)
                .justify(Justify::Center)
                .child(search(m)),
        )
        .on_key(keys)
        .overlay(m.menu.as_ref().map(|(item, x, y)| {
            let item = item.clone();
            Menu::new()
                .item(
                    MenuItem::new(if matches!(item, Item::Window(_)) {
                        "Switch to window"
                    } else {
                        "Open app"
                    })
                    .icon(Icon::External)
                    .shortcut("Enter")
                    .on_press(move |m: &mut App| m.open(&item)),
                )
                .item(
                    MenuItem::new("Refresh")
                        .icon(Icon::Refresh)
                        .shortcut("F5")
                        .on_press(|m: &mut App| {
                            m.menu = None;
                            m.reload();
                        }),
                )
                .on_dismiss(|m| m.menu = None)
                .overlay()
                .at(*x, *y)
        }))
}

fn navigate(m: &mut App, key: KeyCode, _: &mut Tx) -> Handled {
    let by = match key {
        KeyCode::UP => -1,
        KeyCode::DOWN => 1,
        KeyCode::PAGE_UP => -8,
        KeyCode::PAGE_DOWN => 8,
        KeyCode::ESCAPE if !m.query.is_empty() => {
            m.query.clear();
            m.rank(true);
            return Handled::Yes;
        }
        KeyCode(0x5d) => {
            if let Some(item) = m.items.get(m.selected) {
                let (w, h) = m.window.size();
                m.menu = Some((item.clone(), w / 2., h / 2.));
            }
            return Handled::Yes;
        }
        _ => return Handled::No,
    };
    m.select(m.selected.saturating_add_signed(by));
    Handled::Yes
}

fn keys(m: &mut App, key: KeyCode, tx: &mut Tx) -> Handled {
    if key == KeyCode(0x74) {
        m.reload();
    } else if m.launcher && tx.modifiers().ctrl && key == KeyCode::of('K') {
        tx.focus("search");
    } else {
        return Handled::No;
    }
    Handled::Yes
}
