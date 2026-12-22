use crate::{
    app::{
        Action::{self, *},
        App, shortcut,
    },
    document::{Encoding, Ending},
    search::{Panel, Task},
};
use glaze_app::{
    glaze_ui::{
        Role, TextRole,
        el::{self, Align, Axis, El, Handled, Justify, Run, col, row, text, token},
        icons::Icon,
    },
    icons,
    parts::{self, TitleBar},
};
use std::{sync::Arc, time::Duration};
type View = El<App>;
fn line() -> View {
    row().align(Align::Center).gap(4.)
}
fn button(label: &str, key: &str, press: impl Fn(&mut App) + 'static) -> View {
    line()
        .key(key.to_owned())
        .role(Role::Button)
        .label(label.to_owned())
        .on_press(press)
        .pad_x(9.)
        .h(30.)
        .radius(7.)
        .justify(Justify::Center)
        .child(text(label.to_owned()).font(TextRole::Callout).min_w(0.))
}
fn action(label: &str, a: Action) -> View {
    button(label, label, move |m| m.action(a))
}
fn field(key: &str, label: &str, value: &str, change: impl Fn(&mut App, &str) + 'static) -> View {
    el::text_input(key.to_string())
        .label(label.to_string())
        .placeholder(label.to_string())
        .value(value.to_owned())
        .on_input(change)
        .h(32.)
        .pad_x(8.)
        .fill(token::WELL)
        .radius(6.)
        .w(0.)
        .grow(1.)
}
fn tabs(m: &App) -> View {
    let width = m.window.size().0;
    let count = (((width - 100.) / 110.) as usize).max(1);
    let start = m.active.saturating_sub(count - 1);
    let mut bar = line().fill(parts::SIDE).pad_x(10.).h(42.);
    if start > 0 {
        bar = bar.child(parts::tool(
            Icon::ChevronLeft,
            "Previous tab",
            |m: &mut App| m.action(Back),
        ))
    }
    for (i, t) in m.tabs.iter().enumerate().skip(start).take(count) {
        let name = t.doc.name();
        let title = if t.dirty {
            format!("•  {name}")
        } else {
            name.clone()
        };
        let tab = line()
            .w(((width - 136.) / count as f32 - 4.).min(185.))
            .radius(7.)
            .h(32.)
            .pad_x(6.)
            .key(format!("tab/{}", t.id))
            .label(title.clone())
            .role(Role::Tab)
            .selected(i == m.active)
            .on_press(move |m: &mut App| m.activate(i))
            .child(
                text(title)
                    .font(TextRole::Callout)
                    .min_w(0.)
                    .grow(1.)
                    .tooltip(
                        t.doc
                            .path
                            .as_ref()
                            .map_or_else(|| name.clone(), |p| p.display().to_string()),
                    ),
            )
            .child(
                parts::tool(Icon::Close, format!("Close {name}"), move |m: &mut App| {
                    m.activate(i);
                    m.action(Close)
                })
                .size(26.)
                .key(format!("close/{}", t.id)),
            );
        bar = bar.child(if i == m.active {
            tab.fill(token::SURFACE)
        } else {
            tab
        })
    }
    if start + count < m.tabs.len() {
        bar = bar.child(parts::tool(
            Icon::ChevronRight,
            "Next tab",
            |m: &mut App| m.action(Next),
        ))
    }
    bar.child(parts::tool(Icon::Add, "New tab (Ctrl+T)", |m: &mut App| m.action(New)).key("new"))
}

