//! The widget menu (docs/widgets.md, "The widget menu"): right-click any widget, or in edit
//! mode its "…" chip, Enter or the menu key on the selected one. It holds the widget's quick
//! sizes, its quick options (switches, choices and number presets from its settings schema),
//! Edit widgets, Duplicate, Remove and "More settings…" (Studio, where every option lives).
use glaze_ui::menu::{Entry, Menu, screen_at};
use serde_json::Value;

use super::model::Widget;
use super::writing::{self, Edit};
use super::{Widgets, edit, grid_for_bars, plugin_options};

/// What a widget menu row does to its instance.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Command {
    /// Sets one option.
    Set(String, Value),
    Plugin(String),
    /// Resizes to a quick size from the same top-left cell, moving neighbours aside.
    Size([u32; 2]),
    /// Enters edit mode with this widget selected.
    Arrange,
    Duplicate,
    /// Shows another widget of its stack.
    Front(usize),
    /// Goes onto that widget's place, in front of it.
    Stack(String),
    /// Leaves its stack.
    Unstack,
    Remove,
    /// Opens Studio at this widget's settings.
    Studio,
    /// Cuts, copies or pastes in the text being typed.
    Edit(Edit),
    /// Takes the done tasks out of a list.
    ClearDone,
    /// Opens the Settings page of the tile that was right-clicked.
    Page(&'static str),
    /// Opens the photo that is shown.
    Photo,
}

