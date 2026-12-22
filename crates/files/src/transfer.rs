//! Explorer-compatible OLE clipboard and drag/drop. The shell supplies IDataObject, including
//! CF_HDROP and shell namespace formats; file mutations still go through IFileOperation.
use crate::{app::App, backend::WAKE, shell::Operation};
use anyhow::{Result, ensure};
use glaze_ui::{Point, Rect};
use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            Com::*, DataExchange::RegisterClipboardFormatW, Memory::*, Ole::*, SystemServices::*,
        },
        UI::{Shell::*, WindowsAndMessaging::PostMessageW},
    },
    core::{Ref, implement},
};

fn format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

struct Medium(STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        // SAFETY: this guard owns the STGMEDIUM returned by GetData and releases it once.
        unsafe { ReleaseStgMedium(&mut self.0) };
    }
}

pub fn data_object(paths: &[String]) -> Result<IDataObject> {
    crate::native::selection_object(HWND::default(), paths)
}

fn effect_format() -> u16 {
    // SAFETY: the constant registered-format name is terminated and remains live for the call.
    unsafe { RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect")) as u16 }
}

/// Hands a data object a copy of `bytes` under a clipboard format.
fn set_data(data: &IDataObject, id: u16, bytes: &[u8]) -> Result<()> {
    // SAFETY: the movable HGLOBAL has the size of `bytes` and is locked before writing; SetData transfers ownership only on success.
    unsafe {
        let global = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len())?;
        let pointer = GlobalLock(global);
        if pointer.is_null() {
            let _ = GlobalFree(Some(global));
            anyhow::bail!("Allocating clipboard data");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast(), bytes.len());
        let _ = GlobalUnlock(global);
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: global },
            ..Default::default()
        };
        if let Err(error) = data.SetData(&format(id), &medium, true) {
            let _ = GlobalFree(Some(global));
            return Err(error.into());
        }
    }
    Ok(())
}

pub fn copy(paths: &[String], cutting: bool) -> Result<()> {
    let data = data_object(paths)?;
    let effect = if cutting {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY
    };
    set_data(&data, effect_format(), &effect.0.to_le_bytes())?;
    // SAFETY: the OLE UI thread hands its live data object to the clipboard, which retains it.
    unsafe { OleSetClipboard(&data)? };
    Ok(())
}

pub fn files(data: &IDataObject) -> Result<Vec<String>> {
    // SAFETY: IDataObject returns an owned medium, released by the immediately constructed guard.
    let medium = Medium(unsafe { data.GetData(&format(15)) }?);
    ensure!(
        medium.0.tymed == TYMED_HGLOBAL.0 as u32,
        "Clipboard does not contain files"
    );
    // SAFETY: tymed was checked to be TYMED_HGLOBAL before reading this union member.
    let drop = HDROP(unsafe { medium.0.u.hGlobal }.0);
    // SAFETY: the live CF_HDROP medium owns this handle for the query.
    let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
    ensure!(count <= 100_000, "Too many clipboard files");
    let mut paths = Vec::with_capacity(count as usize);
    for i in 0..count {
        // SAFETY: the CF_HDROP handle remains owned by medium while querying each filename length.
        let length = unsafe { DragQueryFileW(drop, i, None) } as usize;
        ensure!(length <= 32_768, "Clipboard filename is too long");
        let mut path = vec![0; length + 1];
        // SAFETY: the filename buffer has the queried length plus its terminator and the medium remains live.
        unsafe {
            DragQueryFileW(drop, i, Some(&mut path));
        }
        paths.push(String::from_utf16_lossy(&path[..length]));
    }
    Ok(paths)
}

pub fn paste(destination: String) -> Result<Operation> {
    // SAFETY: the UI thread has initialized OLE and receives an owned clipboard IDataObject.
    let data = unsafe { OleGetClipboard() }?;
    let paths = files(&data)?;
    // SAFETY: the format descriptor is live and a successful returned medium is immediately guarded.
    let moving = unsafe { data.GetData(&format(effect_format())) }
        .ok()
        .is_some_and(|medium| {
            let medium = Medium(medium);
            if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
                return false;
            }
            // SAFETY: tymed was checked before accessing its HGLOBAL union member.
            let global = unsafe { medium.0.u.hGlobal };
            // SAFETY: this live medium owns the HGLOBAL; size is checked before reading a DWORD.
            if unsafe { GlobalSize(global) } < size_of::<u32>() {
                return false;
            }
            // SAFETY: the medium owns this HGLOBAL until after the matching unlock.
            let pointer = unsafe { GlobalLock(global) };
            if pointer.is_null() {
                return false;
            }
            // SAFETY: the effect allocation is checked to contain a DWORD and remains locked while reading it.
            let moving = unsafe { pointer.cast::<u32>().read() } & DROPEFFECT_MOVE.0 != 0;
            // SAFETY: this balances the successful GlobalLock above while the medium still owns the handle.
            unsafe {
                let _ = GlobalUnlock(global);
            }
            moving
        });
    Ok(Operation::Copy {
        paths,
        destination,
        moving,
    })
}

