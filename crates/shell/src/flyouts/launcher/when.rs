//! Times and dates: `time in tokyo`, `5pm london in cairo`, `days until 25 dec`,
//! `today + 45 days`, `3 weeks ago`. Everything is worked out from Windows' own time zones.

use glaze_bars::clock;
use glaze_config::time::TimeConfig;
use glaze_ui::calendar::{Date, days_in_month};

use super::answer::Answer;
use super::calc::grouped;
use crate::widgets::time::{Stamp, date_label, epoch_ms, local_epoch};

pub fn answer(query: &str) -> Option<Answer> {
    let lower = query.trim().trim_end_matches('?').trim_end().to_lowercase();
    // Everything here has a word in it; sums and lone digits go past quickly.
    if !lower.contains(|c: char| c.is_alphabetic()) {
        return None;
    }
    time(&lower).or_else(|| between(&lower)).or_else(|| shifted(&lower))
}

// ---- Times ---------------------------------------------------------------------------------------

/// Places people ask for, with their zone. Names in lower case; the first of each is shown.
#[rustfmt::skip]
const PLACES: &[(&str, &str)] = &[
    ("abu dhabi|uae|emirates|dubai", "Asia/Dubai"), ("accra|ghana", "Africa/Accra"), ("addis ababa|ethiopia", "Africa/Addis_Ababa"),
    ("algiers|algeria", "Africa/Algiers"), ("almaty|kazakhstan", "Asia/Almaty"), ("amman|jordan", "Asia/Amman"),
    ("amsterdam|netherlands|holland", "Europe/Amsterdam"), ("anchorage|alaska", "America/Anchorage"), ("ankara|istanbul|turkey", "Europe/Istanbul"),
    ("athens|greece", "Europe/Athens"), ("auckland|wellington|new zealand", "Pacific/Auckland"), ("baghdad|iraq", "Asia/Baghdad"),
    ("bangkok|thailand", "Asia/Bangkok"), ("barcelona|madrid|spain", "Europe/Madrid"), ("beijing|shanghai|shenzhen|china", "Asia/Shanghai"),
    ("beirut|lebanon", "Asia/Beirut"), ("belgrade|serbia", "Europe/Belgrade"), ("berlin|munich|hamburg|frankfurt|germany", "Europe/Berlin"),
    ("bogota|colombia", "America/Bogota"), ("boston|new york|nyc|washington|miami|atlanta|philadelphia|detroit|et|est|edt", "America/New_York"),
    ("brisbane", "Australia/Brisbane"), ("brussels|belgium", "Europe/Brussels"), ("bucharest|romania", "Europe/Bucharest"),
    ("budapest|hungary", "Europe/Budapest"), ("buenos aires|argentina", "America/Argentina/Buenos_Aires"), ("cairo|alexandria|egypt", "Africa/Cairo"),
    ("cape town|johannesburg|south africa", "Africa/Johannesburg"), ("caracas|venezuela", "America/Caracas"), ("casablanca|rabat|morocco", "Africa/Casablanca"),
    ("chicago|dallas|houston|austin|ct|cst|cdt", "America/Chicago"), ("copenhagen|denmark", "Europe/Copenhagen"), ("damascus|syria", "Asia/Damascus"),
    ("delhi|new delhi|mumbai|bangalore|kolkata|india|ist", "Asia/Kolkata"), ("denver|mt|mst|mdt", "America/Denver"), ("dhaka|bangladesh", "Asia/Dhaka"),
    ("doha|qatar", "Asia/Qatar"), ("dublin|ireland", "Europe/Dublin"), ("hanoi|ho chi minh city|vietnam", "Asia/Ho_Chi_Minh"),
    ("havana|cuba", "America/Havana"), ("helsinki|finland", "Europe/Helsinki"), ("hong kong", "Asia/Hong_Kong"), ("honolulu|hawaii", "Pacific/Honolulu"),
    ("islamabad|karachi|lahore|pakistan", "Asia/Karachi"), ("jakarta|indonesia", "Asia/Jakarta"), ("jerusalem|gaza|palestine", "Asia/Hebron"),
    ("tel aviv|israel", "Asia/Jerusalem"), ("kabul|afghanistan", "Asia/Kabul"), ("kathmandu|nepal", "Asia/Kathmandu"), ("khartoum|sudan", "Africa/Khartoum"),
    ("kuala lumpur|malaysia", "Asia/Kuala_Lumpur"), ("kuwait|kuwait city", "Asia/Kuwait"), ("kyiv|kiev|ukraine", "Europe/Kiev"),
    ("lagos|abuja|nigeria", "Africa/Lagos"), ("las vegas|los angeles|san francisco|seattle|san diego|portland|california|la|sf|pt|pst|pdt", "America/Los_Angeles"),
    ("lima|peru", "America/Lima"), ("lisbon|porto|portugal", "Europe/Lisbon"), ("london|manchester|edinburgh|england|scotland|uk|bst", "Europe/London"),
    ("manama|bahrain", "Asia/Bahrain"), ("manila|philippines", "Asia/Manila"), ("melbourne", "Australia/Melbourne"), ("mexico city|mexico", "America/Mexico_City"),
    ("milan|rome|naples|italy", "Europe/Rome"), ("minsk|belarus", "Europe/Minsk"), ("montreal|ottawa|toronto|canada", "America/Toronto"),
    ("moscow|russia", "Europe/Moscow"), ("muscat|oman", "Asia/Muscat"), ("nairobi|kenya", "Africa/Nairobi"), ("oslo|norway", "Europe/Oslo"),
    ("paris|lyon|france", "Europe/Paris"), ("perth", "Australia/Perth"), ("phoenix|arizona", "America/Phoenix"), ("prague|czechia", "Europe/Prague"),
    ("reykjavik|iceland", "Atlantic/Reykjavik"), ("rio de janeiro|sao paulo|brasilia|brazil", "America/Sao_Paulo"),
    ("riyadh|jeddah|mecca|makkah|medina|saudi arabia|ksa", "Asia/Riyadh"), ("sanaa|yemen", "Asia/Aden"), ("santiago|chile", "America/Santiago"),
    ("seoul|south korea|korea|kst", "Asia/Seoul"), ("singapore|sgt", "Asia/Singapore"), ("sofia|bulgaria", "Europe/Sofia"),
    ("stockholm|sweden", "Europe/Stockholm"), ("sydney|canberra|australia|aest|aedt", "Australia/Sydney"), ("taipei|taiwan", "Asia/Taipei"),
    ("tashkent|uzbekistan", "Asia/Tashkent"), ("tbilisi|georgia", "Asia/Tbilisi"), ("tehran|iran", "Asia/Tehran"),
    ("tokyo|osaka|kyoto|japan|jst", "Asia/Tokyo"), ("tripoli|libya", "Africa/Tripoli"), ("tunis|tunisia", "Africa/Tunis"),
    ("utc|gmt|zulu", "Etc/UTC"), ("vancouver", "America/Vancouver"), ("vienna|austria", "Europe/Vienna"), ("warsaw|poland", "Europe/Warsaw"),
    ("yerevan|armenia", "Asia/Yerevan"), ("zagreb|croatia", "Europe/Zagreb"), ("zurich|geneva|switzerland|cet|cest", "Europe/Zurich"),
];

