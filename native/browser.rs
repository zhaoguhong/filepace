//! Window-local browsing. Only the visible panes subscribe to filesystem work.
//! Rows are shared, while each tab owns its selection and navigation history.
mod category;
mod changes;
mod columns;
mod listing;
mod saved_selection;
mod search;
use saved_selection::SavedSelection;
#[cfg(test)]
mod tests;

pub use changes::Changes;
use listing::{DirectoryCache, Query};
pub use listing::{Entry, TreeCache};
pub use search::{CATEGORIES, Search, SearchFields};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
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
    selected: SavedSelection,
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
    // User gestures can change the selection without rebuilding the rows.
    // Interpret this counter only together with Browser::row_version.
    selection_version: u64,
    // Bounds in this projection, possibly with holes after a toggle or a
    // grid selection. The path set is authoritative. None means scan all.
    selection_span: Option<Range<usize>>,
    pub scroll: f32,
    pub loading: bool,
    pub select_after_load: bool,
    pub output_task: Option<String>,
    // Paths from a previous visit can arrive in later batches.
    missing_selection: usize,
    pending_reveal: Option<Result<PathBuf, PathBuf>>,
    pub unavailable: bool,
    pub used_index: bool,
    pub watching: bool,
    pub error: Option<String>,
    anchor: Option<PathBuf>,
    lead: Option<PathBuf>,
    anchor_index: Option<usize>,
    lead_index: Option<usize>,
    // Only set for selections known to consist entirely of direct children.
    selection_parent: Option<PathBuf>,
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
            selection_version: 0,
            selection_span: None,
            scroll: 0.0,
            loading: false,
            select_after_load: false,
            output_task: None,
            missing_selection: 0,
            pending_reveal: None,
            unavailable: false,
            used_index: false,
            watching: true,
            error: None,
            anchor: None,
            lead: None,
            anchor_index: None,
            lead_index: None,
            selection_parent: None,
            positions: HashMap::new(),
        }
    }

    fn travel(&mut self, target: usize) {
        self.output_task = None;
        self.pending_reveal = None;
        self.select_after_load = false;
        self.selection_parent = None;
        let next = self.positions.remove(&target).unwrap_or_default();
        let here = Position {
            filter: std::mem::replace(&mut self.filter, next.filter),
            search: std::mem::replace(&mut self.search, next.search),
            selected: std::mem::replace(&mut self.selected, next.selected.restore()).into(),
            anchor: std::mem::replace(&mut self.anchor, next.anchor),
            lead: std::mem::replace(&mut self.lead, next.lead),
            scroll: std::mem::replace(&mut self.scroll, next.scroll),
        };
        self.positions.insert(self.index, here);
        self.index = target;
        self.path.clone_from(&self.history[target]);
    }

    pub fn restoring_selection(&self) -> bool {
        self.missing_selection != 0
    }

    pub fn selection_message(&self) -> String {
        format!(
            "正在恢复选区 · 已找到 {} / {} 项",
            self.selected.len().saturating_sub(self.missing_selection),
            self.selected.len()
        )
    }

    fn clear_paths(&mut self) {
        self.selection_parent = None;
        self.selection_span = None;
        if self.selected.capacity() > 4096 {
            self.selected = HashSet::new();
        } else {
            self.selected.clear();
        }
    }

    fn edit_selection(&mut self) {
        self.selection_version = self.selection_version.wrapping_add(1);
        self.output_task = None;
        self.pending_reveal = None;
        self.select_after_load = false;
    }

    fn clear_selection(&mut self) {
        self.missing_selection = 0;
        self.edit_selection();
        self.clear_paths();
        self.anchor_index = None;
        self.anchor = None;
        self.lead = None;
        self.lead_index = None;
    }

    fn select_rows(&mut self, rows: &[Arc<Entry>]) {
        self.edit_selection();
        self.selection_span = Some(0..rows.len());
        self.missing_selection = 0;
        self.selected = rows.iter().map(|row| row.path.clone()).collect();
        self.selection_parent = self.search.is_empty().then(|| self.path.clone());
        self.anchor_index = (!rows.is_empty()).then_some(0);
        self.anchor = rows.first().map(|row| row.path.clone());
        self.lead = rows.last().map(|row| row.path.clone());
        self.lead_index = rows.len().checked_sub(1);
    }

    // Call before adding paths. An existing selection without known bounds
    // (e.g. restored after sorting) must continue to scan the entire list.
    fn include_rows(&mut self, added: Range<usize>) {
        if self.selected.is_empty() {
            self.selection_span = Some(added);
        } else if let Some(span) = &mut self.selection_span {
            span.start = span.start.min(added.start);
            span.end = span.end.max(added.end);
        }
    }

    fn resize_range(&mut self, rows: &[Arc<Entry>], index: usize) -> bool {
        let (Some(anchor), Some(lead)) = (self.anchor_index, self.lead_index) else {
            return false;
        };
        let old = anchor.min(lead)..anchor.max(lead) + 1;
        if self.selection_span.as_ref() != Some(&old) || self.selected.len() != old.len() {
            return false;
        }
        let new = anchor.min(index)..anchor.max(index) + 1;
        if new.len() < old.len() / 2 {
            return false; // Rebuild a small selection and release the large allocation.
        }
        // Both ranges include the anchor, even when Shift crosses it.
        for i in (old.start..new.start).chain(new.end..old.end) {
            self.selected.remove(&rows[i].path);
        }
        for i in (new.start..old.start).chain(old.end..new.end) {
            self.selected.insert(rows[i].path.clone());
        }
        self.selection_span = Some(new);
        true
    }

    // A watcher can add or remove a run of entries anywhere in a sorted
    // folder. Check both sides of the edit before changing a single path.
    fn keep_snapshot_selection(&mut self, old: &[Arc<Entry>], new: &[Arc<Entry>]) -> bool {
        let same_path =
            |(a, b): (&Arc<Entry>, &Arc<Entry>)| a.path.as_os_str() == b.path.as_os_str();
        if old.len() == new.len() {
            return old.iter().zip(new).all(same_path);
        }
        if self.loading || self.error.is_some() {
            return false;
        }
        let start = old
            .iter()
            .zip(new)
            .take_while(|pair| same_path(*pair))
            .count();
        let tail = old.len().min(new.len()) - start;
        let before = old.len() - tail;
        let after = new.len() - tail;
        if !old[before..].iter().zip(&new[after..]).all(same_path) {
            return false;
        }
        for row in &old[start..before] {
            self.selected.remove(&row.path);
        }
        let shift = |path: &mut Option<PathBuf>, index: &mut Option<usize>| {
            path.take_if(|p| !self.selected.contains(p));
            if path.is_none() {
                *index = None;
            } else if let Some(i) = index
                && *i >= before
            {
                *i = *i - before + after;
            }
        };
        shift(&mut self.anchor, &mut self.anchor_index);
        shift(&mut self.lead, &mut self.lead_index);
        true
    }

    fn resolve_endpoints(&mut self, rows: &[Arc<Entry>]) {
        let resolve = |path: &Option<PathBuf>, index: Option<usize>| {
            let path = path.as_ref()?;
            index
                .filter(|&i| rows.get(i).is_some_and(|row| row.path == *path))
                .or_else(|| rows.iter().position(|row| row.path == *path))
        };
        self.lead_index = resolve(&self.lead, self.lead_index);
        self.anchor_index = if self.anchor == self.lead {
            self.lead_index
        } else {
            resolve(&self.anchor, self.anchor_index)
        };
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
    row_versions: [u64; 2],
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
            row_versions: [0; 2],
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

    #[cfg(feature = "ui-smoke")]
    pub fn demo_cloud(&mut self, enabled: bool) {
        use crate::cloud::State;
        for (row, state) in self.rows[0]
            .iter_mut()
            .filter(|e| !e.is_dir)
            .zip([State::OnlineOnly, State::Downloading])
        {
            Arc::make_mut(row).cloud = enabled.then_some(state);
        }
    }

    pub fn entries(&self, side: usize) -> &[Arc<Entry>] {
        &self.rows[side]
    }

    // A marquee is expressed in row indices. Discard it if the directory
    // watcher, filtering or navigation rebuilt the projection mid-gesture.
    pub fn row_version(&self, side: usize) -> u64 {
        self.row_versions[side]
    }

    pub fn selection_version(&self, side: usize) -> u64 {
        self.tab(side).selection_version
    }

    fn invalidate_rows(&mut self, side: usize) {
        use std::sync::atomic::{AtomicU64, Ordering};
        // A reviewed file list can outlive the pane or even its Browser when
        // a workspace is restored. Never reuse another projection's version.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.row_versions[side] = NEXT.fetch_add(1, Ordering::Relaxed);
        self.tab_mut(side).selection_span = None;
    }

    fn visible(&self) -> std::ops::RangeInclusive<usize> {
        0..=usize::from(self.split)
    }

    fn sync_side(&mut self, side: usize) {
        self.sync_sides([side == 0, side == 1], [None, None]);
    }

    fn sync_sides(&mut self, dirty: [bool; 2], renamed: [Option<Vec<PathBuf>>; 2]) {
        if !dirty.contains(&true) {
            return;
        }
        for (side, &changed) in dirty.iter().enumerate() {
            if changed {
                self.columns[side * 2] = Default::default();
                self.columns[side * 2 + 1] = Default::default();
            }
        }
        self.subscribe();
        for (side, paths) in renamed.into_iter().enumerate() {
            if !dirty[side] {
                continue;
            }
            // A refresh keeps the old projection until polling delivers new
            // rows. Only the rewritten paths may be missing in the meantime.
            if let Some(paths) = paths
                && self
                    .directories
                    .get(&self.tab(side).query(self.show_hidden))
                    .is_some_and(|l| l.loading())
            {
                self.invalidate_rows(side);
                let pane = &mut self.panes[side];
                let tab = &mut pane.tabs[pane.active];
                let rows = &self.rows[side];
                tab.loading = true;
                tab.error = None;
                // Require the exact spelling while the old entries are
                // displayed. The completed scan resolves path aliases.
                tab.missing_selection = paths
                    .iter()
                    .filter(|path| {
                        !rows
                            .iter()
                            .any(|row| row.path.as_os_str() == path.as_os_str())
                    })
                    .count();
                tab.resolve_endpoints(rows);
            } else {
                self.update_rows(side);
            }
        }
    }

    fn sync(&mut self) {
        // Re-evaluate auxiliary columns on the next frame, keeping any
        // worker promoted from a child column to a main pane.
        self.columns = Default::default();
        self.subscribe();
        if !self.split {
            self.rows[1] = Vec::new();
        }
        for side in self.visible() {
            self.update_rows(side);
        }
    }

    fn update_rows(&mut self, side: usize) {
        self.project(side, false);
    }

    fn project(&mut self, side: usize, snapshot_only: bool) {
        self.invalidate_rows(side);
        let pane = &mut self.panes[side];
        let tab = &mut pane.tabs[pane.active];
        let Some(listing) = self.directories.get(&tab.query(self.show_hidden)) else {
            return;
        };
        tab.loading = listing.loading();
        tab.unavailable = listing.failed;
        tab.used_index = listing.used_index;
        tab.watching = listing.watching;
        tab.error.clone_from(&listing.error);
        let filter = tab.filter.trim().to_lowercase();
        let rows = &mut self.rows[side];
        // A watcher refresh can replace every Entry (including its metadata)
        // without changing a single visible path. Keep the validated selection.
        let previous = if snapshot_only
            && !tab.restoring_selection()
            && !tab.select_after_load
            && !tab.selected.is_empty()
        {
            Some(std::mem::take(rows))
        } else {
            rows.clear();
            None
        };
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
        if let Some(previous) = previous
            && tab.keep_snapshot_selection(&previous, rows)
        {
            return;
        }
        // A selection may refer to a row in a batch that has not arrived yet.
        // Prune it only after the final successful snapshot.
        tab.missing_selection = 0;
        if tab.loading && !tab.selected.is_empty() {
            let visible = rows
                .iter()
                .filter(|row| tab.selected.contains(&row.path))
                .count();
            tab.missing_selection = tab.selected.len().saturating_sub(visible);
        }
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
            tab.selection_parent = tab.search.is_empty().then(|| tab.path.clone());
            tab.anchor.take_if(|path| !tab.selected.contains(path));
            tab.lead.take_if(|path| !tab.selected.contains(path));
        }
        tab.resolve_endpoints(rows);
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
                self.project(side, true);
            }
        }
        true
    }

    pub fn refresh(&mut self) {
        self.directories.refresh();
        self.mark_refresh(None);
    }

    pub fn refresh_destinations(&mut self, folders: &[&Path]) {
        let changed = self.directories.refresh_destinations(folders);
        self.mark_refresh(Some(&changed));
    }

    fn mark_refresh(&mut self, changed: Option<&[Query]>) {
        self.refresh_columns(changed);
        for side in self.visible() {
            let query = self.tab(side).query(self.show_hidden);
            if changed.is_some_and(|queries| !queries.contains(&query)) {
                continue;
            }
            if self
                .directories
                .get(&query)
                .is_some_and(|listing| listing.loading())
            {
                self.invalidate_rows(side);
                let tab = self.tab_mut(side);
                tab.loading = true;
                tab.error = None;
            } else {
                self.update_rows(side);
            }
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

    pub fn background_tab(&mut self, side: usize, path: PathBuf) -> usize {
        let pane = &mut self.panes[side];
        pane.tabs.push(Tab::new(path));
        pane.tabs.len() - 1
    }

    pub fn new_tab(&mut self, side: usize, path: PathBuf) {
        let index = self.background_tab(side, path);
        self.activate_tab(side, index);
    }

    pub fn activate_tab(&mut self, side: usize, index: usize) {
        if index < self.panes[side].tabs.len() {
            self.focus(side);
            self.panes[side].active = index;
            self.sync_side(side);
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
        self.sync_side(side);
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
        self.sync_side(side);
    }

    pub fn back(&mut self, side: usize) {
        let tab = self.tab_mut(side);
        if tab.index > 0 {
            tab.travel(tab.index - 1);
            self.sync_side(side);
        }
    }

    pub fn forward(&mut self, side: usize) {
        let tab = self.tab_mut(side);
        if tab.index + 1 < tab.history.len() {
            tab.travel(tab.index + 1);
            self.sync_side(side);
        }
    }

    pub fn restore_hover(&mut self, side: usize, tab: Tab) {
        *self.tab_mut(side) = tab;
        self.sync_side(side);
    }

    pub fn up(&mut self, side: usize) {
        let tab = self.tab(side);
        let child = tab.path.clone();
        let Some(parent) = child.parent() else { return };
        let scroll = (0..tab.index)
            .rev()
            .find(|&i| tab.history[i] == parent)
            .and_then(|i| tab.positions.get(&i))
            .map_or(0., |p| p.scroll);
        self.go(side, parent.to_owned());
        self.tab_mut(side).scroll = scroll;
        self.tab_mut(side).pending_reveal = Some(Ok(child));
    }

    pub fn begin_filter(&mut self, side: usize, scroll: f32) {
        let tab = self.tab(side);
        self.filter_start = Some((
            side,
            Position {
                filter: tab.filter.clone(),
                selected: SavedSelection::pack(&tab.selected)
                    .unwrap_or_else(|| SavedSelection::Paths(tab.selected.clone())),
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
        tab.selection_parent = None;
        tab.selected = start.selected.restore();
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
            self.invalidate_rows(side);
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
            // Only a pane subscribed to this exact search also starts loading.
            // Leave unrelated selections, side columns and gestures intact.
            if self.split && self.tab(1 - side).query(hidden) == query {
                self.update_rows(1 - side);
            }
        }
        self.sync_side(side);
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
        let tab = self.tab(side);
        if sort == Sort::Name && tab.sort == sort && !tab.loading && !tab.restoring_selection() {
            // Name order is total, with directories first in either direction.
            self.invalidate_rows(side);
            let rows = &mut self.rows[side];
            let folders = rows.partition_point(|row| row.is_dir);
            let len = rows.len();
            rows[..folders].reverse();
            rows[folders..].reverse();
            let reverse = |i| {
                if i < folders {
                    folders - 1 - i
                } else {
                    folders + len - 1 - i
                }
            };
            let tab = self.tab_mut(side);
            tab.descending = !tab.descending;
            tab.scroll = 0.0;
            tab.anchor_index = tab.anchor_index.map(reverse);
            tab.lead_index = tab.lead_index.map(reverse);
            return;
        }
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
        if tab.restoring_selection() {
            // An explicit new selection supersedes restoration, even with Shift.
            tab.clear_selection();
        }
        let resized = extend && !toggle && tab.resize_range(rows, index);
        tab.edit_selection();
        let path = &row.path;
        tab.lead = Some(path.clone());
        tab.lead_index = Some(index);
        if resized {
            return;
        }
        if !toggle {
            tab.clear_paths();
            tab.selection_parent = tab.search.is_empty().then(|| tab.path.clone());
        }
        if extend && let Some(anchor) = tab.anchor_index {
            let range = anchor.min(index)..anchor.max(index) + 1;
            tab.include_rows(range.clone());
            tab.selected
                .extend(rows[range].iter().map(|row| row.path.clone()));
        } else {
            if !toggle || !tab.selected.remove(path) {
                tab.include_rows(index..index + 1);
                tab.selected.insert(path.clone());
            }
            tab.anchor_index = Some(index);
            tab.anchor = Some(path.clone());
        }
    }

    // The engine reports a resolved parent, while the tab can use a Windows
    // short name or a directory alias. Reuse the listing worker's resolution
    // without making a blocking filesystem call on the UI thread.
    fn displays_parent(&self, side: usize, parent: &Path) -> bool {
        let tab = self.tab(side);
        let key = changes::path_key(parent);
        changes::path_key(&tab.path) == key
            || self
                .directories
                .get(&tab.query(self.show_hidden))
                .is_some_and(|listing| listing.resolves_to(key.as_ref()))
    }

    // Locating one result should not replace a batch, a pending select-all
    // or a filtered view. Keep the original tab available in that case.
    pub fn reveal_result(&mut self, side: usize, path: &Path) {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        let tab = self.tab(side);
        let same = self.displays_parent(side, parent);
        if !same
            || !tab.filter.is_empty()
            || !tab.search.is_empty()
            || tab.selected.len() > 1
            || tab.select_after_load
            || tab.restoring_selection()
        {
            self.new_tab(
                side,
                if same {
                    tab.path.clone()
                } else {
                    parent.to_owned()
                },
            );
        }
        let tab = self.tab_mut(side);
        tab.clear_selection();
        tab.pending_reveal = Some(Ok(tab.path.join(name)));
    }

    pub fn expect_output(&mut self, side: usize, id: &str) {
        // A copy into the other pane must not redirect an existing batch
        // selection to the first result. Check at submission, before the user
        // can switch focus while the transfer waits for a conflict decision.
        let tab = self.tab(side);
        if side == self.active_pane || (tab.selected.len() <= 1 && !tab.select_after_load) {
            self.tab_mut(side).output_task = Some(id.to_owned());
        }
    }

    // Resolve only within the intended tab. Workers canonicalize the parent
    // while a pane can be displaying its /var or /tmp spelling on macOS.
    pub fn reveal_output(&mut self, side: usize, path: &Path) {
        let tab = self.tab(side);
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
            && self.displays_parent(side, parent)
            && tab.filter.is_empty()
            && tab.search.is_empty()
        {
            let tab = self.tab_mut(side);
            tab.clear_selection();
            tab.pending_reveal = Some(Ok(tab.path.join(name)));
        }
    }

    // Wait for final sort order before scrolling. A late read in the other
    // pane must not take keyboard focus back from the user.
    pub fn finish_reveal(&mut self, side: usize) -> Option<Result<usize, PathBuf>> {
        let pane = &mut self.panes[side];
        let tab = &mut pane.tabs[pane.active];
        if tab.loading {
            return None;
        }
        let path = match tab.pending_reveal.take()? {
            Ok(path) => path,
            Err(path) => return Some(Err(path)),
        };
        let Some(index) = self.rows[side].iter().position(|row| row.path == path) else {
            return Some(Err(path));
        };
        tab.edit_selection();
        tab.include_rows(index..index + 1);
        tab.selected.insert(path.clone());
        tab.anchor_index = Some(index);
        tab.anchor = Some(path.clone());
        tab.lead = Some(path);
        tab.lead_index = Some(index);
        Some(Ok(index))
    }

    pub fn select_box(&mut self, side: usize, indices: impl Iterator<Item = usize>, toggle: bool) {
        let pane = &mut self.panes[side];
        let tab = &mut pane.tabs[pane.active];
        if !toggle || tab.restoring_selection() {
            tab.clear_selection();
        }
        tab.edit_selection();
        if tab.selected.is_empty() && tab.search.is_empty() {
            tab.selection_parent = Some(tab.path.clone());
        }
        let mut first = true;
        for index in indices {
            let Some(row) = self.rows[side].get(index) else {
                continue;
            };
            if !toggle || !tab.selected.remove(&row.path) {
                tab.include_rows(index..index + 1);
                tab.selected.insert(row.path.clone());
            }
            if first {
                tab.anchor_index = Some(index);
                tab.anchor = Some(row.path.clone());
                first = false;
            }
            tab.lead_index = Some(index);
        }
        if let Some(i) = tab.lead_index {
            tab.lead = Some(self.rows[side][i].path.clone());
        }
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

    /// A partially restored selection cannot be submitted as a smaller job.
    fn map_selected<T>(&self, side: usize, f: impl Fn(&Entry) -> T) -> Vec<T> {
        let tab = self.tab(side);
        let selected = &tab.selected;
        if selected.is_empty() || tab.restoring_selection() {
            return Vec::new();
        }
        if selected.len() == 1
            && let Some(index) = self.lead(side)
            && let Some(row) = self.rows[side].get(index)
            && selected.contains(&row.path)
        {
            return vec![f(row)];
        }
        // Always check membership and completeness, including for a narrow
        // marquee whose first and last hit need not bound the selected rows.
        let rows = self.entries(side);
        let rows = tab
            .selection_span
            .clone()
            .and_then(|span| rows.get(span))
            .unwrap_or(rows);
        let items: Vec<_> = rows
            .iter()
            .filter(|row| selected.contains(&row.path))
            .map(|row| f(row))
            .collect();
        if items.len() == selected.len() {
            items
        } else {
            Vec::new()
        }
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
