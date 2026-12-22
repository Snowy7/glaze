//! Windows Update, through its documented agent (WUA): look, install, pause.
use crate::{
    admin,
    app::App,
    reg::{self, Hive},
    setting::Group,
    ui,
};
use anyhow::{Context, Result, ensure};
use glaze_app::{files::size, glaze_ui::icons::Icon, when};
use glaze_config::programs::Page;
use std::time::{Duration, SystemTime};
use windows::{
    Win32::{
        Foundation::SYSTEMTIME,
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance},
            UpdateAgent::*,
        },
    },
    core::BSTR,
};

pub const SETTINGS: &str = r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings";
pub const GROUPS: &[Group] = &[];
const PAUSES: [(&str, u32); 3] = [("1 week", 7), ("2 weeks", 14), ("5 weeks", 35)];

#[derive(Clone)]
pub struct Update {
    title: String,
    size: u64,
    /// A driver rather than a part of Windows.
    driver: bool,
}

/// One that was installed, or failed to.
#[derive(Clone)]
struct Past {
    title: String,
    when: String,
    ok: bool,
    /// How often it came: Defender's lists arrive several times a day under one number.
    times: u32,
}

#[derive(Clone, Default)]
pub struct Known {
    past: Vec<Past>,
    /// A restart finishes what was installed.
    pub restart: bool,
    paused: Option<String>,
    hours: Option<(u32, u32)>,
}

#[derive(Default)]
pub struct State {
    pub known: Option<Known>,
    /// What the last look found.
    pub found: Option<Vec<Update>>,
    pub looking: bool,
    installing: bool,
}

impl Known {
    /// The day of the last one that was installed.
    pub fn last(&self) -> Option<&str> {
        self.past.iter().find(|past| past.ok).map(|past| past.when.as_str())
    }
}

fn session() -> Result<IUpdateSession> {
    // SAFETY: plain COM creation on a thread with COM.
    unsafe {
        let session: IUpdateSession = CoCreateInstance(&UpdateSession, None, CLSCTX_ALL)?;
        session.SetClientApplicationID(&BSTR::from("Glaze Settings"))?;
        Ok(session)
    }
}

/// Updates that are not here yet. This asks Microsoft's servers and can take a minute.
fn search(session: &IUpdateSession) -> Result<IUpdateCollection> {
    // SAFETY: COM calls on live objects.
    unsafe {
        let found = session
            .CreateUpdateSearcher()?
            .Search(&BSTR::from("IsInstalled=0 and IsHidden=0 and DeploymentAction='Installation'"))
            .context("Windows Update did not answer. Check the internet connection and try again.")?;
        Ok(found.Updates()?)
    }
}

pub fn look() -> Result<Vec<Update>> {
    let all = search(&session()?)?;
    // SAFETY: COM calls on live objects.
    unsafe {
        (0..all.Count()?)
            .map(|at| {
                let update = all.get_Item(at)?;
                let most = update.MaxDownloadSize().map(|size| size.Anonymous2.Lo64).unwrap_or(0);
                Ok(Update { title: update.Title()?.to_string(), size: most, driver: update.Type()? == utDriver })
            })
            .collect()
    }
}

/// Downloads and installs everything there is. Only the administrator's copy may; `true` when a
/// restart finishes it.
pub fn install() -> Result<bool> {
    let session = session()?;
    let all = search(&session)?;
    // SAFETY: COM calls on live objects.
    unsafe {
        let wanted: IUpdateCollection = CoCreateInstance(&UpdateCollection, None, CLSCTX_ALL)?;
        for at in 0..all.Count()? {
            let update = all.get_Item(at)?;
            if !update.EulaAccepted()?.as_bool() {
                update.AcceptEula()?;
            }
            wanted.Add(&update)?;
        }
        if wanted.Count()? == 0 {
            return Ok(false);
        }
        let downloader = session.CreateUpdateDownloader()?;
        downloader.SetUpdates(&wanted)?;
        downloader.Download()?;
        let installer = session.CreateUpdateInstaller()?;
        installer.SetUpdates(&wanted)?;
        let done = installer.Install()?;
        let code = done.ResultCode()?;
        ensure!(code == orcSucceeded || code == orcSucceededWithErrors, "installing ended with {}", code.0);
        Ok(done.RebootRequired()?.as_bool())
    }
}

/// Holds updates back for some days, as Windows' own switch does. None ends the pause.
pub fn pause(days: u32) -> Result<()> {
    let stamp = |days: u32| {
        let at = when::utc(SystemTime::now() + Duration::from_secs(u64::from(days) * 86_400));
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", at.wYear, at.wMonth, at.wDay, at.wHour, at.wMinute, at.wSecond)
    };
    for kind in ["", "FeatureUpdates", "QualityUpdates"] {
        let (start, end) = match kind {
            "" => ("PauseUpdatesStartTime".into(), "PauseUpdatesExpiryTime".into()),
            kind => (format!("Pause{kind}StartTime"), format!("Pause{kind}EndTime")),
        };
        if days == 0 {
            reg::remove(Hive::Machine, SETTINGS, &start)?;
            reg::remove(Hive::Machine, SETTINGS, &end)?;
        } else {
            reg::set_text(Hive::Machine, SETTINGS, &start, &stamp(0))?;
            reg::set_text(Hive::Machine, SETTINGS, &end, &stamp(days))?;
        }
    }
    Ok(())
}

