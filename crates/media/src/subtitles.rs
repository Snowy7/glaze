//! Sidecar and embedded subtitle text. ASS styling is intentionally stripped.
use std::{
    fs,
    path::{Path, PathBuf},
};

/// One timed subtitle line or block.
#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// A discovered or loaded subtitle track.
#[derive(Debug, Clone)]
pub struct SubtitleTrack {
    pub label: String,
    pub path: Option<PathBuf>,
    pub cues: Vec<Cue>,
}

/// Discovers subtitle files beside `media` matching `<stem>.srt` or `<stem>.<tag>.srt`.
/// Exact `<stem>.srt` comes first.
pub fn discover_beside(media: &Path) -> Vec<(PathBuf, String)> {
    let (Some(dir), Some(stem)) = (media.parent(), media.file_stem().and_then(|s| s.to_str()))
    else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let stem_lower = stem.to_lowercase();
    let mut found: Vec<(bool, PathBuf, String)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if !path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            ["srt", "vtt", "ass"]
                .iter()
                .any(|ext| e.eq_ignore_ascii_case(ext))
        }) {
            continue;
        }
        let Some(sub_stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let sub_lower = sub_stem.to_lowercase();
        if sub_lower == stem_lower {
            found.push((true, path, "Subtitles".into()));
        } else if let Some(rest) = sub_lower.strip_prefix(&stem_lower)
            && let Some(tag) = rest.strip_prefix('.')
            && !tag.is_empty()
        {
            let label = label_from_tag(tag);
            found.push((false, path, label));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    found.into_iter().map(|(_, p, l)| (p, l)).collect()
}

pub fn load_file(path: &Path, label: String, encoding: usize) -> std::io::Result<SubtitleTrack> {
    use std::io::Read;
    use windows::Win32::Globalization::{MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
    let mut bytes = vec![];
    fs::File::open(path)?
        .take(8 * 1024 * 1024)
        .read_to_end(&mut bytes)?;
    let code = match encoding {
        1 => 65001,
        2 => 1252,
        3 => 1256,
        4 => 1251,
        5 => 932,
        _ if std::str::from_utf8(&bytes).is_ok() => 65001,
        _ => 1252,
    };
    let text =
        if encoding == 0 && (bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255])) {
            String::from_utf16_lossy(
                &bytes[2..]
                    .chunks_exact(2)
                    .map(|b| {
                        if bytes[0] == 255 {
                            u16::from_le_bytes([b[0], b[1]])
                        } else {
                            u16::from_be_bytes([b[0], b[1]])
                        }
                    })
                    .collect::<Vec<_>>(),
            )
        } else {
            let mut units = vec![0; bytes.len()];
            // SAFETY: Windows receives bounded source and destination slices.
            let len = unsafe {
                MultiByteToWideChar(
                    code,
                    MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
                    &bytes,
                    Some(&mut units),
                )
            };
            String::from_utf16_lossy(&units[..len as usize])
        };
    let cues = if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("ass"))
    {
        ass(&text)
    } else {
        parse_srt(text.as_bytes())
    };
    if cues.is_empty() {
        return Err(std::io::Error::other("No readable subtitles here"));
    }
    Ok(SubtitleTrack {
        label,
        path: Some(path.to_owned()),
        cues,
    })
}
fn ass(text: &str) -> Vec<Cue> {
    let mut cues: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let fields = line
                .trim()
                .strip_prefix("Dialogue:")?
                .splitn(10, ',')
                .collect::<Vec<_>>();
            if fields.len() != 10 {
                return None;
            }
            let start = parse_timestamp(fields[1].trim())?;
            let end = parse_timestamp(fields[2].trim())?;
            let text = strip_tags(fields[9])
                .replace("\\N", "\n")
                .replace("\\n", "\n")
                .replace("\\h", " ");
            (end > start && end.is_finite() && !text.trim().is_empty()).then_some(Cue {
                start,
                end,
                text,
            })
        })
        .collect();
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}
pub fn parse_srt(bytes: &[u8]) -> Vec<Cue> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    let mut cues = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let timing = if trimmed.contains("-->") {
            trimmed
        } else if lines.peek().is_some_and(|next| next.contains("-->")) {
            lines.next().unwrap_or_default().trim()
        } else {
            continue;
        };
        let Some((start, end)) = parse_range(timing) else {
            continue;
        };
        let mut body = Vec::new();
        for next in lines.by_ref() {
            if next.trim().is_empty() {
                break;
            }
            let cleaned = strip_tags(next).trim().to_owned();
            if !cleaned.is_empty() {
                body.push(cleaned);
            }
        }
        if !body.is_empty() && end > start {
            cues.push(Cue {
                start,
                end,
                text: body.join("\n"),
            });
        }
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}

/// Active subtitle text at `seconds`, if any cue covers it.
pub fn cue_at(cues: &[Cue], seconds: f64) -> Option<&str> {
    if cues.is_empty() || !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let idx = cues.partition_point(|c| c.start <= seconds);
    // Check backward across nearby cues (handles overlapping cues cleanly).
    let mut i = idx;
    while i > 0 {
        i -= 1;
        let cue = &cues[i];
        if seconds < cue.end {
            return Some(&cue.text);
        }
        // Cues are sorted by start; once we are well past any reasonable overlap, stop.
        if seconds - cue.start > 30.0 {
            break;
        }
    }
    None
}

