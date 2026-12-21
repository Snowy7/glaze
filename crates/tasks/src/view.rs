use crate::{
    action::{Action, PRIORITIES},
    app::{App, Prompt},
    performance::{self, percent, rate},
    rows::{Column, Page, Row, scope, status},
    sample::{Kind, system_file},
    services::Verb,
};
use glaze_app::{
    files::size,
    glaze_ui::{
        Role, TextRole,
        el::{
            self, Align, El, Handled, Justify, KeyCode, Overlay, TextAlign, Tx, col, icon, row,
            text, token,
        },
        icons::Icon,
    },
    kit::{
        Button, ButtonKind, Checkbox, Dialog, Menu, MenuItem, SearchField, Segmented, Switch,
        TextField,
    },
    parts::{self, TitleBar},
};
use std::{
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

type View = El<App>;
fn line() -> View {
    row().align(Align::Center)
}
fn quiet(label: impl Into<Arc<str>>) -> View {
    text(label).font(TextRole::Footnote).color(token::SECONDARY)
}
fn button(label: &str, key: &str, press: impl Fn(&mut App) + 'static) -> View {
    Button::new(label.to_owned())
        .key(key.to_owned())
        .kind(ButtonKind::Gray)
        .on_press(press)
        .build()
}
fn new_task(m: &mut App) {
    m.prompt = Some(Prompt::Run);
}
pub fn page(m: &App) -> View {
    let compact = m.window.size().0 < 970.;
    let mut title = TitleBar::new("Task Manager");
    if m.page.searches() {
        title = title.centre(
            SearchField::new("")
                .key("search")
                .placeholder("Search")
                .value(m.table.query.clone())
                .on_input(App::filter)
                .build()
                .w(if compact { 190. } else { 292. }),
        );
    }
    if m.page != Page::Startup {
        title = title.trailing(parts::chosen(
            parts::tool(
                if m.paused { Icon::Play } else { Icon::Pause },
                if m.paused {
                    "Resume updates (Ctrl+P)"
                } else {
                    "Pause updates (Ctrl+P)"
                },
                App::pause,
            ),
            m.paused,
        ));
    }
    title = title
        .trailing(parts::tool(Icon::Refresh, "Refresh (F5)", App::refresh))
        .trailing(parts::rule())
        .trailing(if compact {
            parts::tool(Icon::Add, "Run new task (Ctrl+N)", new_task)
        } else {
            Button::new("Run new task")
                .key("run")
                .kind(ButtonKind::Gray)
                .icon(Icon::Add)
                .on_press(new_task)
                .build()
                .tooltip("Run new task (Ctrl+N)")
        });
    let mut side = parts::sidebar(if compact { 58. } else { 176. });
    for (to, glyph) in [
        (Page::Processes, Icon::Apps),
        (Page::Performance, Icon::Activity),
        (Page::Users, Icon::User),
        (Page::Services, Icon::Settings),
        (Page::Startup, Icon::Rocket),
        (Page::Glaze, Icon::Layers),
    ] {
        let active = m.page == to || (to == Page::Processes && m.page == Page::Details);
        let hint = format!("{} (Ctrl+{})", to.title(), to as usize + 1);
        if to == Page::Glaze {
            side = side.child(el::el().h(14.));
        }
        side = side.child(if compact {
            parts::chosen(
                parts::tool(glyph, hint, move |m: &mut App| m.go(to))
                    .key(format!("place/{}", to.title())),
                active,
            )
        } else {
            parts::place(glyph, to.title(), None, active, move |m: &mut App| m.go(to)).tooltip(hint)
        });
    }
    let mut content = col()
        .w(0.)
        .grow(1.)
        .h_full()
        .pad_x(if compact { 16. } else { 24. })
        .pad_y(8.)
        .gap(6.);
    let mut head = line().h(46.).gap(12.).child(
        text(if m.page == Page::Details {
            "Processes"
        } else {
            m.page.title()
        })
        .font(TextRole::Title1)
        .role(Role::Heading),
    );
    if m.page != Page::Performance {
        head = head.child(quiet(if m.loading {
            "Loading…".into()
        } else if m.paused {
            "Paused".into()
        } else {
            m.table.rows.iter().filter(|r| !r.child).count().to_string()
        }));
    }
    head = head.child(el::el().grow(1.));
    if m.table.owner.is_some() {
        head = head.child(button("All users", "all-users", |m| {
            m.table.owner = None;
            m.arrange(false);
        }));
    }
    if m.page == Page::Processes {
        head = head.child(parts::chosen(
            parts::tool(Icon::Window, "Show only apps", |m: &mut App| {
                m.table.apps_only = !m.table.apps_only;
                m.arrange(false);
            }),
            m.table.apps_only,
        ));
    }
    if matches!(m.page, Page::Processes | Page::Details) {
        head = head.child(
            Segmented::new(
                "View",
                ["Overview", "Details"],
                usize::from(m.page == Page::Details),
            )
            .key("view")
            .on_change(|m: &mut App, i| {
                let q = m.table.query.clone();
                m.go(if i == 0 {
                    Page::Processes
                } else {
                    Page::Details
                });
                m.filter(&q);
            })
            .build()
            .w(174.),
        );
    }
    content = content.child(head);
    if m.page == Page::Glaze {
        content = content.child(performance::glaze(m));
    }
    if m.page == Page::Performance {
        content = content.child(performance::performance(m));
    } else if m.table.rows.is_empty() {
        let empty = if m.loading {
            el::el()
        } else if !m.table.query.is_empty() {
            parts::empty(
                Icon::Search,
                "No matches",
                "Try a different name or clear the search.",
                Some(button("Clear search", "clear", |m| m.filter(""))),
            )
        } else {
            parts::empty(
                Icon::Apps,
                "Nothing to show",
                "Refresh to check for changes.",
                Some(button("Refresh", "retry", App::refresh)),
            )
        };
        content = content.child(empty.h(0.).grow(1.));
    } else {
        let fields = columns(m);
        content = content.child(header(m, &fields)).child(
            el::variable_list("items", &m.rows, |i| entry(m, i, &fields))
                .on_key(keys)
                .h(0.)
                .grow(1.)
                .w_full(),
        );
        if let Some(r) = m.table.selected() {
            content = content.child(inspector(m, r));
        }
    }
    if m.page == Page::Startup {
        content = content.child(
            quiet("Changes for all users may require running Task Manager as administrator.")
                .wrap(2),
        );
    }
    if m.busy || !m.notice.is_empty() {
        content = content.child(
            line()
                .gap(8.)
                .child(
                    text(if m.busy {
                        "Working…".into()
                    } else {
                        m.notice.clone()
                    })
                    .tooltip(m.notice.clone())
                    .wrap(2)
                    .min_w(0.)
                    .grow(1.)
                    .font(TextRole::Callout),
                )
                .child(parts::tool(Icon::Close, "Dismiss", |m: &mut App| {
                    m.notice.clear()
                })),
        );
    }
    let mut page = parts::page(&m.window, title, row().h_full().child(side).child(content));
    if m.interval().is_some() {
        page = page.child(
            el::el()
                .key(format!("tick/{}", m.tick))
                .absolute(0., 0.)
                .size(0.)
                .on_timeout(
                    m.due.saturating_duration_since(std::time::Instant::now()),
                    App::timer,
                ),
        );
    }
    page.on_key(keys)
        .on_char(|m, c, tx| {
            if c.is_control()
                || tx.modifiers().ctrl
                || m.prompt.is_some()
                || m.menu.is_some()
                || !m.page.searches()
            {
                return Handled::No;
            }
            let q = format!("{}{c}", m.table.query);
            m.filter(&q);
            tx.focus_end("search");
            Handled::Yes
        })
        .overlay(
            m.menu
                .and_then(|(x, y)| m.table.selected().map(|r| menu(m, r).overlay().at(x, y))),
        )
        .overlay(m.prompt.as_ref().map(|p| prompt(m, p)))
}

fn columns(m: &App) -> Vec<(Column, f32)> {
    use Column::*;
    let wide = m.window.size().0 >= 1060.;
    let mut fields = vec![(Name, 0.)];
    match m.page {
        Page::Details => {
            fields.extend([
                (Pid, 68.),
                (Status, 96.),
                (User, if wide { 158. } else { 112. }),
                (Threads, 80.),
                (Handles, 82.),
            ]);
            if wide {
                fields.extend([(Cpu, 78.), (Memory, 102.)]);
            }
        }
        Page::Services => {
            fields.extend([(Status, 105.), (Mode, 115.), (Pid, 78.)]);
            if wide {
                fields.push((User, 172.));
            }
        }
        Page::Startup => fields.extend([
            (Publisher, if wide { 240. } else { 148. }),
            (Scope, 128.),
            (Enabled, 70.),
        ]),
        _ => {
            if m.page == Page::Users {
                fields.push((Count, 105.));
            }
            fields.extend([(Cpu, 86.), (Memory, 110.), (Io, 122.)]);
            if m.sample.tasks.iter().any(|p| p.usage.gpu.is_some()) {
                fields.push((Gpu, 80.));
            }
        }
    }
    fields
}
fn cell(c: Column, w: f32) -> View {
    let cell = line().pad_x(9.).w(w).min_w(0.).justify(if c.numeric() {
        Justify::End
    } else {
        Justify::Start
    });
    if c == Column::Name {
        cell.grow(1.)
    } else {
        cell
    }
}
fn header(m: &App, fields: &[(Column, f32)]) -> View {
    use Column::*;
    let s = &m.sample;
    let summary = m.page == Page::Processes;
    let height = if summary { 54. } else { 34. };
    line().h(height).children(fields.iter().map(|&(c, w)| {
        let value = match c {
            Name if summary => {
                let groups = m.table.rows.iter().filter(|r| !r.child);
                let apps = groups.clone().filter(|r| r.app).count();
                let background = groups.count() - apps;
                format!(
                    "{apps} {} · {background} background",
                    if apps == 1 { "app" } else { "apps" }
                )
            }
            Cpu => percent(s.cpu),
            Memory if s.physical > 0 => {
                format!("{:.0}%", 100. - 100. * s.free as f64 / s.physical as f64)
            }
            Io => rate(
                s.devices
                    .iter()
                    .filter(|d| d.kind == Kind::Disk)
                    .map(|d| d.value)
                    .reduce(|a, b| a + b),
            ),
            Gpu => percent(
                s.devices
                    .iter()
                    .filter(|d| d.kind == Kind::Gpu)
                    .map(|d| d.value)
                    .reduce(f64::max),
            ),
            _ => String::new(),
        };
        let mut label = line().gap(4.);
        if m.table.column == c {
            label = label.child(
                icon(if m.table.desc {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronUp
                })
                .size(13.)
                .color(token::ACCENT),
            );
        }
        label = label.child(quiet(c.label()));
        let mut group = col().gap(2.).align(if c.numeric() {
            Align::End
        } else {
            Align::Start
        });
        if summary && !value.is_empty() {
            group = group.child(text(value).font(if c == Name {
                TextRole::Callout
            } else {
                TextRole::Headline
            }));
        }
        let hint = if c == Io {
            "Physical disk above. Process I/O includes files, pipes and network traffic."
        } else {
            c.label()
        };
        cell(c, w)
            .key(format!("sort/{}", c.label()))
            .radius(6.)
            .h(height)
            .role(Role::Button)
            .label(c.label())
            .tooltip(hint)
            .on_press(move |m: &mut App| {
                m.table.sort(c);
                m.arrange(false);
            })
            .child(group.child(label))
    }))
}

fn name(m: &App, r: &Row) -> View {
    let i = r.index();
    let mut leading = line().gap(8.).w_full();
    let mut title = r.title.clone();
    if m.page.process() {
        let p = &m.sample.tasks[i];
        if m.page == Page::Processes {
            let id = p.id;
            leading = leading.child(if r.members.len() > 1 {
                let open = m.table.expanded.contains(&id);
                line()
                    .size(20.)
                    .key(format!("expand/{}", id.0))
                    .role(Role::Button)
                    .label(if open { "Collapse" } else { "Expand" })
                    .expanded(open)
                    .on_press(move |m: &mut App| m.toggle(id))
                    .child(
                        icon(if open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        })
                        .size(16.)
                        .color(token::SECONDARY),
                    )
            } else {
                el::el().w(if r.child { 45. } else { 20. })
            });
            if r.app && !r.child {
                title = title.trim_end_matches(".exe").into();
            }
        }
        let glyph = if p.info.glaze {
            Icon::Layers
        } else if r.app {
            Icon::Window
        } else {
            Icon::Settings
        };
        leading = leading.child(m.icon(&p.info.path).map_or_else(
            || icon(glyph).size(18.).color(token::SECONDARY),
            |img| el::image(img).size(20.),
        ));
    } else if m.page == Page::Users {
        leading = leading.child(icon(Icon::User).size(20.).color(token::SECONDARY));
    }
    let caption = match m.page {
        Page::Services if m.services[i].name != title => Some(m.services[i].name.clone()),
        Page::Details => Some(m.sample.tasks[i].info.command.clone()),
        Page::Startup => Some(
            m.startup[i]
                .source
                .replace("StartupFolder", "Startup folder"),
        ),
        _ => None,
    };
    let lines = if m.page == Page::Processes { 2 } else { 1 };
    let mut names = col()
        .min_w(0.)
        .child(text(title.clone()).wrap(lines).tooltip(title));
    if let Some(caption) = caption.filter(|c| !c.is_empty()) {
        names = names.child(quiet(caption.clone()).tooltip(caption));
    }
    leading = leading.child(names);
    if r.members.len() > 1 && m.page == Page::Processes {
        leading = leading.child(quiet(r.members.len().to_string()).min_w(23.));
    }
    if r.child {
        leading = leading.child(quiet(m.sample.tasks[i].id.0.to_string()).min_w(44.));
    }
    leading
}
fn entry(m: &App, index: usize, fields: &[(Column, f32)]) -> View {
    use Column::*;
    let r = &m.table.rows[index];
    let i = r.index();
    let selected = m.table.selected.as_ref() == Some(&r.key);
    let height = if matches!(m.page, Page::Details | Page::Services | Page::Startup) {
        54.
    } else if m.page == Page::Processes && r.title.chars().count() > 26 && m.window.size().0 < 1030.
    {
        48.
    } else {
        39.
    };
    let mut item = line()
        .h(height)
        .radius(7.)
        .role(Role::ListItem)
        .label(r.title.clone())
        .selected(selected)
        .on_key(move |m: &mut App, key, _| {
            if key != KeyCode::ENTER {
                return Handled::No;
            }
            let row = &m.table.rows[index];
            m.table.selected = Some(row.key.clone());
            match m.page {
                Page::Users => m.drill(),
                Page::Services if m.services[row.index()].pid != 0 => m.drill(),
                Page::Startup => m.toggle_startup(row.index()),
                _ if m.page.process() && row.app => m.act(Action::Switch),
                _ => {}
            }
            Handled::Yes
        })
        .on_press(move |m: &mut App| {
            let key = m.table.rows[index].key.clone();
            m.table.selected = if m.table.selected.as_ref() == Some(&key) {
                None
            } else {
                Some(key)
            };
        })
        .on_context_menu(move |m: &mut App, x, y| {
            m.table.selected = Some(m.table.rows[index].key.clone());
            m.menu = Some((x, y));
        });
    if selected {
        item = item.fill(parts::CHOSEN);
    }
    for &(c, w) in fields {
        let mut area = cell(c, w).h(height - 2.);
        let s = &m.sample;
        let t = || &s.tasks[i];
        let body = match c {
            Name => name(m, r),
            Enabled => {
                let a = &m.startup[i];
                Switch::new(a.name.clone(), a.enabled.unwrap_or_default())
                    .key(format!("switch/{}", r.key))
                    .disabled(a.enabled.is_none() || m.busy)
                    .on_toggle(move |m: &mut App| m.toggle_startup(i))
                    .build()
            }
            _ => {
                let value = match c {
                    Cpu => percent(r.usage.cpu),
                    Memory => size(r.usage.memory),
                    Io => rate(r.usage.io),
                    Gpu => percent(r.usage.gpu),
                    Count => r.members.len().to_string(),
                    Pid if m.page == Page::Services => match m.services[i].pid {
                        0 => "—".into(),
                        pid => pid.to_string(),
                    },
                    Mode => m.services[i].mode.into(),
                    User if m.page == Page::Services => m.services[i].user.clone(),
                    Status if m.page == Page::Services => m.services[i].state.into(),
                    Pid => t().id.0.to_string(),
                    Status => status(t()).into(),
                    User => t().info.user.clone(),
                    Threads => t().threads.to_string(),
                    Handles => t().handles.to_string(),
                    Publisher => m.startup[i].publisher.clone(),
                    Scope => scope(&m.startup[i]).into(),
                    _ => unreachable!(),
                };
                let share = match c {
                    Cpu => r.usage.cpu.unwrap_or(0.),
                    Gpu => r.usage.gpu.unwrap_or(0.),
                    Memory => 100. * r.usage.memory as f64 / s.physical.max(1) as f64,
                    Io => r.usage.io.unwrap_or(0.) / 1e6,
                    _ => 0.,
                };
                if share > 0.01 && !selected {
                    area = area.child(
                        el::el()
                            .absolute(0., 0.)
                            .w_full()
                            .h_full()
                            .radius(5.)
                            .fill(token::ACCENT)
                            .opacity((share.sqrt() as f32 * 0.032).min(0.14)),
                    );
                }
                let label = text(value.clone())
                    .font(TextRole::Callout)
                    .min_w(0.)
                    .w_full();
                if c.numeric() {
                    label.text_align(TextAlign::End)
                } else {
                    label.tooltip(value).color(token::SECONDARY)
                }
            }
        };
        item = item.child(area.child(body));
    }
    item
}

