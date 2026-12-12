//! Windows can refuse to rename an ancestor of an open directory handle,
//! even when ReadDirectoryChangesW shares the watched directory for deletion.
//! Release only Filepace's affected watches before the final identity checks.
use crate::fs_safety::protected_path_key;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

type Toggle = dyn Fn(bool) + Send + Sync;
type Watch = (PathBuf, Weak<Toggle>);
static WATCHES: Mutex<Vec<Watch>> = Mutex::new(Vec::new());

/// The listing owns the returned callback. The registry never keeps a directory
/// handle alive after its listing goes away.
pub fn register(path: &Path, toggle: impl Fn(bool) + Send + Sync + 'static) -> Arc<Toggle> {
    let toggle: Arc<Toggle> = Arc::new(toggle);
    let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let mut watches = WATCHES.lock().unwrap();
    watches.retain(|(_, callback)| callback.strong_count() != 0);
    watches.push((protected_path_key(&path), Arc::downgrade(&toggle)));
    toggle
}

pub(crate) struct Paused(Vec<Arc<Toggle>>);

pub(crate) fn pause(path: &Path) -> Paused {
    let key = protected_path_key(path);
    let callbacks: Vec<_> = WATCHES
        .lock()
        .unwrap()
        .iter()
        .filter(|(dir, _)| dir.starts_with(&key))
        .filter_map(|(_, callback)| callback.upgrade())
        .collect();
    for callback in &callbacks {
        callback(false);
    }
    Paused(callbacks)
}

impl Drop for Paused {
    fn drop(&mut self) {
        for callback in &self.0 {
            callback(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_watches_under_the_source_are_paused_then_restored() {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let source = root.join("source");
        let child = source.join("child");
        let sibling = root.join("source-other");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::create_dir(&sibling).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let observe = |path: &Path, label| {
            let events = events.clone();
            register(path, move |active| {
                events.lock().unwrap().push((label, active))
            })
        };
        let _sibling = observe(&sibling, "sibling");
        let _first = observe(&child, "first");
        let _second = observe(&child, "second");
        drop(observe(&child, "closed"));
        let paused = pause(&source);
        assert_eq!(
            *events.lock().unwrap(),
            [("first", false), ("second", false)]
        );
        drop(paused);
        assert_eq!(
            *events.lock().unwrap(),
            [
                ("first", false),
                ("second", false),
                ("first", true),
                ("second", true)
            ]
        );
    }
}