/// OLE's days since 1899, as a time of this PC.
fn from_ole(days: f64) -> SYSTEMTIME {
    let since_1970 = (days - 25_569.0) * 86_400.0;
    when::local(SystemTime::UNIX_EPOCH + Duration::from_secs_f64(since_1970.max(0.0)))
}

/// The date in `2026-12-30T10:00:00Z`, when it is still to come.
fn paused_until(stamp: &str) -> Option<String> {
    let part = |from: usize, to: usize| stamp.get(from..to)?.parse::<u16>().ok();
    let end = (part(0, 4)?, part(5, 7)?, part(8, 10)?);
    let mut date = when::utc(SystemTime::now());
    if end <= (date.wYear, date.wMonth, date.wDay) {
        return None;
    }
    (date.wYear, date.wMonth, date.wDay) = end;
    Some(when::date(&date))
}

/// Every update once, the newest first, with the outcome it had last.
fn folded(all: Vec<Past>) -> Vec<Past> {
    let mut seen: Vec<Past> = Vec::new();
    for mut one in all {
        // "Security Intelligence Update … - KB2267602 (Version 1.4) - Current Channel (Broad)"
        if let Some((title, _)) = one.title.split_once(" - KB") {
            one.title = title.into();
        }
        // The Store writes its own number first: "9NRZT3Q9R3DL-Microsoft.WindowsAppRuntime.2".
        let number = |part: &str| part.len() == 12 && part.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        if let Some((_, title)) = one.title.split_once('-').filter(|(first, _)| number(first)) {
            one.title = title.into();
        }
        match seen.iter_mut().find(|known| known.title == one.title) {
            Some(known) => known.times += 1,
            None => seen.push(one),
        }
    }
    seen.truncate(12);
    seen
}

pub fn known() -> Known {
    // SAFETY: COM calls on live objects.
    let (past, restart) = unsafe {
        let past = || -> Result<Vec<Past>> {
            let searcher = session()?.CreateUpdateSearcher()?;
            let count = searcher.GetTotalHistoryCount()?.min(100);
            let entries = searcher.QueryHistory(0, count)?;
            (0..entries.Count()?)
                .map(|at| {
                    let entry = entries.get_Item(at)?;
                    Ok(Past {
                        title: entry.Title()?.to_string(),
                        when: when::date(&from_ole(entry.Date()?)),
                        ok: entry.ResultCode()? == orcSucceeded,
                        times: 1,
                    })
                })
                .collect()
        };
        let restart = CoCreateInstance::<_, ISystemInformation>(&SystemInformation, None, CLSCTX_ALL)
            .and_then(|system| system.RebootRequired())
            .is_ok_and(|restart| restart.as_bool());
        (folded(past().unwrap_or_default()), restart)
    };
    let hour = |name| reg::number(Hive::Machine, SETTINGS, name);
    Known {
        past,
        restart,
        paused: reg::text(Hive::Machine, SETTINGS, "PauseUpdatesExpiryTime").and_then(|at| paused_until(&at)),
        hours: hour("ActiveHoursStart").zip(hour("ActiveHoursEnd")),
    }
}

pub fn load(app: &mut App) {
    app.read("updates", known, |app, known| app.state.updates.known = Some(known));
}

pub fn check(app: &mut App) {
    if std::mem::replace(&mut app.state.updates.looking, true) {
        return;
    }
    app.notice = None;
    app.slow("update-search", look, |app, found| {
        app.state.updates.looking = false;
        match found {
            Ok(found) => app.state.updates.found = Some(found),
            Err(error) => app.fail(&error),
        }
    });
}

fn start(app: &mut App) {
    app.state.updates.installing = true;
    app.notice = None;
    app.slow("update-install", || admin::ask(&["updates", "install"]), |app, done| {
        app.state.updates.installing = false;
        match done {
            Ok(_) => app.state.updates.found = Some(Vec::new()),
            Err(error) => app.fail(&error),
        }
        if app.page == Page::Updates {
            app.load();
        }
    });
}

fn hour(at: u32) -> String {
    when::time(&SYSTEMTIME { wHour: at as u16, ..Default::default() })
}

