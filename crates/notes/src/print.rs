//! Putting documents on paper, or in a PDF file. Text is printed by its editor. Everything else
//! is handed to the printer as drawings, so words stay words: sharp, small, and in a PDF there
//! to be searched and copied.
use crate::{
    open::Paper,
    page::{self, Page, Picture, Reader, Wanted},
    pdf,
};
use anyhow::{Context, Result, ensure};
use glaze_app::glaze_ui::{
    Image, Rect, Rgba,
    el::{self, El, Runtime, col, text, token},
    theme::{SYSTEM_BLUE, Scheme, Style, Theme},
};
use std::{ops::RangeInclusive, path::Path, sync::Arc, time::Duration};
use windows_numerics::Matrix3x2;
use windows::{
    Win32::{
        Foundation::{GlobalFree, HGLOBAL, HMODULE, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice},
            Dxgi::IDXGIDevice,
            Gdi::*,
            Imaging::{CLSID_WICImagingFactory, IWICImagingFactory},
            Printing::PrintTicket::*,
        },
        Storage::Xps::{Printing::*, *},
        System::{
            Com::{StructuredStorage::CreateStreamOnHGlobal, *},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            WinRT::Pdf::{PDF_RENDER_PARAMS, PdfCreateRenderer},
        },
        UI::{Controls::Dialogs::*, Shell::SHCreateStreamOnFileEx},
    },
    core::{HSTRING, Interface, PCWSTR, w},
};

/// Design pixels in an inch of paper: a page's 16 px become eleven points.
const PER_INCH: f32 = 104.0;
const MARGIN: f32 = 0.8;
/// Direct2D's units in an inch.
const UNITS: f32 = 96.0;
/// The printer for files that Windows brings.
const TO_FILE: PCWSTR = w!("Microsoft Print to PDF");

/// Something to print other than text.
pub enum Work {
    Page(Paper),
    Pdf(Arc<pdf::Loaded>),
}
impl Work {
    pub fn print(self, printer: &Printer, name: &str) -> Result<()> {
        let (wide, high) = printer.size();
        let job = Job::new(printer, name)?;
        match self {
            Self::Pdf(document) => {
                // SAFETY: the renderer and the pages are used on this thread alone.
                let renderer = unsafe { PdfCreateRenderer(&job.device)? };
                for page in printer.pages.clone() {
                    let page = document.page(page)?;
                    let size = page.Size()?;
                    // Pages that lie the other way are turned, and those of another size fitted.
                    let turned = (size.Width > size.Height) != (wide > high);
                    let (w, h) = if turned { (size.Height, size.Width) } else { (size.Width, size.Height) };
                    let fit = (wide * UNITS / w).min(high * UNITS / h);
                    let fit = if (fit - 1.0).abs() < 0.02 { 1.0 } else { fit };
                    let (left, top) = ((wide * UNITS - w * fit) / 2.0, (high * UNITS - h * fit) / 2.0);
                    let place = if turned {
                        Matrix3x2 { M11: 0.0, M12: fit, M21: -fit, M22: 0.0, M31: left + w * fit, M32: top }
                    } else {
                        Matrix3x2 { M11: fit, M12: 0.0, M21: 0.0, M22: fit, M31: left, M32: top }
                    };
                    let params = PDF_RENDER_PARAMS {
                        BackgroundColor: D2D_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                        IgnoreHighContrast: true,
                        ..Default::default()
                    };
                    // SAFETY: draws between the page's begin and end.
                    job.page(|dc| unsafe {
                        dc.SetTransform(&place);
                        Ok(renderer.RenderPageToDeviceContext(&page, dc, Some(&params))?)
                    })?;
                }
            }
            Self::Page(paper) => {
                let size = ((wide - 2.0 * MARGIN) * PER_INCH, (high - 2.0 * MARGIN) * PER_INCH);
                let scale = UNITS / PER_INCH;
                let mut sheets = Sheets::new(paper, size)?;
                while let Some((sheet, number)) = sheets.next()? {
                    job.page(|dc| {
                        let foot = ((wide * UNITS - number.width() * scale) / 2.0, (high - 0.6) * UNITS);
                        let corner = (MARGIN * UNITS, MARGIN * UNITS);
                        for (region, (x, y)) in [(sheet, corner), (number, foot)] {
                            // SAFETY: between the page's begin and end.
                            unsafe { dc.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y }) };
                            sheets.rt.draw_region(&dc.cast()?, region, scale)?;
                        }
                        Ok(())
                    })?;
                    sheets.turn();
                }
            }
        }
        job.end()
    }
}

