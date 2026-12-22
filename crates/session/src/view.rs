use crate::{
    app::{App, FileStatus},
    catalog::{self, Item},
    workspace::Target,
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

    row()
        .w_full()
        .h(52.)
        .pad_x(18.)
        .align(Align::Center)
        .gap(14.)
        .fill(PANEL)
        .child(
            text(when::time(&now))
                .font(TextRole::Headline)
                .tooltip(when::date(&now)),
        )
        .child(parts::rule())
        .child(
            text(when::date(&now))
                .font(TextRole::Callout)
                .min_w(0.)
                .grow(1.)
                .color(token::SECONDARY),
        )
        .child(back(App::back))
}

pub struct Layout {
    width: f32,
    height: f32,
    pub windows: usize,
    cols: usize,
    rows: usize,
    preview: f32,
}
pub fn layout(m: &App) -> Layout {
    let (w, h) = m.window.size();
    let width = (w - 64.).clamp(600., 1080.);
    let height = (h - 78.).clamp(380., 696.);
    let windows = ((width - 48.) / 210.).floor().max(3.) as usize;
    let cols = ((width - 48.) / 105.).floor().max(5.) as usize;
    let preview = ((height - 340.) * 0.5 + 70.)
        .clamp(68., 160.)
        .min(height - 334.);
    let taken = if m.windows.is_empty() {
        96.
    } else {
        preview + 122.
    };
    let rows = ((height - 128. - taken) / 84.).floor().clamp(1., 4.) as usize;
    Layout {
        width,
        height,
        windows,
        cols,
        rows,
        preview,
    }
}
fn glyph(item: &Item) -> Icon {
    match item {
        Item::Window(_) => Icon::Window,
        Item::Group(..) => Icon::Layers,
        Item::Action(_) => Icon::External,
        Item::File(_, _, dir) => {
            if *dir {
                Icon::Folder
            } else {
                Icon::File
            }
        }
        Item::App(name, ..) => catalog::TOOLS
            .iter()
            .find(|tool| tool.0 == name)
            .map(|t| t.2)
            .unwrap_or_else(|| match name.as_str() {
                "Terminal" => Icon::Terminal,
                "Calendar" => Icon::Calendar,
                "Clock" => Icon::Clock,
                "Music" => Icon::Music,
                "Calculator" => Icon::Controls,
                "Notes" => Icon::Notes,
                _ => Icon::Apps,
            }),
    }
}
fn artwork(m: &App, item: &Item) -> El<App> {
    if let Item::App(_, path, _) = item
        && let Some(image) = m.art.as_ref().and_then(|art| art.get(path))
    {
        return el::image(image);
    }
    icon(glyph(item)).color(token::SECONDARY)
}
fn hit(m: &App, i: usize, base: El<App>) -> El<App> {
    let item = m.items[i].clone();
    let menu = item.clone();
    let hint = match &item {
        Item::File(_, path, _) => path.display().to_string(),
        _ => item.title().to_string(),
    };
    let node = base
        .key(row_key(i))
        .role(Role::Button)
        .label(item.title())
        .tooltip(hint)
        .selected(i == m.selected)
        .skip_tab()
        .on_press(move |m: &mut App| m.open(&item))
        .on_context_menu(move |m: &mut App, x, y| m.menu = Some((menu.clone(), x, y)));
    if i == m.selected {
        node.fill(parts::CHOSEN)
    } else {
        node.hovered(|e| e.fill(parts::HOVER))
    }
}
fn result(m: &App, i: usize) -> El<App> {
    let item = &m.items[i];
    let mut info = col().w(0.).grow(1.).child(text(item.title()));
    if let Item::File(_, path, _) = item {
        info = info.child(
            text(path.display().to_string())
                .color(token::SECONDARY)
                .font(TextRole::Footnote),
        );
    }
    hit(
        m,
        i,
        row()
            .h(48.)
            .pad_x(14.)
            .gap(14.)
            .align(Align::Center)
            .radius(9.),
    )
    .child(artwork(m, item).size(24.))
    .child(info)
    .child(
        text(item.kind())
            .font(TextRole::Footnote)
            .color(token::SECONDARY),
    )
}

