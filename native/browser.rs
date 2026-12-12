//! Window-local browsing. Only the visible panes subscribe to filesystem work.
//! Rows are shared, while each tab owns its selection and navigation history.
mod category;
mod changes;
mod columns;
mod listing;
mod search;
#[cfg(test)]
mod tests;

pub use changes::Changes;
pub use listing::Entry;
use listing::{DirectoryCache, Query};
pub use search::{CATEGORIES, Search, SearchFields};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    #[default]
    List,
    Grid,
    Columns,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Name,
    Size,
    Modified,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GridSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Default, Clone)]
struct Position {
    filter: String,
    search: Search,
    selected: HashSet<PathBuf>,
    anchor: Option<PathBuf>,
    lead: Option<PathBuf>,
    scroll: f32,
}

#[derive(Clone)]
pub struct Tab {
    pub path: PathBuf,
    pub history: Vec<PathBuf>,
    pub index: usize,
    pub filter: String,
    pub search: Search,
    pub view: Option<View>,
    pub grid_size: GridSize,
    pub sort: Sort,
    pub descending: bool,
    pub selected: HashSet<PathBuf>,
    pub scroll: f32,
    pub loading: bool,
    pub select_after_load: bool,
    pub unavailable: bool,
    pub used_index: bool,
    pub error: Option<String>,
    anchor: Option<PathBuf>,
    lead: Option<PathBuf>,
    lead_index: Option<usize>,
    positions: HashMap<usize, Position>,
}

impl Tab {
    pub fn new(path: PathBuf) -> Self {
        Self {
            history: vec![path.clone()],
            path,
            index: 0,
            filter: String::new(),
            search: Search::default(),
            view: None,
            grid_size: GridSize::default(),
            sort: Sort::Name,
            descending: false,
            selected: HashSet::new(),
            scroll: 0.0,
            loading: false,
            select_after_load: false,
            unavailable: false,
            used_index: false,
            error: None,
            anchor: None,
            lead: None,
            lead_index: None,
            positions: HashMap::new(),
        }
    }

    fn travel(&mut self, target: usize) {
        self.select_after_load = false;
        let next = self.positions.remove(&target).unwrap_or_default();
        let here = Position {
            filter: std::mem::replace(&mut self.filter, next.filter),
            search: std::mem::replace(&mut self.search, next.search),
            selected: std::mem::replace(&mut self.selected, next.selected),
            anchor: std::mem::replace(&mut self.anchor, next.anchor),
            lead: std::mem::replace(&mut self.lead, next.lead),
            scroll: std::mem::replace(&mut self.scroll, next.scroll),
        };
        self.positions.insert(self.index, here);
        self.index = target;
        self.path.clone_from(&self.history[target]);
    }

    fn clear_selection(&mut self) {
        self.select_after_load = false;
        self.selected.clear();
        self.anchor = None;
        self.lead = None;
        self.lead_index = None;
    }

    fn select_rows(&mut self, rows: &[Arc<Entry>]) {
        self.selected = rows.iter().map(|row| row.path.clone()).collect();
        self.anchor = rows.first().map(|row| row.path.clone());
        self.lead = rows.last().map(|row| row.path.clone());
        self.lead_index = rows.len().checked_sub(1);
    }

    pub fn search_text(&self) -> &str {
        &self.search.fields().query
    }

    fn query(&self, hidden: bool) -> Query {
        Query::new(&self.path, &self.search, hidden)
    }
}

pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

impl Pane {
    pub fn new(path: PathBuf) -> Self {
        Self {
            tabs: vec![Tab::new(path)],
            active: 0,
        }
    }
}

pub struct Browser {
    pub panes: [Pane; 2],
    pub active_pane: usize,
    pub split: bool,
    pub show_hidden: bool,
    directories: DirectoryCache,
    columns: [columns::FolderColumn; 4],
    rows: [Vec<Arc<Entry>>; 2],
    filter_start: Option<(usize, Position)>,
}

impl Browser {
    #[cfg(test)]
    pub fn new(home: PathBuf) -> Self {
        Self::restore([Pane::new(home.clone()), Pane::new(home)], 0, false)
    }

    pub fn restore(mut panes: [Pane; 2], active_pane: usize, split: bool) -> Self {
        for pane in &mut panes {
            if pane.tabs.is_empty() {
                *pane = Pane::new(dirs::home_dir().unwrap_or_default());
            }
            pane.active = pane.active.min(pane.tabs.len() - 1);
            for tab in &mut pane.tabs {
                if tab.history.get(tab.index) != Some(&tab.path) {
                    tab.history = vec![tab.path.clone()];
                    tab.index = 0;
                }
            }
        }
        let mut browser = Self {
            panes,
            active_pane: active_pane.min(usize::from(split)),
            split,
            show_hidden: false,
            directories: DirectoryCache::new(),
            columns: Default::default(),
            rows: Default::default(),
            filter_start: None,
        };
        browser.sync();
        browser
    }

