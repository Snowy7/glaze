//! Fills the record Task Manager's graphs start with (`glaze_desktop::usage_record`): processor,
//! memory, disks, network and graphics, every five seconds from sign-in on. It asks Windows for
//! the running totals directly; the performance-counter library Task Manager uses for its live
//! view would cost megabytes in a process that never ends. Line names are Task Manager's, except
//! that it still has to turn `disk:<number>` and `gpu:<adapter>` into the names it shows.

use std::mem::size_of;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use glaze_desktop::usage_record::{Book, EVERY};
use windows::Wdk::Graphics::Direct3D::*;
use windows::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows::Win32::Foundation::{CloseHandle, LUID};
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfEntry2, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    CreateWaitableTimerW, GetCurrentThread, INFINITE, SetThreadPriority, SetWaitableTimerEx,
    THREAD_PRIORITY_LOWEST, WaitForSingleObject,
};
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;
use windows::core::HSTRING;

/// Records until the process ends. Without it Task Manager's graphs start when it opens.
pub fn start() {
    let started = std::thread::Builder::new().name("usage".into()).stack_size(256 << 10).spawn(|| {
        if let Err(e) = record() {
            log::warn!("no record for Task Manager's graphs: {e:#}");
        }
    });
    if let Err(e) = started {
        log::warn!("no thread for the usage record: {e}");
    }
}

fn record() -> Result<()> {
    let mut totals = Totals::default();
    let mut then = Instant::now();
    totals.point(0.);
    // Disks, adapters and graphics that arrive later need lines too.
    let mut book = Book::new(totals.cores.len() + 24)?;
    // Windows may move a wake up to a second, to share it with something else that wakes.
    // SAFETY: a timer handle that lives as long as this thread.
    let timer = unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
        let timer = CreateWaitableTimerW(None, false, None)?;
        let due = -(EVERY as i64 * 10_000_000);
        SetWaitableTimerEx(timer, &due, EVERY as i32 * 1000, None, None, None, 1000)?;
        timer
    };
    loop {
        // SAFETY: as above.
        unsafe { WaitForSingleObject(timer, INFINITE) };
        let seconds = then.elapsed().as_secs_f64();
        then = Instant::now();
        let values = totals.point(seconds);
        // The first one after the PC slept averages over the sleep.
        if seconds < 3. * EVERY as f64 {
            let at = SystemTime::now().duration_since(UNIX_EPOCH).context("clock")?.as_secs();
            book.add(at, &values);
        }
    }
}

/// Windows' running totals at the last point.
#[derive(Default)]
struct Totals {
    /// Idle and total time of each logical processor.
    cores: Vec<[i64; 2]>,
    /// Number, idle time and the time it was asked.
    disks: Vec<(u32, [i64; 2])>,
    /// Windows' id, name, bytes received and sent.
    networks: Vec<(u64, String, [u64; 2])>,
    gpus: Vec<Gpu>,
    points: u32,
}

/// Points between looking for new disks and adapters.
const LOOK: u32 = 60 / EVERY as u32;
/// Points between asking the graphics driver, by far the slowest answer (0.3 ms an engine). Its
/// totals keep counting, so nothing is missed in between.
const ASK_GRAPHICS: u32 = 3;

struct Gpu {
    adapter: LUID,
    /// Engine, its running time and when that was. Only engines that ever ran.
    engines: Vec<(u32, i64, Instant)>,
    busy: Option<f64>,
}

impl Totals {
    /// What happened in the `seconds` since the last call.
    fn point(&mut self, seconds: f64) -> Vec<(String, f64)> {
        let look = self.points.is_multiple_of(LOOK);
        let mut out = vec![];
        self.processor(&mut out);
        let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: the struct knows its own size.
        if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() && memory.ullTotalPhys > 0 {
            out.push(("Memory".into(), 100. - 100. * memory.ullAvailPhys as f64 / memory.ullTotalPhys as f64));
        }
        self.disks(look, &mut out);
        self.networks(look, seconds, &mut out);
        self.graphics(look, &mut out);
        self.points += 1;
        out
    }

