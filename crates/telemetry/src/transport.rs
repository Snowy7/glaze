use crate::{
    Event, Feature,
    spool::{self, Record, Spool},
};
use anyhow::{Result, ensure};
use glaze_config::Config;
use glaze_fswatch::Watch;
use serde_json::{Value, json};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, PCWSTR, w},
};

const NORMAL: Duration = Duration::from_secs(1800);
const START: Duration = Duration::from_secs(120);
const CRASH: Duration = Duration::from_secs(15);
const LOOK: Duration = Duration::from_secs(1800);

fn backoff(failures: u32) -> Duration {
    Duration::from_secs(1800 << failures.saturating_sub(1).min(4))
}

fn heartbeat(config: &Config) -> Event {
    let read = |path: std::path::PathBuf| {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .unwrap_or_default()
    };
    let dir = glaze_config::dir().unwrap_or_default();
    let bars = read(dir.join("bars.json"));
    let widget_count = read(dir.join("widgets.json"))["instances"]
        .as_array()
        .map_or(0, Vec::len) as u32;
    let plugin_count = spool::dir()
        .ok()
        .and_then(|d| {
            let snapshot = read(d.parent()?.join("plugins/studio.json"));
            Some(
                snapshot["plugins"]
                    .as_object()?
                    .values()
                    .filter(|p| p["status"] == "Live")
                    .count(),
            )
        })
        .unwrap_or(0) as u32;
    let mut features = vec![];
    if config.wallpaper_enabled {
        features.push(Feature::Wallpaper);
    }
    if config.desktop_menu.enabled {
        features.push(Feature::DesktopMenu);
    }
    if config.experimental.files_default {
        features.push(Feature::Files);
    }
    if config.capture.shortcuts {
        features.push(Feature::Capture);
    }
    if config.fun.booby_mode {
        features.push(Feature::BoobyMode);
    }
    if config.rotation.every > 0 {
        features.push(Feature::Rotation);
    }
    if config.assistant.provider != glaze_config::AssistantProvider::Off {
        features.push(Feature::Assistant);
    }
    if config.replace != Default::default() {
        features.push(Feature::InPlaceOfWindows);
    }
    if bars["top"]["enabled"].as_bool().unwrap_or(true) || bars["dock"]["enabled"] == true {
        features.push(Feature::Bars);
    }
    if widget_count > 0 {
        features.push(Feature::Widgets);
    }
    if plugin_count > 0 {
        features.push(Feature::Plugins);
    }
    Event::Heartbeat {
        features,
        widget_count,
        plugin_count,
    }
}

pub(crate) fn run(rx: mpsc::Receiver<()>) {
    let Some(key) = option_env!("GLAZE_POSTHOG_KEY") else {
        return;
    };
    let host = option_env!("GLAZE_POSTHOG_HOST").unwrap_or("https://us.i.posthog.com");
    let startup = Instant::now() + START;
    let mut watch = None;
    let mut due = None;
    let mut failures = 0u32;
    let mut usage = false;
    let mut previous_day = None;
    let mut looked: Option<Instant> = None;
    loop {
        let privacy = Config::load().map(|c| c.privacy).unwrap_or_default();
        if !privacy.shares_usage() && !privacy.shares_errors() {
            watch = None;
            due = None;
            failures = 0;
            usage = false;
            previous_day = None;
            let _ = spool::snapshot();
        } else {
            if watch.is_none()
                && let Ok(dir) = spool::dir()
                && std::fs::create_dir_all(&dir).is_ok()
            {
                watch = Watch::files(&dir, &[spool::FILE], || {
                    if let Some(tx) = crate::WAKE.get() {
                        let _ = tx.try_send(());
                    }
                })
                .ok();
            }
            // A new UTC day is observed on the next wake, never by an idle timer.
            let day = crate::seconds() / 86400;
            if privacy.shares_usage() && (!usage || previous_day != Some(day)) {
                if !usage {
                    crate::displays_changed(0, 0);
                }
                let _ = spool::daily(day, heartbeat);
                previous_day = Some(day);
            }
            usage = privacy.shares_usage();
            let now = Instant::now();
            // Windows writes its entry a moment after a program ended, and there is no hurry.
            if privacy.shares_errors() && looked.is_none_or(|at| now >= at + LOOK) {
                looked = Some(now);
                if let Err(error) = spool::look() {
                    log::info!("reading Windows' list of crashes: {error:#}");
                }
            }
            let snapshot = spool::snapshot().unwrap_or_default();
            if snapshot.queued().next().is_none() {
                due = None;
                failures = 0;
            } else {
                let deadline = due.get_or_insert_with(|| if now < startup { startup } else { now + NORMAL });
                if failures == 0
                    && snapshot
                        .queued()
                        .any(|r| matches!(r.event, Event::Panic { .. } | Event::Crashed { .. } | Event::Froze { .. } | Event::ChildRestarted { .. }))
                {
                    *deadline = (*deadline).min(now + CRASH);
                }
                if *deadline <= now {
                    if glaze_desktop::fullscreen_app_in_front() {
                        *deadline = now + START;
                    } else if send(host, key).is_ok() {
                        failures = 0;
                        *deadline = Instant::now() + NORMAL;
                        continue;
                    } else {
                        failures = failures.saturating_add(1);
                        *deadline = Instant::now() + backoff(failures);
                    }
                }
            }
        }
        match due {
            Some(t) => {
                let _ = rx.recv_timeout(t.saturating_duration_since(Instant::now()));
            }
            None => {
                if rx.recv().is_err() {
                    break;
                }
            }
        }
    }
}