/// The zone of a place and its name as it is written.
fn place(text: &str) -> Option<(&'static str, String)> {
    let text = text.trim();
    let (name, zone) = PLACES.iter().find_map(|(names, zone)| names.split('|').find(|n| *n == text).map(|n| (n, *zone)))?;
    // Short ones are abbreviations: "UTC", "UK", "NYC".
    let shown = if name.len() <= 4 && !matches!(name, "lima" | "oslo" | "rome" | "iran" | "iraq" | "cuba" | "peru" | "doha") {
        name.to_uppercase()
    } else {
        name.split(' ')
            .map(|word| match word {
                "de" => word.to_owned(),
                _ => word[..1].to_uppercase() + &word[1..],
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    Some((zone, shown))
}

/// `5pm`, `5:30 pm`, `17:30`, `noon`.
pub(crate) fn clock_time(text: &str) -> Option<(u32, u32)> {
    match text.trim() {
        "noon" | "midday" => return Some((12, 0)),
        "midnight" => return Some((0, 0)),
        _ => {}
    }
    let text = text.trim();
    let (digits, half) = match text.strip_suffix("am").or_else(|| text.strip_suffix("a.m.")) {
        Some(rest) => (rest.trim(), Some(false)),
        None => match text.strip_suffix("pm").or_else(|| text.strip_suffix("p.m.")) {
            Some(rest) => (rest.trim(), Some(true)),
            None => (text, None),
        },
    };
    let (hour, minute) = match digits.split_once([':', '.']) {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute.parse().ok()?),
        Some(_) => return None,
        // "5" alone is no time.
        None => (half.map(|_| digits)?, 0),
    };
    let hour: u32 = hour.parse().ok()?;
    let hour = match half {
        Some(pm) if (1..=12).contains(&hour) => hour % 12 + if pm { 12 } else { 0 },
        None if hour < 24 => hour,
        _ => return None,
    };
    (minute < 60).then_some((hour, minute))
}

fn time(query: &str) -> Option<Answer> {
    let prefs = clock::preferences();
    let now = Stamp::now();
    // "time in tokyo", "tokyo time", "what time is it in tokyo"
    let asked = ["what time is it in ", "what's the time in ", "time in ", "time at ", "now in ", "time "]
        .iter()
        .find_map(|start| query.strip_prefix(start))
        .or_else(|| query.strip_suffix(" time"));
    if let Some((zone, name)) = asked.and_then(place) {
        let there = now.zone(zone)?;
        return Some(Answer::new(now.clock(&prefs, false), "Here", there.clock(&prefs, false), format!("{name}, {}", beside(now, there))));
    }
    // A time first, then where it is, then where it is wanted. One place alone after "in" is the
    // wanted one: "5pm in london" asks for London's clock when it is five here.
    let end = query
        .match_indices(' ')
        .map(|(at, _)| at)
        .chain([query.len()])
        .rfind(|&at| clock_time(&query[..at]).is_some())?;
    let (hour, minute) = clock_time(&query[..end])?;
    let rest = query[end..].trim();
    let (from, to) = match rest.split_once("in ").or_else(|| rest.split_once("to ")) {
        Some((from, to)) if from.is_empty() || from.ends_with(' ') => (from.trim(), Some(place(to)?)),
        _ => (rest, None),
    };
    let from = if from.is_empty() { None } else { Some(place(from)?) };
    if from.is_none() && to.is_none() {
        return None;
    }
    let at = match &from {
        Some((zone, _)) => in_zone(now, zone, hour, minute)?,
        None => local_epoch(now.date, hour, minute)?,
    };
    let at = Stamp::at(at);
    let of = |place: &Option<(&'static str, String)>| match place {
        Some((zone, name)) => Some((at.zone(zone)?, name.clone())),
        None => Some((at, "Here".to_owned())),
    };
    let ((there, there_name), (here, here_name)) = (of(&from)?, of(&to)?);
    let day = match here.date.ordinal() - there.date.ordinal() {
        0 => String::new(),
        d if d > 0 => ", the day after".into(),
        _ => ", the day before".into(),
    };
    Some(Answer::new(there.clock(&prefs, false), there_name, here.clock(&prefs, false), format!("{here_name}{day}")))
}

/// "3 hours ahead", "tomorrow, 9 hours ahead".
fn beside(here: Stamp, there: Stamp) -> String {
    let minutes = |s: Stamp| s.date.ordinal() * 1440 + i64::from(s.hour * 60 + s.minute);
    let gap = minutes(there) - minutes(here);
    let hours = gap.abs() / 60;
    let half = if gap.abs() % 60 == 0 { "" } else { "½" };
    let gap = match gap {
        0 => return "the same time as here".into(),
        g => format!("{hours}{half} {} {}", if hours == 1 && half.is_empty() { "hour" } else { "hours" }, if g > 0 { "ahead" } else { "behind" }),
    };
    match there.date.ordinal() - here.date.ordinal() {
        0 => gap,
        d if d > 0 => format!("tomorrow, {gap}"),
        _ => format!("yesterday, {gap}"),
    }
}

/// When it is `hour:minute` today in `zone`. Two steps settle a clock change in between.
fn in_zone(now: Stamp, zone: &str, hour: u32, minute: u32) -> Option<i64> {
    let day = now.zone(zone)?.date;
    let wanted = day.ordinal() * 1440 + i64::from(hour * 60 + minute);
    let mut at = wanted * 60_000;
    for _ in 0..2 {
        let there = Stamp { ms: at, ..now }.zone(zone)?;
        at += (wanted - there.date.ordinal() * 1440 - i64::from(there.hour * 60 + there.minute)) * 60_000;
    }
    Some(at)
}

// ---- Dates ---------------------------------------------------------------------------------------

const MONTHS: [&str; 12] =
    ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
const WEEKDAYS: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];

/// The one of `names` that `word` is or begins, with three letters at least.
fn named(names: &[&str], word: &str) -> Option<u32> {
    (word.len() >= 3).then(|| names.iter().position(|n| n.starts_with(word)))?.map(|at| at as u32)
}

/// A date as people write it. Without a year it is the next one, or the last with `past`.
pub(crate) fn date(text: &str, today: Date, past: bool) -> Option<Date> {
    let text = text.trim();
    match text {
        "today" | "now" => return Some(today),
        "tomorrow" => return Some(today.add_days(1)),
        "yesterday" => return Some(today.add_days(-1)),
        "christmas" => return date("25 december", today, past),
        "new year" | "new years" | "new year's" => return date("1 january", today, past),
        "halloween" => return date("31 october", today, past),
        _ => {}
    }
    if let Some(date) = Date::parse(text) {
        return Some(date);
    }
    let weekday = text.strip_prefix("next ").or_else(|| text.strip_prefix("last ")).unwrap_or(text);
    if let Some(day) = named(&WEEKDAYS, weekday) {
        let ahead = i64::from((day + 7 - today.weekday()) % 7);
        return Some(today.add_days(if past || text.starts_with("last ") {
            if ahead == 0 { -7 } else { ahead - 7 }
        } else if ahead == 0 {
            7
        } else {
            ahead
        }));
    }
    let words: Vec<&str> = text.split([' ', ',', '/']).filter(|w| !w.is_empty() && *w != "of").collect();
    let number = |word: &str| -> Option<u32> { word.trim_end_matches(['s', 't', 'n', 'd', 'r', 'h']).parse().ok() };
    let month = |word: &str| named(&MONTHS, word).map(|m| m + 1);
    let (day, month, year) = match *words {
        [a, b] | [a, b, _] => {
            let year = words.get(2).map(|y| y.parse::<i32>().ok().filter(|y| (1..=9999).contains(y)));
            if year == Some(None) {
                return None;
            }
            match (month(a), month(b)) {
                (Some(month), _) => (number(b)?, month, year.flatten()),
                (_, Some(month)) => (number(a)?, month, year.flatten()),
                _ => return None,
            }
        }
        _ => return None,
    };
    if let Some(year) = year {
        return Date::new(year, month, day);
    }
    let this = Date::new(today.year, month, day);
    match (this, past) {
        (Some(this), false) if this < today => Date::new(today.year + 1, month, day),
        (Some(this), true) if this > today => Date::new(today.year - 1, month, day),
        (this, _) => this,
    }
}

/// `days until 25 dec`, `days since 1 march 2020`, `how long until christmas`,
/// `days between 1 may and 3 june`.
fn between(query: &str) -> Option<Answer> {
    let today = Stamp::now().date;
    let query = query.strip_prefix("how many ").unwrap_or(query);
    let (what, rest) = ["how long ", "days ", "weeks ", "time "].iter().find_map(|w| query.strip_prefix(w).map(|rest| (*w, rest)))?;
    let (from, to, note) = if let Some(rest) = rest.strip_prefix("until ").or_else(|| rest.strip_prefix("till ")).or_else(|| rest.strip_prefix("to ")) {
        let to = date(rest, today, false)?;
        (today, to, "Until")
    } else if let Some(rest) = rest.strip_prefix("since ").or_else(|| rest.strip_prefix("from ")) {
        let from = date(rest, today, true)?;
        (from, today, "Since")
    } else {
        let (a, b) = rest.strip_prefix("between ")?.split_once(" and ")?;
        let (a, b) = (date(a, today, false)?, date(b, today, false)?);
        (a.min(b), a.max(b), "Until")
    };
    let days = to.ordinal() - from.ordinal();
    let shown = if note == "Since" { from } else { to };
    let some = |n: i64, one: &str| format!("{} {one}{}", grouped(&n.to_string()), if n.abs() == 1 { "" } else { "s" });
    let value = if what == "weeks " && days.abs() >= 7 {
        let rest = days % 7;
        if rest == 0 { some(days / 7, "week") } else { format!("{}, {}", some(days / 7, "week"), some(rest, "day")) }
    } else {
        some(days, "day")
    };
    let weeks = match days.abs() {
        d if d >= 60 && what != "weeks " => format!("About {}", some(days / 30, "month")),
        d if d >= 14 && what != "weeks " => format!("About {}", some(days / 7, "week")),
        _ => "Result".into(),
    };
    Some(Answer::new(date_label(shown, true), note, value, weeks).copy(days.to_string()))
}

/// `today + 45 days`, `45 days from now`, `in 3 weeks`, `2 months ago`, `25 dec - 10 days`.
fn shifted(query: &str) -> Option<Answer> {
    let today = Stamp::now().date;
    let (start, amount, sign) = if let Some(rest) = query.strip_suffix(" from now").or_else(|| query.strip_suffix(" from today")).or_else(|| query.strip_prefix("in ")) {
        (today, rest, 1)
    } else if let Some(rest) = query.strip_suffix(" ago") {
        (today, rest, -1)
    } else {
        let at = query.find([" + ", " - ", "+"].iter().find(|s| query.contains(**s)).copied()?)?;
        let (start, rest) = query.split_at(at);
        let rest = rest.trim();
        (date(start, today, false)?, rest[1..].trim(), if rest.starts_with('-') { -1 } else { 1 })
    };
    let (number, unit) = amount.split_once(' ')?;
    let count: i64 = match number {
        "a" | "an" | "one" => 1,
        _ => number.parse().ok().filter(|n| (0..=100_000).contains(n))?,
    };
    let count = count * sign;
    let end = match unit.trim().trim_end_matches('s') {
        "day" => start.add_days(count),
        "week" => start.add_days(count * 7),
        unit @ ("month" | "year") => {
            let months = if unit == "year" { count * 12 } else { count };
            let month = start.shift_month(i32::try_from(months).ok()?);
            Date { day: start.day.min(days_in_month(month.year, month.month)), ..month }
        }
        _ => return clock_shifted(unit, count),
    };
    if !(1601..=9999).contains(&end.year) {
        return None;
    }
    Some(Answer::new(query, "Question", date_label(end, true), away(end.ordinal() - today.ordinal())))
}

fn away(days: i64) -> String {
    match days {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        d if d > 0 => format!("In {} days", grouped(&d.to_string())),
        d => format!("{} days ago", grouped(&(-d).to_string())),
    }
}

/// `90 minutes from now`, `in 8 hours`.
fn clock_shifted(unit: &str, count: i64) -> Option<Answer> {
    let (name, minutes) = match unit.trim().trim_end_matches('s') {
        "hour" | "hr" | "h" => ("hour", 60),
        "minute" | "min" => ("minute", 1),
        _ => return None,
    };
    let prefs: TimeConfig = clock::preferences();
    let end = Stamp::at(epoch_ms() + count * minutes * 60_000);
    let day = away(end.date.ordinal() - Stamp::now().date.ordinal());
    let said = format!("{} {name}{} {}", count.abs(), if count.abs() == 1 { "" } else { "s" }, if count < 0 { "ago" } else { "from now" });
    Some(Answer::new(said, "Question", clock::time_text(&prefs, end.hour, end.minute, None), day))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: Date = Date { year: 2026, month: 12, day: 22 };

    #[test]
    fn dates_are_read_as_people_write_them() {
        let is = |text: &str, past: bool, key: &str| assert_eq!(date(text, TODAY, past).map(Date::key).as_deref(), Some(key), "{text}");
        is("25 dec", false, "2026-12-25");
        is("december 25th", false, "2026-12-25");
        is("1 march", false, "2027-03-01");
        is("1 march", true, "2026-03-01");
        is("3rd of may 2030", false, "2030-05-03");
        is("2025-01-31", false, "2025-01-31");
        is("friday", false, "2026-12-25");
        is("last friday", false, "2026-12-18");
        is("christmas", true, "2025-12-25");
        assert!(["31 february", "ma 3", "hello world", "25"].iter().all(|t| date(t, TODAY, false).is_none()));
    }

    #[test]
    fn times_are_read_with_and_without_a_half_of_the_day() {
        assert_eq!(clock_time("5pm"), Some((17, 0)));
        assert_eq!(clock_time("12 am"), Some((0, 0)));
        assert_eq!(clock_time("9:05"), Some((9, 5)));
        assert!(["5", "25:00", "13pm", "9:5", "spotify"].iter().all(|t| clock_time(t).is_none()));
    }

    #[test]
    fn zones_answer_beside_each_other() {
        // Neither place changes its clocks: Tokyo is six hours ahead of Riyadh.
        let answer = answer("5pm riyadh in tokyo").unwrap();
        assert!(answer.value.starts_with("11:00") || answer.value.starts_with("23:00"), "{answer:?}");
        assert_eq!((answer.from_note.as_str(), answer.note.as_str()), ("Riyadh", "Tokyo"));
        let late = super::answer("22:00 riyadh in tokyo").unwrap();
        assert_eq!(late.note, "Tokyo, the day after");
        assert!(super::answer("time in tokyo").unwrap().note.starts_with("Tokyo"));
    }

    #[test]
    fn stretches_of_days_are_counted_and_ordinary_searches_are_left_alone() {
        assert_eq!(answer("days between 1 may 2026 and 3 june 2026").unwrap().value, "33 days");
        assert_eq!(answer("days since 1 january 2020 ").unwrap().from_note, "Since");
        assert_eq!(answer("1 march 2026 + 45 days").unwrap().value, date_label(Date { year: 2026, month: 4, day: 15 }, true));
        assert_eq!(answer("31 january 2026 + 1 month").unwrap().value, date_label(Date { year: 2026, month: 2, day: 28 }, true));
        for query in ["time machine", "days gone", "in design", "london", "word", "c++ notes", "one note", "10 in berlin", "5pm"] {
            assert_eq!(answer(query), None, "{query}");
        }
    }
}
