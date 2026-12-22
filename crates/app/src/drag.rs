//! Drag local pictures to another program. The shell supplies all file formats.
use anyhow::{Result, ensure};
use glaze_ui::Image;
use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, Ole::*, SystemServices::*},
        UI::Shell::*,
    },
    core::{BOOL, HRESULT, HSTRING, implement},
};

#[implement(IDropSource)]
struct Source;
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.contains(MK_LBUTTON) {
            HRESULT(0)
        } else {
            DRAGDROP_S_DROP
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Run on the OLE thread, outside the view callback. A cancelled drag is not a drop.
pub fn pictures(paths: &[PathBuf], thumbnail: Option<&Image>) -> Result<bool> {
    ensure!(!paths.is_empty(), "Select a picture first");
    let mut ids = Vec::with_capacity(paths.len());
    // SAFETY: keep every PIDL through shell array construction, including on a partial failure.
    let items = unsafe {
        let parsed = paths.iter().try_for_each(|path| {
            let mut id = std::ptr::null_mut();
            let known = crate::files::known_file(false, 0, 0)?;
            SHParseDisplayName(&HSTRING::from(path.as_path()), &known, &mut id, 0, None)?;
            ids.push(id.cast_const());
            windows::core::Result::Ok(())
        });
        let items = parsed.and_then(|()| SHCreateShellItemArrayFromIDLists(&ids));
        for id in ids {
            CoTaskMemFree(Some(id.cast()));
        }
        items?
    };
    // SAFETY: both COM objects and the effect buffer outlive the modal drag.
    unsafe {
        let data: IDataObject = items.BindToHandler(None, &BHID_DataObject)?;
        if let Some(image) = thumbnail {
            let _ = preview(&data, image, paths.len());
        }
        let source: IDropSource = Source.into();
        let mut effect = DROPEFFECT_NONE;
        let status = DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect);
        status.ok()?;
        Ok(status == DRAGDROP_S_DROP && effect != DROPEFFECT_NONE)
    }
}

fn preview(data: &IDataObject, image: &Image, count: usize) -> Result<()> {
    let scale = (156.0 / image.width.max(image.height) as f32).min(1.0);
    let w = (image.width as f32 * scale).round().max(1.0) as u32;
    let h = (image.height as f32 * scale).round().max(1.0) as u32;
    let mut small = crate::picture::cover(image, w, h);
    if count > 1 {
        // Render the count into the actual drag image so it follows across process boundaries.
        let digits = count.to_string();
        let font = [
            0x7b6f, 0x2492, 0x73e7, 0x73cf, 0x5bc9, 0x79cf, 0x79ef, 0x7249, 0x7bef, 0x7bcf,
        ];
        let width = digits.len() as u32 * 8 + 6;
        for y in 0..16.min(h) {
            for x in 0..width.min(w) {
                let on = x >= 4
                    && (3..13).contains(&y)
                    && (x - 4) % 8 < 6
                    && digits.as_bytes().get(((x - 4) / 8) as usize).is_some_and(|d| {
                        font[(d - b'0') as usize] & (1 << (14 - ((y - 3) / 2 * 3 + (x - 4) % 8 / 2))) != 0
                    });
                let i = ((y * w + x) * 4) as usize;
                small.pixels[i..i + 4].copy_from_slice(if on { &[255; 4] } else { &[32, 32, 32, 255] });
            }
        }
    }
    // SAFETY: top-down BGRA matches Image. On success the helper owns the bitmap.
    unsafe {
        let helper: IDragSourceHelper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
        let bitmap = CreateBitmap(w as i32, h as i32, 1, 32, Some(small.pixels.as_ptr().cast()));
        ensure!(!bitmap.is_invalid(), "Could not prepare a drag image");
        let drag = SHDRAGIMAGE {
            sizeDragImage: SIZE {
                cx: w as i32,
                cy: h as i32,
            },
            ptOffset: POINT {
                x: w as i32 / 2,
                y: h as i32 / 2,
            },
            hbmpDragImage: bitmap,
            crColorKey: COLORREF(u32::MAX),
        };
        if let Err(e) = helper.InitializeFromBitmap(&drag, data) {
            let _ = DeleteObject(bitmap.into());
            return Err(e.into());
        }
    }
    Ok(())
}
