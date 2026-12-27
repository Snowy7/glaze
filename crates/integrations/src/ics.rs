//! Reads a calendar kept as a file (.ics, RFC 5545): what takes place in a span of time, with
//! repeats, their exceptions and the time zones the file describes.

use anyhow::{Result, bail};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc, Weekday};
use std::collections::{HashMap, HashSet};
use windows::Globalization;

/// More than a calendar holds in the span asked for.
const MOST: usize = 2000;
/// Days, weeks, months or years one repeat is followed for.
const STEPS: i64 = 50_000;

#[derive(Debug, Default)]
pub struct Calendar {
    pub name: String,
    pub color: String,
    pub events: Vec<Event>,
}

#[derive(Debug, PartialEq)]
pub struct Event {
    /// The same for every time a plan repeats.
    pub uid: String,
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
    /// The first day and the one after the last, for a plan without a time.
    pub days: Option<(NaiveDate, NaiveDate)>,
    /// The call the calendar itself names.
    pub call: String,
    pub place: String,
    pub about: String,
}

/// `NAME;KEY=value:value`.
struct Property {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Property {
    fn read(line: &str) -> Option<Self> {
        let end = line.find([';', ':'])?;
        let (name, mut rest) = line.split_at(end);
        let mut params = Vec::new();
        while let Some(param) = rest.strip_prefix(';') {
            let (key, value) = param.split_once('=')?;
            let mut quoted = false;
            let end = value.find(|c| {
                quoted ^= c == '"';
                !quoted && matches!(c, ';' | ':')
            })?;
            params.push((key.to_ascii_uppercase(), value[..end].trim_matches('"').to_owned()));
            rest = &value[end..];
        }
        Some(Self { name: name.to_ascii_uppercase(), params, value: rest.strip_prefix(':')?.to_owned() })
    }

    fn param(&self, key: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        let mut text = String::with_capacity(self.value.len());
        let mut chars = self.value.chars();
        while let Some(c) = chars.next() {
            text.push(match c {
                '\\' => match chars.next() {
                    Some('n' | 'N') => '\n',
                    Some(c) => c,
                    None => break,
                },
                c => c,
            });
        }
        text.trim().to_owned()
    }

    /// The days or times it names, separated by commas.
    fn whens(&self) -> impl Iterator<Item = When> {
        self.value.split(',').filter_map(|value| When::read(value.split('/').next()?, self.param("TZID")))
    }
}

type Properties = Vec<Property>;

fn find<'a>(properties: &'a [Property], name: &str) -> Option<&'a Property> {
    properties.iter().find(|p| p.name == name)
}

#[derive(Clone, Debug, PartialEq)]
enum Zone {
    Utc,
    /// Wherever this PC is.
    Here,
    Named(String),
}

/// A day, or a time on the clocks of a zone.
#[derive(Clone, Debug, PartialEq)]
struct When {
    at: NaiveDateTime,
    /// None for a whole day.
    zone: Option<Zone>,
}

impl When {
    fn read(value: &str, zone: Option<&str>) -> Option<Self> {
        let value = value.trim();
        if value.len() == 8 {
            let day = NaiveDate::parse_from_str(value, "%Y%m%d").ok()?;
            return Some(Self { at: day.into(), zone: None });
        }
        let at = NaiveDateTime::parse_from_str(value.get(..15)?, "%Y%m%dT%H%M%S").ok()?;
        let zone = match (value.get(15..)?, zone) {
            ("Z", _) | (_, Some("UTC" | "Etc/UTC" | "GMT")) => Zone::Utc,
            (_, Some(name)) => Zone::Named(name.to_owned()),
            _ => Zone::Here,
        };
        Some(Self { at, zone: Some(zone) })
    }
}

