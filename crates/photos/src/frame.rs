//! A picture on a background, with room around it, soft corners and a shadow: for showing a
//! screenshot to others. The editor and the saved file draw it with the same operations.
use glaze_app::{
    glaze_ui::{
        DisplayList, Image, Op, Rect, Rgba, Ui,
        paint::{Gradient, GradientStop},
        render,
    },
    picture,
};
use std::sync::Arc;

/// What the canvas is shaped like.
pub const SHAPES: [(&str, Option<f32>); 6] = [
    ("Any", None),
    ("16 : 9", Some(16.0 / 9.0)),
    ("4 : 3", Some(4.0 / 3.0)),
    ("Square", Some(1.0)),
    ("4 : 5", Some(4.0 / 5.0)),
    ("9 : 16", Some(9.0 / 16.0)),
];

pub struct Paper {
    pub name: &'static str,
    pub stops: [GradientStop; 2],
}

const fn paper(name: &'static str, from: (u8, u8, u8), to: (u8, u8, u8)) -> Paper {
    const fn stop(offset: f32, (r, g, b): (u8, u8, u8)) -> GradientStop {
        GradientStop { offset, color: Rgba::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0) }
    }
    Paper { name, stops: [stop(0.0, from), stop(1.0, to)] }
}

pub static PAPERS: [Paper; 9] = [
    paper("White", (250, 250, 251), (250, 250, 251)),
    paper("Mist", (226, 231, 239), (194, 205, 222)),
    paper("Sky", (176, 210, 248), (118, 160, 232)),
    paper("Lilac", (208, 196, 240), (150, 150, 226)),
    paper("Peach", (253, 218, 194), (240, 160, 164)),
    paper("Mint", (200, 236, 216), (120, 192, 180)),
    paper("Sand", (238, 226, 205), (212, 188, 152)),
    paper("Night", (52, 62, 96), (22, 27, 46)),
    paper("Black", (22, 22, 24), (22, 22, 24)),
];
/// From the upper left to the lower right.
pub const SLANT: f32 = std::f32::consts::FRAC_PI_4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Behind {
    /// The picture itself, blurred until only its colours are left.
    Itself,
    /// The desktop's wallpaper.
    Desktop,
    /// One of [`PAPERS`].
    Paper(usize),
}

/// `room`, `corners` and `shadow` are from 0 to 1 and count by the picture's own size, so it looks
/// the same on a small capture and on a whole screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub behind: Behind,
    /// One of [`SHAPES`].
    pub shape: usize,
    pub room: f32,
    pub corners: f32,
    pub shadow: f32,
}

impl Default for Frame {
    fn default() -> Self {
        Self { behind: Behind::Itself, shape: 0, room: 0.3, corners: 0.25, shadow: 0.5 }
    }
}

impl Frame {
    /// The canvas for a picture of this size, and where the picture is on it.
    pub fn place(&self, (w, h): (f32, f32)) -> ((f32, f32), Rect) {
        let room = (self.room * 0.25 * (w * h).sqrt()).round() * 2.0;
        let (mut wide, mut high) = (w + room, h + room);
        if let Some(ratio) = SHAPES[self.shape].1 {
            if wide / high < ratio {
                wide = (high * ratio).round();
            } else {
                high = (wide / ratio).round();
            }
        }
        ((wide, high), Rect::new(((wide - w) / 2.0).round(), ((high - h) / 2.0).round(), w, h))
    }

    /// The corners of a picture that is this large where it is drawn.
    pub fn radius(&self, picture: Rect) -> f32 {
        self.corners * 0.06 * (picture.width() * picture.height()).sqrt()
    }

    /// All that is behind the picture. `back`: what [`Behind::Itself`] ([`soft`]) and
    /// [`Behind::Desktop`] show; without it there is a plain paper.
    pub fn draw(&self, ops: &mut Vec<Op>, canvas: Rect, picture: Rect, back: Option<Arc<Image>>) {
        ops.push(match (self.behind, back) {
            (Behind::Itself | Behind::Desktop, Some(image)) => Op::Image {
                rect: canvas,
                source: Some(middle(&image, canvas.width() / canvas.height())),
                image,
                opacity: 1.0,
            },
            (behind, _) => {
                let paper = if let Behind::Paper(at) = behind { &PAPERS[at] } else { &PAPERS[1] };
                Op::Gradient { rect: canvas, radius: 0.0, width: 0.0, gradient: Gradient::new(&paper.stops, Some(SLANT)) }
            }
        });
        if self.shadow > 0.0 {
            let blur = (0.03 + 0.07 * self.shadow) * (picture.width() * picture.height()).sqrt();
            ops.push(Op::SoftShadow {
                rect: picture,
                radius: self.radius(picture),
                blur,
                offset: (0.0, blur * 0.35),
                spread: 0.0,
                color: Rgba::new(0.0, 0.0, 0.0, 0.7 * self.shadow),
            });
        }
    }

    /// The finished picture on its background.
    pub fn around(&self, image: Image, desktop: Option<Arc<Image>>) -> anyhow::Result<Image> {
        let ((wide, high), rect) = self.place((image.width as f32, image.height as f32));
        let back = match self.behind {
            Behind::Itself => Some(Arc::new(soft(&image))),
            Behind::Desktop => desktop,
            Behind::Paper(_) => None,
        };
        let mut list = DisplayList::default();
        self.draw(&mut list.ops, Rect::new(0.0, 0.0, wide, high), rect, back);
        list.ops.push(Op::RoundedImage { rect, image: Arc::new(image), opacity: 1.0, source: None, radius: self.radius(rect) });
        render(&mut Ui::new()?, &list, wide as u32, high as u32)
    }
}

