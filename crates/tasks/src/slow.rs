//! Honest, zero-administrator responsiveness and bottleneck analysis:
//! hung windows, physical disk queues/response times, CPU & memory pressure, firmware POST time,
//! and recent Windows boot milestones from readable event logs.
use crate::{
    hardware,
    sample::{Id, Kind, Sample},
};
use std::ffi::c_void;
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::*,
    },
    core::{HSTRING, PCWSTR, s, w},
};

#[derive(Clone, Debug, Default)]
pub struct BootTiming {
    pub when: String,
    pub seconds: f64,
}

#[derive(Clone, Debug, Default)]
pub struct AppDelay {
    pub name: String,
    pub seconds: f64,
}

#[derive(Clone, Debug, Default)]
pub struct BootReport {
    pub bios_ms: Option<u64>,
    pub full_diagnostics: bool,
    pub boots: Vec<BootTiming>,
    pub app_delays: Vec<AppDelay>,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct HungWindow {
    pub id: Id,
    pub name: String,
    pub title: String,
    pub can_end: bool,
}

#[derive(Clone, Debug)]
pub struct DiskHealth {
    pub name: String,
    pub model: String,
    pub active: Option<f64>,
    pub queue: Option<f64>,
    pub response_ms: Option<f64>,
    pub busy: bool,
}

#[derive(Clone, Debug)]
pub struct Pressure {
    pub title: String,
    pub detail: String,
    pub culprit: Option<(Id, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct SlowSummary {
    pub hung: Vec<HungWindow>,
    pub disks: Vec<DiskHealth>,
    pub pressure: Vec<Pressure>,
}

impl SlowSummary {
    pub fn issue_count(&self) -> usize {
        self.hung.len()
            + self.disks.iter().filter(|d| d.busy).count()
            + self.pressure.len()
    }
}

pub fn analyze(s: &Sample) -> SlowSummary {
    let mut out = SlowSummary::default();
    for t in &s.tasks {
        if t.hung {
            out.hung.push(HungWindow {
                id: t.id,
                name: t.info.name.clone(),
                title: t
                    .window
                    .as_ref()
                    .map_or_else(|| t.info.name.clone(), |(_, title)| title.clone()),
                can_end: !t.info.protected,
            });
        }
    }
    for d in s.devices.iter().filter(|d| d.kind == Kind::Disk) {
        let busy = d.queue.is_some_and(|q| q >= 2.0)
            || d.active.is_some_and(|a| a >= 80.0)
            || d.response_ms.is_some_and(|ms| ms >= 25.0);
        out.disks.push(DiskHealth {
            name: d.name.clone(),
            model: d.model.clone(),
            active: d.active,
            queue: d.queue,
            response_ms: d.response_ms,
            busy,
        });
    }
    if let Some(cpu) = s.cpu
        && cpu >= 80.0
    {
        let top = s
            .tasks
            .iter()
            .filter_map(|t| t.usage.cpu.map(|c| (t, c)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let (detail, culprit) = match top {
            Some((t, c)) => (
                format!(
                    "Total CPU is at {cpu:.0}%. Busiest process: {} ({c:.1}%).",
                    t.info.name
                ),
                Some((t.id, t.info.name.clone())),
            ),
            None => (format!("Total CPU is at {cpu:.0}%."), None),
        };
        out.pressure.push(Pressure {
            title: "High CPU use".into(),
            detail,
            culprit,
        });
    }
    if s.physical > 0 {
        let used = s.physical.saturating_sub(s.free);
        let pct = 100.0 * used as f64 / s.physical as f64;
        if pct >= 85.0 {
            let top = s.tasks.iter().max_by_key(|t| t.usage.memory);
            let (detail, culprit) = match top {
                Some(t) => (
                    format!(
                        "{pct:.0}% of physical memory is in use ({} / {}). Largest: {} ({}).",
                        glaze_app::files::size(used),
                        glaze_app::files::size(s.physical),
                        t.info.name,
                        glaze_app::files::size(t.usage.memory),
                    ),
                    Some((t.id, t.info.name.clone())),
                ),
                None => (format!("{pct:.0}% of physical memory is in use."), None),
            };
            out.pressure.push(Pressure {
                title: "High memory use".into(),
                detail,
                culprit,
            });
        }
    }
    out
}

/// Reads boot timings without spawning PowerShell or requiring administrator rights.
pub fn read_boot_report() -> BootReport {
    let mut report = BootReport {
        bios_ms: hardware::bios_time_ms(),
        ..Default::default()
    };
    let Some(wevt) = Wevt::load() else {
        report.note = "Windows event log service is unavailable.".into();
        return report;
    };
    // First try full Diagnostics-Performance (succeeds when elevated or in Event Log Readers).
    let diag = wevt.query_xml(
        "Microsoft-Windows-Diagnostics-Performance/Operational",
        "*[System[(EventID=100 or EventID=101)]]",
        40,
    );
    if !diag.is_empty() {
        let (boots, delays) = parse_diagnostics_events(&diag);
        if !boots.is_empty() {
            report.full_diagnostics = true;
            report.boots = boots;
            report.app_delays = delays;
            report.note =
                "Full Windows start-up times, including background work after sign-in.".into();
            return report;
        }
    }
    // Standard users can always read the System log: pair Kernel-General 12 with EventLog 6005.
    let sys = wevt.query_xml(
        "System",
        "*[System[(Provider[@Name='Microsoft-Windows-Kernel-General'] and EventID=12) or (Provider[@Name='EventLog'] and EventID=6005)]]",
        48,
    );
    report.boots = parse_system_boot_events(&sys);
    report.note = if report.boots.is_empty() {
        "Windows has no readable start-up records for this account.".into()
    } else {
        "Measured from Windows kernel start to event logging. Full sign-in times and per-app startup delays require administrator access.".into()
    };
    report
}

struct Wevt {
    module: HMODULE,
    query: unsafe extern "system" fn(isize, PCWSTR, PCWSTR, u32) -> isize,
    next: unsafe extern "system" fn(isize, u32, *mut isize, u32, u32, *mut u32) -> i32,
    render: unsafe extern "system" fn(isize, isize, u32, u32, *mut c_void, *mut u32, *mut u32) -> i32,
    close: unsafe extern "system" fn(isize) -> i32,
}
impl Drop for Wevt {
    fn drop(&mut self) {
        // SAFETY: balances LoadLibraryExW on System32 wevtapi.dll.
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}
impl Wevt {
    fn load() -> Option<Self> {
        // SAFETY: load only Windows' own wevtapi.dll from System32 with documented signatures.
        unsafe {
            let module =
                LoadLibraryExW(w!("wevtapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            macro_rules! sym {
                ($name:literal, $ty:ty) => {
                    match GetProcAddress(module, s!($name)) {
                        Some(f) => std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(f),
                        None => {
                            let _ = FreeLibrary(module);
                            return None;
                        }
                    }
                };
            }
            Some(Self {
                module,
                query: sym!("EvtQuery", unsafe extern "system" fn(isize, PCWSTR, PCWSTR, u32) -> isize),
                next: sym!("EvtNext", unsafe extern "system" fn(isize, u32, *mut isize, u32, u32, *mut u32) -> i32),
                render: sym!("EvtRender", unsafe extern "system" fn(isize, isize, u32, u32, *mut c_void, *mut u32, *mut u32) -> i32),
                close: sym!("EvtClose", unsafe extern "system" fn(isize) -> i32),
            })
        }
    }

    fn query_xml(&self, channel: &str, xpath: &str, limit: usize) -> Vec<String> {
        // EvtQueryChannelPath (0x1) | EvtQueryReverseDirection (0x200)
        const FLAGS: u32 = 0x201;
        const RENDER_XML: u32 = 1;
        let ch = HSTRING::from(channel);
        let q = HSTRING::from(xpath);
        let mut out = Vec::new();
        // SAFETY: local handles created by EvtQuery/EvtNext are always closed via EvtClose.
        unsafe {
            let handle = (self.query)(0, PCWSTR(ch.as_ptr()), PCWSTR(q.as_ptr()), FLAGS);
            if handle == 0 {
                return out;
            }
            let mut events = [0isize; 16];
            let mut buf = vec![0u16; 4096];
            while out.len() < limit {
                let want = (limit - out.len()).min(events.len()) as u32;
                let mut got = 0u32;
                if (self.next)(handle, want, events.as_mut_ptr(), 2000, 0, &mut got) == 0 || got == 0
                {
                    break;
                }
                for &ev in &events[..got as usize] {
                    let mut used = 0u32;
                    let mut props = 0u32;
                    let ok = (self.render)(
                        0,
                        ev,
                        RENDER_XML,
                        (buf.len() * 2) as u32,
                        buf.as_mut_ptr().cast(),
                        &mut used,
                        &mut props,
                    );
                    if ok == 0 && used > (buf.len() * 2) as u32 && used <= 262_144 {
                        buf.resize((used as usize).div_ceil(2), 0);
                        let _ = (self.render)(
                            0,
                            ev,
                            RENDER_XML,
                            (buf.len() * 2) as u32,
                            buf.as_mut_ptr().cast(),
                            &mut used,
                            &mut props,
                        );
                    }
                    if used >= 2 {
                        let n = ((used as usize) / 2).min(buf.len());
                        let end = buf[..n].iter().position(|&c| c == 0).unwrap_or(n);
                        out.push(String::from_utf16_lossy(&buf[..end]));
                    }
                    let _ = (self.close)(ev);
                }
            }
            let _ = (self.close)(handle);
        }
        out
    }
}

fn xml_between<'a>(xml: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = xml.find(start)? + start.len();
    let rest = &xml[i..];
    let j = rest.find(end)?;
    Some(&rest[..j])
}

fn xml_data<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    for quote in ['\'', '"'] {
        let needle = format!("Name={quote}{name}{quote}>");
        if let Some(v) = xml_between(xml, &needle, "</Data>") {
            return Some(v);
        }
    }
    None
}

fn xml_event_id(xml: &str) -> Option<u32> {
    let start = xml.find("<EventID")?;
    let rest = &xml[start..];
    let gt = rest.find('>')? + 1;
    let end = rest[gt..].find("</EventID>")?;
    rest[gt..gt + end].trim().parse().ok()
}

fn xml_system_time(xml: &str) -> Option<&str> {
    xml_between(xml, "SystemTime='", "'").or_else(|| xml_between(xml, "SystemTime=\"", "\""))
}

/// Parses an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SS(.frac)?Z`) into seconds since epoch.
fn parse_iso_utc(ts: &str) -> Option<f64> {
    let ts = ts.trim().trim_end_matches('Z');
    let (date, time) = ts.split_once('T')?;
    let mut d = date.split('-');
    let y: i64 = d.next()?.parse().ok()?;
    let m: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    let mut t = time.split(':');
    let hh: i64 = t.next()?.parse().ok()?;
    let mm: i64 = t.next()?.parse().ok()?;
    let ss: f64 = t.next()?.parse().ok()?;
    // Howard Hinnant civil-from-days inverse for UTC timestamp deltas.
    let y_adj = y - i64::from(m <= 2);
    let era = y_adj.div_euclid(400);
    let yoe = y_adj - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some((days * 86_400 + hh * 3600 + mm * 60) as f64 + ss)
}

fn format_when(ts: &str) -> String {
    if let Some(secs) = parse_iso_utc(ts)
        && secs >= 0.0
    {
        let st = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64);
        let local = glaze_app::when::local(st);
        return format!(
            "{} {}",
            glaze_app::when::date(&local),
            glaze_app::when::time(&local)
        );
    }
    ts.chars().take(16).collect()
}

pub fn parse_diagnostics_events(events: &[String]) -> (Vec<BootTiming>, Vec<AppDelay>) {
    let mut boots = Vec::new();
    let mut delays = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for xml in events {
        let Some(id) = xml_event_id(xml) else {
            continue;
        };
        if id == 100 && boots.len() < 5 {
            if let (Some(ms), Some(ts)) = (
                xml_data(xml, "BootTime").and_then(|s| s.parse::<f64>().ok()),
                xml_system_time(xml),
            ) {
                boots.push(BootTiming {
                    when: format_when(ts),
                    seconds: (ms / 100.0).round() / 10.0,
                });
            }
        } else if id == 101
            && delays.len() < 8
            && let (Some(name), Some(ms)) = (
                xml_data(xml, "Name"),
                xml_data(xml, "DegradationTime").and_then(|s| s.parse::<f64>().ok()),
            )
            && seen.insert(name.to_ascii_lowercase())
        {
            delays.push(AppDelay {
                name: name.to_string(),
                seconds: (ms / 10.0).round() / 100.0,
            });
        }
    }
    delays.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    (boots, delays)
}

pub fn parse_system_boot_events(events: &[String]) -> Vec<BootTiming> {
    let mut starts: Vec<(f64, &str)> = Vec::new();
    let mut ready: Vec<f64> = Vec::new();
    for xml in events {
        let (Some(id), Some(ts)) = (xml_event_id(xml), xml_system_time(xml)) else {
            continue;
        };
        let Some(secs) = parse_iso_utc(ts) else {
            continue;
        };
        if id == 12 {
            starts.push((secs, ts));
        } else if id == 6005 {
            ready.push(secs);
        }
    }
    // `events` are newest-first. Match each Kernel-General 12 with the earliest 6005 after it
    // before the next newer boot.
    starts.sort_by(|a, b| b.0.total_cmp(&a.0));
    ready.sort_by(|a, b| a.total_cmp(b));
    let mut boots = Vec::new();
    let mut until = f64::INFINITY;
    for (start, ts) in starts {
        if let Some(&end) = ready.iter().find(|&&r| r > start && r < until) {
            let elapsed = end - start;
            if elapsed > 0.0 && elapsed <= 600.0 {
                boots.push(BootTiming {
                    when: format_when(ts),
                    seconds: (elapsed * 10.0).round() / 10.0,
                });
                if boots.len() == 5 {
                    break;
                }
            }
        }
        until = start;
    }
    boots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_system_boot_events_and_parses_diagnostics() {
        let sys = vec![
            "<Event><System><EventID>6005</EventID><TimeCreated SystemTime='2026-12-24T10:00:14.500Z'/></System></Event>".into(),
            "<Event><System><EventID>12</EventID><TimeCreated SystemTime='2026-12-24T10:00:02.000Z'/></System></Event>".into(),
            "<Event><System><EventID>6005</EventID><TimeCreated SystemTime='2026-12-23T08:00:20.000Z'/></System></Event>".into(),
            "<Event><System><EventID>12</EventID><TimeCreated SystemTime='2026-12-23T08:00:05.000Z'/></System></Event>".into(),
        ];
        let boots = parse_system_boot_events(&sys);
        assert_eq!(boots.len(), 2);
        assert!((boots[0].seconds - 12.5).abs() < 0.01);
        assert!((boots[1].seconds - 15.0).abs() < 0.01);

        let diag = vec![
            "<Event><System><EventID>100</EventID><TimeCreated SystemTime='2026-12-24T10:00:30Z'/></System><EventData><Data Name='BootTime'>28400</Data></EventData></Event>".into(),
            "<Event><System><EventID>101</EventID><TimeCreated SystemTime='2026-12-24T10:00:31Z'/></System><EventData><Data Name='Name'>updater.exe</Data><Data Name='DegradationTime'>1450</Data></EventData></Event>".into(),
        ];
        let (dboots, delays) = parse_diagnostics_events(&diag);
        assert_eq!(dboots.len(), 1);
        assert!((dboots[0].seconds - 28.4).abs() < 0.01);
        assert_eq!(delays.len(), 1);
        assert_eq!(delays[0].name, "updater.exe");
        assert!((delays[0].seconds - 1.45).abs() < 0.01);
    }

    #[test]
    fn live_boot_report_does_not_fail_without_admin() {
        let report = read_boot_report();
        assert!(!report.note.is_empty());
    }
}
