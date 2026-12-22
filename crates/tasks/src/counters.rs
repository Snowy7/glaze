//! One PDH query shared by the device graphs and the process GPU column.
use crate::sample::{Device, Kind, Owned, Sample};
use std::collections::{BTreeMap, HashMap};
use windows::{
    Win32::{
        Storage::FileSystem::*,
        System::{IO::DeviceIoControl, Ioctl::*, Performance::*},
    },
    core::HSTRING,
};

const PATHS: [&str; 15] = [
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
];

pub struct Counters {
    query: PDH_HQUERY,
    counters: [PDH_HCOUNTER; PATHS.len()],
    disk_types: HashMap<String, String>,
    buffer: Vec<u64>,
    nvml: std::cell::OnceCell<Option<nvidia::Library>>,
}

impl Default for Counters {
    fn default() -> Self {
        let mut q = Self {
            query: Default::default(),
            counters: Default::default(),
            disk_types: Default::default(),
            buffer: vec![],
            nvml: Default::default(),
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
    fn values(&mut self, i: usize, mut add: impl FnMut(&str, f64)) {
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
                if let Ok(name) = item.szName.to_string()
                    && n.is_finite()
                {
                    add(&name, n.max(0.));
                }
            }
        }
    }
    pub fn update(&mut self, s: &mut Sample, selected_gpu: Option<usize>) {
        if selected_gpu.is_none() {
            self.nvml.take();
        }
        // SAFETY: the worker owns this live query.
        if self.query.0.is_null() || unsafe { PdhCollectQueryData(self.query) } != 0 {
            return;
        }
        self.values(0, |name, v| {
            if !name.contains("_Total") {
                s.cores.push(v.min(100.))
            }
        });
        self.values(1, |_, v| s.speed = v);

        let mut pages = [None; 4];
        for (i, out) in pages.iter_mut().enumerate() {
            // Single-instance counters have no instance string.
            let mut data = PDH_FMT_COUNTERVALUE::default();
            let h = self.counters[i + 11];
            // SAFETY: formatted data stays local.
            if !h.0.is_null()
                && unsafe { PdhGetFormattedCounterValue(h, PDH_FMT_DOUBLE, None, &mut data) } == 0
                && data.CStatus <= 1
            {
                // SAFETY: requested PDH_FMT_DOUBLE.
                *out = Some(unsafe { data.Anonymous.doubleValue } as u64);
            }
        }
        s.modified = pages[0];
        s.standby = pages[1..]
            .iter()
            .copied()
            .sum::<Option<u64>>()
            .map(|n| n.min(s.free));
        let mut disk = BTreeMap::new();
        for i in 7..9 {
            self.values(i, |name, v| {
                disk.entry(name.to_string()).or_insert([None; 2])[i - 7] = Some(v);
            });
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
            for (name, [read, write]) in rates {
                let mut volumes = vec![];
                let mut facts = vec![];
                let (name, model) = if kind == Kind::Disk {
                    if let Some([idle, delay]) = disk.get(&name) {
                        if let Some(v) = idle {
                            facts.push((
                                "Active".into(),
                                format!("{:.1}%", (100. - v).clamp(0., 100.)),
                            ))
                        }
                        if let Some(v) = delay {
                            facts.push(("Response".into(), format!("{:.2} ms", v * 1000.)))
                        }
                    }
                    for drive in name
                        .split_whitespace()
                        .skip(1)
                        .filter(|d| d.len() == 2 && d.ends_with(':'))
                    {
                        let root = format!(r"{drive}\");
                        let mut free = 0;
                        // SAFETY: query only mounted volumes advertised by this physical disk.
                        if unsafe {
                            GetDiskFreeSpaceExW(&HSTRING::from(&root), Some(&mut free), None, None)
                        }
                        .is_ok()
                        {
                            volumes.push((root, free));
                        }
                    }
                    let ty = self
                        .disk_types
                        .entry(name.clone())
                        .or_insert_with(|| disk_type(&name).unwrap_or("Physical disk").into());
                    (format!("Disk {name}"), ty.clone())
                } else {
                    (name, "Network adapter".to_string())
                };
                s.devices.push(Device {
                    kind,
                    facts,
                    volumes,
                    name,
                    model,
                    value: read + write,
                    read,
                    write,
                });
            }
        }
        // The busiest engine, rather than adding percentages of independent engines.
        let mut engines = BTreeMap::<String, f64>::new();
        let mut gpu = HashMap::<u32, f64>::new();
        self.values(6, |name, v| {
            if let Some((pid, engine)) = name
                .strip_prefix("pid_")
                .and_then(|n| n.split_once("_luid_"))
                && let Ok(pid) = pid.parse::<u32>()
            {
                let cur = gpu.entry(pid).or_default();
                *cur = cur.max(v);
                *engines.entry(engine.into()).or_default() += v;
            }
        });
        if !engines.is_empty() && s.cpu.is_some() {
            let mut adapters = BTreeMap::<String, Vec<(String, f64)>>::new();
            let mut memory = BTreeMap::new();
            for i in 9..11 {
                self.values(i, |name, v| {
                    memory
                        .entry(name.trim_start_matches("luid_").to_string())
                        .or_insert([None; 2])[i - 9] = Some(v as u64);
                });
            }
            for (engine, v) in engines {
                if let Some((id, kind)) = engine.split_once("_eng_") {
                    let label = kind.replace("_engtype_", " · ");
                    adapters
                        .entry(id.into())
                        .or_default()
                        .push((label, v.min(100.)));
                }
            }
            for p in &mut s.tasks {
                p.usage.gpu = Some(gpu.get(&p.id.0).copied().unwrap_or(0.).min(100.));
            }
            for (i, (id, engines)) in adapters.into_iter().enumerate() {
                let value = engines.iter().map(|(_, v)| *v).fold(0., f64::max);
                let mut facts = driver_data(&id, (selected_gpu == Some(i)).then_some(&self.nvml));
                if let Some(mem) = memory.get(&id) {
                    for (k, n) in ["Dedicated", "Shared"].into_iter().zip(mem) {
                        if let Some(n) = n {
                            facts.push((k.into(), glaze_app::files::size(*n)));
                        }
                    }
                }
                facts.extend(
                    engines
                        .into_iter()
                        .map(|(name, v)| (name, format!("{v:.1}%"))),
                );
                s.devices.push(Device {
                    kind: Kind::Gpu,
                    facts,
                    volumes: vec![],
                    name: format!("GPU {i}"),
                    model: "Busiest engine".into(),
                    value: value.min(100.),
                    read: 0.,
                    write: 0.,
                });
            }
        }
    }
}

fn disk_type(name: &str) -> Option<&'static str> {
    let id = name.split_whitespace().next()?.parse::<u32>().ok()?;
    let q = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut reply = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    // SAFETY: metadata-only handle and a synchronous property query with local structures.
    unsafe {
        let file = Owned(
            CreateFileW(
                &HSTRING::from(format!(r"\\.\PhysicalDrive{id}")),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                Default::default(),
                None,
            )
            .ok()?,
        );
        DeviceIoControl(
            file.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const q).cast()),
            size_of_val(&q) as u32,
            Some((&raw mut reply).cast()),
            size_of_val(&reply) as u32,
            Some(&mut 0),
            None,
        )
        .ok()?;
    }
    Some(if reply.IncursSeekPenalty {
        "HDD"
    } else {
        "SSD"
    })
}

// Match PDH's adapter LUID, even when integrated and discrete GPUs swap order.
fn driver_data(
    id: &str,
    nvml: Option<&std::cell::OnceCell<Option<nvidia::Library>>>,
) -> Vec<(String, String)> {
    use windows::{Wdk::Graphics::Direct3D::*, Win32::Foundation::LUID};
    let mut out = vec![];
    let Some((luid, physical)) = id.split_once("_phys_") else {
        return out;
    };
    let Some((hi, lo)) = luid.split_once('_') else {
        return out;
    };
    let hex = |v: &str| u32::from_str_radix(v.trim_start_matches("0x"), 16);
    let (Ok(high), Ok(low), Ok(index)) = (hex(hi), hex(lo), physical.parse::<u32>()) else {
        return out;
    };
    let mut open = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: LUID {
            HighPart: high as i32,
            LowPart: low,
        },
        hAdapter: 0,
    };
    // SAFETY: these are synchronous read-only driver queries into the matching SDK records.
    unsafe {
        if D3DKMTOpenAdapterFromLuid(&mut open).0 < 0 {
            return out;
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
                out.push((
                    "Temperature".into(),
                    format!("{:.0} °C", adapter.Temperature as f64 / 10.),
                ))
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
    out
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
