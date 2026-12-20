use super::*;
use filepace_engine::{TransferItem, TransferOutcome};

pub(super) fn list_size(task: &FileTask, filter: TransferFilter) -> usize {
    match filter {
        TransferFilter::All => task.transfer_count,
        TransferFilter::Unfinished => task.unfinished_count,
        TransferFilter::Merged => task.merge_count,
    }
}

impl TaskUi {
    pub(in crate::ui) fn filter_visible(&self, tasks: &[FileTask]) -> bool {
        self.review.is_none()
            && self.recovery.is_none()
            && self.history.clear.is_none()
            && self.results.as_ref().is_some_and(|(id, filter, _)| {
                tasks
                    .iter()
                    .any(|t| t.id == *id && !t.active() && list_size(t, *filter) > PAGE)
            })
    }
}

fn outcome(item: &TransferItem, moving: bool) -> &'static str {
    match item.outcome {
        TransferOutcome::Completed if moving => "已移动",
        TransferOutcome::Completed => "已复制",
        TransferOutcome::Skipped => "已跳过",
        TransferOutcome::Failed => "失败",
        TransferOutcome::Partial => "部分完成，请核对两处",
        TransferOutcome::Cancelled => "已取消",
        TransferOutcome::NotStarted if item.first_error.is_some() => "检查未通过",
        TransferOutcome::NotStarted => "未执行",
    }
}

pub(super) fn result_path(
    label: &'static str,
    path: &Path,
    control: usize,
    p: Palette,
) -> gpui::Stateful<Div> {
    let full = path.display().to_string();
    div()
        .id((label, control))
        .text_xs()
        .text_color(p.muted)
        .truncate()
        .text_ellipsis_middle()
        .aria_label(full.clone())
        .child(format!("{label}  {full}"))
        .tooltip(move |w, cx| gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx))
}

impl Files {
    fn result_error(&self, id: &str, index: usize, source: &Path) -> Option<String> {
        let error = self.engine.task_errors(id, index, 1).pop()?;
        let message = error
            .strip_prefix(&format!("{}: ", source.display()))
            .unwrap_or(&error);
        Some(
            message
                .strip_suffix(&format!("：{}", source.display()))
                .unwrap_or(message)
                .to_owned(),
        )
    }

