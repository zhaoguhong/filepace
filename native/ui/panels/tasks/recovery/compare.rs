//! Only an explicit click reads data. Completed comparisons belong to one
//! metadata snapshot, indexed by journal row across filters and pages.
use super::*;
use filepace_engine::RecoveryItem;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Comparisons {
    active: Option<(usize, Cancel)>,
    results: HashMap<usize, Result<bool, String>>,
}

impl Comparisons {
    pub(super) fn stop(&mut self) -> bool {
        if let Some((_, cancel)) = self.active.take() {
            cancel.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }

    pub(super) fn busy(&self) -> bool {
        self.active.is_some()
    }
}

impl Drop for Comparisons {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(feature = "ui-smoke")]
impl TaskUi {
    pub(in crate::ui) fn recovery_verdict(&self, index: usize) -> Option<Result<bool, ()>> {
        self.recovery
            .as_ref()?
            .comparisons
            .results
            .get(&index)
            .map(|r| r.as_ref().copied().map_err(|_| ()))
    }
}

impl Files {
    fn compare_pair(&mut self, item: RecoveryItem, cx: &mut Context<Self>) {
        let Some(state) = &mut self.task_ui.recovery else {
            return;
        };
        if state.confirm || state.comparisons.busy() {
            return;
        }
        let id = state.id.clone();
        let index = item.row();
        let engine = self.engine.clone();
        let cancel = Cancel::default();
        state.comparisons.active = Some((index, cancel.clone()));
        cx.spawn(async move |this, cx| {
            let token = cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move { engine.compare_recovery(&id, &item, &token) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.task_ui.recovery
                    && let Some((_, token)) = &state.comparisons.active
                    && Arc::ptr_eq(token, &cancel)
                {
                    state.comparisons.active = None;
                    state.comparisons.results.insert(index, result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn comparison_label(
        &self,
        state: &Check,
        item: &RecoveryItem,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let p = colors(cx);
        let index = item.row();
        let label = div().text_xs().flex_shrink_0();
        if !item.can_compare() {
            return match (item.source.as_ref()?.state, item.target.state) {
                (RecoveryState::File(a), RecoveryState::File(b)) if a != b => {
                    Some(label.text_color(p.danger).child("大小不同"))
                }
                _ => None,
            };
        }
        if let Some(result) = state.comparisons.results.get(&index) {
            return Some(match result {
                Ok(true) => label.text_color(p.accent).child("内容相同"),
                Ok(false) => label.text_color(p.danger).child("内容不同"),
                Err(_) => label.text_color(p.danger).child("请重新检查"),
            });
        }
        if state.confirm {
            return None;
        }
        if let Some((row, _)) = state.comparisons.active.as_ref() {
            return (*row == index).then(|| {
                label.child(
                    button("stop-compare", "", "停止对比", p)
                        .test_support()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(state) = &mut this.task_ui.recovery {
                                state.comparisons.stop();
                                cx.notify();
                            }
                        })),
                )
            });
        }
        let item = item.clone();
        Some(
            label.child(
                button(("compare-interruption", index), "", "对比内容", p)
                    .test_support()
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if ev.click_count() == 1 {
                            this.compare_pair(item.clone(), cx);
                        }
                    })),
            ),
        )
    }

    pub(super) fn comparison_error<'a>(
        &self,
        state: &'a Check,
        item: &RecoveryItem,
    ) -> Option<&'a str> {
        state
            .comparisons
            .results
            .get(&item.row())?
            .as_ref()
            .err()
            .map(String::as_str)
    }
}
