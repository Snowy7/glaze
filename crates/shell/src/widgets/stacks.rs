//! Stacks (docs/widgets.md, "Stacks"): widgets with the very same place
//! ([`Instance::stacked_with`]). One of them shows; the wheel, its dots or its menu bring another
//! to the front. The others keep their data and rest as if they were hidden.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use glaze_ui::{Point, Ui};
use glaze_widgets::layout::Instance;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;

use super::model::{Stack, Widget};
use super::{Widgets, edit, grid_for_bars, views as view};

/// The wheel turns one widget at a time, however fast it goes.
const TURN_PAUSE: Duration = Duration::from_millis(180);
/// A touchpad's small steps add up to a turn unless it rests in between.
const TURN_REST: Duration = Duration::from_millis(400);

/// The wheel over a stack: what has come together of the next turn, and when it last moved and
/// last turned.
#[derive(Default)]
pub(super) struct Wheel {
    sum: i32,
    moved: Option<Instant>,
    turned: Option<Instant>,
}

impl Wheel {
    /// Which way the stack turns for this step, if it does.
    fn turn(&mut self, delta: i16, now: Instant) -> Option<bool> {
        let within = |at: Option<Instant>, long| at.is_some_and(|at| now.saturating_duration_since(at) < long);
        if !within(self.moved.replace(now), TURN_REST) || self.sum.signum() == -i32::from(delta).signum() {
            self.sum = 0;
        }
        if within(self.turned, TURN_PAUSE) {
            return None;
        }
        self.sum += i32::from(delta);
        (self.sum.abs() >= 120).then(|| {
            self.turned = Some(now);
            std::mem::take(&mut self.sum) < 0
        })
    }
}

impl Widgets {
    /// The stacks among `shown`, for each of their widgets.
    pub(super) fn stacks(&mut self, shown: &[Instance]) -> BTreeMap<String, Stack> {
        let mut stacks = BTreeMap::new();
        for (at, first) in shown.iter().enumerate() {
            if stacks.contains_key(&first.instance) || self.registry.get(&first.widget).is_none() {
                continue;
            }
            let floats = self.registry.floats(first);
            let members: Vec<(String, String)> = shown[at..]
                .iter()
                .filter(|other| other.stacked_with(first) && self.registry.floats(other) == floats)
                .filter_map(|other| Some((other.instance.clone(), self.registry.get(&other.widget)?.manifest.name.clone())))
                .collect();
            if members.len() < 2 {
                continue;
            }
            // One that has just come here is the one to see: from a drag, Studio, an agent.
            let here = |id: &str| {
                self.entries.get(id).is_some_and(|entry| {
                    let placed = &entry.model.placed;
                    (placed.cell, placed.size) == (first.cell, first.size)
                        && self.monitors.get(entry.monitor).is_some_and(|screen| screen.device == first.monitor)
                })
            };
            let (stayed, came): (Vec<&str>, Vec<&str>) = members.iter().map(|(id, _)| id.as_str()).partition(|id| here(id));
            if !stayed.is_empty()
                && let Some(newest) = came.into_iter().max_by_key(|id| self.storage.front(id))
            {
                self.bring_front(newest, &stayed);
            }
            // So is one that Studio is at work on.
            let front = (0..members.len())
                .rev()
                .max_by_key(|at| {
                    let id = &members[*at].0;
                    (self.studio_active && self.studio_lift.contains(id), self.storage.front(id))
                })
                .unwrap_or(0);
            for (id, _) in &members {
                stacks.insert(id.clone(), Stack { front, members: members.clone() });
            }
        }
        stacks
    }

    /// The widgets in widget `id`'s stack as it is saved, itself among them.
    fn stack_of(&self, id: &str) -> Vec<Instance> {
        let Some(own) = self.layout.get(id) else { return Vec::new() };
        self.layout.instances.iter().filter(|other| other.stacked_with(own)).cloned().collect()
    }

    pub(super) fn stack_ids(&self, id: &str) -> Vec<String> {
        self.stack_of(id).into_iter().map(|i| i.instance).collect()
    }

    /// Has widget `id` be the one that a stack of `members` shows, from the next reconciliation on.
    fn bring_front(&mut self, id: &str, members: &[&str]) {
        if let Err(error) = self.storage.to_front(id, members) {
            log::warn!("{id} in its stack: {error:#}");
        }
    }

