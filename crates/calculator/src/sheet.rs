use crate::{
    app::{App, Message},
    engine::{self, Answer, Format, Rates},
};
use anyhow::{Result, ensure};
use chrono::{Days, NaiveDate};
use glaze_bars::files::write_atomic;
use std::{collections::HashMap, fs};

fn duration(s: &str) -> Option<String> {
    let mut minutes = 0i64;
    for part in s.split('+') {
        let mut words = part.split_whitespace().peekable();
        words.peek()?;
        while let Some(n) = words.next() {
            let scale = match words.next()? {
                "h" | "hr" | "hour" | "hours" => 60,
                "min" | "mins" | "minute" | "minutes" => 1,
                _ => return None,
            };
            minutes = minutes.checked_add(n.parse::<i64>().ok()?.checked_mul(scale)?)?;
        }
    }
    let (h, m) = (minutes / 60, minutes % 60);
    Some(if h == 0 {
        format!("{m} min")
    } else if m == 0 {
        format!("{h} h")
    } else {
        format!("{h} h {m} min")
    })
}

pub fn today() -> Option<NaiveDate> {
    let now = glaze_app::when::local(std::time::SystemTime::now());
    NaiveDate::from_ymd_opt(now.wYear.into(), now.wMonth.into(), now.wDay.into())
}

fn relative(s: &str, date: Option<NaiveDate>) -> Option<String> {
    let mut tokens = s.split_whitespace();
    let n = tokens.next()?.parse::<u64>().ok()?;
    let days = Days::new(match tokens.next()? {
        "day" | "days" => n,
        "week" | "weeks" => n.checked_mul(7)?,
        _ => return None,
    });
    match tokens.collect::<Vec<_>>().as_slice() {
        ["from", "today"] => date?.checked_add_days(days),
        ["ago"] => date?.checked_sub_days(days),
        _ => None,
    }
    .map(|d| d.to_string())
}

fn substitute(mut s: &str, names: &HashMap<String, String>) -> Option<String> {
    let mut out = String::new();
    while let Some(i) = s.find(char::is_alphabetic) {
        out.push_str(&s[..i]);
        s = &s[i..];
        let end = s
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(s.len());
        let word = &s[..end];
        if let Some(n) = names.get(word) {
            out.push_str(&format!("({n})"))
        } else {
            out.push_str(word)
        }
        if out.len() > 256 {
            return None;
        }
        s = &s[end..]
    }
    out.push_str(s);
    Some(out)
}

#[derive(Default)]
pub struct Results {
    pub answers: Vec<String>,
    pub money: bool,
}
pub fn solve(
    lines: &[String],
    format: &Format,
    rates: Option<&Rates>,
    date: Option<NaiveDate>,
) -> Results {
    let mut names = HashMap::new();
    let mut total = String::from("0");
    let mut count = 0;
    let mut results = Results::default();
    for line in lines {
        let raw = line.split("//").next().unwrap_or("").trim();
        let answer = (|| -> Option<String> {
            if raw.starts_with('#') || line.trim().is_empty() {
                count = 0;
                total = "0".into();
                return None;
            }
            if raw.is_empty() || raw.len() > 512 {
                return None;
            }
            let mut name = None;
            let mut expr = raw;
            if let Some((lhs, rhs)) = raw.split_once('=') {
                let key = lhs.trim();
                if !key.starts_with(char::is_alphabetic)
                    || !key.chars().all(|c| c.is_alphanumeric() || c == '_')
                {
                    return None;
                }
                name = Some(key);
                names.remove(&key.to_lowercase());
                expr = rhs.trim();
            }
            if expr.is_empty() || expr.ends_with(['=', '.', ',', '٫']) {
                return None;
            }
            let normalized = format.normalize(expr).to_lowercase();
            let s = substitute(&normalized, &names)?;
            if let Some(value) = duration(&s).or_else(|| relative(&s, date)) {
                return Some(value);
            }
            let aggregate = matches!(s.as_str(), "sum" | "average");
            let Answer { number, unit } = if aggregate {
                if count == 0 {
                    return None;
                }
                engine::evaluate(
                    &format!("{total}/{}", if s == "average" { count } else { 1 }),
                    None,
                )
                .ok()?
            } else {
                results.money |= engine::money(&s).is_some();
                engine::evaluate(&s, rates).ok()?
            };
            if unit.is_empty() {
                if !aggregate {
                    total = engine::evaluate(&format!("{total}+({number})"), None)
                        .ok()?
                        .number;
                    count += 1
                }
                if let Some(key) = name {
                    names.insert(key.to_lowercase(), number.clone());
                }
                names.insert("above".into(), number.clone());
            }
            Some(format!("{}{unit}", format.show(&number)))
        })();
        results.answers.push(answer.unwrap_or_default());
    }
    results
}

