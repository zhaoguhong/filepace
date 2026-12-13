//! Visible rows enqueue metadata reads during rendering. Only the background
//! worker opens files, and at most one bounded batch is in flight per window.
use super::{Palette, row, tag_picker::tag_dot};
use crate::tags::{BatchReader, Tags};
use gpui::{Div, component::tooltip::Tooltip, div, prelude::*, px};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
};

const CAPACITY: usize = 768;
const BATCH: usize = 96;
const MAX_LABELS: usize = 12;

#[derive(Clone)]
struct Badge {
    colors: Vec<u8>,
    label: String,
}

impl Badge {
    fn summarize(tags: Tags) -> Option<Self> {
        if tags.is_empty() {
            return None;
        }
        let mut colors = Vec::with_capacity(3);
        for &color in tags.values() {
            if !colors.contains(&color) {
                colors.push(color);
                if colors.len() == 3 {
                    break;
                }
            }
        }
        let count = tags.len();
        let mut label = tags
            .into_keys()
            .take(MAX_LABELS)
            .collect::<Vec<_>>()
            .join("、");
        if count > MAX_LABELS {
            label.push_str(&format!("… 共 {count} 个标签"));
        }
        Some(Self { colors, label })
    }

    fn render(self, p: Palette) -> Div {
        let dots = row()
            .id("visible-tag-dots")
            .gap(px(2.))
            .aria_label(self.label.clone())
            .children(self.colors.into_iter().map(|color| tag_dot(color, p)))
            .tooltip(move |w, cx| Tooltip::new(self.label.clone()).build(w, cx));
        div().flex_shrink_0().child(dots)
    }
}

enum State {
    Queued,
    Reading(u64),
    Ready(Option<Badge>),
}

struct Entry {
    modified: u64,
    used: u64,
    state: State,
}

#[derive(Default)]
struct Rows {
    clock: u64,
    entries: HashMap<PathBuf, Entry>,
}

struct Batch {
    paths: Vec<PathBuf>,
    tokens: Vec<u64>,
}

impl Rows {
    fn lookup(&mut self, path: &Path, modified: u64) -> Option<Badge> {
        self.clock += 1;
        if let Some(entry) = self.entries.get_mut(path) {
            entry.used = self.clock;
            if entry.modified != modified {
                entry.modified = modified;
                entry.state = State::Queued;
            }
            return match &entry.state {
                State::Ready(value) => value.clone(),
                _ => None,
            };
        }
        // Evict a quarter at once to avoid scanning the cache on every row.
        if self.entries.len() >= CAPACITY {
            let mut stamps: Vec<_> = self.entries.values().map(|e| e.used).collect();
            let cutoff = *stamps.select_nth_unstable(CAPACITY / 4).1;
            self.entries.retain(|_, entry| entry.used >= cutoff);
        }
        self.entries.insert(
            path.to_owned(),
            Entry {
                modified,
                used: self.clock,
                state: State::Queued,
            },
        );
        None
    }

    fn batch(&mut self) -> Option<Batch> {
        let mut queued: Vec<_> = self
            .entries
            .iter_mut()
            .filter(|(_, e)| matches!(e.state, State::Queued))
            .collect();
        if queued.is_empty() {
            return None;
        }
        // Scrolling can outrun a network volume. Prioritize the latest rows.
        queued.sort_unstable_by_key(|(_, e)| std::cmp::Reverse(e.used));
        let (paths, tokens) = queued
            .into_iter()
            .take(BATCH)
            .map(|(path, entry)| {
                entry.state = State::Reading(entry.used);
                (path.clone(), entry.used)
            })
            .unzip();
        Some(Batch { paths, tokens })
    }

    fn accept(&mut self, batch: Batch, result: Vec<Option<Badge>>) -> bool {
        let mut changed = false;
        let mut results = result.into_iter();
        for (path, token) in batch.paths.into_iter().zip(batch.tokens) {
            let badge = results.next().flatten();
            if let Some(entry) = self.entries.get_mut(&path)
                && matches!(entry.state,State::Reading(active) if active==token)
            {
                changed |= badge.is_some();
                entry.state = State::Ready(badge);
            }
        }
        changed
    }
}

pub(super) struct TagCache {
    rows: RefCell<Rows>,
    request: SyncSender<Batch>,
    response: Receiver<(Batch, Vec<Option<Badge>>)>,
    busy: bool,
}

