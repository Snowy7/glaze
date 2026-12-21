use crate::{Display, Event, GpuVendor, Orientation};
use windows::{
    Win32::Graphics::{
        Dxgi::{Common::*, *},
        Gdi::*,
    },
    core::{HSTRING, Interface, PCWSTR},
};

/// GDI names only join the two native APIs in memory. No device strings in the event.
pub(crate) fn snapshot([moved_widgets, healed_widgets]: [u32; 2]) -> Event {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    // SAFETY: only the dedicated telemetry worker changes, to keep mixed-DPI coordinates physical.
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let monitors = glaze_desktop::monitor_infos();
    let primary_index = monitors.iter().position(|m| m.primary).map(|i| i as u32);
    let mut displays: Vec<_> = monitors
        .iter()
        .map(|m| {
            let mut mode = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            let device = HSTRING::from(&m.device);
            // SAFETY: valid GDI device name and initialized DEVMODEW for a display.
            let (orientation, refresh_millihz) = unsafe {
                if EnumDisplaySettingsW(PCWSTR(device.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
                    let orientation = match mode.Anonymous1.Anonymous2.dmDisplayOrientation {
                        DMDO_DEFAULT => Orientation::Landscape,
                        DMDO_90 => Orientation::Portrait,
                        DMDO_180 => Orientation::LandscapeFlipped,
                        DMDO_270 => Orientation::PortraitFlipped,
                        _ => Orientation::Unknown,
                    };
                    (
                        orientation,
                        (mode.dmDisplayFrequency > 1).then(|| mode.dmDisplayFrequency.saturating_mul(1000)),
                    )
                } else {
                    (Orientation::Unknown, None)
                }
            };
            Display {
                width: m.rect.width as u32,
                height: m.rect.height as u32,
                x: m.rect.x,
                y: m.rect.y,
                scale_percent: (m.dpi * 100 + 48) / 96,
                refresh_millihz,
                orientation,
                hdr: None,
            }
        })
        .collect();
    let (mut gpu_vendor, mut gpu_model) = (GpuVendor::Other, 0);
    // SAFETY: read-only DXGI descriptions. No rendering device or persisted identifier.
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut i = 0;
            while let Ok(adapter) = factory.EnumAdapters1(i) {
                i += 1;
                let mut j = 0;
                while let Ok(output) = adapter.EnumOutputs(j) {
                    j += 1;
                    let Ok(desc) = output.GetDesc() else { continue };
                    if !desc.AttachedToDesktop.as_bool() {
                        continue;
                    }
                    let len = desc
                        .DeviceName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(desc.DeviceName.len());
                    let name = String::from_utf16_lossy(&desc.DeviceName[..len]);
                    let Some(index) = monitors.iter().position(|m| m.device == name) else {
                        continue;
                    };
                    if monitors[index].primary
                        && let Ok(gpu) = adapter.GetDesc1()
                    {
                        gpu_model = gpu.DeviceId;
                        gpu_vendor = match gpu.VendorId {
                            0x10de => GpuVendor::Nvidia,
                            0x1002 => GpuVendor::Amd,
                            0x8086 => GpuVendor::Intel,
                            0x1414 => GpuVendor::Microsoft,
                            _ => GpuVendor::Other,
                        };
                    }
                    if let Ok(out) = output.cast::<IDXGIOutput6>().and_then(|out| out.GetDesc1()) {
                        displays[index].hdr =
                            Some(out.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
                    }
                }
            }
        }
    }
    Event::Displays {
        display_count: displays.len() as u32,
        displays,
        primary_index,
        gpu_vendor,
        gpu_model,
        moved_widgets,
        healed_widgets,
    }
}
