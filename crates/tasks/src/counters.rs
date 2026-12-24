//! One PDH query shared by the device graphs and the process GPU column.
//! Static hardware descriptions are cached; slow metadata refreshes infrequently to keep CPU low.
use crate::{
    hardware::{self, DiskInfo, NetworkInfo},
    sample::{Device, Kind, Sample},
};
use glaze_desktop::usage_record::Record;
use std::collections::{BTreeMap, HashMap};
use windows::{
    Win32::{Storage::FileSystem::*, System::Performance::*},
    core::HSTRING,
};

const PATHS: [&str; 18] = [
    r"\Processor Information(*)\% Processor Time",
    r"\Processor Information(_Total)\Processor Frequency",
    r"\PhysicalDisk(*)\Disk Read Bytes/sec",
    r"\PhysicalDisk(*)\Disk Write Bytes/sec",
    r"\Network Interface(*)\Bytes Received/sec",
    r"\Network Interface(*)\Bytes Sent/sec",
    r"\GPU Engine(*)\Utilization Percentage",
    r"\PhysicalDisk(*)\% Idle Time",
    r"\PhysicalDisk(*)\Avg. Disk sec/Transfer",
    r"\GPU Adapter Memory(*)\Dedicated Usage",
    r"\GPU Adapter Memory(*)\Shared Usage",
    r"\Memory\Modified Page List Bytes",
    r"\Memory\Standby Cache Core Bytes",
    r"\Memory\Standby Cache Normal Priority Bytes",
    r"\Memory\Standby Cache Reserve Bytes",
    r"\PhysicalDisk(*)\Current Disk Queue Length",
    r"\Memory\Pool Paged Bytes",
    r"\Memory\Pool Nonpaged Bytes",
];

#[derive(Clone, Default)]
struct GpuMeta {
    name: String,
    /// Windows' own stand-in for a graphics card; nobody looks for it here.
    software: bool,
    dedicated_total: Option<u64>,
    shared_total: Option<u64>,
}

pub struct Counters {
    query: PDH_HQUERY,
    counters: [PDH_HCOUNTER; PATHS.len()],
    disk_info: HashMap<String, DiskInfo>,
    disk_volumes: HashMap<String, Vec<(String, u64, u64)>>,
    net_adapters: HashMap<String, NetworkInfo>,
    gpu_meta: HashMap<String, GpuMeta>,
    gpu_known_adapters: BTreeMap<String, Vec<String>>,
    buffer: Vec<u64>,
    nvml: std::cell::OnceCell<Option<nvidia::Library>>,
    tick: u64,
}

