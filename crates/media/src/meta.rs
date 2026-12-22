//! Read-only media metadata and cover art extraction: Windows Shell property store for tags
//! plus direct ID3v2 / MP4 / FLAC embedded artwork parsing (WIC-decoded), with Shell thumbnail
//! fallback. Never writes to the media file.
use crate::probe::{self, Kind};
use glaze_app::{glaze_ui::Image, picture};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        System::Com::{
            COINIT_MULTITHREADED, CoInitializeEx,
            StructuredStorage::{
                PROPVARIANT, PropVariantToStringAlloc, PropVariantToUInt32, PropVariantToUInt64,
            },
        },
        UI::Shell::PropertiesSystem::{
            GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreFromParsingName,
        },
    },
    core::{GUID, HSTRING},
};

/// Maximum cover art blob size we keep in memory (both for decoding and SMTC thumbnail).
const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;
const MAX_COVER_SIDE: u32 = 512;

/// Metadata read for one media file on a worker thread.
#[derive(Debug, Default)]
pub struct MediaMeta {
    pub title: Option<String>,
    pub year: u32,
    pub genre: String,
    pub number: u32,
    pub lyrics: String,
    pub gain: f32,
    pub backdrop: Option<Arc<Image>>,
    pub chapters: Vec<(f64, String)>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<f64>,
    pub dimensions: Option<(u32, u32)>,
    pub rotation: u16,
    pub hdr: bool,
    pub format_detail: Option<String>,
    pub cover: Option<Arc<Image>>,
    pub cover_bytes: Option<Vec<u8>>,
}

// Standard Windows Shell property keys (from propkey.h).
const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xF29F85E0_4FF9_1068_AB91_08002B27B3D9),
    pid: 2,
};
const PKEY_MUSIC_ARTIST: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x56A3372E_CE9C_11D2_9F0E_006097C686F6),
    pid: 2,
};
const PKEY_MUSIC_ALBUM_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x56A3372E_CE9C_11D2_9F0E_006097C686F6),
    pid: 4,
};
const PKEY_MEDIA_DURATION: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x64440490_4C8B_11D1_8B70_080036B11A03),
    pid: 3,
};
const PKEY_VIDEO_FRAME_WIDTH: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x64440491_4C8B_11D1_8B70_080036B11A03),
    pid: 3,
};
const PKEY_VIDEO_FRAME_HEIGHT: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x64440491_4C8B_11D1_8B70_080036B11A03),
    pid: 4,
};
const PKEY_VIDEO_ORIENTATION: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x64440491_4C8B_11D1_8B70_080036B11A03),
    pid: 42,
};
const PKEY_AUDIO_SAMPLE_RATE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x64440490_4C8B_11D1_8B70_080036B11A03),
    pid: 5,
};
const PKEY_AUDIO_CHANNEL_COUNT: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x64440490_4C8B_11D1_8B70_080036B11A03),
    pid: 7,
};
const PKEY_AUDIO_BITRATE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x64440490_4C8B_11D1_8B70_080036B11A03),
    pid: 4,
};

/// Reads tags, stream properties, and cover art (for music files) from `path`.
pub fn read(path: &Path, kind: Kind) -> MediaMeta {
    let mut meta = MediaMeta::default();
    let probed = probe::probe_file(path);
    meta.rotation = probed.rotation;
    meta.hdr = probed.hdr;

    read_property_store(path, kind, &mut meta);
    if kind == Kind::Video {
        meta.chapters = crate::chapters::read(path).unwrap_or_default();
    }

    if kind == Kind::Audio {
        if let Some((image, bytes)) = cover(path) {
            meta.cover_bytes =
                bytes.or_else(|| picture::encode(&image, picture::Format::Jpeg).ok());
            meta.cover = Some(Arc::new(image));
        }
        meta.backdrop = meta.cover.as_deref().map(crate::music::backdrop);
        let (lyrics, gain) = crate::music::extras(path, &meta.lyrics);
        meta.lyrics = lyrics;
        meta.gain = gain;
    }

    meta
}

