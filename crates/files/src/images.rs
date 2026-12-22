//! Shell decorations have a separate lifetime from folder snapshots. Keep the current
//! viewport resident even when late replies from a scroll arrive at a full cache.
use crate::{
    model::{Entry, Size},
    shell::Decoration,
};
use std::collections::{HashMap, HashSet, VecDeque};

type Key = (String, i32);
type Revision = (bool, u64, Option<Size>);
const MAX_ITEMS: usize = 384;
const MAX_BYTES: usize = 16 * 1024 * 1024;

fn revision(entry: &Entry) -> Revision {
    // Indexed folder aggregates may change even when the folder icon has not.
    (
        entry.directory,
        entry.modified,
        if entry.directory { None } else { entry.size },
    )
}

#[derive(Default)]
pub struct Cache {
    entries: HashMap<Key, (Revision, Option<Decoration>)>,
    order: VecDeque<Key>,
    visible: HashSet<Key>,
    pending: HashMap<Key, Revision>,
    bytes: usize,
}

impl Cache {
    pub fn cancel_pending(&mut self) {
        self.pending.clear();
    }

    pub fn get(&self, entry: &Entry, size: i32, alternate: i32) -> Option<&Decoration> {
        // Bridge view switches with the other cached resolution. A changed file keeps
        // its old icon until its replacement arrives, but never across a file/folder swap.
        let find = |size| {
            self.entries
                .get(&(entry.path.clone(), size))
                .filter(|(rev, _)| rev.0 == entry.directory)
                .and_then(|(_, decoration)| decoration.as_ref())
        };
        let exact = find(size);
        if exact.is_some_and(|d| d.image.is_some()) {
            exact
        } else {
            find(alternate).or(exact)
        }
    }

    pub fn request<'a>(
        &mut self,
        entries: impl Iterator<Item = &'a Entry>,
        size: i32,
        mut enqueue: impl FnMut(String) -> bool,
    ) {
        self.visible.clear();
        // Budget for full square BGRA bitmaps. Even an oversized viewport must settle
        // without continuously evicting and re-requesting its own first row.
        let limit = MAX_ITEMS.min(MAX_BYTES / (4 * size.max(1) as usize * size.max(1) as usize));
        for entry in entries.take(limit) {
            let key = (entry.path.clone(), size);
            let rev = revision(entry);
            if self
                .entries
                .get(&key)
                .is_none_or(|(cached, _)| *cached != rev)
                && !self.pending.contains_key(&key)
                && enqueue(entry.path.clone())
            {
                self.pending.insert(key.clone(), rev);
            }
            self.visible.insert(key);
        }
    }

    pub fn receive(&mut self, key: Key, decoration: Option<Decoration>) {
        let Some(rev) = self.pending.remove(&key) else {
            return;
        };
        let bytes = |d: &Option<Decoration>| {
            d.as_ref()
                .and_then(|d| d.image.as_ref())
                .map_or(0, |i| i.pixels.len())
        };
        self.bytes += bytes(&decoration);
        if let Some((_, old)) = self.entries.insert(key.clone(), (rev, decoration)) {
            self.bytes -= bytes(&old);
            self.order.retain(|k| k != &key);
        }
        self.order.push_back(key);
        while self.order.len() > MAX_ITEMS || self.bytes > MAX_BYTES {
            let victim = self
                .order
                .iter()
                .position(|k| !self.visible.contains(k))
                .unwrap_or(0);
            let key = self.order.remove(victim).unwrap();
            let (_, removed) = self.entries.remove(&key).unwrap();
            self.bytes -= bytes(&removed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_cache_protects_visible_rows_and_replaces_changed_icons_in_place() {
        let mut cache = Cache::default();
        let mut rows = (0..=MAX_ITEMS)
            .map(|i| Entry {
                path: i.to_string(),
                name: i.to_string(),
                directory: false,
                size: None,
                modified: 1,
                kind: "File".into(),
                hidden: false,
                from: None,
            })
            .collect::<Vec<_>>();
        let icon = Decoration {
            name: "Original".into(),
            kind: "File".into(),
            image: None,
        };
        cache.request(rows.iter(), 20, |_| true);
        for row in &rows[..MAX_ITEMS] {
            cache.receive((row.path.clone(), 20), Some(icon.clone()));
        }
        cache.request([&rows[0], &rows[MAX_ITEMS]].into_iter(), 20, |_| true);
        cache.receive((rows[MAX_ITEMS].path.clone(), 20), None);
        assert!(cache.get(&rows[1], 20, 72).is_none());
        assert_eq!(cache.get(&rows[0], 72, 20).unwrap().name, "Original");
        rows[0].modified += 1;
        cache.request(rows[..1].iter(), 20, |_| true);
        assert_eq!(cache.pending.len(), 1);
        assert_eq!(cache.get(&rows[0], 20, 72).unwrap().name, "Original");
        cache.receive(
            (rows[0].path.clone(), 20),
            Some(Decoration {
                name: "Updated".into(),
                ..icon
            }),
        );
        cache.request(rows[..1].iter(), 20, |_| panic!("already up to date"));
        assert_eq!(cache.get(&rows[0], 20, 72).unwrap().name, "Updated");
    }
}
