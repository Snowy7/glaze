use crate::{
    sample::{Id, Sample, Task, Usage},
    services::Service,
    startup::Startup,
};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Page {
    #[default]
    Processes,
    Performance,
    AppHistory,
    Startup,
    Users,
    Details,
    Services,
    Glaze,
    Slow,
}
impl Page {
    pub const ALL: [Self; 9] = [
        Self::Processes,
        Self::Performance,
        Self::AppHistory,
        Self::Startup,
        Self::Users,
        Self::Details,
        Self::Services,
        Self::Glaze,
        Self::Slow,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::Processes => "Processes",
            Self::Performance => "Performance",
            Self::AppHistory => "App history",
            Self::Startup => "Startup apps",
            Self::Users => "Users",
            Self::Details => "Details",
            Self::Services => "Services",
            Self::Glaze => "Glaze",
            Self::Slow => "What's slow",
        }
    }
    pub fn slug(self) -> &'static str {
        match self {
            Self::Processes => "processes",
            Self::Performance => "performance",
            Self::AppHistory => "app-history",
            Self::Startup => "startup",
            Self::Users => "users",
            Self::Details => "details",
            Self::Services => "services",
            Self::Glaze => "glaze",
            Self::Slow => "slow",
        }
    }
    pub fn from_arg(s: &str) -> Option<Self> {
        let lower = s.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|p| p.slug() == lower || p.title().to_ascii_lowercase() == lower)
    }
    pub fn process(self) -> bool {
        matches!(self, Self::Processes | Self::Details | Self::Glaze)
    }
    pub fn searches(self) -> bool {
        !matches!(self, Self::Performance | Self::Glaze | Self::Slow)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Ord, PartialOrd)]
pub enum GroupKind {
    Apps = 0,
    Background = 1,
    Windows = 2,
}
impl GroupKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Apps => "Apps",
            Self::Background => "Background processes",
            Self::Windows => "Windows processes",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Apps => "group-apps",
            Self::Background => "group-background",
            Self::Windows => "group-windows",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Column {
    #[default]
    Name,
    Count,
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
    CpuTime,
    IoTotal,
    PeakMemory,
    Pid,
    Status,
    User,
    Threads,
    Handles,
    Mode,
    Publisher,
    Scope,
    End,
    Enabled,
}
impl Column {
    pub fn label(self) -> &'static str {
        use Column::*;
        match self {
            Name => "Name",
            Count => "Processes",
            Cpu => "CPU",
            Memory => "Memory",
            Disk => "Disk",
            Network => "Network",
            Gpu => "GPU",
            CpuTime => "CPU time",
            IoTotal => "Disk / I/O",
            PeakMemory => "Peak memory",
            Pid => "PID",
            Status => "Status",
            User => "User",
            Threads => "Threads",
            Handles => "Handles",
            Mode => "Startup",
            Publisher => "Publisher",
            Scope => "Scope",
            End => "",
            Enabled => "On",
        }
    }
    pub fn numeric(self) -> bool {
        matches!(
            self,
            Self::Count
                | Self::Cpu
                | Self::Memory
                | Self::Disk
                | Self::Network
                | Self::Gpu
                | Self::CpuTime
                | Self::IoTotal
                | Self::PeakMemory
                | Self::Pid
                | Self::Threads
                | Self::Handles
        )
    }
}

#[derive(Clone)]
pub struct Row {
    pub key: String,
    pub title: String,
    pub usage: Usage,
    pub members: Vec<usize>,
    pub app: bool,
    pub group: Option<GroupKind>,
    pub header: bool,
    pub count: usize,
    pub depth: usize,
    pub child: bool,
    pub cpu_ticks: u64,
    pub io_bytes: u64,
    pub peak_memory: u64,
    pub running: bool,
    pub detail: String,
}
impl Row {
    pub fn selectable(&self) -> bool {
        !self.header
    }
    pub fn index(&self) -> usize {
        self.members.first().copied().unwrap_or(0)
    }
    pub fn task(&self, s: &Sample) -> Task {
        s.tasks[self.index()].clone()
    }
    fn new(key: String, title: String, i: usize) -> Self {
        Self {
            key,
            title,
            members: vec![i],
            usage: Usage::default(),
            app: false,
            group: None,
            header: false,
            count: 0,
            depth: 0,
            child: false,
            cpu_ticks: 0,
            io_bytes: 0,
            peak_memory: 0,
            running: true,
            detail: String::new(),
        }
    }
    fn group_header(kind: GroupKind, count: usize) -> Self {
        Self {
            key: kind.key().into(),
            title: kind.label().into(),
            members: vec![],
            usage: Usage::default(),
            app: false,
            group: Some(kind),
            header: true,
            count,
            depth: 0,
            child: false,
            cpu_ticks: 0,
            io_bytes: 0,
            peak_memory: 0,
            running: true,
            detail: String::new(),
        }
    }
    fn process(i: usize, p: &Task) -> Self {
        let mut row = Self::new(format!("pid-{}-{}", p.id.0, p.id.1), p.info.name.clone(), i);
        row.usage = p.usage;
        row.app = p.window.is_some();
        row.cpu_ticks = p.ticks;
        row.io_bytes = p.read.saturating_add(p.written);
        row.peak_memory = p.usage.memory;
        row
    }
}

