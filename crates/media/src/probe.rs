//! Read-only container and codec header inspection, so missing decoders name the exact codec
//! and damaged files say what went wrong without modifying the file.
pub use glaze_app::media::{Kind, classify, is_media};
use std::{fs::File, io::Read, path::Path};

/// Codec identified from container headers, used to name a missing Windows decoder clearly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecHint {
    Av1,
    Hevc,
    Vp9,
    Vp8,
    H264,
    Mpeg4,
    Mpeg2,
    Ac3,
    Eac3,
    Dts,
    Opus,
    Vorbis,
    Flac,
    ProRes,
}

impl CodecHint {
    pub fn name(self) -> &'static str {
        match self {
            Self::Av1 => "AV1",
            Self::Hevc => "HEVC (H.265)",
            Self::Vp9 => "VP9",
            Self::Vp8 => "VP8",
            Self::H264 => "H.264",
            Self::Mpeg4 => "MPEG-4 (Xvid/DivX)",
            Self::Mpeg2 => "MPEG-2",
            Self::Ac3 => "Dolby Digital (AC-3)",
            Self::Eac3 => "Dolby Digital Plus (E-AC-3)",
            Self::Dts => "DTS audio",
            Self::Opus => "Opus audio",
            Self::Vorbis => "Vorbis audio",
            Self::Flac => "FLAC audio",
            Self::ProRes => "Apple ProRes",
        }
    }

    /// The Microsoft Store extension that provides this decoder on Windows, when one exists.
    pub fn store_extension(self) -> Option<&'static str> {
        match self {
            Self::Av1 => Some("AV1 Video Extension"),
            Self::Hevc => Some("HEVC Video Extensions"),
            Self::Vp9 | Self::Vp8 => Some("VP9 Video Extensions"),
            Self::Mpeg2 => Some("MPEG-2 Video Extension"),
            Self::Opus | Self::Vorbis => Some("Web Media Extensions"),
            _ => None,
        }
    }
}

/// Lightweight read-only inspection of the first 256 KB of a media file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileProbe {
    pub missing_file: bool,
    pub empty: bool,
    pub unrecognized: bool,
    pub video_codec: Option<CodecHint>,
    pub audio_codec: Option<CodecHint>,
    pub rotation: u16,
    pub hdr: bool,
}

