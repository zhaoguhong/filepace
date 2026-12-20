//! Keep every running job visible, but build cards for just one page of
//! finished work. An expanded result stays in view when new jobs finish.
use super::*;
use filepace_engine::{HistoryReview, HistoryScope};

const PAGE_SIZE: usize = 8;

#[derive(Default)]
pub(super) struct History {
    start: usize,
    attention: bool,
    pub(super) clear: Option<HistoryReview>,
}

fn attention(task: &FileTask) -> bool {
    task.is_recovery()
        || task.status == "cancelled"
        || task.error_count > 0
        || task.skipped > 0
        || task.replaced > 0
        || task.has_partial
}

impl Files {
    pub(super) fn history_toolbar(
        &self,
        tasks: &mut Vec<&FileTask>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let active = tasks.partition_point(|t| t.active());
        let total = tasks.len() - active;
        if total == 0 {
            return None;
        }
        let flagged = tasks[active..].iter().filter(|t| attention(t)).count();
        let filtered = self.task_ui.history.attention && flagged > 0;
        if filtered {
            tasks.retain(|t| t.active() || attention(t));
        }
        let count = tasks.len() - active;
        let ui = &self.task_ui;
        let expanded = ui
            .results
            .as_ref()
            .map(|(id, ..)| id)
            .or_else(|| ui.errors.as_ref().map(|(id, ..)| id));
        let page = expanded
            .and_then(|id| tasks[active..].iter().position(|t| t.id == *id))
            .unwrap_or(ui.history.start)
            .min(count - 1)
            / PAGE_SIZE;
        let start = page * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(count);
        let clearable = !filtered
            && ui.search.is_none()
            && tasks.iter().all(|t| t.conflict.is_none())
            && tasks[active..].iter().any(|t| !t.is_recovery());
        tasks.truncate(active + end);
        tasks.drain(active..active + start);
        let p = colors(cx);
        let button_to = |key: &'static str, label: &str, start: usize, attention: bool| {
            button(key, "", label, p)
                .test_support()
                .on_click(cx.listener(move |this, _, w, cx| {
                    let ui = &mut this.task_ui;
                    ui.history.start = start;
                    ui.history.attention = attention;
                    ui.stop_search();
                    ui.retry = None;
                    ui.errors = None;
                    ui.results = None;
                    this.input
                        .update(cx, |field, cx| field.set_value("", w, cx));
                    this.dialog_focus.focus(w, cx);
                    cx.notify();
                }))
        };
        if !clearable && total <= PAGE_SIZE && !filtered && (flagged == 0 || flagged == total) {
            return None;
        }
        let mut toolbar = row().gap_1().flex_wrap().text_xs();
        if (flagged > 0 && flagged != total) || filtered {
            toolbar = toolbar
                .child(
                    button_to("history-all", &format!("已结束 {total}"), 0, false)
                        .when(!filtered, |el| el.bg(p.selected).text_color(p.accent)),
                )
                .child(
                    button_to("history-attention", &format!("待核对 {flagged}"), 0, true)
                        .when(filtered, |el| el.bg(p.selected).text_color(p.accent)),
                );
        }
        if count > PAGE_SIZE {
            toolbar = toolbar
                .when(start > 0, |el| {
                    el.child(button_to(
                        "history-prev",
                        "上一页",
                        start.saturating_sub(PAGE_SIZE),
                        filtered,
                    ))
                })
                .child(
                    div()
                        .text_color(p.muted)
                        .child(format!("{}–{end} / {count}", start + 1)),
                )
                .when(end < count, |el| {
                    el.child(button_to("history-next", "下一页", end, filtered))
                });
        }
        if clearable {
            toolbar = toolbar.child(div().flex_1()).child(
                button("clear", "list-checks", "清理记录…", p)
                    .test_support()
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.task_ui.retry = None;
                        this.task_ui.history.clear = Some(this.engine.review_history());
                        this.dialog_focus.focus(w, cx);
                        cx.notify();
                    })),
            );
        }
        Some(toolbar)
    }

    pub(super) fn clear_review(&self, review: &HistoryReview, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let total = review.count();
        let clean = review.successful();
        let pending = review.pending_files();
        let clear = |key: &'static str, label: String, successful: bool| {
            button(key, "", &label, p)
                .test_support()
                .when(!successful && clean < total, |el| el.text_color(p.danger))
                .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                    if event.click_count() != 1 {
                        return;
                    }
                    let Some(review) = this.task_ui.history.clear.take() else {
                        return;
                    };
                    let scope = if successful {
                        HistoryScope::Successful
                    } else {
                        HistoryScope::AllFinished
                    };
                    if let Err(error) = this.engine.clear_reviewed_history(review, scope) {
                        this.message = error;
                    }
                    this.tasks = this.engine.task_summaries();
                    this.task_ui = Default::default();
                    this.dialog_focus.focus(w, cx);
                    cx.notify();
                }))
        };
        col()
            .gap_3()
            .p_4()
            .child(format!(
                "本次可清理 {total} 条已结束的任务记录，包含所有页。"
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("清理只移除记录。文件、撤销操作、进行中的任务和中断恢复记录都会保留。"),
            )
            .when(clean > 0 && clean < total, |el| {
                el.child(
                    div()
                        .text_xs()
                        .child("只清理顺利完成的任务时，待核对的记录和关联的后续任务会保留。"),
                )
            })
            .when(pending > 0, |el| {
                el.child(div().text_xs().text_color(p.danger).child(format!(
                    "全部清理后，{pending} 个文件将失去重试或继续处理的入口。"
                )))
            })
            .child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        button("history-cancel", "", "取消", p)
                            .test_support()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.task_ui.history.clear = None;
                                cx.notify();
                            })),
                    )
                    .when(clean > 0 && clean < total, |el| {
                        el.child(clear(
                            "history-clean",
                            format!("只清理顺利完成的 {clean} 条"),
                            true,
                        ))
                    })
                    .when(total > 0, |el| {
                        el.child(clear(
                            "history-clear-all",
                            format!("清理全部 {total} 条"),
                            false,
                        ))
                    }),
            )
    }
}