    fn processor(&mut self, out: &mut Vec<(String, f64)>) {
        let mut now = [SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); 64];
        let mut used = 0;
        // SAFETY: class 8 fills one record per logical processor of this thread's group, at most 64.
        let status = unsafe {
            NtQuerySystemInformation(
                windows::Wdk::System::SystemInformation::SYSTEM_INFORMATION_CLASS(8),
                now.as_mut_ptr().cast(),
                size_of_val(&now) as u32,
                &mut used,
            )
        };
        if status.is_err() {
            return;
        }
        let count = used as usize / size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>();
        // Kernel time includes idle time.
        let now: Vec<_> = now[..count.min(64)].iter().map(|c| [c.IdleTime, c.KernelTime + c.UserTime]).collect();
        if self.cores.len() == now.len() {
            let spent: Vec<_> = now.iter().zip(&self.cores).map(|(n, o)| [n[0] - o[0], n[1] - o[1]]).collect();
            let sum = spent.iter().fold([0; 2], |a, s| [a[0] + s[0], a[1] + s[1]]);
            out.extend(busy(sum).map(|v| ("CPU".into(), v)));
            for (i, s) in spent.into_iter().enumerate() {
                out.extend(busy(s).map(|v| (format!("core-{i}"), v)));
            }
        }
        self.cores = now;
    }

    fn disks(&mut self, look: bool, out: &mut Vec<(String, f64)>) {
        let numbers: Vec<u32> = if look { (0..32).collect() } else { self.disks.iter().map(|d| d.0).collect() };
        let now: Vec<_> = numbers.into_iter().filter_map(|n| Some((n, disk(n)?))).collect();
        for (number, new) in &now {
            if let Some((_, old)) = self.disks.iter().find(|d| d.0 == *number) {
                out.extend(busy([new[0] - old[0], new[1] - old[1]]).map(|v| (format!("disk:{number}"), v)));
            }
        }
        self.disks = now;
    }

    fn networks(&mut self, look: bool, seconds: f64, out: &mut Vec<(String, f64)>) {
        let old = std::mem::take(&mut self.networks);
        self.networks = if look {
            networks()
        } else {
            old.iter().filter_map(|(id, name, _)| Some((*id, name.clone(), traffic(*id)?))).collect()
        };
        for (id, name, new) in &self.networks {
            if seconds > 0.
                && let Some((.., old)) = old.iter().find(|n| n.0 == *id)
            {
                let rate = |i: usize| new[i].saturating_sub(old[i]) as f64 / seconds;
                out.push((name.clone(), rate(0)));
                out.push((format!("send:{name}"), rate(1)));
            }
        }
    }

    fn graphics(&mut self, look: bool, out: &mut Vec<(String, f64)>) {
        if look {
            let found = adapters();
            self.gpus.retain(|g| found.contains(&g.adapter));
            for adapter in found {
                if !self.gpus.iter().any(|g| g.adapter == adapter) {
                    self.gpus.push(Gpu { adapter, engines: vec![], busy: None });
                }
            }
        }
        for gpu in &mut self.gpus {
            if self.points.is_multiple_of(ASK_GRAPHICS) {
                let known = gpu.engines.iter().map(|e| e.0).collect();
                let now = engines(gpu.adapter, if look { None } else { Some(known) });
                // The busiest engine: copying and drawing overlap, so they don't add up.
                gpu.busy = now
                    .iter()
                    .filter_map(|(engine, ran, at)| {
                        let (_, old, then) = gpu.engines.iter().find(|e| e.0 == *engine)?;
                        let passed = (*at - *then).as_nanos() as f64 / 100.;
                        (passed > 0.).then(|| (100. * (ran - old) as f64 / passed).clamp(0., 100.))
                    })
                    .reduce(f64::max);
                gpu.engines = now;
            }
            let name = format!("gpu:0x{:08X}_0x{:08X}", gpu.adapter.HighPart, gpu.adapter.LowPart);
            out.extend(gpu.busy.map(|v| (name, v)));
        }
    }
}

/// How busy something was, from its idle time and the time that passed.
fn busy([idle, total]: [i64; 2]) -> Option<f64> {
    (total > 0).then(|| (100. - 100. * idle as f64 / total as f64).clamp(0., 100.))
}

