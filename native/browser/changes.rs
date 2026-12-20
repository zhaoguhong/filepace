//! Apply a transaction as one mapping. In particular A ↔ B must not become
//! A → B → A. A subsequent undo, however, receives a separate mapping.
use super::*;
use crate::profile;
use filepace_engine::FileChange;

#[derive(Default)]
pub struct Changes(HashMap<PathBuf, Option<PathBuf>>);

pub(super) fn path_key(path: &Path) -> std::borrow::Cow<'_, Path> {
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

    fn rewrite_paths(&self, paths: &mut HashSet<PathBuf>) {
        if !paths.is_empty() {
            *paths = paths
                .drain()
                .filter_map(|mut path| self.rewrite(&mut path, true).then_some(path))
                .collect();
        }
    }

    fn rewrite_selection(&self, tab: &mut Tab) -> Option<Vec<PathBuf>> {
        let Some(parent) = tab.selection_parent.take().filter(|p| !self.affects(p)) else {
            self.rewrite_paths(&mut tab.selected);
            return None;
        };
        // All selected paths are direct children of an unchanged parent.
        // Only exact entries can be affected. Take every old name first so
        // a swap or a replacement is still applied as one transaction.
        let changed: Vec<_> = if cfg!(windows) || self.0.len() >= tab.selected.len() {
            // Windows folds case in the change map, but keeps the original
            // spelling in the selection. Probe once per path, never per ancestor.
            tab.selected
                .extract_if(|path| self.0.contains_key(path_key(path).as_ref()))
                .collect()
        } else {
            let root = path_key(&parent);
            self.0
                .keys()
                .filter(|key| key.parent() == Some(root.as_ref()))
                .filter_map(|key| tab.selected.take(&parent.join(key.file_name()?)))
                .collect()
        };
        let mut local = true;
        let mut renamed = (changed.len() <= 4
            && !tab.loading
            && !tab.restoring_selection()
            && !tab.unavailable
            && tab.path == parent
            && tab.search.is_empty())
        .then(Vec::new);
        for mut path in changed {
            if self.rewrite(&mut path, true) {
                local &= path.parent() == Some(&parent);
                if let Some(paths) = &mut renamed
                    && !tab.selected.contains(&path)
                {
                    paths.push(path.clone());
                }
                tab.selected.insert(path);
            }
        }
        if local {
            tab.selection_parent = Some(parent);
            renamed
        } else {
            None
        }
    }

    fn saved(&self, pos: &mut Position) {
        pos.anchor.take_if(|p| !self.rewrite(p, true));
        pos.lead.take_if(|p| !self.rewrite(p, true));
        match &mut pos.selected {
            SavedSelection::Empty => {}
            SavedSelection::Paths(paths) => self.rewrite_paths(paths),
            SavedSelection::Names { parent, .. } if !self.touches_contents(parent, false) => {}
            SavedSelection::Names { .. } => {
                let mut paths = std::mem::take(&mut pos.selected).restore();
                self.rewrite_paths(&mut paths);
                pos.selected = paths.into();
            }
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
        let mut dirty = [false; 2];
        let mut renamed = [None, None];
        for change in batches {
            for (side, pane) in self.panes.iter_mut().enumerate() {
                for (index, tab) in pane.tabs.iter_mut().enumerate() {
                    // A move can leave a selection outside its original folder
                    // until a later scan or undo. Only skip known direct children.
                    let rewrite = !tab.selected.is_empty()
                        && tab
                            .selection_parent
                            .as_ref()
                            .is_none_or(|parent| change.touches_contents(parent, false));
                    if index == pane.active {
                        dirty[side] |= rewrite
                            || tab.pending_reveal.is_some()
                            || tab.search.tag_filter().is_some()
                            || change.touches_contents(&tab.path, !tab.search.is_empty())
                            || self.columns[side * 2..side * 2 + 2].iter().any(|column| {
                                column
                                    .path
                                    .as_ref()
                                    .is_some_and(|path| change.touches_contents(path, false))
                            });
                    }
                    change.location(&mut tab.path, &mut tab.history);
                    if let Some(Ok(path)) = &mut tab.pending_reveal
                        && (!change.rewrite(path, true) || path.parent() != Some(&tab.path))
                    {
                        tab.pending_reveal = Some(Err(path.clone()));
                    }
                    if rewrite {
                        let paths = change.rewrite_selection(tab);
                        if index == pane.active && batches.len() == 1 {
                            renamed[side] = paths;
                        }
                    }
                    tab.anchor.take_if(|p| !change.rewrite(p, true));
                    tab.lead.take_if(|p| !change.rewrite(p, true));
                    for pos in tab.positions.values_mut() {
                        change.saved(pos);
                    }
                }
            }
            if let Some((_, pos)) = &mut self.filter_start {
                change.saved(pos);
            }
        }
        // Re-subscribe before pruning selection, including swaps where the
        // two path strings are unchanged but the contents have traded places.
        self.directories.invalidate_paths(batches);
        dirty[1] &= self.split;
        self.sync_sides(dirty, renamed);
    }
}

impl Changes {
    pub(super) fn touches_contents(&self, path: &Path, recursive: bool) -> bool {
        let root = path_key(path);
        let includes = |item: &Path| {
            if root.starts_with(item) {
                return true;
            }
            if recursive {
                item.starts_with(root.as_ref())
            } else {
                item.parent() == Some(root.as_ref())
            }
        };
        // A lossy or unrecognized change has no usable scope.
        self.0.is_empty()
            || self.0.iter().any(|(from, to)| {
                includes(from) || to.as_deref().is_some_and(|p| includes(&path_key(p)))
            })
    }

    pub(super) fn affects(&self, path: &Path) -> bool {
        path.ancestors()
            .any(|p| self.0.contains_key(path_key(p).as_ref()))
    }
}