    pub fn tab(&self, side: usize) -> &Tab {
        let pane = &self.panes[side];
        &pane.tabs[pane.active]
    }

    pub fn tab_mut(&mut self, side: usize) -> &mut Tab {
        let pane = &mut self.panes[side];
        &mut pane.tabs[pane.active]
    }

    pub fn events(&self) -> async_channel::Receiver<()> {
        self.directories.events.clone()
    }

    pub fn entries(&self, side: usize) -> &[Arc<Entry>] {
        &self.rows[side]
    }

    fn visible(&self) -> std::ops::RangeInclusive<usize> {
        0..=usize::from(self.split)
    }

    fn sync(&mut self) {
        // Re-evaluate auxiliary columns on the next frame, keeping any
        // worker promoted from a child column to a main pane.
        self.columns = Default::default();
        let queries = self
            .visible()
            .map(|side| self.tab(side).query(self.show_hidden))
            .collect();
        self.directories.subscribe(queries);
        if !self.split {
            self.rows[1] = Vec::new();
        }
        for side in self.visible() {
            self.update_rows(side);
        }
    }

    fn update_rows(&mut self, side: usize) {
        let pane = &mut self.panes[side];
        let tab = &mut pane.tabs[pane.active];
        let Some(listing) = self.directories.get(&tab.query(self.show_hidden)) else {
            return;
        };
        tab.loading = listing.loading();
        tab.unavailable = listing.failed;
        tab.used_index = listing.used_index;
        tab.error.clone_from(&listing.error);
        let filter = tab.filter.trim().to_lowercase();
        let rows = &mut self.rows[side];
        rows.clear();
        rows.extend(
            listing
                .rows
                .iter()
                .filter(|row| (self.show_hidden || !row.hidden) && row.matches(&filter))
                .cloned(),
        );
        // The scanner already supplies natural name order with folders first.
        match tab.sort {
            Sort::Name => {
                if tab.descending {
                    let folders = rows.partition_point(|row| row.is_dir);
                    rows[..folders].reverse();
                    rows[folders..].reverse();
                }
            }
            key => rows.sort_by_key(|row| {
                let value = if key == Sort::Size {
                    row.size
                } else {
                    row.modified
                };
                (!row.is_dir, if tab.descending { !value } else { value })
            }),
        }
        // A selection may refer to a row in a batch that has not arrived yet.
        // Prune it only after the final successful snapshot.
        if !tab.loading && tab.select_after_load {
            tab.select_after_load = false;
            if tab.error.is_none() {
                tab.select_rows(rows);
                // The new selection already covers these exact rows and
                // records the lead index. Avoid hashing every path twice.
                return;
            }
        }
        if !tab.loading && !tab.selected.is_empty() {
            let found: HashSet<_> = rows
                .iter()
                .filter(|entry| tab.selected.contains(&entry.path))
                .map(|entry| entry.path.as_path())
                .collect();
            tab.selected.retain(|path| found.contains(path.as_path()));
            tab.anchor.take_if(|path| !tab.selected.contains(path));
            tab.lead.take_if(|path| !tab.selected.contains(path));
        }
        // Resolve a path only when the projection changes. Repeated arrow
        // presses in a large folder can then advance by index in constant time.
        tab.lead_index = tab
            .lead
            .as_ref()
            .and_then(|path| rows.iter().position(|row| row.path == *path));
    }

    /// Drain ready batches and directory notifications without waiting on I/O.
    pub fn poll(&mut self) -> bool {
        let changed = self.directories.poll();
        if changed.is_empty() {
            return false;
        }
        self.refresh_columns(Some(&changed));
        for side in self.visible() {
            if changed.contains(&self.tab(side).query(self.show_hidden)) {
                self.update_rows(side);
            }
        }
        true
    }

    pub fn refresh(&mut self) {
        self.directories.refresh();
        self.refresh_columns(None);
        for side in self.visible() {
            self.update_rows(side);
        }
    }

    pub fn focus(&mut self, side: usize) {
        if self.visible().contains(&side) {
            self.active_pane = side;
        }
    }

    pub fn toggle_split(&mut self) {
        if self.split {
            // Merging preserves every tab, including the one that had focus.
            let [left, right] = &mut self.panes;
            if self.active_pane == 1 {
                left.active = left.tabs.len() + right.active;
            }
            left.tabs.append(&mut right.tabs);
            *right = Pane::new(left.tabs[left.active].path.clone());
        } else {
            self.panes[1] = Pane::new(self.tab(0).path.clone());
        }
        self.active_pane = 0;
        self.split = !self.split;
        self.sync();
    }