#[derive(Default)]
pub struct Book {
    pub lines: Vec<String>,
    pub results: Results,
    pub id: u32,
    pub last: u32,
    pub loading: bool,
    pub saving: bool,
    pub dirty: bool,
    pub error: String,
    pub closing: bool,
    pub requested: u32,
}
impl Book {
    fn load(id: u32) -> Result<Self> {
        let folder = glaze_config::dir()?.join("sheets");
        let mut last = 1;
        if folder.exists() {
            for entry in fs::read_dir(&folder)? {
                let p = entry?.path();
                if let Some(n) = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.parse::<u32>().ok())
                {
                    last = last.max(n)
                }
            }
        }
        let id = if id == 0 {
            fs::read_to_string(folder.join("last"))
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(last)
                .clamp(1, last)
        } else {
            id
        };
        let path = folder.join(format!("{id}.json"));
        let mut lines: Vec<String> = if path.try_exists()? {
            serde_json::from_slice(&fs::read(path)?)?
        } else {
            vec![]
        };
        ensure!(lines.len() <= 500, "This sheet is too large.");
        if lines.is_empty() {
            lines.push(String::new())
        }
        Ok(Self {
            lines,
            id,
            last: last.max(id),
            ..Self::default()
        })
    }
}
impl App {
    pub fn open_sheet(&mut self, id: u32) {
        if self.book.loading || self.book.saving || self.book.dirty {
            return;
        }
        self.book.requested = id;
        self.book.loading = true;
        self.handle.spawn("sheet-read", move |h| {
            h.send(Message::Sheet(Book::load(id)))
        });
    }
    pub fn recalculate(&mut self) {
        self.book.results = solve(&self.book.lines, &self.format, self.rates.as_ref(), today());
        if self.book.results.money
            && self.rates.is_none()
            && !self.offline
            && !self.window.is_headless()
        {
            self.rates(false)
        }
    }
    pub fn save_sheet(&mut self) {
        if self.window.is_headless() || self.book.id == 0 {
            return;
        }
        if self.book.saving {
            self.book.dirty = true;
            return;
        }
        self.book.saving = true;
        self.book.dirty = false;
        let id = self.book.id;
        let lines = self.book.lines.clone();
        self.handle.spawn("sheet-write", move |h| {
            let save = || -> Result<()> {
                let dir = glaze_config::dir()?.join("sheets");
                write_atomic(
                    &dir.join(format!("{id}.json")),
                    &serde_json::to_vec(&lines)?,
                )?;
                write_atomic(&dir.join("last"), id.to_string().as_bytes())
            };
            h.send(Message::Saved(save()))
        });
    }
    pub fn edit_line(&mut self, i: usize, s: &str) {
        if let Some(line) = self.book.lines.get_mut(i) {
            *line = s.into();
            self.recalculate();
            self.save_sheet()
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phrases() {
        let lines = [
            "# Home",
            "rent = 1200",
            "rent * 12 // annual",
            "20% off 80",
            "15% of 240",
            "5 ft 11 in in cm",
            "3 h 20 min + 45 min",
            "$40 in EUR",
            "2 weeks from today",
            "// notes",
            "rent *",
            "# More",
            "٠٫١",
            "0,2",
            "sum",
            "average",
            "above * 2",
            "9007199254740993.01 - 9007199254740993",
        ]
        .map(str::to_owned);
        let rates = serde_json::from_str(r#"{"rates":{"USD":1,"EUR":0.9}}"#).unwrap();
        for (decimal, group) in [(".", ","), (",", ".")] {
            let f = Format {
                decimal: decimal.into(),
                group: group.into(),
                sizes: vec![],
            };
            let result = solve(
                &lines,
                &f,
                Some(&rates),
                NaiveDate::from_ymd_opt(2024, 2, 20),
            );
            assert_eq!(
                result.answers,
                [
                    "",
                    "1200",
                    "14400",
                    "64",
                    "36",
                    "180.34 cm",
                    "4 h 5 min",
                    "36.00 EUR",
                    "2024-03-05",
                    "",
                    "",
                    "",
                    "0.1",
                    "0.2",
                    "0.3",
                    "0.15",
                    "0.3",
                    "0.01"
                ]
                .map(|s| s.replace('.', decimal))
            );
        }
    }
}

pub fn view(m: &App) -> glaze_app::glaze_ui::el::El<App> {
    use crate::view::small;
    use glaze_app::glaze_ui::{
        Role, TextRole,
        el::{self, Align, Axis, Clipboard, Handled, KeyCode, col, row, text, token},
    };
    let book = &m.book;
    let mut page = col().h(0.).grow(1.).gap(6.);
    if book.loading {
        return page.child(text("Opening sheet…"));
    }
    if !book.error.is_empty() {
        page = page.child(
            row()
                .align(Align::Center)
                .child(text(book.error.clone()).grow(1.).wrap(2))
                .child(small("Retry", |m| {
                    if !m.book.dirty {
                        m.open_sheet(m.book.requested)
                    } else {
                        m.save_sheet()
                    }
                })),
        )
    }
    if book.closing && book.dirty && !book.saving {
        page = page.child(small("Close without saving", |m| {
            m.book.dirty = false;
            m.window.close()
        }))
    }
    let mut lines = col().h(0.).grow(1.).scroll(Axis::Vertical).gap(3.);
    for (i, s) in book.lines.iter().enumerate() {
        let value = book.results.answers.get(i).cloned().unwrap_or_default();
        let mut line = row().align(Align::Center).gap(4.).h(36.).child(
            el::text_input(format!("line/{i}"))
                .label(format!("Line {}", i + 1))
                .value(s.clone())
                .w(0.)
                .grow(1.)
                .h_full()
                .pad_x(6.)
                .max_len(256)
                .font(if s.starts_with('#') {
                    TextRole::Headline
                } else {
                    TextRole::Body
                })
                .placeholder(if i == 0 { "Try rent = 1200" } else { "" })
                .on_input(move |m: &mut App, s| m.edit_line(i, s))
                .on_submit(move |m, _| {
                    if m.book.lines.len() < 500 {
                        m.book.lines.insert(i + 1, String::new());
                        m.edit_line(i + 1, "");
                        m.window.focus(format!("line/{}", i + 1))
                    }
                })
                .on_key(move |m, k, _| {
                    let next = match k {
                        KeyCode::UP if i > 0 => i - 1,
                        KeyCode::DOWN if i + 1 < m.book.lines.len() => i + 1,
                        KeyCode::BACKSPACE if i > 0 && m.book.lines[i].is_empty() => {
                            m.book.lines.remove(i);
                            m.recalculate();
                            m.save_sheet();
                            i - 1
                        }
                        _ => return Handled::No,
                    };
                    m.window.focus(format!("line/{next}"));
                    Handled::Yes
                }),
        );
        if !value.is_empty() {
            line = line.child(
                row()
                    .key(format!("answer/{i}"))
                    .role(Role::Button)
                    .label(format!("Copy {value}"))
                    .tooltip(value.clone())
                    .max_w(m.window.size().0 * 0.44)
                    .pad_x(6.)
                    .h_full()
                    .align(Align::Center)
                    .child(text(value.clone()).font(TextRole::Headline).min_w(0.))
                    .on_press(move |m: &mut App| {
                        if !m.window.is_headless() {
                            el::SystemClipboard.set(&value)
                        }
                    }),
            )
        }
        lines = lines.child(line)
    }
    let hint = if book.results.money {
        m.rates.as_ref().map_or_else(
            || {
                if m.offline {
                    "Connect and press F5 for rates".into()
                } else {
                    "Getting rates…".into()
                }
            },
            |r| format!("Exchange Rate API · {}", r.date()),
        )
    } else {
        "Enter adds a line   ·   # Heading   ·   // Note".into()
    };
    page.child(lines).child(
        text(hint)
            .color(token::SECONDARY)
            .font(TextRole::Footnote)
            .wrap(2),
    )
}
