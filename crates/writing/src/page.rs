use crate::style::{self, Next};
use anyhow::{Result, ensure};
use glaze_ui::el::Modifiers;
use windows::{
    Win32::{
        Foundation::POINT,
        UI::Controls::{EM_CHARFROMPOS, EM_REPLACESEL, EM_SCROLLCARET, RichEdit::*},
    },
    core::HSTRING,
};

/// A RichEdit somebody writes in. Places are its own: UTF-16 units, each line's end one of them.
pub trait Page {
    /// Sends one message now, on the page's own thread. What the pointers in `w` and `l` point to
    /// must be what the message asks for.
    fn send(&self, msg: u32, w: usize, l: isize) -> isize;

    fn len(&self) -> isize {
        let args = GETTEXTLENGTHEX { flags: GTL_NUMCHARS | GTL_PRECISE, codepage: 1200 };
        self.send(EM_GETTEXTLENGTHEX, &raw const args as usize, 0)
    }
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn wide(&self) -> Result<Vec<u16>> {
        let n = usize::try_from(self.len())?;
        let mut buf = vec![0u16; n + 1];
        let args = GETTEXTEX { cb: u32::try_from(buf.len() * 2)?, codepage: 1200, ..Default::default() };
        let count = self.send(EM_GETTEXTEX, &raw const args as usize, buf.as_mut_ptr() as isize);
        ensure!(count == n as isize, "Could not read the whole document.");
        buf.truncate(n);
        Ok(buf)
    }
    fn text(&self) -> Result<String> {
        Ok(String::from_utf16(&self.wide()?)?.replace(['\r', '\u{b}'], "\n"))
    }
    fn selection(&self) -> CHARRANGE {
        let mut range = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &raw mut range as isize);
        range
    }
    /// Chooses a stretch without moving the page.
    fn choose(&self, start: i32, end: i32) {
        let range = CHARRANGE { cpMin: start, cpMax: end };
        self.send(EM_EXSETSEL, 0, &raw const range as isize);
    }
    /// Chooses a stretch and brings it into sight.
    fn select(&self, start: i32, end: i32) {
        self.choose(start, end);
        self.send(EM_SCROLLCARET, 0, 0);
    }
    fn replace(&self, s: &str) {
        let text = HSTRING::from(s.replace('\n', "\r"));
        self.send(EM_REPLACESEL, 1, text.as_ptr() as isize);
    }
    /// Puts text over a stretch, as one step to undo. The caret goes after it.
    fn put(&self, start: i32, end: i32, text: &str) {
        self.choose(start, end);
        self.replace(text);
    }
    fn selected(&self) -> String {
        String::from_utf16_lossy(&self.selected_units()).replace(['\r', '\u{b}'], "\n")
    }
    /// Only what is chosen, without reading the rest of a long text.
    fn selected_units(&self) -> Vec<u16> {
        let range = self.selection();
        if range.cpMin >= range.cpMax {
            return Vec::new();
        }
        let mut units = vec![0u16; (range.cpMax - range.cpMin) as usize + 1];
        let mut request = TEXTRANGEW { chrg: range, lpstrText: windows::core::PWSTR(units.as_mut_ptr()) };
        let n = self.send(EM_GETTEXTRANGE, 0, &raw mut request as isize);
        units.truncate(n.max(0) as usize);
        units
    }
    /// The paragraph a place is in: where it begins, and its text.
    fn paragraph(&self, at: i32) -> Option<(i32, String)> {
        let all = self.wide().ok()?;
        let at = (at.max(0) as usize).min(all.len());
        let start = all[..at].iter().rposition(|c| *c == 13).map_or(0, |i| i + 1);
        let end = all[at..].iter().position(|c| *c == 13).map_or(all.len(), |i| at + i);
        Some((start as i32, String::from_utf16_lossy(&all[start..end])))
    }
    /// The place nearest a point.
    fn character(&self, point: POINT) -> i32 {
        self.send(EM_CHARFROMPOS, 0, &raw const point as isize) as i32
    }

    /// Enter goes on with a list or ends it, and Tab moves an item in or out, where `lists` are
    /// written. Whether the key did something here that the editor would do otherwise.
    fn typed(&self, key: u16, mods: Modifiers, lists: bool) -> bool {
        match key {
            13 => {
                let next = if lists && !mods.shift { self.next_item() } else { None };
                match next {
                    Some((start, end, Next::Stop)) => self.put(start, end, ""),
                    Some((_, _, Next::Begin(mark))) => self.replace(&format!("\n{mark}")),
                    // Shift+Enter would put in a mark that files don't have.
                    None if mods.shift => self.replace("\n"),
                    None => return false,
                }
                true
            }
            9 if lists && !mods.alt => self.indent(mods.shift),
            _ => false,
        }
    }
    /// What Enter does when the caret is in an item, and the item's place.
    fn next_item(&self) -> Option<(i32, i32, Next)> {
        let range = self.selection();
        let (start, line) = self.paragraph(range.cpMax)?;
        let mark = style::marker(&line)?;
        // Before the item's words, Enter makes room above it.
        (range.cpMin == range.cpMax && range.cpMax - start >= mark as i32).then_some(())?;
        Some((start, start + line.encode_utf16().count() as i32, style::enter(&line)?))
    }
    /// Moves an item in or out of the one above it.
    fn indent(&self, out: bool) -> bool {
        let range = self.selection();
        let Some((start, line)) = self.paragraph(range.cpMax) else { return false };
        if style::marker(&line).is_none() {
            return false;
        }
        let by = if out { -((line.len() - line.trim_start_matches(' ').len()).min(4) as i32) } else { 4 };
        if out {
            self.put(start, start - by, "");
        } else {
            self.put(start, start, "    ");
        }
        let at = (range.cpMax + by).max(start);
        self.select(at, at);
        true
    }
    /// Puts marks around the chosen words, or takes them away.
    fn mark(&self, mark: &str) {
        let range = self.selection();
        let text = self.selected();
        let len = mark.len() as i32;
        if let Some(inside) = text.strip_prefix(mark).and_then(|t| t.strip_suffix(mark)) {
            self.replace(inside);
            self.select(range.cpMin, range.cpMax - 2 * len);
        } else {
            self.replace(&format!("{mark}{text}{mark}"));
            self.select(range.cpMin + len, range.cpMax + len);
        }
    }
    /// Ticks the task whose box is at `point`, or takes the tick away. The caret stays.
    fn tick(&self, point: POINT) -> bool {
        let at = self.character(point);
        let Some((start, line)) = self.paragraph(at) else { return false };
        let Some(mark) = style::marker(&line).filter(|m| line[..*m].ends_with("] ")) else { return false };
        let inside = start + mark as i32 - 3;
        if !(inside - 1..=inside + 1).contains(&at) {
            return false;
        }
        let old = self.selection();
        let done = line.as_bytes()[mark - 3] != b' ';
        self.put(inside, inside + 1, if done { " " } else { "x" });
        self.choose(old.cpMin, old.cpMax);
        true
    }
}
