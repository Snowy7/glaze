//! What the person's own agents can ask of Media (`glaze_agent`, `--agent`): what plays in any
//! app, their music library as Media last read it, and playlists.
use crate::{library, probe, queue};
use anyhow::{Context, Result, bail, ensure};
use glaze_agent::{Answer, Call, SoFar};
use glaze_app::files;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Win32::{
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
        UI::Shell::FOLDERID_Music,
    },
};

pub fn answer(call: &Call, so_far: SoFar) -> Result<Answer> {
    // SAFETY: joins this process's main thread to COM until it ends with the answer.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
    match call.tool.as_str() {
        "playing" => playing(),
        "play" => play(&call.read()?),
        "music_find" => {
            let Find { words, limit } = call.read()?;
            library::find(words.as_deref().unwrap_or_default(), limit.unwrap_or(60).clamp(1, 500), so_far)
        }
        "playlist_save" => save(&call.read()?),
        other => bail!("Media has no tool {other}."),
    }
    .map(Into::into)
}

/// Whoever plays, else whoever Windows would control.
fn session() -> Result<Option<Session>> {
    let manager = Manager::RequestAsync()?.join()?;
    let plays = |s: &Session| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|s| s == Status::Playing);
    let active = manager.GetSessions()?.into_iter().find(plays);
    Ok(active.or_else(|| manager.GetCurrentSession().ok()))
}

fn playing() -> Result<Value> {
    let Some(session) = session()? else {
        return Ok(json!({"playing": false, "note": "No app has music or video open."}));
    };
    let status = session.GetPlaybackInfo()?.PlaybackStatus()?;
    let mut value = json!({"playing": status == Status::Playing, "app": session.SourceAppUserModelId()?.to_string()});
    // An app can have a session before it has a track.
    if let Ok(about) = session.TryGetMediaPropertiesAsync().and_then(|p| p.join()) {
        for (key, text) in [("title", about.Title()), ("artist", about.Artist()), ("album", about.AlbumTitle())] {
            if let Ok(text) = text
                && !text.is_empty()
            {
                value[key] = json!(text.to_string());
            }
        }
    }
    if let Ok(line) = session.GetTimelineProperties()
        && let (Ok(at), Ok(end)) = (line.Position(), line.EndTime())
        && end.Duration > 0
    {
        value["at"] = json!(clock(at.Duration as f64 / 1e7));
        value["of"] = json!(clock(end.Duration as f64 / 1e7));
    }
    Ok(value)
}

pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.) as u64;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    words: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Play {
    r#do: Option<Do>,
    #[serde(default)]
    files: Vec<PathBuf>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Do {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
}

fn play(input: &Play) -> Result<Value> {
    if !input.files.is_empty() {
        ensure!(input.r#do.is_none(), "Either `do` or `files`.");
        for file in &input.files {
            playable(file)?;
        }
        // Media itself, as another process: it plays on after this one has answered.
        glaze_agent::start_apart(Command::new(std::env::current_exe()?).arg("--inactive").args(&input.files))?;
        return Ok(json!({"playing": input.files.len(), "in": "Glaze Media"}));
    }
    let what = input.r#do.context("Say what to do, or which files to play.")?;
    let session = session()?.context("No app has music or video open. Pass `files` to play some.")?;
    let done = match what {
        Do::Play => session.TryPlayAsync()?,
        Do::Pause => session.TryPauseAsync()?,
        Do::Toggle => session.TryTogglePlayPauseAsync()?,
        Do::Next => session.TrySkipNextAsync()?,
        Do::Previous => session.TrySkipPreviousAsync()?,
    }
    .join()?;
    ensure!(done, "{} did not take that.", session.SourceAppUserModelId()?);
    // Players say what is on a moment after they agree.
    std::thread::sleep(std::time::Duration::from_millis(400));
    playing()
}

fn playable(file: &Path) -> Result<()> {
    ensure!(file.is_absolute() && file.is_file(), "{} is not a file here.", file.display());
    ensure!(probe::is_media(file) || queue::playlist(file), "{} is neither music nor video.", file.display());
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    name: String,
    songs: Vec<PathBuf>,
}

fn save(input: &Save) -> Result<Value> {
    let folder = library::folders().into_iter().next().or_else(|| files::known(&FOLDERID_Music)).context("There is no music folder.")?;
    save_in(&folder, input)
}

fn save_in(folder: &Path, Save { name, songs }: &Save) -> Result<Value> {
    ensure!(!songs.is_empty(), "Which songs?");
    for song in songs {
        ensure!(song.is_absolute() && song.is_file() && probe::is_media(song), "{} is not music here.", song.display());
    }
    let clean: String = name.chars().filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c)).collect();
    let clean = clean.trim().trim_end_matches('.');
    ensure!(!clean.is_empty(), "The playlist needs a name.");
    let path = files::free_name(folder, clean, "m3u8")?;
    queue::write_list(&path, songs)?;
    Ok(json!({"playlist": path, "songs": songs.len(), "note": "Play it with `play` and this file."}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_playlist_is_new_and_holds_only_music() {
        let folder = std::env::temp_dir().join(format!("glaze-agent-list-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let song = folder.join("one.mp3");
        std::fs::write(&song, "x").unwrap();
        let save = |name: &str, songs: &[&Path]| {
            save_in(&folder, &Save { name: name.into(), songs: songs.iter().map(|s| s.to_path_buf()).collect() })
        };
        let first = save("Rain: night?", &[&song]).unwrap();
        assert_eq!(first["playlist"], json!(folder.join("Rain night.m3u8")));
        assert_ne!(save("Rain: night?", &[&song]).unwrap()["playlist"], first["playlist"], "never replaced");
        assert_eq!(queue::read_list(&folder.join("Rain night.m3u8")), [song]);
        assert!(save("x", &[&folder.join("gone.mp3")]).is_err());
        assert!(save("..", &[&folder.join("one.mp3")]).is_err());
        std::fs::remove_dir_all(folder).unwrap();
        assert_eq!((clock(65.4), clock(3700.)), ("1:05".into(), "1:01:40".into()));
    }
}