fn inspector(m: &App, r: &Row) -> View {
    let i = r.index();
    let mut bar = line().gap(10.).pad_y(6.);
    let detail = match m.page {
        Page::Services => {
            let svc = &m.services[i];
            bar = bar.child(parts::enabled(
                button("Show host", "host", App::drill),
                svc.pid != 0,
            ));
            for verb in [Verb::Start, Verb::Stop, Verb::Restart] {
                if (svc.state == "Stopped") == (verb == Verb::Start) {
                    bar = bar.child(button(verb.label(), verb.label(), move |m| {
                        m.change_service(verb)
                    }));
                }
            }
            format!("{} · {}", svc.name, svc.user)
        }
        Page::Users => {
            bar = bar.child(button("Show processes", "drill", App::drill));
            r.title.clone()
        }
        Page::Startup => m.startup[i].location.clone(),
        _ => {
            let t = &m.sample.tasks[i];
            if t.window.is_some() {
                bar = bar.child(parts::tool(
                    Icon::External,
                    "Switch to window",
                    |m: &mut App| m.act(Action::Switch),
                ));
            }
            bar = bar.child(parts::tool(Icon::More, "More actions", |m: &mut App| {
                let (w, h) = m.window.size();
                m.menu = Some((w - 280., h - 60.));
            }));
            if !t.info.protected {
                bar = bar.child(button(
                    if m.ending() {
                        "Force quit…"
                    } else {
                        "End task"
                    },
                    "end",
                    |m| m.end(false),
                ));
            }
            format!(
                "{}  ·  PID {}  ·  {}  ·  {} private",
                t.info.name,
                t.id.0,
                t.info.user,
                size(t.private)
            )
        }
    };
    let mut info = col()
        .w(0.)
        .grow(1.)
        .gap(2.)
        .child(text(detail.clone()).tooltip(detail).font(TextRole::Callout));
    if m.page.process() {
        let p = &m.sample.tasks[i];
        let label = if m.page == Page::Details {
            &p.info.command
        } else {
            &p.info.path
        };
        let started = UNIX_EPOCH
            + Duration::from_nanos(
                p.id.1
                    .saturating_sub(116444736000000000)
                    .saturating_mul(100),
            );
        let at = glaze_app::when::local(started);
        let detail = format!(
            "{} threads · {} handles · Started {} {}\n{}",
            p.threads,
            p.handles,
            glaze_app::when::date(&at),
            glaze_app::when::time(&at),
            label
        );
        info = info.child(quiet(label.clone()).tooltip(detail));
    }
    line().gap(8.).min_h(54.).child(info).child(bar)
}