pub fn tags(path: &Path) -> MediaMeta {
    let mut meta = MediaMeta::default();
    read_property_store(path, Kind::Audio, &mut meta);
    meta
}
fn read_property_store(path: &Path, kind: Kind, meta: &mut MediaMeta) {
    // SAFETY: joins COM MTA (harmless if already initialized), opens a read-only shell property
    // store, and frees any CoTaskMem string returned by PropVariantToStringAlloc.
    unsafe {
        struct Com(bool);
        impl Drop for Com {
            fn drop(&mut self) {
                if self.0 {
                    // SAFETY: balance this call on the property-store worker.
                    unsafe {
                        windows::Win32::System::Com::CoUninitialize();
                    }
                }
            }
        }
        let _com = Com(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
        let Ok(store) = SHGetPropertyStoreFromParsingName::<_, _, IPropertyStore>(
            &HSTRING::from(path),
            None,
            GPS_DEFAULT,
        ) else {
            return;
        };
        meta.title = prop_string(&store, &PKEY_TITLE);
        meta.artist = prop_string(&store, &PKEY_MUSIC_ARTIST);
        meta.album = prop_string(&store, &PKEY_MUSIC_ALBUM_TITLE);
        if let Some(ticks) = prop_u64(&store, &PKEY_MEDIA_DURATION)
            && ticks > 0
        {
            meta.duration = Some(ticks as f64 / 10_000_000.0);
        }
        if let (Some(w), Some(h)) = (
            prop_u32(&store, &PKEY_VIDEO_FRAME_WIDTH),
            prop_u32(&store, &PKEY_VIDEO_FRAME_HEIGHT),
        ) && w > 0
            && h > 0
        {
            meta.dimensions = Some((w, h));
        }
        if let Some(orient) = prop_u32(&store, &PKEY_VIDEO_ORIENTATION)
            && matches!(orient, 90 | 180 | 270)
        {
            meta.rotation = orient as u16;
        }
        if kind == Kind::Audio {
            let key = |pid| PROPERTYKEY {
                fmtid: PKEY_MUSIC_ARTIST.fmtid,
                pid,
            };
            meta.number = prop_u32(&store, &key(7)).unwrap_or_default();
            meta.year = prop_u32(&store, &key(5)).unwrap_or_default();
            meta.genre = prop_string(&store, &key(11)).unwrap_or_default();
            meta.lyrics = prop_string(&store, &key(12)).unwrap_or_default();
            let mut parts = Vec::new();
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                parts.push(ext.to_ascii_uppercase());
            }
            if let Some(hz) = prop_u32(&store, &PKEY_AUDIO_SAMPLE_RATE)
                && hz > 0
            {
                let khz = f64::from(hz) / 1000.0;
                if (khz - khz.round()).abs() < 0.05 {
                    parts.push(format!("{:.0} kHz", khz));
                } else {
                    parts.push(format!("{:.1} kHz", khz));
                }
            }
            if let Some(ch) = prop_u32(&store, &PKEY_AUDIO_CHANNEL_COUNT) {
                match ch {
                    1 => parts.push("Mono".into()),
                    2 => parts.push("Stereo".into()),
                    n if n > 2 => parts.push(format!("{n} ch")),
                    _ => {}
                }
            }
            if let Some(bps) = prop_u32(&store, &PKEY_AUDIO_BITRATE)
                && bps >= 1000
            {
                parts.push(format!("{} kbps", bps / 1000));
            }
            if !parts.is_empty() {
                meta.format_detail = Some(parts.join(" · "));
            }
        }
    }
}

unsafe fn prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: GetValue writes an owned PROPVARIANT; PropVariantToStringAlloc allocates a wide
    // string that we copy and free via CoTaskMemFree.
    unsafe {
        let val: PROPVARIANT = store.GetValue(key).ok()?;
        let pwstr = PropVariantToStringAlloc(&val).ok()?;
        let text = pwstr.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0.cast()));
        text.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
    }
}

unsafe fn prop_u32(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
    // SAFETY: plain property store read into owned PROPVARIANT.
    unsafe {
        let val = store.GetValue(key).ok()?;
        PropVariantToUInt32(&val).ok()
    }
}

