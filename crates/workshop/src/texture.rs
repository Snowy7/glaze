//! `.tex`: a texture with its smaller versions, as raw or block-compressed pixels, a picture file
//! or a video, perhaps LZ4-compressed, perhaps with the frames of an animation. The layout is
//! known from RePKG (MIT, github.com/notscuffed/repkg); only the largest version is read.

use anyhow::{Context, Result, bail};

/// The longest side a texture may have.
const LARGEST_SIDE: u32 = 16_384;

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Pixels(Pixels),
    /// A picture file and its extension.
    Picture(&'static str, Vec<u8>),
    /// An mp4 file.
    Video(Vec<u8>),
}

/// Rows of red, green, blue and alpha, top first.
#[derive(Debug, Clone, PartialEq)]
pub struct Pixels {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}

/// One frame of an animation: a part of the texture, in fractions of it, and its seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub rect: [f32; 4],
    pub seconds: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    /// The size of the picture in it (of one frame, when it moves).
    pub size: [u32; 2],
    /// How much of the stored picture is the picture: textures can be padded.
    pub used: [f32; 2],
    pub content: Content,
    pub frames: Vec<Frame>,
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Rgba,
    Dxt5,
    Dxt3,
    Dxt1,
    Rg,
    R,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count).context("the texture is cut short")?;
        self.0 = rest;
        Ok(taken)
    }
    fn int(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn side(&mut self) -> Result<u32> {
        let side = self.int()?;
        if !(0..=LARGEST_SIDE as i32).contains(&side) {
            bail!("a texture side of {side}");
        }
        Ok(side as u32)
    }
    fn float(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into()?))
    }
    /// Text up to its closing zero.
    fn word(&mut self) -> Result<&'a str> {
        let end = self.0.iter().position(|b| *b == 0).context("the texture is cut short")?;
        let word = std::str::from_utf8(self.take(end)?)?;
        self.take(1)?;
        Ok(word)
    }
}

pub fn read(bytes: &[u8]) -> Result<Texture> {
    let mut from = Reader(bytes);
    if !from.word()?.starts_with("TEXV") || from.word()? != "TEXI0001" {
        bail!("not a Wallpaper Engine texture");
    }
    let format = match from.int()? {
        0 => Format::Rgba,
        4 => Format::Dxt5,
        6 => Format::Dxt3,
        7 => Format::Dxt1,
        8 => Format::Rg,
        9 => Format::R,
        other => bail!("texture format {other} isn't known"),
    };
    let flags = from.int()?;
    let moves = flags & 4 != 0;
    let (_texture, image) = ([from.side()?, from.side()?], [from.side()?, from.side()?]);
    from.int()?;

    let version = from.word()?;
    let images = from.int()?;
    if !(1..=4_096).contains(&images) {
        bail!("a texture of {images} pictures");
    }
    // The kind of picture file inside, or -1 for pixels.
    let (file, video) = match version {
        "TEXB0001" | "TEXB0002" => (-1, false),
        "TEXB0003" => (from.int()?, false),
        "TEXB0004" => (from.int()?, from.int()? == 1),
        other => bail!("texture layout {other:?} isn't known"),
    };
    let mut first = None;
    for _ in 0..images {
        let versions = from.int()?;
        if !(1..=32).contains(&versions) {
            bail!("a texture with {versions} versions");
        }
        for _ in 0..versions {
            if video {
                from.take(8)?;
                from.word()?;
                from.take(4)?;
            }
            let size = [from.side()?, from.side()?];
            let packed = if version == "TEXB0001" { None } else { Some((from.int()? == 1, from.int()?)) };
            let length = usize::try_from(from.int()?).context("a damaged texture")?;
            let data = from.take(length)?;
            if first.is_none() {
                first = Some((size, packed, data));
            }
        }
    }
    let (size, packed, data) = first.context("an empty texture")?;
    let data = match packed {
        Some((true, length)) => unpack(data, usize::try_from(length).context("a damaged texture")?)?,
        _ => data.to_vec(),
    };
    let video = video || flags & 32 != 0 || data.get(4..8) == Some(b"ftyp");
    let content = match file {
        _ if video => Content::Video(data),
        -1 => Content::Pixels(pixels(format, size, &data)?),
        2 => Content::Picture("jpg", data),
        13 => Content::Picture("png", data),
        0 => Content::Picture("bmp", data),
        25 => Content::Picture("gif", data),
        18 => Content::Picture("tif", data),
        35 => Content::Picture("webp", data),
        other => bail!("picture kind {other} inside a texture isn't known"),
    };
    let frames = if moves { frames(&mut from, size)? } else { Vec::new() };
    let mut texture = Texture { size: image, used: [1.0; 2], content, frames };
    if let Some(frame) = texture.frames.first() {
        texture.size = [0, 1].map(|i| (frame.rect[i + 2] * size[i] as f32).round().max(1.0) as u32);
    } else if size[0] > 0 && size[1] > 0 && image[0] > 0 && image[1] > 0 {
        texture.used = [0, 1].map(|i| (image[i] as f32 / size[i] as f32).min(1.0));
    }
    Ok(texture)
}