pub fn view(app: &App) -> Vec<ui::V> {
    let state = &app.state.updates;
    let known = state.known.clone().unwrap_or_default();
    let found = state.found.as_deref();
    let row = ui::Row::new("Check for updates");
    let top = if state.installing {
        row.detail("Installing. This can take a while, and you can close this window.").icon(Icon::Download).plain(app)
    } else if state.looking {
        row.detail("Asking Windows Update…").icon(Icon::Refresh).plain(app)
    } else {
        match found {
            Some([]) => row.detail("Windows has every update there is.").icon(Icon::Check),
            Some(list) => row.detail(format!("{} to install.", count(list.len()))).icon(Icon::Download),
            None => row.detail("Windows also looks by itself about once a day.").icon(Icon::Refresh),
        }
        .button(app, if found.is_some() { "Check again" } else { "Check now" }, check)
    };
    let mut first = vec![top];
    if known.restart {
        first.insert(
            0,
            ui::Row::new("A restart finishes an update")
                .detail("Save your work first.")
                .icon(Icon::Restart)
                .button(app, "Restart…", |app| {
                    app.confirm("Restart now?", "Apps close, and what they have not saved is lost.", "Restart", |_| {
                        glaze_bars::system::power(glaze_bars::actions::PowerAction::Restart);
                    });
                }),
        );
    }
    let mut parts = Vec::from_iter(ui::group("", first));
    if let Some(list) = found.filter(|list| !list.is_empty()) {
        parts.extend(ui::group(
            "Ready to install",
            list.iter().map(|update| {
                let kind = if update.driver { "Driver" } else { "Windows" };
                let detail = match update.size {
                    0 => kind.into(),
                    most => format!("{kind}, up to {}", size(most)),
                };
                ui::Row::new(update.title.clone()).detail(detail).plain(app)
            }),
        ));
        if !state.installing {
            parts.push(ui::buttons([ui::main_button("Install all", start)]));
        }
    }
    let pause = ui::Row::new("Pause updates");
    let pause = match &known.paused {
        Some(until) => pause.detail(format!("Paused until {until}.")).button(app, "Resume", |app| {
            app.change("pause", || admin::ask(&["updates", "pause", "0"]).map(|_| ()));
        }),
        None => {
            let names = ["Not paused"].into_iter().chain(PAUSES.map(|(name, _)| name));
            pause.detail("Windows installs none until then.").choice(app, names, 0, |app, at| {
                if at > 0 {
                    app.change("pause", move || {
                        admin::ask(&["updates", "pause", &PAUSES[at - 1].1.to_string()]).map(|_| ())
                    });
                }
            })
        }
    };
    let mut when = vec![pause];
    if let Some((from, to)) = known.hours {
        let row = ui::Row::new("No restarts between").detail("Windows never restarts by itself in these hours.");
        let pick = ui::buttons([
            pick_hour(app, "From", from, move |app, from| hours(app, from, to)),
            pick_hour(app, "To", to, move |app, to| hours(app, from, to)),
        ]);
        when.push(if ui::narrow(app) { row.below(pick).plain(app) } else { row.end(app, pick) });
    }
    parts.extend(ui::group("When", when));
    parts.extend(ui::group(
        "Lately",
        known.past.iter().enumerate().map(|(at, past)| {
            let mut detail = past.when.clone();
            if past.times > 1 {
                detail += &format!(", and {} before", past.times - 1);
            }
            if !past.ok {
                detail += " · did not install";
            }
            ui::Row::new(past.title.clone()).key(format!("past/{at}")).detail(detail).plain(app)
        }),
    ));
    parts.extend(ui::group(
        "",
        [ui::windows(app, "Optional updates, Insider versions and more", "", "windowsupdate-options")],
    ));
    parts
}

fn pick_hour(app: &App, name: &'static str, now: u32, set: impl Fn(&mut App, u32) + 'static) -> ui::V {
    let key = format!("hours/{name}");
    ui::select(app, key, name, (0..24).map(hour), now as usize, move |app, at| set(app, at as u32))
}

fn hours(app: &mut App, from: u32, to: u32) {
    if let Some(known) = &mut app.state.updates.known {
        known.hours = Some((from, to));
    }
    app.change("active hours", move || admin::ask(&["updates", "hours", &from.to_string(), &to.to_string()]).map(|_| ()));
}

fn count(updates: usize) -> String {
    if updates == 1 { "1 update".into() } else { format!("{updates} updates") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_counts_only_while_it_lasts() {
        assert_eq!(paused_until("2020-01-01T10:00:00Z"), None);
        assert!(paused_until("2999-01-31T10:00:00Z").is_some_and(|date| date.contains("2999")));
        assert_eq!(paused_until("soon"), None);
    }

    #[test]
    fn an_update_that_comes_often_shows_once() {
        let past = |title: &str, ok| Past { title: title.into(), when: String::new(), ok, times: 1 };
        let all = folded(vec![
            past("Defender - KB2267602 (Version 1.2)", true),
            past("Cumulative Update (KB5)", true),
            past("Defender - KB2267602 (Version 1.1)", false),
            past("9NRZT3Q9R3DL-Microsoft.WindowsAppRuntime.2", true),
        ]);
        let seen: Vec<_> = all.iter().map(|one| (one.title.as_str(), one.ok, one.times)).collect();
        assert_eq!(seen, [("Defender", true, 2), ("Cumulative Update (KB5)", true, 1), ("Microsoft.WindowsAppRuntime.2", true, 1)]);
    }

    #[test]
    fn hours_read_like_a_clock() {
        assert!(hour(9).contains('9'));
    }
}