    pub fn new_tab(&mut self, side: usize, path: PathBuf) {
        let pane = &mut self.panes[side];
        pane.tabs.push(Tab::new(path));
        let index = pane.tabs.len() - 1;
        self.activate_tab(side, index);
    }

    pub fn activate_tab(&mut self, side: usize, index: usize) {
        if index < self.panes[side].tabs.len() {
            self.focus(side);
            self.panes[side].active = index;
            self.sync();
        }
    }

    pub fn close_tab(&mut self, side: usize, index: usize) {
        let pane = &mut self.panes[side];
        if index >= pane.tabs.len() {
            return;
        }
        if pane.tabs.len() == 1 {
            if self.split {
                if side == 0 {
                    self.panes.swap(0, 1);
                }
                self.panes[1] = Pane::new(self.tab(0).path.clone());
                self.split = false;
                self.active_pane = 0;
                self.sync();
            }
            return;
        }
        pane.tabs.remove(index);
        if pane.active > index || pane.active == pane.tabs.len() {
            pane.active -= 1;
        }
        self.sync();
    }

    pub fn go(&mut self, side: usize, path: PathBuf) {
        self.focus(side);
        if path == Path::new("..") {
            self.up(side);
            return;
        }
        let tab = self.tab_mut(side);
        let path = if path.is_absolute() {
            path
        } else if let Ok(rest) = path.strip_prefix("~") {
            dirs::home_dir()
                .unwrap_or_else(|| tab.path.clone())
                .join(rest)
        } else {
            tab.path.join(path)
        };
        if path == tab.path && tab.search.is_empty() {
            self.refresh();
            return;
        }
        tab.positions.retain(|index, _| *index < tab.index);
        tab.history.truncate(tab.index + 1);
        tab.history.push(path);
        tab.travel(tab.index + 1);
        self.sync();
    }

    pub fn back(&mut self, side: usize) {
        let tab = self.tab_mut(side);
        if tab.index > 0 {
            tab.travel(tab.index - 1);
            self.sync();
        }
    }

    pub fn forward(&mut self, side: usize) {
        let tab = self.tab_mut(side);
        if tab.index + 1 < tab.history.len() {
            tab.travel(tab.index + 1);
            self.sync();
        }
    }

    pub fn up(&mut self, side: usize) {
        if let Some(parent) = self.tab(side).path.parent() {
            self.go(side, parent.to_owned());
        }
    }

    pub fn begin_filter(&mut self, side: usize, scroll: f32) {
        let tab = self.tab(side);
        self.filter_start = Some((
            side,
            Position {
                filter: tab.filter.clone(),
                selected: tab.selected.clone(),
                anchor: tab.anchor.clone(),
                lead: tab.lead.clone(),
                scroll,
                ..Default::default()
            },
        ));
    }

    pub fn commit_filter(&mut self) {
        self.filter_start = None;
    }

    pub fn cancel_filter(&mut self) -> Option<(usize, f32)> {
        let (side, start) = self.filter_start.take()?;
        let tab = self.tab_mut(side);
        tab.filter = start.filter;
        tab.selected = start.selected;
        tab.anchor = start.anchor;
        tab.lead = start.lead;
        tab.scroll = start.scroll;
        self.update_rows(side);
        Some((side, start.scroll))
    }

    pub fn set_filter(&mut self, side: usize, filter: String) {
        let tab = self.tab_mut(side);
        if tab.filter == filter {
            return;
        }
        let needle = filter.trim().to_lowercase();
        let narrowing = needle.contains(&tab.filter.trim().to_lowercase());
        tab.filter = filter;
        tab.scroll = 0.0;
        tab.clear_selection();
        if narrowing {
            // Reuse the already sorted subset on each additional keystroke.
            self.rows[side].retain(|row| row.matches(&needle));
        } else {
            self.update_rows(side);
        }
    }

    pub fn search(&mut self, side: usize, search: String) {
        self.search_with(side, Search::plain(search));
    }

    pub fn search_with(&mut self, side: usize, search: Search) {
        let hidden = self.show_hidden;
        let tab = self.tab_mut(side);
        tab.search = search;
        tab.filter.clear();
        tab.clear_selection();
        tab.scroll = 0.0;
        // Subdirectory changes are not covered by the folder watcher.
        // An explicit submission must re-run an existing query, even if the
        // other pane still holds that subscription. New queries start in sync.
        if !tab.search.is_empty() {
            let query = tab.query(hidden);
            self.directories.refresh_existing(&query);
        }
        self.sync();
    }

