//! What is on the board, kept in `%LOCALAPPDATA%\glaze\boards.json` until it is cleared.
use anyhow::{Result, ensure};
use glaze_app::{
    glaze_ui::{Point, Rgba},
    marks::{Dash, Fill, Form, Mark, Shape},
    pad::Page,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// More pages than anyone turns.
pub const MOST: usize = 24;
const VERSION: u32 = 1;

/// What is behind the drawing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backdrop {
    #[default]
    Screen,
    Dim,
    White,
    Dark,
}

impl Backdrop {
    pub fn next(self) -> Self {
        match self {
            Self::Screen => Self::Dim,
            Self::Dim => Self::White,
            Self::White => Self::Dark,
            Self::Dark => Self::Screen,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Screen => "the screen",
            Self::Dim => "the screen, dimmed",
            Self::White => "white",
            Self::Dark => "dark",
        }
    }
    pub fn colour(self) -> Rgba {
        match self {
            Self::Screen => Rgba::TRANSPARENT,
            Self::Dim => Rgba::new(0.0, 0.0, 0.0, 0.5),
            Self::White => Rgba::new(1.0, 1.0, 1.0, 1.0),
            Self::Dark => Rgba::new(0.09, 0.09, 0.1, 1.0),
        }
    }
}

/// A page, and how large the display was it was begun on: the marks count in its pixels.
#[derive(Debug, Default)]
pub struct Leaf {
    pub size: (f32, f32),
    pub page: Page,
}

