//! What the PC did since sign-in: `glaze-core` keeps the last hour (one point every five seconds)
//! and the last day (one-minute averages) in a small named memory section. Task Manager reads it,
//! so its graphs start at sign-in instead of when it opens. Only numbers and the names of disks
//! and network adapters; it's never written to disk and ends with Glaze.
//!
//! One writer, readers that copy it out: `turn` is odd while a point is being written.

use std::sync::atomic::{AtomicU32, Ordering, fence};
use std::ptr;

use anyhow::{Context, Result, ensure};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_BASIC_INFORMATION,
    MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
    VirtualQuery,
};
use windows::core::HSTRING;

/// Seconds between two points of the last hour.
pub const EVERY: u64 = 5;
const SECTION: &str = "Local\\glaze-usage";
const LAYOUT: u32 = 1;
const RECENT: usize = 720;
const MINUTES: usize = 1440;
const POINTS: usize = RECENT + MINUTES;
/// Bytes of a line's name, zero padded.
const NAME: usize = 64;
const MOST_LINES: usize = 1024;

// The section in 32-bit words: head, names, the time of every point, then each line's points.
// A point is stored as value + 1, so memory nobody wrote reads as "no value".
const HEAD: usize = 8;
const TURN: usize = 2;
const WRITTEN: [usize; 2] = [3, 4];
const fn times(lines: usize) -> usize {
    HEAD + lines * NAME / 4
}
const fn words(lines: usize) -> usize {
    times(lines) + POINTS + lines * POINTS
}

/// Points at one distance, oldest first. Every line has one value per time, -1 where it had none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Points {
    pub every: u64,
    pub at: Vec<u64>,
    pub lines: Vec<(String, Vec<f32>)>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub recent: Points,
    pub minutes: Points,
}

struct Section {
    handle: HANDLE,
    words: *mut u32,
}
impl Drop for Section {
    fn drop(&mut self) {
        // SAFETY: our own view and handle, both live until here.
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.words.cast() });
            let _ = CloseHandle(self.handle);
        }
    }
}
impl Section {
    fn map(handle: HANDLE, access: windows::Win32::System::Memory::FILE_MAP) -> Result<Self> {
        // SAFETY: a live section handle that this value owns from here on.
        let view = unsafe { MapViewOfFile(handle, access, 0, 0, 0) };
        if view.Value.is_null() {
            let error = windows::core::Error::from_thread();
            // SAFETY: as above; nothing else closes it.
            let _ = unsafe { CloseHandle(handle) };
            return Err(error.into());
        }
        Ok(Self { handle, words: view.Value.cast() })
    }
    /// How many words the view really holds, whatever its head says.
    fn len(&self) -> usize {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: asks about our own live view.
        unsafe { VirtualQuery(Some(self.words.cast()), &mut info, size_of_val(&info)) };
        info.RegionSize / 4
    }
    fn turn(&self) -> &AtomicU32 {
        // SAFETY: an aligned word inside the head of a live view.
        unsafe { AtomicU32::from_ptr(self.words.add(TURN)) }
    }
}

/// The one writer.
pub struct Book {
    section: Section,
    name: String,
    lines: usize,
    names: Vec<String>,
    written: [usize; 2],
    /// The minute being averaged, and each line's sum and count in it.
    minute: u64,
    sums: Vec<(f64, u32)>,
}
// SAFETY: the view belongs to this value alone and is only written through `&mut self`.
unsafe impl Send for Book {}