fn plate(target: &Target) -> El<App> {
    let quiet = || el::el().h(4.).radius(2.).fill(token::FILL);
    let mut content = row().gap(10.).pad(10.).align(Align::Center).grow(1.).h(0.);
    if target.app == "Files" {
        content =
            content
                .child(col().w(34.).gap(6.).children((0..4).map(|_| quiet())))
                .child(el::grid(3).grow(1.).gap(6.).children(
                    (0..6).map(|_| icon(Icon::Folder).size(17.).color(token::SECONDARY)),
                ));
    } else if target.app == "Notes" {
        content = content.child(
            col()
                .w(0.)
                .grow(1.)
                .gap(6.)
                .child(quiet().w(42.).fill(token::ACCENT))
                .children((0..3).map(|_| quiet()))
                .child(quiet().w(76.)),
        );
    } else {
        content = content.justify(Justify::Center).child(
            icon(match target.app.as_str() {
                "Terminal" => Icon::Terminal,
                "Calendar" => Icon::Calendar,
                "Photos" => Icon::Images,
                _ => Icon::Play,
            })
            .size(32.)
            .color(token::SECONDARY),
        );
    }
    col()
        .radius(7.)
        .fill(token::WELL)
        .child(
            row()
                .h(15.)
                .fill(token::FILL)
                .align(Align::Center)
                .gap(4.)
                .pad_x(7.)
                .children((0..3).map(|_| el::el().size(4.).radius(2.).fill(token::TERTIARY))),
        )
        .child(content)
}

fn window_tile(m: &App, i: usize, height: f32) -> El<App> {
    let item = &m.items[i];
    let (target, group) = match item {
        Item::Window(w) => (w, None),
        Item::Group(w, n) => (w, Some(n)),
        _ => unreachable!(),
    };
    let thumb = if m.fixture {
        plate(target)
    } else if m.menu.is_none()
        && m.visible
        && let Some(thumb) = m.thumbs.get(m.hwnd, target)
    {
        el::paint(move |_, rect, _| thumb.place(rect))
            .fill(parts::SIDE)
            .radius(7.)
    } else {
        col()
            .justify(Justify::Center)
            .align(Align::Center)
            .child(icon(Icon::Window).size(28.).color(token::TERTIARY))
    };
    let mut label = row()
        .align(Align::Center)
        .h(28.)
        .gap(6.)
        .child(window_title(item.title()).min_w(0.));
    if let Some(count) = group {
        label = label
            .child(icon(Icon::Layers).color(token::SECONDARY).size(15.))
            .child(
                text(count.to_string())
                    .font(TextRole::Footnote)
                    .color(token::SECONDARY),
            );
    } else {
        let t = target.clone();
        label = label.child(
            row()
                .key(format!("close/{i}"))
                .size(25.)
                .radius(7.)
                .role(Role::Button)
                .label("Close window")
                .tooltip("Close window (Ctrl+W)")
                .skip_tab()
                .justify(Justify::Center)
                .align(Align::Center)
                .hovered(|e| e.fill(token::FILL).color(parts::DANGER))
                .on_press(move |m: &mut App| m.close_target(&t))
                .child(icon(Icon::Close).size(16.)),
        );
    }
    let base = hit(m, i, col().min_w(0.).pad(7.).gap(4.).radius(12.))
        .cascade_ink()
        .color(Paint::Theme(|t| t.color.label.with_alpha(0.)));
    base.hovered(move |e| {
        e.color(token::SECONDARY).fill(if i == m.selected {
            parts::CHOSEN
        } else {
            parts::HOVER
        })
    })
    .child(thumb.h(height).w_full())
    .child(label)
}

