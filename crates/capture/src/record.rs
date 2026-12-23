//! Windows Graphics Capture and WASAPI live exclusively on the recording thread.
use crate::encode::{FPS, Gif, Media, Movie, RATE};
use anyhow::{Context, Result, ensure};
use glaze_app::{
    Model, Window, files,
    glaze_ui::{
        Rect, ShadowLevel,
        el::{self, Align, El, row, text},
        icons::Icon,
    },
    parts,
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{HWND, POINT},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice,
            },
            Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint},
        },
        Media::Audio::*,
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance},
            WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop},
        },
    },
    core::{Interface, factory},
};

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub sound: bool,
    pub mic: bool,
    pub gif: bool,
}
#[derive(Clone, Copy)]
pub struct Target {
    pub at: (i32, i32),
    pub area: Rect,
    pub window: Option<isize>,
    pub pointer: bool,
    pub options: Options,
}

pub struct Pill {
    window: Window,
    pub label: String,
    pub stop: Arc<AtomicBool>,
    pub result: Option<PathBuf>,
    pub done: bool,
    pub close: bool,
    pub reveal: bool,
}
impl Pill {
    pub const SIZE: (f32, f32) = (274., 88.);
    pub fn new() -> Self {
        Self {
            window: Window::default(),
            label: "Starting in 3".into(),
            stop: Arc::default(),
            result: None,
            done: false,
            close: false,
            reveal: false,
        }
    }
}
impl Model for Pill {
    type Message = ();
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, _: ()) {}
    fn view(&self) -> El<Self> {
        let mut pill = row()
            .absolute(16., 16.)
            .w(242.)
            .h(56.)
            .pad_x(12.)
            .gap(8.)
            .radius(22.)
            .align(Align::Center)
            .fill(el::Paint::Theme(|t| t.color.elevated.with_alpha(1.)))
            .shadow_level(ShadowLevel::Popover)
            .child(
                el::icon(if self.done && self.result.is_none() {
                    Icon::Warning
                } else {
                    Icon::Video
                })
                .size(18.)
                .color(el::token::ACCENT),
            )
            .child(
                text(self.label.clone())
                    .grow(1.)
                    .min_w(0.)
                    .wrap(2)
                    .tooltip(self.label.clone()),
            );
        if self.done {
            if self.result.is_some() {
                pill = pill.child(parts::tool(Icon::Folder, "Show in folder", |m: &mut Self| {
                    m.reveal = true
                }));
            }
            pill = pill
                .child(parts::tool(Icon::Close, "Close", |m: &mut Self| m.close = true))
                .child(
                    el::el()
                        .absolute(0., 0.)
                        .key("done")
                        .on_timeout(Duration::from_secs(10), |m: &mut Self| m.close = true),
                );
        } else {
            pill = pill.child(
                glaze_app::kit::Button::new("Stop")
                    .key("stop")
                    .disabled(self.stop.load(Ordering::Relaxed))
                    .on_press(|m: &mut Self| m.stop.store(true, Ordering::Relaxed))
                    .build(),
            );
        }
        el::el().w_full().h_full().child(pill)
    }
}

