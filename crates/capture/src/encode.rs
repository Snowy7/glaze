//! A media session belongs to the recording worker. Samples use a common
//! 100-nanosecond clock so a delayed screen frame doesn't speed up the sound.
use anyhow::{Context, Result, ensure};
use std::{io::Write, path::Path};
use windows::{
    Win32::{
        Graphics::Imaging::*,
        Media::MediaFoundation::*,
        System::{
            Com::{
                StructuredStorage::{CreateStreamOnHGlobal, PROPVARIANT},
                *,
            },
            Variant::VT_UI2,
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
    },
    core::{HSTRING, w},
};

pub const FPS: u32 = 30;
pub const RATE: u32 = 48000;
pub struct Media;
impl Media {
    pub fn start() -> Result<Self> {
        // SAFETY: balanced by Drop on this worker.
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                RoUninitialize();
                return Err(e.into());
            }
        }
        Ok(Self)
    }
}
impl Drop for Media {
    fn drop(&mut self) {
        // SAFETY: all writers are dropped before this guard.
        unsafe {
            let _ = MFShutdown();
            RoUninitialize();
        }
    }
}

pub struct Movie {
    writer: IMFSinkWriter,
    video: u32,
    sound: Option<u32>,
    size: (u32, u32),
    nv12: Vec<u8>,
}

impl Movie {
    pub fn create(path: &Path, (width, height): (u32, u32), sound: bool) -> Result<Self> {
        ensure!(
            width >= 16 && height >= 16 && width % 2 == 0 && height % 2 == 0,
            "Choose an area at least 16 pixels wide and high."
        );
        let pair = |a: u32, b: u32| (u64::from(a) << 32) | u64::from(b);
        // SAFETY: the sink retains the byte stream. Never truncate an existing file.
        unsafe {
            let path = HSTRING::from(path);
            let stream = MFCreateFile(
                MF_ACCESSMODE_READWRITE,
                MF_OPENMODE_FAIL_IF_EXIST,
                MF_FILEFLAGS_NONE,
                &path,
            )?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.context("Media Foundation options")?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            let writer = MFCreateSinkWriterFromURL(&path, &stream, &attrs)?;
            let video_type = |subtype| -> Result<_> {
                let ty = MFCreateMediaType()?;
                ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                ty.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                ty.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
                ty.SetUINT64(&MF_MT_FRAME_RATE, pair(FPS, 1))?;
                ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                Ok(ty)
            };
            let out = video_type(&MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, (width * height * 4).clamp(800_000, 35_000_000))?;
            let video = writer.AddStream(&out)?;
            let input = video_type(&MFVideoFormat_NV12)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, width)?;
            let sound = if sound {
                let audio_type = |encoded| -> Result<_> {
                    let ty = MFCreateMediaType()?;
                    ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                    ty.SetGUID(
                        &MF_MT_SUBTYPE,
                        if encoded {
                            &MFAudioFormat_AAC
                        } else {
                            &MFAudioFormat_PCM
                        },
                    )?;
                    ty.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                    ty.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
                    ty.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                    ty.SetUINT32(
                        &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                        if encoded { 16000 } else { RATE * 4 },
                    )?;
                    if !encoded {
                        ty.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                    }
                    Ok(ty)
                };
                let index = writer.AddStream(&audio_type(true)?)?;
                writer.SetInputMediaType(index, &audio_type(false)?, None)?;
                Some(index)
            } else {
                None
            };
            writer
                .SetInputMediaType(video, &input, None)
                .context("Windows could not start the H.264 encoder. Try a smaller area.")?;
            writer.BeginWriting()?;
            Ok(Self {
                writer,
                video,
                sound,
                size: (width, height),
                nv12: vec![0; (width * height * 3 / 2) as usize],
            })
        }
    }

    pub fn video(&mut self, bgra: &[u8], at: i64, duration: i64) -> Result<()> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        ensure!(bgra.len() == w * h * 4, "Capture size changed.");
        let (luma, chroma) = self.nv12.split_at_mut(w * h);
        for (i, p) in bgra.as_chunks::<4>().0.iter().enumerate() {
            let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
            luma[i] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
            if i % (w * 2) < w && i % 2 == 0 {
                let j = i / (w * 2) * w + i % w;
                chroma[j] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
                chroma[j + 1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
            }
        }
        self.sample(self.video, &self.nv12, at, duration)
    }

    pub fn audio(&self, stereo: &[i16], start: i64) -> Result<()> {
        let Some(index) = self.sound else { return Ok(()) };
        let time = |frames: i64| frames * 10_000_000 / i64::from(RATE);
        // SAFETY: i16 is contiguous, little-endian on Windows and has no padding.
        let data = unsafe { std::slice::from_raw_parts(stereo.as_ptr().cast(), std::mem::size_of_val(stereo)) };
        self.sample(
            index,
            data,
            time(start),
            time(start + stereo.len() as i64 / 2) - time(start),
        )
    }

    fn sample(&self, stream: u32, data: &[u8], at: i64, duration: i64) -> Result<()> {
        let len = u32::try_from(data.len())?;
        // SAFETY: exactly len bytes are allocated, locked for this copy and unlocked before submission.
        unsafe {
            let buffer = MFCreateMemoryBuffer(len)?;
            let mut dst = std::ptr::null_mut();
            buffer.Lock(&mut dst, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(len)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(at)?;
            sample.SetSampleDuration(duration)?;
            self.writer.WriteSample(stream, &sample)?;
        }
        Ok(())
    }
    pub fn finish(self) -> Result<()> {
        // SAFETY: final sample already written. No more submissions after this call.
        unsafe {
            self.writer.Finalize()?;
        }
        Ok(())
    }
}

