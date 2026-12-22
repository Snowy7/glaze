use crate::{
    sample::{Id, Sample, Task, Usage},
    services::Service,
    startup::Startup,
};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Page {
    #[default]
    Processes,
    Performance,
    Details,
    Users,
    Services,
    Startup,
    Glaze,
}
impl Page {
    pub const ALL: [Self; 7] = [
        Self::Processes,
        Self::Performance,
        Self::Details,
        Self::Users,
        Self::Services,
        Self::Startup,
        Self::Glaze,
    ];
    pub fn title(self) -> &'static str {
        [
            "Processes",
            "Performance",
            "Details",
            "Users",
            "Services",
            "Startup apps",
            "Glaze",
        ][self as usize]
    }
    pub fn process(self) -> bool {
        matches!(self, Self::Processes | Self::Details | Self::Glaze)
    }
    pub fn searches(self) -> bool {
        !matches!(self, Self::Performance | Self::Glaze)
    }
}
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Column {
    #[default]
    Name,
    Count,
    Cpu,
    Memory,
    Io,
    Gpu,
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
            Io => "I/O",
            Gpu => "GPU",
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
                | Self::Io
                | Self::Gpu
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
    pub depth: usize,
    pub child: bool,
}
impl Row {
    pub fn index(&self) -> usize {
        self.members[0]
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
            depth: 0,
            child: false,
        }
    }
    fn process(i: usize, p: &Task) -> Self {
        let mut row = Self::new(format!("pid-{}-{}", p.id.0, p.id.1), p.info.name.clone(), i);
        row.usage = p.usage;
        row.app = p.window.is_some();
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
    pub filter: Filter,
    pub tree: bool,
    pub matches: Option<HashSet<Id>>,
    pub owner: Option<String>,
}
impl Table {
    pub fn selected(&self) -> Option<&Row> {
        let key = self.selected.as_ref()?;
        self.rows.iter().find(|r| &r.key == key)
    }
    pub fn sort(&mut self, column: Column) {
        self.desc = if self.column == column {
            !self.desc
        } else {
            column.numeric()
        };
        self.column = column;
    }
    pub fn arrange(
        &mut self,
        page: Page,
        s: &Sample,
        services: &[Service],
        startup: &[Startup],
        freeze: bool,
    ) {
        let q = self.query.trim().to_lowercase();
        let matches = |text: &str| q.is_empty() || text.to_lowercase().contains(&q);
        let mut rows = Vec::new();
        let mut group = HashMap::new();
        let mut paths = HashSet::new();
        if page == Page::Processes {
            for t in s
                .tasks
                .iter()
                .filter(|t| t.window.is_some() && !t.info.path.is_empty())
            {
                paths.insert((
                    t.info.path.to_lowercase(),
                    t.info.user.as_str(),
                    t.info.session,
                ));
            }
        }
        match page {
            Page::Performance => {}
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
                    let key = (a.path.to_lowercase(), a.user.as_str(), a.session);
                    let app = paths.contains(&key) || t.window.is_some();
                    let grouped = !self.tree && page == Page::Processes && paths.contains(&key);
                    let windows = t.info.session == 0 || t.info.windows;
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
                    if let Some(ids) = &self.matches {
                        if !ids.contains(&t.id) {
                            continue;
                        }
                    } else if !q.is_empty()
                        && q != t.id.0.to_string()
                        && !matches(&a.name)
                        && !matches(&a.path)
                        && !matches(&a.user)
                        && !matches(&a.command)
                        && !t.window.as_ref().is_some_and(|(_, title)| matches(title))
                    {
                        continue;
                    }
                    if grouped
                        && self.matches.is_none()
                        && (q.is_empty()
                            || matches(&a.path)
                            || matches(&a.name)
                            || matches(&a.user))
                    {
                        let index = *group.entry(key).or_insert_with(|| {
                            let mut r = Row::process(i, t);
                            r.members.clear();
                            r.usage = Usage::default();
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
                            row.members.push(i)
                        }
                        row.usage.add(t.usage);
                    } else {
                        rows.push(Row::process(i, t));
                    }
                }
            }
        }
        let rank: HashMap<_, _> = if freeze {
            self.rows
                .iter()
                .enumerate()
                .map(|(i, r)| (&r.key, i))
                .collect()
        } else {
            HashMap::new()
        };
        rows.sort_by(|a, b| {
            use Column::*;
            let (i, j) = (a.index(), b.index());
            if page == Page::Processes && s.tasks[i].hung != s.tasks[j].hung {
                return s.tasks[j].hung.cmp(&s.tasks[i].hung);
            }
            if freeze {
                let pos = |r: &Row| rank.get(&r.key).copied().unwrap_or(usize::MAX);
                let order = pos(a).cmp(&pos(b));
                if order != Ordering::Equal {
                    return order;
                }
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
                Io => a
                    .usage
                    .io
                    .partial_cmp(&b.usage.io)
                    .unwrap_or(Ordering::Equal),
                Gpu => a
                    .usage
                    .gpu
                    .partial_cmp(&b.usage.gpu)
                    .unwrap_or(Ordering::Equal),
                Count => a.members.len().cmp(&b.members.len()),
                Pid if page == Page::Services => services[i].pid.cmp(&services[j].pid),
                Status if page == Page::Services => services[i].state.cmp(services[j].state),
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
        } else if page == Page::Processes && !self.expanded.is_empty() {
            self.expanded
                .retain(|id| s.tasks.iter().any(|t| t.id == *id));
            self.rows.clear();
            for row in rows {
                let expand =
                    row.members.len() > 1 && self.expanded.contains(&s.tasks[row.index()].id);
                self.rows.push(row);
                if expand {
                    let indices = self.rows.last().unwrap().members.clone();
                    for i in indices {
                        let mut child = Row::process(i, &s.tasks[i]);
                        child.child = true;
                        child.key.insert_str(0, "child-");
                        self.rows.push(child);
                    }
                }
            }
        } else {
            self.rows = rows;
        }
        if self.selected().is_none() {
            self.selected = None
        }
    }
}

#[test]
fn grouping_sort_freeze_and_reused_pid() {
    use crate::sample::Info;
    let mut s = Sample::default();
    for i in 1..=4 {
        let path = if i == 2 { 1 } else { i }.to_string();
        s.tasks.push(Task {
            id: Id(i, 1),
            window: (i == 1 || i == 3).then(|| (1, "Window".into())),
            info: Info {
                path,
                name: i.to_string(),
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
    let mut t = Table::default();
    t.sort(Column::Memory);
    t.expanded.insert(Id(1, 1));
    t.arrange(Page::Processes, &s, &[], &[], false);
    assert_eq!(t.rows[0].members, [0, 1]);
    assert!(t.rows[1].child && t.rows[2].child);
    assert!(!t.rows.last().unwrap().app);
    t.selected = Some(t.rows[0].key.clone());
    s.tasks[2].usage.memory = 2000;
    t.arrange(Page::Processes, &s, &[], &[], true);
    assert_eq!(t.rows[0].usage.memory, 300);
    s.tasks[0].id.1 = 2;
    t.arrange(Page::Processes, &s, &[], &[], false);
    assert!(t.selected.is_none());
    assert_eq!(t.rows[0].usage.memory, 2000);
    t.query = "2".into();
    t.arrange(Page::Processes, &s, &[], &[], false);
    assert_eq!(t.rows.len(), 1);
}

#[test]
fn hung_apps_lead_and_tree_rejects_reused_parent() {
    let mut s = crate::fixture::sample(1);
    let mut table = Table::default();
    table.arrange(Page::Processes, &s, &[], &[], false);
    assert!(s.tasks[table.rows[0].index()].hung);
    table.tree = true;
    table.arrange(Page::Processes, &s, &[], &[], false);
    assert_eq!(table.rows.iter().find(|r| r.index() == 1).unwrap().depth, 1);
    s.tasks[0].id.1 += 1000;
    table.arrange(Page::Processes, &s, &[], &[], false);
    assert_eq!(table.rows.iter().find(|r| r.index() == 1).unwrap().depth, 0);
}