/// Ask the shared-mode engine for one common PCM format on both endpoints.
struct Input {
    client: IAudioClient,
    reader: IAudioCaptureClient,
    waiting: VecDeque<i16>,
}
impl Input {
    fn open(loopback: bool) -> Result<Self> {
        // SAFETY: both interfaces remain on this COM worker. PCM stereo uses four bytes per frame.
        unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 2,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * 4,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
                | if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format, None)?;
            let reader = client.GetService()?;
            client.Start()?;
            Ok(Self {
                client,
                reader,
                waiting: VecDeque::new(),
            })
        }
    }
    fn drain(&mut self) -> Result<()> {
        // SAFETY: the engine owns this packet until ReleaseBuffer. Silent packets can be null.
        unsafe {
            while self.reader.GetNextPacketSize()? > 0 {
                let (mut ptr, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.reader.GetBuffer(&mut ptr, &mut count, &mut flags, None, None)?;
                let n = count as usize * 2;
                if !ptr.is_null() && flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 {
                    self.waiting.extend(std::slice::from_raw_parts(ptr.cast::<i16>(), n));
                } else {
                    self.waiting.resize(self.waiting.len() + n, 0);
                }
                self.reader.ReleaseBuffer(count)?;
            }
        }
        while self.waiting.len() > RATE as usize {
            self.waiting.pop_front();
        }
        Ok(())
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: balances the successful Start on this thread.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

pub struct Source {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    region: D3D11_BOX,
    size: (u32, u32),
    pixels: Vec<u8>,
}
impl Source {
    pub fn open(target: Target, video: bool) -> Result<Self> {
        ensure!(
            GraphicsCaptureSession::IsSupported()?,
            "Recording is unavailable on this version of Windows."
        );
        let interop: IGraphicsCaptureItemInterop = factory::<GraphicsCaptureItem, _>()?;
        // SAFETY: the selected HWND or monitor came from the frozen picker. If it has
        // disappeared, fail instead of silently recording a different source.
        unsafe {
            let item: GraphicsCaptureItem = if let Some(window) = target.window {
                interop.CreateForWindow(HWND(window as _))?
            } else {
                let monitor = MonitorFromPoint(
                    POINT {
                        x: target.at.0,
                        y: target.at.1,
                    },
                    MONITOR_DEFAULTTONULL,
                );
                interop.CreateForMonitor(monitor)?
            };
            let size = item.Size()?;
            let (x, y, w, h) = if target.window.is_some() {
                (0, 0, size.Width as u32, size.Height as u32)
            } else {
                let r = target.area;
                (r.left as u32, r.top as u32, r.width() as u32, r.height() as u32)
            };
            // Only NV12 encoding requires even dimensions.
            let (w, h) = if video { (w & !1, h & !1) } else { (w, h) };
            ensure!(
                w >= 16 && h >= 16 && x + w <= size.Width as u32 && y + h <= size.Height as u32,
                "Choose a larger area inside one display."
            );
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.context("Direct3D device")?;
            let context = context.context("Direct3D context")?;
            let winrt: IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )?;
            let session = pool.CreateCaptureSession(&item)?;
            session.SetIsCursorCaptureEnabled(target.pointer)?;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut staging = None;
            device.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let region = D3D11_BOX {
                left: x,
                top: y,
                front: 0,
                right: x + w,
                bottom: y + h,
                back: 1,
            };
            session.StartCapture()?;
            Ok(Self {
                pool,
                session,
                context,
                staging: staging.context("Frame buffer")?,
                region,
                size: (w, h),
                pixels: vec![0; (w * h * 4) as usize],
            })
        }
    }
    pub fn sample(&self) -> Vec<u8> {
        self.pixels.as_chunks::<4>().0.iter().step_by(251).flat_map(|p| p[..3].iter().copied()).collect()
    }

    pub fn picture(&self) -> glaze_app::glaze_ui::Image {
        glaze_app::glaze_ui::Image {
            width: self.size.0,
            height: self.size.1,
            pixels: self.pixels.clone(),
        }
    }

    pub fn read(&mut self) -> Result<bool> {
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(e) if e.code().0 == 0 => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        let content = frame.ContentSize()?;
        if content.Width < self.region.right as i32 || content.Height < self.region.bottom as i32 {
            frame.Close()?;
            return Ok(false);
        }
        let surface: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: region was checked against content size and the initial pool size.
        // Each row is copied before unmapping the read-only staging texture.
        unsafe {
            let texture: ID3D11Texture2D = surface.GetInterface()?;
            self.context
                .CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &texture, 0, Some(&self.region));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for (i, row) in self.pixels.chunks_exact_mut(self.size.0 as usize * 4).enumerate() {
                std::ptr::copy_nonoverlapping(
                    mapped.pData.cast::<u8>().add(i * mapped.RowPitch as usize),
                    row.as_mut_ptr(),
                    row.len(),
                );
            }
            self.context.Unmap(&self.staging, 0);
        }
        frame.Close()?;
        Ok(true)
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

pub fn run(target: Target, folder: &Path, name: &str, stop: &AtomicBool) -> Result<PathBuf> {
    let _media = Media::start()?;
    let mut source = Source::open(target, true)?;
    let timeout = Instant::now() + Duration::from_secs(5);
    while !source.read()? {
        ensure!(
            Instant::now() < timeout && !stop.load(Ordering::Relaxed),
            "No frames arrived. Check the window is visible."
        );
        std::thread::sleep(Duration::from_millis(8));
    }
    let Options { mic, sound, gif } = target.options;
    let mut inputs = vec![];
    if sound {
        inputs.push(Input::open(true).context("System audio unavailable. Try again without sound.")?);
    }
    if mic {
        inputs.push(Input::open(false).context("Check Windows microphone access or turn the mic off.")?);
    }
    std::fs::create_dir_all(folder)?;
    let path = files::free_name(folder, name, "mp4")?;
    let mut movie = Movie::create(&path, source.size, !inputs.is_empty())?;
    let mut animation = gif.then(Gif::new).transpose()?;
    let (mut at, mut audio, mut next_gif) = (0, 0, 0);
    let start = Instant::now();
    let frame = 10_000_000 / i64::from(FPS);
    let result = (|| -> Result<()> {
        loop {
            if let Some(gif) = &animation
                && at >= next_gif
                && next_gif < 150_000_000
            {
                gif.frame(&source.pixels, source.size)?;
                next_gif += 1_000_000;
            }
            movie.video(&source.pixels, at, frame)?;
            let next = (at + frame).max((start.elapsed().as_nanos() / 100) as i64);
            let until = start + Duration::from_nanos(next as u64 * 100);
            std::thread::sleep(until.saturating_duration_since(Instant::now()));
            at = next;
            if !inputs.is_empty() {
                for input in &mut inputs {
                    input.drain()?;
                }
                let end = at * i64::from(RATE) / 10_000_000;
                while audio < end {
                    let frames = (end - audio).min(4800);
                    let mut mix = vec![0i16; frames as usize * 2];
                    for input in &mut inputs {
                        for sample in &mut mix {
                            *sample = sample.saturating_add(input.waiting.pop_front().unwrap_or(0));
                        }
                    }
                    movie.audio(&mix, audio)?;
                    audio += frames;
                }
            }
            if stop.load(Ordering::Relaxed) {
                break;
            }
            source.read()?;
        }
        Ok(())
    })();
    drop(inputs);
    drop(source);
    movie.finish()?;
    result?;
    if let Some(gif) = animation.take() {
        gif.finish(&files::free_name(folder, name, "gif")?)
            .context("MP4 saved. GIF export failed.")?;
    }
    Ok(path)
}

/// Shows a window of its own without taking the focus, and records that and nothing else.
#[test]
#[ignore = "live desktop: opens a small window for two seconds"]
fn records_a_window_of_its_own() -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, w};
    // SAFETY: a window of a built-in class, owned, pumped and destroyed by this thread.
    let hwnd = unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("Glaze recording test"),
            WS_OVERLAPPEDWINDOW,
            80,
            80,
            481,
            321,
            None,
            None,
            None,
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        hwnd
    };
    let dir = std::env::temp_dir().join(format!("glaze-recording-{}", std::process::id()));
    let stop = AtomicBool::new(false);
    let target = Target {
        at: (0, 0),
        area: Rect::new(0., 0., 1., 1.),
        window: Some(hwnd.0 as isize),
        pointer: false,
        options: Options { gif: true, ..Default::default() },
    };
    let result = std::thread::scope(|threads| {
        let recording = threads.spawn(|| run(target, &dir, "Own window", &stop));
        let opened = Instant::now();
        let mut start = None;
        while !recording.is_finished() {
            // Opening the device and the encoder is not part of the recording.
            if start.is_none() && std::fs::read_dir(&dir).is_ok_and(|mut files| files.next().is_some()) {
                start = Some(Instant::now());
            }
            stop.store(start.unwrap_or(opened).elapsed() > Duration::from_secs(2), Ordering::Relaxed);
            let mut msg = MSG::default();
            // SAFETY: pumps this thread's own messages, and changes what the window shows.
            unsafe {
                let _ = SetWindowTextW(hwnd, &HSTRING::from(format!("{:?}", opened.elapsed())));
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        recording.join().expect("recording thread")
    });
    // SAFETY: destroyed on the thread that made it.
    unsafe { DestroyWindow(hwnd)? };
    let path = result?;
    let frames = glaze_app::picture::steps(&path.with_extension("gif"), 32 * 1024 * 1024)?;
    let movie = std::fs::read(&path)?;
    let header = movie.windows(4).position(|b| b == b"mvhd").context("no movie header")?;
    let number = |at: usize| u32::from_be_bytes(movie[header + at..header + at + 4].try_into().unwrap());
    let seconds = number(20) as f32 / number(16) as f32;
    println!("{} bytes, {seconds:.2} s of video, {} frames of GIF", movie.len(), frames.len());
    assert!(seconds > 1.0 && (frames.len() as f32 - seconds * 10.0).abs() < 2.5, "ten GIF frames a second");
    assert!(movie.windows(4).any(|b| b == b"avc1"));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