/// A document on its way to a printer.
struct Job {
    device: IDXGIDevice,
    dc: ID2D1DeviceContext,
    control: ID2D1PrintControl,
    size: D2D_SIZE_F,
}
impl Job {
    fn new(printer: &Printer, name: &str) -> Result<Self> {
        pdf::start();
        // SAFETY: documented calls; every pointer outlives its call and the objects are counted.
        unsafe {
            // Works out where things go; nothing here is worth starting the graphics card for.
            let mut device = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device: IDXGIDevice = device.context("no drawing device")?.cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&device)?;
            let dc = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let file = printer.file.as_ref().map(|path| {
                SHCreateStreamOnFileEx(path, (STGM_CREATE | STGM_WRITE).0, 0, true, None).context("The file could not be written there.")
            });
            let packages: IPrintDocumentPackageTargetFactory =
                CoCreateInstance(&PrintDocumentPackageTargetFactory, None, CLSCTX_INPROC_SERVER)?;
            let target = packages.CreateDocumentPackageTargetForPrintJob(
                &printer.name,
                &HSTRING::from(name),
                file.transpose()?.as_ref(),
                printer.ticket()?.as_ref(),
            )?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let control = d2d.CreatePrintControl(&wic, &target, None)?;
            let (wide, high) = printer.size();
            Ok(Self { device, dc, control, size: D2D_SIZE_F { width: wide * UNITS, height: high * UNITS } })
        }
    }
    fn page(&self, draw: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<()> {
        // SAFETY: the list is this page's own, drawn on between begin and end, then closed.
        unsafe {
            let list = self.dc.CreateCommandList()?;
            self.dc.SetTarget(&list);
            self.dc.BeginDraw();
            let drawn = draw(&self.dc);
            let ended = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            drawn?;
            ended?;
            list.Close()?;
            self.control.AddPage(&list, self.size, None, None, None).context(FAILED)
        }
    }
    fn end(self) -> Result<()> {
        // SAFETY: the last call on this document.
        unsafe { self.control.Close() }.context(FAILED)
    }
}