fn options(m: &App) -> View {
    let mut tools = col().gap(4.).pad(10.).fill(parts::SIDE);
    for group in [
        vec![
            ("Open", Open),
            ("Recent files", Recent),
            ("Save", Save),
            ("Save as", SaveAs),
            ("Print", Print),
        ],
        vec![
            ("Find", Find),
            ("Replace", Replace),
            ("Go to line", Line),
            ("Date and time", Date),
        ],
        vec![
            ("Word wrap", Wrap),
            ("Line numbers", Numbers),
            ("Font", Font),
            ("−", Zoom(-10)),
            ("100%", Zoom(0)),
            ("+", Zoom(10)),
        ],
    ] {
        tools = tools.child(
            line()
                .scroll(Axis::Horizontal)
                .children(group.into_iter().map(|(label, a)| {
                    parts::chosen(
                        action(label, a),
                        match a {
                            Wrap => m.wrap,
                            Numbers => m.numbers,
                            _ => false,
                        },
                    )
                })),
        )
    }
    tools
}
fn panel(m: &App, p: Panel) -> View {
    let cancel = || parts::tool(Icon::Close, "Dismiss", App::dismiss).key("dismiss");
    let mut bar = line().pad_x(12.).h(42.).fill(parts::SIDE);
    match p {
        Panel::Encoding => {
            let mut list = line().scroll(Axis::Horizontal).h(36.);
            for encoding in Encoding::ALL {
                let choose = button(encoding.name(), encoding.name(), move |m| {
                    let t = m.current();
                    if t.doc.encoding != encoding {
                        t.doc.encoding = encoding;
                        t.doc.unmarked = false;
                        t.changed()
                    }
                    m.dismiss()
                });
                list = list.child(parts::chosen(choose, m.tab().doc.encoding == encoding))
            }
            bar = bar.child(list.w(0.).grow(1.))
        }
        Panel::Endings => {
            for ending in [Ending::Crlf, Ending::Lf, Ending::Cr] {
                let choose = button(ending.name(), ending.name(), move |m| {
                    let t = m.current();
                    if t.doc.ending != ending {
                        t.doc.ending = ending;
                        t.changed()
                    }
                    m.dismiss()
                });
                bar = bar.child(parts::chosen(choose, m.tab().doc.ending == ending))
            }
        }
        Panel::Options => return options(m),
        Panel::Recent => {
            let mut list = col()
                .max_h(130.)
                .scroll(Axis::Vertical)
                .fill(parts::SIDE)
                .pad_x(12.);
            if m.recent.is_empty() {
                list = list.child(text("No recent files").pad_y(8.))
            }
            for (i, path) in m.recent.iter().enumerate() {
                let path = path.clone();
                list = list.child(
                    button(
                        &path.display().to_string(),
                        &format!("recent/{i}"),
                        move |m| {
                            m.dismiss();
                            m.open(vec![path.clone()])
                        },
                    )
                    .justify(Justify::Start),
                )
            }
            return list;
        }
        Panel::Close | Panel::Disk => {
            let close = p == Panel::Close;
            let question = if close {
                format!("Save changes to {}?", m.tab().doc.name())
            } else {
                "This file changed on disk. Reloading replaces your edits.".into()
            };
            let actions = if close {
                line()
                    .child(button("Save", "confirm", |m| m.save(false, true)).fill(parts::CHOSEN))
                    .child(button("Don’t save", "discard", App::discard))
            } else {
                line()
                    .child(button("Keep mine", "keep", App::keep).fill(parts::CHOSEN))
                    .child(button("Reload", "reload", App::reload))
                    .child(action("Save as", SaveAs))
            };
            return col()
                .pad(12.)
                .gap(8.)
                .fill(parts::SIDE)
                .child(text(question).wrap(2).font(TextRole::Headline))
                .child(actions.child(button("Cancel", "cancel", App::dismiss)));
        }
        Panel::Font => {
            bar = bar
                .child(
                    field("font", "Theme font", &m.font, |m, s| m.font = s.into())
                        .on_submit(|m, _| m.dismiss()),
                )
                .child(button("Default", "default", |m| {
                    m.size = 16;
                    m.font.clear()
                }))
                .child(button("−", "smaller", |m| m.size = (m.size - 1).max(8)))
                .child(text(format!("{} px", m.size)))
                .child(button("+", "larger", |m| m.size = (m.size + 1).min(72)));
        }
        Panel::Line => {
            bar = bar
                .child(
                    field("query", "Line number", &m.search.query, |m, s| {
                        m.search.query = s.into()
                    })
                    .on_submit(|m, _| m.find(Task::Line)),
                )
                .child(button("Go", "go", |m| m.find(Task::Line)))
        }
        Panel::Find | Panel::Replace => {
            bar = bar
                .child(
                    field("query", "Find", &m.search.query, |m, s| {
                        m.search.query = s.into()
                    })
                    .on_submit(|m, _| m.find(Task::Next)),
                )
                .child(parts::tool(
                    Icon::ChevronUp,
                    "Previous match",
                    |m: &mut App| m.find(Task::Previous),
                ))
                .child(parts::tool(
                    Icon::ChevronDown,
                    "Next match",
                    |m: &mut App| m.find(Task::Next),
                ))
                .child(parts::chosen(
                    button("Aa", "case", |m| m.search.case = !m.search.case)
                        .label("Match case")
                        .tooltip("Match case"),
                    m.search.case,
                ))
                .child(parts::chosen(
                    button("Word", "word", |m| m.search.word = !m.search.word).label("Whole words"),
                    m.search.word,
                ))
                .child(parts::chosen(
                    button(".*", "regex", |m| m.search.regex = !m.search.regex)
                        .label("Regular expression")
                        .tooltip("Regular expression"),
                    m.search.regex,
                ));
            let second = if p == Panel::Replace {
                line()
                    .child(
                        field("replace", "Replace with", &m.search.replacement, |m, s| {
                            m.search.replacement = s.into()
                        })
                        .on_submit(|m, _| m.find(Task::Replace)),
                    )
                    .child(button("Replace", "replace-one", |m| m.find(Task::Replace)))
                    .child(button("Replace all", "replace-all", |m| m.find(Task::All)))
            } else {
                line().child(action("Replace", Replace))
            };
            return col()
                .child(bar.child(cancel()))
                .child(second.pad_x(12.).h(38.).fill(parts::SIDE));
        }
    }
    bar.child(cancel())
}