fn section(title: &str, start: usize, count: usize, capacity: usize, selected: usize) -> El<App> {
    let mut head = row()
        .align(Align::Center)
        .gap(6.)
        .h(32.)
        .child(
            text(title.to_string())
                .font(TextRole::Headline)
                .role(Role::Heading),
        )
        .child(el::el().grow(1.));
    if count > capacity {
        let page = selected.saturating_sub(start) / capacity;
        let pages = count.div_ceil(capacity);
        let page = page.min(pages - 1);
        let prev = start + page.saturating_sub(1) * capacity;
        let next = start + (page + 1) * capacity;
        head = head
            .child(parts::enabled(
                parts::tool(
                    Icon::ChevronLeft,
                    "Previous page (Page Up)",
                    move |m: &mut App| m.select(prev),
                ),
                page > 0,
            ))
            .child(
                text(format!("{} / {pages}", page + 1))
                    .font(TextRole::Footnote)
                    .color(token::SECONDARY),
            )
            .child(parts::enabled(
                parts::tool(
                    Icon::ChevronRight,
                    "Next page (Page Down)",
                    move |m: &mut App| m.select(next),
                ),
                page + 1 < pages,
            ));
    }
    head
}
fn overview(m: &App, l: &Layout) -> El<App> {
    let n = m.window_count;
    let mut body = col().gap(4.);
    if m.items.is_empty() {
        m.thumbs.retain(&[]);
        return parts::empty(
            Icon::Apps,
            if m.loading {
                "Finding apps…"
            } else {
                "No open windows or apps"
            },
            "Search for files and actions, or refresh to check the Start menu.",
            Some(
                Button::new("Refresh")
                    .kind(ButtonKind::Gray)
                    .on_press(App::reload)
                    .build(),
            ),
        );
    }
    let section_name = if m.cycling {
        "Switch windows"
    } else {
        m.group.as_deref().unwrap_or("Open windows")
    };
    let window_index = if m.selected < n { m.selected } else { 0 };
    let mut header = section(section_name, 0, n, l.windows, window_index);
    if m.group.is_some() || m.cycling {
        header = header.child(
            Button::new("All windows")
                .kind(ButtonKind::Plain)
                .on_press(|m: &mut App| m.filter(""))
                .build()
                .tooltip("All windows (Esc)"),
        );
    }
    body = body.child(header);
    let first = window_index / l.windows * l.windows;
    let shown = first..n.min(first + l.windows);
    let visible = shown
        .clone()
        .filter_map(|i| match &m.items[i] {
            Item::Window(t) | Item::Group(t, _) => Some((t.hwnd, t.pid)),
            _ => None,
        })
        .collect::<Vec<_>>();
    m.thumbs.retain(if m.menu.is_none() && m.visible {
        &visible
    } else {
        &[]
    });
    if n == 0 {
        body = body.child(
            text("Open an app below to see its windows here.")
                .font(TextRole::Callout)
                .color(token::SECONDARY),
        );
    } else {
        body = body.child(
            el::grid(l.windows as u16)
                .gap(10.)
                .children(shown.map(|i| window_tile(m, i, l.preview))),
        );
    }
    let count = m.items.len() - n;
    let capacity = l.cols * l.rows;
    let first = n + m.selected.saturating_sub(n) / capacity * capacity;
    body = body.child(section("Apps", n, count, capacity, m.selected));
    if count == 0 {
        body = body.child(
            text(if m.loading {
                "Loading apps…"
            } else {
                "No apps found. Press F5 to refresh."
            })
            .color(token::SECONDARY),
        );
    } else {
        body = body.child(el::grid(l.cols as u16).gap(4.).children(
            (first..m.items.len().min(first + capacity)).map(|i| {
                let item = &m.items[i];
                hit(
                    m,
                    i,
                    col()
                        .min_w(0.)
                        .h(80.)
                        .radius(11.)
                        .gap(7.)
                        .align(Align::Center)
                        .justify(Justify::Center),
                )
                .child(artwork(m, item).size(32.))
                .child(
                    text(item.title())
                        .font(TextRole::Callout)
                        .text_align(TextAlign::Center)
                        .min_w(0.)
                        .w_full(),
                )
            }),
        ));
    }
    body
}