impl TagCache {
    pub(super) fn new(dir: PathBuf) -> Self {
        let (request, jobs) = mpsc::sync_channel::<Batch>(1);
        let (done, response) = mpsc::sync_channel(1);
        // Dropping the window disconnects both channels. Never wait in the
        // GUI thread for an offline drive or a stalled metadata service.
        let _ = std::thread::Builder::new()
            .name("filepace-visible-tags".into())
            .spawn(move || {
                while let Ok(mut batch) = jobs.recv() {
                    // Drop the decoded catalog when scrolling stops. Stay asleep
                    // until the next request instead of polling an idle window.
                    let mut reader = BatchReader::default();
                    loop {
                        let badges = reader
                            .read(&dir, &batch.paths)
                            .ok()
                            .filter(|items| items.len() == batch.paths.len())
                            .unwrap_or_default()
                            .into_iter()
                            .map(Badge::summarize)
                            .collect();
                        if done.send((batch, badges)).is_err() {
                            return;
                        }
                        match jobs.recv_timeout(std::time::Duration::from_secs(2)) {
                            Ok(next) => batch = next,
                            Err(_) => break,
                        }
                    }
                }
            });
        Self {
            rows: RefCell::default(),
            request,
            response,
            busy: false,
        }
    }

    pub(super) fn dots(&self, path: &Path, modified: u64, p: Palette) -> Option<Div> {
        self.rows
            .borrow_mut()
            .lookup(path, modified)
            .map(|badge| badge.render(p))
    }

    pub(super) fn poll(&mut self) -> bool {
        let rows = self.rows.get_mut();
        let mut changed = false;
        if self.busy {
            match self.response.try_recv() {
                Ok((batch, result)) => {
                    changed = rows.accept(batch, result);
                    self.busy = false;
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
        if let Some(batch) = rows.batch() {
            self.busy = self.request.try_send(batch).is_ok();
        }
        changed
    }

    pub(super) fn invalidate(&mut self) {
        // Keep the monotonic token across resets. Even a new file at the same
        // path with an identical mtime cannot accept the previous response.
        self.rows.get_mut().entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn badge() -> Option<Badge> {
        Badge::summarize(Tags::from([
            ("a".to_owned(), 1),
            ("b".to_owned(), 1),
            ("c".to_owned(), 2),
            ("d".to_owned(), 3),
            ("e".to_owned(), 4),
        ]))
    }

    #[test]
    fn deduplicates_paths_and_colors_and_caches_empty_rows() {
        let mut rows = Rows::default();
        let a = Path::new("a");
        let b = Path::new("b");
        rows.lookup(a, 1);
        rows.lookup(b, 1);
        rows.lookup(a, 1);
        let batch = rows.batch().unwrap();
        assert_eq!(batch.paths, [a, b]);
        rows.lookup(a, 1);
        assert!(rows.batch().is_none());
        assert!(rows.accept(batch, vec![badge(), None]));
        let cached = rows.lookup(a, 1).unwrap();
        assert_eq!(cached.colors, [1, 2, 3]);
        assert_eq!(cached.label, "a、b、c、d、e");
        assert!(rows.lookup(b, 1).is_none());
        assert!(rows.batch().is_none());
    }

    #[test]
    fn ignores_replaced_and_invalidated_rows_and_bounds_work() {
        let mut rows = Rows::default();
        let a = Path::new("a");
        rows.lookup(a, 1);
        let stale = rows.batch().unwrap();
        rows.lookup(a, 2);
        assert!(!rows.accept(stale, vec![badge()]));
        let stale = rows.batch().unwrap();
        rows.entries.clear();
        rows.lookup(a, 2);
        let fresh = rows.batch().unwrap();
        assert!(!rows.accept(stale, vec![badge()]));
        assert!(rows.accept(fresh, vec![badge()]));
        for n in 0..CAPACITY * 2 {
            rows.lookup(Path::new(&n.to_string()), 0);
        }
        assert!(rows.entries.len() <= CAPACITY);
        let batch = rows.batch().unwrap();
        assert_eq!(batch.paths.len(), BATCH);
        assert_eq!(
            batch.paths[0],
            PathBuf::from((2 * CAPACITY - 1).to_string())
        );
    }
}