impl Book {
    /// Room for `lines` lines. Pages of lines and times not reached yet cost no memory in use.
    pub fn new(lines: usize) -> Result<Self> {
        Self::named(SECTION, lines)
    }
    fn named(name: &str, lines: usize) -> Result<Self> {
        let lines = lines.clamp(1, MOST_LINES);
        let size = words(lines) * 4;
        // SAFETY: a new page-file section with a valid name and size.
        let handle = unsafe {
            CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, size as u32, &HSTRING::from(name))
        }?;
        let section = Section::map(handle, FILE_MAP_WRITE)?;
        ensure!(section.len() >= words(lines), "an older usage record is still open");
        // SAFETY: the view holds that many words. Zero is "nothing written".
        unsafe {
            ptr::write_bytes(section.words, 0, words(lines));
            section.words.write(LAYOUT);
            section.words.add(1).write(lines as u32);
        }
        Ok(Self { section, name: name.into(), lines, names: vec![], written: [0; 2], minute: 0, sums: vec![] })
    }

    /// Adds the point of `at` (Unix seconds). A line with a new name starts here.
    pub fn add(&mut self, at: u64, values: &[(String, f64)]) {
        let turn = self.section.turn().load(Ordering::Relaxed) | 1;
        self.section.turn().store(turn, Ordering::Relaxed);
        fence(Ordering::Release);

        if self.minute != at / 60 {
            let averages: Vec<_> = self
                .sums
                .iter_mut()
                .map(|s| std::mem::take(s))
                .map(|(sum, n)| (n > 0).then(|| (sum / f64::from(n)) as f32))
                .collect();
            if averages.iter().any(Option::is_some) {
                self.write(1, self.minute * 60 + 30, &averages);
            }
            self.minute = at / 60;
        }
        let mut now = vec![None; self.names.len()];
        for (name, value) in values {
            let line = match self.names.iter().position(|n| n == name) {
                Some(line) => line,
                None if self.names.len() == self.lines || name.len() > NAME => continue,
                None => {
                    // SAFETY: the name's own zeroed bytes, inside the view.
                    unsafe {
                        let to = self.section.words.add(HEAD).cast::<u8>().add(self.names.len() * NAME);
                        ptr::copy_nonoverlapping(name.as_ptr(), to, name.len());
                    }
                    self.names.push(name.clone());
                    self.sums.push((0., 0));
                    now.push(None);
                    self.names.len() - 1
                }
            };
            now[line] = Some(*value as f32);
            self.sums[line].0 += value;
            self.sums[line].1 += 1;
        }
        self.write(0, at, &now);

        self.section.turn().store(turn.wrapping_add(1), Ordering::Release);
    }

    fn write(&mut self, ring: usize, at: u64, values: &[Option<f32>]) {
        let (first, size) = [(0, RECENT), (RECENT, MINUTES)][ring];
        let point = first + self.written[ring] % size;
        self.written[ring] += 1;
        // SAFETY: `point` < POINTS and every line < `lines`, so all of it is inside the view.
        unsafe {
            let times = self.section.words.add(times(self.lines));
            times.add(point).write(at as u32);
            for (line, value) in values.iter().enumerate() {
                let stored = value.map_or(0., |v| v.max(0.) + 1.);
                times.add(POINTS + line * POINTS + point).write(stored.to_bits());
            }
            self.section.words.add(WRITTEN[ring]).write(self.written[ring] as u32);
        }
    }

    /// Reads back what was written, as [`read`] does.
    pub fn read(&self) -> Option<Record> {
        read_named(&self.name)
    }
}

/// What the PC did since sign-in, or `None` while Glaze isn't running.
pub fn read() -> Option<Record> {
    read_named(SECTION)
}

fn read_named(name: &str) -> Option<Record> {
    (0..20).find_map(|_| copy(name).inspect_err(|e| log::debug!("usage record: {e:#}")).ok()?)
}