unsafe fn prop_u64(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u64> {
    // SAFETY: plain property store read into owned PROPVARIANT.
    unsafe {
        let val = store.GetValue(key).ok()?;
        PropVariantToUInt64(&val).ok()
    }
}

/// A song's cover: the one inside the file, else its folder's, else the one Windows shows. With
/// its original bytes when they are small enough to pass on.
pub fn cover(path: &Path) -> Option<(Image, Option<Vec<u8>>)> {
    let decoded = |bytes: Vec<u8>| {
        let image = picture::read(std::io::Cursor::new(&bytes)).ok()?;
        let image = picture::fitted(image, MAX_COVER_SIDE, MAX_COVER_SIDE);
        Some((image, (bytes.len() <= 256 * 1024).then_some(bytes)))
    };
    extract_embedded_cover(path)
        .and_then(decoded)
        .or_else(|| folder_cover(path).and_then(decoded))
        .or_else(|| picture::thumbnail(path, MAX_COVER_SIDE).map(|image| (image, None)))
}

/// The picture players leave beside an album's songs.
fn folder_cover(path: &Path) -> Option<Vec<u8>> {
    ["cover.jpg", "folder.jpg", "front.jpg", "cover.png", "folder.png"]
        .iter()
        .map(|name| path.with_file_name(name))
        .find(|file| std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.len() < 16 << 20))
        .and_then(|file| std::fs::read(file).ok())
}

/// Extracts raw embedded cover image bytes (JPEG/PNG) from MP3 (ID3v2), FLAC, or M4A/MP4.
fn extract_embedded_cover(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let mut magic = [0u8; 12];
    let n = file.read(&mut magic).ok()?;
    if n < 4 {
        return None;
    }
    let _ = file.seek(SeekFrom::Start(0));
    if &magic[..3] == b"ID3" {
        extract_id3v2_cover(&mut file)
    } else if &magic[..4] == b"fLaC" {
        extract_flac_cover(&mut file)
    } else if n >= 8 && &magic[4..8] == b"ftyp" {
        extract_mp4_cover(&mut file)
    } else {
        None
    }
}

/// Parses an ID3v2.3 / ID3v2.4 `APIC` frame for embedded cover art.
pub(crate) fn extract_id3v2_cover_bytes(tag: &[u8]) -> Option<Vec<u8>> {
    if tag.len() < 10 || &tag[..3] != b"ID3" {
        return None;
    }
    let major = tag[3];
    if !matches!(major, 3 | 4) {
        return None;
    }
    let flags = tag[5];
    let tag_size = synchsafe(&tag[6..10]) as usize;
    let end = (10 + tag_size).min(tag.len());
    let mut pos = 10;
    if flags & 0x40 != 0 && pos + 4 <= end {
        let ext = if major == 4 {
            synchsafe(&tag[pos..pos + 4]) as usize
        } else {
            u32::from_be_bytes(tag[pos..pos + 4].try_into().ok()?) as usize + 4
        };
        pos = pos.saturating_add(ext);
    }
    while pos + 10 <= end {
        let id = &tag[pos..pos + 4];
        if id[0] == 0 {
            break;
        }
        let size = if major == 4 {
            synchsafe(&tag[pos + 4..pos + 8]) as usize
        } else {
            u32::from_be_bytes(tag[pos + 4..pos + 8].try_into().ok()?) as usize
        };
        pos += 10;
        if size == 0 || pos + size > end {
            break;
        }
        if id == b"APIC" {
            let body = &tag[pos..pos + size];
            if let Some(img) = parse_apic(body) {
                return Some(img);
            }
        }
        pos += size;
    }
    None
}

fn parse_apic(body: &[u8]) -> Option<Vec<u8>> {
    if body.len() < 8 {
        return None;
    }
    let encoding = body[0];
    let mime_end = body[1..].iter().position(|&b| b == 0)? + 1;
    let pic_type_pos = mime_end + 1;
    if pic_type_pos + 1 >= body.len() {
        return None;
    }
    let desc_start = pic_type_pos + 1;
    let img_start = if matches!(encoding, 1 | 2) {
        // UTF-16 null-terminated description (two zero bytes aligned to 2-byte units).
        let mut i = desc_start;
        while i + 1 < body.len() {
            if body[i] == 0 && body[i + 1] == 0 {
                break;
            }
            i += 2;
        }
        (i + 2).min(body.len())
    } else {
        let rel = body[desc_start..].iter().position(|&b| b == 0)?;
        desc_start + rel + 1
    };
    let slice = body.get(img_start..)?;
    if slice.len() > 16 && slice.len() <= MAX_COVER_BYTES {
        Some(slice.to_vec())
    } else {
        None
    }
}