    pub(super) fn transfer_results(&self, i: usize, task: &FileTask, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let page = self
            .task_ui
            .results
            .as_ref()
            .filter(|(id, ..)| *id == task.id)
            .map(|(_, filter, offset)| (*filter, *offset));
        let search = page.and(self.task_ui.search.as_ref());
        let change = |key: &'static str, label: &str, next: Option<(TransferFilter, usize)>| {
            let id = task.id.clone();
            let paging = next.is_some_and(|(to, _)| page.is_some_and(|(from, _)| from == to));
            button((key, i), "", label, p)
                .test_support()
                .bg(p.surface)
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.task_ui.retry = None;
                    this.task_ui.errors = None;
                    if !paging {
                        this.task_ui.stop_search();
                        this.input
                            .update(cx, |field, cx| field.set_value("", w, cx));
                        this.dialog_focus.focus(w, cx);
                    }
                    this.task_ui.results =
                        next.map(|(filter, offset)| (id.clone(), filter, offset));
                    cx.notify();
                }))
        };
        let mut controls = row().flex_wrap().gap_2().text_xs();
        for (filter, key, label, count) in [
            (
                TransferFilter::Unfinished,
                "unfinished",
                "未完成",
                task.unfinished_count,
            ),
            (
                TransferFilter::All,
                "all-results",
                "全部",
                task.transfer_count,
            ),
            (
                TransferFilter::Merged,
                "merge-results",
                "合并明细",
                task.merge_count,
            ),
        ] {
            if count == 0 {
                continue;
            }
            let active = page.is_some_and(|(value, _)| value == filter);
            let start = if filter == TransferFilter::Unfinished {
                task.failed_check.map_or(0, |index| index / PAGE * PAGE)
            } else {
                0
            };
            controls = controls.child(
                change(
                    key,
                    &format!("{label} {count} 项"),
                    (!active).then_some((filter, start)),
                )
                .when(active, |el| el.bg(p.selected).text_color(p.accent)),
            );
        }
        for (remaining, total) in [(true, task.remaining_count), (false, task.retry_count)] {
            let scoped = search.and_then(|search| {
                if remaining {
                    search.remaining.as_ref()
                } else {
                    search.failed.as_ref()
                }
            });
            let count = if search.is_some() {
                scoped.map_or(0, RetryBatch::count)
            } else {
                total
            };
            if count == 0 || (!remaining && count == 1 && task.remaining_count == 0) {
                continue;
            }
            let id = task.id.clone();
            let (key, label) = match (remaining, scoped.is_some()) {
                (true, true) => (
                    "matching-remaining",
                    format!("核对 {count} 个匹配的剩余项…"),
                ),
                (false, true) => ("matching-retry", format!("核对 {count} 个匹配的失败项…")),
                (true, false) => ("review-remaining", format!("核对剩余 {count} 项…")),
                (false, false) => ("batch-retry", format!("核对重试 {count} 项…")),
            };
            let scoped = scoped.cloned();
            controls = controls.child(
                button((key, i), "refresh-cw", &label, p)
                    .test_support()
                    .bg(p.surface)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let review = if let Some(batch) = &scoped {
                            Ok(batch.clone())
                        } else if remaining {
                            this.engine.preview_remaining(&id)
                        } else {
                            this.engine.preview_retries(&id)
                        };
                        match review {
                            Ok(batch) => {
                                this.task_ui.retry = None;
                                this.task_ui.review = Some((Review::Transfer(batch), 0));
                                this.dialog_focus.focus(w, cx);
                            }
                            Err(error) => {
                                this.message = error;
                                this.tasks = this.engine.task_summaries();
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        let Some((filter, start)) = page else {
            return controls;
        };
        let total = list_size(task, filter);
        let matches = search.and_then(|search| search.matches.as_ref());
        let count = if search.is_some() {
            matches.map_or(0, |found| found.count())
        } else {
            total
        };
        let end = (start + PAGE).min(count);
        controls = controls
            .child(div().flex_1())
            .when(start > 0, |el| {
                el.child(change(
                    "results-prev",
                    "上一页",
                    Some((filter, start.saturating_sub(PAGE))),
                ))
            })
            .when(count > PAGE, |el| {
                el.child(div().text_xs().text_color(p.muted).child(format!(
                    "{}–{} / {count}",
                    start + 1,
                    end
                )))
            })
            .when(end < count, |el| {
                el.child(change("results-next", "下一页", Some((filter, end))))
            })
            .child(change("close-results", "收起", None));
        let note = if let Some(index) = task.failed_check {
            format!(
                "第 {} 项检查未通过，整批未执行。请核对后重新选择。",
                index + 1
            )
        } else if task.unstarted_count == task.transfer_count && task.error_count > 0 {
            format!(
                "整批未执行。{}",
                task.errors.first().map_or("", String::as_str)
            )
        } else if filter == TransferFilter::Merged {
            "仅列出合并时已检查的子项。取消后，请到来源目录核对其余文件。".into()
        } else {
            "按最初所选项目列出本次结果。重试和撤销另列任务。".into()
        };
        let mut details = col()
            .gap_2()
            .child(controls)
            .child(div().text_xs().text_color(p.muted).child(note));
        if total > PAGE {
            let label = if search.is_none() {
                format!("共 {total} 项")
            } else if matches.is_none() {
                "筛选中…".into()
            } else {
                format!("匹配 {count} / {total} 项")
            };
            details = details.child(
                row()
                    .gap_2()
                    .text_xs()
                    .child(platform_label("文件名  ⌘F", "文件名  Ctrl+F"))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.input)
                                .cleanable(true)
                                .aria_label("按来源或目标文件名筛选任务记录"),
                        ),
                    )
                    .child(div().text_color(p.muted).child(label)),
            );
        }
        if count == 0 {
            return details.when(matches.is_some(), |el| {
                el.child(
                    div()
                        .text_color(p.muted)
                        .child("没有匹配的文件。可输入原名或目标文件名，按 Esc 清除筛选。"),
                )
            });
        }
        let items = if let Some(found) = matches {
            found.page(start, PAGE)
        } else {
            self.engine.transfer_items(&task.id, filter, start, PAGE)
        };
        for (slot, item) in items.into_iter().enumerate() {
            let control = i * 10 + slot;
            let done = item.outcome == TransferOutcome::Completed;
            let later = if done || item.outcome == TransferOutcome::Skipped {
                None
            } else {
                self.engine.later_transfer(&task.id, &item)
            };
            let latest = later.as_ref().and_then(|next| next.item.as_ref());
            let follow_up = later
                .as_ref()
                .and_then(|next| self.tasks.iter().find(|t| t.id == next.task_id));
            let delivered = latest.filter(|row| row.outcome == TransferOutcome::Completed);
            let moving = task.kind == "move";
            let reversal = if delivered.is_some() {
                follow_up.map_or(MoveUndo::NotUndone, |t| t.move_undo)
            } else if done {
                task.move_undo
            } else {
                MoveUndo::NotUndone
            };
            let reversed = reversal == MoveUndo::Undone;
            let needs_review = item.first_error.is_some()
                || matches!(
                    item.outcome,
                    TransferOutcome::Partial | TransferOutcome::Failed
                );
            let locate = |key: &'static str, label: &'static str, path: &Path| {
                let path = path.to_owned();
                button((key, control), "", label, p)
                    .test_support()
                    .text_xs()
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, w, cx| this.locate_result(&path, w, cx)))
            };
            let mut header = row()
                .gap_2()
                .child(
                    div()
                        .text_color(if needs_review && delivered.is_none() {
                            p.danger
                        } else {
                            p.muted
                        })
                        .child(if done && reversed {
                            "已移回"
                        } else {
                            outcome(&item, moving)
                        }),
                )
                .when(item.replaced, |el| el.child("含替换"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_middle()
                        .font_weight(FontWeight::MEDIUM)
                        .child(name(&item.source)),
                );
            if later.is_some() {
                let label = latest.map_or_else(
                    || follow_up.map_or("处理中", status),
                    |row| match reversal {
                        MoveUndo::Undone => "已移回",
                        MoveUndo::Incomplete => "撤销未完成",
                        MoveUndo::NotUndone => outcome(row, moving),
                    },
                );
                header = header.child(
                    div()
                        .text_xs()
                        .text_color(
                            if latest.is_some_and(|row| row.outcome == TransferOutcome::Failed) {
                                p.danger
                            } else {
                                p.muted
                            },
                        )
                        .child(format!("后续{label}")),
                );
            }
            if !moving || (!done && delivered.is_none()) || reversal != MoveUndo::NotUndone {
                header = header.child(locate("result-source", "定位来源", &item.source));
            }
            if let Some(target) = &item.destination
                && !reversed
                && (done || item.outcome == TransferOutcome::Partial)
            {
                header = header.child(locate("result-target", "定位目标", target));
            }
            if !reversed && let Some(target) = delivered.and_then(|row| row.destination.as_deref())
            {
                header = header.child(locate("later-target", "定位后续目标", target));
            }
            let mut result = col()
                .bg(p.surface)
                .rounded_md()
                .px_2()
                .py_1()
                .child(header)
                .child(result_path("来源", &item.source, control, p));
            if let Some(target) = &item.destination {
                let label = match item.outcome {
                    TransferOutcome::Completed if reversed => "撤销前目标",
                    TransferOutcome::Completed => "目标",
                    TransferOutcome::Partial => "核对目标",
                    TransferOutcome::Failed => "上次尝试",
                    _ => "原定目标",
                };
                result = result.child(result_path(label, target, control, p));
            }
            if let Some(index) = item.first_error {
                if let Some(message) = self.result_error(&task.id, index, &item.source) {
                    result = result.child(
                        div()
                            .text_xs()
                            .text_color(if delivered.is_some() {
                                p.muted
                            } else {
                                p.danger
                            })
                            .child(if later.is_some() {
                                format!("原任务  {message}")
                            } else {
                                message
                            }),
                    );
                }
                if later.is_none() {
                    result = result.child(self.retry_controls(control, task, index, cx));
                }
            }
            if let Some(target) = delivered.and_then(|row| row.destination.as_deref()) {
                let label = if reversed {
                    "撤销前目标"
                } else if delivered.is_some_and(|row| row.replaced) {
                    "后续目标（含替换）"
                } else {
                    "后续目标"
                };
                result = result.child(result_path(label, target, control, p));
            }
            if let Some(new) = latest
                && let Some(job) = follow_up
            {
                let error = new.first_error.or_else(|| {
                    (new.outcome == TransferOutcome::NotStarted
                        && job.error_count > 0
                        && job.unstarted_count == job.transfer_count)
                        .then_some(0)
                });
                if let Some(index) = error
                    && let Some(message) = self.result_error(&job.id, index, &new.source)
                {
                    result = result.child(
                        div()
                            .text_xs()
                            .text_color(p.danger)
                            .child(format!("后续任务  {message}")),
                    );
                }
                if let Some(index) = new.first_error {
                    result = result.child(self.retry_controls(control, job, index, cx));
                }
            }
            details = details.child(result);
        }
        details
    }
}
