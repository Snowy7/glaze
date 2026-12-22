//! History stills occupy the bottom of the desktop band. They never activate or play media.
use glaze_desktop::Monitor;
use glaze_theme::{Fit, LoadedTheme, Wallpaper};
use glaze_ui::{DisplayList, Image, Kind, Op, Rect, Rgba, Role, Surface, Ui};
use std::{path::PathBuf, sync::Arc};

pub fn still_path(theme: &LoadedTheme) -> Option<PathBuf> {
    let actual = match &theme.theme.wallpaper {
        Wallpaper::Image(image) => Some(theme.asset(&image.source)),
        Wallpaper::Slideshow(slideshow) => {
            let mut files: Vec<_> = std::fs::read_dir(theme.asset(&slideshow.folder))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                        matches!(
                            e.to_ascii_lowercase().as_str(),
                            "png" | "jpg" | "jpeg" | "webp" | "bmp"
                        )
                    })
                })
                .collect();
            files.sort();
            files.into_iter().next()
        }
        _ => None,
    };
    actual.filter(|p| p.is_file()).or_else(|| {
        ["preview.png", "preview.jpg", "preview.jpeg", "preview.webp"]
            .into_iter()
            .map(|name| theme.dir.join(name))
            .find(|p| p.is_file())
    })
}

fn load_still(path: &std::path::Path, max: (u32, u32)) -> anyhow::Result<(Image, (f32, f32))> {
    crate::bitmap::decode(path, max, 65536)
}

fn fit(theme: &LoadedTheme) -> Fit {
    match &theme.theme.wallpaper {
        Wallpaper::Image(i) => i.fit,
        Wallpaper::Slideshow(i) => i.fit,
        Wallpaper::Video(i) => i.fit,
        _ => Fit::Cover,
    }
}

fn image_rect(size: (f32, f32), screen: Rect, fit: Fit) -> Rect {
    let scale = match fit {
        Fit::Cover => (screen.width() / size.0).max(screen.height() / size.1),
        Fit::Contain => (screen.width() / size.0).min(screen.height() / size.1),
        Fit::Center => 1.0,
        Fit::Stretch => return screen,
    };
    let (w, h) = (size.0 * scale, size.1 * scale);
    Rect::new(
        screen.left + (screen.width() - w) / 2.0,
        screen.top + (screen.height() - h) / 2.0,
        w,
        h,
    )
}

#[derive(Default)]
pub struct Still {
    stamp: Option<Stamp>,
    worker: Option<std::sync::mpsc::Sender<Request>>,
    pending: Option<std::sync::mpsc::Receiver<anyhow::Result<Option<StillImage>>>>,
    surfaces: Vec<Surface>,
}

type StillImage = (Image, (f32, f32));

struct Request {
    theme: LoadedTheme,
    max: (u32, u32),
    reply: std::sync::mpsc::Sender<anyhow::Result<Option<StillImage>>>,
}

fn decoder() -> std::sync::mpsc::Sender<Request> {
    let (send, requests) = std::sync::mpsc::channel::<Request>();
    std::thread::spawn(move || {
        while let Ok(first) = requests.recv() {
            let request = requests.try_iter().last().unwrap_or(first);
            let result = glaze_desktop::desktop_wallpaper::Apartment::enter().and_then(|_sta| {
                still_path(&request.theme)
                    .map(|path| load_still(&path, request.max))
                    .transpose()
            });
            if request.reply.send(result).is_ok() {
                crate::inbox::post(windows::Win32::UI::WindowsAndMessaging::WM_APP + 48, 0);
            }
        }
    });
    send
}

#[derive(PartialEq)]
struct Stamp {
    sequence: u64,
    monitors: Vec<(String, glaze_desktop::Rect)>,
    parent: isize,
}
impl Still {
    pub fn clear(&mut self) {
        self.surfaces.clear();
        self.stamp = None;
        self.pending = None;
    }