/// A disk's idle time and when that was. Windows counts them from its start for its own Task
/// Manager too, so nothing is switched on or off for this. Opened anew every time: a handle kept open would stop a
/// USB disk from being removed.
fn disk(number: u32) -> Option<[i64; 2]> {
    let mut now = DISK_PERFORMANCE::default();
    // SAFETY: opened without any access to the data, which this query doesn't need; the output
    // struct outlives the call and the handle is closed.
    unsafe {
        let path = HSTRING::from(format!(r"\\.\PhysicalDrive{number}"));
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let handle = CreateFileW(&path, 0, share, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        let size = size_of_val(&now) as u32;
        let mut used = 0;
        let ok = DeviceIoControl(handle, IOCTL_DISK_PERFORMANCE, None, 0, Some((&raw mut now).cast()), size, Some(&mut used), None);
        let _ = CloseHandle(handle);
        ok.ok()?;
    }
    Some([now.IdleTime, now.QueryTime])
}

/// Every connected adapter that moved any bytes.
fn networks() -> Vec<(u64, String, [u64; 2])> {
    /// A layer Windows puts on top of an adapter; it repeats that adapter's traffic.
    const FILTER: u8 = 1 << 1;
    const LOOPBACK: u32 = 24;
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: Windows allocates the table, whose rows follow its head; freed below.
    unsafe {
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return vec![];
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let out = rows
            .iter()
            .filter(|r| r.OperStatus == IfOperStatusUp && r.Type != LOOPBACK)
            .filter(|r| r.InterfaceAndOperStatusFlags._bitfield & FILTER == 0)
            .filter(|r| r.InOctets + r.OutOctets > 0)
            .map(|r| {
                let len = r.Alias.iter().position(|c| *c == 0).unwrap_or(r.Alias.len());
                (r.InterfaceLuid.Value, String::from_utf16_lossy(&r.Alias[..len]), [r.InOctets, r.OutOctets])
            })
            .take(8)
            .collect();
        FreeMibTable(table.cast());
        out
    }
}

/// Bytes one adapter received and sent; `None` once it is gone.
fn traffic(id: u64) -> Option<[u64; 2]> {
    let mut row = MIB_IF_ROW2 { InterfaceLuid: NET_LUID_LH { Value: id }, ..Default::default() };
    // SAFETY: a row that names its adapter and outlives the call.
    unsafe { GetIfEntry2(&mut row) }.is_ok().then_some([row.InOctets, row.OutOctets])
}

/// The graphics cards. Their handles are closed at once: only their ids are needed.
fn adapters() -> Vec<LUID> {
    // Bits of D3DKMT_ADAPTERTYPE.
    const RENDERS: u32 = 1 << 0;
    const SOFTWARE: u32 = 1 << 2;
    const SECOND_CARD: u32 = 1 << 4;
    const VIRTUAL_DISPLAY: u32 = 1 << 6;
    // A laptop's second card sleeps until a program needs it, and asking could keep it awake.
    let skip = SOFTWARE | VIRTUAL_DISPLAY | if glaze_desktop::has_battery() { SECOND_CARD } else { 0 };
    let mut found = [D3DKMT_ADAPTERINFO::default(); 16];
    let mut list = D3DKMT_ENUMADAPTERS2 { NumAdapters: found.len() as u32, pAdapters: found.as_mut_ptr() };
    // SAFETY: room for as many adapters as it says.
    if unsafe { D3DKMTEnumAdapters2(&mut list) }.is_err() {
        return vec![];
    }
    let count = (list.NumAdapters as usize).min(found.len());
    found[..count]
        .iter()
        .filter(|a| {
            let mut kind = 0_u32;
            let mut ask = D3DKMT_QUERYADAPTERINFO {
                hAdapter: a.hAdapter,
                Type: KMTQAITYPE_ADAPTERTYPE,
                pPrivateDriverData: (&raw mut kind).cast(),
                PrivateDriverDataSize: 4,
            };
            // SAFETY: a handle the call above opened, closed here; the answer is that one word.
            unsafe {
                let known = D3DKMTQueryAdapterInfo(&mut ask).is_ok();
                let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: a.hAdapter });
                known && kind & RENDERS != 0 && kind & skip == 0
            }
        })
        .map(|a| a.AdapterLuid)
        .collect()
}

/// How long each engine of an adapter has run, in 100 ns: of the `known` ones, or of all that
/// ever ran.
fn engines(adapter: LUID, known: Option<Vec<u32>>) -> Vec<(u32, i64, Instant)> {
    let ask = |kind, node| {
        let mut q = D3DKMT_QUERYSTATISTICS { Type: kind, AdapterLuid: adapter, ..Default::default() };
        q.Anonymous.QueryNode = D3DKMT_QUERYSTATISTICS_QUERY_NODE { NodeId: node };
        // SAFETY: the struct is both question and answer; it outlives the call.
        unsafe { D3DKMTQueryStatistics(&raw mut q) }.is_ok().then_some(q.QueryResult)
    };
    let nodes = known.unwrap_or_else(|| {
        // SAFETY: the answer to an adapter question, and below to a node question.
        let count = ask(D3DKMT_QUERYSTATISTICS_ADAPTER, 0).map_or(0, |r| unsafe { r.AdapterInformation.NodeCount });
        (0..count.min(64)).collect()
    });
    nodes
        .into_iter()
        .filter_map(|node| {
            let ran = unsafe { ask(D3DKMT_QUERYSTATISTICS_NODE, node)?.NodeInformation.GlobalInformation.RunningTime };
            (ran != 0).then(|| (node, ran, Instant::now()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real PC: every kind answers, in range, and one point stays cheap.
    /// `--nocapture` prints what it saw and cost.
    #[test]
    fn a_point_has_the_processor_memory_and_disks_and_costs_little() {
        let mut totals = Totals::default();
        assert!(totals.point(0.).iter().all(|(name, _)| name == "Memory"));
        let mut then = Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let mut cost = vec![];
        let mut last = vec![];
        for _ in 0..24 {
            let seconds = then.elapsed().as_secs_f64();
            then = Instant::now();
            last = totals.point(seconds);
            cost.push(then.elapsed().as_micros());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        println!("{last:?}\nmicroseconds each: {cost:?}");
        let has = |start: &str| last.iter().any(|(name, _)| name.starts_with(start));
        assert!(has("CPU") && has("core-0") && has("Memory") && has("disk:"));
        assert!(last.iter().all(|(_, v)| v.is_finite() && *v >= 0.));
        cost.sort();
        assert!(cost[12] < 20_000, "a point took {} µs", cost[12]);
    }
}