fn extract_id3v2_cover(file: &mut File) -> Option<Vec<u8>> {
    let mut header = [0u8; 10];
    file.read_exact(&mut header).ok()?;
    if &header[..3] != b"ID3" {
        return None;
    }
    let size = synchsafe(&header[6..10]) as usize;
    if size == 0 || size > MAX_COVER_BYTES {
        return None;
    }
    let mut buf = vec![0u8; 10 + size];
    buf[..10].copy_from_slice(&header);
    file.read_exact(&mut buf[10..]).ok()?;
    extract_id3v2_cover_bytes(&buf)
}

fn synchsafe(b: &[u8]) -> u32 {
    ((u32::from(b[0]) & 0x7F) << 21)
        | ((u32::from(b[1]) & 0x7F) << 14)
        | ((u32::from(b[2]) & 0x7F) << 7)
        | (u32::from(b[3]) & 0x7F)
}

/// Parses a FLAC `METADATA_BLOCK_PICTURE` (type 6) for embedded cover art.
pub(crate) fn extract_flac_cover_bytes(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 8 || &data[..4] != b"fLaC" {
        return None;
    }
    let mut pos = 4;
    while pos + 4 <= data.len() {
        let header = data[pos];
        let is_last = header & 0x80 != 0;
        let block_type = header & 0x7F;
        let len = ((data[pos + 1] as usize) << 16)
            | ((data[pos + 2] as usize) << 8)
            | (data[pos + 3] as usize);
        pos += 4;
        if pos + len > data.len() {
            break;
        }
        if block_type == 6 {
            let block = &data[pos..pos + len];
            if let Some(img) = parse_flac_picture(block) {
                return Some(img);
            }
        }
        pos += len;
        if is_last {
            break;
        }
    }
    None
}

fn parse_flac_picture(block: &[u8]) -> Option<Vec<u8>> {
    let mut p = 4; // skip picture type
    if p + 4 > block.len() {
        return None;
    }
    let mime_len = u32::from_be_bytes(block[p..p + 4].try_into().ok()?) as usize;
    p = p.checked_add(4)?.checked_add(mime_len)?;
    if p + 4 > block.len() {
        return None;
    }
    let desc_len = u32::from_be_bytes(block[p..p + 4].try_into().ok()?) as usize;
    p = p.checked_add(4)?.checked_add(desc_len)?.checked_add(16)?; // skip w, h, depth, colors
    if p + 4 > block.len() {
        return None;
    }
    let img_len = u32::from_be_bytes(block[p..p + 4].try_into().ok()?) as usize;
    p += 4;
    let slice = block.get(p..p.checked_add(img_len)?)?;
    if slice.len() > 16 && slice.len() <= MAX_COVER_BYTES {
        Some(slice.to_vec())
    } else {
        None
    }
}

fn extract_flac_cover(file: &mut File) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 2 * 1024 * 1024];
    let n = file.read(&mut buf).ok()?;
    buf.truncate(n);
    extract_flac_cover_bytes(&buf)
}

/// Scans MP4/M4A boxes for `covr -> data` embedded cover art.
pub(crate) fn extract_mp4_cover_bytes(data: &[u8]) -> Option<Vec<u8>> {
    let pos = data.windows(4).position(|w| w == b"covr")?;
    let covr_start = pos.checked_sub(4)?;
    let covr_len = u32::from_be_bytes(data[covr_start..pos].try_into().ok()?) as usize;
    let covr_end = covr_start.checked_add(covr_len)?.min(data.len());
    let inner = data.get(pos + 4..covr_end)?;
    if inner.len() < 16 || &inner[4..8] != b"data" {
        return None;
    }
    let data_len = u32::from_be_bytes(inner[..4].try_into().ok()?) as usize;
    if data_len <= 16 || data_len > inner.len() {
        return None;
    }
    let img = &inner[16..data_len];
    if img.len() > 16 && img.len() <= MAX_COVER_BYTES {
        Some(img.to_vec())
    } else {
        None
    }
}