pub fn status(t: &Task) -> &'static str {
    if t.suspended {
        "Frozen"
    } else if t.hung {
        "Not responding"
    } else {
        "Running"
    }
}
pub fn scope(t: &Startup) -> &'static str {
    if t.common {
        "All users"
    } else {
        "Current user"
    }
}

/// Formats 100ns CPU ticks as `H:MM:SS`.
pub fn cpu_time(ticks_100ns: u64) -> String {
    let secs = ticks_100ns / 10_000_000;
    let h = secs / 3600;
    let m = (secs / 60) % 60;
    let s = secs % 60;
    format!("{h}:{m:02}:{s:02}")
}

/// Collects `root` plus all live descendant processes, ignoring reused PIDs and cycles.
pub fn descendants(s: &Sample, root: Id) -> Vec<Task> {
    let Some(root_task) = s.tasks.iter().find(|t| t.id == root) else {
        return vec![];
    };
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    let by_pid: HashMap<u32, u64> = s.tasks.iter().map(|t| (t.id.0, t.id.1)).collect();
    for (i, t) in s.tasks.iter().enumerate() {
        if t.parent != 0
            && t.parent != t.id.0
            && by_pid.get(&t.parent).is_some_and(|&born| born <= t.id.1)
        {
            children.entry(t.parent).or_default().push(i);
        }
    }
    let mut seen = HashSet::from([root]);
    let mut stack = vec![root_task.id.0];
    let mut out = vec![root_task.clone()];
    while let Some(pid) = stack.pop() {
        if let Some(kids) = children.get(&pid) {
            for &idx in kids {
                let child = &s.tasks[idx];
                if seen.insert(child.id) {
                    out.push(child.clone());
                    stack.push(child.id.0);
                }
            }
        }
    }
    out
}

/// Tracks cumulative CPU time, disk I/O, and peak memory per app across running and closed instances.
#[derive(Default)]
pub struct AppHistory {
    apps: HashMap<String, AppEntry>,
    live: HashMap<Id, LiveTask>,
    baseline_ticks: HashMap<Id, u64>,
    baseline_io: HashMap<Id, u64>,
}

#[derive(Clone)]
pub struct AppEntry {
    pub key: String,
    pub name: String,
    pub path: String,
    pub closed_ticks: u64,
    pub closed_io: u64,
    pub live_ticks: u64,
    pub live_io: u64,
    pub live_memory: u64,
    pub peak_memory: u64,
    pub running_count: usize,
}
impl AppEntry {
    pub fn total_ticks(&self) -> u64 {
        self.closed_ticks.saturating_add(self.live_ticks)
    }
    pub fn total_io(&self) -> u64 {
        self.closed_io.saturating_add(self.live_io)
    }
}

struct LiveTask {
    app_key: String,
    ticks: u64,
    io: u64,
}