/// A printer the person chose, and which pages.
pub struct Printer {
    /// For its measures, and for text.
    pub dc: HDC,
    name: HSTRING,
    /// How it was set up in Windows' window: a `DEVMODE`.
    setup: Vec<u8>,
    pages: RangeInclusive<usize>,
    /// The file it prints to, instead of paper.
    file: Option<HSTRING>,
}
// SAFETY: a device context may be used from any thread, one at a time; there is one owner.
unsafe impl Send for Printer {}
impl Drop for Printer {
    fn drop(&mut self) {
        // SAFETY: made for this printer alone.
        let _ = unsafe { DeleteDC(self.dc) };
    }
}
impl Printer {
    /// Windows' print window. `None` when it was closed. With `pages`, some can be chosen.
    pub fn ask(owner: HWND, pages: Option<usize>) -> Option<Self> {
        let last = pages.unwrap_or(1).min(usize::from(u16::MAX)) as u16;
        let choice = if pages.is_none() { PD_NOPAGENUMS } else { PRINTDLGEX_FLAGS(0) };
        let mut pd = PRINTDLGW {
            lStructSize: size_of::<PRINTDLGW>() as u32,
            hwndOwner: owner,
            Flags: PD_RETURNDC | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE | choice,
            nMinPage: 1,
            nMaxPage: last,
            nFromPage: 1,
            nToPage: last,
            nCopies: 1,
            ..Default::default()
        };
        // SAFETY: modal on the owning UI thread.
        let ok = unsafe { PrintDlgW(&mut pd) }.as_bool();
        let (setup, names) = (taken(pd.hDevMode), taken(pd.hDevNames));
        let some = pd.Flags.0 & PD_PAGENUMS.0 != 0;
        let (from, to) = if some { (pd.nFromPage.max(1), pd.nToPage.min(last)) } else { (1, last) };
        ok.then(|| Self {
            dc: pd.hDC,
            name: device(&names),
            setup,
            pages: usize::from(from) - 1..=usize::from(to.max(from)) - 1,
            file: None,
        })
    }
    /// Prints to a PDF file, with the printer Windows has for that.
    pub fn file(path: &Path) -> Result<Self> {
        // SAFETY: static names; the context is this printer's own.
        let dc = unsafe { CreateDCW(w!("WINSPOOL"), TO_FILE, None, None) };
        ensure!(!dc.is_invalid(), "“Microsoft Print to PDF” is turned off in Windows’ optional features.");
        // SAFETY: a static name.
        let name = unsafe { TO_FILE.to_hstring() };
        Ok(Self { dc, name, setup: Vec::new(), pages: 0..=0, file: Some(path.into()) })
    }
    pub fn cap(&self, index: GET_DEVICE_CAPS_INDEX) -> i32 {
        // SAFETY: reads a number of a live context.
        unsafe { GetDeviceCaps(Some(self.dc), index) }
    }
    /// The size of the paper, in inches.
    fn size(&self) -> (f32, f32) {
        let inches = |length, dots| self.cap(length) as f32 / self.cap(dots).max(1) as f32;
        (inches(PHYSICALWIDTH, LOGPIXELSX), inches(PHYSICALHEIGHT, LOGPIXELSY))
    }
    /// How it was set up, in the words that newer printing understands.
    fn ticket(&self) -> Result<Option<IStream>> {
        if self.setup.is_empty() {
            return Ok(None);
        }
        // SAFETY: the setup is a whole DEVMODE, as Windows' window made it.
        unsafe {
            let ticket = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
            let provider = PTOpenProvider(&self.name, 1)?;
            let setup = self.setup.as_ptr().cast();
            let made = PTConvertDevModeToPrintTicket(provider, self.setup.len() as u32, setup, kPTJobScope, &ticket);
            let _ = PTCloseProvider(provider);
            made?;
            ticket.Seek(0, STREAM_SEEK_SET, None)?;
            Ok(Some(ticket))
        }
    }
    /// Prints text, page by page, or nothing when `draw` fails.
    pub fn job(&self, name: &str, draw: impl FnOnce() -> Result<()>) -> Result<()> {
        let name = HSTRING::from(name);
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(name.as_ptr()),
            lpszOutput: self.file.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr())),
            ..Default::default()
        };
        // SAFETY: the names outlive the call, and every document begun is ended.
        unsafe {
            // A number under 1 is also how the window for a file's name says it was closed.
            if StartDocW(self.dc, &info) <= 0 {
                ensure!(self.file.is_none(), "The file could not be written there.");
                return Ok(());
            }
            if let Err(error) = draw() {
                AbortDoc(self.dc);
                return Err(error);
            }
            ensure!(EndDoc(self.dc) > 0, FAILED);
        }
        Ok(())
    }
    pub fn page(&self, draw: impl FnOnce() -> Result<()>) -> Result<()> {
        // SAFETY: inside `job`'s document.
        unsafe {
            ensure!(StartPage(self.dc) > 0, FAILED);
            draw()?;
            ensure!(EndPage(self.dc) > 0, FAILED);
        }
        Ok(())
    }
}
const FAILED: &str = "Could not print. Check the printer and try again.";

/// The bytes of a block of memory that Windows' window left to us.
fn taken(memory: HGLOBAL) -> Vec<u8> {
    if memory.is_invalid() {
        return Vec::new();
    }
    // SAFETY: a movable block that is ours, read inside its size and then freed once.
    unsafe {
        let at = GlobalLock(memory);
        let bytes = if at.is_null() { Vec::new() } else { std::slice::from_raw_parts(at.cast(), GlobalSize(memory)).to_vec() };
        let _ = GlobalUnlock(memory);
        let _ = GlobalFree(Some(memory));
        bytes
    }
}
/// The printer's name in a `DEVNAMES`: its second number says where, in characters.
fn device(names: &[u8]) -> HSTRING {
    let units: Vec<u16> = names.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let from = units.get(1).map_or(0, |at| usize::from(*at)).min(units.len());
    HSTRING::from_wide(units[from..].split(|u| *u == 0).next().unwrap_or_default())
}

