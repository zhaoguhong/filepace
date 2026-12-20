//! Each review starts a new job for ordinary files left before commit by a
//! failure or cancellation. Never retain a cut ticket, conflict policy or path
//! supplied by the UI. The worker always checks the original identities again.
use super::{
    check_cancelled, execute_transfer_plan, plan_transfer, strpath, update, Directory, Engine,
    Shared, Source, TaskExecution, TaskState, TransferItems, TransferMatches, TransferPlan,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

pub(super) struct Retry {
    pub(super) row: usize,
    pub(super) source: Source,
    pub(super) destination: Directory,
}

/// Positions in the original task report. Most selections only drop a
/// committed prefix. A sparse remainder can release the submitted sources.
#[derive(Clone)]
enum OriginalRows {
    From(usize),
    Selected(Arc<Vec<usize>>),
}

/// Keep the plan's original identities while queued without cloning each
/// source and target. The window only receives an immutable view after cancel.
#[derive(Clone)]
pub(super) struct Remaining {
    rows: OriginalRows,
    destination: Directory,
    items: TransferItems,
    indices: Vec<usize>,
}

impl Remaining {
    fn with_indices(&self, indices: Vec<usize>) -> Arc<Self> {
        Arc::new(Self {
            rows: self.rows.clone(),
            destination: self.destination.clone(),
            items: self.items.clone(),
            indices,
        })
    }

    fn row(&self, index: usize) -> usize {
        match &self.rows {
            OriginalRows::From(first) => first + index,
            OriginalRows::Selected(rows) => rows[index],
        }
    }

    fn report_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.indices.iter().map(|&index| self.row(index))
    }

    /// Share large remainders. When only a few files are left, copy those
    /// identities outside the task lock so history can release the full plan.
    fn compact(self: Arc<Self>) -> Arc<Self> {
        if self.items.len() < 256 || self.len() > self.items.len() / 8 {
            return self;
        }
        Arc::new(Self {
            rows: OriginalRows::Selected(Arc::new(self.report_rows().collect())),
            destination: self.destination.clone(),
            items: Arc::new(
                self.indices
                    .iter()
                    .map(|&i| self.items[i].clone())
                    .collect(),
            ),
            indices: (0..self.len()).collect(),
        })
    }

    pub(super) fn len(&self) -> usize {
        self.indices.len()
    }

    fn source(&self, i: usize) -> &Source {
        &self.items[self.indices[i]].0
    }
}

impl TaskState {
    // A later cancellation does not invalidate pre-commit failures that
    // were already recorded. They are disjoint from the unstarted suffix.
    pub(super) fn can_retry(&self) -> bool {
        matches!(self.status.as_str(), "error" | "cancelled") && !self.retries.is_empty()
    }

    pub(super) fn remaining_files(&self) -> Option<&Arc<Remaining>> {
        self.remaining
            .as_ref()
            .filter(|_| self.status == "cancelled")
    }
}

/// Running transfers no longer need the whole selection after the worker
/// exits. Free it outside the task lock, keeping only the uncommitted suffix.
pub(super) fn finish_selection(state: &Shared, id: &str, clean: bool) -> Option<Arc<Remaining>> {
    let (mut files, start, keep) = {
        let mut tasks = state.tasks.lock().unwrap();
        let task = tasks.get_mut(id)?;
        (
            task.remaining.take()?,
            task.results.first_remaining(),
            clean && task.cancelled && !task.transfer_finished,
        )
    };
    if !keep {
        return None;
    }
    if start > 0 {
        // No preview can exist while this task is active.
        let pending = Arc::make_mut(&mut files);
        pending.rows = OriginalRows::From(start);
        let items = Arc::make_mut(&mut pending.items);
        pending.indices.retain_mut(|i| {
            if *i < start {
                return false;
            }
            *i -= start;
            true
        });
        if pending.indices.is_empty() {
            return None;
        }
        items.drain(..start);
        items.shrink_to_fit();
        pending.indices.shrink_to_fit();
    }
    Some(files.compact())
}

impl Retry {
    fn target(&self) -> PathBuf {
        // These paths have already passed plan_transfer (including file_name).
        self.destination
            .path
            .join(self.source.path.file_name().unwrap())
    }
}

#[derive(Clone)]
enum Selection {
    Failed(Arc<Vec<(usize, Arc<Retry>)>>),
    Remaining(Arc<Remaining>),
}