fn inline(s: &str) -> Vec<Run> {
    let mut rest = s;
    let mut runs = vec![];
    while let Some(i) = rest.find(['*', '`', '[', '_']) {
        if i > 0 {
            runs.push(Run::new(rest[..i].to_string()))
        }
        rest = &rest[i..];
        if let Some(link) = rest.strip_prefix('[')
            && let Some((label, url)) = link.split_once("](")
            && let Some((url, end)) = url.split_once(')')
        {
            runs.push(Run::new(label.to_owned()).underline().link(url.to_owned()));
            rest = end;
            continue;
        }
        let marker = if rest.starts_with("**") || rest.starts_with("__") {
            &rest[..2]
        } else {
            &rest[..1]
        };
        if marker != "["
            && let Some((value, end)) = rest[marker.len()..].split_once(marker)
        {
            let run = Run::new(value.to_owned());
            runs.push(match marker {
                "**" | "__" => run.bold(),
                "`" => run.code(),
                _ => run.italic(),
            });
            rest = end
        } else {
            runs.push(Run::new(marker.to_string()));
            rest = &rest[marker.len()..]
        }
    }
    if !rest.is_empty() {
        runs.push(Run::new(rest.to_owned()))
    }
    runs
}
fn markdown(m: &App) -> View {
    let mut code = false;
    let mut body = col().pad(24.).gap(5.).scroll(Axis::Vertical);
    let t = m.tab();
    for line in t.doc.text[t.section.bytes.clone()].lines() {
        if line.starts_with("```") {
            code = !code;
            continue;
        }
        let level = line.chars().take_while(|&c| c == '#').count();
        let p = if code {
            el::rich_text([Run::new(line.to_owned()).code()])
        } else if level > 0 && line[level..].starts_with(' ') {
            el::rich_text(inline(line[level..].trim()))
                .font(if level == 1 {
                    TextRole::LargeTitle
                } else if level == 2 {
                    TextRole::Title1
                } else {
                    TextRole::Title3
                })
                .pad_y(5.)
        } else if let Some(s) = line.strip_prefix("> ") {
            el::rich_text(inline(s))
                .pad(10.)
                .fill(parts::SIDE)
                .color(token::SECONDARY)
        } else if let Some(s) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            el::rich_text(inline(&format!("  •    {s}")))
        } else if line.is_empty() {
            el::el().h(6.)
        } else {
            el::rich_text(inline(line))
        };
        body = body.child(p.w_full().selectable().on_link(|m: &mut App, url| {
            if !m.window.is_headless() && url.starts_with("https://") {
                use windows::{
                    Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
                    core::{HSTRING, PCWSTR, w},
                };
                // SAFETY: only a user-activated HTTPS link goes to Windows' registered browser.
                unsafe {
                    ShellExecuteW(
                        None,
                        w!("open"),
                        &HSTRING::from(url),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
        }))
    }
    body
}

fn body(m: &App) -> View {
    let t = m.tab();
    if t.preview || m.closing {
        if let Some(e) = &t.edit {
            e.hide()
        }
        return if m.closing {
            parts::empty(Icon::File, "Keeping drafts…", "", None)
        } else {
            markdown(m)
        };
    }
    let size = m.size as f32 * m.zoom as f32 / 100.;
    let mut body = row()
        .pad_x(12.)
        .pad_y(10.)
        .gap(8.)
        .fill(token::SURFACE)
        .clip();
    if m.numbers {
        let scale = m.window.scale();
        let lines = t.edit.as_ref().map_or_else(
            || {
                (0..t.doc.text[t.section.bytes.clone()]
                    .lines()
                    .take(120)
                    .count())
                    .map(|i| (i as isize + 1, (i as f32 * size * 1.25 * scale) as i32))
                    .collect()
            },
            |e| e.lines(m.window.size().1 * scale),
        );
        body = body.child(
            col()
                .w(54.)
                .clip()
                .children(lines.into_iter().map(|(n, y)| {
                    text((n + t.section.line).to_string())
                        .absolute(0., y as f32 / scale)
                        .w(50.)
                        .text_align(el::TextAlign::End)
                        .text_size(size.min(14.))
                        .color(token::SECONDARY)
                })),
        )
    }
    let edit = if let Some(editor) = t.edit.clone() {
        let (font, size, zoom, wrap) = (m.font.clone(), m.size, m.zoom, m.wrap);
        el::paint(move |frame, r, _| editor.place(r, frame.theme, &font, size, zoom, wrap))
            .role(Role::MultilineTextInput)
            .label(t.doc.name())
    } else if m.loading > 0 && t.id == 0 {
        parts::empty(Icon::File, "Opening…", "", None)
    } else {
        let txt = &t.doc.text[t.section.bytes.clone()];
        let sample = &txt[..txt.floor_char_boundary(16384)];
        let mut field = el::text_area("document")
            .label("Document")
            .value(sample.to_owned())
            .text_size(size)
            .on_input(|m: &mut App, s| {
                let t = m.current();
                if t.doc.text.len() > 16384 {
                    return;
                }
                t.doc.text = Arc::new(s.into());
                t.section.bytes = 0..s.len();
                t.changed();
                m.refresh()
            });
        if !m.font.is_empty() {
            field = field.family(m.font.clone())
        }
        field
    };
    body.child(edit.w(0.).grow(1.).h_full())
}

fn status(m: &App) -> View {
    let t = m.tab();
    let (line_no, column) = t.edit.as_ref().map_or((1, 1), |e| e.position());
    let line_no = line_no + t.section.line;
    let (chars, words) = t.count;
    let counts = if m.window.size().0 < 560. {
        format!("{chars} ch · {words} w")
    } else {
        format!("{chars} characters    {words} words")
    };
    line()
        .h(34.)
        .pad_x(6.)
        .fill(parts::SIDE)
        .child(button(
            &format!("Ln {line_no}, Col {column}"),
            "position",
            |m| m.action(Line),
        ))
        .child(
            text(counts.clone())
                .tooltip(counts)
                .font(TextRole::Footnote)
                .color(token::SECONDARY)
                .min_w(0.)
                .grow(1.),
        )
        .child(button(&format!("{}%", m.zoom), "zoom", |m| m.action(Zoom(0))).tooltip("Reset zoom"))
        .child(
            button(t.doc.ending.name(), "ending", |m| {
                m.panel = Some(Panel::Endings);
                if let Some(e) = &m.tab().edit {
                    e.toolbar_focus()
                }
            })
            .tooltip("Change line endings"),
        )
        .child(
            button(t.doc.encoding.name(), "encoding", |m| {
                m.panel = Some(Panel::Encoding);
                if let Some(e) = &m.tab().edit {
                    e.toolbar_focus()
                }
            })
            .tooltip("Change encoding"),
        )
}

pub fn page(m: &App) -> View {
    let narrow = m.window.size().0 < 550.;
    let mut title = TitleBar::new(if narrow { "" } else { "Notepad" }).leading(parts::chosen(
        parts::tool(Icon::More, "File and edit", |m: &mut App| {
            if m.panel.is_some() {
                m.dismiss()
            } else {
                m.action(Options)
            }
        })
        .key("options"),
        m.panel == Some(Panel::Options),
    ));
    if m.tab().markdown() {
        title = title.centre(parts::chosen(action("Preview", Preview), m.tab().preview));
    }
    if !narrow || !m.tab().markdown() {
        title = title.trailing(parts::tool(Icon::Folder, "Open (Ctrl+O)", |m: &mut App| {
            m.action(Open)
        }))
    }
    title = title
        .trailing(
            parts::tool(icons::SAVE, "Save (Ctrl+S)", |m: &mut App| m.action(Save)).key("save"),
        )
        .trailing(
            parts::tool(Icon::Search, "Find (Ctrl+F)", |m: &mut App| m.action(Find)).key("find"),
        );
    let mut content = col()
        .h_full()
        .child(tabs(m))
        .children(m.panel.map(|p| panel(m, p)));
    if !m.notice.is_empty() {
        content = content.child(
            line()
                .pad_x(12.)
                .pad_y(4.)
                .fill(parts::CHOSEN)
                .child(
                    text(m.notice.clone())
                        .wrap(2)
                        .tooltip(m.notice.clone())
                        .min_w(0.)
                        .grow(1.),
                )
                .children(
                    (m.tab().dirty || m.notice.contains("Save")).then(|| action("Save as", SaveAs)),
                )
                .child(parts::tool(
                    Icon::Close,
                    "Dismiss message",
                    |m: &mut App| m.notice.clear(),
                )),
        )
    }
    let t = m.tab();
    if !t.section.whole(&t.doc.text) {
        let range = &t.section.bytes;
        content = content.child(
            line()
                .h(34.)
                .pad_x(12.)
                .fill(parts::SIDE)
                .child(parts::enabled(
                    action("Previous", Section(false)).tooltip("Ctrl+Page Up"),
                    range.start > 0,
                ))
                .child(
                    text(format!(
                        "Line {}  ·  {}",
                        t.section.line + 1,
                        glaze_app::files::size(t.doc.text.len() as u64)
                    ))
                    .grow(1.)
                    .font(TextRole::Footnote)
                    .color(token::SECONDARY)
                    .text_align(el::TextAlign::Center),
                )
                .child(parts::enabled(
                    action("Next", Section(true)).tooltip("Ctrl+Page Down"),
                    range.end < t.doc.text.len(),
                )),
        );
    }
    content = content.child(body(m).h(0.).grow(1.)).child(status(m));
    if m.tab().pending {
        content = content.child(
            el::el()
                .key(format!("count/{}/{}", m.tab().id, m.tab().version))
                .absolute(0., 0.)
                .size(0.)
                .on_timeout(Duration::from_millis(350), App::refresh),
        )
    }
    parts::page(&m.window, title, content)
        .on_drop_files(|m, paths| m.open(paths.to_vec()))
        .on_key(|m, key, tx| {
            if let Some(a) = shortcut(key.0, tx.modifiers()) {
                m.action(a);
                Handled::Yes
            } else {
                Handled::No
            }
        })
}
