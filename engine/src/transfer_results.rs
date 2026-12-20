//! In-memory results for the original selection. A merged folder occupies
//! one row even when its children contributed several progress events.
use crate::{update, Engine, Shared, TaskState, TransferPlan};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

mod search;
pub use search::{TransferMatches, TransferSearch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferFilter {
    All,
    Unfinished,
    Merged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferOutcome {
    Completed,
    Skipped,
    Failed,
    Partial,
    Cancelled,
    NotStarted,
}

#[derive(Clone, Debug)]
pub struct TransferItem {
    /// Original selection position, independent of filters and pagination.
    /// Children of merged folders are never eligible for separate submission.
    row: Option<usize>,
    pub source: PathBuf,
    /// The chosen target (including a Keep Both suffix), or the planned
    /// target if the operation did not get that far. Never a staging path.
    pub destination: Option<PathBuf>,
    pub outcome: TransferOutcome,
    pub replaced: bool,
    /// Index in this task's error list. Eligibility still requires the
    /// engine's retry check. A nested error never grants a folder retry.
    pub first_error: Option<usize>,
}

#[derive(Clone)]
pub(super) struct FollowUp {
    pub(super) id: String,
    /// Original selection positions in order of submission to the new task.
    pub(super) rows: Vec<usize>,
}

/// A later attempt on this exact selection row. Active tasks have no final
/// item yet. A historical path is not proof the file is still there.
pub struct LaterTransfer {
    pub task_id: String,
    pub item: Option<TransferItem>,
}

#[derive(Default, Clone)]
pub(super) struct TransferResults {
    rows: Vec<TransferItem>,
    pub(super) copy_destination: Option<PathBuf>,
    pub(super) merged: Vec<TransferItem>,
    // Processed exceptions first, then the untouched suffix of rows. Avoid
    // scanning 100,000 successes under the task lock on every UI frame.
    exceptions: Vec<usize>,
    processed: usize,
    pub(super) cancelled_during_commit: bool,
    pub(super) failed_check: Option<usize>,
    pub(super) has_partial: bool,
}

/// Some source checks include the path in their diagnostic. Keep that path
/// once while preserving any different target or nested path in the message.
pub(super) fn item_error(source: &str, error: &str) -> String {
    let reason = error
        .strip_suffix(source)
        .and_then(|prefix| prefix.strip_suffix('：'))
        .filter(|reason| !reason.is_empty())
        .unwrap_or(error);
    format!("{source}: {reason}")
}

// Preserve the submitted paths for the report only, never for execution.
// A new group has a proposed destination even before that folder exists.
pub(super) fn check_with_report<T>(
    state: &Shared,
    id: &str,
    sources: &[PathBuf],
    destination: Option<&Path>,
    check: impl FnOnce(&mut Option<usize>) -> Result<T, String>,
) -> Result<T, String> {
    let mut inspecting = None;
    check(&mut inspecting).inspect_err(|error| {
        let mut rows = Vec::with_capacity(sources.len());
        let mut seen = HashSet::new();
        let mut failed = None;
        for (i, path) in sources.iter().enumerate() {
            if !seen.insert(path) {
                continue;
            }
            if inspecting == Some(i) && error != crate::TASK_CANCELLED {
                failed = Some(rows.len());
            }
            let target = destination
                .and_then(|dir| Some(dir.join(path.file_name()?)))
                .filter(|target| target != path);
            rows.push(TransferItem::new(path.clone(), target));
        }
        update(state, id, |task| {
            task.results_mut().rows = rows;
            if let Some(index) = failed {
                task.failed_check(index);
            }
        });
    })
}

impl TransferPlan {
    pub(super) fn prepare(
        state: &Shared,
        id: &str,
        sources: &[PathBuf],
        destination: Option<&Path>,
        copy: bool,
    ) -> Result<Self, String> {
        let plan = check_with_report(state, id, sources, destination, |inspecting| {
            crate::check_plan(
                sources,
                destination,
                copy,
                &|| crate::check_cancelled(state, id),
                inspecting,
            )
        })?;
        plan.prepare_results(state, id);
        Ok(plan)
    }

    pub(super) fn prepare_results(&self, state: &Shared, id: &str) {
        let rows = self
            .items
            .iter()
            .enumerate()
            .map(|(i, (source, target))| {
                let mut row = TransferItem::new(source.path.clone(), target.clone());
                row.row = Some(i);
                row
            })
            .collect();
        // A merge can put the first output several levels below the actual
        // destination. A duplicate can span several unrelated source parents.
        let destination = self
            .folder
            .as_ref()
            .map(|dir| dir.path.clone())
            .or_else(|| {
                let parent = self.items.first()?.0.path.parent()?;
                self.items
                    .iter()
                    .all(|(source, _)| source.path.parent() == Some(parent))
                    .then(|| parent.to_owned())
            });
        update(state, id, |task| {
            task.results_mut().rows = rows;
            if task.kind == "copy" {
                task.results_mut().copy_destination = destination;
            }
        });
    }
}

impl TransferResults {
    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn unfinished(&self) -> usize {
        self.exceptions.len() + self.unstarted()
    }

    pub(super) fn unstarted(&self) -> usize {
        self.rows.len() - self.processed
    }

    pub(super) fn cancelled_item(&self) -> bool {
        self.processed > 0 && self.rows[self.processed - 1].outcome == TransferOutcome::Cancelled
    }

    pub(super) fn first_remaining(&self) -> usize {
        if !self.cancelled_during_commit && self.cancelled_item() {
            self.processed - 1
        } else {
            self.processed
        }
    }

    fn count(&self, filter: TransferFilter) -> usize {
        match filter {
            TransferFilter::Merged => self.merged.len(),
            TransferFilter::Unfinished => self.unfinished(),
            TransferFilter::All => self.len(),
        }
    }

    fn item(&self, filter: TransferFilter, i: usize) -> &TransferItem {
        match filter {
            TransferFilter::Merged => &self.merged[i],
            TransferFilter::All => &self.rows[i],
            TransferFilter::Unfinished => {
                let index = self
                    .exceptions
                    .get(i)
                    .copied()
                    .unwrap_or_else(|| self.processed + (i - self.exceptions.len()));
                &self.rows[index]
            }
        }
    }

    fn page(
        &self,
        filter: TransferFilter,
        indices: impl Iterator<Item = usize>,
        limit: usize,
        failed_check: Option<usize>,
    ) -> Vec<TransferItem> {
        indices
            .take(limit.min(100))
            .map(|i| {
                let mut item = self.item(filter, i).clone();
                // A failed check left every item unstarted, so the original
                // selection and unfinished list have identical indices.
                if filter != TransferFilter::Merged && failed_check == Some(i) {
                    item.first_error = Some(0);
                }
                item
            })
            .collect()
    }
}

#[derive(Default)]
pub(super) struct Progress {
    completed: u64,
    skipped: u64,
    replaced: u64,
    errors: usize,
}

impl TaskState {
    pub(super) fn results_mut(&mut self) -> &mut TransferResults {
        // Only finished tasks can share their report with a search worker.
        Arc::make_mut(&mut self.results)
    }

    pub(super) fn failed_check(&mut self, index: usize) {
        if let Some(row) = self.results.rows.get(index) {
            self.current = crate::strpath(&row.source);
            self.results_mut().failed_check = Some(index);
        }
    }

    pub(super) fn progress(&self) -> Progress {
        Progress {
            completed: self.completed,
            skipped: self.skipped,
            replaced: self.replaced,
            errors: self.errors.len(),
        }
    }

    pub(super) fn finish_item(
        &mut self,
        index: usize,
        before: Progress,
        target: Option<PathBuf>,
        committed: bool,
        cancelled: bool,
    ) {
        let after = self.progress();
        let results = self.results_mut();
        let Some(row) = results.rows.get_mut(index) else {
            return;
        };
        if target.is_some() {
            row.destination = target;
        }
        row.finish(before, after, committed, cancelled);
        results.has_partial |= row.outcome == TransferOutcome::Partial;
        if row.outcome != TransferOutcome::Completed {
            results.exceptions.push(index);
        }
        results.processed = index + 1;
    }
}

impl TransferItem {
    pub(super) fn new(source: PathBuf, destination: Option<PathBuf>) -> Self {
        Self {
            row: None,
            source,
            destination,
            outcome: TransferOutcome::NotStarted,
            replaced: false,
            first_error: None,
        }
    }

    pub(super) fn finish(
        &mut self,
        before: Progress,
        after: Progress,
        committed: bool,
        cancelled: bool,
    ) {
        self.replaced = after.replaced > before.replaced;
        self.first_error = (after.errors > before.errors).then_some(before.errors);
        let skipped = after.skipped > before.skipped;
        self.outcome = if !cancelled && !skipped && self.first_error.is_none() {
            TransferOutcome::Completed
        } else if committed || after.completed > before.completed || self.replaced {
            TransferOutcome::Partial
        } else if self.first_error.is_some() {
            TransferOutcome::Failed
        } else if cancelled {
            TransferOutcome::Cancelled
        } else {
            TransferOutcome::Skipped
        };
    }
}

impl Engine {
    /// Follow only explicit resubmissions. The same path appearing in another
    /// copy, move, or independent selection never links the two operations.
    pub fn later_transfer(&self, id: &str, item: &TransferItem) -> Option<LaterTransfer> {
        let tasks = self.0.tasks.lock().unwrap();
        let mut current = tasks.get(id)?;
        let mut index = item.row?;
        if current.results.rows.get(index)?.source != item.source {
            return None;
        }
        while let Some((next, position)) = current.follow_ups.iter().find_map(|link| {
            let position = link.rows.binary_search(&index).ok()?;
            Some((tasks.get(&link.id)?, position))
        }) {
            if next.sequence <= current.sequence
                || next.results.rows.get(position)?.source != item.source
            {
                return None;
            }
            current = next;
            index = position;
        }
        (current.id != id).then(|| LaterTransfer {
            task_id: current.id.clone(),
            item: (!crate::is_active(&current.status)).then(|| current.results.rows[index].clone()),
        })
    }

    /// Historical results only. A retry or undo creates a separate task.
    pub fn transfer_items(
        &self,
        id: &str,
        filter: TransferFilter,
        offset: usize,
        limit: usize,
    ) -> Vec<TransferItem> {
        self.finished_report(id)
            .map_or_else(Vec::new, |(report, failed_check)| {
                report.page(filter, offset..report.count(filter), limit, failed_check)
            })
    }

    pub(super) fn finished_report(
        &self,
        id: &str,
    ) -> Option<(Arc<TransferResults>, Option<usize>)> {
        let tasks = self.0.tasks.lock().unwrap();
        let task = tasks
            .get(id)
            .filter(|task| !crate::is_active(&task.status))?;
        Some((
            task.results.clone(),
            task.results.failed_check.filter(|_| task.status == "error"),
        ))
    }
}
