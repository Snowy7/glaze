//! File endings Glaze Media opens, shared with Files and the rest of the workspace.
use std::path::Path;

/// Video file endings Glaze Media opens. Not `ts`: most of those are TypeScript.
pub const VIDEO: &[&str] = &[
    "mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "asf", "m2ts", "mpg", "mpeg", "3gp",
    "ogv",
];

/// Audio file endings Glaze Media opens.
pub const AUDIO: &[&str] = &[
    "mp3", "m4a", "flac", "wav", "ogg", "opus", "aac", "wma", "aiff", "aif", "alac",
];

/// Whether a file is primarily video or audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
}

/// Classifies a path by file extension.
pub fn classify(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?;
    if VIDEO.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
        Some(Kind::Video)
    } else if AUDIO.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
        Some(Kind::Audio)
    } else {
        None
    }
}

/// Whether a file's name says it is audio or video that Glaze Media opens.
pub fn is_media(path: &Path) -> bool {
    classify(path).is_some()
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
        assert!(is_media(Path::new("voice.opus")));
        assert!(!is_media(Path::new("notes.txt")) && !is_media(Path::new("main.ts")));
    }
}
