//! Second side-by-side folder pane (F6). The active pane always lives in `App`'s primary
//! fields so every existing browser action works identically on both sides; `Split` holds
//! the inactive pane and swaps state on Tab or click. Both sides render through the same
//! `view::draw_pane` helper.
use crate::{
    app::{App, Field},
    model::{Entry as FileEntry, History, Selection, Size, Sort, View},
    shell::{self, Location, Operation},
};
use anyhow::Result;
use glaze_ui::{
    icons::{Icon, IconPath},
    *,
};
use std::{collections::HashMap, path::Path, sync::Arc};

pub const SPLIT_ICON: Icon = Icon::Path(&IconPath {
    name: "files-split",
    d: "M3 5Q3 4 4 4H20Q21 4 21 5V19Q21 20 20 20H4Q3 20 3 19ZM12 4V20",
});

pub const SPLIT_BUTTON: u32 = 31;
pub const COMPARE: u32 = 32;
pub const SELECT_DIFFERENT: u32 = 33;
pub const COPY_ACROSS: u32 = 37;
pub const OTHER_HEADER: u32 = 150;
pub const OTHER_ITEM: u32 = 2_000_000;

pub struct PaneState {
    pub path: String,
    pub location: Option<Location>,
    pub entries: Arc<Vec<FileEntry>>,
    pub shown: Arc<Vec<FileEntry>>,
    pub history: History,
    pub selection: Selection,
    pub sort: Sort,
    pub view: View,
    pub scroll: Scroll,
    pub query_text: String,
    pub indexed: bool,
    pub sizes: HashMap<String, Size>,
    pub loading: bool,
    pub refreshing: bool,
    pub error: Option<String>,
    pub epoch: u64,
    pub rect: Rect,
    pub viewport: Rect,
    pub rows: Vec<(usize, Rect)>,
    pub list: crate::rows::Rows,
}

impl PaneState {
    /// Another folder is on its way to this side.
    pub fn open(&mut self, path: String) {
        self.history.visit(path.clone());
        self.path = path;
        self.location = None;
        self.entries = Arc::default();
        self.shown = Arc::default();
        self.selection = Selection::default();
        self.scroll.reset();
        self.query_text.clear();
        self.indexed = false;
        self.sizes.clear();
        self.error = None;
        self.loading = true;
    }

    pub fn drive_tiles(&self) -> bool {
        self.query_text.is_empty()
            && !self.indexed
            && self
                .location
                .as_ref()
                .map_or_else(|| shell::is_this_pc(&self.path), Location::is_this_pc)
    }