impl Default for Counters {
    fn default() -> Self {
        let mut q = Self {
            query: Default::default(),
            counters: Default::default(),
            disk_info: Default::default(),
            disk_volumes: Default::default(),
            net_adapters: Default::default(),
            gpu_meta: Default::default(),
            gpu_known_adapters: Default::default(),
            buffer: vec![],
            nvml: Default::default(),
            tick: 0,
        };
        // SAFETY: PDH owns the counter handles until the query is closed.
        unsafe {
            if PdhOpenQueryW(None, 0, &mut q.query) == 0 {
                for (path, h) in PATHS.into_iter().zip(&mut q.counters) {
                    if PdhAddEnglishCounterW(q.query, &HSTRING::from(path), 0, h) != 0 {
                        *h = Default::default();
                    }
                }
            }
        }
        q
    }
}
impl Drop for Counters {
    fn drop(&mut self) {
        if !self.query.0.is_null() {
            // SAFETY: query belongs only to this sampler.
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}
impl Counters {
    /// What `glaze-core` recorded since sign-in, under the names of this sample's devices.
    pub fn recorded(&self, s: &Sample) -> Option<Record> {
        let mut record = glaze_desktop::usage_record::read()?;
        let disk = |number: &str| {
            let raw = self.disk_info.keys().find(|raw| raw.split_whitespace().next() == Some(number))?;
            Some(format_disk_name(raw))
        };
        let gpu = |adapter: &str| {
            let real = |id: &&String| self.gpu_meta.get(*id).is_none_or(|m| !m.software);
            let i = self.gpu_known_adapters.keys().filter(real).position(|id| id.starts_with(adapter))?;
            Some(format!("GPU {i}"))
        };
        for points in [&mut record.recent, &mut record.minutes] {
            points.lines.retain_mut(|(name, _)| {
                let shown = match name.split_once(':') {
                    Some(("disk", number)) => disk(number),
                    Some(("gpu", adapter)) => gpu(adapter),
                    _ => return true,
                };
                let known = shown.is_some_and(|n| {
                    *name = n;
                    s.devices.iter().any(|d| d.name == *name)
                });
                known
            });
        }
        Some(record)
    }

    fn values_filtered(&mut self, i: usize, skip_zero: bool, mut add: impl FnMut(&str, f64)) {
        let h = self.counters[i];
        if h.0.is_null() {
            return;
        }
        let (mut size, mut count) = (0, 0);
        let fmt = PDH_FMT(0x8000 | PDH_FMT_DOUBLE.0);
        // SAFETY: PDH reports required bytes including the strings pointed to by its records.
        unsafe {
            PdhGetFormattedCounterArrayW(h, fmt, &mut size, &mut count, None);
            if size == 0 || size > 32 << 20 {
                return;
            }
            self.buffer.resize((size as usize).div_ceil(8), 0);
            let ptr = self
                .buffer
                .as_mut_ptr()
                .cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(h, fmt, &mut size, &mut count, Some(ptr)) != 0 {
                return;
            }
            for item in std::slice::from_raw_parts(ptr, count as usize) {
                if item.FmtValue.CStatus > 1 || item.szName.is_null() {
                    continue;
                }
                let n = item.FmtValue.Anonymous.doubleValue;
                if !n.is_finite() {
                    continue;
                }
                let n = n.max(0.);
                if skip_zero && n <= 0.0001 {
                    continue;
                }
                if let Ok(name) = item.szName.to_string() {
                    add(&name, n);
                }
            }
        }
    }

    fn values(&mut self, i: usize, add: impl FnMut(&str, f64)) {
        self.values_filtered(i, false, add);
    }

    fn single(&self, i: usize) -> Option<u64> {
        let mut data = PDH_FMT_COUNTERVALUE::default();
        let h = self.counters[i];
        // SAFETY: formatted data stays local; requested PDH_FMT_DOUBLE.
        if !h.0.is_null()
            && unsafe { PdhGetFormattedCounterValue(h, PDH_FMT_DOUBLE, None, &mut data) } == 0
            && data.CStatus <= 1
        {
            let v = unsafe { data.Anonymous.doubleValue };
            if v.is_finite() && v >= 0.0 {
                return Some(v as u64);
            }
        }
        None
    }

    pub fn update(&mut self, s: &mut Sample, performance: bool, selected_gpu: Option<usize>) {
        if selected_gpu.is_none() {
            self.nvml.take();
        }
        // SAFETY: the worker owns this live query.
        if self.query.0.is_null() || unsafe { PdhCollectQueryData(self.query) } != 0 {
            return;
        }
        let refresh_slow = self.tick.is_multiple_of(10);
        let refresh_gpu_roster = self.gpu_known_adapters.is_empty() || self.tick.is_multiple_of(15);
        self.tick += 1;

        self.values(0, |name, v| {
            if !name.contains("_Total") {
                s.cores.push(v.min(100.))
            }
        });
        self.values(1, |_, v| s.speed = v);

        s.modified = self.single(11);
        let standby = [self.single(12), self.single(13), self.single(14)];
        s.standby = standby
            .into_iter()
            .sum::<Option<u64>>()
            .map(|n| n.min(s.free));
        s.paged_pool = self.single(16);
        s.nonpaged_pool = self.single(17);

        let mut disk_extra = BTreeMap::<String, [Option<f64>; 3]>::new();
        for (slot, idx) in [(0, 7), (1, 8), (2, 15)] {
            self.values(idx, |name, v| {
                if name != "_Total" {
                    disk_extra.entry(name.to_string()).or_insert([None; 3])[slot] = Some(v);
                }
            });
        }
        if refresh_slow || self.net_adapters.is_empty() {
            self.net_adapters = hardware::network_adapters();
        }
        for (i, kind) in [(2, Kind::Disk), (4, Kind::Network)] {
            let mut rates = BTreeMap::new();
            for j in 0..2 {
                self.values(i + j, |name, v| {
                    if name != "_Total" {
                        rates.entry(name.to_string()).or_insert([0.; 2])[j] = v
                    }
                });
            }
            for (raw_name, [read, write]) in rates {
                if kind == Kind::Disk {
                    let [idle, delay, queue] = disk_extra.get(&raw_name).copied().unwrap_or([None; 3]);
                    let active = idle.map(|v| (100. - v).clamp(0., 100.));
                    let response_ms = delay.map(|v| v * 1000.);
                    let mut facts = vec![];
                    if let Some(v) = active {
                        facts.push(("Active".into(), format!("{v:.0}%")));
                    }
                    if let Some(v) = response_ms {
                        facts.push(("Response".into(), format!("{v:.1} ms")));
                    }
                    if let Some(q) = queue {
                        facts.push(("Queue length".into(), format!("{q:.1}")));
                    }
                    let volumes = if refresh_slow || !self.disk_volumes.contains_key(&raw_name) {
                        let vols = query_disk_volumes(&raw_name);
                        self.disk_volumes.insert(raw_name.clone(), vols.clone());
                        vols
                    } else {
                        self.disk_volumes.get(&raw_name).cloned().unwrap_or_default()
                    };
                    let capacity = (!volumes.is_empty())
                        .then(|| volumes.iter().map(|(_, _, total)| *total).sum());
                    let info = self
                        .disk_info
                        .entry(raw_name.clone())
                        .or_insert_with(|| hardware::disk_info(&raw_name));
                    let name = format_disk_name(&raw_name);
                    let full_name = if info.model.is_empty() {
                        info.kind.clone()
                    } else {
                        info.model.clone()
                    };
                    s.devices.push(Device {
                        kind,
                        name,
                        model: info.kind.clone(),
                        full_name,
                        value: read + write,
                        read,
                        write,
                        active,
                        response_ms,
                        queue,
                        capacity,
                        temp_c: None,
                        dedicated_used: None,
                        dedicated_total: None,
                        shared_used: None,
                        shared_total: None,
                        engines: vec![],
                        facts,
                        volumes,
                    });
                } else {
                    let meta = self.net_adapters.get(&hardware::pdh_net_key(&raw_name));
                    let (name, model, full_name, facts) = if let Some(info) = meta {
                        let mut f = Vec::new();
                        if info.link_speed > 0 {
                            f.push(("Link speed".into(), hardware::link_speed(info.link_speed)));
                        }
                        if !info.ipv4.is_empty() {
                            f.push(("IPv4 address".into(), info.ipv4.clone()));
                        }
                        if !info.ipv6.is_empty() {
                            f.push(("IPv6 address".into(), info.ipv6.clone()));
                        }
                        (
                            info.friendly.clone(),
                            info.adapter_type.to_string(),
                            info.description.clone(),
                            f,
                        )
                    } else {
                        (raw_name.clone(), "Network".into(), raw_name, vec![])
                    };
                    s.devices.push(Device {
                        kind,
                        name,
                        model,
                        full_name,
                        value: read + write,
                        read,
                        write,
                        active: None,
                        response_ms: None,
                        queue: None,
                        capacity: None,
                        temp_c: None,
                        dedicated_used: None,
                        dedicated_total: None,
                        shared_used: None,
                        shared_total: None,
                        engines: vec![],
                        facts,
                        volumes: vec![],
                    });
                }
            }
        }

        // The busiest engine, rather than adding percentages of independent engines.
        // Skip UTF-16 -> String allocations for zero-usage instances once adapters are discovered.
        let mut engine_totals = BTreeMap::<String, BTreeMap<String, f64>>::new();
        let mut gpu = HashMap::<u32, f64>::new();
        self.values_filtered(6, !refresh_gpu_roster, |name, v| {
            if let Some((pid, rest)) = name
                .strip_prefix("pid_")
                .and_then(|n| n.split_once("_luid_"))
                && let Ok(pid) = pid.parse::<u32>()
            {
                if v > 0. {
                    let cur = gpu.entry(pid).or_default();
                    *cur = cur.max(v);
                }
                if let Some((adapter_id, eng)) = rest.split_once("_eng_") {
                    let eng_type = eng
                        .split_once("_engtype_")
                        .map_or(eng, |(_, t)| t)
                        .to_string();
                    let entry = engine_totals
                        .entry(adapter_id.to_string())
                        .or_default()
                        .entry(eng_type)
                        .or_default();
                    *entry = (*entry + v).min(100.);
                }
            }
        });
        if refresh_gpu_roster {
            self.gpu_known_adapters = engine_totals
                .iter()
                .map(|(id, engs)| (id.clone(), engs.keys().cloned().collect()))
                .collect();
        } else {
            for (id, eng_names) in &self.gpu_known_adapters {
                let map = engine_totals.entry(id.clone()).or_default();
                for name in eng_names {
                    map.entry(name.clone()).or_insert(0.0);
                }
            }
        }

        if !engine_totals.is_empty() && s.cpu.is_some() {
            let mut memory = BTreeMap::<String, [Option<u64>; 2]>::new();
            for i in 9..11 {
                self.values(i, |name, v| {
                    memory
                        .entry(name.trim_start_matches("luid_").to_string())
                        .or_insert([None; 2])[i - 9] = Some(v as u64);
                });
            }
            for p in &mut s.tasks {
                p.usage.gpu = Some(gpu.get(&p.id.0).copied().unwrap_or(0.).min(100.));
            }
            let found: Vec<_> = engine_totals
                .into_iter()
                .map(|(id, engines)| {
                    let meta = self.gpu_meta.entry(id.clone()).or_insert_with(|| read_gpu_meta(&id));
                    (id, engines, meta.clone())
                })
                .filter(|(.., meta)| !meta.software)
                .collect();
            for (i, (id, eng_map, meta)) in found.into_iter().enumerate() {
                let engines: Vec<(String, f64)> = eng_map.into_iter().collect();
                let value = engines.iter().map(|(_, v)| *v).fold(0., f64::max);
                let (mut temp_c, mut facts) = if performance {
                    driver_data(&id, (selected_gpu == Some(i)).then_some(&self.nvml))
                } else {
                    (None, vec![])
                };
                if temp_c.is_none()
                    && let Some((_, t)) = facts.iter().find(|(k, _)| k == "Temperature")
                {
                    temp_c = t.split_whitespace().next().and_then(|n| n.parse().ok());
                }
                let [dedicated_used, shared_used] = memory.get(&id).copied().unwrap_or([None; 2]);
                if let Some(n) = dedicated_used {
                    facts.push(("Dedicated".into(), glaze_app::files::size(n)));
                }
                if let Some(n) = shared_used {
                    facts.push(("Shared".into(), glaze_app::files::size(n)));
                }
                let full_name = if meta.name.is_empty() {
                    format!("GPU {i}")
                } else {
                    meta.name.clone()
                };
                s.devices.push(Device {
                    kind: Kind::Gpu,
                    name: format!("GPU {i}"),
                    model: full_name.clone(),
                    full_name,
                    value: value.min(100.),
                    read: 0.,
                    write: 0.,
                    active: None,
                    response_ms: None,
                    queue: None,
                    capacity: None,
                    temp_c,
                    dedicated_used,
                    dedicated_total: meta.dedicated_total,
                    shared_used,
                    shared_total: meta.shared_total,
                    engines,
                    facts,
                    volumes: vec![],
                });
            }
        }
    }
}

fn format_disk_name(pdh_name: &str) -> String {
    let mut parts = pdh_name.split_whitespace();
    let Some(idx) = parts.next() else {
        return format!("Disk {pdh_name}");
    };
    let letters: Vec<&str> = parts.collect();
    if letters.is_empty() {
        format!("Disk {idx}")
    } else {
        format!("Disk {idx} ({})", letters.join(" "))
    }
}

fn query_disk_volumes(pdh_name: &str) -> Vec<(String, u64, u64)> {
    let mut volumes = Vec::new();
    for drive in pdh_name
        .split_whitespace()
        .skip(1)
        .filter(|d| d.len() == 2 && d.ends_with(':'))
    {
        let root = format!(r"{drive}\");
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: query only mounted volumes advertised by this physical disk.
        if unsafe {
            GetDiskFreeSpaceExW(
                &HSTRING::from(&root),
                Some(&mut free),
                Some(&mut total),
                None,
            )
        }
        .is_ok()
        {
            volumes.push((root, free, total));
        }
    }
    volumes
}

fn parse_adapter_id(id: &str) -> Option<(i32, u32, u32)> {
    let (luid, physical) = id.split_once("_phys_")?;
    let (hi, lo) = luid.split_once('_')?;
    let hex = |v: &str| u32::from_str_radix(v.trim_start_matches("0x"), 16);
    Some((hex(hi).ok()? as i32, hex(lo).ok()?, physical.parse().ok()?))
}

fn read_gpu_meta(id: &str) -> GpuMeta {
    use windows::{Wdk::Graphics::Direct3D::*, Win32::Foundation::LUID};
    let mut meta = GpuMeta::default();
    let Some((high, low, _)) = parse_adapter_id(id) else {
        return meta;
    };
    let mut open = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: LUID {
            HighPart: high,
            LowPart: low,
        },
        hAdapter: 0,
    };
    // SAFETY: read-only D3DKMT queries into matching SDK structs; adapter handle closed before return.
    unsafe {
        if D3DKMTOpenAdapterFromLuid(&mut open).0 < 0 {
            return meta;
        }
        let h = open.hAdapter;
        let mut reg = D3DKMT_ADAPTERREGISTRYINFO::default();
        if D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
            hAdapter: h,
            Type: KMTQAITYPE_ADAPTERREGISTRYINFO,
            pPrivateDriverData: (&raw mut reg).cast(),
            PrivateDriverDataSize: size_of_val(&reg) as u32,
        })
        .0 >= 0
        {
            let end = reg
                .AdapterString
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(reg.AdapterString.len());
            meta.name = String::from_utf16_lossy(&reg.AdapterString[..end])
                .trim()
                .to_string();
        }
        // D3DKMT_ADAPTERTYPE, whose bit 2 is SoftwareDevice.
        let mut kind = 0_u32;
        meta.software = D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
            hAdapter: h,
            Type: KMTQAITYPE_ADAPTERTYPE,
            pPrivateDriverData: (&raw mut kind).cast(),
            PrivateDriverDataSize: size_of_val(&kind) as u32,
        })
        .0 >= 0
            && kind & (1 << 2) != 0;
        let mut seg = D3DKMT_SEGMENTSIZEINFO::default();
        if D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
            hAdapter: h,
            Type: KMTQAITYPE_GETSEGMENTSIZE,
            pPrivateDriverData: (&raw mut seg).cast(),
            PrivateDriverDataSize: size_of_val(&seg) as u32,
        })
        .0 >= 0
        {
            if seg.DedicatedVideoMemorySize > 0 {
                meta.dedicated_total = Some(seg.DedicatedVideoMemorySize);
            }
            if seg.SharedSystemMemorySize > 0 {
                meta.shared_total = Some(seg.SharedSystemMemorySize);
            }
        }
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: h });
    }
    meta
}

