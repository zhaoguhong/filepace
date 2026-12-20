//! Bound a history cleanup to the records shown at confirmation. Finishing
//! jobs and work started in other windows must not join it implicitly.
use super::{is_active, Engine, Shared, TaskState};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
};

pub(super) fn linked(tasks: &HashMap<String, TaskState>) -> HashSet<&str> {
    tasks
        .values()
        .flat_map(|t| t.follow_ups.iter().map(|link| link.id.as_str()))
        .collect()
}

pub enum HistoryScope {
    Successful,
    AllFinished,
}

pub struct HistoryReview {
    owner: Weak<Shared>,
    finished: Vec<(String, usize)>,
    successful: usize,
    pending: usize,
}

impl HistoryReview {
    pub fn count(&self) -> usize {
        self.finished.len()
    }

    pub fn successful(&self) -> usize {
        self.successful
    }

    pub fn pending_files(&self) -> usize {
        self.pending
    }
}

impl TaskState {
    fn pending_files(&self) -> usize {
        self.retries.len() + self.remaining_files().map_or(0, |files| files.len())
    }

    fn successful(&self) -> bool {
        self.status == "done"
            && self.skipped == 0
            && self.replaced == 0
            && !self.results.has_partial
            && self.errors.is_empty()
    }
}

impl Engine {
    pub fn review_history(&self) -> HistoryReview {
        let tasks = self.0.tasks.lock().unwrap();
        let linked = linked(&tasks);
        let mut review = HistoryReview {
            owner: Arc::downgrade(&self.0),
            finished: Vec::new(),
            successful: 0,
            pending: 0,
        };
        let mut other = Vec::new();
        for (id, task) in tasks.iter() {
            if id.starts_with("recovery-") || is_active(&task.status) {
                continue;
            }
            let pending = task.pending_files();
            if task.successful() && !linked.contains(id.as_str()) {
                review.finished.push((id.clone(), pending));
            } else {
                other.push((id.clone(), pending));
            }
            review.pending += pending;
        }
        review.successful = review.finished.len();
        review.finished.extend(other);
        review
    }

    pub fn clear_reviewed_history(
        &self,
        mut review: HistoryReview,
        scope: HistoryScope,
    ) -> Result<(), String> {
        if !review.owner.ptr_eq(&Arc::downgrade(&self.0)) {
            return Err("请重新核对任务记录".into());
        }
        if matches!(scope, HistoryScope::Successful) {
            review.finished.truncate(review.successful);
        }
        let mut tasks = self.0.tasks.lock().unwrap();
        if review.finished.iter().any(|(id, count)| {
            tasks
                .get(id)
                .is_none_or(|task| is_active(&task.status) || task.pending_files() != *count)
        }) {
            return Err("任务记录已变化，请重新核对".into());
        }
        let discarded = review
            .finished
            .iter()
            .filter_map(|(id, _)| tasks.remove(id))
            .collect::<Vec<_>>();
        self.0.touch();
        drop(tasks);
        // Large reports and remaining file identities can be expensive to free.
        drop(discarded);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore = "times progress polling with a full history of failed transfers"]
    fn benchmark_task_polling() {
        let engine = Engine(Arc::new(Shared::default()));
        let mut tasks = engine.0.tasks.lock().unwrap();
        for sequence in 0..100 {
            let id = format!("move-{sequence}");
            tasks.insert(
                id.clone(),
                TaskState {
                    id,
                    sequence,
                    kind: "move".into(),
                    status: "error".into(),
                    current: format!("/photos/{sequence}/旅行-099.jpg"),
                    errors: (0..100)
                        .map(|j| format!("/photos/{sequence}/旅行-{j:03}.jpg：目标目录不可用"))
                        .collect(),
                    ..Default::default()
                },
            );
        }
        drop(tasks);
        let mut full = Vec::new();
        let mut compact = Vec::new();
        for i in 0..56 {
            for summary in [i % 2 == 0, i % 2 != 0] {
                let start = Instant::now();
                let rows = if summary {
                    engine.task_summaries()
                } else {
                    engine.tasks()
                };
                assert_eq!(
                    rows.iter().map(|row| row.errors.len()).sum::<usize>(),
                    if summary { 100 } else { 10_000 }
                );
                assert!(rows.iter().all(|row| row.error_count == 100));
                drop(rows);
                let elapsed = start.elapsed();
                if i >= 5 {
                    if summary {
                        compact.push(elapsed)
                    } else {
                        full.push(elapsed)
                    }
                }
            }
        }
        full.sort_unstable();
        compact.sort_unstable();
        eprintln!(
            "100 tasks × 100 errors, median of 51 polls: full {:?}, summaries {:?}",
            full[25], compact[25]
        );
    }
}