fn search(m: &App) -> El<App> {
    let l = layout(m);
    let mut field = el::text_input("search")
        .h(40.)
        .min_w(0.)
        .grow(1.)
        .pad_x(8.)
        .font(TextRole::Title3)
        .select_all_on_focus()
        .placeholder("Search apps, windows, files and actions")
        .value(m.query.clone())
        .on_input(App::filter)
        .on_submit(|m: &mut App, _| {
            if let Some(item) = m.items.get(m.selected).cloned() {
                m.open(&item)
            }
        })
        .on_key(navigate);
    if !m.items.is_empty() {
        field = field.active_descendant(row_key(m.selected));
    }
    let header = row()
        .h(46.)
        .gap(8.)
        .align(Align::Center)
        // A separate focus stop keeps Enter on a tabbed toolbar button local to that button.
        .child(
            icon(Icon::Search)
                .size(22.)
                .color(token::SECONDARY)
                .key("launcher")
                .focusable()
                .focus_ring(false)
                .on_key(navigate),
        )
        .child(field)
        .child(parts::tool(
            Icon::Refresh,
            "Refresh apps and windows (F5)",
            App::reload,
        ));
    let body = if m.query.trim().is_empty() {
        overview(m, &l)
    } else {
        m.thumbs.retain(&[]);
        if m.items.is_empty() {
            col().justify(Justify::Center).align(Align::Center).child(
                text(if m.file_status == FileStatus::Searching {
                    "Searching…"
                } else {
                    "No matches. Try a different name."
                })
                .color(token::SECONDARY),
            )
        } else {
            el::variable_list("results", &m.rows, |i| result(m, i))
        }
    };
    let mut footer = row().h(28.).align(Align::Center).gap(6.);
    if let Some(note) = &m.note {
        footer = footer.child(
            text(note.clone())
                .tooltip(note.clone())
                .color(parts::DANGER)
                .font(TextRole::Callout),
        );
    } else if m.file_status != FileStatus::Idle {
        footer = footer.child(
            text(if m.file_status == FileStatus::Offline {
                "File index unavailable. Try again later."
            } else {
                "Searching files…"
            })
            .color(token::SECONDARY)
            .font(TextRole::Callout),
        );
    } else if !m.items.is_empty() {
        for (key, label) in [
            ("Ctrl+Tab", "Switch windows"),
            ("Ctrl+W", "Close window"),
            ("Enter", "Open"),
        ] {
            if key == "Ctrl+W" && !matches!(m.items.get(m.selected), Some(Item::Window(_))) {
                continue;
            }
            if key == "Ctrl+Tab" && m.windows.is_empty() {
                continue;
            }
            footer = footer
                .child(cap(key))
                .child(text(label).color(token::SECONDARY).font(TextRole::Footnote))
                .child(el::el().w(8.));
        }
    }
    let body_height = if m.items.is_empty() {
        216.
    } else if m.query.trim().is_empty() {
        let rows = (m.items.len() - m.window_count)
            .div_ceil(l.cols)
            .clamp(1, l.rows);
        let top = if m.windows.is_empty() {
            96.
        } else {
            122. + l.preview
        };
        top + rows as f32 * 84. + 12.
    } else {
        (m.items.len() as f32 * 48.).max(96.)
    };
    col()
        .w(l.width)
        .max_h(l.height)
        .pad_x(22.)
        .pad_y(14.)
        .gap(8.)
        .radius(22.)
        .fill(PANEL)
        .child(header)
        .child(line())
        .child(body.w_full().h(body_height.min(l.height - 128.)))
        .child(footer)
}
pub fn launcher(m: &App) -> El<App> {
    // Loading wallpaper inserts a sibling. Keep the search field's identity
    // stable so a late image cannot steal keyboard focus or interrupt typing.
    background(&m.window, &m.wallpaper)
        .child(bar(m).key("bar"))
        .child(
            col()
                .key("panel")
                .on_char(|m: &mut App, c, tx| {
                    if c.is_control()
                        || tx.modifiers().ctrl
                        || tx.modifiers().alt
                        || m.menu.is_some()
                    {
                        return Handled::No;
                    }
                    let q = format!("{}{c}", m.query);
                    m.filter(&q);
                    tx.focus_end("search");
                    Handled::Yes
                })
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
            let mut menu = Menu::new();
            if let Item::Window(t) = &item {
                let t = t.clone();
                menu = menu.item(
                    MenuItem::new("Close window")
                        .shortcut("Ctrl+W")
                        .on_press(move |m: &mut App| m.close_target(&t)),
                );
            }
            menu.item(
                MenuItem::new(if matches!(item, Item::Window(_)) {
                    "Switch to window"
                } else {
                    "Open"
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

fn navigate(m: &mut App, key: KeyCode, tx: &mut Tx) -> Handled {
    if m.menu.is_some() {
        return Handled::No;
    }
    let mods = tx.modifiers();
    if key == KeyCode::ENTER && !m.items.is_empty() {
        m.open(&m.items[m.selected].clone());
        return Handled::Yes;
    }
    if key == KeyCode(0x75) {
        m.cycle(mods.shift);
        return Handled::Yes;
    }
    if mods.ctrl && key == KeyCode::of('W') {
        if let Some(Item::Window(t)) = m.items.get(m.selected).cloned() {
            m.close_target(&t)
        }
        return Handled::Yes;
    }
    let l = layout(m);
    let n = m.window_count;
    let i = m.selected;
    let grid = m.query.trim().is_empty();
    let page = if !grid {
        8
    } else if i < n {
        l.windows
    } else {
        l.rows * l.cols
    };
    let next = match key {
        KeyCode::UP if !grid => i.saturating_sub(1),
        KeyCode::DOWN if !grid => i + 1,
        KeyCode::UP if i < n => i.saturating_sub(l.windows),
        KeyCode::UP if i < n + l.cols => i.saturating_sub(n).min(n.saturating_sub(1)),
        KeyCode::UP => i - l.cols,
        KeyCode::DOWN if i < n => n + i % l.windows,
        KeyCode::DOWN => i + l.cols,
        KeyCode::LEFT if grid => i.saturating_sub(1),
        KeyCode::RIGHT if grid => i + 1,
        KeyCode::PAGE_UP if grid && i >= n => i.saturating_sub(page).max(n),
        KeyCode::PAGE_UP => i.saturating_sub(page),
        KeyCode::PAGE_DOWN if grid && i < n => (i + page).min(n - 1),
        KeyCode::PAGE_DOWN => i + page,
        KeyCode::ESCAPE => {
            m.filter("");
            tx.focus("launcher");
            return Handled::Yes;
        }
        KeyCode(0x5d) => {
            if let Some(item) = m.items.get(i) {
                let (w, h) = m.window.size();
                m.menu = Some((item.clone(), w / 2., h / 2.));
            }
            return Handled::Yes;
        }
        _ => return Handled::No,
    };
    if grid {
        tx.focus("launcher");
    }
    m.select(next);
    Handled::Yes
}
fn keys(m: &mut App, key: KeyCode, tx: &mut Tx) -> Handled {
    if key == KeyCode(0x74) {
        m.reload();
    } else if m.launcher && tx.modifiers().ctrl && key == KeyCode::of('K') {
        tx.focus("search");
    } else if m.launcher && key != KeyCode::ENTER {
        return navigate(m, key, tx);
    } else {
        return Handled::No;
    }
    Handled::Yes
}