/// File order, paths and identities are fixed. Only inclusion can change,
/// and another window consuming any file invalidates the entire review.
#[derive(Clone)]
pub struct RetryBatch {
    previous: String,
    items: Selection,
    // Map visible indices to the original review. Hidden items can never
    // become checked, including when the user invokes Select All.
    visible: Option<Arc<Vec<usize>>>,
    default_selected: bool,
    toggled: HashSet<usize>,
}

impl RetryBatch {
    fn new(previous: &str, items: Selection) -> Self {
        Self {
            previous: previous.to_owned(),
            items,
            visible: None,
            default_selected: true,
            toggled: HashSet::new(),
        }
    }

    pub fn selected(&self, index: usize) -> bool {
        index < self.count() && (self.default_selected != self.toggled.contains(&index))
    }

    pub fn selected_count(&self) -> usize {
        if self.default_selected {
            self.count() - self.toggled.len()
        } else {
            self.toggled.len()
        }
    }

    pub fn select_all(&mut self, selected: bool) {
        self.default_selected = selected;
        self.toggled.clear();
    }

    pub fn toggle(&mut self, index: usize) {
        if index < self.count() && !self.toggled.insert(index) {
            self.toggled.remove(&index);
        }
    }

    fn restrict(&mut self, rows: impl Iterator<Item = usize>, cancel: &AtomicBool) -> Option<()> {
        let mut visible = Vec::new();
        let mut rows = rows.peekable();
        for i in 0..self.total_count() {
            if cancel.load(Ordering::Relaxed) || rows.peek().is_none() {
                break;
            }
            let row = match &self.items {
                Selection::Failed(items) => items[i].1.row,
                Selection::Remaining(files) => files.row(files.indices[i]),
            };
            while rows.next_if(|&pos| pos < row).is_some() {}
            if rows.next_if_eq(&row).is_some() {
                visible.push(i);
            }
        }
        if visible.is_empty() || cancel.load(Ordering::Relaxed) {
            return None;
        }
        self.visible = Some(Arc::new(visible));
        Some(())
    }

    /// Split in selection order outside the task lock.
    fn retain_selected(&mut self) -> Result<Option<Arc<Remaining>>, String> {
        let count = self.selected_count();
        if count == 0 {
            return Err("请先勾选要处理的文件".into());
        }
        let total = self.total_count();
        let shown = self.count();
        let visible = self.visible.take();
        if count == total {
            return Ok(None);
        }
        let mut checked = (0..shown)
            .filter(|i| self.default_selected != self.toggled.contains(i))
            .map(|i| visible.as_ref().map_or(i, |rows| rows[i]))
            .peekable();
        let mut selected = (0..total).map(|i| checked.next_if_eq(&i).is_some());
        let rest = match &mut self.items {
            Selection::Failed(items) => {
                Arc::make_mut(items).retain(|_| selected.next() == Some(true));
                None
            }
            Selection::Remaining(files) => {
                let mut include = Vec::with_capacity(count);
                let mut exclude = Vec::with_capacity(files.len() - count);
                for (&index, checked) in files.indices.iter().zip(selected) {
                    if checked {
                        include.push(index)
                    } else {
                        exclude.push(index)
                    }
                }
                let rest = files.with_indices(exclude).compact();
                *files = files.with_indices(include);
                Some(rest)
            }
        };
        self.select_all(true);
        Ok(rest)
    }

    pub fn task_id(&self) -> &str {
        &self.previous
    }

    pub fn count(&self) -> usize {
        self.visible
            .as_ref()
            .map_or_else(|| self.total_count(), |rows| rows.len())
    }

    /// Number of all eligible files before applying the name filter.
    pub fn total_count(&self) -> usize {
        match &self.items {
            Selection::Failed(items) => items.len(),
            Selection::Remaining(files) => files.len(),
        }
    }

    pub fn after_cancel(&self) -> bool {
        matches!(self.items, Selection::Remaining(_))
    }

    pub fn filtered(&self) -> bool {
        self.visible.is_some()
    }

    fn source(&self, i: usize) -> &Source {
        let i = self.visible.as_ref().map_or(i, |rows| rows[i]);
        match &self.items {
            Selection::Failed(items) => &items[i].1.source,
            Selection::Remaining(files) => files.source(i),
        }
    }

    fn folder(&self) -> &Directory {
        match &self.items {
            Selection::Failed(items) => &items[0].1.destination,
            Selection::Remaining(files) => &files.destination,
        }
    }

    /// All ordinary retries from the same operation share a destination.
    pub fn destination(&self) -> &Path {
        &self.folder().path
    }