/// The frames that lie upright in the first picture.
fn frames(from: &mut Reader, size: [u32; 2]) -> Result<Vec<Frame>> {
    let version = from.word()?;
    let count = from.int()?;
    if !(0..=65_536).contains(&count) {
        bail!("an animation of {count} frames");
    }
    if version == "TEXS0003" {
        from.take(8)?;
    }
    let mut all = Vec::new();
    for _ in 0..count {
        let picture = from.int()?;
        let seconds = from.float()?;
        let mut place = [0.0; 6];
        for value in &mut place {
            *value = if version == "TEXS0001" { from.int()? as f32 } else { from.float()? };
        }
        let [x, y, width, _, _, height] = place;
        if picture == 0 && width > 0.0 && height > 0.0 {
            let (w, h) = (size[0].max(1) as f32, size[1].max(1) as f32);
            all.push(Frame { rect: [x / w, y / h, width / w, height / h], seconds: seconds.max(0.001) });
        }
    }
    Ok(all)
}

/// Undoes LZ4's block format: runs of plain bytes, each followed by a copy of earlier ones.
fn unpack(data: &[u8], length: usize) -> Result<Vec<u8>> {
    if length as u64 > crate::package::LARGEST {
        bail!("a texture of {length} bytes");
    }
    let mut out = Vec::with_capacity(length);
    let mut from = Reader(data);
    // A length of 15 goes on in the bytes that follow.
    let more = |from: &mut Reader, short: usize| -> Result<usize> {
        let mut total = short;
        if short == 15 {
            loop {
                let byte = from.take(1)?[0];
                total += usize::from(byte);
                if byte != 255 {
                    break;
                }
            }
        }
        Ok(total)
    };
    while !from.0.is_empty() {
        let token = from.take(1)?[0];
        let plain = more(&mut from, usize::from(token >> 4))?;
        out.extend_from_slice(from.take(plain)?);
        if from.0.is_empty() {
            break;
        }
        let back = usize::from(u16::from_le_bytes(from.take(2)?.try_into()?));
        let copy = more(&mut from, usize::from(token & 15))? + 4;
        if back == 0 || back > out.len() || out.len() + copy > length {
            bail!("a damaged texture");
        }
        let start = out.len() - back;
        for i in start..start + copy {
            out.push(out[i]);
        }
    }
    if out.len() != length {
        bail!("a damaged texture");
    }
    Ok(out)
}

fn pixels(format: Format, size: [u32; 2], data: &[u8]) -> Result<Pixels> {
    let [width, height] = size.map(|side| side as usize);
    let count = width * height;
    let need = match format {
        Format::Rgba => count * 4,
        Format::Rg => count * 2,
        Format::R => count,
        Format::Dxt1 => width.div_ceil(4) * height.div_ceil(4) * 8,
        Format::Dxt3 | Format::Dxt5 => width.div_ceil(4) * height.div_ceil(4) * 16,
    };
    let data = data.get(..need).context("the texture is cut short")?;
    let rgba = match format {
        Format::Rgba => data.to_vec(),
        Format::Rg => data.chunks_exact(2).flat_map(|p| [p[0], p[1], 0, 255]).collect(),
        Format::R => data.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        Format::Dxt1 | Format::Dxt3 | Format::Dxt5 => blocks(format, width, height, data),
    };
    Ok(Pixels { size, rgba })
}