pub fn flush() {
    // SAFETY: the OLE UI thread flushes the shell clipboard object before its process exits.
    let _ = unsafe { OleFlushClipboard() };
}

/// Drags items out of `window` until they are dropped. The shell draws them under the pointer,
/// with a count and what a drop would do.
pub fn drag(window: HWND, paths: &[String]) -> Result<bool> {
    let data = data_object(paths)?;
    // SAFETY: the OLE UI thread retains the data object through the synchronous drag loop.
    // Canceling is not an error: it ends with no effect.
    let effect = unsafe {
        SHDoDragDrop(
            Some(window),
            &data,
            None::<&IDropSource>,
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
        )
    }?;
    Ok(effect != DROPEFFECT_NONE)
}

/// What a drop does, as in Explorer: Ctrl copies, Shift moves, and without either it moves
/// within a drive and copies to another. Items never go into themselves, and moving them to
/// the folder they are in does nothing.
fn wanted(copy: bool, shift: bool, paths: &[String], destination: &str) -> DROPEFFECT {
    let volume = |path: &str| -> String {
        let parts = if path.starts_with(r"\\") { 4 } else { 1 };
        let parts: Vec<_> = path.split('\\').take(parts).collect();
        parts.join(r"\").to_lowercase()
    };
    if paths
        .iter()
        .any(|path| crate::shell::is_same_or_descendant(path, destination))
    {
        DROPEFFECT_NONE
    } else if copy {
        DROPEFFECT_COPY
    } else if paths
        .iter()
        .all(|path| crate::shell::same_parent(path, destination))
    {
        DROPEFFECT_NONE
    } else if shift || paths.iter().all(|path| volume(path) == volume(destination)) {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY
    }
}

#[implement(IDropTarget)]
struct Target {
    enabled: Arc<AtomicBool>,
    destination: Arc<Mutex<Option<String>>>,
    regions: Arc<Mutex<Vec<DropRegion>>>,
    sender: Sender<Operation>,
    hwnd: usize,
    allowed: Cell<DROPEFFECT>,
    /// Draws the shell's picture of the items over our window.
    helper: Option<IDropTargetHelper>,
    /// The drag over the window now. None when it carries no files.
    dragged: RefCell<Option<Dragged>>,
}

struct Dragged {
    data: IDataObject,
    paths: Vec<String>,
    /// The last answer, kept while the pointer stays over one folder.
    last: Option<(u32, String, DROPEFFECT)>,
}

impl Target_Impl {
    fn destination_at(&self, point: &POINTL) -> Option<String> {
        // OLE reports screen coordinates. Hit rectangles live in client space
        // and stay valid even when Windows moves the existing layered bitmap.
        let (left, top) = crate::native::origin(HWND(self.hwnd as _));
        let (x, y) = (point.x - left, point.y - top);
        let root = self.destination.lock().ok().and_then(|p| p.clone());
        self.regions
            .lock()
            .ok()
            .and_then(|regions| region_at(&regions, x as f32, y as f32).map(|r| r.path.clone()))
            .or(root)
    }
    fn effect(&self, keys: MODIFIERKEYS_FLAGS, point: &POINTL) -> DROPEFFECT {
        let mut dragged = self.dragged.borrow_mut();
        let Some(dragged) = dragged.as_mut() else {
            return DROPEFFECT_NONE;
        };
        let Some(destination) = self
            .destination_at(point)
            .filter(|_| self.enabled.load(Ordering::Relaxed))
        else {
            describe(&dragged.data, DROPEFFECT_NONE, "");
            dragged.last = None;
            return DROPEFFECT_NONE;
        };
        if let Some((was, to, effect)) = &dragged.last
            && (*was, to) == (keys.0, &destination)
        {
            return *effect;
        }
        let (control, shift) = (keys.contains(MK_CONTROL), keys.contains(MK_SHIFT));
        let wanted = wanted(control, shift, &dragged.paths, &destination);
        let effect = if self.allowed.get().contains(wanted) {
            wanted
        } else if !shift && self.allowed.get().contains(DROPEFFECT_COPY) {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        describe(&dragged.data, effect, &destination);
        dragged.last = Some((keys.0, destination, effect));
        effect
    }
}

/// Says what a drop would do beside the shell's picture of the items.
fn describe(data: &IDataObject, effect: DROPEFFECT, destination: &str) {
    let (image, message) = match effect {
        DROPEFFECT_MOVE => (DROPIMAGE_MOVE, "Move to %1"),
        DROPEFFECT_COPY => (DROPIMAGE_COPY, "Copy to %1"),
        _ => (DROPIMAGE_INVALID, ""),
    };
    let mut bytes = image.0.to_le_bytes().to_vec();
    for text in [message, &crate::progress::folder_label(destination)] {
        let mut wide = [0u16; 260];
        for (slot, unit) in wide[..259].iter_mut().zip(text.encode_utf16()) {
            *slot = unit;
        }
        bytes.extend(wide.iter().flat_map(|unit| unit.to_le_bytes()));
    }
    // SAFETY: the constant registered-format name is terminated and remains live for the call.
    let id = unsafe { RegisterClipboardFormatW(CFSTR_DROPDESCRIPTION) } as u16;
    // Only the words are lost with a source that cannot take them.
    let _ = set_data(data, id, &bytes);
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // SAFETY: OLE supplies a non-null writable effect pointer for the lifetime of this callback.
        self.allowed.set(unsafe { *effect });
        *self.dragged.borrow_mut() = data.as_ref().and_then(|data| {
            Some(Dragged {
                paths: files(data).ok().filter(|paths| !paths.is_empty())?,
                data: data.clone(),
                last: None,
            })
        });
        let chosen = self.effect(keys, point);
        // SAFETY: OLE supplies a non-null writable effect pointer for the lifetime of this callback.
        unsafe {
            *effect = chosen;
        }
        if let (Some(helper), Some(data)) = (&self.helper, data.as_ref()) {
            // SAFETY: our own window, a live data object and a point on this stack.
            let _ = unsafe { helper.DragEnter(HWND(self.hwnd as _), data, &at(point), chosen) };
        }
        Ok(())
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if self.dragged.borrow().is_some() && self.enabled.load(Ordering::Relaxed) {
            let accepts = self.effect(keys, point) != DROPEFFECT_NONE;
            crate::native::geometry_changed(crate::native::GeometryChange::DragOver(
                point.x, point.y, accepts,
            ));
        }
        // SAFETY: OLE supplies a non-null writable effect pointer for the lifetime of this callback.
        unsafe {
            *effect = self.effect(keys, point);
        }
        if let Some(helper) = &self.helper {
            // SAFETY: a point on this stack and the effect just written.
            let _ = unsafe { helper.DragOver(&at(point), *effect) };
        }
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        if let Some(dragged) = self.dragged.take() {
            describe(&dragged.data, DROPEFFECT_NONE, "");
        }
        if let Some(helper) = &self.helper {
            // SAFETY: balances DragEnter on this thread.
            let _ = unsafe { helper.DragLeave() };
        }
        crate::native::geometry_changed(crate::native::GeometryChange::DragEnd);
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let chosen = self.effect(keys, point);
        if let (Some(helper), Some(data)) = (&self.helper, data.as_ref()) {
            // SAFETY: a live data object and a point on this stack.
            let _ = unsafe { helper.Drop(data, &at(point), chosen) };
        }
        crate::native::geometry_changed(crate::native::GeometryChange::DragEnd);
        let dragged = self.dragged.take();
        // SAFETY: OLE supplies a non-null writable effect pointer for the lifetime of this callback.
        unsafe {
            *effect = DROPEFFECT_NONE;
        }
        if chosen == DROPEFFECT_NONE {
            return Ok(());
        }
        if let Some(destination) = self.destination_at(point)
            && let Some(Dragged { paths, .. }) = dragged
            && self
                .sender
                .send(Operation::Copy {
                    paths,
                    destination,
                    moving: chosen == DROPEFFECT_MOVE,
                })
                .is_ok()
        {
            // We move the files ourselves. Reporting a move would have the source delete them.
            if chosen == DROPEFFECT_COPY {
                // SAFETY: OLE supplies a non-null writable effect pointer for the lifetime of this callback.
                unsafe {
                    *effect = chosen;
                }
            }
            // SAFETY: this pointer-free wake targets our HWND and safely fails if it has closed.
            let _ = unsafe { PostMessageW(Some(HWND(self.hwnd as _)), WAKE, WPARAM(0), LPARAM(0)) };
        }
        Ok(())
    }
}

/// A narrow leading and trailing band inside the list only. The sidebar,
/// tabs and preview pane have their own hit maps and must not scroll the list.
fn edge_scroll(view: Rect, at: Point, scale: f32) -> f32 {
    if !view.contains(at) {
        return 0.0;
    }
    let band = (32.0 * scale).min(view.height() * 0.25);
    if at.y < view.top + band {
        -24.0 * scale
    } else if at.y >= view.bottom - band {
        24.0 * scale
    } else {
        0.0
    }
}

/// A place that takes drops for a folder other than the open one.
pub struct DropRegion {
    pub rect: Rect,
    pub path: String,
    pub opens: Opens,
}

/// What holding a drag over a place does after a moment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Opens {
    Nothing,
    Folder,
    Tab(usize),
}
impl Opens {
    fn after(self) -> Option<Duration> {
        match self {
            Self::Nothing => None,
            Self::Folder => Some(Duration::from_millis(1200)),
            Self::Tab(_) => Some(Duration::from_millis(600)),
        }
    }
}