pub(crate) fn payload(record: &Record, id: &str) -> Value {
    let event = json!(record.event);
    let [major, minor, patch] = record.version;
    let mut props = event["fields"].clone();
    props["distinct_id"] = json!(id);
    props["app_version"] = json!(format!("{major}.{minor}.{patch}"));
    props["windows_build"] = json!(record.windows_build);
    props["build"] = json!(format!("{:08x}", record.build));
    props["$geoip_disable"] = json!(true);
    props["$process_person_profile"] = json!(false);
    json!({"event":event["event"], "properties":props})
}

pub(crate) fn send(host: &str, key: &str) -> Result<()> {
    let snapshot: Spool = spool::snapshot()?;
    let id = snapshot.install_id();
    let batch: Vec<_> = snapshot.queued().map(|r| payload(r, &id)).collect();
    let Some(last) = snapshot.queued().last() else {
        return Ok(());
    };
    let body = serde_json::to_vec(&json!({"api_key":key, "batch":batch}))?;
    post(host, &body)?;
    spool::delivered(snapshot.id, last.seq)
}

// Same synchronous, redirect-free WinHTTP pattern as integrations/calendar_http.rs.
struct Handle(*mut std::ffi::c_void);
impl Handle {
    fn new(raw: *mut std::ffi::c_void) -> Result<Self> {
        ensure!(!raw.is_null(), "WinHTTP open failed");
        Ok(Self(raw))
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each owned handle is closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn post(origin: &str, body: &[u8]) -> Result<()> {
    #[cfg(test)]
    let (host, port, flags, proxy) = {
        let port = origin
            .strip_prefix("http://127.0.0.1:")
            .ok_or_else(|| anyhow::anyhow!("tests only allow loopback"))?
            .parse::<u16>()?;
        (
            "127.0.0.1",
            port,
            WINHTTP_OPEN_REQUEST_FLAGS(0),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
        )
    };
    #[cfg(not(test))]
    let (host, port, flags, proxy) = {
        let origin = origin
            .trim_end_matches('/')
            .strip_prefix("https://")
            .ok_or_else(|| anyhow::anyhow!("HTTPS required"))?;
        let (host, port) = match origin.split_once(':') {
            Some((name, port)) => (name, port.parse::<u16>()?),
            None => (origin, 443),
        };
        ensure!(
            !host.is_empty()
                && host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c)),
            "invalid host"
        );
        (
            host,
            port,
            WINHTTP_FLAG_SECURE,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        )
    };
    let host = HSTRING::from(host);
    let headers: Vec<u16> = "Content-Type: application/json\r\n".encode_utf16().collect();
    // SAFETY: synchronous requests, all strings and the body outlive the calls.
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("glaze/1"), proxy, None, None, 0))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 5000)?;
        let conn = Handle::new(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            conn.0,
            w!("POST"),
            w!("/batch/"),
            None,
            None,
            std::ptr::null(),
            flags,
        ))?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(
                &(WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION)
                    .to_ne_bytes(),
            ),
        )?;
        WinHttpSendRequest(
            request.0,
            Some(&headers),
            Some(body.as_ptr().cast()),
            body.len() as u32,
            body.len() as u32,
            0,
        )?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )?;
        ensure!((200..300).contains(&status), "HTTP {status}");
    }
    Ok(())
}

#[test]
fn tests_backoff_is_bounded() {
    assert_eq!(backoff(1), NORMAL);
    assert_eq!(backoff(2), NORMAL * 2);
    assert_eq!(backoff(99), NORMAL * 16);
}