impl AppHistory {
    pub fn update(&mut self, s: &Sample) {
        let current_ids: HashSet<Id> = s.tasks.iter().map(|t| t.id).collect();
        let exited: Vec<(Id, LiveTask)> = self
            .live
            .extract_if(|id, _| !current_ids.contains(id))
            .collect();
        for (id, prev) in exited {
            self.baseline_ticks.remove(&id);
            self.baseline_io.remove(&id);
            if let Some(entry) = self.apps.get_mut(&prev.app_key) {
                entry.closed_ticks = entry.closed_ticks.saturating_add(prev.ticks);
                entry.closed_io = entry.closed_io.saturating_add(prev.io);
            }
        }
        for entry in self.apps.values_mut() {
            entry.live_ticks = 0;
            entry.live_io = 0;
            entry.live_memory = 0;
            entry.running_count = 0;
        }
        for t in &s.tasks {
            if t.info.windows || t.info.session == 0 {
                continue;
            }
            let app_key = if !t.info.path.is_empty() {
                t.info.path_lc().into_owned()
            } else {
                t.info.name_lc().into_owned()
            };
            if app_key.is_empty() {
                continue;
            }
            let ticks = t
                .ticks
                .saturating_sub(self.baseline_ticks.get(&t.id).copied().unwrap_or(0));
            let io = t
                .read
                .saturating_add(t.written)
                .saturating_sub(self.baseline_io.get(&t.id).copied().unwrap_or(0));
            let entry = self.apps.entry(app_key.clone()).or_insert_with(|| AppEntry {
                key: app_key.clone(),
                name: t.info.name.trim_end_matches(".exe").to_string(),
                path: t.info.path.clone(),
                closed_ticks: 0,
                closed_io: 0,
                live_ticks: 0,
                live_io: 0,
                live_memory: 0,
                peak_memory: 0,
                running_count: 0,
            });
            entry.live_ticks = entry.live_ticks.saturating_add(ticks);
            entry.live_io = entry.live_io.saturating_add(io);
            entry.live_memory = entry.live_memory.saturating_add(t.usage.memory);
            entry.running_count += 1;
            self.live.insert(
                t.id,
                LiveTask {
                    app_key,
                    ticks,
                    io,
                },
            );
        }
        for entry in self.apps.values_mut() {
            entry.peak_memory = entry.peak_memory.max(entry.live_memory);
        }
    }

    pub fn clear(&mut self, s: &Sample) {
        self.apps.clear();
        self.live.clear();
        self.baseline_ticks.clear();
        self.baseline_io.clear();
        for t in &s.tasks {
            self.baseline_ticks.insert(t.id, t.ticks);
            self.baseline_io
                .insert(t.id, t.read.saturating_add(t.written));
        }
        self.update(s);
    }

    pub fn entries(&self) -> impl Iterator<Item = &AppEntry> {
        self.apps.values()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Apps,
    Background,
    Windows,
    Gpu,
    Hung,
}
#[derive(Default)]
pub struct Table {
    pub rows: Vec<Row>,
    pub column: Column,
    pub desc: bool,
    pub selected: Option<String>,
    pub query: String,
    pub expanded: HashSet<Id>,
    pub collapsed_groups: HashSet<GroupKind>,
    pub filter: Filter,
    pub tree: bool,
    pub matches: Option<HashSet<Id>>,
    pub owner: Option<String>,
    /// What programs call themselves, by their path, as far as it has been read.
    pub names: HashMap<String, Arc<str>>,
}
impl Table {
    pub fn selected(&self) -> Option<&Row> {
        let key = self.selected.as_ref()?;
        self.rows.iter().find(|r| r.selectable() && &r.key == key)
    }
    pub fn sort(&mut self, column: Column) {
        self.desc = if self.column == column {
            !self.desc
        } else {
            column.numeric()
        };
        self.column = column;
    }

