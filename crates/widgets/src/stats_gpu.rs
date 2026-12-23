//! How busy the graphics card's engines are, from Windows' "GPU Engine" counters. They are read
//! straight from their provider: PDH would first load the names and help texts of every counter
//! on the PC, 5 MB that stay for as long as the meter is shown.
use std::collections::HashMap;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Performance::{
    PERF_COUNTER_IDENTIFIER, PERF_DATA_HEADER, PERF_MULTIPLE_INSTANCES, PerfAddCounters,
    PerfCloseQueryHandle, PerfOpenQueryHandle, PerfQueryCounterData, PerfCounterDataType,
};
use windows::core::{GUID, PCWSTR};

/// "GPU Engine", and its counter "Utilization Percentage": busy time in units of 100 ns.
const GPU_ENGINE: GUID = GUID::from_u128(0x978c167d_4764_4d9c_9824_14747351dc81);
const BUSY: u32 = 2;
/// `PERF_WILDCARD_COUNTER`: every instance, with the name `*`.
const EVERY: u32 = u32::MAX;
const NOT_ENOUGH_MEMORY: u32 = 8;

/// One process on one engine, by the hash of its name (`pid_4_luid_0x..._phys_0_eng_0_engtype_3D`).
struct Row {
    name: u64,
    engine: Option<usize>,
    busy: i64,
}

#[derive(Default)]
struct Values {
    rows: Vec<Row>,
    /// The last rows' memory, for the next ones.
    spare: Vec<Row>,
    at: i64,
    engines: HashMap<u64, usize>,
    totals: Vec<f64>,
}

impl Values {
    /// The busiest engine since the last update, in percent.
    fn update<'a>(&mut self, readings: impl Iterator<Item = (&'a [u16], i64)>, at: i64) -> f64 {
        let hash = |text: &[u16]| BuildHasherDefault::<DefaultHasher>::default().hash_one(text);
        const LUID: [u16; 5] = [108, 117, 105, 100, 95];
        let elapsed = at - self.at;
        let mut moved: Option<HashMap<u64, usize>> = None;
        let mut rows = std::mem::take(&mut self.spare);
        rows.clear();
        self.totals.fill(0.0);
        for (name, busy) in readings {
            let id = hash(name);
            // Nearly always in its place; a process that came or went moves the ones after it.
            let last = Some(rows.len()).filter(|&i| self.rows.get(i).is_some_and(|row| row.name == id)).or_else(|| {
                moved.get_or_insert_with(|| self.rows.iter().enumerate().map(|(i, row)| (row.name, i)).collect()).get(&id).copied()
            });
            let engine = match last {
                Some(i) => self.rows[i].engine,
                None => name.windows(LUID.len()).position(|part| part == LUID).map(|from| {
                    *self.engines.entry(hash(&name[from..])).or_insert_with(|| {
                        self.totals.push(0.0);
                        self.totals.len() - 1
                    })
                }),
            };
            if let (Some(i), Some(engine)) = (last, engine)
                && elapsed > 0
            {
                let busy = (busy - self.rows[i].busy).max(0);
                self.totals[engine] += (100.0 * busy as f64 / elapsed as f64).min(100.0);
            }
            rows.push(Row { name: id, engine, busy });
        }
        self.spare = std::mem::replace(&mut self.rows, rows);
        self.at = at;
        self.totals.iter().copied().fold(0.0, f64::max).min(100.0)
    }
}

/// How busy the graphics card is: the busiest of its engines, in percent.
pub struct GpuCounters {
    query: HANDLE,
    /// `u64` for the alignment of what Windows writes in it.
    buffer: Vec<u64>,
    values: Values,
}

impl GpuCounters {
    pub fn open() -> Option<Self> {
        #[repr(C)]
        struct Wanted {
            counter: PERF_COUNTER_IDENTIFIER,
            instance: [u16; 4],
        }
        let mut wanted = Wanted {
            counter: PERF_COUNTER_IDENTIFIER {
                CounterSetGuid: GPU_ENGINE,
                Size: size_of::<Wanted>() as u32,
                CounterId: BUSY,
                InstanceId: EVERY,
                ..Default::default()
            },
            instance: [u16::from(b'*'), 0, 0, 0],
        };
        let mut query = HANDLE::default();
        // SAFETY: a valid out-pointer; the request holds the instance's name its size says it does.
        let added = unsafe {
            if PerfOpenQueryHandle(PCWSTR::null(), &mut query) != 0 {
                return None;
            }
            PerfAddCounters(query, (&raw mut wanted).cast(), size_of::<Wanted>() as u32)
        };
        let mut counters = Self { query, buffer: Vec::new(), values: Values::default() };
        if added != 0 || wanted.counter.Status != 0 {
            return None;
        }
        counters.read()?;
        Some(counters)
    }

