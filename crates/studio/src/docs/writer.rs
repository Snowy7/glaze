//! The window owns the editable documents and undo history. One worker publishes their
//! snapshots, checking the last observed text at the write boundary.
use super::*;
use crate::app::Msg;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Sender};

pub(super) struct Writer {
    tx: Sender<Job>,
    sequence: u64,
    latest: HashMap<DocId, u64>,
    failed: HashSet<DocId>,
}

struct Write {
    id: DocId,
    path: PathBuf,
    before: Option<String>,
    text: String,
    preview: bool,
    sequence: u64,
}

enum Job {
    Save(Write),
    Read(DocId, PathBuf, u64),
    Flush(Sender<()>),
    Retire(DocId, PathBuf, Option<mpsc::Receiver<()>>),
}

pub enum Done {
    Saved(DocId, u64, Result<String, String>),
    Read(DocId, u64, Doc),
}

/// Merge only within an uninterrupted run of previews. Preserve the first expected
/// disk text and the order of each document's last preview before the next edit.
fn queue(pending: &mut VecDeque<Job>, mut job: Job) {
    if let Job::Save(write) = &mut job
        && write.preview
    {
        let offset = pending
            .iter()
            .rev()
            .take_while(|job| matches!(job, Job::Save(w) if w.preview))
            .position(|job| matches!(job, Job::Save(w) if w.id == write.id));
        if let Some(offset) = offset
            && let Some(Job::Save(previous)) = pending.remove(pending.len() - 1 - offset)
        {
            write.before = previous.before;
        }
    }
    pending.push_back(job);
}

impl Docs {
    pub fn unsaved(&self, id: DocId) -> bool {
        self.writer
            .as_ref()
            .is_some_and(|w| w.failed.contains(&id) || w.latest.contains_key(&id))
    }

    pub(super) fn save_failed(&self) -> bool {
        self.writer.as_ref().is_some_and(|w| !w.failed.is_empty())
    }

    pub fn connect(&mut self, inbox: Sender<Msg>, thread: u32) {
        let (tx, rx) = mpsc::channel();
        self.writer = Some(Writer {
            tx,
            sequence: 0,
            latest: HashMap::new(),
            failed: HashSet::new(),
        });
        std::thread::spawn(move || {
            // A failed snapshot is still the UI's baseline. The next one includes its
            // edits, so compare against the last successful write instead.
            let mut failed = HashMap::new();
            let mut pending = VecDeque::new();
            loop {
                if pending.is_empty() {
                    let Ok(job) = rx.recv() else { break };
                    queue(&mut pending, job);
                }
                for job in rx.try_iter() {
                    queue(&mut pending, job);
                }
                let job = pending.pop_front().expect("received a job");
                let done = match job {
                    Job::Retire(id, dir, reaped) => {
                        if let Some(reaped) = reaped {
                            let _ = reaped.recv_timeout(std::time::Duration::from_millis(250));
                        }
                        failed.remove(&id);
                        if dir
                            .file_name()
                            .is_some_and(|n| n.to_string_lossy().starts_with(".draft-"))
                        {
                            let _ = std::fs::remove_dir_all(dir);
                        }
                        continue;
                    }
                    Job::Flush(reply) => {
                        let _ = reply.send(());
                        continue;
                    }
                    Job::Read(id, path, seq) => Done::Read(id, seq, Doc::load(id, Some(path))),
                    Job::Save(mut write) => {
                        if let Some(before) = failed.remove(&write.id) {
                            write.before = before;
                        }
                        let result = write.publish().map_err(|e| format!("{e:#}"));
                        if let Err(error) = &result {
                            log::error!("saving {}: {error}", write.path.display());
                            failed.insert(write.id, write.before);
                        }
                        Done::Saved(write.id, write.sequence, result)
                    }
                };
                if inbox.send(Msg::Document(Box::new(done))).is_err() {
                    break;
                }
                crate::wake(thread);
            }
        });
    }