/// Probes the header of `path` without modifying it.
pub fn probe_file(path: &Path) -> FileProbe {
    let Ok(mut file) = File::open(path) else {
        return FileProbe {
            missing_file: !path.exists(),
            ..FileProbe::default()
        };
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if len == 0 {
        return FileProbe {
            empty: true,
            ..FileProbe::default()
        };
    }
    let mut head = vec![0u8; len.min(256 * 1024) as usize];
    let n = file.read(&mut head).unwrap_or(0);
    head.truncate(n);
    probe_bytes(&head)
}

/// Inspects container headers from a byte prefix.
pub fn probe_bytes(data: &[u8]) -> FileProbe {
    let mut out = FileProbe::default();
    if data.is_empty() {
        out.empty = true;
        return out;
    }
    // ISO BMFF (MP4 / MOV / M4V / M4A / 3GP): box header has `ftyp` or `moov`/`mdat`/`wide` at offset 4.
    if data.len() >= 12 && matches!(&data[4..8], b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free") {
        scan_mp4(data, &mut out);
        return out;
    }
    // Matroska / WebM: EBML header 0x1A 0x45 0xDF 0xA3.
    if data.len() >= 4 && data[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        scan_mkv(data, &mut out);
        return out;
    }
    // RIFF (WAV / AVI).
    if data.len() >= 12 && &data[..4] == b"RIFF" {
        if &data[8..12] == b"AVI " {
            scan_avi(data, &mut out);
        } else if &data[8..12] != b"WAVE" {
            out.unrecognized = true;
        }
        return out;
    }
    // ASF / WMV / WMA GUID.
    if data.len() >= 16
        && data[..16]
            == [
                0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62,
                0xCE, 0x6C,
            ]
    {
        return out;
    }
    // FLAC.
    if data.starts_with(b"fLaC") {
        out.audio_codec = Some(CodecHint::Flac);
        return out;
    }
    // Ogg (Opus / Vorbis / Theora).
    if data.starts_with(b"OggS") {
        if find_bytes(data, b"OpusHead").is_some() {
            out.audio_codec = Some(CodecHint::Opus);
        } else if find_bytes(data, b"\x01vorbis").is_some() {
            out.audio_codec = Some(CodecHint::Vorbis);
        }
        return out;
    }
    // AIFF.
    if data.len() >= 12 && &data[..4] == b"FORM" && matches!(&data[8..12], b"AIFF" | b"AIFC") {
        return out;
    }
    // ID3v2 tagged MP3/AAC, raw MPEG audio sync, ADTS sync, MPEG-PS/TS sync.
    if data.starts_with(b"ID3")
        || (data.len() >= 2 && data[0] == 0xFF && (data[1] & 0xE0) == 0xE0)
        || (data.len() >= 4 && data[0..3] == [0x00, 0x00, 0x01])
        || (data.len() >= 377 && data[0] == 0x47 && data[188] == 0x47 && data[376] == 0x47)
    {
        return out;
    }
    out.unrecognized = true;
    out
}

fn scan_mp4(data: &[u8], out: &mut FileProbe) {
    // Video codecs (ordered from most likely to need a Store extension).
    for (tag, hint) in [
        (b"av01", CodecHint::Av1),
        (b"hvc1", CodecHint::Hevc),
        (b"hev1", CodecHint::Hevc),
        (b"vp09", CodecHint::Vp9),
        (b"vp08", CodecHint::Vp8),
        (b"apch", CodecHint::ProRes),
        (b"apcn", CodecHint::ProRes),
        (b"apcs", CodecHint::ProRes),
        (b"apco", CodecHint::ProRes),
        (b"ap4h", CodecHint::ProRes),
        (b"mp4v", CodecHint::Mpeg4),
        (b"avc1", CodecHint::H264),
        (b"avc3", CodecHint::H264),
    ] {
        if out.video_codec.is_none() && find_bytes(data, tag).is_some() {
            out.video_codec = Some(hint);
        }
    }
    for (tag, hint) in [
        (b"ec-3", CodecHint::Eac3),
        (b"ac-3", CodecHint::Ac3),
        (b"dtsc", CodecHint::Dts),
        (b"Opus", CodecHint::Opus),
        (b"fLaC", CodecHint::Flac),
    ] {
        if out.audio_codec.is_none() && find_bytes(data, tag).is_some() {
            out.audio_codec = Some(hint);
        }
    }
    // Check `colr` / `nclx` box for HDR transfer functions: 16 = PQ (ST 2084), 18 = HLG.
    if let Some(pos) = find_bytes(data, b"colrnclx")
        && pos + 14 <= data.len()
    {
        let transfer = u16::from_be_bytes([data[pos + 10], data[pos + 11]]);
        if matches!(transfer, 16 | 18) {
            out.hdr = true;
        }
    }
    // Check `tkhd` transformation matrix for 90 / 180 / 270 phone rotation.
    let mut offset = 0;
    while let Some(rel) = find_bytes(&data[offset..], b"tkhd") {
        let box_start = offset + rel;
        // FullBox: 4 bytes "tkhd", 1 byte version, 3 bytes flags.
        if box_start + 8 < data.len() {
            let version = data[box_start + 4];
            // Matrix starts at offset 44 (v0) or 56 (v1) from "tkhd".
            let mat = box_start + if version == 1 { 56 } else { 44 };
            if mat + 36 <= data.len() {
                let a = i32::from_be_bytes(data[mat..mat + 4].try_into().unwrap_or([0; 4]));
                let b = i32::from_be_bytes(data[mat + 4..mat + 8].try_into().unwrap_or([0; 4]));
                let deg = rotation_from_matrix(a, b);
                if deg != 0 {
                    out.rotation = deg;
                    break;
                }
            }
        }
        offset = box_start + 4;
    }
}

/// Converts the top-left 16.16 fixed-point entries `(a, b)` of an MP4 `tkhd` matrix into
/// clockwise rotation in degrees (0, 90, 180, 270).
fn rotation_from_matrix(a: i32, b: i32) -> u16 {
    const ONE: i32 = 0x0001_0000;
    let close = |v: i32, target: i32| (v - target).abs() < 4096;
    if close(a, 0) && close(b, ONE) {
        90
    } else if close(a, -ONE) && close(b, 0) {
        180
    } else if close(a, 0) && close(b, -ONE) {
        270
    } else {
        0
    }
}

fn scan_mkv(data: &[u8], out: &mut FileProbe) {
    for (tag, hint) in [
        (b"V_AV1".as_slice(), CodecHint::Av1),
        (b"V_MPEGH/ISO/HEVC", CodecHint::Hevc),
        (b"V_VP9", CodecHint::Vp9),
        (b"V_VP8", CodecHint::Vp8),
        (b"V_MPEG2", CodecHint::Mpeg2),
        (b"V_MPEG4/ISO/ASP", CodecHint::Mpeg4),
        (b"V_MPEG4/ISO/AVC", CodecHint::H264),
    ] {
        if out.video_codec.is_none() && find_bytes(data, tag).is_some() {
            out.video_codec = Some(hint);
        }
    }
    for (tag, hint) in [
        (b"A_EAC3".as_slice(), CodecHint::Eac3),
        (b"A_AC3", CodecHint::Ac3),
        (b"A_DTS", CodecHint::Dts),
        (b"A_OPUS", CodecHint::Opus),
        (b"A_VORBIS", CodecHint::Vorbis),
        (b"A_FLAC", CodecHint::Flac),
    ] {
        if out.audio_codec.is_none() && find_bytes(data, tag).is_some() {
            out.audio_codec = Some(hint);
        }
    }
}

fn scan_avi(data: &[u8], out: &mut FileProbe) {
    for (tag, hint) in [
        (b"AV01", CodecHint::Av1),
        (b"HEVC", CodecHint::Hevc),
        (b"H265", CodecHint::Hevc),
        (b"VP90", CodecHint::Vp9),
        (b"XVID", CodecHint::Mpeg4),
        (b"xvid", CodecHint::Mpeg4),
        (b"DIVX", CodecHint::Mpeg4),
        (b"DX50", CodecHint::Mpeg4),
        (b"H264", CodecHint::H264),
    ] {
        if out.video_codec.is_none() && find_bytes(data, tag).is_some() {
            out.video_codec = Some(hint);
        }
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Human-readable `(title, detail)` error explanation for a playback failure.
pub fn explain_error(path: &Path, mf_error_code: u16, hresult: i32, probe: &FileProbe) -> (String, String) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    // Missing file (checked directly or Win32/MF not-found HRESULTs).
    const HRESULT_FILE_NOT_FOUND: i32 = 0x8007_0002_u32 as i32;
    const HRESULT_PATH_NOT_FOUND: i32 = 0x8007_0003_u32 as i32;
    if probe.missing_file || matches!(hresult, HRESULT_FILE_NOT_FOUND | HRESULT_PATH_NOT_FOUND) || !path.exists() {
        return (
            "File not found".into(),
            format!("{name} was moved, renamed, or deleted."),
        );
    }

    if probe.empty {
        return (
            "This file is empty".into(),
            format!("{name} has no audio or video data."),
        );
    }

    if probe.unrecognized {
        return (
            "This file can't be played".into(),
            format!("{name} is damaged or isn't a supported media file."),
        );
    }

    // MF_E_TOPO_CODEC_NOT_FOUND (0xC00D5212), MF_E_UNSUPPORTED_BYTESTREAM_TYPE (0xC00D36C4),
    // MF_E_NO_MORE_TYPES (0xC00D36B9), or MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED (4).
    const MF_E_TOPO_CODEC_NOT_FOUND: i32 = 0xC00D_5212_u32 as i32;
    const MF_E_UNSUPPORTED_BYTESTREAM: i32 = 0xC00D_36C4_u32 as i32;
    const MF_E_NO_MORE_TYPES: i32 = 0xC00D_36B9_u32 as i32;
    const MF_E_INVALID_FORMAT: i32 = 0xC00D_36B4_u32 as i32;

    let codec_missing = mf_error_code == 4
        || matches!(
            hresult,
            MF_E_TOPO_CODEC_NOT_FOUND | MF_E_UNSUPPORTED_BYTESTREAM | MF_E_NO_MORE_TYPES
        );

    if codec_missing {
        let hint = probe.video_codec.or(probe.audio_codec);
        if let Some(codec) = hint {
            let title = format!("No {} decoder on this PC", codec.name());
            let detail = match codec.store_extension() {
                Some(ext) => format!(
                    "Windows doesn't have the {ext} installed. Install it from the Microsoft Store to play {name}."
                ),
                None => format!(
                    "Windows doesn't include a {} decoder for {name}.",
                    codec.name()
                ),
            };
            return (title, detail);
        }
        return (
            "No Windows decoder for this file".into(),
            format!("Windows doesn't have a codec installed that can decode {name}."),
        );
    }

    // MF_MEDIA_ENGINE_ERR_DECODE (3) or invalid media format.
    if mf_error_code == 3 || hresult == MF_E_INVALID_FORMAT {
        return (
            "This file appears damaged".into(),
            format!("Playback stopped because {name} couldn't be decoded cleanly."),
        );
    }

    (
        "Couldn't play this file".into(),
        format!("{name} couldn't be opened by Windows Media Foundation (error 0x{:08X}).", hresult as u32),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_video_and_audio_extensions() {
        assert_eq!(classify(Path::new("movie.MKV")), Some(Kind::Video));
        assert_eq!(classify(Path::new("clip.mp4")), Some(Kind::Video));
        assert_eq!(classify(Path::new("song.FLAC")), Some(Kind::Audio));
        assert_eq!(classify(Path::new("track.mp3")), Some(Kind::Audio));
        assert_eq!(classify(Path::new("notes.txt")), None);
    }

    #[test]
    fn detects_mp4_hevc_hdr_and_phone_rotation() {
        let mut mp4 = Vec::new();
        mp4.extend_from_slice(&[0, 0, 0, 20]);
        mp4.extend_from_slice(b"ftypisom\0\0\0\0isom");
        mp4.extend_from_slice(b"hvc1");
        // colr + nclx: primaries=9 (BT.2020), transfer=16 (PQ), matrix=9.
        mp4.extend_from_slice(b"colrnclx");
        mp4.extend_from_slice(&[0, 9, 0, 16, 0, 9]);
        // tkhd v0 box with 90-degree clockwise matrix (a=0, b=0x00010000).
        mp4.extend_from_slice(b"tkhd");
        mp4.extend_from_slice(&[0u8; 40]); // version 0 + fields before matrix
        mp4.extend_from_slice(&0i32.to_be_bytes()); // a
        mp4.extend_from_slice(&0x0001_0000i32.to_be_bytes()); // b
        mp4.extend_from_slice(&[0u8; 28]); // rest of 3x3 matrix

        let probed = probe_bytes(&mp4);
        assert_eq!(probed.video_codec, Some(CodecHint::Hevc));
        assert!(probed.hdr);
        assert_eq!(probed.rotation, 90);
        assert!(!probed.unrecognized);
    }

    #[test]
    fn names_missing_decoder_and_corrupt_files() {
        let mkv = b"\x1A\x45\xDF\xA3....V_AV1....A_OPUS";
        let probed = probe_bytes(mkv);
        assert_eq!(probed.video_codec, Some(CodecHint::Av1));
        let path = std::env::temp_dir().join(format!("glaze-probe-{}.mkv", std::process::id()));
        std::fs::write(&path, mkv).unwrap();
        let (title, detail) = explain_error(&path, 4, 0xC00D_5212_u32 as i32, &probed);
        assert!(title.contains("AV1"), "{title}");
        assert!(detail.contains("AV1 Video Extension"), "{detail}");
        let _ = std::fs::remove_file(&path);

        let junk = probe_bytes(b"<!doctype html><html>not a video</html>");
        assert!(junk.unrecognized);
    }
}