/// One consistent copy, or `None` while a point is being written.
fn copy(name: &str) -> Result<Option<Record>> {
    // SAFETY: opens for reading only.
    let section = Section::map(
        unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, &HSTRING::from(name)) }?,
        FILE_MAP_READ,
    )?;
    let len = section.len();
    ensure!(len > HEAD, "too small");
    let before = section.turn().load(Ordering::Acquire);
    // SAFETY: words inside the view. Another process may write meanwhile: every word is a valid
    // number, and `turn` tells whether the copy below is of one piece.
    let word = |i: usize| unsafe { section.words.add(i).read_volatile() };
    let lines = word(1) as usize;
    ensure!(word(0) == LAYOUT && lines <= MOST_LINES && words(lines) <= len, "not this layout");
    let words: Vec<u32> = (0..words(lines)).map(word).collect();
    fence(Ordering::Acquire);
    if before % 2 == 1 || section.turn().load(Ordering::Relaxed) != before {
        std::thread::yield_now();
        return Ok(None);
    }

    let bytes = |line: usize| -> Vec<u8> {
        words[HEAD + line * NAME / 4..][..NAME / 4].iter().flat_map(|w| w.to_ne_bytes()).take_while(|b| *b != 0).collect()
    };
    let names: Vec<String> = (0..lines)
        .map(|line| String::from_utf8(bytes(line)).context("name"))
        .take_while(|name| name.as_ref().is_ok_and(|n| !n.is_empty()))
        .collect::<Result<_>>()?;
    let all = times(lines);
    let points = |ring: usize| {
        let (first, size, every) = [(0, RECENT, EVERY), (RECENT, MINUTES, 60)][ring];
        let written = words[WRITTEN[ring]] as usize;
        // Newest first, and only what is older than the one after it: the clock can be set back.
        let mut order = vec![];
        let mut next = u32::MAX;
        for n in (written.saturating_sub(size)..written).rev() {
            let point = first + n % size;
            if words[all + point] < next {
                next = words[all + point];
                order.push(point);
            }
        }
        order.reverse();
        Points {
            every,
            at: order.iter().map(|&p| u64::from(words[all + p])).collect(),
            lines: names
                .iter()
                .enumerate()
                .map(|(line, name)| {
                    let value = |&p: &usize| f32::from_bits(words[all + POINTS + line * POINTS + p]) - 1.;
                    (name.clone(), order.iter().map(value).map(|v| if v.is_finite() { v } else { -1. }).collect())
                })
                .collect(),
        }
    };
    Ok(Some(Record { recent: points(0), minutes: points(1) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_sees_the_last_hour_the_minutes_and_lines_that_came_later() {
        let name = format!("Local\\glaze-usage-test-{}", std::process::id());
        assert!(read_named(&name).is_none());
        let mut book = Book::named(&name, 3).unwrap();
        let start = 1_800_000_000 / 60 * 60;
        // Two hours, so the ring of the last hour went round once. A disk arrives half way.
        for i in 0..1440 {
            let mut values = vec![("CPU".to_string(), (i % 12) as f64)];
            if i >= 720 {
                values.push(("Disk 1 (D:)".into(), 250e6));
            }
            values.push(("Memory".into(), 40.));
            if i >= 1000 {
                values.push(("No room".into(), 1.));
            }
            book.add(start + i * EVERY, &values);
        }
        let r = book.read().unwrap();
        assert_eq!(r.recent.at.len(), RECENT);
        assert_eq!(r.recent.at[0], start + 720 * EVERY);
        assert_eq!(*r.recent.at.last().unwrap(), start + 1439 * EVERY);
        let names: Vec<_> = r.recent.lines.iter().map(|l| l.0.as_str()).collect();
        assert_eq!(names, ["CPU", "Memory", "Disk 1 (D:)"]);
        assert_eq!(r.recent.lines[0].1[..3], [0., 1., 2.]);

        // Every finished minute, at its middle, with the mean of its twelve points.
        assert_eq!(r.minutes.at.len(), 119);
        assert_eq!(r.minutes.at[0], start + 30);
        assert!(r.minutes.lines[0].1.iter().all(|v| (*v - 5.5).abs() < 1e-4));
        assert_eq!(r.minutes.lines[2].1[59..61], [-1., 250e6]);
        drop(book);
        assert!(read_named(&name).is_none());
    }

    #[test]
    fn times_stay_in_order_when_the_clock_is_set_back() {
        let name = format!("Local\\glaze-usage-clock-{}", std::process::id());
        let mut book = Book::named(&name, 1).unwrap();
        for at in [100, 105, 110, 104, 109] {
            book.add(at, &[("CPU".into(), at as f64)]);
        }
        let r = book.read().unwrap();
        assert_eq!(r.recent.at, [100, 104, 109]);
        assert_eq!(r.recent.lines[0].1, [100., 104., 109.]);
    }
}
