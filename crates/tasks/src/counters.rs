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

const PATHS: [&str; 7] = [
    r"\Processor Information(*)\% Processor Time",
    r"\Processor Information(_Total)\Processor Frequency",
    r"\PhysicalDisk(*)\Disk Read Bytes/sec",
    r"\PhysicalDisk(*)\Disk Write Bytes/sec",
    r"\Network Interface(*)\Bytes Received/sec",
    r"\Network Interface(*)\Bytes Sent/sec",
    r"\GPU Engine(*)\Utilization Percentage",
];

pub struct Counters {
    query: PDH_HQUERY,
    counters: [PDH_HCOUNTER; PATHS.len()],
    disk_types: HashMap<String, String>,
    buffer: Vec<u64>,
}

impl Default for Counters {
    fn default() -> Self {
        let mut q = Self {
            query: Default::default(),
            counters: Default::default(),
            disk_types: Default::default(),
            buffer: vec![],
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
    pub fn update(&mut self, s: &mut Sample) {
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
                let (name, model) = if kind == Kind::Disk {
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
            let mut adapters = BTreeMap::<String, f64>::new();
            for (engine, v) in engines {
                if let Some((id, _)) = engine.split_once("_eng_") {
                    let cur = adapters.entry(id.into()).or_default();
                    *cur = cur.max(v);
                }
            }
            for p in &mut s.tasks {
                p.usage.gpu = Some(gpu.get(&p.id.0).copied().unwrap_or(0.).min(100.));
            }
            for (i, value) in adapters.into_values().enumerate() {
                s.devices.push(Device {
                    kind: Kind::Gpu,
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