#[derive(Debug)]
pub struct Boards {
    pub pages: Vec<Leaf>,
    /// The page that is open.
    pub at: usize,
    pub backdrop: Backdrop,
}
impl Default for Boards {
    fn default() -> Self {
        Self { pages: vec![Leaf::default()], at: 0, backdrop: Backdrop::Screen }
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    at: usize,
    backdrop: Backdrop,
    pages: Vec<KeptPage>,
}
#[derive(Serialize, Deserialize)]
struct KeptPage {
    size: (f32, f32),
    marks: Vec<KeptMark>,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Pen,
    Highlight,
    Box,
    Ellipse,
    Diamond,
    Line,
    Arrow,
    Cover,
    Blur,
    Text,
    Step,
}
const FORMS: [(Kind, Form); 7] = [
    (Kind::Box, Form::Box),
    (Kind::Ellipse, Form::Ellipse),
    (Kind::Diamond, Form::Diamond),
    (Kind::Line, Form::Line),
    (Kind::Arrow, Form::Arrow),
    (Kind::Cover, Form::Cover),
    (Kind::Blur, Form::Blur),
];
#[derive(Serialize, Deserialize)]
struct KeptMark {
    kind: Kind,
    points: Vec<(f32, f32)>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    text: String,
    #[serde(default, skip_serializing_if = "is_none")]
    number: usize,
    /// As in "#ff3b30".
    colour: String,
    width: f32,
    /// 1: dashed, 2: dotted.
    #[serde(default, skip_serializing_if = "is_none")]
    dash: usize,
    /// 1: lightly, 2: all of it.
    #[serde(default, skip_serializing_if = "is_none")]
    fill: usize,
}
fn is_none(n: &usize) -> bool {
    *n == 0
}
const DASHES: [Dash; 3] = [Dash::Solid, Dash::Dashed, Dash::Dotted];
const FILLS: [Fill; 3] = [Fill::None, Fill::Soft, Fill::Solid];

/// A tenth of a pixel is as fine as anyone sees.
fn short(n: f32) -> f32 {
    (n * 10.0).round() / 10.0
}

impl KeptMark {
    fn of(mark: &Mark) -> Self {
        let (kind, points, text, number) = match &mark.shape {
            Shape::Pen(points) => (Kind::Pen, points.clone(), "", 0),
            Shape::Highlight(points) => (Kind::Highlight, points.clone(), "", 0),
            Shape::Text(at, text) => (Kind::Text, vec![*at], &**text, 0),
            Shape::Step(at, number) => (Kind::Step, vec![*at], "", *number),
            Shape::Form(form, a, b) => {
                let kind = FORMS.iter().find(|(_, is)| is == form).map_or(Kind::Box, |(kind, _)| *kind);
                (kind, vec![*a, *b], "", 0)
            }
        };
        let [r, g, b] = [mark.colour.r, mark.colour.g, mark.colour.b].map(|v| (v * 255.0).round() as u8);
        Self {
            kind,
            points: points.iter().map(|p| (short(p.x), short(p.y))).collect(),
            text: text.into(),
            number,
            colour: format!("#{r:02x}{g:02x}{b:02x}"),
            width: short(mark.width),
            dash: mark.dash as usize,
            fill: mark.fill as usize,
        }
    }
    /// What it is of; nothing when it can't be drawn.
    fn mark(self) -> Option<Mark> {
        let points: Vec<Point> = self.points.iter().map(|(x, y)| Point::new(*x, *y)).collect();
        let first = *points.first()?;
        let shape = match self.kind {
            Kind::Pen => Shape::Pen(points),
            Kind::Highlight => Shape::Highlight(points),
            Kind::Text => Shape::Text(first, self.text.into()),
            Kind::Step => Shape::Step(first, self.number),
            kind => {
                let (_, form) = FORMS.iter().find(|(is, _)| *is as u8 == kind as u8)?;
                Shape::Form(*form, first, *points.get(1)?)
            }
        };
        let ink = u32::from_str_radix(self.colour.strip_prefix('#')?, 16).ok()?;
        let part = |shift: u32| ((ink >> shift) & 0xff) as f32 / 255.0;
        let mut mark = Mark::new(shape, Rgba::new(part(16), part(8), part(0), 1.0), self.width.clamp(0.1, 400.0));
        (mark.dash, mark.fill) = (*DASHES.get(self.dash)?, *FILLS.get(self.fill)?);
        Some(mark)
    }
}

impl Boards {
    pub fn read(path: &Path) -> Self {
        let text = match std::fs::read(path) {
            Ok(text) => text,
            Err(_) => return Self::default(),
        };
        Self::parse(&text).unwrap_or_else(|error| {
            // Someone's drawings may still be in there.
            log::warn!("reading the boards: {error:#}");
            let _ = std::fs::rename(path, path.with_extension("unread.json"));
            Self::default()
        })
    }
    fn parse(text: &[u8]) -> Result<Self> {
        let file: File = serde_json::from_slice(text)?;
        ensure!(file.version == VERSION, "a newer Glaze wrote them");
        let mut pages: Vec<Leaf> = file
            .pages
            .into_iter()
            .map(|kept| Leaf {
                size: kept.size,
                page: Page::new(kept.marks.into_iter().filter_map(KeptMark::mark).collect()),
            })
            .collect();
        if pages.is_empty() {
            pages.push(Leaf::default());
        }
        Ok(Self { at: file.at.min(pages.len() - 1), pages, backdrop: file.backdrop })
    }
    fn text(&self) -> Result<Vec<u8>> {
        let page = |leaf: &Leaf| KeptPage { size: leaf.size, marks: leaf.page.marks.iter().map(KeptMark::of).collect() };
        let pages = self.pages.iter().map(page).collect();
        Ok(serde_json::to_vec(&File { version: VERSION, at: self.at, backdrop: self.backdrop, pages })?)
    }
    pub fn write(&self, path: &Path) -> Result<()> {
        glaze_bars::files::write_atomic(path, &self.text()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glaze_app::{glaze_ui::Rect, pad::samples};

    #[test]
    fn a_board_comes_back_as_it_was_and_an_unreadable_one_is_put_aside() {
        let folder = std::env::temp_dir().join(format!("glaze-boards-test-{}", std::process::id()));
        let path = folder.join("boards.json");
        let mut boards = Boards { backdrop: Backdrop::White, at: 1, ..Boards::default() };
        let marks = samples(Rect::new(0.0, 0.0, 1000.0, 800.0), 1.0);
        boards.pages.push(Leaf { size: (1000.0, 800.0), page: Page::new(marks.clone()) });
        boards.write(&path).unwrap();
        let back = Boards::read(&path);
        assert_eq!((back.pages.len(), back.at, back.backdrop), (2, 1, Backdrop::White));
        let page = &back.pages[1];
        assert_eq!((page.size, page.page.marks.len()), ((1000.0, 800.0), marks.len()));
        for (was, is) in marks.iter().zip(&page.page.marks) {
            assert_eq!((was.dash, was.fill), (is.dash, is.fill));
            assert!((was.colour.g - is.colour.g).abs() < 0.01 && (was.frame().left - is.frame().left).abs() < 1.0);
        }
        // Written again it is the same, whatever was rounded.
        assert_eq!(back.text().unwrap(), Boards::parse(&back.text().unwrap()).unwrap().text().unwrap());
        std::fs::write(&path, "{\"version\": 9}").unwrap();
        assert_eq!(Boards::read(&path).pages.len(), 1);
        assert!(!path.exists() && folder.join("boards.unread.json").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