/// The menu's rows: the widget's name, what can be done to its text now (`first`), its quick sizes (when it has more than one), its options,
/// then the actions, the stack's (`stack`) among them. Edit widgets is offered only outside edit mode.
pub(super) fn items(
    name: &str,
    first: Vec<Entry<Command>>,
    sizes: &[(&'static str, [u32; 2])],
    current: [u32; 2],
    options: Vec<Entry<Command>>,
    stack: Option<Entry<Command>>,
    editing: bool,
) -> Vec<Entry<Command>> {
    let mut rows = vec![Entry::Header(name.to_owned())];
    if !first.is_empty() {
        rows.extend(first);
        rows.push(Entry::Separator);
    }
    if sizes.len() > 1 {
        rows.extend(sizes.iter().map(|&(label, size)| Entry::radio(label, Command::Size(size), size == current)));
        rows.push(Entry::Separator);
    }
    if !options.is_empty() {
        rows.extend(options);
        rows.push(Entry::Separator);
    }
    if !editing {
        rows.push(Entry::action("Edit widgets", Command::Arrange));
    }
    rows.push(Entry::action("Duplicate", Command::Duplicate));
    rows.extend(stack);
    rows.push(Entry::action("Remove widget", Command::Remove));
    rows.push(Entry::Separator);
    rows.push(Entry::action("More settings…", Command::Studio));
    rows
}

impl Widgets {
    /// Opens widget `id`'s menu with its top-left corner at `at` (a screen point).
    pub(super) fn open_widget_menu(&mut self, ui: &mut glaze_ui::Ui, id: &str, at: (i32, i32)) {
        let (Some(entry), Some(instance)) = (self.entries.get(id), self.layout.get(id)) else { return };
        let Some(installed) = self.registry.get(&instance.widget) else { return };
        let Some(screen) = self.monitors.get(entry.monitor) else { return };
        let manifest = &installed.manifest;
        let grid = grid_for_bars(&self.layout, screen, &self.bars);
        let [col, row] = entry.model.placed.cell;
        let limits = [grid.cols.saturating_sub(col), grid.rows.saturating_sub(row)];
        let mut sizes = edit::size_presets(manifest, limits);
        sizes.retain(|&(_, size)| self.stack_refuses(id, size).is_none());
        let values = manifest.resolve_settings(&instance.settings);
        // A plugin's options apply to its faces, which the plugin itself filters.
        let plugin = entry.model.kind == Widget::Plugin;
        let face = values.get("variant").and_then(Value::as_str);
        let shown = manifest.settings.iter().filter(|setting| {
            plugin || setting.visible_on(face, &values)
        });
        let mut options = plugin_options::entries(shown, &values, |key, value| Command::Set(key.to_owned(), value));
        if plugin && let Some(glaze_plugin_sdk::View::Panel { menu: Some(item), .. }) = self.plugins.face_view(id).map(|face| &face.body) {
            options.push(Entry::action(&item.label, Command::Plugin(item.action.clone())));
        }
        let mut first = Vec::new();
        if let Some(field) = &entry.model.field {
            let action = |label: &str, what, enabled| Entry::Action {
                label: label.to_owned(),
                command: Command::Edit(what),
                checked: None,
                enabled,
            };
            let chosen = writing::chosen(field);
            first.extend([
                action("Cut", Edit::Cut, chosen),
                action("Copy", Edit::Copy, chosen),
                action("Paste", Edit::Paste, true),
                action("Select all", Edit::All, true),
            ]);
        } else if entry.model.tasks.iter().any(|task| task.done) {
            first.push(Entry::action("Clear completed", Command::ClearDone));
        } else if entry.model.kind == Widget::QuickToggles
            && let Some((_, title, page)) = entry.model.hover.and_then(super::views::toggle_at)
        {
            first.push(Entry::action(&format!("{title} settings…"), Command::Page(page)));
        } else if entry.model.photo.current.is_some() {
            first.push(Entry::action("Open photo", Command::Photo));
        }
        let stack = match &entry.model.stack {
            Some(stack) => {
                let mut items: Vec<_> = stack
                    .members
                    .iter()
                    .enumerate()
                    .map(|(at, (_, name))| Entry::radio(name, Command::Front(at), at == stack.front))
                    .collect();
                items.extend([Entry::Separator, Entry::action(&format!("Take {} out", manifest.name), Command::Unstack)]);
                Some(("Stack", items))
            }
            None => {
                let on = self.stack_targets(id);
                let items = on.into_iter().map(|(other, name)| Entry::action(&name, Command::Stack(other))).collect::<Vec<_>>();
                (!items.is_empty()).then_some(("Stack on", items))
            }
        };
        let stack = stack.map(|(label, items)| Entry::Submenu { label: label.into(), items });
        let rows = items(&manifest.name, first, &sizes, entry.model.placed.size, options, stack, self.editing)
            .into_iter()
            .map(|row| tag(row, id))
            .collect();
        if self.widget_menu.is_none() {
            self.widget_menu = Menu::new("Widget menu").ok();
        }
        if let Some(menu) = &mut self.widget_menu
            && let Err(error) = menu.open(ui, rows, at, screen_at(at.0, at.1), &entry.tokens)
        {
            log::warn!("widget menu: {error:#}");
        }
    }

    /// Carries out a widget menu row for instance `id`.
    pub(super) fn widget_command(&mut self, ui: &mut glaze_ui::Ui, id: &str, command: Command) {
        match command {
            Command::Set(key, value) => self.set_option(id, key, value),
            Command::Plugin(action) => self.plugins.face_action(id, &action, None),
            Command::Size(size) => {
                let Some(entry) = self.entries.get(id) else { return };
                self.place_edit(id, entry.monitor, entry.model.placed.cell, size, true);
            }
            Command::Arrange => {
                self.set_editing(ui, true);
                self.select(Some(id.to_owned()));
            }
            Command::Duplicate => self.duplicate(ui, id),
            Command::Front(to) => {
                let front = self.entries.get(id).and_then(|entry| entry.model.stack.as_ref()).map_or(0, |stack| stack.front);
                self.turn_stack(ui, id, to, to > front);
            }
            Command::Stack(target) => self.stack_onto(id, &target),
            Command::Unstack => self.unstack(id),
            Command::Remove => self.remove_widget(ui, id),
            Command::Studio => crate::apps::open_studio_widget(id),
            Command::Edit(what) => {
                if let Some(field) = self.entries.get(id).and_then(|entry| entry.model.field.as_ref()) {
                    field.focus();
                    writing::edit(field, what);
                }
            }
            Command::Page(page) => self.worker.send(super::data::Work::Launch(page.into())),
            Command::Photo => {
                if let Some(file) = self.entries.get(id).and_then(|entry| entry.model.photo.file.as_ref()) {
                    self.worker.send(super::data::Work::Launch(file.to_string_lossy().into_owned()));
                }
            }
            Command::ClearDone => {
                let Some(entry) = self.entries.get_mut(id) else { return };
                let m = &mut entry.model;
                for at in (0..m.tasks.len()).rev().filter(|at| m.tasks[*at].done).collect::<Vec<_>>() {
                    m.tasks.remove(at);
                    m.remove_counted(at);
                }
                m.save_at = Some(std::time::Instant::now());
                m.dirty = true;
            }
        }
    }

    /// Sets one option of widget `id`: checked against its schema, saved (undoable in edit
    /// mode), then drawn; a plugin also hears it as `event::options`.
    pub(super) fn set_option(&mut self, id: &str, key: String, value: Value) {
        let Some(entry) = self.entries.get(id) else { return };
        let Some(installed) = self.registry.get(&entry.model.placed.widget) else { return };
        let feedback = match (entry.model.kind, key.as_str(), value.as_bool()) {
            (Widget::System, "vary", Some(true)) => Some("Metric colors on"),
            (Widget::System, "vary", Some(false)) => Some("Using the widget accent"),
            (Widget::Media, "tint", Some(false)) => Some("Artwork colors off"),
            (Widget::Media, "tint", Some(true)) if entry.model.artwork_tint.is_none() => Some("Artwork colors on. Waiting for a cover."),
            (Widget::Media, "tint", Some(true)) => Some("Artwork colors on"),
            _ => None,
        };
        let Ok(checked) = installed.manifest.check_settings(serde_json::Map::from_iter([(key.clone(), value)])) else {
            return self.edit_feedback(id, "This option is unavailable");
        };
        // A stack stands in front of the windows, or behind them, as one.
        let ids = match key.as_str() {
            glaze_widgets::registry::ON_TOP => self.stack_ids(id),
            _ => vec![id.to_owned()],
        };
        let mut next = self.layout.clone();
        if ids.iter().any(|id| next.set_settings(id, checked.clone()).is_err()) || !self.commit_edit(next) {
            return self.edit_feedback(id, "Couldn't save the widget option");
        }
        // Reconciliation updates both native models and the plugin face sync,
        // so undo and redo take exactly the same path as a menu change.
        self.reconcile_needed = true;
        if let Some(message) = feedback {
            if self.editing {
                self.edit_status = Some((message.into(), edit::Tone::Notice));
                self.pill_dirty = true;
            } else if !self.held && let Some(entry) = self.entries.get_mut(id) {
                let until = std::time::Instant::now() + std::time::Duration::from_millis(1500);
                entry.model.option_feedback = Some((message, until));
                entry.model.dirty = true;
            }
        }
    }
}

/// `row` with the instance it acts on.
fn tag(row: Entry<Command>, id: &str) -> Entry<(String, Command)> {
    match row {
        Entry::Header(text) => Entry::Header(text),
        Entry::Separator => Entry::Separator,
        Entry::Submenu { label, items } => Entry::Submenu { label, items: items.into_iter().map(|row| tag(row, id)).collect() },
        Entry::Action { label, command, checked, enabled } => {
            Entry::Action { label, command: (id.to_owned(), command), checked, enabled }
        }
        Entry::Iconic { icon, item } => Entry::Iconic { icon, item: Box::new(tag(*item, id)) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_offers_sizes_options_and_actions_in_that_order() {
        let options = vec![Entry::check("Show seconds", Command::Set("showSeconds".into(), true.into()), false)];
        let sizes = [("Small", [4, 3]), ("Medium", [6, 4]), ("Large", [8, 5])];
        let rows = items("Clock", Vec::new(), &sizes, [6, 4], options, None, false);
        let labels: Vec<_> = rows.iter().map(Entry::label).collect();
        assert_eq!(
            labels,
            ["Clock", "Small", "Medium", "Large", "", "Show seconds", "", "Edit widgets", "Duplicate", "Remove widget", "", "More settings…"]
        );
        let Entry::Action { checked, .. } = rows[2].plain() else { panic!("a size row") };
        assert_eq!(*checked, Some(true), "the current size is checked");
        let editing = items("Clock", Vec::new(), &sizes[..1], [6, 4], Vec::new(), None, true);
        let labels: Vec<_> = editing.iter().map(Entry::label).collect();
        assert_eq!(labels, ["Clock", "Duplicate", "Remove widget", "", "More settings…"], "one size is no choice");
    }
}