    pub fn change_search(&mut self, side: usize, exhaustive: bool) {
        let filter = self.tab(side).filter.clone();
        let mut search = Search::default();
        if exhaustive {
            search = self.tab(side).search.clone();
            if search.is_empty() || search.tag_filter().is_some() {
                return;
            }
            search.use_full_scan();
        }
        self.search_with(side, search);
        self.set_filter(side, filter);
    }

    pub fn sort_by(&mut self, side: usize, sort: Sort) {
        let tab = self.tab_mut(side);
        tab.descending = tab.sort == sort && !tab.descending;
        tab.sort = sort;
        tab.scroll = 0.0;
        self.update_rows(side);
    }

    pub fn set_hidden(&mut self, value: bool) {
        if self.show_hidden != value {
            self.show_hidden = value;
            self.sync();
        }
    }

    pub fn select(&mut self, side: usize, index: usize, extend: bool, toggle: bool) {
        self.focus(side);
        let rows = &self.rows[side];
        let Some(row) = rows.get(index) else { return };
        let pane = &mut self.panes[side];
        let tab = &mut pane.tabs[pane.active];
        tab.select_after_load = false;
        let path = &row.path;
        if extend
            && let Some(anchor) = tab
                .anchor
                .as_ref()
                .and_then(|anchor| rows.iter().position(|row| row.path == *anchor))
        {
            if !toggle {
                tab.selected.clear();
            }
            tab.selected.extend(
                rows[anchor.min(index)..=anchor.max(index)]
                    .iter()
                    .map(|row| row.path.clone()),
            );
        } else {
            if !toggle {
                tab.selected.clear();
            }
            if !toggle || !tab.selected.remove(path) {
                tab.selected.insert(path.clone());
            }
            tab.anchor = Some(path.clone());
        }
        tab.lead = Some(path.clone());
        tab.lead_index = Some(index);
    }

    pub fn select_all(&mut self, side: usize) {
        let pane = &mut self.panes[side];
        let tab = &mut pane.tabs[pane.active];
        if tab.loading {
            // A pending select-all has no actionable paths. Never extend an
            // already submitted file operation as new batches arrive.
            tab.clear_selection();
            tab.select_after_load = true;
        } else {
            tab.select_rows(&self.rows[side]);
        }
    }

    pub fn clear_selection(&mut self, side: usize) {
        self.tab_mut(side).clear_selection();
    }

    pub fn lead(&self, side: usize) -> Option<usize> {
        self.tab(side).lead_index
    }

    pub fn step(&mut self, side: usize, delta: isize, extend: bool) -> Option<usize> {
        let last = self.rows[side].len().checked_sub(1)?;
        let index = match self.lead(side) {
            Some(i) => i.saturating_add_signed(delta).min(last),
            None if delta < 0 => last,
            None => 0,
        };
        self.select(side, index, extend, false);
        Some(index)
    }

    /// Keep visual order and restrict actions to the visible selection, even
    /// during an incremental read with a partially restored selection.
    fn map_selected<T>(&self, side: usize, f: impl Fn(&Entry) -> T) -> Vec<T> {
        let selected = &self.tab(side).selected;
        if selected.is_empty() {
            return Vec::new();
        }
        if selected.len() == 1
            && let Some(index) = self.lead(side)
            && let Some(row) = self.rows[side].get(index)
            && selected.contains(&row.path)
        {
            return vec![f(row)];
        }
        self.rows[side]
            .iter()
            .filter(|row| selected.contains(&row.path))
            .map(|row| f(row))
            .collect()
    }

    pub fn selected_items(&self, side: usize) -> Vec<(PathBuf, bool)> {
        self.map_selected(side, |row| (row.path.clone(), row.is_dir))
    }

    pub fn selected_paths(&self, side: usize) -> Vec<PathBuf> {
        self.map_selected(side, |row| row.path.clone())
    }

    /// Freeze the source list once when the drag begins. The source itself
    /// must still be visible if a refresh or a filter ran after mouse-down.
    pub fn drag_items(&self, side: usize, source: &Path) -> Vec<(PathBuf, bool)> {
        let payload = |row: &Entry| (row.path.clone(), row.is_dir);
        if self.tab(side).selected.contains(source) {
            let items = self.map_selected(side, payload);
            if items.iter().any(|(path, _)| path == source) {
                items
            } else {
                Vec::new()
            }
        } else {
            self.rows[side]
                .iter()
                .find(|row| row.path == source)
                .map(|row| payload(row))
                .into_iter()
                .collect()
        }
    }
}
