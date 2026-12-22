use anyhow::{Context, Result, ensure};
use regex::RegexBuilder;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Find,
    Replace,
    Line,
    Font,
    Recent,
    Close,
    Disk,
    Options,
    Encoding,
    Endings,
}
#[derive(Default, Clone)]
pub struct Search {
    pub query: String,
    pub replacement: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Next,
    Previous,
    Replace,
    All,
    Line,
}

pub struct Match {
    pub start: i32,
    pub end: i32,
    pub insert: Option<String>,
}
impl Search {
    pub fn run(&self, s: &str, selection: (i32, i32), task: Task) -> Result<Match> {
        if task == Task::Line {
            let n = self
                .query
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|&n| n > 0)
                .context("Enter a line number.")?;
            let offset = if n == 1 {
                0
            } else {
                s.match_indices('\n')
                    .nth(n - 2)
                    .context("That line is past the end.")?
                    .0
                    + 1
            };
            let start = s[..offset].encode_utf16().count() as i32;
            return Ok(Match {
                start,
                end: start,
                insert: None,
            });
        }
        ensure!(!self.query.is_empty(), "Enter text to find.");
        let mut pattern = if self.regex {
            self.query.clone()
        } else {
            regex::escape(&self.query)
        };
        if self.word {
            pattern = format!(r"\b(?:{pattern})\b")
        }
        let re = RegexBuilder::new(&pattern)
            .case_insensitive(!self.case)
            .multi_line(true)
            .size_limit(2 << 20)
            .build()
            .context("Check the pattern.")?;
        ensure!(re.is_match(s), "No matches.");
        if task == Task::All {
            let insert = if self.regex {
                re.replace_all(s, &self.replacement)
            } else {
                re.replace_all(s, regex::NoExpand(&self.replacement))
            };
            return Ok(Match {
                start: 0,
                end: -1,
                insert: Some(insert.into_owned()),
            });
        }
        let byte = |index: i32| {
            let mut offset = 0;
            if index <= 0 {
                return 0;
            }
            for (i, c) in s.char_indices() {
                offset += c.len_utf16() as i32;
                if offset >= index {
                    return i + c.len_utf8();
                }
            }
            s.len()
        };
        let hit = if task == Task::Previous {
            let limit = byte(selection.0);
            re.find_iter(s)
                .take_while(|m| m.end() <= limit)
                .last()
                .or_else(|| re.find_iter(s).last())
        } else {
            re.find_at(
                s,
                byte(if task == Task::Replace {
                    selection.0
                } else {
                    selection.1
                }),
            )
            .or_else(|| re.find(s))
        }
        .context("No matches.")?;
        let start = s[..hit.start()].encode_utf16().count() as i32;
        let end = start + hit.as_str().encode_utf16().count() as i32;
        let insert = if task == Task::Replace {
            if self.regex {
                let mut out = String::new();
                re.captures_at(s, hit.start())
                    .context("No matches.")?
                    .expand(&self.replacement, &mut out);
                Some(out)
            } else {
                Some(self.replacement.clone())
            }
        } else {
            None
        };
        Ok(Match { start, end, insert })
    }
}
#[test]
fn unicode_search_offsets() {
    let q = Search {
        query: "(go)".into(),
        replacement: "$1!".into(),
        word: true,
        regex: true,
        ..Default::default()
    };
    let found = q.run("🚀 gone GO", (0, 0), Task::Replace).unwrap();
    assert_eq!(
        (found.start, found.end, found.insert),
        (8, 10, Some("GO!".into()))
    );
}
