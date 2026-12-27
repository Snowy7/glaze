use glaze_ui::Image;

/// Decode upright at a display-sized bound, retaining native dimensions for pixel-for-pixel Center.
pub(crate) fn decode(
    path: &std::path::Path,
    max: (u32, u32),
    limit: u32,
) -> anyhow::Result<(Image, (f32, f32))> {
    use windows::Win32::{
        Foundation::GENERIC_READ,
        Graphics::Imaging::*,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    };
    use windows::core::Interface;
    // SAFETY: The caller initialized COM on this thread; local WIC objects copy into a bounded BGRA buffer.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = wic.CreateDecoderFromFilename(
            &windows::core::HSTRING::from(path.as_os_str()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnLoad,
        )?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        anyhow::ensure!(
            w > 0 && h > 0 && w <= limit && h <= limit,
            "invalid image dimensions"
        );
        let turn = glaze_app::picture::Turn::of(&frame);
        let (native, max) = if turn.sideways() { ((h as f32, w as f32), (max.1, max.0)) } else { ((w as f32, h as f32), max) };
        let scale = (max.0.min(4096) as f64 / w as f64)
            .min(max.1.min(4096) as f64 / h as f64)
            .min(1.);
        let width = (w as f64 * scale).round().max(1.) as u32;
        let height = (h as f64 * scale).round().max(1.) as u32;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, width, height, WICBitmapInterpolationModeFant)?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        let (width, height) = if turn.sideways() { (height, width) } else { (width, height) };
        let mut pixels = vec![0; width as usize * height as usize * 4];
        turn.apply(&wic, converter.cast()?)?.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
        Ok((
            Image {
                width,
                height,
                pixels,
            },
            native,
        ))
    }
}