fn menu(m: &App, r: &Row) -> Menu<App> {
    let mut menu = Menu::new().on_dismiss(|m: &mut App| m.menu = None);
    let i = r.index();
    match m.page {
        Page::Users => menu.item(MenuItem::new("Show processes").on_press(App::drill)),
        Page::Services => {
            let svc = &m.services[i];
            for v in [Verb::Start, Verb::Stop, Verb::Restart] {
                menu = menu.item(
                    MenuItem::new(v.label())
                        .disabled((v == Verb::Start) != (svc.state == "Stopped"))
                        .on_press(move |m: &mut App| m.change_service(v)),
                );
            }
            menu.item(
                MenuItem::new("Show host process")
                    .disabled(svc.pid == 0)
                    .on_press(App::drill),
            )
        }
        Page::Startup => menu.item(
            MenuItem::new(if m.startup[i].enabled == Some(true) {
                "Disable"
            } else {
                "Enable"
            })
            .disabled(m.startup[i].enabled.is_none())
            .on_press(move |m: &mut App| m.toggle_startup(i)),
        ),
        _ => {
            let task = &m.sample.tasks[i];
            let item =
                |label: &'static str, a| MenuItem::new(label).on_press(move |m: &mut App| m.act(a));
            if task.window.is_some() {
                menu = menu.item(item("Switch to window", Action::Switch).icon(Icon::External));
            }
            if !task.info.protected {
                if task.window.is_some() {
                    menu = menu.item(item("Ask to close", Action::Close));
                }
                menu = menu.item(
                    MenuItem::new(if m.ending() {
                        "Force quit…"
                    } else {
                        "End task"
                    })
                    .shortcut("Del")
                    .on_press(|m: &mut App| m.end(false)),
                );
                if r.members.len() > 1 {
                    menu = menu.item(
                        MenuItem::new(if m.ending() {
                            "Force quit whole app…"
                        } else {
                            "End whole app"
                        })
                        .on_press(|m: &mut App| m.end(true)),
                    );
                }
            }
            if !task.info.protected {
                menu = menu
                    .separator()
                    .item(item("Enable efficiency mode", Action::Efficiency(true)))
                    .item(item("Disable efficiency mode", Action::Efficiency(false)))
                    .item(
                        MenuItem::new("Set priority…")
                            .on_press(|m: &mut App| m.prompt = Some(Prompt::Priority)),
                    );
            }
            let no_path = task.info.path.is_empty();
            menu.separator()
                .item(
                    item("Open file location", Action::Reveal)
                        .icon(Icon::Folder)
                        .disabled(no_path),
                )
                .item(item("Properties", Action::Properties).disabled(no_path))
                .item(
                    item("Copy details", Action::Copy)
                        .icon(Icon::Copy)
                        .shortcut("Ctrl+C"),
                )
                .item(item("Search online", Action::Search).icon(Icon::Globe))
        }
    }
}