/// Undoes DXT compression: blocks of 4 by 4 pixels between two colors.
fn blocks(format: Format, width: usize, height: usize, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0; width * height * 4];
    let step = if format == Format::Dxt1 { 8 } else { 16 };
    for (i, block) in data.chunks_exact(step).enumerate() {
        let (left, top) = (i % width.div_ceil(4) * 4, i / width.div_ceil(4) * 4);
        let colors = &block[step - 8..];
        let ends = [0, 2].map(|at| u16::from_le_bytes([colors[at], colors[at + 1]]));
        let [a, b] = ends.map(|c| {
            let wide = |v: u16, bits: u32| {
                let v = u32::from(v) & ((1 << bits) - 1);
                (v << (8 - bits)) | (v >> (2 * bits - 8))
            };
            [wide(c >> 11, 5), wide(c >> 5, 6), wide(c, 5)]
        });
        let between = |x: u32, y: u32| [0, 1, 2].map(|k| (a[k] * x + b[k] * y) / (x + y));
        // DXT1 can spend its last color on a hole.
        let hole = format == Format::Dxt1 && ends[0] <= ends[1];
        let palette = if hole { [a, b, between(1, 1), [0; 3]] } else { [a, b, between(2, 1), between(1, 2)] };
        let picks = u32::from_le_bytes([colors[4], colors[5], colors[6], colors[7]]);
        let alpha: [u8; 16] = match format {
            Format::Dxt3 => std::array::from_fn(|n| (block[n / 2] >> (n % 2 * 4) & 15) * 17),
            Format::Dxt5 => {
                let (a, b) = (u32::from(block[0]), u32::from(block[1]));
                let steps: [u8; 8] = std::array::from_fn(|n| {
                    let n = n as u32;
                    (match n {
                        0 => a,
                        1 => b,
                        _ if a > b => ((8 - n) * a + (n - 1) * b) / 7,
                        6 => 0,
                        7 => 255,
                        _ => ((6 - n) * a + (n - 1) * b) / 5,
                    }) as u8
                });
                let bits = (2..8).rev().fold(0u64, |bits, n| bits << 8 | u64::from(block[n]));
                std::array::from_fn(|n| steps[(bits >> (3 * n) & 7) as usize])
            }
            _ => [255; 16],
        };
        for n in 0..16 {
            let (x, y) = (left + n % 4, top + n / 4);
            if x < width && y < height {
                let pick = (picks >> (2 * n) & 3) as usize;
                let at = (y * width + x) * 4;
                let color = palette[pick];
                let opaque = if hole && pick == 3 { 0 } else { alpha[n] };
                out[at..at + 4].copy_from_slice(&[color[0] as u8, color[1] as u8, color[2] as u8, opaque]);
            }
        }
    }
    out
}

impl Pixels {
    /// Only the top left `size` of it.
    pub fn crop(mut self, size: [u32; 2]) -> Self {
        let size = [0, 1].map(|i| size[i].clamp(1, self.size[i]));
        if size != self.size {
            let (from, to) = (self.size[0] as usize * 4, size[0] as usize * 4);
            self.rgba = self.rgba.chunks_exact(from).take(size[1] as usize).flat_map(|row| row[..to].iter().copied()).collect();
            self.size = size;
        }
        self
    }

    /// The color at `uv` (0..1, top first), each channel from 0 to 1.
    pub fn at(&self, uv: [f32; 2]) -> [f32; 4] {
        let [x, y] = [0, 1].map(|i| (uv[i] * self.size[i] as f32 - 0.5).clamp(0.0, self.size[i] as f32 - 1.0));
        let look = |x: f32, y: f32| {
            let at = (y as usize * self.size[0] as usize + x as usize) * 4;
            [0, 1, 2, 3].map(|i| f32::from(self.rgba[at + i]) / 255.0)
        };
        let next = |v: f32, side: u32| (v.floor() + 1.0).min(side as f32 - 1.0);
        let (right, below) = (next(x, self.size[0]), next(y, self.size[1]));
        let (a, b, c, d) = (look(x, y), look(right, y), look(x, below), look(right, below));
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        [0, 1, 2, 3].map(|i| mix(mix(a[i], b[i], x.fract()), mix(c[i], d[i], x.fract()), y.fract()))
    }