    /// Shows widget `to` of the stack that `id` is in front of. It comes in from the right when
    /// going `forward`.
    pub(super) fn turn_stack(&mut self, ui: &mut Ui, id: &str, to: usize, forward: bool) {
        let Some(entry) = self.entries.get(id) else { return };
        let Some(stack) = &entry.model.stack else { return };
        let stack = stack.clone();
        let Some((next, _)) = stack.members.get(to).filter(|_| to != stack.front).cloned() else { return };
        // SAFETY: a read-only query on the owning UI thread.
        let focused = unsafe { GetFocus() } == entry.surface.hwnd();
        let pointed = entry.under_pointer;
        self.bring_front(&next, &stack.members.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>());
        if self.selected.as_deref() == Some(id) {
            self.select(Some(next.clone()));
        }
        if let Some(entry) = self.entries.get_mut(&next) {
            entry.under_pointer = pointed;
            entry.model.hover = pointed.then_some(view::BODY);
            entry.model.turned = (!glaze_ui::el::reduced_motion()).then(|| (Instant::now(), forward));
        }
        self.reconcile_needed = true;
        self.poll(ui);
        if focused && let Some(entry) = self.entries.get(&next).filter(|entry| entry.model.visible) {
            entry.surface.take_focus();
        }
    }

    /// A dot of the stack that `id` is in front of was chosen. Whether `hit` is one.
    pub(super) fn stack_dot(&mut self, ui: &mut Ui, id: &str, hit: glaze_ui::HitId) -> bool {
        let Some(to) = view::stack_at(hit) else { return false };
        let forward = self.entries.get(id).and_then(|entry| entry.model.stack.as_ref()).is_some_and(|stack| to > stack.front);
        self.turn_stack(ui, id, to, forward);
        true
    }

    /// The wheel over widget `id`, at `at` in it: over its stack's dots, and wherever there is
    /// nothing to scroll, it turns the stack. Whether that was so.
    pub(super) fn wheel_stack(&mut self, ui: &mut Ui, id: &str, at: Point, delta: i16) -> bool {
        let Some(entry) = self.entries.get(id) else { return false };
        let Some(stack) = &entry.model.stack else { return false };
        let dots = entry.surface.shown().hit_at(at).is_some_and(|hit| view::stack_at(hit.id).is_some());
        let scrolls = entry.model.kind == Widget::Plugin || entry.model.scroll_max.get() > 0.0;
        if scrolls && !dots && !self.editing {
            return false;
        }
        let (front, count) = (stack.front, stack.members.len());
        if self.drag.is_none() && let Some(forward) = self.stack_wheel.turn(delta, Instant::now()) {
            let to = (front + if forward { 1 } else { count - 1 }) % count;
            self.turn_stack(ui, id, to, forward);
        }
        true
    }

    /// The first widget stacked with `id` that can't have `size`, by name.
    pub(super) fn stack_refuses(&self, id: &str, size: [u32; 2]) -> Option<String> {
        self.stack_of(id).iter().find(|other| !self.takes(other, size)).map(|other| self.widget_name(&other.instance))
    }

    fn takes(&self, instance: &Instance, size: [u32; 2]) -> bool {
        instance.size == size
            || self.registry.get(&instance.widget).is_some_and(|installed| {
                installed.manifest.fit_size(size.map(f64::from), [u32::MAX; 2]) == Some(size)
            })
    }

    /// Whether widget `id`, with its stack, can go onto `target`: all can have its size, and they
    /// stand in front of the windows or behind them as it does.
    pub(super) fn stacks_on(&self, id: &str, target: &str) -> bool {
        let Some(target) = self.layout.get(target) else { return false };
        let own = self.stack_of(id);
        !own.is_empty()
            && !own.iter().any(|i| i.stacked_with(target))
            && own.iter().all(|i| {
                i.on_top() == target.on_top()
                    && self.registry.floats(i) == self.registry.floats(target)
                    && self.takes(i, target.size)
            })
    }

    /// The widget under the screen point `at` that `id` can be stacked on.
    pub(super) fn stack_target(&self, id: &str, at: (i32, i32)) -> Option<String> {
        let (x, y) = (at.0 as f32, at.1 as f32);
        self.entries
            .iter()
            .find(|(other, entry)| {
                let rect = entry.rect;
                *other != id
                    && entry.model.visible
                    && (rect.left..rect.right).contains(&x)
                    && (rect.top..rect.bottom).contains(&y)
                    && self.stacks_on(id, other)
            })
            .map(|(other, _)| other.clone())
    }

