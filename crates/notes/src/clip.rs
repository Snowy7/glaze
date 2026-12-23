//! What can be pasted into a note: words, a web page's formatting as Markdown, a picture.
use crate::{
    block::{self, Kind, Style},
    html,
};
use windows::{
    Win32::{
        Foundation::{HGLOBAL, HWND},
        System::{
            DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_DIB, CF_UNICODETEXT},
        },
    },
    core::w,
};

pub enum Clip {
    Text(String),
    /// Words with a meaning in their formatting, and the words alone.
    Markdown(String, String),
    /// The bytes of a picture file.
    Picture(Vec<u8>),
}

pub fn read(owner: HWND) -> Option<Clip> {
    // SAFETY: registering names; the clipboard is closed on every path below.
    let (page, png) = unsafe {
        let names = (RegisterClipboardFormatW(w!("HTML Format")), RegisterClipboardFormatW(w!("PNG")));
        let mut open = OpenClipboard(Some(owner));
        for _ in 0..5 {
            if open.is_ok() {
                break;
            }
            // Another app is using it, for a moment.
            std::thread::sleep(std::time::Duration::from_millis(15));
            open = OpenClipboard(Some(owner));
        }
        open.ok()?;
        names
    };
    let text = bytes(CF_UNICODETEXT.0.into()).map(|b| {
        let wide: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        String::from_utf16_lossy(&wide).replace("\r\n", "\n").replace('\r', "\n")
    });
    let page = bytes(page);
    let picture = if text.is_some() { None } else { bytes(png).or_else(|| bytes(CF_DIB.0.into()).and_then(bitmap)) };
    // SAFETY: opened above, on this thread.
    let _ = unsafe { CloseClipboard() };
    let Some(text) = text else { return picture.map(Clip::Picture) };
    let formatted = page.and_then(|p| formatted(&String::from_utf8_lossy(&p)));
    Some(match formatted {
        Some(formatted) => Clip::Markdown(formatted, text),
        None => Clip::Text(text),
    })
}
/// One format's bytes, while the clipboard is open.
fn bytes(format: u32) -> Option<Vec<u8>> {
    // SAFETY: Windows owns the memory; it is copied within its size while locked.
    unsafe {
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let (at, size) = (GlobalLock(memory), GlobalSize(memory));
        if at.is_null() || size > 256 << 20 {
            return None;
        }
        let bytes = std::slice::from_raw_parts(at.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(memory);
        Some(bytes)
    }
}
/// A device-independent bitmap as the file it would be.
fn bitmap(dib: Vec<u8>) -> Option<Vec<u8>> {
    let word = |at: usize| dib.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let head = word(0)?;
    let depth = word(12)? >> 16;
    // Three colour masks follow the short header of some.
    let masks = if head == 40 && word(16)? == 3 { 12 } else { 0 };
    let used = word(32)?;
    let colors = if used > 0 { used } else if depth <= 8 { 1 << depth } else { 0 };
    let mut file = b"BM".to_vec();
    file.extend((dib.len() as u32 + 14).to_le_bytes());
    file.extend([0; 4]);
    file.extend((14 + head + masks + colors.checked_mul(4)?).to_le_bytes());
    file.extend(dib);
    Some(file)
}

/// The part of a web page that was copied, as Markdown, when its formatting says something.
fn formatted(page: &str) -> Option<String> {
    let start = page.find("<!--StartFragment-->")? + 20;
    let part = &page[start..page.rfind("<!--EndFragment-->").unwrap_or(page.len()).max(start)];
    let blocks = html::read(part).b.blocks;
    let plain = blocks.iter().all(|b| {
        b.depth == 0 && b.quote == 0 && matches!(&b.kind, Kind::Text(s) if s.iter().all(|s| s.style == Style::default()))
    });
    (!plain).then(|| block::markdown(&blocks, str::to_owned).trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formatting_is_kept_only_when_there_is_some() {
        let page = |s: &str| format!("Version:0.9\r\n<html><body><!--StartFragment-->{s}<!--EndFragment--></body></html>");
        assert_eq!(formatted(&page("<span style='color:red'>let a = 1;</span>")), None);
        assert_eq!(
            formatted(&page("<p>See <a href='https://a.b'>this</a></p><ul><li>one<li><b>two</b></ul>")).unwrap(),
            "See [this](<https://a.b>)\n\n- one\n- **two**"
        );
    }
    #[test]
    fn a_copied_bitmap_becomes_a_picture_file() {
        let mut dib = Vec::new();
        dib.extend(40u32.to_le_bytes());
        dib.extend([2i32, 1].iter().flat_map(|v| v.to_le_bytes()));
        dib.extend([1u16, 32].iter().flat_map(|v| v.to_le_bytes()));
        dib.extend([0u8; 24]);
        dib.extend([1, 2, 3, 0, 4, 5, 6, 0]);
        let image = glaze_app::picture::read(&bitmap(dib).unwrap()[..]).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.pixels[..3], [1, 2, 3]);
    }
}
