//! Where each item of a list stands: rows of one or more items, under a heading for each group
//! when the list is grouped. Drawing, the keyboard, scrolling and the selection box all ask here.
use crate::model::{Column, Entry, Size, Sort};
use std::{cmp::Ordering, ops::Range};

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub label: String,
    pub items: Range<usize>,
    /// Where its heading starts.
    top: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    count: usize,
    pub columns: usize,
    pub row: f32,
    heading: f32,
    /// In list order; empty when the list is not grouped.
    pub groups: Vec<Group>,
}

impl Rows {
    pub fn new(
        count: usize,
        columns: usize,
        row: f32,
        heading: f32,
        labels: Vec<(String, usize)>,
    ) -> Self {
        let mut rows = Self {
            count,
            columns: columns.max(1),
            row,
            heading,
            groups: Vec::with_capacity(labels.len()),
        };
        let (mut first, mut top) = (0, 0.0);
        for (label, items) in labels {
            rows.groups.push(Group {
                label,
                items: first..first + items,
                top,
            });
            first += items;
            top += heading + rows.lines(items);
        }
        rows
    }

    fn lines(&self, items: usize) -> f32 {
        items.div_ceil(self.columns.max(1)) as f32 * self.row
    }

    /// The items around `index` that share its heading, and where their first row starts.
    fn span(&self, index: usize) -> (Range<usize>, f32) {
        let after = self.groups.partition_point(|g| g.items.start <= index);
        match after.checked_sub(1).map(|i| &self.groups[i]) {
            Some(group) => (group.items.clone(), group.top + self.heading),
            None => (0..self.count, 0.0),
        }
    }

    pub fn height(&self) -> f32 {
        self.groups.last().map_or(self.lines(self.count), |g| {
            g.top + self.heading + self.lines(g.items.len())
        })
    }

    pub fn top(&self, index: usize) -> f32 {
        let (items, top) = self.span(index);
        top + ((index - items.start) / self.columns.max(1)) as f32 * self.row
    }

    /// What to scroll into view for `index`: its row, and the heading above a group's first row.
    pub fn reveal(&self, index: usize) -> (f32, f32) {
        let top = self.top(index);
        let (items, _) = self.span(index);
        let first = !self.groups.is_empty() && index - items.start < self.columns.max(1);
        (top - if first { self.heading } else { 0.0 }, top + self.row)
    }

    /// The first item of the row at `y`, or of the next one when a heading is there.
    pub fn at(&self, y: f32) -> usize {
        let after = self.groups.partition_point(|g| g.top <= y);
        let (items, top) = match after.checked_sub(1).map(|i| &self.groups[i]) {
            Some(group) => (group.items.clone(), group.top + self.heading),
            None => (0..self.count, 0.0),
        };
        let row = ((y - top) / self.row.max(1.0)).floor().max(0.0) as usize;
        let last = items.len().saturating_sub(1) / self.columns.max(1);
        items.start + row.min(last) * self.columns.max(1)
    }

    /// Every row that touches `from..to`, plus one at each edge. The cost follows what is
    /// visible, not how long the list is.
    pub fn visible(&self, from: f32, to: f32) -> Vec<(f32, Range<usize>)> {
        let columns = self.columns.max(1);
        let mut out = Vec::new();
        let mut add = |items: Range<usize>, top: f32| {
            let lines = items.len().div_ceil(columns);
            let start = ((from - top) / self.row).floor().max(0.0) as usize;
            let end = ((to - top) / self.row).ceil().max(0.0) as usize + 1;
            for line in start.saturating_sub(1).min(lines)..end.min(lines) {
                let first = items.start + line * columns;
                out.push((
                    top + line as f32 * self.row,
                    first..(first + columns).min(items.end),
                ));
            }
        };
        if self.groups.is_empty() {
            add(0..self.count, 0.0);
            return out;
        }
        let first = self.groups.partition_point(|g| g.top <= from);
        for group in &self.groups[first.saturating_sub(1)..] {
            if group.top > to + self.row {
                break;
            }
            add(group.items.clone(), group.top + self.heading);
        }
        out
    }

    /// The headings that touch `from..to`, with where each starts.
    pub fn headings(&self, from: f32, to: f32) -> impl Iterator<Item = (usize, f32)> {
        self.groups
            .iter()
            .enumerate()
            .filter(move |(_, g)| g.top + self.heading > from && g.top < to)
            .map(|(i, g)| (i, g.top))
    }