    pub fn title(&self) -> &str {
        self.location
            .as_ref()
            .map(|l| l.name.as_str())
            .or_else(|| {
                Path::new(&self.path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(&self.path)
    }
}

pub struct Split {
    /// 0 = left pane is active, 1 = right pane is active.
    pub active_side: usize,
    pub other: PaneState,
    pub other_epoch: u64,
    /// What the other side lacks or has older is marked on both.
    pub compare: bool,
    pub compared: Option<crate::compare::Compared>,
}

impl App {
    pub fn toggle_split(&mut self) -> Result<()> {
        if self.storage.active() {
            return Ok(());
        }
        if self.split.is_some() {
            self.split = None;
            return Ok(());
        }
        let path = self
            .location
            .as_ref()
            .map(|l| l.path.clone())
            .unwrap_or_else(|| self.tabs[self.active_tab].path.clone());
        let other = PaneState {
            path,
            location: self.location.clone(),
            entries: self.entries.clone(),
            shown: self.shown.clone(),
            history: self.history.clone(),
            selection: Selection::default(),
            sort: self.sort,
            view: self.preferences.view,
            scroll: Scroll::new(&self.theme.motion),
            query_text: self.query_text.clone(),
            indexed: self.indexed,
            sizes: self.sizes.clone(),
            loading: false,
            refreshing: false,
            error: self.error.clone(),
            epoch: 0,
            rect: Rect::default(),
            viewport: Rect::default(),
            rows: Vec::new(),
            list: Default::default(),
        };
        self.split = Some(Split {
            active_side: 0,
            other,
            other_epoch: 0,
            compare: false,
            compared: None,
        });
        Ok(())
    }

    pub fn swap_active_pane(&mut self) -> Result<()> {
        let Some(mut split) = self.split.take() else {
            return Ok(());
        };
        self.focus(Field::None)?;
        self.menu.close();
        self.quick_look = false;
        self.typeahead.clear();
        self.watch = None;
        self.directory_dirty = false;

        let active_path = self.tabs[self.active_tab].path.clone();
        self.tabs[self.active_tab].path = split.other.path.clone();
        split.other.path = active_path;

        std::mem::swap(&mut self.location, &mut split.other.location);
        std::mem::swap(&mut self.entries, &mut split.other.entries);
        std::mem::swap(&mut self.shown, &mut split.other.shown);
        std::mem::swap(&mut self.history, &mut split.other.history);
        std::mem::swap(&mut self.selection, &mut split.other.selection);
        std::mem::swap(&mut self.sort, &mut split.other.sort);
        std::mem::swap(&mut self.preferences.view, &mut split.other.view);
        std::mem::swap(&mut self.scroll, &mut split.other.scroll);
        std::mem::swap(&mut self.query_text, &mut split.other.query_text);
        std::mem::swap(&mut self.indexed, &mut split.other.indexed);
        std::mem::swap(&mut self.sizes, &mut split.other.sizes);
        std::mem::swap(&mut self.loading, &mut split.other.loading);
        std::mem::swap(&mut self.refreshing, &mut split.other.refreshing);
        std::mem::swap(&mut self.error, &mut split.other.error);
        std::mem::swap(&mut self.epoch, &mut split.other.epoch);

        split.active_side = 1 - split.active_side;
        self.split = Some(split);

        self.search.set_text(&self.query_text)?;
        self.search_notice = None;
        self.epoch = self.backend.folder(self.tabs[self.active_tab].path.clone(), None, self.sort);
        self.refreshing = true;
        self.loading = true;
        self.tabs[self.active_tab].location = self.location.clone();
        if let Some(loc) = &self.location {
            self.set_window_title(&loc.name);
            if loc.filesystem
                && let Ok(watch) = self.backend.watch(loc.path.clone())
            {
                self.watch = Some((loc.path.clone(), watch));
            }
            self.drop_target
                .destination
                .lock()
                .map(|mut d| *d = loc.drop_path())
                .ok();
            self.drop_target
                .enabled
                .store(!self.busy, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }

    pub fn other_pane_destination(&self) -> Option<String> {
        self.split
            .as_ref()
            .and_then(|s| s.other.location.as_ref())
            .filter(|l| l.filesystem)
            .map(|l| l.path.clone())
    }

    pub fn transfer_to_other_pane(&mut self, moving: bool) -> Result<()> {
        if self.busy || self.selection.items.is_empty() || (moving && !self.can_modify_selection())
        {
            return Ok(());
        }
        let Some(destination) = self.other_pane_destination() else {
            return Ok(());
        };
        let paths = self.selected_paths();
        if paths.is_empty() {
            return Ok(());
        }
        self.run_operation(Operation::Copy {
            paths,
            destination,
            moving,
        })
    }

    pub fn refresh_other_pane(&mut self) {
        let Some(split) = &mut self.split else {
            return;
        };
        let path = split
            .other
            .location
            .as_ref()
            .map(|l| l.path.clone())
            .unwrap_or_else(|| split.other.path.clone());
        split.other_epoch = self.backend.other_folder(path, split.other.sort);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Column;

    #[test]
    fn split_pane_swaps_independent_history_view_and_selection_cleanly() -> Result<()> {
        // SAFETY: isolated test thread OLE setup.
        unsafe { windows::Win32::System::Ole::OleInitialize(None)? };
        let res = (|| -> Result<()> {
            let mut app = App::new(
                std::env::temp_dir().to_string_lossy().into_owned(),
                Some(Scheme::Dark),
            )?;
            app.location = Some(Location {
                path: r"C:\Left".into(),
                name: "Left".into(),
                parent: Some(r"C:\".into()),
                filesystem: true,
            });
            app.tabs[0].path = r"C:\Left".into();
            app.history.visit(r"C:\Left".into());
            app.preferences.view = View::Details;
            app.sort = Sort {
                column: Column::Name,
                descending: false,
                group: None,
            };

            app.toggle_split()?;
            assert!(app.split.is_some());
            assert_eq!(app.split.as_ref().unwrap().active_side, 0);

            // Switch to right pane and give it a different folder, view and sort.
            app.swap_active_pane()?;
            assert_eq!(app.split.as_ref().unwrap().active_side, 1);
            app.location = Some(Location {
                path: r"D:\Right".into(),
                name: "Right".into(),
                parent: Some(r"D:\".into()),
                filesystem: true,
            });
            app.tabs[0].path = r"D:\Right".into();
            app.history.visit(r"D:\Right".into());
            app.preferences.view = View::Icons;
            app.sort = Sort {
                column: Column::Size,
                descending: true,
                group: None,
            };
            assert_eq!(app.other_pane_destination().as_deref(), Some(r"C:\Left"));

            // Tab back to left pane: left's state is preserved intact.
            app.swap_active_pane()?;
            assert_eq!(app.split.as_ref().unwrap().active_side, 0);
            assert_eq!(app.location.as_ref().unwrap().path, r"C:\Left");
            assert_eq!(app.preferences.view, View::Details);
            assert_eq!(app.sort.column, Column::Name);
            assert_eq!(app.other_pane_destination().as_deref(), Some(r"D:\Right"));

            app.toggle_split()?;
            assert!(app.split.is_none());
            Ok(())
        })();
        // SAFETY: balances OleInitialize above.
        unsafe { windows::Win32::System::Ole::OleUninitialize() };
        res
    }
}