    /// Called after widget reconciliation so new still HWNDs are below all previewed widgets.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        sequence: Option<u64>,
        theme: Option<&LoadedTheme>,
        monitors: &[Monitor],
        anchor: Option<windows::Win32::Foundation::HWND>,
    ) -> anyhow::Result<()> {
        let (Some(sequence), Some(theme), Some(parent)) = (sequence, theme, anchor) else {
            self.clear();
            return Ok(());
        };
        let stamp = Stamp {
            sequence,
            monitors: monitors
                .iter()
                .map(|m| (m.device.clone(), m.rect))
                .collect(),
            parent: parent.0 as isize,
        };
        if self.stamp.as_ref() != Some(&stamp) {
            if self
                .stamp
                .as_ref()
                .is_some_and(|old| old.parent != stamp.parent || old.monitors != stamp.monitors)
            {
                self.clear();
            }
            let max = monitors.iter().fold((1, 1), |(w, h), m| {
                (w.max(m.rect.width as u32), h.max(m.rect.height as u32))
            });
            let (reply, pending) = std::sync::mpsc::channel();
            self.worker
                .get_or_insert_with(decoder)
                .send(Request {
                    theme: theme.clone(),
                    max,
                    reply,
                })
                .map_err(|_| anyhow::anyhow!("wallpaper decoder stopped"))?;
            self.pending = Some(pending);
            self.stamp = Some(stamp);
        }
        let Some(result) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return self.keep_bottom(parent, true);
        };
        self.pending = None;
        self.surfaces.clear();
        let Some((image, native)) = result? else {
            return Ok(());
        };
        let image = Arc::new(image);
        for monitor in monitors {
            let r = monitor.rect;
            let screen = Rect::new(0., 0., r.width as f32, r.height as f32);
            let mut surface = Surface::new(
                Kind::Popup { activate: false },
                "Studio history wallpaper still",
                Role::Pane,
            )?;
            surface.set_no_activate(true);
            surface.set_click_through(true);
            prepare(surface.hwnd())?;
            surface.present(
                ui,
                (r.x, r.y),
                (r.width as u32, r.height as u32),
                DisplayList {
                    ops: vec![
                        Op::Fill {
                            rect: screen,
                            radius: 0.,
                            color: Rgba::rgb8([18, 18, 18], 1.),
                        },
                        Op::Clipped {
                            rect: screen,
                            ops: vec![Op::Image {
                                rect: image_rect(native, screen, fit(theme)),
                                image: image.clone(),
                                opacity: 1.,
                                source: None,
                            }]
                            .into(),
                        },
                    ],
                    ..Default::default()
                },
            )?;
            self.surfaces.push(surface);
        }
        self.keep_bottom(parent, true)
    }

    /// Stills are a contiguous run directly above Explorer, under widgets and their glass.
    /// A newly reconciled widget may have entered below an existing still; repair that too.
    fn keep_bottom(
        &self,
        anchor: windows::Win32::Foundation::HWND,
        show: bool,
    ) -> anyhow::Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::*;
        // SAFETY: query the anchor's neighbours, moving only these owned no-activate windows.
        unsafe {
            let mut before = GetWindow(anchor, GW_HWNDPREV).unwrap_or(HWND_TOP);
            while self.surfaces.iter().any(|s| s.hwnd() == before) {
                before = GetWindow(before, GW_HWNDPREV).unwrap_or(HWND_TOP);
            }
            for surface in &self.surfaces {
                let visible = IsWindowVisible(surface.hwnd()).as_bool();
                if GetWindow(surface.hwnd(), GW_HWNDPREV).ok() != Some(before) || (show && !visible)
                {
                    SetWindowPos(
                        surface.hwnd(),
                        Some(before),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE
                            | SWP_NOSIZE
                            | SWP_NOACTIVATE
                            | if show {
                                SWP_SHOWWINDOW
                            } else {
                                SET_WINDOW_POS_FLAGS(0)
                            },
                    )?;
                }
                before = surface.hwnd();
            }
        }
        Ok(())
    }
}

