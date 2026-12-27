//! Calendars followed by their link: the address Google, Outlook, iCloud, schools and clubs give
//! for other programs. No account and no sign-in; what is planned there can only be looked at.
//!
//! Such a link opens the calendar for anyone who has it, so it is kept in Windows' Credential
//! Manager. Their names are in `calendars.json`.

use crate::{
    calendar::{self, Event},
    calendar_http as http, credentials, ics,
};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use glaze_config::calls;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const MOST: usize = 16;
/// Years of a busy calendar are a few megabytes.
const LIMIT: usize = 24 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Linked {
    pub id: String,
    pub name: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Links {
    calendars: Vec<Linked>,
}

/// Changes with every calendar that is added or removed.
pub fn path() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("glaze/calendars.json")
}

pub fn list() -> Vec<Linked> {
    let links: Links = glaze_config::shared::read(&path()).inspect_err(|e| log::warn!("calendars.json: {e:#}")).unwrap_or_default();
    links.calendars
}

fn key(id: &str) -> String {
    format!("calendar-link/{id}")
}

/// Starts to follow the calendar `link` leads to, once it has been read. Call on a worker.
pub fn add(link: &str) -> Result<Linked> {
    let link = feed(link)?;
    let now = Utc::now();
    let found = ics::read(&http::get(&link, LIMIT)?, now, now + Duration::days(1))?;
    let id = Sha256::digest(link.as_bytes()).iter().take(6).fold(String::new(), |id, b| id + &format!("{b:02x}"));
    let name = [found.name.trim(), calls::host(&link).unwrap_or("Calendar")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
    let linked = Linked { id, name: name.chars().take(80).collect() };
    credentials::write(&key(&linked.id), &link).context("the link could not be kept")?;
    glaze_config::shared::change(&path(), |links: &mut Links| {
        ensure!(links.calendars.iter().all(|c| c.id != linked.id), "{} is already here.", linked.name);
        ensure!(links.calendars.len() < MOST, "{MOST} calendars are the most. Remove one first.");
        links.calendars.push(linked.clone());
        Ok(())
    })?;
    Ok(linked)
}

/// Forgets it and returns its link, for who wants it back.
pub fn remove(id: &str) -> Result<Option<String>> {
    glaze_config::shared::change(&path(), |links: &mut Links| {
        links.calendars.retain(|c| c.id != id);
        Ok(())
    })?;
    let link = credentials::read(&key(id)).ok().and_then(|link| Some(link.text().ok()?.to_owned()));
    // Without a name it is never read again; a link that is already gone is as good.
    let _ = credentials::remove(&key(id));
    Ok(link)
}

/// What one of them has planned. Call on a worker.
pub fn events(linked: &Linked, index: usize, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Vec<Event>> {
    let link = credentials::read(&key(&linked.id)).context("Its link is gone. Add it again.")?;
    let found = ics::read(&http::get(link.text()?, LIMIT)?, from, to)?;
    let color = calendar::color(&found.color, index);
    let events = found.events.into_iter().map(|e| Event {
        id: format!("{}:{}", e.uid, e.start_ms),
        calendar_id: format!("{PREFIX}{}", linked.id),
        calendar: linked.name.clone(),
        title: e.title.chars().take(256).collect(),
        start_ms: e.start_ms,
        end_ms: e.end_ms,
        all_day: e.days.is_some(),
        color,
        start_date: e.days.map(|(first, _)| first.to_string()),
        end_date: e.days.map(|(_, after)| after.to_string()),
        link: calendar::call(&e.call, [&e.place, &e.about]),
    });
    Ok(events.collect())
}

/// Before the id of the calendar in [`Event::calendar_id`].
pub const PREFIX: &str = "link:";

/// The address of the calendar's file, from what people copy: also the link that shows a public
/// Google calendar and the page Outlook publishes beside the file.
fn feed(link: &str) -> Result<String> {
    let link = link.trim();
    let bare = ["webcals://", "webcal://", "https://", "http://"].iter().find_map(|scheme| {
        let start = link.get(..scheme.len())?;
        start.eq_ignore_ascii_case(scheme).then(|| &link[scheme.len()..])
    });
    let Some(bare) = bare else { bail!("Paste the calendar's whole link. It begins with https:// or webcal://.") };
    let link = format!("https://{bare}");
    let Some(host) = calls::host(&link) else { bail!("This is not a link to a calendar.") };
    let host = host.to_ascii_lowercase();
    if host == "calendar.google.com" && !link.contains("/ical/") {
        let query = link.split_once('?').map_or("", |(_, query)| query);
        let fields: Vec<_> = url::form_urlencoded::parse(query.as_bytes()).collect();
        let field = |name| fields.iter().find(|(key, _)| key == name).map(|(_, value)| value.to_string());
        let shared = |cid: String| {
            let read = base64::engine::general_purpose::STANDARD_NO_PAD.decode(cid.trim_end_matches('=')).ok();
            read.and_then(|bytes| String::from_utf8(bytes).ok()).filter(|id| id.contains('@')).unwrap_or(cid)
        };
        let Some(id) = field("src").or_else(|| field("cid").map(shared)) else {
            bail!("This is Google Calendar's own page. Copy the “Secret address in iCal format” from the calendar's settings there.");
        };
        return Ok(format!("https://calendar.google.com/calendar/ical/{}/public/basic.ics", http::encode(&id)));
    }
    if host.starts_with("outlook.")
        && let Some(page) = link.strip_suffix(".html")
    {
        return Ok(format!("{page}.ics"));
    }
    // What follows a # is for a browser.
    Ok(link.split('#').next().unwrap_or_default().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_people_copy_leads_to_the_calendars_file() {
        let ical = "https://calendar.google.com/calendar/ical/team%40example.com/public/basic.ics";
        for (copied, file) in [
            (" webcal://p52-caldav.icloud.com/published/2/abc ", "https://p52-caldav.icloud.com/published/2/abc"),
            ("http://club.example.com/games.ics?team=1#top", "https://club.example.com/games.ics?team=1"),
            ("https://calendar.google.com/calendar/ical/a%40b.com/private-1/basic.ics", "https://calendar.google.com/calendar/ical/a%40b.com/private-1/basic.ics"),
            ("https://calendar.google.com/calendar/embed?src=team%40example.com&ctz=Europe%2FBerlin", ical),
            ("https://calendar.google.com/calendar/u/0?cid=dGVhbUBleGFtcGxlLmNvbQ", ical),
            ("https://outlook.office365.com/owa/calendar/a@b.com/1/calendar.html", "https://outlook.office365.com/owa/calendar/a@b.com/1/calendar.ics"),
        ] {
            assert_eq!(feed(copied).unwrap(), file);
        }
        for wrong in ["", "calendar.ics", "file:///c:/a.ics", "https://calendar.google.com/calendar/u/0/r", "https://a@evil.example.com/x.ics"] {
            assert!(feed(wrong).is_err(), "{wrong}");
        }
    }
}