// Match PDH's adapter LUID, even when integrated and discrete GPUs swap order.
fn driver_data(
    id: &str,
    nvml: Option<&std::cell::OnceCell<Option<nvidia::Library>>>,
) -> (Option<f64>, Vec<(String, String)>) {
    use windows::{Wdk::Graphics::Direct3D::*, Win32::Foundation::LUID};
    let mut out = vec![];
    let mut temp_c = None;
    let Some((high, low, index)) = parse_adapter_id(id) else {
        return (temp_c, out);
    };
    let mut open = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: LUID {
            HighPart: high,
            LowPart: low,
        },
        hAdapter: 0,
    };
    // SAFETY: these are synchronous read-only driver queries into the matching SDK records.
    unsafe {
        if D3DKMTOpenAdapterFromLuid(&mut open).0 < 0 {
            return (temp_c, out);
        }
        let h = open.hAdapter;
        let mut adapter = D3DKMT_ADAPTER_PERFDATA {
            PhysicalAdapterIndex: index,
            ..Default::default()
        };
        let mut node = D3DKMT_NODE_PERFDATA {
            PhysicalAdapterIndex: index,
            ..Default::default()
        };
        if D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
            hAdapter: h,
            Type: KMTQAITYPE_ADAPTERPERFDATA,
            pPrivateDriverData: (&raw mut adapter).cast(),
            PrivateDriverDataSize: size_of_val(&adapter) as u32,
        })
        .0 >= 0
        {
            if (1..2000).contains(&adapter.Temperature) {
                let c = adapter.Temperature as f64 / 10.;
                temp_c = Some(c);
                out.push(("Temperature".into(), format!("{c:.0} °C")));
            }
            if (1..30000).contains(&adapter.FanRPM) {
                out.push(("Fan".into(), format!("{} rpm", adapter.FanRPM)))
            }
            if adapter.MemoryFrequency > 0 {
                out.push((
                    "Memory clock".into(),
                    format!("{} MHz", adapter.MemoryFrequency / 1_000_000),
                ))
            }
        }
        if D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
            hAdapter: h,
            Type: KMTQAITYPE_NODEPERFDATA,
            pPrivateDriverData: (&raw mut node).cast(),
            PrivateDriverDataSize: size_of_val(&node) as u32,
        })
        .0 >= 0
            && node.Frequency > 0
        {
            out.push((
                "Clock".into(),
                format!("{} MHz", node.Frequency / 1_000_000),
            ));
        }
        // On hybrid PCs NVML indices and PDH numbers need not agree. Only query
        // a matching PCI address on a single physical NVIDIA adapter.
        if let Some(library) = nvml
            && index == 0
        {
            let mut ids = D3DKMT_QUERY_DEVICE_IDS::default();
            let mut address = D3DKMT_ADAPTERADDRESS::default();
            if D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
                hAdapter: h,
                Type: KMTQAITYPE_PHYSICALADAPTERDEVICEIDS,
                pPrivateDriverData: (&raw mut ids).cast(),
                PrivateDriverDataSize: size_of_val(&ids) as u32,
            })
            .0 >= 0
                && ids.DeviceIds.VendorID == 0x10de
                && D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
                    hAdapter: h,
                    Type: KMTQAITYPE_ADAPTERADDRESS,
                    pPrivateDriverData: (&raw mut address).cast(),
                    PrivateDriverDataSize: size_of_val(&address) as u32,
                })
                .0 >= 0
                && let Some(lib) = library.get_or_init(nvidia::Library::load)
            {
                let bus = format!(
                    "00000000:{:02X}:{:02X}.{}\0",
                    address.BusNumber, address.DeviceNumber, address.FunctionNumber
                );
                if let Ok(bus) = std::ffi::CStr::from_bytes_with_nul(bus.as_bytes()) {
                    lib.supplement(bus, &mut out);
                }
            }
        }
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: h });
    }
    (temp_c, out)
}