    /// The items of the group whose heading is at `y`.
    pub fn heading_at(&self, y: f32) -> Option<Range<usize>> {
        let group = &self.groups[self.groups.partition_point(|g| g.top <= y).checked_sub(1)?];
        (y < group.top + self.heading).then(|| group.items.clone())
    }

    /// The item one row up or down in the same column, or the closest one.
    pub fn step(&self, index: usize, down: bool) -> usize {
        let columns = self.columns.max(1);
        let (items, _) = self.span(index);
        let column = (index - items.start) % columns;
        if down {
            let last_line = (items.len().saturating_sub(1)) / columns;
            if (index - items.start) / columns < last_line {
                return (index + columns).min(items.end - 1);
            }
            if items.end >= self.count {
                return index;
            }
            let (next, _) = self.span(items.end);
            return (next.start + column).min(next.end - 1);
        }
        if index - items.start >= columns {
            return index - columns;
        }
        if items.start == 0 {
            return index;
        }
        let (previous, _) = self.span(items.start - 1);
        let line = (previous.len() - 1) / columns * columns;
        (previous.start + line + column).min(previous.end - 1)
    }

    /// The items inside a box, given in the list's own coordinates.
    pub fn inside(&self, area: glaze_ui::Rect, width: f32) -> impl Iterator<Item = usize> {
        let cell = (width / self.columns.max(1) as f32).max(1.0);
        self.visible(area.top, area.bottom)
            .into_iter()
            .filter(move |(top, _)| *top < area.bottom && top + self.row > area.top)
            .flat_map(move |(_, items)| {
                let first = items.start;
                items.filter(move |i| {
                    let left = (i - first) as f32 * cell;
                    left < area.right && left + cell > area.left
                })
            })
    }
}

/// Today's start, and how far local time is from UTC, both in Windows' 100 ns units.
#[derive(Clone, Copy, Debug, Default)]
pub struct Days {
    pub midnight: i64,
    pub offset: i64,
}
const DAY: i64 = 864_000_000_000;

impl Days {
    /// The calendar year of a Windows time, in local time.
    fn year(self, time: i64) -> i64 {
        // Days since 1 March of year 0, in the calendar's cycle of 400 years. Windows counts
        // from 1601. See Howard Hinnant's `civil_from_days`.
        let days = (time + self.offset).div_euclid(DAY) + 584_694;
        let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
        let day_of_year = day - (365 * year + year / 4 - year / 100);
        era * 400 + year + (day_of_year >= 306) as i64
    }
}

/// How a grouped list is cut up. Groups follow the sort's direction when both use one column;
/// otherwise the newest, the largest and the first letter come first.
pub struct Grouping {
    column: Column,
    reversed: bool,
    days: Days,
    this_year: i64,
}

impl Grouping {
    pub fn new(sort: Sort, days: Days) -> Option<Self> {
        let column = sort.group?;
        let natural = match column {
            Column::Modified | Column::Size => sort.column != column || sort.descending,
            Column::Name | Column::Type => sort.column != column || !sort.descending,
        };
        Some(Self {
            column,
            reversed: !natural,
            days,
            this_year: days.year(days.midnight),
        })
    }

    fn rank(&self, entry: &Entry) -> i64 {
        match self.column {
            Column::Type => !entry.directory as i64,
            Column::Name => match entry.name.chars().next().map(|c| c.to_uppercase()) {
                Some(mut c) => match c.next().unwrap_or(' ') {
                    c if c.is_ascii_digit() => 1,
                    c if c.is_alphabetic() => 2 + c as i64,
                    _ => 0,
                },
                None => 0,
            },
            Column::Size => match entry.size {
                Some(Size::Exact(bytes) | Size::LowerBound(bytes)) => match bytes {
                    0 => 6,
                    1..=16_383 => 5,
                    16_384..=1_048_575 => 4,
                    1_048_576..=134_217_727 => 3,
                    134_217_728..=1_073_741_823 => 2,
                    _ => 1,
                },
                _ => 7,
            },
            Column::Modified => {
                let (time, midnight) = (entry.modified as i64, self.days.midnight);
                if time == 0 {
                    i64::MAX
                } else if time >= midnight {
                    0
                } else if time >= midnight - DAY {
                    1
                } else if time >= midnight - 7 * DAY {
                    2
                } else if time >= midnight - 30 * DAY {
                    3
                } else {
                    4 + (self.this_year - self.days.year(time)).max(0)
                }
            }
        }
    }