    /// Jumps selection to the matching selectable row by name prefix (or substring fallback).
    pub fn jump_to(&mut self, prefix: &str, cycle: bool) -> Option<String> {
        let needle = prefix.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return None;
        }
        let selectable: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.selectable().then_some(i))
            .collect();
        if selectable.is_empty() {
            return None;
        }
        let cur_pos = self.selected.as_ref().and_then(|sel| {
            selectable
                .iter()
                .position(|&idx| &self.rows[idx].key == sel)
        });
        let start = if cycle {
            cur_pos.map_or(0, |p| (p + 1) % selectable.len())
        } else {
            0
        };
        let ordered = (0..selectable.len()).map(|off| selectable[(start + off) % selectable.len()]);
        let matched = ordered
            .clone()
            .find(|&idx| self.rows[idx].title.to_ascii_lowercase().starts_with(&needle))
            .or_else(|| {
                ordered.into_iter().find(|&idx| {
                    self.rows[idx].title.to_ascii_lowercase().contains(&needle)
                })
            })?;
        let key = self.rows[matched].key.clone();
        self.selected = Some(key.clone());
        Some(key)
    }

    pub fn arrange(
        &mut self,
        page: Page,
        s: &Sample,
        services: &[Service],
        startup: &[Startup],
        history: &AppHistory,
        freeze: bool,
    ) {
        let q = self.query.trim().to_lowercase();
        let matches = |text: &str| q.is_empty() || text.to_lowercase().contains(&q);
        let matches_lc = |lower: &str| q.is_empty() || lower.contains(&q);
        let own_name = |path: &str| self.names.get(path).map(|name| name.to_string());
        let mut rows = Vec::new();
        let mut group_map = HashMap::new();
        let mut paths = HashSet::new();
        if page == Page::Processes {
            for t in s
                .tasks
                .iter()
                .filter(|t| t.window.is_some() && !t.info.path.is_empty())
            {
                paths.insert((
                    t.info.path_lc().into_owned(),
                    t.info.user.as_str(),
                    t.info.session,
                ));
            }
        }
        match page {
            Page::Performance | Page::Slow => {}
            Page::AppHistory => {
                for entry in history.entries() {
                    let title = own_name(&entry.path).unwrap_or_else(|| entry.name.clone());
                    if matches(&title) || matches(&entry.name) || matches(&entry.path) {
                        let mut r = Row::new(format!("history-{}", entry.key), title, 0);
                        r.members.clear();
                        r.cpu_ticks = entry.total_ticks();
                        r.io_bytes = entry.total_io();
                        r.peak_memory = entry.peak_memory;
                        r.count = entry.running_count;
                        r.running = entry.running_count > 0;
                        r.detail = entry.path.clone();
                        rows.push(r);
                    }
                }
            }
            Page::Services => {
                for (i, e) in services.iter().enumerate() {
                    if matches(&e.name)
                        || matches(&e.title)
                        || matches(&e.user)
                        || matches(e.state)
                        || matches(e.mode)
                        || matches(&e.dependencies)
                        || q == e.pid.to_string()
                    {
                        rows.push(Row::new(format!("service-{}", e.name), e.title.clone(), i));
                    }
                }
            }
            Page::Startup => {
                for (i, e) in startup.iter().enumerate() {
                    if matches(&e.name)
                        || matches(&e.publisher)
                        || matches(&e.location)
                        || matches(scope(e))
                        || matches(e.source)
                    {
                        rows.push(Row::new(
                            format!(
                                "startup-{}-{}-{}-{}",
                                e.common, e.source, e.name, e.location
                            ),
                            e.name.clone(),
                            i,
                        ));
                    }
                }
            }
            Page::Users => {
                let mut users = HashMap::new();
                for (i, t) in s
                    .tasks
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| matches(&t.info.user))
                {
                    let r = *users.entry(&t.info.user).or_insert_with(|| {
                        let mut row =
                            Row::new(format!("user-{}", t.info.user), t.info.user.clone(), i);
                        row.members.clear();
                        rows.push(row);
                        rows.len() - 1
                    });
                    rows[r].members.push(i);
                    rows[r].usage.add(t.usage);
                }
            }
            _ => {
                for (i, t) in s.tasks.iter().enumerate() {
                    let a = &t.info;
                    if page == Page::Glaze && !a.glaze
                        || self.owner.as_ref().is_some_and(|u| u != &a.user)
                    {
                        continue;
                    }
                    let path_lc = a.path_lc();
                    let name_lc = a.name_lc();
                    let key = (path_lc.into_owned(), a.user.as_str(), a.session);
                    let app = paths.contains(&key) || t.window.is_some();
                    let grouped = !self.tree && page == Page::Processes && paths.contains(&key);
                    let windows = a.session == 0 || a.windows;
                    if !match self.filter {
                        Filter::All => true,
                        Filter::Apps => app,
                        Filter::Background => !app && !windows,
                        Filter::Windows => windows,
                        Filter::Gpu => t.usage.gpu.is_some_and(|v| v > 0.),
                        Filter::Hung => t.hung,
                    } {
                        continue;
                    }
                    // Windows' own parts share names like "Host Process", so they keep their files'.
                    let own = own_name(&a.path).filter(|_| page == Page::Processes && !windows);
                    let named = own.as_deref().is_some_and(&matches);
                    if let Some(ids) = &self.matches {
                        if !ids.contains(&t.id) {
                            continue;
                        }
                    } else if !q.is_empty()
                        && !named
                        && q != t.id.0.to_string()
                        && !matches_lc(&name_lc)
                        && !matches_lc(&key.0)
                        && !matches(&a.user)
                        && !matches(&a.command)
                        && !t.window.as_ref().is_some_and(|(_, title)| matches(title))
                    {
                        continue;
                    }
                    let group_kind = if app {
                        GroupKind::Apps
                    } else if windows {
                        GroupKind::Windows
                    } else {
                        GroupKind::Background
                    };
                    let row = || {
                        let mut row = Row::process(i, t);
                        if let Some(own) = own {
                            row.title = own;
                        } else if app && page == Page::Processes {
                            row.title = a.name.trim_end_matches(".exe").into();
                        }
                        row
                    };
                    if grouped
                        && self.matches.is_none()
                        && (q.is_empty()
                            || named
                            || matches_lc(&key.0)
                            || matches_lc(&name_lc)
                            || matches(&a.user))
                    {
                        let index = *group_map.entry(key).or_insert_with(|| {
                            let mut r = row();
                            r.members.clear();
                            r.usage = Usage::default();
                            r.group = Some(GroupKind::Apps);
                            rows.push(r);
                            rows.len() - 1
                        });
                        let row = &mut rows[index];
                        if t.window.is_some()
                            && (row.members.is_empty()
                                || !row.app
                                || t.hung && !s.tasks[row.index()].hung)
                        {
                            row.key = Row::process(i, t).key;
                            row.app = true;
                            row.members.insert(0, i);
                        } else {
                            row.members.push(i);
                        }
                        row.usage.add(t.usage);
                    } else {
                        let mut r = row();
                        r.group = Some(group_kind);
                        rows.push(r);
                    }
                }
            }
        }
        let rank: HashMap<_, _> = if freeze {
            self.rows
                .iter()
                .filter(|r| r.selectable())
                .enumerate()
                .map(|(i, r)| (&r.key, i))
                .collect()
        } else {
            HashMap::new()
        };
        let use_groups = page == Page::Processes && !self.tree && self.filter == Filter::All;
        rows.sort_by(|a, b| {
            use Column::*;
            let (i, j) = (a.index(), b.index());
            if use_groups && a.group != b.group {
                return a.group.cmp(&b.group);
            }
            if freeze {
                let pos = |r: &Row| rank.get(&r.key).copied().unwrap_or(usize::MAX);
                let order = pos(a).cmp(&pos(b));
                if order != Ordering::Equal {
                    return order;
                }
            }
            if page == Page::Processes && s.tasks[i].hung != s.tasks[j].hung {
                return s.tasks[j].hung.cmp(&s.tasks[i].hung);
            }
            if page == Page::Processes && a.app != b.app {
                return b.app.cmp(&a.app);
            }
            let cmp = match self.column {
                Name => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                Cpu => a
                    .usage
                    .cpu
                    .partial_cmp(&b.usage.cpu)
                    .unwrap_or(Ordering::Equal),
                Memory => a.usage.memory.cmp(&b.usage.memory),
                Disk => a
                    .usage
                    .io
                    .partial_cmp(&b.usage.io)
                    .unwrap_or(Ordering::Equal),
                Network => a
                    .usage
                    .network
                    .partial_cmp(&b.usage.network)
                    .unwrap_or(Ordering::Equal),
                Gpu => a
                    .usage
                    .gpu
                    .partial_cmp(&b.usage.gpu)
                    .unwrap_or(Ordering::Equal),
                CpuTime => a.cpu_ticks.cmp(&b.cpu_ticks),
                IoTotal => a.io_bytes.cmp(&b.io_bytes),
                PeakMemory => a.peak_memory.cmp(&b.peak_memory),
                Count => a.members.len().cmp(&b.members.len()),
                Pid if page == Page::Services => services[i].pid.cmp(&services[j].pid),
                Status if page == Page::Services => services[i].state.cmp(services[j].state),
                Status if page == Page::AppHistory => a.running.cmp(&b.running),
                User if page == Page::Services => services[i].user.cmp(&services[j].user),
                Mode => services[i].mode.cmp(services[j].mode),
                Scope => startup[i].common.cmp(&startup[j].common),
                Publisher => startup[i].publisher.cmp(&startup[j].publisher),
                End => Ordering::Equal,
                Enabled => startup[i].enabled.cmp(&startup[j].enabled),
                Pid => s.tasks[i].id.0.cmp(&s.tasks[j].id.0),
                User => s.tasks[i].info.user.cmp(&s.tasks[j].info.user),
                Status => s.tasks[i].suspended.cmp(&s.tasks[j].suspended),
                Threads => s.tasks[i].threads.cmp(&s.tasks[j].threads),
                Handles => s.tasks[i].handles.cmp(&s.tasks[j].handles),
            };
            (if self.desc { cmp.reverse() } else { cmp })
                .then_with(|| a.title.cmp(&b.title))
                .then_with(|| a.key.cmp(&b.key))
        });
        if self.tree && page == Page::Processes {
            // Ignore stale parents after PID reuse. Iterative traversal also bounds malformed cycles.
            let by_pid: HashMap<_, _> = rows
                .iter()
                .map(|r| {
                    let id = s.tasks[r.index()].id;
                    (id.0, id.1)
                })
                .collect();
            let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
            for (i, r) in rows.iter().enumerate() {
                let p = &s.tasks[r.index()];
                let parent = if by_pid.get(&p.parent).is_some_and(|born| *born < p.id.1) {
                    p.parent
                } else {
                    0
                };
                children.entry(parent).or_default().push(i);
            }
            let mut stack = vec![(0, 0usize)];
            self.rows.clear();
            while let Some((pid, depth)) = stack.pop() {
                if pid != 0 {
                    let mut r = rows[pid - 1].clone();
                    r.depth = depth - 1;
                    self.rows.push(r);
                }
                let parent = if pid == 0 {
                    0
                } else {
                    s.tasks[rows[pid - 1].index()].id.0
                };
                if let Some(group) = children.remove(&parent) {
                    stack.extend(group.into_iter().rev().map(|i| (i + 1, depth + 1)));
                }
            }
        } else if page == Page::Processes {
            self.expanded
                .retain(|id| s.tasks.iter().any(|t| t.id == *id));
            let mut counts = [0usize; 3];
            if use_groups {
                for r in &rows {
                    if let Some(g) = r.group {
                        counts[g as usize] += 1;
                    }
                }
            }
            self.rows.clear();
            let mut current_group = None;
            for row in rows {
                if use_groups
                    && let Some(g) = row.group
                    && current_group != Some(g)
                {
                    current_group = Some(g);
                    self.rows.push(Row::group_header(g, counts[g as usize]));
                }
                if use_groups
                    && let Some(g) = row.group
                    && self.collapsed_groups.contains(&g)
                {
                    continue;
                }
                let expand =
                    row.members.len() > 1 && self.expanded.contains(&s.tasks[row.index()].id);
                self.rows.push(row);
                if expand {
                    let indices = self.rows.last().unwrap().members.clone();
                    for i in indices {
                        let mut child = Row::process(i, &s.tasks[i]);
                        child.child = true;
                        child.group = current_group;
                        child.key.insert_str(0, "child-");
                        self.rows.push(child);
                    }
                }
            }
        } else {
            self.rows = rows;
        }
        if self.selected().is_none() {
            self.selected = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Info;

    #[test]
    fn grouping_sort_freeze_and_reused_pid() {
        let mut s = Sample::default();
        for i in 1..=4 {
            let path = if i == 2 { 1 } else { i }.to_string();
            s.tasks.push(Task {
                id: Id(i, 1),
                window: (i == 1 || i == 3).then(|| (1, "Window".into())),
                info: Info {
                    path: path.clone(),
                    path_lower: path,
                    name: i.to_string(),
                    name_lower: i.to_string(),
                    session: 1,
                    ..Default::default()
                }
                .into(),
                usage: Usage {
                    memory: i as u64 * 100,
                    ..Default::default()
                },
                ..Default::default()
            });
        }
        let h = AppHistory::default();
        let mut t = Table::default();
        t.sort(Column::Memory);
        t.expanded.insert(Id(1, 1));
        t.arrange(Page::Processes, &s, &[], &[], &h, false);
        // Row 0 is "Apps" header, Row 1 is grouped app [0, 1], Rows 2 & 3 are its expanded children.
        assert!(t.rows[0].header && t.rows[0].group == Some(GroupKind::Apps));
        assert_eq!(t.rows[1].members, [0, 1]);
        assert!(t.rows[2].child && t.rows[3].child);
        assert!(!t.rows.last().unwrap().app);
        t.selected = Some(t.rows[1].key.clone());
        s.tasks[2].usage.memory = 2000;
        // Frozen sort keeps row 1 in place under the pointer even though row 4 grew larger.
        t.arrange(Page::Processes, &s, &[], &[], &h, true);
        assert_eq!(t.rows[1].usage.memory, 300);
        // Reused PID clears selection; unfrozen re-sort moves the 2000-byte app first.
        s.tasks[0].id.1 = 2;
        t.arrange(Page::Processes, &s, &[], &[], &h, false);
        assert!(t.selected.is_none());
        assert_eq!(t.rows[1].usage.memory, 2000);
        t.query = "2".into();
        t.arrange(Page::Processes, &s, &[], &[], &h, false);
        assert_eq!(t.rows.iter().filter(|r| r.selectable()).count(), 1);
        // A program is shown and found by its own name.
        t.names.insert("4".into(), "Drawing Board".into());
        t.query = "drawing".into();
        t.arrange(Page::Processes, &s, &[], &[], &h, false);
        assert_eq!(t.rows.iter().filter(|r| r.selectable()).map(|r| &*r.title).collect::<Vec<_>>(), ["Drawing Board"]);
    }

    #[test]
    fn hung_apps_lead_and_tree_rejects_reused_parent() {
        let mut s = crate::fixture::sample(1);
        let h = AppHistory::default();
        let mut table = Table::default();
        table.arrange(Page::Processes, &s, &[], &[], &h, false);
        let first_task = table.rows.iter().find(|r| r.selectable()).unwrap();
        assert!(s.tasks[first_task.index()].hung);
        table.tree = true;
        table.arrange(Page::Processes, &s, &[], &[], &h, false);
        assert_eq!(table.rows.iter().find(|r| r.index() == 1).unwrap().depth, 1);
        s.tasks[0].id.1 += 1000;
        table.arrange(Page::Processes, &s, &[], &[], &h, false);
        assert_eq!(table.rows.iter().find(|r| r.index() == 1).unwrap().depth, 0);
    }

    #[test]
    fn descendants_walk_tree_and_reject_reused_parent() {
        let mut s = Sample::default();
        s.tasks.push(Task { id: Id(10, 100), ..Default::default() });
        s.tasks.push(Task { id: Id(20, 150), parent: 10, ..Default::default() });
        s.tasks.push(Task { id: Id(30, 200), parent: 20, ..Default::default() });
        // Stale child born BEFORE pid 10 started -> must not be included.
        s.tasks.push(Task { id: Id(40, 50), parent: 10, ..Default::default() });
        let tree = descendants(&s, Id(10, 100));
        let pids: Vec<u32> = tree.iter().map(|t| t.id.0).collect();
        assert_eq!(pids, vec![10, 20, 30]);
    }

    #[test]
    fn typeahead_jumps_and_cycles_without_filtering() {
        let s = crate::fixture::sample(10);
        let h = AppHistory::default();
        let mut t = Table::default();
        t.sort(Column::Name);
        t.arrange(Page::Processes, &s, &[], &[], &h, false);
        let total = t.rows.len();
        let k1 = t.jump_to("c", false).unwrap();
        assert_eq!(t.rows.len(), total);
        assert!(t.selected().unwrap().title.to_ascii_lowercase().starts_with('c'));
        let k2 = t.jump_to("or", false).unwrap();
        assert_ne!(k1, k2);
        assert!(t.selected().unwrap().title.to_ascii_lowercase().starts_with("or"));
    }

    #[test]
    fn app_history_preserves_totals_after_exit() {
        let mut h = AppHistory::default();
        let mut s = Sample::default();
        s.tasks.push(Task {
            id: Id(50, 1),
            ticks: 30_000_000,
            read: 1024,
            written: 2048,
            info: Info {
                name: "Canvas.exe".into(),
                name_lower: "canvas.exe".into(),
                path: r"C:\Apps\Canvas.exe".into(),
                path_lower: r"c:\apps\canvas.exe".into(),
                session: 1,
                ..Default::default()
            }
            .into(),
            usage: Usage { memory: 500 << 20, ..Default::default() },
            ..Default::default()
        });
        h.update(&s);
        assert_eq!(h.entries().next().unwrap().total_ticks(), 30_000_000);
        s.tasks.clear();
        h.update(&s);
        let entry = h.entries().next().unwrap();
        assert_eq!(entry.total_ticks(), 30_000_000);
        assert_eq!(entry.total_io(), 3072);
        assert_eq!(entry.running_count, 0);
        assert_eq!(entry.peak_memory, 500 << 20);
    }
}