    /// The load since the last call.
    pub fn read(&mut self) -> Option<f64> {
        loop {
            let bytes = (self.buffer.len() * 8) as u32;
            let mut needed = 0;
            // SAFETY: the buffer holds the length passed with it.
            let status = unsafe {
                PerfQueryCounterData(self.query, (bytes > 0).then_some(self.buffer.as_mut_ptr().cast()), bytes, &mut needed)
            };
            match status {
                0 => break,
                // Programs come and go between the two calls: leave room for a few more.
                NOT_ENOUGH_MEMORY if needed > bytes => self.buffer.resize((needed as usize + needed as usize / 8).div_ceil(8), 0),
                _ => return None,
            }
        }
        let (at, instances) = instances(bytes_of(&self.buffer))?;
        Some(self.values.update(instances, at))
    }
}

impl Drop for GpuCounters {
    fn drop(&mut self) {
        // SAFETY: this object owns the query.
        unsafe { PerfCloseQueryHandle(self.query) };
    }
}

fn bytes_of(words: &[u64]) -> &[u8] {
    // SAFETY: any initialized memory reads as bytes.
    unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), size_of_val(words)) }
}

/// The time (in 100 ns) and the instances, with their names, of the one counter in `data`.
///
/// The header is followed by the counter's own (status, type, size, reserved) and by the
/// instances: size and count of them all, then for each its size, id and name, padded to 8
/// bytes, and its value behind the value's length and padded size.
fn instances(data: &[u8]) -> Option<(i64, impl Iterator<Item = (&[u16], i64)>)> {
    let word = |data: &[u8], at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let long = |data: &[u8], at: usize| Some(i64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?));
    let at = long(data, std::mem::offset_of!(PERF_DATA_HEADER, PerfTime100NSec))?;
    let counter = data.get(size_of::<PERF_DATA_HEADER>()..)?;
    if word(counter, 0)? != 0 || PerfCounterDataType(word(counter, 4)? as i32) != PERF_MULTIPLE_INSTANCES {
        return None;
    }
    let mut left = word(counter, 20)?;
    let mut rest = counter.get(24..)?;
    let next = move || {
        left = left.checked_sub(1)?;
        let named = word(rest, 0)? as usize;
        // SAFETY: names are aligned UTF-16 inside the bytes just checked; any bits are valid.
        let name = unsafe { rest.get(8..named)?.align_to::<u16>() }.1;
        let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
        let value = rest.get(named..)?;
        let busy = if word(value, 0)? == 8 { long(value, 8)? } else { i64::from(word(value, 8)?) };
        rest = value.get(word(value, 4)? as usize..)?;
        Some((name, busy))
    };
    Some((at, std::iter::from_fn(next)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processes_keep_their_times_when_others_come_and_go() {
        let names: Vec<Vec<u16>> = ["pid_1_luid_A_eng_0", "pid_2_luid_A_eng_0", "pid_3_luid_B_eng_0"]
            .map(|name| name.encode_utf16().collect())
            .into();
        let mut state = Values::default();
        let mut update = |at, readings: &[(usize, i64)]| state.update(readings.iter().map(|&(i, busy)| (&names[i][..], busy)), at);
        assert_eq!(update(100, &[(0, 10), (1, 20)]), 0.0, "nothing to compare with yet");
        assert_eq!(update(200, &[(1, 40), (0, 20)]), 30.0, "both on one engine, in another order");
        assert_eq!(update(300, &[(2, 900), (0, 30)]), 10.0, "a new one counts from its first reading on");
        assert_eq!(update(400, &[(0, 1), (2, 920)]), 20.0, "a time that went back is no load");
        assert_eq!(update(400, &[(0, 2)]), 0.0, "no time passed");
    }

    #[test]
    #[ignore = "compares real GPU reads with Windows' own reader"]
    fn rates_match_windows_own_reader() {
        use windows::Win32::System::Performance::*;
        use windows::core::w;
        let (mut query, mut counter) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
        let mut counters = GpuCounters::open().expect("GPU Engine counters");
        // SAFETY: valid out-pointers, and Windows' size-then-fill pattern below.
        unsafe {
            assert_eq!(PdhOpenQueryW(PCWSTR::null(), 0, &mut query), 0);
            assert_eq!(PdhAddEnglishCounterW(query, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut counter), 0);
            PdhCollectQueryData(query);
        }
        counters.read();
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let ours = counters.read().unwrap();
            let (mut bytes, mut count) = (0, 0);
            // SAFETY: as above.
            let theirs = unsafe {
                PdhCollectQueryData(query);
                PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None);
                let mut data = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>())];
                assert_eq!(PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, Some(data.as_mut_ptr())), 0);
                let values: Vec<_> = data[..count as usize]
                    .iter()
                    .filter(|item| item.FmtValue.CStatus <= 1)
                    .map(|item| (item.szName.to_string().unwrap(), item.FmtValue.Anonymous.doubleValue))
                    .collect();
                super::super::busiest_engine(values.iter().map(|(name, value)| (name.as_str(), *value))).unwrap().min(100.0)
            };
            println!("ours {ours:.3} theirs {theirs:.3}, {count} instances");
            assert!((ours - theirs).abs() < 3.0);
        }
    }
}