    /// One channel of it, `side` wide and high.
    pub fn channel(&self, channel: usize, side: u32) -> Vec<u8> {
        let place = |i: u32| (i as f32 + 0.5) / side as f32;
        (0..side).flat_map(|y| (0..side).map(move |x| (x, y))).map(|(x, y)| (self.at([place(x), place(y)])[channel] * 255.0).round() as u8).collect()
    }

    pub fn png(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.size[0], self.size[1]);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.write_header()?.write_image_data(&self.rgba)?;
        Ok(out)
    }

    /// The pixels of a png file.
    fn from_png(bytes: &[u8]) -> Result<Self> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut reader = decoder.read_info()?;
        let mut data = vec![0; reader.output_buffer_size().context("too large a picture")?];
        let info = reader.next_frame(&mut data)?;
        data.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => data,
            png::ColorType::GrayscaleAlpha => data.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            other => bail!("a picture of kind {other:?}"),
        };
        Ok(Self { size: [info.width, info.height], rgba })
    }
}

impl Texture {
    /// Its pixels without padding, where they can be read here.
    pub fn pixels(self) -> Result<Pixels> {
        let pixels = match self.content {
            Content::Pixels(pixels) => pixels,
            Content::Picture("png", bytes) => Pixels::from_png(&bytes)?,
            Content::Picture(kind, _) => bail!("a mask kept as {kind}"),
            Content::Video(_) => bail!("a video"),
        };
        Ok(if self.frames.is_empty() { pixels.crop(self.size) } else { pixels })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn word(out: &mut Vec<u8>, text: &str) {
        out.extend(text.as_bytes());
        out.push(0);
    }

    /// A texture of one picture as `version` lays it out.
    pub fn build(version: &str, format: i32, flags: i32, padded: [u32; 2], image: [u32; 2], kind: Option<i32>, packed: Option<usize>, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        word(&mut out, "TEXV0005");
        word(&mut out, "TEXI0001");
        for value in [format, flags, padded[0] as i32, padded[1] as i32, image[0] as i32, image[1] as i32, 0] {
            out.extend(value.to_le_bytes());
        }
        word(&mut out, version);
        out.extend(1i32.to_le_bytes());
        if let Some(kind) = kind {
            out.extend(kind.to_le_bytes());
        }
        if version == "TEXB0004" {
            out.extend(0i32.to_le_bytes());
        }
        out.extend(1i32.to_le_bytes());
        for value in [padded[0] as i32, padded[1] as i32] {
            out.extend(value.to_le_bytes());
        }
        if version != "TEXB0001" {
            out.extend(i32::from(packed.is_some()).to_le_bytes());
            out.extend((packed.unwrap_or(data.len()) as i32).to_le_bytes());
        }
        out.extend((data.len() as i32).to_le_bytes());
        out.extend(data);
        out
    }

    /// Plain pixels, the way most layers are kept.
    pub fn plain(size: [u32; 2], color: [u8; 4]) -> Vec<u8> {
        build("TEXB0003", 0, 2, size, size, Some(-1), None, &color.repeat((size[0] * size[1]) as usize))
    }

    #[test]
    fn plain_pixels_lose_their_padding() {
        let data: Vec<u8> = (0..4u8).flat_map(|i| [i, i, i, 255]).collect();
        let texture = read(&build("TEXB0002", 0, 0, [2, 2], [1, 2], None, None, &data)).unwrap();
        assert_eq!((texture.size, texture.used), ([1, 2], [0.5, 1.0]));
        assert_eq!(texture.pixels().unwrap().rgba, [0, 0, 0, 255, 2, 2, 2, 255]);
    }

    #[test]
    fn packed_bytes_come_back_whole() {
        // Four plain bytes, then twelve copied from four back.
        let packed = [0x48, 1, 2, 3, 255, 4, 0];
        assert_eq!(unpack(&packed, 16).unwrap(), [1, 2, 3, 255].repeat(4));
        let texture = read(&build("TEXB0003", 0, 0, [2, 2], [2, 2], Some(-1), Some(16), &packed)).unwrap();
        assert_eq!(texture.pixels().unwrap().rgba, [1, 2, 3, 255].repeat(4));
        for (data, length) in [(&packed[..], 17), (&packed[..6], 16), (&[0x08, 9, 0][..], 12)] {
            assert!(unpack(data, length).is_err());
        }
    }

    #[test]
    fn compressed_blocks_become_their_colors() {
        // Red and blue ends; the first four pixels pick each color once.
        let color = [0x00, 0xF8, 0x1F, 0x00, 0b1110_0100, 0, 0, 0];
        let rgba = read(&build("TEXB0003", 7, 0, [4, 4], [4, 4], Some(-1), None, &color)).unwrap().pixels().unwrap().rgba;
        assert_eq!(rgba[..16], [255, 0, 0, 255, 0, 0, 255, 255, 170, 0, 85, 255, 85, 0, 170, 255]);
        // Ends the other way round leave a hole.
        let hole = [0x1F, 0x00, 0x00, 0xF8, 0b1110_0100, 0, 0, 0];
        let rgba = read(&build("TEXB0003", 7, 0, [4, 4], [4, 4], Some(-1), None, &hole)).unwrap().pixels().unwrap().rgba;
        assert_eq!(rgba[8..16], [127, 0, 127, 255, 0, 0, 0, 0]);
        // DXT5: alpha from 255 to 0 in steps, the first pixel at the first step below.
        let mut soft = vec![255, 0, 0b010, 0, 0, 0, 0, 0];
        soft.extend(color);
        let rgba = read(&build("TEXB0003", 4, 0, [4, 4], [4, 4], Some(-1), None, &soft)).unwrap().pixels().unwrap().rgba;
        assert_eq!([rgba[3], rgba[7]], [218, 255]);
        // DXT3: four bits each.
        let mut sharp = vec![0x8F, 0, 0, 0, 0, 0, 0, 0];
        sharp.extend(color);
        let rgba = read(&build("TEXB0003", 6, 0, [4, 4], [4, 4], Some(-1), None, &sharp)).unwrap().pixels().unwrap().rgba;
        assert_eq!([rgba[3], rgba[7], rgba[11]], [255, 136, 0]);
    }

    #[test]
    fn picture_files_videos_and_animations_are_told_apart() {
        let picture = Pixels { size: [2, 1], rgba: vec![9, 8, 7, 255, 1, 2, 3, 128] };
        let texture = read(&build("TEXB0003", 0, 0, [2, 1], [2, 1], Some(13), None, &picture.png().unwrap())).unwrap();
        assert!(matches!(texture.content, Content::Picture("png", _)));
        assert_eq!(texture.pixels().unwrap(), picture);
        let video = read(&build("TEXB0003", 0, 32, [2, 2], [2, 2], Some(-1), None, b"\0\0\0\x18ftypmp42")).unwrap();
        assert!(matches!(video.content, Content::Video(_)));

        let mut moving = build("TEXB0003", 0, 4, [4, 2], [4, 2], Some(-1), None, &[7; 32]);
        word(&mut moving, "TEXS0003");
        for value in [2i32, 2, 2] {
            moving.extend(value.to_le_bytes());
        }
        for x in [0.0f32, 2.0] {
            moving.extend(0i32.to_le_bytes());
            for value in [0.1, x, 0.0, 2.0, 0.0, 0.0, 2.0] {
                moving.extend(value.to_le_bytes());
            }
        }
        let texture = read(&moving).unwrap();
        assert_eq!(texture.size, [2, 2]);
        assert_eq!(texture.frames[1], Frame { rect: [0.5, 0.0, 0.5, 1.0], seconds: 0.1 });
    }

    #[test]
    fn damaged_textures_are_errors() {
        let whole = plain([4, 4], [1, 2, 3, 4]);
        for length in 0..whole.len() {
            assert!(read(&whole[..length]).is_err(), "{length}");
        }
        assert!(read(&build("TEXB0003", 0, 0, [40_000, 2], [2, 2], Some(-1), None, &[])).is_err());
    }
}