    pub fn sources(&self) -> impl ExactSizeIterator<Item = &Path> + '_ {
        (0..self.count()).map(|i| self.source(i).path.as_path())
    }

    fn prepare(&self, state: &Shared, id: &str) -> Result<TransferPlan, String> {
        let destination = self.folder();
        let items = match &self.items {
            Selection::Failed(items) => items
                .iter()
                .map(|(_, r)| (r.source.clone(), Some(r.target())))
                .collect(),
            Selection::Remaining(files) => files
                .indices
                .iter()
                .map(|&i| files.items[i].clone())
                .collect(),
        };
        let plan = TransferPlan {
            created_folder: false,
            folder: Some(destination.clone()),
            items: Arc::new(items),
            reviewed: None,
            blocked: HashMap::new(),
        };
        // A queued job can be cancelled before its worker ever runs.
        plan.prepare_results(state, id);
        if let Selection::Failed(items) = &self.items {
            if items
                .iter()
                .any(|(_, r)| r.destination.path != destination.path)
            {
                return Err("重试目标不一致，请重新选择".into());
            }
        }
        plan.remember_files(state, id);
        // Keep historical results immutable. Link selection positions once,
        // before this worker can be queued or start any file operation.
        let rows = match &self.items {
            Selection::Failed(items) => items.iter().map(|(_, retry)| retry.row).collect(),
            Selection::Remaining(files) => files.report_rows().collect(),
        };
        let link = crate::transfer_results::FollowUp {
            id: id.to_owned(),
            rows,
        };
        update(state, &self.previous, |task| task.follow_ups.push(link));
        Ok(plan)
    }
}

impl TransferPlan {
    pub(super) fn remember_files(&self, state: &Shared, id: &str) {
        let Some(destination) = &self.folder else {
            return;
        };
        let indices: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, (source, target))| {
                source.regular_file() && target.as_ref().is_some_and(|to| to != &source.path)
            })
            .map(|(i, _)| i)
            .collect();
        if !indices.is_empty() {
            let files = Arc::new(Remaining {
                rows: OriginalRows::From(0),
                destination: destination.clone(),
                items: self.items.clone(),
                indices,
            });
            update(state, id, |task| task.remaining = Some(files));
        }
    }

    fn run_retry(
        mut self,
        kind: &str,
        state: &Shared,
        id: &str,
        execution: &mut TaskExecution<'_>,
    ) -> Result<(), String> {
        let destination = self.folder.as_ref().ok_or("缺少重试目标")?;
        execution.checkpoint(id)?;
        destination.check()?;
        let mut paths = Vec::with_capacity(self.items.len());
        for (i, (source, _)) in self.items.iter().enumerate() {
            execution.checkpoint(id)?;
            if let Err(error) = source.check_transferable() {
                self.blocked.insert(i, error);
            } else {
                paths.push(source.path.clone());
            }
        }
        // Check overlaps, reserved paths and aliases together. Then use the
        // original objects, never snapshots of a replacement found in the queue.
        let checked = plan_transfer(&paths, Some(&destination.path), kind == "copy", &|| {
            check_cancelled(state, id)
        })?;
        let valid = self
            .items
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.blocked.contains_key(i))
            .map(|(_, item)| item);
        if checked.items.len() != paths.len()
            || checked
                .folder
                .as_ref()
                .is_none_or(|folder| folder.path != destination.path)
            || valid
                .zip(checked.items.iter())
                .any(|((s, t), (now, target))| !s.matches_selection(now) || t != target)
        {
            return Err("原项目或目标位置已变更，请重新选择".into());
        }
        destination.check()?;
        drop(checked);
        execute_transfer_plan(state, id, kind, self, &mut || execution.checkpoint(id))
    }
}

impl Engine {
    pub fn retry_destination(&self, id: &str, index: usize) -> Option<PathBuf> {
        let tasks = self.0.tasks.lock().unwrap();
        let task = tasks.get(id).filter(|t| t.can_retry())?;
        Some(task.retries.get(&index)?.target())
    }

    /// Capture only references to the original, immutable failures. No I/O or
    /// payload reads occur while a window opens or pages through the review.
    pub fn preview_retries(&self, previous: &str) -> Result<RetryBatch, String> {
        let tasks = self.0.tasks.lock().unwrap();
        let task = tasks
            .get(previous)
            .filter(|t| t.can_retry())
            .ok_or("没有可重试的文件，请重新选择")?;
        Ok(RetryBatch::new(
            previous,
            Selection::Failed(Arc::new(
                task.retries.iter().map(|(&i, r)| (i, r.clone())).collect(),
            )),
        ))
    }