    pub fn compare(&self, a: &Entry, b: &Entry) -> Ordering {
        let order = self.rank(a).cmp(&self.rank(b)).then_with(|| {
            if self.column == Column::Type {
                a.kind.cmp(&b.kind)
            } else {
                Ordering::Equal
            }
        });
        if self.reversed {
            order.reverse()
        } else {
            order
        }
    }

    fn label(&self, entry: &Entry) -> String {
        let rank = self.rank(entry);
        match self.column {
            Column::Type if entry.directory => "Folders".into(),
            Column::Type if entry.kind.is_empty() => "Files".into(),
            Column::Type => entry.kind.clone(),
            Column::Name => match rank {
                0 => "Symbols".into(),
                1 => "0–9".into(),
                _ => entry
                    .name
                    .chars()
                    .next()
                    .into_iter()
                    .flat_map(char::to_uppercase)
                    .take(1)
                    .collect(),
            },
            Column::Size => match rank {
                1 => "1 GB and more",
                2 => "128 MB to 1 GB",
                3 => "1 MB to 128 MB",
                4 => "16 KB to 1 MB",
                5 => "Under 16 KB",
                6 => "Empty",
                _ => "Size not known",
            }
            .into(),
            Column::Modified => match rank {
                i64::MAX => "No date".into(),
                0 => "Today".into(),
                1 => "Yesterday".into(),
                2 => "Last 7 days".into(),
                3 => "Last 30 days".into(),
                4 => "Earlier this year".into(),
                years => (self.this_year - (years - 4)).to_string(),
            },
        }
    }

