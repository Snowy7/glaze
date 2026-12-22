use anyhow::{Context, Result, ensure};
use windows::Win32::{
    Foundation::HGLOBAL,
    System::{DataExchange::*, Memory::*, Ole::OleGetClipboard},
};

fn png() -> u32 {
    // SAFETY: the format name is a static wide string.
    unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) }
}

pub fn sequence() -> Option<u32> {
    // SAFETY: format queries don't request delayed rendering.
    unsafe {
        (IsClipboardFormatAvailable(png()).is_ok() || IsClipboardFormatAvailable(8).is_ok())
            .then(|| GetClipboardSequenceNumber())
    }
}

struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: paired with OpenClipboard on this thread.
        let _ = unsafe { CloseClipboard() };
    }
}

fn read(format: u32, limit: usize) -> Result<Vec<u8>> {
    // SAFETY: all requested formats use global memory. Keep the clipboard open and
    // copy no more than the allocation before releasing the lock.
    unsafe {
        let h = HGLOBAL(GetClipboardData(format)?.0);
        let n = GlobalSize(h);
        ensure!(n > 0 && n <= limit, "Clipboard contents too large");
        let data = GlobalLock(h).cast::<u8>();
        ensure!(!data.is_null(), "Couldn’t read the clipboard");
        let bytes = std::slice::from_raw_parts(data, n).to_vec();
        let _ = GlobalUnlock(h);
        Ok(bytes)
    }
}

pub fn path() -> Result<String> {
    // SAFETY: this worker has initialized OLE. Only copy names from the data object.
    if let Ok(data) = unsafe { OleGetClipboard() }
        && let Ok(paths) = crate::transfer::files(&data)
        && let Some(path) = paths.into_iter().next()
    {
        return Ok(path);
    }
    // SAFETY: the guard closes the clipboard on every return.
    unsafe { OpenClipboard(None)? };
    let _open = Open;
    let text: Vec<_> = read(13, 131072)?
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .take_while(|&c| c != 0)
        .collect();
    let path = String::from_utf16(&text)?
        .trim()
        .trim_matches('"')
        .to_owned();
    ensure!(
        std::path::Path::new(&path).is_absolute(),
        "Copy a file or its path first"
    );
    Ok(path)
}

fn image(expected: Option<u32>) -> Result<glaze_ui::Image> {
    // SAFETY: the guard closes the clipboard before any decoding or file work.
    unsafe { OpenClipboard(None)? };
    let open = Open;
    ensure!(
        expected.is_some() && expected == sequence(),
        "The clipboard changed. Refresh and try again."
    );
    let bytes = if let Ok(bytes) = read(png(), 128 << 20) {
        bytes
    } else {
        // Windows supplies CF_DIB without the BMP file header.
        let dib = read(8, 128 << 20)?;
        ensure!(dib.len() >= 40, "Incomplete picture");
        let word = |i| u32::from_le_bytes([dib[i], dib[i + 1], dib[i + 2], dib[i + 3]]);
        let header = word(0);
        ensure!(matches!(header, 40 | 108 | 124), "Unknown picture format");
        let palette = match (word(32), dib[14]) {
            (0, bits @ 1..=8) => 1 << bits,
            (n, _) => n.min(256),
        };
        let offset = 14 + header + 4 * palette + if header == 40 && word(16) == 3 { 12 } else { 0 };
        let mut bmp = b"BM".to_vec();
        bmp.extend((dib.len() as u32 + 14).to_le_bytes());
        bmp.extend([0; 4]);
        bmp.extend(offset.to_le_bytes());
        bmp.extend(dib);
        bmp
    };
    drop(open);
    glaze_app::picture::read(&bytes[..])
}

pub fn thumbnail(side: u32) -> Result<std::sync::Arc<glaze_ui::Image>> {
    let picture = image(sequence())?;
    Ok(std::sync::Arc::new(glaze_app::picture::fitted(
        picture, side, side,
    )))
}

pub fn save(expected: Option<u32>) -> Result<String> {
    use glaze_app::picture;
    use std::io::Write;
    let bytes = picture::encode(&image(expected)?, picture::Format::Png)?;
    let dir = std::env::temp_dir().join("Glaze");
    std::fs::create_dir_all(&dir)?;
    // SAFETY: COM returns a new identifier by value.
    let path = dir.join(format!("Copied picture {:?}.png", unsafe {
        windows::Win32::System::Com::CoCreateGuid()
    }?));
    std::fs::File::create_new(&path)?.write_all(&bytes)?;
    Ok(path.to_str().context("Invalid temporary folder")?.into())
}