    /// Cleanup is ordered after the last preview so a late write cannot recreate a draft.
    pub fn retire_draft(&mut self, id: DocId, dir: PathBuf, reaped: Option<mpsc::Receiver<()>>) {
        self.undo
            .retain(|step| step.changes.iter().all(|(doc, ..)| *doc != id));
        self.redo
            .retain(|step| step.changes.iter().all(|(doc, ..)| *doc != id));
        if let Some(live) = &mut self.live {
            live.retain(|e| e.id != id);
        }
        if let Some(writer) = &mut self.writer {
            writer.latest.remove(&id);
            writer.failed.remove(&id);
            let _ = writer.tx.send(Job::Retire(id, dir, reaped));
        }
    }

    pub fn flush(&mut self, deadline: Instant) {
        if let Err(error) = self.commit_live("Change") {
            log::error!("finishing edit: {error:#}");
        }
        let Some(writer) = &self.writer else { return };
        let (tx, rx) = mpsc::channel();
        if writer.tx.send(Job::Flush(tx)).is_err()
            || rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .is_err()
        {
            log::error!("Studio closed before all documents could be saved");
        }
    }

    pub fn follow(&self, id: DocId) {
        if let Some(path) = self.doc(id).path.clone()
            && let Some(writer) = &self.writer
        {
            let _ = writer.tx.send(Job::Read(id, path, writer.sequence));
        }
    }

    pub fn completed(&mut self, done: Done) -> Result<Option<DocId>> {
        let Some(writer) = &mut self.writer else {
            return Ok(None);
        };
        match done {
            Done::Read(id, sequence, fresh) => {
                if writer.latest.get(&id).is_some_and(|&n| n > sequence)
                    || writer.failed.contains(&id)
                    || self.live.iter().flatten().any(|e| e.id == id)
                {
                    return Ok(None);
                }
                Ok(self.accept(id, fresh).then_some(id))
            }
            Done::Saved(id, sequence, result) => {
                let Some(latest) = writer.latest.get(&id) else {
                    return Ok(None);
                };
                if *latest == sequence {
                    writer.latest.remove(&id);
                } else if result.is_ok() {
                    return Ok(None);
                }
                match result {
                    Err(error) => {
                        writer.failed.insert(id);
                        self.failed_doc = Some(id);
                        self.saved = Saved::Failed(error.clone());
                        bail!("{error}");
                    }
                    Ok(text) => {
                        writer.failed.remove(&id);
                        if writer.failed.is_empty() && self.pending.is_none() {
                            if writer.latest.is_empty() {
                                self.saved = Saved::Done(Instant::now());
                            }
                            self.failed_doc = None;
                        }
                        if self.doc(id).seen.as_ref() != Some(&text)
                            && !self.live.iter().flatten().any(|e| e.id == id)
                        {
                            let fresh = Doc::from_text(id, self.doc(id).path.clone(), Some(text));
                            return Ok(self.accept(id, fresh).then_some(id));
                        }
                        Ok(None)
                    }
                }
            }
        }
    }

    pub fn retry_doc(&mut self, id: DocId) -> Result<()> {
        if self.writer.as_ref().is_some_and(|w| w.failed.contains(&id)) {
            return self.write(id, &self.doc(id).raw.clone(), false);
        }
        self.retry()
    }

    pub(super) fn enqueue(&mut self, id: DocId, text: &str, preview: bool) -> Result<bool> {
        let doc = &mut self.docs[id.index()];
        let (Some(writer), Some(path)) = (&mut self.writer, &doc.path) else {
            return Ok(false);
        };
        writer.sequence += 1;
        writer
            .tx
            .send(Job::Save(Write {
                id,
                path: path.clone(),
                before: doc.seen.clone(),
                text: text.to_owned(),
                preview,
                sequence: writer.sequence,
            }))
            .map_err(|_| anyhow::anyhow!("Studio's save worker stopped"))?;
        writer.latest.insert(id, writer.sequence);
        if writer.failed.is_empty() {
            self.saved = Saved::Idle;
        }
        doc.seen = Some(text.to_owned());
        Ok(true)
    }
}