fn prompt(m: &App, p: &Prompt) -> Overlay<App> {
    let cancel = |m: &mut App| m.prompt = None;
    let dialog = |title: &str, body: String, label: &str| {
        Dialog::new(title.to_string(), body, cancel).confirm(label.to_string(), App::confirm)
    };
    match p {
        Prompt::End(tasks) => {
            let count = if tasks.len() > 1 {
                format!(" and {} more", tasks.len() - 1)
            } else {
                String::new()
            };
            let warning = if system_file(&tasks[0].info.path) {
                "This is a part of Windows, which may misbehave until you sign in again."
            } else {
                "Unsaved work will be lost."
            };
            dialog(
                "Force quit?",
                format!(
                    "{warning} End {} (PID {}){count}?",
                    tasks[0].info.name, tasks[0].id.0
                ),
                "Force quit",
            )
            .destructive(true)
            .build()
        }
        Prompt::Index(plan) => {
            let (title, hint) = if plan.restoring() {
                (
                    "Restore indexing?",
                    "Only matching items will be restored. Replaced files are skipped.",
                )
            } else {
                (
                    "Reduce indexing?",
                    "File contents may disappear from search. Subfolders are unchanged. You can restore this here.",
                )
            };
            dialog(
                title,
                format!(
                    "{hint}\n{} items · {}\n{}",
                    plan.ids.len(),
                    size(plan.bytes),
                    plan.folder.display()
                ),
                "Apply",
            )
            .build()
        }
        Prompt::Efficiency(edit) => {
            if edit.undo.is_some() {
                dialog(
                    "Undo efficiency mode?",
                    "Restore the settings from before this edit.".into(),
                    "Undo",
                )
                .build()
            } else {
                dialog("Use efficiency mode?","Set Glaze to 24 FPS and efficient power mode. Pause on battery, during games and in full screen.".into(),"Apply").build()
            }
        }
        Prompt::Priority => {
            let mut content = panel("Set priority");
            for (i, (label, _)) in PRIORITIES.iter().enumerate() {
                content = content.child(button(label, label, move |m| {
                    m.prompt = None;
                    m.act(Action::Priority(i));
                }));
            }
            el::dialog(content.child(button("Cancel", "cancel", cancel))).on_dismiss(cancel)
        }
        Prompt::Run => run(m),
    }
}
fn panel(title: &str) -> View {
    col()
        .w(436.)
        .pad(22.)
        .gap(14.)
        .radius(16.)
        .fill(token::SURFACE)
        .shadow_level(glaze_app::glaze_ui::ShadowLevel::Dialog)
        .role(Role::Dialog)
        .label(title.to_string())
        .child(text(title.to_string()).font(TextRole::Title2))
}
fn run(m: &App) -> Overlay<App> {
    let cancel = |m: &mut App| m.prompt = None;
    let content = panel("Run new task")
        .child(
            line()
                .gap(8.)
                .align(Align::End)
                .child(
                    TextField::new("Program")
                        .key("program")
                        .value(m.run.exe.clone())
                        .placeholder("Program name or path")
                        .on_input(|m: &mut App, t| m.run.exe = t.into())
                        .build()
                        .w(0.)
                        .grow(1.),
                )
                .child(button("Browse…", "browse", App::browse)),
        )
        .child(
            TextField::new("Arguments (optional)")
                .key("arguments")
                .value(m.run.args.clone())
                .on_input(|m: &mut App, t| m.run.args = t.into())
                .build(),
        )
        .child(
            Checkbox::new("Run as administrator", m.run.admin)
                .key("admin")
                .on_toggle(|m: &mut App| m.run.admin = !m.run.admin)
                .build(),
        )
        .child(
            line()
                .justify(Justify::End)
                .gap(8.)
                .child(button("Cancel", "cancel", cancel))
                .child(
                    Button::new("Run")
                        .key("launch")
                        .disabled(m.run.exe.trim().is_empty())
                        .on_press(App::confirm)
                        .build(),
                ),
        );
    el::dialog(content).on_dismiss(cancel)
}
fn keys(m: &mut App, key: KeyCode, tx: &mut Tx) -> Handled {
    if m.prompt.is_some() || m.menu.is_some() {
        return Handled::No;
    }
    let mods = tx.modifiers();
    let ctrl = mods.ctrl;
    if ctrl && (49..=55).contains(&key.0) {
        m.go(Page::ALL[(key.0 - 49) as usize]);
    } else if ctrl && key == KeyCode::TAB {
        m.go(Page::ALL[(m.page as usize + 1) % Page::ALL.len()]);
    } else if ctrl && key == KeyCode::of('N') {
        new_task(m);
    } else if ctrl && key == KeyCode::of('P') {
        m.pause();
    } else if key == KeyCode(0x74) {
        m.refresh();
    } else if (ctrl || mods.alt) && key == KeyCode::of('F') && m.page.searches() {
        tx.focus("search");
    } else if key == KeyCode::ESCAPE {
        m.table.selected = None;
        m.notice.clear();
        tx.blur();
    } else if matches!(
        key,
        KeyCode::UP | KeyCode::DOWN | KeyCode::HOME | KeyCode::END
    ) && !m.table.rows.is_empty()
    {
        let pos = m
            .table
            .rows
            .iter()
            .position(|r| Some(&r.key) == m.table.selected.as_ref());
        let last = m.table.rows.len() - 1;
        let to = match key {
            KeyCode::HOME => 0,
            KeyCode::END => last,
            KeyCode::UP => pos.unwrap_or(0).saturating_sub(1),
            _ => pos.map_or(0, |i| (i + 1).min(last)),
        };
        let k = m.table.rows[to].key.clone();
        if pos.is_none() || matches!(key, KeyCode::HOME | KeyCode::END) {
            m.rows.reveal(k.clone());
        }
        m.table.selected = Some(k.clone());
        tx.focus(k);
    } else if m.table.selected.is_some() {
        if key == KeyCode::DELETE && m.page.process() {
            m.end(false);
        } else if ctrl && key == KeyCode::of('C') && m.page.process() {
            m.act(Action::Copy);
        } else if matches!(key, KeyCode::RIGHT | KeyCode::LEFT) && m.page == Page::Processes {
            let t = &m.sample.tasks[m.table.selected().unwrap().index()];
            if m.table.expanded.contains(&t.id) == (key == KeyCode::LEFT) {
                m.toggle(t.id);
            }
        } else {
            return Handled::No;
        }
    } else {
        return Handled::No;
    }
    Handled::Yes
}