fn extract_mp4_cover(file: &mut File) -> Option<Vec<u8>> {
    // Only read up to 4 MB from start (or moov at end) so large files stay fast.
    let len = file.metadata().ok()?.len();
    let mut buf = vec![0u8; len.min(4 * 1024 * 1024) as usize];
    let n = file.read(&mut buf).ok()?;
    buf.truncate(n);
    if let Some(img) = extract_mp4_cover_bytes(&buf) {
        return Some(img);
    }
    // Some M4A files place `moov` at the tail.
    if len > 4 * 1024 * 1024 {
        let tail_len = len.min(2 * 1024 * 1024);
        let _ = file.seek(SeekFrom::End(-(tail_len as i64)));
        let mut tail = vec![0u8; tail_len as usize];
        let n = file.read(&mut tail).ok()?;
        tail.truncate(n);
        return extract_mp4_cover_bytes(&tail);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_id3v2_flac_and_mp4_cover_blobs() {
        let fake_png = b"\x89PNG\r\n\x1a\n0123456789abcdef_image_bytes";

        // ID3v2.3 APIC frame.
        let mut apic = Vec::new();
        apic.push(0); // latin-1
        apic.extend_from_slice(b"image/png\0");
        apic.push(3); // front cover
        apic.push(0); // empty description
        apic.extend_from_slice(fake_png);
        let frame_len = apic.len() as u32;
        let mut frame = Vec::new();
        frame.extend_from_slice(b"APIC");
        frame.extend_from_slice(&frame_len.to_be_bytes());
        frame.extend_from_slice(&[0, 0]);
        frame.extend_from_slice(&apic);
        let tag_len = frame.len() as u32;
        let mut id3 = vec![
            b'I',
            b'D',
            b'3',
            3,
            0,
            0,
            ((tag_len >> 21) & 0x7F) as u8,
            ((tag_len >> 14) & 0x7F) as u8,
            ((tag_len >> 7) & 0x7F) as u8,
            (tag_len & 0x7F) as u8,
        ];
        id3.extend_from_slice(&frame);
        assert_eq!(
            extract_id3v2_cover_bytes(&id3).as_deref(),
            Some(fake_png.as_slice())
        );

        // FLAC PICTURE block (type 6, last).
        let mut pic = Vec::new();
        pic.extend_from_slice(&3u32.to_be_bytes());
        pic.extend_from_slice(&9u32.to_be_bytes());
        pic.extend_from_slice(b"image/png");
        pic.extend_from_slice(&0u32.to_be_bytes());
        pic.extend_from_slice(&[0u8; 16]);
        pic.extend_from_slice(&(fake_png.len() as u32).to_be_bytes());
        pic.extend_from_slice(fake_png);
        let mut flac = Vec::from(*b"fLaC");
        let plen = pic.len();
        flac.extend_from_slice(&[0x86, (plen >> 16) as u8, (plen >> 8) as u8, plen as u8]);
        flac.extend_from_slice(&pic);
        assert_eq!(
            extract_flac_cover_bytes(&flac).as_deref(),
            Some(fake_png.as_slice())
        );

        // MP4 covr -> data atom.
        let data_len = (16 + fake_png.len()) as u32;
        let covr_len = 8 + data_len;
        let mut mp4 = Vec::new();
        mp4.extend_from_slice(&covr_len.to_be_bytes());
        mp4.extend_from_slice(b"covr");
        mp4.extend_from_slice(&data_len.to_be_bytes());
        mp4.extend_from_slice(b"data");
        mp4.extend_from_slice(&[0, 0, 0, 14, 0, 0, 0, 0]);
        mp4.extend_from_slice(fake_png);
        assert_eq!(
            extract_mp4_cover_bytes(&mp4).as_deref(),
            Some(fake_png.as_slice())
        );
    }
}
