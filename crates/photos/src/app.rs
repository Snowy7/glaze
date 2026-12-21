//! The app's state, and everything it can do.
use crate::{
    editor::{self, Editor, Mode},
    library::{self, Library, Photo, Thumbs},
    viewer::{self, Opened, Viewer},
};
use anyhow::{Context, Result};
use glaze_app::{
    Handle, Model, Pool, Window, files,
    glaze_ui::{
        Image, dialog,
        el::{self, El, Handled, KeyCode, Tx},
        icons::Icon,
    },
    kit::{Menu, MenuItem, Toast, Toaster},
    picture::{self, Format},
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const F5: KeyCode = KeyCode(0x74);
const F11: KeyCode = KeyCode(0x7A);
const PLUS: [KeyCode; 2] = [KeyCode(0xBB), KeyCode(0x6B)];
const MINUS: [KeyCode; 2] = [KeyCode(0xBD), KeyCode(0x6D)];

/// What workers and dialogs send back.
pub enum Message {
    Scanned { scan: u64, photos: Vec<Photo> },
    Small { path: PathBuf, side: u32, image: Option<Image> },
    Opened { path: PathBuf, whole: bool, result: Result<Opened, String> },
    /// The other pictures in the opened one's folder, by name.
    Around(Vec<Photo>),
    /// Files or a folder to show: dropped, or picked in a dialog.
    Show(PathBuf),
    Edit(Option<PathBuf>, Box<Image>),
    Saved(PathBuf),
    Gone(PathBuf),
    /// Something worth a line, with a file to show when there is one.
    Say(Icon, String, Option<PathBuf>),
    /// The editor's work is over, and didn't lead to a file.
    Finished,
}

struct Note {
    id: u64,
    icon: Icon,
    text: String,
    file: Option<PathBuf>,
}

pub struct Photos {
    pub window: Window,
    handle: Handle<Message>,
    pub library: Library,
    /// The grid's small pictures, and the strip's smaller ones.
    pub thumbs: Thumbs,
    pub small: Thumbs,
    opener: Pool<viewer::Job>,
    pub viewer: Option<Viewer>,
    pub editor: Option<Editor>,
    /// A picture's menu, where it was asked for.
    pub menu: Option<(PathBuf, (f32, f32))>,
    notes: Vec<Note>,
    next_note: u64,
}

impl Photos {
    pub fn new(args: &[String], handle: Handle<Message>) -> Result<Self> {
        let mut app = Self {
            window: Window::default(),
            library: Library::new(),
            thumbs: Thumbs::new(&handle, 3),
            small: Thumbs::new(&handle, 1),
            opener: viewer::pool(&handle),
            viewer: None,
            editor: None,
            menu: None,
            notes: Vec::new(),
            next_note: 0,
            handle,
        };
        match args {
            [] => app.reload(),
            [flag] if flag == "--capture" => app.handle.spawn("glaze-read", |handle| {
                match picture::read(std::io::stdin().lock()) {
                    Ok(image) => handle.send(Message::Edit(None, Box::new(image))),
                    Err(why) => handle.send(problem(&why)),
                }
            }),
            [flag, file] if flag == "--edit" => app.edit_file(std::path::absolute(file)?),
            [path, ..] => app.show_path(&std::path::absolute(path)?),
        }
        Ok(app)
    }

    // ---- Where the person is --------------------------------------------------------------

    pub fn visit(&mut self, place: usize) {
        self.library.here = place;
        self.library.photos.clear();
        self.library.arrange(&self.window, &self.thumbs);
        self.reload();
    }
    pub fn reload(&mut self) {
        self.library.load(&self.handle);
    }
    fn show_path(&mut self, path: &Path) {
        if path.is_dir() {
            self.viewer = None;
            self.library.go(path.to_owned());
            return self.visit(self.library.here);
        }
        match Photo::read(path) {
            Ok(photo) => {
                self.viewer = Some(Viewer::new(vec![photo], 0, false));
                self.load_viewer();
                // Its neighbours can wait until it is on screen.
                let folder = path.parent().map(Path::to_owned).unwrap_or_default();
                self.handle.spawn("glaze-around", move |handle| {
                    let mut photos = library::scan(&folder, false);
                    photos.sort_by_cached_key(|p| natural(&p.name()));
                    handle.send(Message::Around(photos));
                });
            }
            Err(why) => self.note(Icon::Warning, format!("{}: {why}", path.display()), None),
        }
    }
    pub fn open_at(&mut self, index: usize) {
        self.viewer = Some(Viewer::new(self.library.photos.clone(), index, true));
        self.load_viewer();
    }
    pub fn show(&mut self, index: usize) {
        if let Some(viewer) = &mut self.viewer {
            viewer.go(index);
            self.load_viewer();
        }
    }
    pub fn step(&mut self, by: isize) {
        if let Some(to) = self.viewer.as_ref().and_then(|v| v.at.checked_add_signed(by)) {
            self.show(to);
        }
    }
    /// Loads what the viewer needs now, and names the window after it.
    pub fn load_viewer(&mut self) {
        if let Some(viewer) = &mut self.viewer {
            viewer.load(&self.window, &self.opener);
            let name = viewer.photo().map(Photo::name);
            self.window.set_title(name.map_or("Photos".into(), |name| format!("{name} - Photos")));
        }
    }
    /// One step out: of the editor, full screen, the viewer.
    pub fn leave(&mut self) {
        if let Some(editor) = &mut self.editor {
            if editor.is_changed() && !editor.saving {
                editor.leaving = true;
            } else {
                self.close_editor();
            }
        } else if self.window.is_fullscreen() {
            self.window.toggle_fullscreen();
        } else if let Some(viewer) = self.viewer.take() {
            self.window.set_title("Photos");
            if viewer.from_library {
                self.library.reveal(viewer.at);
            } else if self.library.photos.is_empty() {
                let folder = viewer.photo().and_then(|p| p.path.parent().map(Path::to_owned));
                if let Some(folder) = folder {
                    self.library.go(folder);
                }
                self.visit(self.library.here);
            }
        }
    }
    pub fn close_editor(&mut self) {
        self.editor = None;
        if self.viewer.is_none() && self.library.photos.is_empty() {
            self.reload();
        }
    }
    pub fn zoom(&mut self, factor: f32) {
        if let Some(viewer) = &mut self.viewer {
            viewer.zoom(factor, None, &self.window);
        }
        self.load_viewer();
    }
    pub fn actual(&mut self) {
        if let Some(viewer) = &mut self.viewer {
            viewer.actual(None, &self.window);
        }
        self.load_viewer();
    }
    pub fn toggle_info(&mut self) {
        if let Some(viewer) = &mut self.viewer {
            viewer.info = !viewer.info;
        }
        self.load_viewer();
    }

    // ---- Files ----------------------------------------------------------------------------

    pub fn pick_file(&mut self) {
        let (handle, start) = (self.handle.clone(), self.folder());
        self.window.modal(move |_| {
            if let Some(path) = dialog::pick_files("Open a picture", start.as_deref(), false).into_iter().next() {
                handle.send(Message::Show(path));
            }
        });
    }
    pub fn pick_folder(&mut self) {
        let (handle, start) = (self.handle.clone(), self.folder());
        self.window.modal(move |_| {
            if let Some(path) = dialog::pick_folder("Open a folder of pictures", start.as_deref()) {
                handle.send(Message::Show(path));
            }
        });
    }
    fn folder(&self) -> Option<PathBuf> {
        self.library.place().map(|p| p.folder.clone())
    }
    pub fn delete_current(&mut self) {
        if let Some(path) = self.viewer.as_ref().and_then(Viewer::photo).map(|p| p.path.clone()) {
            self.delete(path);
        }
    }
    fn delete(&mut self, path: PathBuf) {
        let handle = self.handle.clone();
        self.window.modal(move |owner| match files::recycle(owner, std::slice::from_ref(&path)) {
            Ok(true) => handle.send(Message::Gone(path)),
            Ok(false) => {}
            Err(why) => handle.send(problem(&why)),
        });
    }
    pub fn reveal(&mut self, path: PathBuf) {
        let handle = self.handle.clone();
        self.window.modal(move |_| {
            if let Err(why) = files::reveal(&path) {
                handle.send(problem(&why));
            }
        });
    }

    // ---- Editing --------------------------------------------------------------------------

    pub fn edit(&mut self) {
        let photo = self.viewer.as_ref().filter(|v| v.current().is_some()).and_then(Viewer::photo);
        if let Some(path) = photo.map(|p| p.path.clone()) {
            self.edit_file(path);
        }
    }
    fn edit_file(&mut self, path: PathBuf) {
        self.handle.spawn("glaze-edit", move |handle| match picture::open(&path) {
            Ok(picture) => handle.send(Message::Edit(Some(path), Box::new(picture.image))),
            Err(why) => handle.send(problem(&why)),
        });
    }
    /// Copies the edited picture, or the file on show.
    pub fn copy(&mut self) {
        let copied = |image: Result<Image>, handle: &Handle<Message>| {
            let copied = image.and_then(|image| picture::copy(Default::default(), &image));
            handle.send(match copied {
                Ok(()) => Message::Say(Icon::Copy, "Copied".into(), None),
                Err(why) => problem(&why),
            });
            handle.send(Message::Finished);
        };
        if let Some(editor) = &mut self.editor {
            editor.finish(&self.handle, copied);
        } else if let Some(path) = self.viewer.as_ref().and_then(Viewer::photo).map(|p| p.path.clone()) {
            self.copy_file(path);
        }
    }
    fn copy_file(&mut self, path: PathBuf) {
        self.handle.spawn("glaze-copy", move |handle| {
            let copied = picture::open(&path).and_then(|p| picture::copy(Default::default(), &p.image));
            handle.send(match copied {
                Ok(()) => Message::Say(Icon::Copy, "Copied".into(), None),
                Err(why) => problem(&why),
            });
        });
    }
    /// Saves the edited picture beside the original, which stays as it is.
    pub fn save_copy(&mut self) {
        let Some(editor) = self.editor.as_mut().filter(|e| !e.saving) else { return };
        let from = editor.path.clone();
        editor.finish(&self.handle, move |image, handle| {
            let saved = image.and_then(|image| {
                let path = copy_name(from.as_deref())?;
                picture::save(&image, &path)?;
                Ok(path)
            });
            handle.send(match saved {
                Ok(path) => Message::Saved(path),
                Err(why) => problem(&why),
            });
            handle.send(Message::Finished);
        });
    }

    fn note(&mut self, icon: Icon, text: String, file: Option<PathBuf>) {
        self.next_note += 1;
        self.notes.push(Note { id: self.next_note, icon, text, file });
        if self.notes.len() > 3 {
            self.notes.remove(0);
        }
    }
    fn dismiss(&mut self, id: u64) {
        self.notes.retain(|n| n.id != id);
    }
    fn notes(&self) -> Toaster<Self> {
        self.notes.iter().fold(Toaster::new(), |stack, note| {
            let id = note.id;
            let mut toast = Toast::new(format!("note/{id}"), note.text.clone()).icon(note.icon);
            if let Some(file) = note.file.clone() {
                toast = toast.action("Show in folder", move |m: &mut Self| {
                    m.reveal(file.clone());
                    m.dismiss(id);
                });
            }
            stack.child(toast.timeout(Duration::from_secs(5), move |m: &mut Self| m.dismiss(id)))
        })
    }
    fn picture_menu(&self, path: &Path) -> Menu<Self> {
        let item = |label, icon, shortcut: &'static str, run: fn(&mut Self, PathBuf)| {
            let path = path.to_owned();
            let mut item = MenuItem::new(label).icon(icon).on_press(move |m: &mut Self| {
                m.menu = None;
                run(m, path.clone());
            });
            if !shortcut.is_empty() {
                item = item.shortcut(shortcut);
            }
            item
        };
        Menu::new()
            .item(item("Edit", Icon::Edit, "E", |m, path| m.edit_file(path)))
            .item(item("Copy", Icon::Copy, "Ctrl+C", |m, path| m.copy_file(path)))
            .item(item("Show in folder", Icon::Folder, "", |m, path| m.reveal(path)))
            .separator()
            .item(item("Move to Recycle Bin", Icon::Delete, "Del", |m, path| m.delete(path)))
            .on_dismiss(|m| m.menu = None)
    }
}