    /// The groups of a list already in this order: each one's name and how many it holds.
    pub fn spans(&self, entries: &[Entry]) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        let mut last = None;
        for entry in entries {
            let kind = (self.column == Column::Type).then_some(entry.kind.as_str());
            let group = Some((self.rank(entry), kind));
            match out.last_mut() {
                Some((_, count)) if last == group => *count += 1,
                _ => out.push((self.label(entry), 1)),
            }
            last = group;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(groups: &[(&str, usize)]) -> Vec<(String, usize)> {
        groups.iter().map(|(l, n)| ((*l).into(), *n)).collect()
    }

    #[test]
    fn rows_without_groups_are_a_plain_grid() {
        let list = Rows::new(100_000, 4, 30.0, 40.0, Vec::new());
        assert_eq!(list.height(), 25_000.0 * 30.0);
        assert_eq!((list.top(0), list.top(4), list.top(9)), (0.0, 30.0, 60.0));
        assert_eq!((list.at(0.0), list.at(65.0), list.at(1e9)), (0, 8, 99_996));
        assert_eq!((list.step(5, true), list.step(5, false)), (9, 1));
        assert_eq!((list.step(2, false), list.step(99_998, true)), (2, 99_998));
        let seen = list.visible(3_000.0, 3_600.0);
        assert!(seen.len() <= 23, "only what shows: {}", seen.len());
        assert!(
            seen.iter()
                .any(|(top, items)| (*top, items.start) == (3_000.0, 400))
        );
    }

    #[test]
    fn groups_start_on_a_row_of_their_own_under_a_heading() {
        // A: 0 1 2 / 3 4     B: 5     C: 6 7 8 / 9
        let list = Rows::new(10, 3, 30.0, 40.0, labels(&[("A", 5), ("B", 1), ("C", 4)]));
        assert_eq!(list.height(), 3.0 * 40.0 + 5.0 * 30.0);
        assert_eq!(
            (list.top(0), list.top(4), list.top(5), list.top(9)),
            (40.0, 70.0, 140.0, 240.0)
        );
        assert_eq!(
            list.reveal(5),
            (100.0, 170.0),
            "a first row brings its heading"
        );
        assert_eq!(list.reveal(9), (240.0, 270.0));
        assert_eq!(
            (list.at(0.0), list.at(75.0), list.at(110.0), list.at(1e6)),
            (0, 3, 5, 9)
        );
        assert_eq!(list.heading_at(20.0), Some(0..5));
        assert_eq!(list.heading_at(50.0), None);
        assert_eq!(list.heading_at(175.0), Some(6..10));
        // Down and up keep the column, or take the closest item.
        let down = [2, 4, 5, 6, 9]
            .windows(2)
            .all(|w| list.step(w[0], true) == w[1]);
        assert!(down);
        assert_eq!(
            (
                list.step(9, false),
                list.step(6, false),
                list.step(5, false)
            ),
            (6, 5, 3)
        );
        let all: Vec<_> = list
            .visible(0.0, 300.0)
            .into_iter()
            .flat_map(|(_, i)| i)
            .collect();
        assert_eq!(all, (0..10).collect::<Vec<_>>(), "each item once");
        let box_ = glaze_ui::Rect::new(110.0, 60.0, 80.0, 160.0);
        assert_eq!(
            list.inside(box_, 300.0).collect::<Vec<_>>(),
            [1, 4, 7],
            "one column of the grid"
        );
    }

    fn entry(name: &str, kind: &str, size: u64, modified: i64) -> Entry {
        Entry {
            path: name.into(),
            name: name.into(),
            directory: kind == "Folder",
            size: (kind != "Folder").then_some(Size::Exact(size)),
            modified: modified as u64,
            kind: kind.into(),
            hidden: false,
            from: None,
        }
    }

    #[test]
    fn a_list_is_cut_by_date_size_type_or_name() {
        // 2026-03-02 00:00 in a zone two hours ahead of UTC.
        let day = 134_774 + 20_514;
        let days = Days {
            midnight: day * DAY - DAY / 12,
            offset: DAY / 12,
        };
        assert_eq!(days.year(days.midnight), 2026);
        assert_eq!(days.year(days.midnight - 60 * DAY - 1), 2025);
        assert_eq!((days.year(0), days.year(134_774 * DAY)), (1601, 1970));
        let at = |back: i64| days.midnight - back * DAY + 1;
        let mut list = vec![
            entry("old.txt", "TXT file", 5, at(900)),
            entry("today.png", "PNG file", 5_000_000, at(0)),
            entry("Work", "Folder", 0, at(0)),
            entry("yesterday.png", "PNG file", 0, at(1)),
            entry("week.txt", "TXT file", 700_000_000, at(5)),
            entry("month.txt", "TXT file", 3_000_000_000, at(20)),
            entry("7.txt", "TXT file", 20_000, at(55)),
        ];
        let cut = |list: &mut Vec<Entry>, sort: Sort| {
            let groups = Grouping::new(sort, days).unwrap();
            list.sort_by(|a, b| groups.compare(a, b).then_with(|| sort.compare(a, b)));
            groups.spans(list)
        };
        let by = |group, column, descending| Sort {
            column,
            descending,
            group: Some(group),
        };
        let date = by(Column::Modified, Column::Name, false);
        assert_eq!(
            cut(&mut list, date),
            labels(&[
                ("Today", 2),
                ("Yesterday", 1),
                ("Last 7 days", 1),
                ("Last 30 days", 1),
                ("Earlier this year", 1),
                ("2023", 1),
            ])
        );
        assert_eq!(list[0].name, "Work", "folders first within a group");
        let oldest = by(Column::Modified, Column::Modified, false);
        assert_eq!(
            cut(&mut list, oldest)[0].0,
            "2023",
            "the sort's own direction"
        );
        assert_eq!(
            cut(&mut list, by(Column::Type, Column::Name, true)),
            labels(&[("Folders", 1), ("PNG file", 2), ("TXT file", 4)])
        );
        assert_eq!(
            cut(&mut list, by(Column::Size, Column::Name, false)),
            labels(&[
                ("1 GB and more", 1),
                ("128 MB to 1 GB", 1),
                ("1 MB to 128 MB", 1),
                ("16 KB to 1 MB", 1),
                ("Under 16 KB", 1),
                ("Empty", 1),
                ("Size not known", 1),
            ])
        );
        let names = cut(&mut list, by(Column::Name, Column::Name, false));
        assert_eq!(names[0], ("0–9".into(), 1));
        assert_eq!(names.last().unwrap().0, "Y");
        assert_eq!(Grouping::new(Sort::default(), days).is_none(), true);
    }
}