/// `P1DT2H`, as a DURATION is written.
fn duration(value: &str) -> Option<TimeDelta> {
    let (sign, value) = value.strip_prefix('-').map_or((1, value), |v| (-1, v));
    let (mut total, mut number) = (0_i64, 0_i64);
    for c in value.trim_start_matches('+').strip_prefix('P')?.chars() {
        let unit = match c {
            '0'..='9' => {
                number = number.checked_mul(10)?.checked_add(i64::from(c as u8 - b'0'))?;
                continue;
            }
            'T' => continue,
            'W' => 604_800,
            'D' => 86_400,
            'H' => 3600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        total = total.checked_add(number.checked_mul(unit)?)?;
        number = 0;
    }
    TimeDelta::try_seconds(sign * total)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

/// How a plan repeats (RRULE).
#[derive(Debug)]
struct Rule {
    every: Every,
    interval: i64,
    count: Option<usize>,
    /// The last moment, and whether that is meant in UTC.
    until: Option<(NaiveDateTime, bool)>,
    /// With a number: only the first, second, last (-1) such weekday.
    weekdays: Vec<(i32, Weekday)>,
    month_days: Vec<i32>,
    months: Vec<u32>,
    /// Which of a period's days count: the first, the last (-1).
    positions: Vec<i32>,
    week_start: Weekday,
}

fn weekday(value: &str) -> Option<(i32, Weekday)> {
    let (number, day) = value.split_at_checked(value.len().checked_sub(2)?)?;
    let day = match day {
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        "SU" => Weekday::Sun,
        _ => return None,
    };
    Some((if number.is_empty() { 0 } else { number.trim_start_matches('+').parse().ok()? }, day))
}

impl Rule {
    /// None for what calendars hardly ever use: hours, minutes, numbered weeks and days of a year.
    fn read(value: &str) -> Option<Self> {
        fn all<T>(value: &str, read: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
            value.split(',').map(|v| read(v.trim())).collect()
        }
        let mut every = None;
        let mut rule = Self {
            every: Every::Day,
            interval: 1,
            count: None,
            until: None,
            weekdays: Vec::new(),
            month_days: Vec::new(),
            months: Vec::new(),
            positions: Vec::new(),
            week_start: Weekday::Mon,
        };
        for part in value.trim().split(';').filter(|p| !p.is_empty()) {
            let (key, value) = part.split_once('=')?;
            match key {
                "FREQ" => {
                    every = Some(match value {
                        "DAILY" => Every::Day,
                        "WEEKLY" => Every::Week,
                        "MONTHLY" => Every::Month,
                        "YEARLY" => Every::Year,
                        _ => return None,
                    });
                }
                "INTERVAL" => rule.interval = value.parse::<i64>().ok()?.clamp(1, 10_000),
                "COUNT" => rule.count = Some(value.parse().ok()?),
                "UNTIL" => {
                    let until = When::read(value, None)?;
                    rule.until = Some(match until.zone {
                        None => (until.at.date().and_hms_opt(23, 59, 59)?, false),
                        Some(zone) => (until.at, zone == Zone::Utc),
                    });
                }
                "BYDAY" => rule.weekdays = all(value, weekday)?,
                "BYMONTHDAY" => rule.month_days = all(value, |v| v.parse().ok())?,
                "BYMONTH" => rule.months = all(value, |v| v.parse().ok())?,
                "BYSETPOS" => rule.positions = all(value, |v| v.parse().ok())?,
                "WKST" => rule.week_start = weekday(value)?.1,
                _ => return None,
            }
        }
        rule.every = every?;
        Some(rule)
    }

    /// Every time it names from `start` to `end`, the first always among them. Those long before
    /// `from` can be left out. `utc` turns the plan's clock into UTC's.
    fn times(&self, start: NaiveDateTime, from: Option<NaiveDate>, end: NaiveDateTime, utc: impl Fn(NaiveDateTime) -> NaiveDateTime) -> Vec<NaiveDateTime> {
        let mut found = vec![start];
        let longest = match self.every {
            Every::Day => 1,
            Every::Week => 7,
            Every::Month => 31,
            Every::Year => 366,
        };
        let first = match (from, self.count) {
            (Some(from), None) => ((from - start.date()).num_days() / longest / self.interval - 1).max(0),
            _ => 0,
        };
        for step in first..first + STEPS {
            let Some((period, days)) = self.period(start.date(), step * self.interval) else { break };
            if period > end.date() {
                break;
            }
            for day in days {
                let at = day.and_time(start.time());
                if at <= start {
                    continue;
                }
                let over = self.until.is_some_and(|(until, in_utc)| if in_utc { utc(at) > until } else { at > until });
                if at > end || over || self.count.is_some_and(|count| found.len() >= count) {
                    return found;
                }
                found.push(at);
            }
        }
        found
    }

    /// The day the period `step` days, weeks, months or years on begins, and the days it names.
    fn period(&self, start: NaiveDate, step: i64) -> Option<(NaiveDate, Vec<NaiveDate>)> {
        let (begins, mut days) = match self.every {
            Every::Day => {
                let day = start.checked_add_days(Days::new(step.try_into().ok()?))?;
                let fits = self.in_months(day)
                    && (self.month_days.is_empty() || self.month_days.iter().any(|n| month_day(day.year(), day.month(), *n) == Some(day)))
                    && (self.weekdays.is_empty() || self.weekdays.iter().any(|(_, w)| *w == day.weekday()));
                (day, if fits { vec![day] } else { Vec::new() })
            }
            Every::Week => {
                let since = |day: Weekday| u64::from(day.days_since(self.week_start));
                let begins = start.checked_sub_days(Days::new(since(start.weekday())))?.checked_add_days(Days::new((step * 7).try_into().ok()?))?;
                let own = [(0, start.weekday())];
                let weekdays = if self.weekdays.is_empty() { &own[..] } else { &self.weekdays };
                let days = weekdays.iter().filter_map(|(_, w)| begins.checked_add_days(Days::new(since(*w)))).filter(|d| self.in_months(*d));
                (begins, days.collect())
            }
            Every::Month => {
                let month = i64::from(start.year()) * 12 + i64::from(start.month0()) + step;
                let (year, month) = ((month / 12).try_into().ok()?, (month % 12) as u32 + 1);
                let begins = NaiveDate::from_ymd_opt(year, month, 1)?;
                (begins, if self.in_months(begins) { self.in_month(year, month, start.day()) } else { Vec::new() })
            }
            Every::Year => {
                let year = (i64::from(start.year()) + step).try_into().ok()?;
                let begins = NaiveDate::from_ymd_opt(year, 1, 1)?;
                let own = [start.month()];
                let days = if self.months.is_empty() && self.month_days.is_empty() && !self.weekdays.is_empty() {
                    self.nth(begins, NaiveDate::from_ymd_opt(year, 12, 31)?)
                } else {
                    let months = match (&self.months[..], &self.month_days[..]) {
                        ([], []) => &own[..],
                        ([], _) => &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12][..],
                        (months, _) => months,
                    };
                    months.iter().flat_map(|m| self.in_month(year, *m, start.day())).collect()
                };
                (begins, days)
            }
        };
        days.sort_unstable();
        days.dedup();
        if !self.positions.is_empty() {
            let kept = self.positions.iter().filter_map(|p| days.get(place(*p, days.len())?).copied());
            let mut kept: Vec<_> = kept.collect();
            kept.sort_unstable();
            days = kept;
        }
        Some((begins, days))
    }

    fn in_months(&self, day: NaiveDate) -> bool {
        self.months.is_empty() || self.months.contains(&day.month())
    }

    /// The days of a month it names; `own` is the day of the plan itself.
    fn in_month(&self, year: i32, month: u32, own: u32) -> Vec<NaiveDate> {
        if !self.month_days.is_empty() {
            let days = self.month_days.iter().filter_map(|n| month_day(year, month, *n));
            return days.filter(|d| self.weekdays.is_empty() || self.weekdays.iter().any(|(_, w)| *w == d.weekday())).collect();
        }
        if self.weekdays.is_empty() {
            return NaiveDate::from_ymd_opt(year, month, own).into_iter().collect();
        }
        match (NaiveDate::from_ymd_opt(year, month, 1), month_day(year, month, -1)) {
            (Some(first), Some(last)) => self.nth(first, last),
            _ => Vec::new(),
        }
    }

    /// Its weekdays among the days from `first` to `last`.
    fn nth(&self, first: NaiveDate, last: NaiveDate) -> Vec<NaiveDate> {
        let days = |weekday: Weekday| first.iter_days().take_while(move |d| *d <= last).filter(move |d| d.weekday() == weekday);
        let mut found = Vec::new();
        for (n, weekday) in &self.weekdays {
            if *n == 0 {
                found.extend(days(*weekday));
            } else {
                let all: Vec<_> = days(*weekday).collect();
                found.extend(place(*n, all.len()).and_then(|i| all.get(i)));
            }
        }
        found
    }
}

/// Where the `n`th of `len` is, counted from the end when negative.
fn place(n: i32, len: usize) -> Option<usize> {
    if n > 0 { Some(n as usize - 1) } else { len.checked_sub(n.unsigned_abs() as usize) }
}

fn month_day(year: i32, month: u32, n: i32) -> Option<NaiveDate> {
    if n > 0 {
        return NaiveDate::from_ymd_opt(year, month, n as u32);
    }
    let next = if month == 12 { NaiveDate::from_ymd_opt(year + 1, 1, 1) } else { NaiveDate::from_ymd_opt(year, month + 1, 1) }?;
    let day = next.checked_sub_days(Days::new(n.unsigned_abs().into()))?;
    (n < 0 && day.month() == month).then_some(day)
}

/// When a zone's clocks change, by the clock before the change, and how far they are from UTC in
/// seconds before and after it.
type Changes = Vec<(NaiveDateTime, i32, i32)>;

struct Zones {
    file: HashMap<String, Changes>,
}

impl Zones {
    /// Milliseconds since 1970 of a time on the clocks of a zone.
    fn instant(&self, at: NaiveDateTime, zone: &Zone) -> i64 {
        let utc = at.and_utc().timestamp_millis();
        match zone {
            Zone::Utc => utc,
            Zone::Named(name) => match self.file.get(name) {
                Some(changes) => {
                    let last = changes.iter().rfind(|(on, ..)| *on <= at).map(|(_, _, after)| after);
                    let offset = last.or(changes.first().map(|(_, before, _)| before)).copied().unwrap_or_default();
                    utc - i64::from(offset) * 1000
                }
                None => windows_instant(utc, name).unwrap_or_else(|| here(at)),
            },
            Zone::Here => here(at),
        }
    }
}

fn here(at: NaiveDateTime) -> i64 {
    // An hour that is skipped in spring counts as the one after it.
    let found = Local.from_local_datetime(&at).earliest().or_else(|| Local.from_local_datetime(&(at + TimeDelta::hours(1))).earliest());
    found.map_or(at.and_utc().timestamp_millis(), |t| t.timestamp_millis())
}

/// For a zone the file only names: Windows knows those of the usual list (Europe/Berlin).
fn windows_instant(local: i64, zone: &str) -> Option<i64> {
    let calendar = Globalization::Calendar::new().ok()?;
    calendar.ChangeCalendarSystem(&Globalization::CalendarIdentifiers::Gregorian().ok()?).ok()?;
    calendar.ChangeClock(&Globalization::ClockIdentifiers::TwentyFourHour().ok()?).ok()?;
    calendar.ChangeTimeZone(&zone.into()).ok()?;
    let ahead = |utc: i64| -> Option<i64> {
        calendar.SetDateTime(windows::Foundation::DateTime { UniversalTime: (utc + 11_644_473_600_000) * 10_000 }).ok()?;
        let day = NaiveDate::from_ymd_opt(calendar.Year().ok()?, calendar.Month().ok()? as u32, calendar.Day().ok()? as u32)?;
        let at = day.and_hms_opt(calendar.Hour().ok()? as u32, calendar.Minute().ok()? as u32, calendar.Second().ok()? as u32)?;
        Some(at.and_utc().timestamp_millis() - utc.div_euclid(1000) * 1000)
    };
    let near = local - ahead(local)?;
    Some(local - ahead(near)?)
}

/// `+0100` in seconds.
fn offset(value: &str) -> Option<i32> {
    let (sign, digits) = match value.as_bytes().first()? {
        b'-' => (-1, &value[1..]),
        b'+' => (1, &value[1..]),
        _ => (1, value),
    };
    let part = |i: usize| digits.get(i..i + 2).map_or(Some(0), |d| d.parse::<i32>().ok());
    Some(sign * (part(0)? * 3600 + part(2)? * 60 + part(4)?))
}

fn changes(parts: &[Properties], end: NaiveDateTime) -> Changes {
    let mut changes = Changes::new();
    for part in parts {
        let read = |name| find(part, name).and_then(|p| offset(&p.value));
        let Some(start) = find(part, "DTSTART").and_then(|p| p.whens().next()) else { continue };
        let Some(after) = read("TZOFFSETTO") else { continue };
        let before = read("TZOFFSETFROM").unwrap_or(after);
        let rule = find(part, "RRULE").and_then(|p| Rule::read(&p.value));
        let utc = |at: NaiveDateTime| at - TimeDelta::seconds(before.into());
        let mut times = rule.map_or_else(|| vec![start.at], |rule| rule.times(start.at, None, end, utc));
        times.extend(part.iter().filter(|p| p.name == "RDATE").flat_map(Property::whens).map(|w| w.at));
        changes.extend(times.into_iter().map(|at| (at, before, after)));
    }
    changes.sort_unstable();
    changes
}

/// What takes place between two times.
pub fn read(file: &[u8], from: DateTime<Utc>, to: DateTime<Utc>) -> Result<Calendar> {
    let mut calendar = Calendar::default();
    let mut open: Vec<String> = Vec::new();
    let mut events: Vec<Properties> = Vec::new();
    let mut zones: Vec<(String, Vec<Properties>)> = Vec::new();
    let mut found = false;
    for line in lines(file) {
        let Some(property) = Property::read(&line) else { continue };
        let kind = property.value.trim().to_ascii_uppercase();
        match property.name.as_str() {
            "BEGIN" => {
                found |= kind == "VCALENDAR";
                match kind.as_str() {
                    "VEVENT" => events.push(Vec::new()),
                    "VTIMEZONE" => zones.push(Default::default()),
                    "STANDARD" | "DAYLIGHT" => {
                        if let Some(zone) = zones.last_mut() {
                            zone.1.push(Vec::new());
                        }
                    }
                    _ => {}
                }
                open.push(kind);
                continue;
            }
            "END" => {
                open.pop();
                continue;
            }
            _ => {}
        }
        match (open.last().map(String::as_str), property.name.as_str()) {
            (Some("VCALENDAR"), "X-WR-CALNAME" | "NAME") if calendar.name.is_empty() => calendar.name = property.text(),
            (Some("VCALENDAR"), "X-APPLE-CALENDAR-COLOR") => calendar.color = property.value.chars().take(7).collect(),
            (Some("VEVENT"), _) => {
                if let Some(event) = events.last_mut() {
                    event.push(property);
                }
            }
            (Some("VTIMEZONE"), "TZID") => {
                if let Some(zone) = zones.last_mut() {
                    zone.0 = property.value;
                }
            }
            (Some("STANDARD" | "DAYLIGHT"), _) => {
                if let Some(part) = zones.last_mut().and_then(|z| z.1.last_mut()) {
                    part.push(property);
                }
            }
            _ => {}
        }
    }
    if !found {
        bail!("This link doesn't lead to a calendar.");
    }
    // A day more on both ends, wherever the zone is.
    let (first, last) = (from.date_naive() - TimeDelta::days(1), (to + TimeDelta::days(1)).naive_utc());
    let zones = Zones { file: zones.into_iter().map(|(name, parts)| (name, changes(&parts, last))).filter(|(_, c)| !c.is_empty()).collect() };
    let instant = |when: &When| zones.instant(when.at, when.zone.as_ref().unwrap_or(&Zone::Utc));
    let uid = |event: &[Property]| find(event, "UID").map(|p| p.value.clone()).unwrap_or_default();
    // The times of a repeating plan that were moved, changed or called off on their own.
    let own: HashSet<(String, i64)> =
        events.iter().filter_map(|e| Some((uid(e), instant(&find(e, "RECURRENCE-ID")?.whens().next()?)))).collect();
    for event in &events {
        if find(event, "STATUS").is_some_and(|p| p.value.eq_ignore_ascii_case("CANCELLED")) {
            continue;
        }
        let Some(start) = find(event, "DTSTART").and_then(|p| p.whens().next()) else { continue };
        let length = match (find(event, "DTEND").and_then(|p| p.whens().next()), find(event, "DURATION").and_then(|p| duration(&p.value))) {
            (Some(end), _) => TimeDelta::milliseconds(instant(&end) - instant(&start)),
            (None, Some(length)) => length,
            (None, None) if start.zone.is_none() => TimeDelta::days(1),
            (None, None) => TimeDelta::zero(),
        }
        .max(if start.zone.is_none() { TimeDelta::days(1) } else { TimeDelta::zero() });
        let uid = uid(event);
        let moved = find(event, "RECURRENCE-ID").is_some();
        let at = |at: NaiveDateTime| When { at, zone: start.zone.clone() };
        // What began before the span can still last into it.
        let since = first.checked_sub_signed(length).unwrap_or(first);
        let mut times = vec![start.at];
        for rule in event.iter().filter(|p| p.name == "RRULE" && !moved).filter_map(|p| Rule::read(&p.value)) {
            let utc = |t: NaiveDateTime| DateTime::from_timestamp_millis(instant(&at(t))).map_or(t, |t| t.naive_utc());
            times.extend(rule.times(start.at, Some(since), last, utc));
        }
        for more in event.iter().filter(|p| p.name == "RDATE" && !moved).flat_map(Property::whens) {
            match (&more.zone, &start.zone) {
                (a, b) if a == b => times.push(more.at),
                // On another zone's clock: the same moment on the plan's own.
                _ => times.push(more.at + TimeDelta::milliseconds(instant(&more) - instant(&at(more.at)))),
            }
        }
        times.sort_unstable();
        times.dedup();
        let without: Vec<When> = event.iter().filter(|p| p.name == "EXDATE").flat_map(Property::whens).collect();
        let words = |name: &str| find(event, name).map(Property::text).unwrap_or_default();
        let call = ["X-GOOGLE-CONFERENCE", "X-MICROSOFT-SKYPETEAMSMEETINGURL", "X-MICROSOFT-ONLINEMEETINGEXTERNALLINK", "CONFERENCE"];
        for time in times {
            let when = at(time);
            let start_ms = instant(&when);
            let end_ms = start_ms + length.num_milliseconds();
            if end_ms.max(start_ms + 1) <= from.timestamp_millis() || start_ms >= to.timestamp_millis() {
                continue;
            }
            let left_out = |out: &When| {
                if out.zone.is_none() || when.zone.is_none() { out.at.date() == time.date() } else { instant(out) == start_ms }
            };
            if without.iter().any(left_out) || (!moved && own.contains(&(uid.clone(), start_ms))) {
                continue;
            }
            calendar.events.push(Event {
                uid: uid.clone(),
                title: words("SUMMARY"),
                start_ms,
                end_ms,
                days: when.zone.is_none().then(|| (time.date(), (time + length).date())),
                call: call.iter().map(|name| words(name)).find(|link| !link.is_empty()).unwrap_or_default(),
                place: words("LOCATION"),
                about: words("DESCRIPTION"),
            });
            if calendar.events.len() >= MOST {
                return Ok(calendar);
            }
        }
    }
    Ok(calendar)
}

/// The file's lines, those that were folded put together again. A fold can be inside a letter.
fn lines(file: &[u8]) -> impl Iterator<Item = String> {
    let mut lines: Vec<Vec<u8>> = Vec::new();
    for line in file.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        match (line.split_first(), lines.last_mut()) {
            (Some((b' ' | b'\t', rest)), Some(last)) => last.extend_from_slice(rest),
            _ => lines.push(line.to_vec()),
        }
    }
    lines.into_iter().map(|line| String::from_utf8_lossy(&line).trim_start_matches('\u{feff}').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BERLIN: &str = "BEGIN:VTIMEZONE\nTZID:Europe/Berlin\nBEGIN:DAYLIGHT\nTZOFFSETFROM:+0100\nTZOFFSETTO:+0200\nDTSTART:19700329T020000\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\nEND:DAYLIGHT\nBEGIN:STANDARD\nTZOFFSETFROM:+0200\nTZOFFSETTO:+0100\nDTSTART:19701025T030000\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\nEND:STANDARD\nEND:VTIMEZONE\n";

    fn at(text: &str) -> DateTime<Utc> {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap().and_utc()
    }

    fn file(content: &str) -> String {
        format!("BEGIN:VCALENDAR\nX-WR-CALNAME:Work\\, mostly\n{BERLIN}{content}END:VCALENDAR\n").replace('\n', "\r\n")
    }

    /// When the plans of a file begin, in UTC, each with its title.
    fn plans(content: &str, from: &str, to: &str) -> Vec<String> {
        let calendar = read(file(content).as_bytes(), at(from), at(to)).unwrap();
        let mut events = calendar.events;
        events.sort_by_key(|e| e.start_ms);
        events.iter().map(|e| format!("{} {}", DateTime::from_timestamp_millis(e.start_ms).unwrap().format("%Y-%m-%d %H:%M"), e.title)).collect()
    }

    /// The days a rule names in a span, for a plan at noon UTC.
    fn days(start: &str, rule: &str, to: &str) -> Vec<String> {
        let event = format!("BEGIN:VEVENT\nUID:a\nDTSTART:{start}T120000Z\nRRULE:{rule}\nEND:VEVENT\n");
        plans(&event, "2026-01-01 00:00", to).iter().map(|p| p[..10].to_owned()).collect()
    }

    #[test]
    fn a_weekly_plan_keeps_its_hour_when_the_clocks_change_and_its_exceptions_count() {
        let event = "BEGIN:VEVENT\nUID:a\nSUMMARY:Standup\nDTSTART;TZID=Europe/Berlin:20260316T090000\nDTEND;TZID=Europe/Berlin:20260316T093000\nRRULE:FREQ=WEEKLY;UNTIL=20260427T215959Z\nEXDATE;TZID=Europe/Berlin:20260406T090000\nBEGIN:VALARM\nDESCRIPTION:x\nEND:VALARM\nEND:VEVENT\n\
            BEGIN:VEVENT\nUID:a\nSUMMARY:Standup\\, later\nRECURRENCE-ID;TZID=Europe/Berlin:20260413T090000\nDTSTART;TZID=Europe/Berlin:20260414T110000\nEND:VEVENT\n\
            BEGIN:VEVENT\nUID:a\nSTATUS:CANCELLED\nRECURRENCE-ID:20260420T070000Z\nDTSTART;TZID=Europe/Berlin:20260420T090000\nEND:VEVENT\n";
        assert_eq!(plans(event, "2026-03-20 00:00", "2027-03-20 00:00"), [
            "2026-03-23 08:00 Standup",
            "2026-03-30 07:00 Standup",
            "2026-04-14 09:00 Standup, later",
            "2026-04-27 07:00 Standup",
        ]);
        let calendar = read(file(event).as_bytes(), at("2026-03-20 00:00"), at("2026-03-24 00:00")).unwrap();
        assert_eq!((calendar.name.as_str(), calendar.events[0].end_ms - calendar.events[0].start_ms), ("Work, mostly", 30 * 60_000));
        assert_eq!(calendar.events[0].about, "", "a reminder's words are not the plan's");
    }

    #[test]
    fn repeats_name_the_days_people_mean() {
        // The last Friday, the last working day, the last day, and a day some months don't have.
        assert_eq!(days("20260130", "FREQ=MONTHLY;BYDAY=-1FR", "2026-04-01 00:00"), ["2026-01-30", "2026-02-27", "2026-03-27"]);
        assert_eq!(days("20260130", "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", "2026-06-01 00:00"), ["2026-01-30", "2026-02-27", "2026-03-31", "2026-04-30", "2026-05-29"]);
        assert_eq!(days("20260131", "FREQ=MONTHLY;BYMONTHDAY=-1", "2026-04-01 00:00"), ["2026-01-31", "2026-02-28", "2026-03-31"]);
        assert_eq!(days("20260131", "FREQ=MONTHLY", "2026-06-01 00:00"), ["2026-01-31", "2026-03-31", "2026-05-31"]);
        // Every other week on two days; the week begins on Sunday.
        assert_eq!(days("20260105", "FREQ=WEEKLY;INTERVAL=2;BYDAY=SU,MO;WKST=SU;COUNT=4", "2027-01-01 00:00"), ["2026-01-05", "2026-01-18", "2026-01-19", "2026-02-01"]);
        assert_eq!(days("20260101", "FREQ=DAILY;INTERVAL=10;UNTIL=20260121", "2027-01-01 00:00"), ["2026-01-01", "2026-01-11", "2026-01-21"]);
        // Long before the span: the fourth Thursday of November, and a leap day.
        assert_eq!(days("19961128", "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH", "2028-01-01 00:00"), ["2026-11-26", "2027-11-25"]);
        assert_eq!(days("20040229", "FREQ=YEARLY", "2033-01-01 00:00"), ["2028-02-29", "2032-02-29"]);
        // What isn't understood takes place once.
        assert_eq!(days("20260105", "FREQ=HOURLY", "2027-01-01 00:00"), ["2026-01-05"]);
    }

    #[test]
    fn whole_days_stay_days_and_what_lasts_into_the_span_counts() {
        let event = "BEGIN:VEVENT\nUID:a\nSUMMARY:Trip\nDTSTART;VALUE=DATE:20260628\nDTEND;VALUE=DATE:20260703\nEND:VEVENT\n\
            BEGIN:VEVENT\nUID:b\nSUMMARY:Birthday\nDTSTART;VALUE=DATE:19900702\nRRULE:FREQ=YEARLY\nEXDATE;VALUE=DATE:20270702\nEND:VEVENT\n";
        let calendar = read(file(event).as_bytes(), at("2026-07-01 00:00"), at("2028-08-01 00:00")).unwrap();
        let days: Vec<_> = calendar.events.iter().map(|e| e.days.map(|(a, b)| format!("{a} {b}")).unwrap()).collect();
        assert_eq!(days, ["2026-06-28 2026-07-03", "2026-07-02 2026-07-03", "2028-07-02 2028-07-03"]);
    }

    #[test]
    fn folded_lines_calls_and_zones_only_windows_knows_are_read() {
        let title = "اجتماع الفريق";
        let (a, b) = title.as_bytes().split_at(5);
        let mut content = b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nSUMMARY:".to_vec();
        content.extend([a, b"\r\n ", b].concat());
        content.extend(b"\r\nDTSTART;TZID=\"America/New_York\":20260701T090000\r\nDURATION:PT1H30M\r\nX-GOOGLE-CONFERENCE:https://meet.google.com/abc\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
        let event = &read(&content, at("2026-07-01 00:00"), at("2026-07-02 00:00")).unwrap().events[0];
        assert_eq!((event.title.as_str(), event.call.as_str()), (title, "https://meet.google.com/abc"));
        assert_eq!((event.start_ms, event.end_ms), (at("2026-07-01 13:00").timestamp_millis(), at("2026-07-01 14:30").timestamp_millis()));
    }

    #[test]
    fn a_page_is_no_calendar() {
        let read = |text: &str| read(text.as_bytes(), at("2026-01-01 00:00"), at("2027-01-01 00:00"));
        assert!(read("<!doctype html><html>").is_err());
        assert!(read("BEGIN:VCALENDAR\nEND:VCALENDAR").unwrap().events.is_empty());
        // Broken lines and dates are passed over.
        assert!(read("BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:2026\nRRULE:\n;:\nEND:VEVENT\nEND:VEVENT\nEND").unwrap().events.is_empty());
    }
}