    /// Says on the pill what letting go over a widget does, or would do with Ctrl held.
    pub(super) fn say_onto(&mut self, ui: &mut Ui, onto: Option<(String, bool)>) {
        let Some(drag) = self.drag.as_mut().filter(|drag| drag.onto != onto) else { return };
        drag.onto.clone_from(&onto);
        self.edit_status = onto.as_ref().map(|(over, held)| {
            let name = self.widget_name(over);
            let words = if *held { format!("Let go to stack it on {name}") } else { format!("Hold Ctrl to stack it on {name}") };
            (words, edit::Tone::Notice)
        });
        self.repaint_palette(ui);
    }

    /// What widget `id` can be stacked on, by id and name: one of each stack.
    pub(super) fn stack_targets(&self, id: &str) -> Vec<(String, String)> {
        self.entries
            .iter()
            .filter(|(other, entry)| entry.model.visible && self.stacks_on(id, other))
            .map(|(other, _)| (other.clone(), self.widget_name(other)))
            .collect()
    }

    /// Puts widget `id`, with its stack, where `target` is, and in front of it.
    pub(super) fn stack_onto(&mut self, id: &str, target: &str) {
        if !self.stacks_on(id, target) {
            return;
        }
        let Some(place) = self.layout.get(target).cloned() else { return };
        let going = self.stack_ids(id);
        let mut next = self.layout.clone();
        for instance in next.instances.iter_mut().filter(|i| going.contains(&i.instance)) {
            instance.monitor.clone_from(&place.monitor);
            (instance.cell, instance.size) = (place.cell, place.size);
        }
        if !self.commit_edit(next) {
            return self.edit_feedback(id, "Couldn't stack it: the layout could not be saved");
        }
        let all = self.stack_ids(id);
        self.bring_front(id, &all.iter().map(String::as_str).collect::<Vec<_>>());
        self.settle_to_layout();
        self.reconcile_needed = true;
        if self.editing {
            let name = self.widget_name(target);
            self.edit_status = Some((format!("Stacked on {name}. Turn the wheel over it to see the others."), edit::Tone::Notice));
            self.pill_dirty = true;
        }
    }

    /// Takes widget `id` out of its stack, to the nearest free place.
    pub(super) fn unstack(&mut self, id: &str) {
        let (Some(own), Some(entry)) = (self.layout.get(id).cloned(), self.entries.get(id)) else { return };
        let Some(screen) = self.monitors.get(entry.monitor) else { return };
        let grid = grid_for_bars(&self.layout, screen, &self.bars);
        let placed = &entry.model.placed;
        let occupied = self.occupied_on(entry.monitor, &screen.device);
        let Some(cell) = edit::beside(&grid, placed.cell, placed.size, &occupied.instances, &screen.device, own.on_top()) else {
            return self.edit_feedback(id, "No free space for it. Move or remove a widget first.");
        };
        let (device, size) = (screen.device.clone(), placed.size);
        let mut next = self.layout.clone();
        if let Some(instance) = next.instances.iter_mut().find(|i| i.instance == id) {
            (instance.monitor, instance.cell, instance.size) = (device, cell, size);
        }
        if !self.commit_edit(next) {
            return self.edit_feedback(id, "Couldn't move it: the layout could not be saved");
        }
        self.settle_to_layout();
        self.reconcile_needed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wheel_turns_one_widget_a_notch_and_adds_up_a_touchpads_steps() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut wheel = Wheel::default();
        assert_eq!(wheel.turn(-120, at(0)), Some(true), "down is on to the next");
        assert_eq!(wheel.turn(-120, at(50)), None, "not faster than it can be seen");
        assert_eq!(wheel.turn(120, at(300)), Some(false));
        for step in 0..3 {
            assert_eq!(wheel.turn(-30, at(600 + step * 10)), None);
        }
        assert_eq!(wheel.turn(-30, at(640)), Some(true));
        assert_eq!(wheel.turn(-90, at(900)), None);
        assert_eq!(wheel.turn(-30, at(1500)), None, "a rest starts again");
        assert_eq!(wheel.turn(60, at(1510)), None, "and so does the other way");
        assert_eq!(wheel.turn(60, at(1520)), Some(false));
    }
}