/// The earliest timestamp strictly after `seconds` where the active cue state may change.
pub fn next_boundary(cues: &[Cue], seconds: f64) -> Option<f64> {
    if cues.is_empty() || !seconds.is_finite() {
        return None;
    }
    let idx = cues.partition_point(|c| c.start <= seconds);
    let mut next: Option<f64> = cues.get(idx).map(|c| c.start);
    let mut i = idx;
    while i > 0 {
        i -= 1;
        let cue = &cues[i];
        if cue.end > seconds {
            next = Some(next.map_or(cue.end, |n| n.min(cue.end)));
        }
        if seconds - cue.start > 30.0 {
            break;
        }
    }
    next
}

fn parse_range(line: &str) -> Option<(f64, f64)> {
    let (left, right) = line.split_once("-->")?;
    let start = parse_timestamp(left.trim())?;
    // Ignore optional WebVTT-style positioning tokens after the end timestamp.
    let end_token = right.split_whitespace().next()?;
    let end = parse_timestamp(end_token)?;
    Some((start, end))
}

fn parse_timestamp(token: &str) -> Option<f64> {
    let token = token.replace(',', ".");
    let mut parts = token.split(':');
    let first: f64 = parts.next()?.parse().ok()?;
    let second: f64 = parts.next()?.parse().ok()?;
    match parts.next() {
        Some(third) => {
            let secs: f64 = third.parse().ok()?;
            Some(first * 3600.0 + second * 60.0 + secs)
        }
        None => Some(first * 60.0 + second),
    }
}

/// Strips simple HTML (`<i>`, `<font ...>`) and ASS (`{\an8}`) markup tags from a subtitle line.
fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            for inner in chars.by_ref() {
                if inner == '>' {
                    break;
                }
            }
        } else if c == '{' && chars.peek() == Some(&'\\') {
            for inner in chars.by_ref() {
                if inner == '}' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn label_from_tag(tag: &str) -> String {
    let parts: Vec<String> = tag
        .split(['.', '_', '-'])
        .filter(|p| !p.is_empty())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "en" | "eng" => "English".into(),
            "ar" | "ara" => "Arabic".into(),
            "es" | "spa" => "Spanish".into(),
            "fr" | "fra" | "fre" => "French".into(),
            "de" | "deu" | "ger" => "German".into(),
            "ja" | "jpn" => "Japanese".into(),
            "ko" | "kor" => "Korean".into(),
            "zh" | "zho" | "chi" => "Chinese".into(),
            "pt" | "por" => "Portuguese".into(),
            "it" | "ita" => "Italian".into(),
            "ru" | "rus" => "Russian".into(),
            "tr" | "tur" => "Turkish".into(),
            "hi" | "hin" => "Hindi".into(),
            "nl" | "nld" | "dut" => "Dutch".into(),
            "pl" | "pol" => "Polish".into(),
            "forced" => "Forced".into(),
            "sdh" => "SDH".into(),
            "cc" => "CC".into(),
            other => {
                let mut chars = other.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            }
        })
        .collect();
    if parts.is_empty() {
        "Subtitles".into()
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt_strips_tags_and_finds_cues() {
        let srt = "\u{FEFF}1\r\n00:00:01,500 --> 00:00:04,250\r\n<i>Hello</i> world\r\n{\\an8}Second line\r\n\r\n2\n00:01:02.000 --> 00:01:05.500\nNext line\n";
        let cues = parse_srt(srt.as_bytes());
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "Hello world\nSecond line");
        assert!((cues[0].start - 1.5).abs() < 1e-6);
        assert!((cues[1].start - 62.0).abs() < 1e-6);

        assert_eq!(cue_at(&cues, 1.0), None);
        assert_eq!(cue_at(&cues, 2.0), Some("Hello world\nSecond line"));
        assert_eq!(cue_at(&cues, 4.25), None);
        assert_eq!(cue_at(&cues, 63.0), Some("Next line"));
        assert_eq!(next_boundary(&cues, 1.0), Some(1.5));
        assert_eq!(next_boundary(&cues, 2.0), Some(4.25));
        assert_eq!(next_boundary(&cues, 5.0), Some(62.0));
    }

    #[test]
    fn discovers_sibling_srt_files_with_exact_match_first() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("glaze-srt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let video = dir.join("Episode 1.mp4");
        fs::write(&video, b"")?;
        fs::write(dir.join("Episode 1.ar.srt"), b"")?;
        fs::write(dir.join("Episode 1.srt"), b"")?;
        fs::write(dir.join("Episode 1.en.sdh.srt"), b"")?;
        fs::write(dir.join("Other.srt"), b"")?;

        let found = discover_beside(&video);
        let labels: Vec<&str> = found.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(labels, ["Subtitles", "Arabic", "English · SDH"]);
        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}

#[test]
fn plain_dialogue_and_vtt() {
    let cues = ass(r"Dialogue: 0,0:00:01.25,0:00:04.50,Normal,,0,0,0,,{\i1}Go, now\Nplease");
    assert_eq!(cue_at(&cues, 2.), Some("Go, now\nplease"));
    assert_eq!(
        cue_at(
            &parse_srt(b"WEBVTT\n\n00:01.000 --> 00:03.000 align:left\nHello\n"),
            2.
        ),
        Some("Hello")
    );
}