fn problem(why: &anyhow::Error) -> Message {
    log::warn!("{why:#}");
    Message::Say(Icon::Warning, format!("{why:#}"), None)
}

/// Where a copy goes: beside the original, or among the screenshots.
fn copy_name(from: Option<&Path>) -> Result<PathBuf> {
    let Some(from) = from else {
        let folder = files::known(&windows::Win32::UI::Shell::FOLDERID_Screenshots)
            .or_else(|| files::known(&windows::Win32::UI::Shell::FOLDERID_Pictures))
            .context("Windows has no Pictures folder")?;
        return files::free_name(&folder, "Screenshot", "png");
    };
    let stem = from.file_stem().unwrap_or_default().to_string_lossy();
    // Only PNG and JPEG are written; the rest become PNG so nothing is lost.
    let ending = if Format::of(from) == Format::Jpeg { "jpg" } else { "png" };
    files::free_name(from.parent().context("the picture has no folder")?, &format!("{stem} edited"), ending)
}

/// A name's order as people count: "img 9" before "img 10".
fn natural(name: &str) -> Vec<(u64, String)> {
    let mut parts = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let words = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
        let digits = rest[words..].find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len() - words);
        let number = rest[words..words + digits].parse().unwrap_or(0);
        parts.push((number, rest[..words].to_lowercase()));
        rest = &rest[words + digits..];
    }
    // Compare the words before the number that follows them.
    parts.into_iter().flat_map(|(number, words)| [(0, words), (number, String::new())]).collect()
}