impl Write {
    fn publish(&self) -> Result<String> {
        if matches!(self.id, DocId::Theme(_)) {
            let dir = self
                .path
                .parent()
                .context("missing wallpaper folder")?
                .canonicalize()?;
            anyhow::ensure!(
                dir.parent() == Some(glaze_config::user_themes_dir()?.canonicalize()?.as_path()),
                "Only your own wallpapers can be edited"
            );
        }
        let disk = match std::fs::read_to_string(&self.path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && self.before.is_none() => None,
            Err(e) => {
                if self.id == DocId::Widgets
                    && e.kind() == std::io::ErrorKind::InvalidData
                    && let Ok(bytes) = std::fs::read(&self.path)
                {
                    let _ = glaze_widgets::files::backup(&self.path, &bytes);
                }
                return Err(e.into());
            }
        };
        let mut raw: Value = serde_json::from_str(&self.text)?;
        let text = if disk == self.before {
            self.text.clone()
        } else {
            let current = disk
                .as_deref()
                .context("The file was removed outside Studio")?;
            let (mut merged, _) = self
                .id
                .parse(current)
                .context("The file changed outside Studio and cannot be read")?;
            let before = serde_json::from_str(self.before.as_deref().unwrap_or(self.id.empty()))?;
            merge(&before, &raw, &mut merged)?;
            raw = merged;
            let text = render(&raw)?;
            self.id.parse(&text)?;
            text
        };
        if self.id == DocId::Widgets {
            glaze_widgets::layout::Layout::save_value(&raw, &self.path)?;
        } else {
            write_atomic(&self.path, text.as_bytes())?;
        }
        Ok(text)
    }
}

/// Apply only Studio's changed keys. Never silently replace a concurrently changed array
/// or scalar (including an array reordered in another editor).
fn merge(before: &Value, after: &Value, current: &mut Value) -> Result<()> {
    if before == after || after == current {
        return Ok(());
    }
    if before == current {
        *current = after.clone();
        return Ok(());
    }
    if let (Some(old), Some(new), Some(now)) = (
        before.as_object(),
        after.as_object(),
        current.as_object_mut(),
    ) {
        for (key, value) in old {
            if new.get(key) == Some(value) {
                continue;
            }
            match (new.get(key), now.get_mut(key)) {
                (Some(next), Some(actual)) => merge(value, next, actual)?,
                (None, Some(actual)) if actual == value => {
                    now.remove(key);
                }
                (None, None) => {}
                _ => bail!("Another program changed {key} while Studio was saving"),
            }
        }
        for (key, value) in new.iter().filter(|(k, _)| !old.contains_key(*k)) {
            if let Some(actual) = now.get_mut(key) {
                merge(&serde_json::json!({}), value, actual)?;
            } else {
                now.insert(key.clone(), value.clone());
            }
        }
        return Ok(());
    }
    bail!("Another program changed the same setting while Studio was saving")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_merge_per_document_but_never_across_commits() {
        let mut pending = VecDeque::new();
        for (sequence, id, preview) in [
            (1, DocId::Config, true),
            (2, DocId::Bars, true),
            (3, DocId::Config, true),
            (4, DocId::Bars, false),
            (5, DocId::Config, true),
        ] {
            queue(
                &mut pending,
                Job::Save(Write {
                    id,
                    path: PathBuf::new(),
                    before: Some(format!("before {sequence}")),
                    text: sequence.to_string(),
                    preview,
                    sequence,
                }),
            );
        }
        let writes: Vec<_> = pending
            .into_iter()
            .map(|job| {
                let Job::Save(write) = job else { panic!() };
                (write.sequence, write.before.unwrap())
            })
            .collect();
        assert_eq!(
            writes,
            [
                (2, "before 2".into()),
                (3, "before 1".into()),
                (4, "before 4".into()),
                (5, "before 5".into())
            ]
        );
    }
}