/// A page cut into sheets of paper.
struct Sheets {
    rt: Runtime<Sheet>,
    size: (f32, f32),
    /// How much of the first line was on the sheet before.
    skip: f32,
    /// The first line of the sheet after this one, and how much of it is on this one.
    after: (usize, f32),
}
struct Sheet {
    page: Page,
    /// The first line on it.
    from: usize,
    number: usize,
    size: (f32, f32),
}
const WHITE: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);
/// Lines laid out at a time: more than fit on any sheet.
const LINES: usize = 80;

impl Reader for Sheet {
    const LIVE: bool = false;
    fn fetch(&self, wanted: Wanted) -> Picture {
        page::fetch(&wanted).map_or(Picture::Missing, |image| Picture::Here(image, 0))
    }
    fn tallest(&self) -> f32 {
        self.size.1 * 0.8
    }
}
impl Sheet {
    fn view(&self) -> El<Self> {
        let (wide, high) = self.size;
        let last = self.page.count().min(self.from + LINES);
        let show = |i| page::line(self, 0, &self.page, i, wide, 1.0);
        let line = |i| col().key(page::key(i)).w_full().child(show(i));
        // A table that goes on has its names again.
        let names = self.page.names(self.from).map(show);
        let number = text(self.number.to_string()).text_size(12.0).color(token::SECONDARY);
        el::el()
            .child(col().absolute(0.0, 0.0).w(wide).fill(WHITE).children(names).children((self.from..last).map(line)))
            .child(col().key("number").absolute(0.0, -high).pad(2.0).fill(WHITE).child(number))
    }
}

impl Sheets {
    fn new(paper: Paper, size: (f32, f32)) -> Result<Self> {
        let sheet = Sheet { page: Page::new(paper), from: 0, number: 0, size };
        sheet.page.lay_out(size.0);
        // Laid out on finer lines than a display's, as printers have them.
        let scale = 3.0;
        let pixels = ((size.0 * scale) as u32, (size.1 * scale) as u32);
        let rt = Runtime::new(sheet, Sheet::view, Theme::new(Style::default(), Scheme::Light, SYSTEM_BLUE), pixels, scale)?;
        Ok(Self { rt, size, skip: 0.0, after: (0, 0.0) })
    }
    /// The part of the view that is on this sheet, and its number's.
    fn next(&mut self) -> Result<Option<(Rect, Rect)>> {
        let from = self.rt.state().from;
        let count = self.rt.state().page.count();
        if from >= count {
            return Ok(None);
        }
        self.rt.update_instant(|s| {
            s.number += 1;
            s.page.forget_pictures();
        });
        self.rt.frame(Duration::ZERO);
        let (wide, high) = self.size;
        let end = self.skip + high;
        let bottom = |i| self.find(&page::key(i)).bottom;
        // The space under the last line may hang over the edge.
        let last = count.min(from + LINES);
        let mut next = (from..last).find(|i| bottom(*i) > end + 14.0).unwrap_or(last);
        let top = |next| if next == from { self.find(&page::key(from)).top } else { bottom(next - 1) };
        // Long lines go on where the sheet ends, unless so little fits that they can as well move.
        let long = |i| bottom(i) - top(i) > high * 0.2 && end - top(i) > high * 0.12;
        let cut = next < last && (next == from || long(next));
        // What leads something stays with it.
        while !cut && next > from + 1 && next < last && self.rt.state().page.leads(next - 1) {
            next -= 1;
        }
        let top = top(next);
        let end = if cut {
            let picture = self.rt.snap_region_at(Rect::new(0.0, self.skip, wide, high), 1.0)?;
            let from = ((top - self.skip).max(0.0) as u32).max(picture.height / 3);
            // Without a gap to cut at, such as in a picture, the whole sheet is used.
            self.skip + gap(&picture, from).map_or(high, |at| at as f32)
        } else {
            top
        };
        self.after = (next, if cut { end - top } else { 0.0 });
        let number = self.find("number");
        Ok(Some((Rect::new(0.0, self.skip, wide, end - self.skip), number)))
    }
    /// Where something is, in design pixels.
    fn find(&self, key: &str) -> Rect {
        let (r, scale) = (self.rt.find(key).unwrap_or_default(), self.rt.scale());
        Rect::new(r.left / scale, r.top / scale, r.width() / scale, r.height() / scale)
    }
    /// Goes on to the next sheet.
    fn turn(&mut self) {
        let (from, skip) = self.after;
        self.skip = skip;
        self.rt.update_instant(|s| s.from = from);
    }
}