impl Model for Photos {
    type Message = Message;

    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn view(&self) -> El<Self> {
        let page = if let Some(editor) = &self.editor {
            editor::view(self, editor)
        } else if let Some(viewer) = &self.viewer {
            viewer::view(self, viewer)
        } else {
            library::view(self)
        };
        page.on_key(keys)
            .on_drop_files(|m, paths| {
                if let Some(path) = paths.first() {
                    m.editor = None;
                    m.show_path(path);
                }
            })
            .dropping(|page| page.border(2.0, el::token::ACCENT))
            .overlay(self.menu.as_ref().map(|(path, (x, y))| self.picture_menu(path).overlay().at(*x, *y)))
            .overlay(self.notes().build())
    }
    fn resized(&mut self) {
        self.library.arrange(&self.window, &self.thumbs);
        self.small.size((44.0 * self.window.scale()).ceil() as u32);
        self.load_viewer();
    }
    fn may_close(&mut self) -> bool {
        match &mut self.editor {
            Some(editor) if editor.is_changed() && !editor.leaving => {
                editor.leaving = true;
                false
            }
            _ => true,
        }
    }
    fn message(&mut self, message: Message) {
        match message {
            Message::Scanned { scan, photos } if scan == self.library.scan => {
                self.library.loading = false;
                self.library.photos = photos;
                self.library.arrange(&self.window, &self.thumbs);
            }
            Message::Scanned { .. } => {}
            Message::Small { path, side, image } => {
                // Each keeps only its own size.
                self.small.put(path.clone(), side, image.clone());
                self.thumbs.put(path, side, image);
            }
            Message::Opened { path, whole, result } => {
                if let Some(viewer) = &mut self.viewer {
                    viewer.take(path, whole, result);
                }
                self.load_viewer();
            }
            Message::Around(photos) => {
                if let Some(viewer) = self.viewer.as_mut().filter(|v| !v.from_library)
                    && let Some(at) = photos.iter().position(|p| Some(p) == viewer.photo())
                {
                    (viewer.photos, viewer.at) = (photos, at);
                    self.load_viewer();
                }
            }
            Message::Show(path) => self.show_path(&path),
            Message::Edit(path, image) => {
                // A screenshot is opened to be marked up, a photo to be cropped.
                let mode = if path.is_none() { Mode::Draw } else { Mode::Crop };
                self.menu = None;
                self.editor = Some(Editor::new(path, *image, mode));
            }
            Message::Saved(path) => {
                self.note(Icon::Check, "Saved a copy".into(), Some(path.clone()));
                if let (Some(viewer), Ok(photo)) = (&mut self.viewer, Photo::read(&path)) {
                    viewer.photos.insert(viewer.at, photo);
                    self.load_viewer();
                }
                self.editor = None;
                self.reload();
            }
            Message::Gone(path) => {
                self.thumbs.forget(&path);
                self.small.forget(&path);
                self.library.photos.retain(|p| p.path != path);
                self.library.arrange(&self.window, &self.thumbs);
                if self.viewer.as_mut().is_some_and(|v| !v.remove(&path)) {
                    self.leave();
                }
                self.load_viewer();
                self.note(Icon::Delete, "Moved to the Recycle Bin".into(), None);
            }
            Message::Say(icon, text, file) => self.note(icon, text, file),
            Message::Finished => {
                if let Some(editor) = &mut self.editor {
                    editor.saving = false;
                }
            }
        }
    }
}