/// Use explicit band placement: DesktopChild intentionally refuses arbitrary z-order moves.
fn prepare(window: windows::Win32::Foundation::HWND) -> anyhow::Result<()> {
    use windows::Win32::{Foundation::HANDLE, UI::WindowsAndMessaging::*};
    // SAFETY: this marks only our own HWND as a desktop-band member; the property is a tag,
    // not an owned handle. Windows removes it with the HWND. No other window is changed.
    unsafe {
        SetPropW(
            window,
            windows::core::w!("glaze.ui.desktop"),
            Some(HANDLE(std::ptr::dangling_mut())),
        )?;
        SetWindowPos(
            window,
            Some(HWND_NOTOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stills_stay_below_widgets_created_after_the_preview() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        let _ui = Ui::new().unwrap();
        let anchor = Surface::new(
            Kind::Popup { activate: false },
            "Hidden History anchor test",
            Role::Pane,
        )
        .unwrap();
        let widget = Surface::new(
            Kind::Popup { activate: false },
            "Hidden History widget test",
            Role::Pane,
        )
        .unwrap();
        let first = Surface::new(
            Kind::Popup { activate: false },
            "Hidden first still test",
            Role::Pane,
        )
        .unwrap();
        let second = Surface::new(
            Kind::Popup { activate: false },
            "Hidden second still test",
            Role::Pane,
        )
        .unwrap();
        for window in [&anchor, &widget, &first, &second] {
            prepare(window.hwnd()).unwrap();
        }
        let still = Still {
            surfaces: vec![first, second],
            ..Default::default()
        };
        let foreground = unsafe { GetForegroundWindow() };
        // Arrange only our hidden HWNDs; no real desktop/window or synthetic input is used.
        unsafe {
            let before = GetWindow(anchor.hwnd(), GW_HWNDPREV).unwrap_or(HWND_TOP);
            SetWindowPos(
                widget.hwnd(),
                Some(before),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        still.keep_bottom(anchor.hwnd(), false).unwrap();
        let assert_order = || unsafe {
            assert_eq!(
                GetWindow(widget.hwnd(), GW_HWNDNEXT).unwrap(),
                still.surfaces[0].hwnd()
            );
            assert_eq!(
                GetWindow(still.surfaces[1].hwnd(), GW_HWNDNEXT).unwrap(),
                anchor.hwnd()
            );
        };
        assert_order();
        // Reproduce a later widget entering under a still; the next update must put it above.
        unsafe {
            SetWindowPos(
                widget.hwnd(),
                Some(still.surfaces[0].hwnd()),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        still.keep_bottom(anchor.hwnd(), false).unwrap();
        assert_order();
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        assert!(
            still
                .surfaces
                .iter()
                .all(|s| unsafe { !IsWindowVisible(s.hwnd()).as_bool() })
        );
    }
    #[test]
    fn large_stills_decode_with_bounded_pixels_and_retain_native_center_size() {
        let _ui = Ui::new().unwrap();
        let path =
            std::env::temp_dir().join(format!("glaze-history-still-{}.bmp", std::process::id()));
        let mut bmp = vec![0u8; 54 + 8192 * 2 * 3];
        bmp[..2].copy_from_slice(b"BM");
        let len = bmp.len() as u32;
        bmp[2..6].copy_from_slice(&len.to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&8192u32.to_le_bytes());
        bmp[22..26].copy_from_slice(&2u32.to_le_bytes());
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
        std::fs::write(&path, bmp).unwrap();
        let result = load_still(&path, (2560, 1440));
        std::fs::remove_file(&path).unwrap();
        let (image, native) = result.unwrap();
        assert_eq!(native, (8192., 2.));
        assert_eq!(image.width, 2560);
        assert_eq!(image.height, 1);
        assert_eq!(
            image_rect(native, Rect::new(0., 0., 2560., 1440.), Fit::Center).width(),
            8192.
        );
    }
    #[test]
    fn past_still_obeys_its_own_fit_on_each_display() {
        let screen = Rect::new(0., 0., 1920., 1080.);
        let cover = image_rect((100., 100.), screen, Fit::Cover);
        assert_eq!(cover.width(), 1920.);
        assert_eq!(cover.height(), 1920.);
        let contain = image_rect((100., 100.), screen, Fit::Contain);
        assert_eq!(contain.width(), 1080.);
        assert_eq!(contain.left, 420.);
        assert_eq!(image_rect((100., 100.), screen, Fit::Stretch), screen);
        assert_eq!(image_rect((100., 100.), screen, Fit::Center).width(), 100.);
    }
}