/// The lowest place between two lines of text, below `from`: some rows of pixels that are all alike.
fn gap(image: &Image, from: u32) -> Option<u32> {
    let row = image.width as usize * 4;
    let same = |y: u32| {
        let y = y as usize;
        image.pixels[y * row..(y + 1) * row] == image.pixels[(y - 1) * row..y * row]
    };
    let enough = image.height / 160;
    let mut alike = 0;
    for y in (from.max(1)..image.height).rev() {
        alike = if same(y) { alike + 1 } else { 0 };
        if alike >= enough {
            return Some(y + enough / 2);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{markdown, pdf};
    /// Not run everywhere: some PCs, such as build servers, have no printer for files.
    #[test]
    #[ignore = "needs Microsoft Print to PDF"]
    fn a_page_becomes_a_pdf_with_its_words() -> Result<()> {
        let kept = std::env::var_os("GLAZE_PRINT_TO");
        let path = kept.as_ref().map_or_else(std::env::temp_dir, Into::into).join("glaze-notes-test.pdf");
        let source = std::env::var("GLAZE_PRINT").map_or(Ok("# Words on paper\n\nAnd *more* of them.\n".into()), std::fs::read_to_string)?;
        let paper = Paper { blocks: markdown::read(&source, false), ..Paper::default() };
        Work::Page(paper).print(&Printer::file(&path)?, "Test")?;
        let printed = std::fs::read(&path)?;
        assert!(printed.ends_with(b"%%EOF\n") || printed.ends_with(b"%%EOF\r\n") || printed.ends_with(b"%%EOF"));
        assert!(printed.windows(9).any(|w| w == b"/FontFile" || w == b"/ToUnicod"), "the words became a picture");
        // And it can be printed again, as a PDF.
        let again = path.with_extension("again.pdf");
        let document = Arc::new(pdf::load(&path, None)?.context("no password was set")?);
        let mut printer = Printer::file(&again)?;
        printer.pages = 0..=document.pages() - 1;
        Work::Pdf(document.clone()).print(&printer, "Test")?;
        assert_eq!(pdf::load(&again, None)?.context("no password was set")?.pages(), document.pages());
        println!("{} pages, {} and {} bytes", document.pages(), printed.len(), std::fs::metadata(&again)?.len());
        if kept.is_none() {
            std::fs::remove_file(path)?;
            std::fs::remove_file(again)?;
        }
        Ok(())
    }
    #[test]
    fn a_long_page_goes_on_from_sheet_to_sheet() -> Result<()> {
        let mut source = String::from("# A long page\n\n");
        for i in 0..14 {
            source.push_str(&format!("## Part {i}\n\n{}\n\n", "Words that go on for a while. ".repeat(30)));
        }
        source.push_str(&format!("```rs\n{}```\n", "let a = 1; // a line of code\n".repeat(120)));
        let paper = Paper { blocks: markdown::read(&source, false), ..Paper::default() };
        let mut sheets = Sheets::new(paper, (640.0, 900.0))?;
        let mut all = Vec::new();
        while let Some((sheet, _)) = sheets.next()? {
            assert!(all.len() < 20, "it never ends");
            assert!(sheet.height() <= 900.0);
            all.push((sheet.height(), sheets.rt.snap_region_at(sheet, 1.0)?));
            sheets.turn();
        }
        if let Some(folder) = std::env::var_os("GLAZE_PRINT_TO") {
            for (i, (_, sheet)) in all.iter().enumerate() {
                std::fs::write(std::path::Path::new(&folder).join(format!("sheet-{i}.png")), el::png(sheet))?;
            }
        }
        // About 14 × 210 px of words and 120 × 20 px of code.
        assert!((6..=9).contains(&all.len()), "{} sheets", all.len());
        let used: Vec<_> = all.iter().map(|s| s.0).collect();
        assert!(used[..used.len() - 1].iter().all(|high| *high > 600.0), "{used:?}");
        Ok(())
    }
}
