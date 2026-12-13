//! Side columns are projections of existing directory subscriptions. They
//! have no selection, history or independent write operations.
use super::*;

#[derive(Default)]
pub struct FolderColumn {
    pub path: Option<PathBuf>,
    pub entries: Vec<Arc<Entry>>,
    pub loading: bool,
    pub error: Option<String>,
}

impl FolderColumn {
    fn query(&self) -> Option<Query> {
        self.path
            .as_deref()
            .map(|p| Query::new(p, &Search::default(), false))
    }
}

impl Browser {
    pub fn single_entry(&self, side: usize) -> Option<&Arc<Entry>> {
        let tab = self.tab(side);
        if tab.selected.len() != 1 || tab.select_after_load {
            return None;
        }
        let current = tab.lead_index.and_then(|i| self.rows[side].get(i));
        current
            .filter(|entry| tab.selected.contains(&entry.path))
            .or_else(|| {
                self.rows[side]
                    .iter()
                    .find(|entry| tab.selected.contains(&entry.path))
            })
    }

    pub fn column(&self, slot: usize) -> &FolderColumn {
        &self.columns[slot]
    }

    pub fn set_columns(&mut self, paths: [Option<PathBuf>; 4]) {
        let changed = std::array::from_fn::<_, 4, _>(|i| paths[i] != self.columns[i].path);
        if !changed.contains(&true) {
            return;
        }
        for (i, path) in paths.into_iter().enumerate() {
            if changed[i] {
                self.columns[i] = FolderColumn {
                    path,
                    ..Default::default()
                };
            }
        }
        self.subscribe();
        for (slot, changed) in changed.into_iter().enumerate() {
            if changed {
                self.update_column(slot);
            }
        }
    }

    pub(super) fn subscribe(&mut self) {
        let queries = self
            .visible()
            .map(|side| self.tab(side).query(self.show_hidden))
            .chain(self.columns.iter().filter_map(FolderColumn::query))
            .collect();
        self.directories.subscribe(queries);
    }

    fn update_column(&mut self, slot: usize) {
        let column = &mut self.columns[slot];
        let Some(query) = column.query() else {
            return;
        };
        let Some(listing) = self.directories.get(&query) else {
            return;
        };
        column.loading = listing.loading();
        column.error.clone_from(&listing.error);
        column.entries.clear();
        let directories_only = slot.is_multiple_of(2);
        column.entries.extend(
            listing
                .rows
                .iter()
                .filter(|entry| {
                    (!directories_only || entry.navigable()) && (self.show_hidden || !entry.hidden)
                })
                .cloned(),
        );
    }

    pub(super) fn refresh_columns(&mut self, changed: Option<&[Query]>) {
        for slot in 0..self.columns.len() {
            if let Some(query) = self.columns[slot].query()
                && changed.is_none_or(|queries| queries.contains(&query))
            {
                self.update_column(slot);
            }
        }
    }
}
