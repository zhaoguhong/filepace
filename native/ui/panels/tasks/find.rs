//! Filter a completed task's current list without touching the filesystem.
//! A new query, a change of list or closing the panel cancels the old scan.
use super::*;
use filepace_engine::{TransferMatches, TransferSearch};
use std::sync::Arc;

pub(super) struct ResultSearch {
    pub(super) matches: Option<TransferMatches>,
    pub(super) failed: Option<RetryBatch>,
    pub(super) remaining: Option<RetryBatch>,
    available: (usize, usize),
    index: Arc<TransferSearch>,
    original_page: usize,
    cancel: Cancel,
}

impl Drop for ResultSearch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl TaskUi {
    fn reviews_changed(&self, tasks: &[FileTask]) -> bool {
        let (Some(search), Some((id, ..))) = (&self.search, &self.results) else {
            return false;
        };
        tasks
            .iter()
            .any(|t| *id == t.id && search.available != (t.retry_count, t.remaining_count))
    }

    pub(super) fn stop_search(&mut self) -> bool {
        let Some(search) = self.search.take() else {
            return false;
        };
        if let Some((_, _, offset)) = &mut self.results {
            *offset = search.original_page;
        }
        true
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn found_files(&self) -> Option<usize> {
        self.search
            .as_ref()?
            .matches
            .as_ref()
            .map(TransferMatches::count)
    }
}

impl Files {
    pub(in crate::ui) fn clear_result_search(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.task_ui.stop_search() {
            return false;
        }
        self.input
            .update(cx, |field, cx| field.set_value("", w, cx));
        true
    }

    pub(in crate::ui) fn filter_task_results(&mut self, value: String, cx: &mut Context<Self>) {
        if self.task_ui.review.is_some()
            || self.task_ui.recovery.is_some()
            || self.task_ui.history.clear.is_some()
            || self.task_ui.results.is_none()
        {
            return;
        }
        self.task_ui.retry = None;
        self.search_results(value, false, cx);
    }

    pub(in crate::ui) fn refresh_filtered_reviews(&mut self, cx: &mut Context<Self>) {
        if self.task_ui.reviews_changed(&self.tasks) {
            // The report has not changed. Only the files still available
            // for resubmission may differ after another window took some.
            let query = self.input.read(cx).value().to_string();
            self.search_results(query, true, cx);
        }
    }

    fn search_results(&mut self, value: String, keep_page: bool, cx: &mut Context<Self>) {
        let ui = &mut self.task_ui;
        let start = ui.results.as_ref().map_or(0, |(_, _, start)| *start);
        // A change of task or filter always calls stop_search first. Reuse
        // folded filenames only for edits to this same open field.
        let prior = ui.search.as_ref().map(|search| search.index.clone());
        ui.stop_search();
        if value.trim().is_empty() {
            return;
        }
        let Some((id, filter, offset)) = &mut ui.results else {
            return;
        };
        let Some(index) = prior.or_else(|| self.engine.transfer_search(id, *filter).map(Arc::new))
        else {
            return;
        };
        let Some(task) = self.tasks.iter().find(|t| t.id == *id) else {
            return;
        };
        let debounce = outcomes::list_size(task, *filter) > 1024;
        let available = (task.retry_count, task.remaining_count);
        let review = (*filter != TransferFilter::Merged && available != (0, 0))
            .then(|| (self.engine.clone(), id.clone()));
        let cancel = Cancel::default();
        ui.search = Some(ResultSearch {
            original_page: std::mem::replace(offset, if keep_page { start } else { 0 }),
            index: index.clone(),
            matches: None,
            failed: None,
            remaining: None,
            available,
            cancel: cancel.clone(),
        });
        cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(24))
                    .await;
            }
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let token = cancel.clone();
            let (matches, failed, remaining) = cx
                .background_executor()
                .spawn(async move {
                    let matches = index.find(&value, &token);
                    let (failed, remaining) = match (review, matches.as_ref()) {
                        (Some((engine, id)), Some(rows)) => {
                            engine.matching_reviews(&id, rows, &token)
                        }
                        _ => (None, None),
                    };
                    (matches, failed, remaining)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(active) = &mut this.task_ui.search
                    && Arc::ptr_eq(&cancel, &active.cancel)
                {
                    active.matches = matches;
                    active.failed = failed;
                    active.remaining = remaining;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