fn region_at(regions: &[DropRegion], x: f32, y: f32) -> Option<&DropRegion> {
    regions
        .iter()
        .find(|region| region.rect.contains(Point::new(x, y)))
}

fn at(point: &POINTL) -> POINT {
    POINT {
        x: point.x,
        y: point.y,
    }
}

/// The place a drag is over, drawn highlighted.
pub struct Hover {
    pub rect: Rect,
    path: String,
    opens: Opens,
    since: Instant,
    opened: bool,
}

impl App {
    /// A drag moved over the window, or stayed. Whether to draw again.
    ///
    /// Our own drags run inside Windows' loop instead of ours, so this also takes in what the
    /// workers have finished.
    pub fn drag_over(&mut self, point: Point, accepts: bool, now: Instant) -> Result<bool> {
        let mut changed = self.replies()?;
        if now.duration_since(self.drag_scrolled) >= Duration::from_millis(50) {
            let by = edge_scroll(self.geometry.viewport, point, self.surface.scale());
            if by != 0.0 && self.scroll.scroll_by(by, false, now) {
                self.drag_scrolled = now;
                changed = true;
            }
        }
        let over = self.drop_target.regions.lock().ok().and_then(|regions| {
            region_at(&regions, point.x, point.y)
                // A tab opens even when it shows the folder the items are in.
                .filter(|r| accepts || matches!(r.opens, Opens::Tab(_)))
                .map(|r| (r.rect, r.path.clone(), r.opens))
        });
        match (&mut self.drag_hover, over) {
            (None, None) => {}
            (Some(hover), Some((rect, path, opens)))
                if (&hover.path, hover.opens) == (&path, opens) =>
            {
                changed |= hover.rect != rect;
                hover.rect = rect;
                let due = opens
                    .after()
                    .is_some_and(|after| now - hover.since >= after);
                if due && !hover.opened {
                    hover.opened = true;
                    match opens {
                        Opens::Tab(index) => self.switch_tab(index)?,
                        _ => self.navigate(path, true)?,
                    }
                    changed = true;
                }
            }
            (_, over) => {
                self.drag_hover = over.map(|(rect, path, opens)| Hover {
                    rect,
                    path,
                    opens,
                    since: now,
                    opened: false,
                });
                changed = true;
            }
        }
        Ok(changed)
    }