/// The largest part of that shape in the middle of the picture.
pub fn middle(image: &Image, ratio: f32) -> Rect {
    let size = (image.width as f32, image.height as f32);
    crate::edit::shaped(Rect::new(0.0, 0.0, size.0, size.1), ratio, size)
}

/// Only the colours of a picture, each about where it was: small, and smooth at any size.
pub fn soft(image: &Image) -> Image {
    const SIDE: u32 = 96;
    let longest = image.width.max(image.height);
    let part = |side: u32| (side * SIDE / longest).max(8);
    let small = picture::fitted(image.clone(), SIDE * 2, SIDE * 2);
    let mut small = picture::cover(&small, part(image.width), part(image.height));
    // What was see-through in the picture isn't behind it.
    for pixel in small.pixels.as_chunks_mut::<4>().0 {
        let less = 255 - pixel[3];
        pixel.iter_mut().for_each(|channel| *channel = channel.saturating_add(less));
    }
    // Three times a mean of its neighbours is close to a Gaussian.
    let (w, h) = (small.width as usize, small.height as usize);
    for _ in 0..3 {
        smooth(&mut small.pixels, (w, h), 4, w * 4);
        smooth(&mut small.pixels, (h, w), w * 4, 4);
    }
    // Mixed colours turn grey: this gives them back.
    for pixel in small.pixels.as_chunks_mut::<4>().0 {
        let [b, g, r] = [0, 1, 2].map(|at| f32::from(pixel[at]));
        let grey = 0.114 * b + 0.587 * g + 0.299 * r;
        for (channel, value) in pixel.iter_mut().zip([b, g, r]) {
            *channel = (grey + (value - grey) * 1.5) as u8;
        }
    }
    small
}

/// Every pixel becomes the mean of those around it in its line. `step`: from a pixel to the next in
/// the line, and `next` from a line to the next, both in bytes.
fn smooth(pixels: &mut [u8], (long, lines): (usize, usize), step: usize, next: usize) {
    const REACH: usize = 9;
    let mut line = vec![0_u32; long];
    for start in (0..lines).flat_map(|at| (0..4).map(move |channel| at * next + channel)) {
        for (at, value) in line.iter_mut().enumerate() {
            *value = pixels[start + at * step].into();
        }
        let mut sum: u32 = (0..=2 * REACH).map(|at| line[at.saturating_sub(REACH).min(long - 1)]).sum();
        for at in 0..long {
            pixels[start + at * step] = (sum / (2 * REACH as u32 + 1)) as u8;
            sum += line[(at + REACH + 1).min(long - 1)];
            sum -= line[at.saturating_sub(REACH)];
        }
    }
}

/// The wallpaper.
pub fn desktop() -> Option<Image> {
    // Enough for a screen, and it is only what lies behind.
    Some(picture::open_within(&glaze_desktop::desktop_wallpaper::shown()?, 2_500_000).ok()?.image)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(w: u32, h: u32, bgra: [u8; 4]) -> Image {
        Image { width: w, height: h, pixels: bgra.repeat((w * h) as usize) }
    }

    #[test]
    fn the_canvas_leaves_room_on_every_side_whatever_its_shape() {
        for (shape, (_, ratio)) in SHAPES.iter().enumerate() {
            for size in [(800.0, 450.0), (300.0, 900.0)] {
                let ((w, h), at) = Frame { shape, ..Default::default() }.place(size);
                let room = (0.075 * (size.0 * size.1).sqrt()).round();
                assert!(at.left >= room && at.top >= room && w - at.right >= room - 1.0 && h - at.bottom >= room - 1.0);
                assert!((at.left.min(at.top) - room).abs() < 1.0, "and no more than that on one of them");
                assert!(ratio.is_none_or(|ratio| (w / h - ratio).abs() < 0.01));
            }
        }
    }

    #[test]
    fn the_picture_stays_as_it_is_in_the_middle_of_its_background() {
        let red = [0, 0, 160, 255];
        let made = Frame { behind: Behind::Paper(8), ..Default::default() }.around(plain(200, 100, red), None).unwrap();
        let (w, h) = (made.width, made.height);
        assert_eq!((w, h), (200 + 2 * 11, 100 + 2 * 11));
        assert_eq!(made.pixel(w / 2, h / 2), red);
        assert_eq!(made.pixel(1, 1), [24, 22, 22, 255]);
        assert_ne!(made.pixel(11, 11), red, "its corners are round");
        let itself = Frame { shadow: 0.0, ..Default::default() }.around(plain(200, 100, red), None).unwrap();
        let [b, g, r, _] = itself.pixel(1, 1);
        assert!(b < 8 && g < 8 && r >= 160, "its own colour");
    }

    #[test]
    fn only_the_colours_are_left_of_a_blurred_picture() {
        let mut image = plain(400, 200, [0, 0, 0, 255]);
        for (at, pixel) in image.pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if at % 400 >= 200 {
                *pixel = [255; 4];
            }
        }
        let soft = soft(&image);
        assert_eq!((soft.width, soft.height), (96, 48));
        let row: Vec<_> = (0..96).map(|x| soft.pixel(x, 20)[1]).collect();
        assert!(row.is_sorted() && row[2] < 8 && row[93] > 247, "{row:?}");
        assert!(row.windows(2).all(|two| two[1] - two[0] < 12), "without an edge");
    }
}
