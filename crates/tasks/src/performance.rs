use crate::{
    app::App,
    glaze::Reading,
    rows::Page,
    sample::{Id, Kind, Sample, Task},
};
use glaze_app::{
    files::size,
    glaze_ui::{
        Op, Point, Role, TextRole,
        el::{self, Align, Axis, El, col, row, text, token},
    },
    kit::{Button, ButtonKind, Segmented},
    parts,
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn percent(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), |n| format!("{n:.1}%"))
}
pub fn rate(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), |n| format!("{}/s", size(n as u64)))
}

struct Metric {
    name: String,
    subtitle: String,
    value: Option<f64>,
    rate: bool,
    extra: Vec<(String, String)>,
    rank: usize,
    facts: Vec<(&'static str, String)>,
}
impl Metric {
    fn label(&self) -> String {
        if self.rate {
            rate(self.value)
        } else {
            percent(self.value)
        }
    }
}
fn metrics(s: &Sample) -> Vec<Metric> {
    let time = s.uptime;
    let mut metrics = vec![
        Metric {
            name: "CPU".into(),
            extra: vec![],
            rank: 0,
            subtitle: format!("{} logical processors", s.cores.len()),
            value: s.cpu,
            rate: false,
            facts: vec![
                (
                    "Speed",
                    if s.speed > 0. {
                        format!("{:.2} GHz", s.speed / 1000.)
                    } else {
                        "—".into()
                    },
                ),
                ("Processes", s.tasks.len().to_string()),
                (
                    "Threads",
                    s.tasks.iter().map(|p| p.threads).sum::<u32>().to_string(),
                ),
                (
                    "Handles",
                    s.tasks
                        .iter()
                        .map(|p| p.handles as u64)
                        .sum::<u64>()
                        .to_string(),
                ),
                (
                    "Up time",
                    format!(
                        "{}d {}h {}m",
                        time / 86400,
                        time / 3600 % 24,
                        time / 60 % 60
                    ),
                ),
            ],
        },
        Metric {
            name: "Memory".into(),
            extra: vec![],
            rank: 1,
            subtitle: format!("{} installed", size(s.physical)),
            value: (s.physical > 0).then_some(100. - 100. * s.free as f64 / s.physical as f64),
            rate: false,
            facts: vec![
                ("In use", size(s.physical.saturating_sub(s.free))),
                ("Available", size(s.free)),
                ("Cached", size(s.cached)),
                ("Committed", size(s.committed)),
                ("Commit limit", size(s.limit)),
            ],
        },
    ];
    for d in &s.devices {
        let facts = match d.kind {
            Kind::Disk => vec![("Read", rate(Some(d.read))), ("Write", rate(Some(d.write)))],
            Kind::Network => vec![
                ("Receive", rate(Some(d.read))),
                ("Send", rate(Some(d.write))),
            ],
            Kind::Gpu => vec![("Utilization", percent(Some(d.value)))],
        };
        metrics.push(Metric {
            name: d.name.clone(),
            extra: d.facts.clone(),
            rank: if d.kind == Kind::Gpu { 3 } else { 2 },
            subtitle: d.model.clone(),
            value: Some(d.value),
            rate: d.kind != Kind::Gpu,
            facts,
        });
    }
    metrics
}

pub struct Program {
    pub id: Id,
    pub name: String,
    ended: Cell<Option<u64>>,
}
impl Program {
    pub fn status(&self, now: u64) -> String {
        match self.ended.get().map(|at| now.saturating_sub(at)) {
            None => format!("PID {}", self.id.0),
            Some(n) if n < 60 => format!("Ended {n} s ago"),
            Some(n) => format!("Ended {} min ago", n / 60),
        }
    }
}

const HOUR: usize = 3600;
struct Moment {
    at: u64,
    top: [[Option<(Rc<Program>, f32)>; 3]; 4],
}
#[derive(Default)]
pub struct History {
    lines: HashMap<String, VecDeque<f32>>,
    frames: VecDeque<Moment>,
    live: HashMap<Id, Rc<Program>>,
    pub range: usize,
    pub cursor: Option<u64>,
    pub pinned: bool,
}
const SECONDS: [usize; 4] = [60, 300, 900, HOUR];
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl History {
    pub fn push(&mut self, s: &Sample) {
        self.record(s, now());
    }
    pub fn record(&mut self, s: &Sample, at: u64) {
        let local = Reading::from(s, &[]);
        let mut values = metrics(s)
            .into_iter()
            .map(|m| (m.name, m.value))
            .collect::<Vec<_>>();
        values.push(("Glaze CPU".into(), Some(local.cpu)));
        values.push(("Resident".into(), Some(local.resident as f64)));
        values.extend(
            s.cores
                .iter()
                .enumerate()
                .map(|(i, v)| (format!("core-{i}"), Some(*v))),
        );
        while self.frames.back().is_some_and(|f| f.at >= at) {
            self.frames.pop_back();
            for line in self.lines.values_mut() {
                line.pop_back();
            }
        }
        while self
            .frames
            .front()
            .is_some_and(|f| at - f.at >= HOUR as u64)
        {
            self.frames.pop_front();
            for line in self.lines.values_mut() {
                line.pop_front();
            }
        }
        // A cold sampler has no rate counters yet. Preserve graphs over a minimize or pause.
        for line in self.lines.values_mut() {
            line.push_back(-1.);
        }
        if s.cpu.is_some() {
            self.lines
                .retain(|k, _| values.iter().any(|(name, _)| k == name));
        }
        for (name, value) in values {
            let line = self
                .lines
                .entry(name)
                .or_insert_with(|| VecDeque::from(vec![-1.; self.frames.len() + 1]));
            *line.back_mut().unwrap() = value.unwrap_or(-1.) as f32;
        }
        let ids: HashSet<_> = s.tasks.iter().map(|p| p.id).collect();
        self.live.retain(|id, p| {
            if ids.contains(id) {
                true
            } else {
                p.ended.set(Some(at));
                false
            }
        });
        let mut ranks: [Vec<(&Task, f32)>; 4] = Default::default();
        for p in &s.tasks {
            let u = p.usage;
            for (list, v) in ranks
                .iter_mut()
                .zip([u.cpu, Some(u.memory as f64), u.io, u.gpu])
            {
                let v = v.unwrap_or_default() as f32;
                if v <= 0. {
                    continue;
                }
                let i = list.partition_point(|(_, old)| *old >= v);
                if i < 3 {
                    list.insert(i, (p, v));
                    list.truncate(3);
                }
            }
        }
        let top = ranks.map(|list| {
            let mut items = list.into_iter();
            std::array::from_fn(|_| {
                items.next().map(|(p, v)| {
                    let name = self.live.entry(p.id).or_insert_with(|| {
                        Rc::new(Program {
                            id: p.id,
                            name: p.info.name.chars().take(80).collect(),
                            ended: Cell::new(None),
                        })
                    });
                    (name.clone(), v)
                })
            })
        });
        self.frames.push_back(Moment { at, top });
        if self.cursor.is_some_and(|t| at.abs_diff(t) >= self.span()) {
            self.reset();
        }
    }
    pub fn reset(&mut self) {
        self.cursor = None;
        self.pinned = false;
    }
    fn span(&self) -> u64 {
        SECONDS[self.range] as u64
    }
    pub fn last(&self) -> u64 {
        self.frames.back().map_or(0, |f| f.at)
    }
    fn index(&self) -> Option<usize> {
        let at = self.cursor.unwrap_or_else(|| self.last());
        self.frames.binary_search_by_key(&at, |f| f.at).ok()
    }
    pub fn step(&mut self, right: bool) {
        let Some(i) = self.index() else { return };
        if let Some(f) = self
            .frames
            .get(if right { i + 1 } else { i.saturating_sub(1) })
            && self.last() - f.at < self.span()
        {
            self.cursor = Some(f.at);
            self.pinned = true
        }
    }
    fn ceiling(&self, key: &str) -> f64 {
        self.lines.get(key).map_or(1., |l| {
            l.iter()
                .rev()
                .take(self.span() as usize)
                .copied()
                .fold(1., f32::max) as f64
                * 1.12
        })
    }
    fn graph(&self, key: &str, max: f64, large: bool) -> El<App> {
        let span = if large || key.starts_with("core-") {
            self.span()
        } else {
            60
        };
        let end = self.last();
        let pos = |at: u64| 1. - end.saturating_sub(at) as f32 / (span - 1) as f32;
        let values = self
            .lines
            .get(key)
            .map(|l| {
                self.frames
                    .iter()
                    .zip(l)
                    .rev()
                    .take_while(|(f, _)| end - f.at < span)
                    .map(|(f, v)| (f.at, pos(f.at), *v))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let cursor = self.cursor.map(pos);
        el::paint(move |f, r, _| {
            let color = f.theme.color.accent;
            if large {
                for i in 0..=4 {
                    let y = r.top + i as f32 * r.height() / 4.;
                    f.push(Op::Line {
                        from: Point::new(r.left, y),
                        to: Point::new(r.right, y),
                        width: 1.,
                        color: f.theme.color.separator,
                    });
                }
                if let Some(x) = cursor {
                    let x = r.left + x * r.width();
                    f.push(Op::Line {
                        from: Point::new(x, r.top),
                        to: Point::new(x, r.bottom),
                        width: 1.,
                        color,
                    });
                }
            }
            let width = f.px(if large { 2. } else { 1.5 });
            let point = |(_, x, v): (u64, f32, f32)| {
                Point::new(
                    r.left + x * r.width(),
                    r.bottom - width - (v / max as f32).clamp(0., 1.) * (r.height() - width * 2.),
                )
            };
            for pair in values.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if a.0 - b.0 > 2 || a.2 < 0. || b.2 < 0. {
                    continue;
                }
                f.push(Op::Line {
                    from: point(a),
                    to: point(b),
                    width,
                    color,
                });
            }
        })
        .role(Role::Image)
        .label(format!("{key}, last {} minutes", span / 60))
    }
}
fn metric(label: &str, value: String) -> El<App> {
    col()
        .gap(4.)
        .min_w(0.)
        .child(
            text(label.to_string())
                .font(TextRole::Footnote)
                .color(token::SECONDARY),
        )
        .child(text(value.clone()).tooltip(value).font(TextRole::Title3))
}
pub fn sidebar(m: &App, compact: bool) -> El<App> {
    let all = metrics(&m.sample);
    let current = all.iter().find(|v| v.name == m.device).unwrap_or(&all[0]);

    let mut side = parts::sidebar(if compact { 166. } else { 208. });
    for item in &all {
        let key = item.name.clone();
        let label = item.label();
        let chart = m.history.graph(
            &key,
            if item.rate {
                m.history.ceiling(&key)
            } else {
                100.
            },
            false,
        );
        let active = m.page == Page::Performance && key == current.name;
        let tile = row()
            .key(format!("device/{key}"))
            .h(54.)
            .gap(12.)
            .pad_x(10.)
            .radius(10.)
            .align(Align::Center)
            .role(Role::Button)
            .label(format!("{key} {label}"))
            .tooltip(key.clone())
            .child(chart.w(if compact { 36. } else { 54. }).h(32.))
            .child(
                col()
                    .w(0.)
                    .grow(1.)
                    .gap(3.)
                    .child(text(key.clone()).font(TextRole::Headline))
                    .child(text(label).font(TextRole::Footnote).color(token::SECONDARY)),
            )
            .on_press(move |m: &mut App| {
                m.device = key.clone();
                m.go(Page::Performance)
            });
        side = side.child(parts::chosen(tile, active));
    }
    side.child(el::el().h(10.))
}
pub fn performance(m: &App) -> El<App> {
    let all = metrics(&m.sample);
    let current = all.iter().find(|v| v.name == m.device).unwrap_or(&all[0]);
    let h = &m.history;
    let mut top = row()
        .align(Align::Center)
        .gap(12.)
        .child(
            col()
                .w(0.)
                .grow(1.)
                .child(
                    text(current.name.clone())
                        .tooltip(current.name.clone())
                        .font(TextRole::Title1),
                )
                .child(
                    text(current.subtitle.clone())
                        .font(TextRole::Callout)
                        .color(token::SECONDARY),
                ),
        )
        .child(text(current.label()).font(TextRole::Title1));
    let cpu = current.name == "CPU";
    if cpu && !m.sample.cores.is_empty() {
        top = top.child(
            Segmented::new("CPU graphs", ["Total", "Cores"], m.cores as usize)
                .key("cores")
                .on_change(|m: &mut App, i| m.cores = i == 1)
                .build()
                .w(136.),
        );
    }
    let ceiling = if current.rate {
        m.history.ceiling(&current.name)
    } else {
        100.
    };
    let height = (m.window.size().1 - if cpu { 432. } else { 524. }).clamp(126., 420.);
    let plot = if cpu && m.cores && !m.sample.cores.is_empty() {
        let count = m.sample.cores.len();
        let cols = (count as f32).sqrt().ceil() as usize;
        let rows = count.div_ceil(cols);
        el::grid(cols as u16).gap(7.).children((0..count).map(|i| {
            m.history
                .graph(&format!("core-{i}"), 100., false)
                .h((height / rows as f32 - 7.).max(40.))
                .fill(parts::SIDE)
                .radius(5.)
                .tooltip(format!("Processor {i} · {:.1}%", m.sample.cores[i]))
        }))
    } else {
        m.history
            .graph(&current.name, ceiling, true)
            .key("plot")
            .focusable()
            .on_pointer(|m, e, _| {
                use el::PointerPhase::*;
                let h = &mut m.history;
                if !matches!(e.phase, Hover | Down) || (h.pinned && e.phase == Hover) {
                    return false;
                }
                if h.pinned {
                    h.reset();
                    return true;
                }
                let t = h.last().saturating_sub(
                    ((1. - e.local.x / e.size.0) * (h.span() - 1) as f32).round() as u64,
                );
                let next = h.frames.binary_search_by_key(&t, |f| f.at).ok().map(|_| t);
                let changed = h.cursor != next;
                h.cursor = next;
                h.pinned = e.phase == Down && next.is_some();
                changed || h.pinned
            })
            .w_full()
            .h(height)
    };

    let mut detail = col()
        .w_full()
        .h(0.)
        .grow(1.)
        .scroll(Axis::Vertical)
        .gap(14.)
        .child(top)
        .child(
            row()
                .align(Align::Center)
                .child(
                    Segmented::new("History", ["1 min", "5 min", "15 min", "1 hour"], h.range)
                        .key("range")
                        .on_change(|m: &mut App, i| {
                            m.history.range = i;
                            m.history.reset()
                        })
                        .build()
                        .w(278.),
                )
                .child(el::el().grow(1.))
                .child(
                    text(if current.rate {
                        rate(Some(ceiling))
                    } else {
                        "100%".into()
                    })
                    .font(TextRole::Footnote)
                    .color(token::SECONDARY),
                ),
        )
        .child(plot);
    let index = h.index();
    let v = index
        .and_then(|i| h.lines.get(&current.name)?.get(i))
        .filter(|v| **v >= 0.)
        .map(|v| *v as f64);
    let at = glaze_app::when::local(
        UNIX_EPOCH + Duration::from_secs(h.cursor.unwrap_or_else(|| h.last())),
    );
    let value = if current.rate { rate(v) } else { percent(v) };
    let mut summary = row()
        .h(32.)
        .align(Align::Center)
        .gap(12.)
        .child(
            text(if current.rank == 2 {
                "Top I/O · all devices"
            } else if current.rank == 3 {
                "Top processes · all GPUs"
            } else {
                "Top processes"
            })
            .font(TextRole::Headline),
        )
        .child(
            text(format!(
                "{:02}:{:02}:{:02}   ·   {value}",
                at.wHour, at.wMinute, at.wSecond
            ))
            .color(token::SECONDARY)
            .grow(1.),
        );
    if h.cursor.is_some() {
        summary = summary.child(
            Button::new(if h.pinned { "Unpin" } else { "Live" })
                .kind(ButtonKind::Gray)
                .on_press(|m: &mut App| m.history.reset())
                .build(),
        );
    } else if !(cpu && m.cores) {
        summary = summary.child(
            text("Click to pin")
                .color(token::SECONDARY)
                .font(TextRole::Footnote),
        );
    }
    let mut list = col().min_h(124.).child(summary);
    if let Some(i) = index {
        let top = &h.frames[i].top[current.rank];
        if top[0].is_none() {
            list = list.child(text("No activity recorded").color(token::SECONDARY));
        }
        for (program, v) in top.iter().flatten() {
            let p = program.clone();
            let value = match current.rank {
                1 => size(*v as u64),
                2 => rate(Some(*v as f64)),
                _ => percent(Some(*v as f64)),
            };
            list = list.child(
                row()
                    .key(format!("top/{}", p.id.0))
                    .role(Role::Button)
                    .label(p.name.clone())
                    .h(31.)
                    .gap(12.)
                    .align(Align::Center)
                    .radius(6.)
                    .child(text(p.name.clone()).grow(1.).min_w(0.))
                    .child(
                        text(p.status(h.last()))
                            .font(TextRole::Footnote)
                            .color(token::SECONDARY),
                    )
                    .child(text(value).w(112.).text_align(el::TextAlign::End))
                    .on_press(move |m: &mut App| m.inspect_history(&p)),
            );
        }
    }
    detail = detail.child(list);
    if current.rank == 2 {
        detail = detail.child(
            text("Process I/O includes files, pipes and network traffic across this PC.")
                .wrap(2)
                .color(token::SECONDARY),
        );
    }
    if current.rank == 1
        && let (Some(modified), Some(standby)) = (m.sample.modified, m.sample.standby)
    {
        let s = &m.sample;
        let parts = [
            ("In use", s.physical.saturating_sub(s.free + modified)),
            ("Modified", modified),
            ("Standby", standby),
            ("Free", s.free.saturating_sub(standby)),
        ];
        detail = detail
            .child(
                row()
                    .h(14.)
                    .gap(2.)
                    .radius(5.)
                    .children(parts.iter().enumerate().map(|(i, (_, n))| {
                        el::el()
                            .w(0.)
                            .grow(*n as f32)
                            .fill(token::ACCENT)
                            .opacity(1. - i as f32 * 0.26)
                    })),
            )
            .child(
                el::grid(4)
                    .gap(8.)
                    .children(parts.map(|(label, n)| metric(label, size(n)))),
            );
    }
    if let Some(d) = m.sample.devices.iter().find(|d| d.name == current.name) {
        for (root, free) in &d.volumes {
            let path = root.clone();
            detail = detail.child(
                Button::new(format!("{} free on {root}   ·   View storage", size(*free)))
                    .kind(ButtonKind::Gray)
                    .on_press(move |m: &mut App| m.storage(path.clone()))
                    .build(),
            );
        }
    }
    detail.child(
        el::grid(3).gap(16.).children(
            current
                .facts
                .iter()
                .skip(
                    if current.rank == 1
                        && m.sample.modified.is_some()
                        && m.sample.standby.is_some()
                    {
                        1
                    } else {
                        0
                    },
                )
                .map(|(k, v)| metric(k, v.clone()))
                .chain(current.extra.iter().map(|(k, v)| metric(k, v.clone()))),
        ),
    )
}
pub fn glaze(m: &App) -> El<App> {
    let v = Reading::from(&m.sample, &[]);
    let chart = |key: &str, value: String| {
        row()
            .w(0.)
            .grow(1.)
            .gap(16.)
            .align(Align::Center)
            .child(metric(key, value))
            .child(
                m.history
                    .graph(key, m.history.ceiling(key), false)
                    .h(38.)
                    .w(0.)
                    .grow(1.),
            )
    };
    let mut panel = col().gap(12.).child(
        row()
            .gap(32.)
            .child(chart("Glaze CPU", format!("{:.2}%", v.cpu)))
            .child(chart("Resident", size(v.resident)))
            .child(metric("Private", size(v.private))),
    );
    let label = if let Some(r) = &m.measurement {
        format!("Measuring · {} s", 10usize.saturating_sub(r.readings.len()))
    } else {
        ["Measure 10 s", "Compare 10 s", "New baseline"][m.reports.len()].to_string()
    };
    let mut actions = row()
        .align(Align::Center)
        .gap(8.)
        .child(
            Button::new(label)
                .key("measure")
                .disabled(m.paused || m.busy || m.measurement.is_some())
                .on_press(App::measure)
                .build(),
        )
        .child(
            Button::new("Review efficiency")
                .key("efficiency")
                .kind(ButtonKind::Gray)
                .on_press(|m: &mut App| m.efficiency(false))
                .build(),
        )
        .child(
            Button::new(if m.restore {
                "Restore indexing"
            } else {
                "Reduce indexing"
            })
            .key("index")
            .kind(ButtonKind::Gray)
            .on_press(App::index)
            .build(),
        );
    if m.history_id.is_some() {
        actions = actions.child(
            Button::new("Undo")
                .kind(ButtonKind::Plain)
                .key("undo")
                .on_press(|m: &mut App| m.efficiency(true))
                .build(),
        );
    }
    panel = panel.child(actions);
    for (i, r) in m.reports.iter().enumerate() {
        panel = panel.child(
            text(format!(
                "{}    PC {:.2}%    Glaze {:.2}%    {} resident    {} private    {} hosts {:.2}%",
                ["First", "Next"][i],
                r.pc,
                r.cpu,
                size(r.resident),
                size(r.private),
                r.hosts,
                r.service
            ))
            .font(TextRole::Callout)
            .wrap(2),
        );
    }
    if let [a, b] = m.reports.as_slice() {
        let sign = if b.private >= a.private { "+" } else { "−" };
        panel = panel.child(
            text(format!(
                "Change    Glaze {:+.2} pp    Private {sign}{}    Services {:+.2} pp",
                b.cpu - a.cpu,
                size(b.private.abs_diff(a.private)),
                b.service - a.service
            ))
            .font(TextRole::Callout),
        );
    }
    panel.pad_y(8.)
}

#[test]
fn historical_leaders_survive_exit_and_time_gaps() {
    let mut h = History::default();
    let mut s = Sample::default();
    s.tasks.push(Task {
        id: Id(12, 1),
        usage: crate::sample::Usage {
            cpu: Some(23.),
            ..Default::default()
        },
        ..Default::default()
    });
    h.record(&s, 1);
    s.tasks[0].id.1 = 2;
    h.record(&s, 2);
    h.step(false);
    let p = &h.frames[h.index().unwrap()].top[0][0].as_ref().unwrap().0;
    assert_eq!(p.id, Id(12, 1));
    assert_eq!(p.ended.get(), Some(2));
    h.record(&s, 3601);
    assert_eq!(h.frames.len(), 2);
    assert!(h.cursor.is_none());
    assert!(h.lines.values().all(|l| l.len() == 2));
    println!(
        "Moment {} leader {}",
        size_of::<Moment>(),
        size_of::<(Rc<Program>, f32)>()
    );
}