    pub fn preview_remaining(&self, previous: &str) -> Result<RetryBatch, String> {
        let tasks = self.0.tasks.lock().unwrap();
        let files = tasks
            .get(previous)
            .and_then(TaskState::remaining_files)
            .ok_or("没有可继续处理的文件，请重新选择")?;
        Ok(RetryBatch::new(
            previous,
            Selection::Remaining(files.clone()),
        ))
    }

    /// Derive the two independent reviews on a search worker. A filename
    /// match is only a restriction and never grants permission to retry.
    pub fn matching_reviews(
        &self,
        previous: &str,
        matches: &TransferMatches,
        cancel: &AtomicBool,
    ) -> (Option<RetryBatch>, Option<RetryBatch>) {
        if matches.count() == 0 || cancel.load(Ordering::Relaxed) {
            return (None, None);
        }
        let Some((report, _)) = self.finished_report(previous) else {
            return (None, None);
        };
        let restrict = |mut batch: RetryBatch| {
            batch.restrict(matches.original_rows(&report)?, cancel)?;
            Some(batch)
        };
        let failed = self.preview_retries(previous).ok().and_then(restrict);
        let remaining = self.preview_remaining(previous).ok().and_then(restrict);
        (failed, remaining)
    }

    pub fn retry_transfer(&self, previous: &str, index: usize) -> Result<String, String> {
        let retry = self
            .0
            .tasks
            .lock()
            .unwrap()
            .get(previous)
            .and_then(|task| task.retries.get(&index))
            .cloned()
            .ok_or("此项已提交重试或需要重新选择")?;
        self.start_retry(
            RetryBatch::new(previous, Selection::Failed(Arc::new(vec![(index, retry)]))),
            false,
        )
    }

    pub fn retry_batch(&self, reviewed: RetryBatch) -> Result<String, String> {
        self.start_retry(reviewed, true)
    }

    fn start_retry(&self, mut reviewed: RetryBatch, batch: bool) -> Result<String, String> {
        let original_count = reviewed.total_count();
        let original = match &reviewed.items {
            Selection::Remaining(files) => Some(files.clone()),
            Selection::Failed(_) => None,
        };
        let remaining = reviewed.retain_selected()?;
        let kind = {
            let mut tasks = self.0.tasks.lock().unwrap();
            let task = tasks
                .get_mut(&reviewed.previous)
                .ok_or("找不到原任务，请重新选择项目")?;
            let kind = match task.kind.as_str() {
                "copy" => "copy",
                "move" => "move",
                _ => return Err("此类任务请重新选择项目".into()),
            };
            match &reviewed.items {
                Selection::Remaining(_) => {
                    if task
                        .remaining_files()
                        .zip(original.as_ref())
                        .is_none_or(|(at, files)| !Arc::ptr_eq(at, files))
                    {
                        return Err("剩余文件已提交，请返回任务列表核对".into());
                    }
                    // Reserve this exact review until admission completes. Do
                    // not expose a new, possibly compacted subset to another
                    // window while a rejected job might need the old set back.
                    task.remaining = None;
                }
                Selection::Failed(items) => {
                    if !task.can_retry()
                        || (batch && task.retries.len() != original_count)
                        || items
                            .iter()
                            .any(|(i, r)| task.retries.get(i).is_none_or(|at| !Arc::ptr_eq(at, r)))
                    {
                        return Err("可重试的文件已变化，请重新核对".into());
                    }
                    if items.len() == task.retries.len() {
                        task.retries.clear();
                    } else {
                        for (i, _) in items.iter() {
                            task.retries.remove(i);
                        }
                    }
                }
            }
            kind
        };
        let current = strpath(&reviewed.source(0).path);
        let reviewed = Arc::new(reviewed);
        let pending = reviewed.clone();
        let admitted =
            self.prepare_for(kind, current, Some(&reviewed.previous), move |state, id| {
                let plan = pending.prepare(state, id)?;
                Ok(Box::new(move |state, id, execution| {
                    plan.run_retry(kind, state, id, execution)
                }))
            });
        match (&reviewed.items, admitted.is_ok()) {
            (Selection::Remaining(_), ok) => {
                let files = if ok { remaining } else { original };
                update(&self.0, &reviewed.previous, |task| task.remaining = files);
            }
            (Selection::Failed(items), false) => {
                update(&self.0, &reviewed.previous, |task| {
                    task.retries.extend(items.iter().cloned())
                });
            }
            _ => {}
        }
        admitted
    }
}

#[cfg(test)]
mod tests;