/// Optional driver sensors. Never search the current directory, PATH, or a user-supplied folder.
mod nvidia {
    use windows::{
        Win32::{
            Foundation::{FreeLibrary, HMODULE},
            System::LibraryLoader::*,
        },
        core::{s, w},
    };
    type Device = *mut std::ffi::c_void;
    type Init = unsafe extern "C" fn() -> i32;
    type Find = unsafe extern "C" fn(*const u8, *mut Device) -> i32;
    type Fan = unsafe extern "C" fn(Device, *mut u32) -> i32;
    type Sensor = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
    struct Module(HMODULE);
    impl Drop for Module {
        fn drop(&mut self) {
            // SAFETY: balances our LoadLibraryExW, after shutdown or on a partial load.
            unsafe {
                let _ = FreeLibrary(self.0);
            }
        }
    }
    pub struct Library {
        _module: Module,
        shutdown: Init,
        find: Find,
        fan: Fan,
        temperature: Sensor,
        clock: Sensor,
    }
    impl Drop for Library {
        fn drop(&mut self) {
            // SAFETY: one successful initialization, module still alive on the sampling worker.
            unsafe {
                (self.shutdown)();
            }
        }
    }
    impl Library {
        pub fn load() -> Option<Self> {
            // SAFETY: NVIDIA's Windows NVML C ABI. Use only the OS driver installation
            // in System32 and keep the module alive as long as the function pointers.
            unsafe {
                let module = Module(
                    LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?,
                );
                macro_rules! symbol {
                    ($name:literal,$signature:ty) => {
                        std::mem::transmute::<unsafe extern "system" fn() -> isize, $signature>(
                            GetProcAddress(module.0, s!($name))?,
                        )
                    };
                }
                let init = symbol!("nvmlInit_v2", Init);
                let shutdown = symbol!("nvmlShutdown", Init);
                let find = symbol!("nvmlDeviceGetHandleByPciBusId_v2", Find);
                let fan = symbol!("nvmlDeviceGetFanSpeed", Fan);
                let temperature = symbol!("nvmlDeviceGetTemperature", Sensor);
                let clock = symbol!("nvmlDeviceGetClockInfo", Sensor);
                if init() != 0 {
                    return None;
                }
                Some(Self {
                    _module: module,
                    shutdown,
                    find,
                    fan,
                    temperature,
                    clock,
                })
            }
        }
        pub fn supplement(&self, bus: &std::ffi::CStr, out: &mut Vec<(String, String)>) {
            let mut device = std::ptr::null_mut();
            let mut value = 0;
            // SAFETY: the bus ID is ASCII and NUL terminated. Only temperature and
            // clock selector zero (GPU temperature, graphics clock) and fan target are queried.
            unsafe {
                if (self.find)(bus.as_ptr().cast(), &mut device) != 0 || device.is_null() {
                    return;
                }
                if !out.iter().any(|(k, _)| k == "Fan") && (self.fan)(device, &mut value) == 0 {
                    out.push(("Fan".into(), format!("{value}% target")));
                }
                for (name, unit, read) in [
                    ("Temperature", "°C", self.temperature),
                    ("Clock", "MHz", self.clock),
                ] {
                    if !out.iter().any(|(k, _)| k == name) && read(device, 0, &mut value) == 0 {
                        out.push((name.into(), format!("{value} {unit}")));
                    }
                }
            }
        }
    }
}