/// The keys that work wherever the focus is.
fn keys(m: &mut Photos, key: KeyCode, tx: &mut Tx) -> Handled {
    if m.editor.is_some() {
        return editor::keys(m, key, tx);
    }
    let ctrl = tx.modifiers().ctrl;
    let letter = |c| key == KeyCode::of(c);
    if ctrl && letter('O') {
        m.pick_file();
    } else if key == F5 {
        m.reload();
    } else if m.viewer.is_none() {
        // Arrows start on the first picture when nothing has the focus yet.
        return if matches!(key, KeyCode::DOWN | KeyCode::RIGHT) { library::first(m, tx) } else { Handled::No };
    } else {
        match key {
            KeyCode::ESCAPE => m.leave(),
            KeyCode::LEFT => m.step(-1),
            KeyCode::RIGHT => m.step(1),
            KeyCode::HOME => m.show(0),
            KeyCode::END => m.show(m.viewer.as_ref().map_or(0, |v| v.photos.len().saturating_sub(1))),
            KeyCode::DELETE => m.delete_current(),
            F11 => m.window.toggle_fullscreen(),
            _ if PLUS.contains(&key) => m.zoom(1.4),
            _ if MINUS.contains(&key) => m.zoom(1.0 / 1.4),
            _ if ctrl && letter('C') => m.copy(),
            _ if ctrl => return Handled::No,
            _ if letter('0') => {
                if let Some(viewer) = &mut m.viewer {
                    viewer.fit();
                }
            }
            _ if letter('1') => m.actual(),
            _ if letter('F') => m.window.toggle_fullscreen(),
            _ if letter('I') => m.toggle_info(),
            _ if letter('E') => m.edit(),
            _ => return Handled::No,
        }
    }
    Handled::Yes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_count_the_way_people_do() {
        let mut names = ["IMG 10.jpg", "img 9.jpg", "a.png", "IMG 9 b.jpg", "10.jpg", "9.jpg"];
        names.sort_by_cached_key(|n| natural(n));
        assert_eq!(names, ["9.jpg", "10.jpg", "a.png", "IMG 9 b.jpg", "img 9.jpg", "IMG 10.jpg"]);
    }

    #[test]
    fn a_copy_stands_beside_the_original_in_a_format_that_keeps_it() -> Result<()> {
        let name = |from: &str| copy_name(Some(Path::new(from)));
        assert_eq!(name(r"C:\nowhere\a.JPEG")?, Path::new(r"C:\nowhere\a edited.jpg"));
        assert_eq!(name(r"C:\nowhere\b.heic")?, Path::new(r"C:\nowhere\b edited.png"));
        Ok(())
    }
}