/// A short, 10 fps companion GIF. Only compressed bytes and one indexed frame
/// are held in memory. A fixed palette avoids flicker between frames.
pub struct Gif {
    stream: IStream,
    encoder: IWICBitmapEncoder,
    palette: IWICPalette,
}
impl Gif {
    pub fn new() -> Result<Self> {
        // SAFETY: COM is active. The HGLOBAL is owned by the stream.
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = CreateStreamOnHGlobal(Default::default(), true)?;
            let encoder = wic.CreateEncoder(&GUID_ContainerFormatGif, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let palette = wic.CreatePalette()?;
            let colours: [u32; 256] = std::array::from_fn(|i| {
                let i = i as u32;
                0xff000000 | (((i >> 5) * 255 / 7) << 16) | ((((i >> 2) & 7) * 255 / 7) << 8) | ((i & 3) * 85)
            });
            palette.InitializeCustom(&colours)?;
            encoder.SetPalette(&palette)?;
            Ok(Self {
                stream,
                encoder,
                palette,
            })
        }
    }
    pub fn frame(&self, bgra: &[u8], (w, h): (u32, u32)) -> Result<()> {
        let k = (w.max(h) as f32 / 640.).max(1.);
        let (width, height) = (
            (w as f32 / k).round().max(1.) as u32,
            (h as f32 / k).round().max(1.) as u32,
        );
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let p = &bgra[((y * h / height * w + x * w / width) * 4) as usize..];
                pixels.push(p[2] & 224 | (p[1] >> 3) & 28 | p[0] >> 6);
            }
        }
        // SAFETY: 8-bit indices reference the shared palette. GIF delay uses hundredths of a second.
        unsafe {
            let mut frame = None;
            self.encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.context("GIF frame")?;
            frame.Initialize(None)?;
            frame.SetSize(width, height)?;
            let mut format = GUID_WICPixelFormat8bppIndexed;
            frame.SetPixelFormat(&mut format)?;
            frame.SetPalette(&self.palette)?;
            let mut delay = PROPVARIANT::default();
            let fields = &mut *delay.Anonymous.Anonymous;
            fields.vt = VT_UI2;
            fields.Anonymous.uiVal = 10;
            frame
                .GetMetadataQueryWriter()?
                .SetMetadataByName(w!("/grctlext/Delay"), &delay)?;
            frame.WritePixels(height, width, &pixels)?;
            frame.Commit()?;
        }
        Ok(())
    }
    pub fn finish(self, path: &Path) -> Result<()> {
        // SAFETY: bytes are read only after committing the whole animation.
        unsafe {
            self.encoder.Commit()?;
            self.stream.Seek(0, STREAM_SEEK_SET, None)?;
            let mut file = std::fs::File::create_new(path)?;
            let mut buf = vec![0u8; 65536];
            loop {
                let mut got = 0;
                self.stream
                    .Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut got))
                    .ok()?;
                if got == 0 {
                    break;
                }
                file.write_all(&buf[..got as usize])?;
            }
        }
        Ok(())
    }
}

#[test]
fn generated_clip_has_h264_sound_and_timed_gif_frames() -> Result<()> {
    let _media = Media::start()?;
    let dir = std::env::temp_dir().join(format!("glaze-generated-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let path = dir.join("Colour.mp4");
    let gif = Gif::new()?;
    let mut video = Movie::create(&path, (320, 180), true)?;
    for i in 0..30i64 {
        let pixels = [40, 100, (70 + 5 * i) as u8, 255].repeat(320 * 180);
        video.video(&pixels, i * 10_000_000 / 30, 10_000_000 / 30)?;
        let audio: Vec<i16> = (0..3200)
            .map(|j| (((i * 1600 + j / 2) as f32 * 0.0576).sin() * 1400.) as i16)
            .collect();
        video.audio(&audio, i * 1600)?;
        if i % 3 == 0 {
            gif.frame(&pixels, (320, 180))?;
        }
    }
    video.finish()?;
    gif.finish(&path.with_extension("gif"))?;
    let data = std::fs::read(&path)?;
    assert!(data.windows(4).any(|b| b == b"avc1"));
    assert!(data.windows(4).any(|b| b == b"mp4a"));
    let frames = glaze_app::picture::steps(&path.with_extension("gif"), 8 * 1024 * 1024)?;
    assert_eq!(frames.len(), 10);
    assert_eq!(frames[0].shown, std::time::Duration::from_millis(100));
    std::fs::remove_file(&path)?;
    std::fs::remove_file(path.with_extension("gif"))?;
    std::fs::remove_dir(dir)?;
    Ok(())
}
