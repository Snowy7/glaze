//! Pictures from one program to another on this PC, as they are drawn: Studio's wallpaper editor
//! shows what its preview engine renders, without files or compression in between.
//!
//! One writer and one reader share a named section with two pictures in it. The writer fills the
//! one that isn't current and then says so, so the reader always has a whole picture to copy. A
//! copy that took so long that the writer came round again is thrown away.

use std::sync::atomic::{AtomicU32, Ordering, fence};

use anyhow::{Result, ensure};
use windows::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MapViewOfFile, PAGE_READWRITE,
};
use windows::core::HSTRING;

use crate::{Handle, Section};

/// Pixels start here; the count of finished pictures comes first.
const PIXELS: usize = 64;

/// Either end of the channel. Both open it with the same name and size.
pub struct Frames {
    section: Section,
    bytes: usize,
    seen: u32,
}

impl Frames {
    /// `size` in pixels, four bytes each (BGRA, rows tightly packed).
    pub fn open(name: &str, size: (u32, u32)) -> Result<Self> {
        let bytes = size.0 as usize * size.1 as usize * 4;
        ensure!(bytes > 0 && bytes <= 64 << 20, "a {}x{} preview", size.0, size.1);
        let total = PIXELS + bytes * 2;
        // SAFETY: a page-file mapping starts zeroed and stays mapped until `Section` drops.
        unsafe {
            let mapping = Handle(CreateFileMappingW(
                INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, total as u32, &HSTRING::from(name),
            )?);
            // Mapping `total` bytes fails when the section exists with a smaller size.
            let view = MapViewOfFile(mapping.0, FILE_MAP_ALL_ACCESS, 0, 0, total);
            ensure!(!view.Value.is_null(), "MapViewOfFile: {}", windows::core::Error::from_thread());
            Ok(Self { section: Section { view, _mapping: mapping }, bytes, seen: 0 })
        }
    }

    fn count(&self) -> &AtomicU32 {
        // SAFETY: the mapping is aligned, zeroed at creation and outlives `self`.
        unsafe { &*self.section.view.Value.cast::<AtomicU32>() }
    }

    fn picture(&self, count: u32) -> *mut u8 {
        // SAFETY: both pictures lie inside the mapping `open` sized for them.
        unsafe { self.section.view.Value.cast::<u8>().add(PIXELS + (count as usize % 2) * self.bytes) }
    }

    /// Fills the next picture and makes it the current one.
    pub fn write(&mut self, fill: impl FnOnce(&mut [u8])) {
        let next = self.count().load(Ordering::Relaxed).wrapping_add(1);
        // SAFETY: only this writer touches the picture that isn't current. A reader still copying
        // it from two pictures ago throws that copy away.
        fill(unsafe { std::slice::from_raw_parts_mut(self.picture(next), self.bytes) });
        self.count().store(next, Ordering::Release);
    }

    /// The current picture's pixels, if there is one this reader hasn't had.
    pub fn read(&mut self) -> Option<Vec<u8>> {
        let count = self.count().load(Ordering::Acquire);
        if count == self.seen {
            return None;
        }
        let mut pixels = Vec::with_capacity(self.bytes);
        // SAFETY: `bytes` readable bytes, copied raw; the check below refuses a torn copy.
        unsafe {
            std::ptr::copy_nonoverlapping(self.picture(count), pixels.as_mut_ptr(), self.bytes);
            pixels.set_len(self.bytes);
        }
        fence(Ordering::Acquire);
        if self.count().load(Ordering::Relaxed) != count {
            return None; // A newer one is there; the next read has it.
        }
        self.seen = count;
        Some(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_gets_each_finished_picture_once_and_never_a_torn_one() {
        let name = format!("Local\\glaze.frames-test.{}", std::process::id());
        let (mut writer, mut reader) = (Frames::open(&name, (64, 32)).unwrap(), Frames::open(&name, (64, 32)).unwrap());
        assert!(reader.read().is_none());
        writer.write(|out| out.fill(7));
        assert!(reader.read().unwrap().iter().all(|&b| b == 7));
        assert!(reader.read().is_none(), "the same picture is not new");
        let other = name.clone();
        let thread = std::thread::spawn(move || {
            let mut writer = Frames::open(&other, (64, 32)).unwrap();
            for n in 0..2000u32 {
                writer.write(|out| out.fill(n as u8));
            }
        });
        let mut seen = 0;
        while !thread.is_finished() {
            if let Some(picture) = reader.read() {
                assert!(picture.iter().all(|b| *b == picture[0]));
                seen += 1;
            }
        }
        thread.join().unwrap();
        assert!(seen > 0 || reader.read().is_some());
        assert!(Frames::open(&name, (640, 320)).is_err(), "another size needs another name");
    }
}
