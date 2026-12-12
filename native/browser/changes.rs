//! Apply a transaction as one mapping. In particular A ↔ B must not become
//! A → B → A. A subsequent undo, however, receives a separate mapping.
use super::*;
use crate::profile;
use filepace_engine::FileChange;

#[derive(Default)]
pub struct Changes(HashMap<PathBuf, Option<PathBuf>>);

fn path_key(path: &Path) -> std::borrow::Cow<'_, Path> {
    // The task engine resolves parents. A macOS temporary directory can be
    // opened under /var but published under /private/var after a rename.
    #[cfg(target_os = "macos")]
    for root in ["/var", "/tmp", "/etc"] {
        if let Ok(tail) = path.strip_prefix(root) {
            return Path::new("/private").join(&root[1..]).join(tail).into();
        }
    }
    #[cfg(windows)]
    {
        crate::profile::bookmark_key(path)
    }
    #[cfg(not(windows))]
    path.into()
}

impl Changes {
    pub fn new(batch: Vec<FileChange>) -> Self {
        let mut changes = Self::default();
        for change in batch {
            // A display-only lossy path cannot safely identify a selection.
            if change.from.contains(char::REPLACEMENT_CHARACTER)
                || change
                    .to
                    .as_ref()
                    .is_some_and(|p| p.contains(char::REPLACEMENT_CHARACTER))
            {
                continue;
            }
            let key = path_key(Path::new(&change.from)).into_owned();
            changes.0.insert(key, change.to.map(PathBuf::from));
        }
        changes
    }

    fn rewrite(&self, path: &mut PathBuf, selection: bool) -> bool {
        for prefix in path.ancestors() {
            let Some(new) = self.0.get(path_key(prefix).as_ref()) else {
                continue;
            };
            let Some(new) = new else {
                // Keep a removed location in history for retry, but do not
                // transfer selection to an unrelated replacement.
                return !selection;
            };
            let suffix = path.strip_prefix(prefix).unwrap();
            let mut next = new.clone();
            #[cfg(target_os = "macos")]
            if let Ok(short) = next.strip_prefix("/private")
                && ["/var", "/tmp", "/etc"]
                    .iter()
                    .any(|root| path.starts_with(root))
                && ["var", "tmp", "etc"]
                    .iter()
                    .any(|root| short.starts_with(root))
            {
                next = Path::new("/").join(short);
            }
            if !suffix.as_os_str().is_empty() {
                next.push(suffix);
            }
            *path = next;
            break;
        }
        true
    }

    fn location(&self, path: &mut PathBuf, history: &mut [PathBuf]) {
        self.rewrite(path, false);
        for position in history {
            self.rewrite(position, false);
        }
    }

    fn selection(
        &self,
        paths: &mut HashSet<PathBuf>,
        anchor: &mut Option<PathBuf>,
        lead: &mut Option<PathBuf>,
    ) {
        if !paths.is_empty() {
            *paths = paths
                .drain()
                .filter_map(|mut path| self.rewrite(&mut path, true).then_some(path))
                .collect();
        }
        for current in [anchor, lead] {
            current.take_if(|p| !self.rewrite(p, true));
        }
    }

    pub fn apply_saved(&self, window: &mut profile::Window) {
        for pane in std::iter::once(&mut window.left).chain(window.right.iter_mut()) {
            for tab in &mut pane.tabs {
                self.location(&mut tab.path, &mut tab.history);
            }
        }
    }
}

impl Browser {
    pub fn reconcile(&mut self, batches: &[Arc<Changes>]) {
        if batches.is_empty() {
            return;
        }
        for change in batches {
            for pane in &mut self.panes {
                for tab in &mut pane.tabs {
                    change.location(&mut tab.path, &mut tab.history);
                    change.selection(&mut tab.selected, &mut tab.anchor, &mut tab.lead);
                    for pos in tab.positions.values_mut() {
                        change.selection(&mut pos.selected, &mut pos.anchor, &mut pos.lead);
                    }
                }
            }
            if let Some((_, pos)) = &mut self.filter_start {
                change.selection(&mut pos.selected, &mut pos.anchor, &mut pos.lead);
            }
        }
        // Re-subscribe before pruning selection, including swaps where the
        // two path strings are unchanged but the contents have traded places.
        self.directories.invalidate_paths(batches);
        self.directories.refresh();
        self.sync();
    }
}

impl Changes {
    pub(super) fn affects(&self, path: &Path) -> bool {
        path.ancestors()
            .any(|p| self.0.contains_key(path_key(p).as_ref()))
    }
}
