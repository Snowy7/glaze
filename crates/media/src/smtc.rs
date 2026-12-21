//! Windows SystemMediaTransportControls (SMTC) integration for a Win32 HWND, so hardware media
//! keys, the Windows volume/media flyout, and Glaze's own Now Playing widget stay in sync.
use crate::{probe::Kind, queue::Track};
use anyhow::{Context, Result};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    },
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference},
    Win32::{
        Foundation::HWND,
        System::WinRT::{ISystemMediaTransportControlsInterop, RoGetActivationFactory},
    },
    core::{HSTRING, RuntimeName},
};

/// Commands sent from Windows media keys / Glaze Now Playing widget into Glaze Media.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtcCommand {
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    FastForward,
    Rewind,
}

/// Live SMTC controller attached to the main window HWND.
pub struct Smtc {
    controls: SystemMediaTransportControls,
    button_token: i64,
}

impl Smtc {
    /// Attaches SMTC to `hwnd` and routes media button presses through `on_command`.
    pub fn attach(hwnd: HWND, on_command: impl Fn(SmtcCommand) + Send + Sync + 'static) -> Result<Self> {
        let name = HSTRING::from(SystemMediaTransportControls::NAME);
        // SAFETY: `hwnd` is our own live top-level window on the calling thread.
        let controls: SystemMediaTransportControls = unsafe {
            let interop: ISystemMediaTransportControlsInterop =
                RoGetActivationFactory(&name).context("SMTC activation factory")?;
            interop.GetForWindow(hwnd).context("SMTC GetForWindow")?
        };
        controls.SetIsEnabled(true)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsStopEnabled(true)?;
        controls.SetIsFastForwardEnabled(true)?;
        controls.SetIsRewindEnabled(true)?;
        controls.SetPlaybackStatus(MediaPlaybackStatus::Stopped)?;

        let handler = TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref()
                && let Ok(btn) = args.Button()
            {
                let cmd = match btn {
                    SystemMediaTransportControlsButton::Play => Some(SmtcCommand::Play),
                    SystemMediaTransportControlsButton::Pause => Some(SmtcCommand::Pause),
                    SystemMediaTransportControlsButton::Stop => Some(SmtcCommand::Stop),
                    SystemMediaTransportControlsButton::Next => Some(SmtcCommand::Next),
                    SystemMediaTransportControlsButton::Previous => Some(SmtcCommand::Previous),
                    SystemMediaTransportControlsButton::FastForward => Some(SmtcCommand::FastForward),
                    SystemMediaTransportControlsButton::Rewind => Some(SmtcCommand::Rewind),
                    _ => None,
                };
                if let Some(cmd) = cmd {
                    on_command(cmd);
                }
            }
            Ok(())
        });
        let button_token = controls.ButtonPressed(&handler)?;
        Ok(Self {
            controls,
            button_token,
        })
    }

    /// Updates Now Playing metadata, cover art thumbnail, and queue navigation flags.
    pub fn set_track(&self, track: Option<&Track>, has_prev: bool, has_next: bool) {
        let _ = self.controls.SetIsPreviousEnabled(has_prev);
        let _ = self.controls.SetIsNextEnabled(has_next);
        let Ok(updater) = self.controls.DisplayUpdater() else {
            return;
        };
        let Some(track) = track else {
            let _ = updater.ClearAll();
            let _ = updater.Update();
            let _ = self.controls.SetPlaybackStatus(MediaPlaybackStatus::Closed);
            return;
        };
        let _ = updater.ClearAll();
        match track.kind {
            Kind::Audio => {
                let _ = updater.SetType(MediaPlaybackType::Music);
                if let Ok(props) = updater.MusicProperties() {
                    let _ = props.SetTitle(&HSTRING::from(track.title.as_str()));
                    let _ = props.SetArtist(&HSTRING::from(track.artist.as_str()));
                    let _ = props.SetAlbumTitle(&HSTRING::from(track.album.as_str()));
                }
            }
            Kind::Video => {
                let _ = updater.SetType(MediaPlaybackType::Video);
                if let Ok(props) = updater.VideoProperties() {
                    let _ = props.SetTitle(&HSTRING::from(track.title.as_str()));
                    let _ = props.SetSubtitle(&HSTRING::from(track.subtitle().as_str()));
                }
            }
        }
        if let Some(bytes) = &track.cover_bytes
            && let Some(thumb) = stream_reference(bytes)
        {
            let _ = updater.SetThumbnail(&thumb);
        }
        let _ = updater.Update();
    }

    /// Updates playback status (`Playing`, `Paused`, `Stopped`).
    pub fn set_status(&self, playing: bool, loaded: bool) {
        let status = if !loaded {
            MediaPlaybackStatus::Stopped
        } else if playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        };
        let _ = self.controls.SetPlaybackStatus(status);
    }

    /// Updates the SMTC timeline (call on track open, play/pause, and seek).
    pub fn set_timeline(&self, position_secs: f64, duration_secs: f64) {
        if !duration_secs.is_finite() || duration_secs <= 0.0 {
            return;
        }
        let Ok(props) = SystemMediaTransportControlsTimelineProperties::new() else {
            return;
        };
        let ticks = |s: f64| TimeSpan {
            Duration: (s.max(0.0) * 10_000_000.0) as i64,
        };
        let _ = props.SetStartTime(ticks(0.0));
        let _ = props.SetMinSeekTime(ticks(0.0));
        let _ = props.SetEndTime(ticks(duration_secs));
        let _ = props.SetMaxSeekTime(ticks(duration_secs));
        let _ = props.SetPosition(ticks(position_secs.clamp(0.0, duration_secs)));
        let _ = self.controls.UpdateTimelineProperties(&props);
    }
}

impl Drop for Smtc {
    fn drop(&mut self) {
        let _ = self.controls.RemoveButtonPressed(self.button_token);
        let _ = self.controls.SetIsEnabled(false);
    }
}

/// Wraps compressed image bytes into an in-memory WinRT thumbnail reference (no temp files).
fn stream_reference(bytes: &[u8]) -> Option<RandomAccessStreamReference> {
    if bytes.is_empty() || bytes.len() > 256 * 1024 {
        return None;
    }
    let stream = InMemoryRandomAccessStream::new().ok()?;
    let writer = DataWriter::CreateDataWriter(&stream).ok()?;
    writer.WriteBytes(bytes).ok()?;
    writer.StoreAsync().ok()?.join().ok()?;
    writer.FlushAsync().ok()?.join().ok()?;
    let _ = writer.DetachStream();
    stream.Seek(0).ok()?;
    RandomAccessStreamReference::CreateFromStream(&stream).ok()
}
