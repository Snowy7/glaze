use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS},
        System::EventLog::*,
    },
    core::{HSTRING, Owned},
};

pub const LEVELS: [&str; 7] = [
    "problems",
    "all",
    "critical",
    "error",
    "warning",
    "information",
    "verbose",
];
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Filter {
    pub log: String,
    pub hours: u32,
    pub source: String,
    pub words: String,
    pub level: String,
    pub limit: usize,
}
impl Default for Filter {
    fn default() -> Self {
        Self {
            log: String::new(),
            hours: 24,
            source: String::new(),
            words: String::new(),
            level: "problems".into(),
            limit: 50,
        }
    }
}
#[derive(Clone, Serialize, Debug)]
pub struct Event {
    pub source: String,
    pub log: String,
    pub id: u16,
    pub level: u8,
    pub time: String,
    pub message: String,
    pub count: usize,
    #[serde(skip)]
    pub ticks: u64,
}
impl Event {
    pub fn summary(&self) -> &str {
        match (self.id, self.source.as_str()) {
            (41, "Microsoft-Windows-Kernel-Power" | "Kernel-Power") => {
                "The PC restarted unexpectedly. It may have lost power, stopped responding or crashed."
            }
            (1001, "Microsoft-Windows-WER-SystemErrorReporting" | "BugCheck" | "Save Dump") => {
                "Windows restarted after a crash. The stop code below can help explain why."
            }
            _ => &self.message,
        }
    }
    pub fn details(&self) -> String {
        format!(
            "{} · {} · {} · {} · {} × {}\n{}",
            self.time,
            self.log,
            self.source,
            self.id,
            self.severity(),
            self.count,
            self.message
        )
    }
    pub fn severity(&self) -> &'static str {
        [
            "Always",
            "Critical",
            "Error",
            "Warning",
            "Information",
            "Verbose",
        ]
        .get(self.level as usize)
        .copied()
        .unwrap_or("Other")
    }
    pub fn matches(&self, f: &Filter) -> bool {
        (f.log.is_empty() || self.log.eq_ignore_ascii_case(&f.log))
            && match f.level.as_str() {
                "problems" => (1..=3).contains(&self.level),
                "all" => true,
                n => self.severity().eq_ignore_ascii_case(n),
            }
            && self
                .source
                .to_lowercase()
                .contains(&f.source.to_lowercase())
            && {
                let text = format!(
                    "{} {} {} {}",
                    self.source,
                    self.id,
                    self.summary(),
                    self.message
                )
                .to_lowercase();
                f.words
                    .to_lowercase()
                    .split_whitespace()
                    .all(|w| text.contains(w))
            }
    }
}
#[derive(Default)]
pub struct Groups {
    pub rows: Vec<Event>,
    index: HashMap<(String, String, u16, u8, String), usize>,
}
impl Groups {
    pub fn add(&mut self, e: Event) {
        let key = (
            e.log.clone(),
            e.source.clone(),
            e.id,
            e.level,
            e.message.clone(),
        );
        if let Some(i) = self.index.get(&key) {
            self.rows[*i].count += e.count
        } else {
            self.index.insert(key, self.rows.len());
            self.rows.push(e)
        }
    }
}
pub fn channels() -> Result<Vec<String>> {
    let mut names = vec![];
    let mut buf = vec![0u16; 32768];
    let mut n = 0;
    // SAFETY: the channel handle owns enumeration and the buffer length is supplied by the slice.
    unsafe {
        let channels = Owned::new(EvtOpenChannelEnum(None, 0)?);
        loop {
            match EvtNextChannelPath(*channels, Some(&mut buf), &mut n) {
                Ok(()) => names.push(String::from_utf16_lossy(
                    &buf[..n.saturating_sub(1) as usize],
                )),
                Err(e) if e.code() == ERROR_NO_MORE_ITEMS.to_hresult() => break,
                Err(e) => return Err(e.into()),
            }
        }
    }
    names.sort_unstable();
    Ok(names)
}
fn render(ctx: Option<EVT_HANDLE>, event: EVT_HANDLE) -> Result<Vec<u64>> {
    let mut buf = vec![0u64; 256];
    let (mut size, mut count) = (0, 0);
    loop {
        // SAFETY: u64 provides alignment for EVT_VARIANT, length is passed in bytes.
        let r = unsafe {
            EvtRender(
                ctx,
                event,
                if ctx.is_some() {
                    EvtRenderEventValues.0
                } else {
                    EvtRenderEventXml.0
                },
                (buf.len() * 8) as _,
                Some(buf.as_mut_ptr().cast()),
                &mut size,
                &mut count,
            )
        };
        match r {
            Ok(()) => {
                if ctx.is_some() {
                    ensure!(count >= 15, "Incomplete event.")
                }
                return Ok(buf);
            }
            Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {
                buf.resize((size as usize).div_ceil(8), 0)
            }
            Err(e) => return Err(e.into()),
        }
    }
}
struct Reader {
    context: Owned<EVT_HANDLE>,
    publishers: HashMap<String, Option<Owned<EVT_HANDLE>>>,
}
impl Reader {
    fn event(&mut self, ev: EVT_HANDLE) -> Result<Event> {
        let buf = render(Some(*self.context), ev)?;
        // SAFETY: system render returns at least 15 aligned variants in documented order.
        // Strings point inside buf and are copied before it drops.
        unsafe {
            let v = std::slice::from_raw_parts(buf.as_ptr().cast::<EVT_VARIANT>(), 15);
            let source = v[0].Anonymous.StringVal.to_string()?;
            let log = v[14].Anonymous.StringVal.to_string()?;
            let id = v[2].Anonymous.UInt16Val;
            let level = v[4].Anonymous.ByteVal;
            let ticks = v[8].Anonymous.FileTimeVal;
            let at = glaze_app::when::local(
                UNIX_EPOCH
                    + Duration::from_nanos(
                        ticks.saturating_sub(116444736000000000).saturating_mul(100),
                    ),
            );
            let time = format!(
                "{} {:02}:{:02}:{:02}",
                glaze_app::when::date(&at),
                at.wHour,
                at.wMinute,
                at.wSecond
            );
            let publisher = self.publishers.entry(source.clone()).or_insert_with(|| {
                EvtOpenPublisherMetadata(None, &HSTRING::from(&source), None, 0, 0)
                    .ok()
                    .map(|h| Owned::new(h))
            });
            let mut text = vec![0u16; 2048];
            let mut n = 0;
            let format = |b: &mut [u16], n: &mut u32| {
                EvtFormatMessage(
                    publisher.as_deref().copied(),
                    Some(ev),
                    0,
                    None,
                    EvtFormatMessageEvent.0,
                    Some(b),
                    n,
                )
            };
            let mut r = format(&mut text, &mut n);
            if r.as_ref()
                .is_err_and(|e| e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult())
            {
                text.resize(n as _, 0);
                r = format(&mut text, &mut n);
            }
            let message = if r.is_ok() {
                String::from_utf16_lossy(&text[..n.saturating_sub(1) as usize])
                    .trim()
                    .to_string()
            } else {
                let xml = render(None, ev)?;
                let xml = windows::core::PCWSTR(xml.as_ptr().cast()).to_string()?;
                format!("Windows has no message for this event.\n{xml}")
            };
            Ok(Event {
                source,
                log,
                id,
                level,
                time,
                message,
                count: 1,
                ticks,
            })
        }
    }
}
struct Stream {
    query: Owned<EVT_HANDLE>,
    queue: VecDeque<Event>,
    done: bool,
}
impl Stream {
    fn fill(&mut self, reader: &mut Reader) -> Result<()> {
        if self.done || !self.queue.is_empty() {
            return Ok(());
        }
        let mut raw = [0isize; 12];
        let mut n = 0;
        // SAFETY: all returned handles become owned before any fallible render.
        unsafe {
            if let Err(e) = EvtNext(*self.query, &mut raw, 5000, 0, &mut n) {
                if e.code() != ERROR_NO_MORE_ITEMS.to_hresult() {
                    return Err(e.into());
                }
                self.done = true;
                return Ok(());
            }
            let batch = raw[..n as usize]
                .iter()
                .map(|&h| Owned::new(EVT_HANDLE(h)))
                .collect::<Vec<_>>();
            for ev in batch {
                self.queue.push_back(reader.event(*ev)?)
            }
        }
        Ok(())
    }
}
pub fn scan(
    f: &Filter,
    mut active: impl FnMut() -> bool,
    mut send: impl FnMut(Vec<Event>) -> bool,
) -> Result<()> {
    ensure!(
        !f.log.contains('\0') && (1..=8760).contains(&f.hours),
        "Choose a log and between 1 and 8760 hours."
    );
    let level = match f.level.as_str() {
        "problems" => " and (Level=1 or Level=2 or Level=3)".into(),
        "all" => String::new(),
        s => format!(
            " and Level={}",
            LEVELS
                .iter()
                .position(|&l| l == s)
                .ok_or_else(|| anyhow::anyhow!("Unknown level."))?
                - 1
        ),
    };
    let query = HSTRING::from(format!(
        "*[System[TimeCreated[timediff(@SystemTime) <= {}]{level}]]",
        u64::from(f.hours) * 3600000
    ));
    let mut streams = vec![];
    // SAFETY: channel names and query text are independent, live strings. Handles stay on this thread.
    let mut reader = unsafe {
        for name in if f.log.is_empty() {
            vec!["System", "Application"]
        } else {
            vec![f.log.as_str()]
        } {
            streams.push(Stream {
                query: Owned::new(EvtQuery(
                    None,
                    &HSTRING::from(name),
                    &query,
                    EvtQueryChannelPath.0 | EvtQueryReverseDirection.0,
                )?),
                queue: VecDeque::new(),
                done: false,
            })
        }
        Reader {
            context: Owned::new(EvtCreateRenderContext(None, EvtRenderContextSystem.0)?),
            publishers: HashMap::new(),
        }
    };
    let mut batch = vec![];
    let mut first = true;
    while active() {
        for s in &mut streams {
            s.fill(&mut reader)?
        }
        let Some(e) = streams
            .iter_mut()
            .max_by_key(|s| s.queue.front().map(|e| e.ticks))
            .and_then(|s| s.queue.pop_front())
        else {
            break;
        };
        if e.matches(f) {
            batch.push(e)
        }
        if !batch.is_empty()
            && (first || batch.len() >= 64 || streams.iter().any(|s| !s.done && s.queue.is_empty()))
        {
            first = false;
            if !send(std::mem::take(&mut batch)) {
                return Ok(());
            }
        }
    }
    if !batch.is_empty() {
        send(batch);
    }
    Ok(())
}
pub fn find(f: Filter) -> Result<Vec<Event>> {
    let mut groups = Groups::default();
    scan(
        &f,
        || true,
        |batch| {
            for e in batch {
                groups.add(e)
            }
            true
        },
    )?;
    groups.rows.truncate(f.limit.clamp(1, 500));
    Ok(groups.rows)
}
#[test]
fn group_only_identical_messages() {
    let mut g = Groups::default();
    let mut e = Event {
        log: "System".into(),
        source: "Kernel-Power".into(),
        id: 41,
        level: 1,
        time: "12:30".into(),
        count: 1,
        ticks: 1,
        message: "Unexpected".into(),
    };
    assert!(e.summary().contains("power"));
    g.add(e.clone());
    e.time = "10:00".into();
    g.add(e.clone());
    e.message = "Another reason".into();
    g.add(e);
    assert_eq!(
        (g.rows.len(), g.rows[0].count, g.rows[0].time.as_str()),
        (2, 2, "12:30")
    );
}