    /// The drag left the window or was dropped.
    pub fn drag_end(&mut self) -> bool {
        self.drag_hover.take().is_some()
    }
}

pub struct DropTarget {
    hwnd: HWND,
    _target: IDropTarget,
    pub destination: Arc<Mutex<Option<String>>>,
    pub enabled: Arc<AtomicBool>,
    pub regions: Arc<Mutex<Vec<DropRegion>>>,
    pub requests: Receiver<Operation>,
}
impl DropTarget {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let destination = Arc::new(Mutex::new(None));
        let enabled = Arc::new(AtomicBool::new(false));
        let regions = Arc::new(Mutex::new(Vec::new()));
        let (sender, requests) = mpsc::channel();
        let target: IDropTarget = Target {
            enabled: enabled.clone(),
            destination: destination.clone(),
            regions: regions.clone(),
            sender,
            hwnd: hwnd.0 as usize,
            allowed: Cell::new(DROPEFFECT_NONE),
            // SAFETY: an in-process shell object, created and used on this OLE UI thread.
            helper: unsafe {
                CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok()
            },
            dragged: RefCell::new(None),
        }
        .into();
        // SAFETY: the OLE UI thread registers its own live HWND with a retained IDropTarget.
        unsafe {
            RegisterDragDrop(hwnd, &target)?;
        }
        Ok(Self {
            hwnd,
            _target: target,
            destination,
            enabled,
            regions,
            requests,
        })
    }
}
impl Drop for DropTarget {
    fn drop(&mut self) {
        // SAFETY: this balances RegisterDragDrop for this window before its target is released.
        let _ = unsafe { RevokeDragDrop(self.hwnd) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ole_keeps_the_folder_target_when_the_window_moves() -> Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
        struct Ole;
        impl Drop for Ole {
            fn drop(&mut self) {
                // SAFETY: balances this thread's successful OleInitialize.
                unsafe { OleUninitialize() }
            }
        }
        // SAFETY: initializes OLE on this test thread only.
        unsafe { OleInitialize(None)? };
        let _ole = Ole;
        let _ui = glaze_ui::Ui::new()?;
        let surface = glaze_ui::Surface::new(
            glaze_ui::Kind::App { min: (300, 250) },
            "Drop test",
            glaze_ui::Role::Window,
        )?;
        let hwnd = surface.hwnd();
        let target = DropTarget::new(hwnd)?;
        target.enabled.store(true, Ordering::Relaxed);
        target.regions.lock().unwrap().push(DropRegion {
            rect: Rect::new(40.0, 40.0, 50.0, 50.0),
            path: "hovered folder".into(),
            opens: Opens::Folder,
        });
        let source = std::env::current_exe()?.to_string_lossy().into_owned();
        let data = data_object(&[source])?;
        for x in [-1100, 760] {
            // SAFETY: the window stays hidden. This target only queues operations
            // for our test receiver. No clipboard or file operation is invoked.
            unsafe {
                SetWindowPos(hwnd, None, x, 100, 400, 350, SWP_NOACTIVATE | SWP_NOZORDER)?;
                let (left, top) = crate::native::origin(hwnd);
                let point = POINTL {
                    x: left + 60,
                    y: top + 60,
                };
                let mut effect = DROPEFFECT_COPY;
                target
                    ._target
                    .DragEnter(&data, Default::default(), point, &mut effect)?;
                target
                    ._target
                    .DragOver(Default::default(), point, &mut effect)?;
                target
                    ._target
                    .Drop(&data, Default::default(), point, &mut effect)?;
            }
            let Operation::Copy { destination, .. } = target.requests.try_recv()? else {
                panic!("expected a copy")
            };
            assert_eq!(destination, "hovered folder");
        }
        Ok(())
    }

    #[test]
    fn a_drop_moves_within_a_drive_and_copies_to_another() {
        let paths = |list: &[&str]| list.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let one = paths(&[r"C:\Work\a.txt"]);
        let drop = |to| wanted(false, false, &one, to);
        assert_eq!(drop(r"c:\Archive"), DROPEFFECT_MOVE);
        assert_eq!(drop(r"D:\Archive"), DROPEFFECT_COPY);
        assert_eq!(drop(r"C:\Work"), DROPEFFECT_NONE, "it is already there");
        assert_eq!(
            wanted(true, false, &one, r"C:\Work"),
            DROPEFFECT_COPY,
            "Ctrl duplicates"
        );
        assert_eq!(wanted(true, false, &one, r"C:\Archive"), DROPEFFECT_COPY);
        assert_eq!(wanted(false, true, &one, r"D:\Archive"), DROPEFFECT_MOVE);
        let folder = paths(&[r"C:\Work\a.txt", r"C:\Work\Plans"]);
        assert_eq!(
            wanted(true, false, &folder, r"C:\Work\Plans\Old"),
            DROPEFFECT_NONE
        );
        let share = paths(&[r"\\nas\media\film.mkv"]);
        assert_eq!(
            wanted(false, false, &share, r"\\NAS\media\Seen"),
            DROPEFFECT_MOVE
        );
        assert_eq!(
            wanted(false, false, &share, r"\\nas\backup"),
            DROPEFFECT_COPY
        );
    }

    #[test]
    fn dragging_scrolls_only_at_inner_list_edges() {
        let view = Rect::new(230.0, 210.0, 400.0, 300.0);
        let by = |x, y| edge_scroll(view, Point::new(x, y), 1.5);
        assert_eq!(by(300.0, 216.0), -36.0);
        assert_eq!(by(300.0, 500.0), 36.0);
        assert_eq!(by(300.0, 312.0), 0.0);
        assert_eq!(by(130.0, 500.0), 0.0);
        assert_eq!(by(300.0, 512.0), 0.0);
    }
}
