use super::*;
mod find;
mod history;
mod outcomes;
mod recovery;
mod review;
use filepace_engine::MoveUndo;
use review::Review;
const PAGE: usize = 5;
use filepace_engine::{Conflict, ConflictInfo, RetryBatch, TransferFilter};
use gpui::TestSupportExt;

#[derive(Default)]
pub(in crate::ui) struct TaskUi {
    all_for: Option<String>,
    replace_for: Option<String>,
    errors: Option<(String, usize)>,
    results: Option<(String, TransferFilter, usize)>,
    search: Option<find::ResultSearch>,
    retry: Option<(String, usize)>,
    review: Option<(Review, usize)>,
    recovery: Option<recovery::Check>,
    history: history::History,
}

fn page_key(
    key: &str,
    mods: gpui::Modifiers,
    start: usize,
    count: usize,
    size: usize,
) -> Option<usize> {
    if mods.alt || mods.platform || mods.control || mods.shift {
        return None;
    }
    let last = count.saturating_sub(1) / size * size;
    match key {
        "left" | "pageup" => Some(start.saturating_sub(size)),
        "right" | "pagedown" => Some((start + size).min(last)),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

fn kind(task: &FileTask) -> &'static str {
    match task.kind.as_str() {
        "mkdir" => "新建文件夹",
        "create" => "新建文件",
        "rename" => "改名",
        "move" => "移动",
        "copy" => "复制",
        "restore" => "恢复",
        "trash" => MOVE_TO_TRASH,
        "undo" => "撤销",
        "zip" => "压缩",
        "unzip" => "解压",
        "metadata" => "标签",
        _ => "文件操作",
    }
}

fn status(task: &FileTask) -> &'static str {
    match task.status.as_str() {
        "done"
            if task.skipped > 0
                && task.completed == 0
                && !task.has_partial
                && task.unfinished_count == task.transfer_count =>
        {
            "全部跳过"
        }
        "done" if task.skipped > 0 => "部分跳过",
        "done" => "已完成",
        "error" if task.failed_check.is_some() => "检查未通过",
        "error" if task.unstarted_count > 0 && task.unstarted_count == task.transfer_count => {
            "未执行"
        }
        "error" if task.completed > 0 || task.has_partial => "部分完成",
        "error" => "出错",
        "paused" => "已暂停",
        "cancelled" => "已取消",
        "conflict" => "名称冲突",
        "queued" => "排队中",
        "preparing" => "准备中",
        "pausing" => "正在暂停",
        "resuming" => "正在继续",
        _ => "进行中",
    }
}

fn totals(task: &FileTask) -> String {
    // The progress counter can include individual children of a merge.
    // A completely empty merge may finish without transferring a child.
    let unstarted = !task.active() && task.unstarted_count > 0;
    let mut parts = vec![
        if unstarted && task.unstarted_count == task.transfer_count {
            format!("共 {} 项，均未执行", task.transfer_count)
        } else if task.transfer_count > 0
            && !task.active()
            && (task.merge_count > 0 || task.completed > task.transfer_count as u64)
        {
            format!("完成 {} 项（含子项）", task.completed)
        } else if task.transfer_count > 0
            && task.status == "done"
            && task.completed == 0
            && task.unfinished_count == 0
        {
            format!("合并完成 {} 项", task.transfer_count)
        } else {
            format!("完成 {} 项", task.completed)
        },
    ];
    if task.skipped > 0 {
        parts.push(format!("跳过 {} 项", task.skipped));
    }
    if task.cancelled_item {
        parts.push("取消 1 项".into());
    }
    if unstarted && task.unstarted_count < task.transfer_count {
        parts.push(format!("未执行 {} 项", task.unstarted_count));
    }
    if task.replaced > 0 {
        parts.push(format!("替换 {} 项", task.replaced));
    }
    if task.error_count > 0 {
        parts.push(format!("{} 条错误", task.error_count));
    }
    if task.bytes > 0 && (task.active() || task.status == "done" && task.unfinished_count == 0) {
        parts.push(display_size(task.bytes));
    }
    parts.join("  ·  ")
}

pub(in crate::ui) fn task_notice(completed: &[&FileTask]) -> Option<String> {
    let interruptions = completed.iter().filter(|t| t.is_recovery()).count();
    if interruptions > 0 {
        return Some(format!(
            "有 {interruptions} 条中断记录，请在文件任务中核对来源和目标。"
        ));
    }
    let affected: Vec<_> = completed
        .iter()
        .filter(|task| {
            task.error_count > 0
                || task.skipped > 0
                || task.replaced > 0
                || task.status == "cancelled"
        })
        .collect();
    match affected.as_slice() {
        [] => None,
        [task] => {
            let mut message = format!("{}{}，{}", kind(task), status(task), totals(task));
            if let Some(index) = task.failed_check {
                message.push_str(&format!("  ·  请在文件任务中核对第 {} 项", index + 1));
            } else if task.has_partial {
                message.push_str("  ·  请在文件任务中核对来源和目标");
            } else if task.unfinished_count > 0 && task.transfer_count > 1 {
                message.push_str(&format!(
                    "  ·  在文件任务中查看未完成的 {} 项",
                    task.unfinished_count
                ));
            } else if let Some(error) = task.errors.first() {
                message.push_str(&format!("  ·  {error}"));
            }
            Some(message)
        }
        tasks => Some(format!(
            "{} 个任务有跳过、替换、取消或错误，请在文件任务中核对",
            tasks.len()
        )),
    }
}

fn info_line(info: Option<&ConflictInfo>) -> String {
    let Some(info) = info else {
        return "无法读取详细信息".into();
    };
    let mut line = info
        .size
        .map(display_size)
        .unwrap_or_else(|| info.kind.into());
    if let Some(modified) = info.modified {
        let time = chrono::DateTime::<chrono::Local>::from(modified);
        line.push_str(&format!("  ·  {}", time.format("%Y-%m-%d %H:%M:%S")));
    }
    line
}

impl TaskUi {
    // The engine is shared. A different window may clear the record or
    // consume a retry while this window is editing its filename filter.
    pub(in crate::ui) fn reconcile(&mut self, tasks: &[FileTask], engine: &Engine) {
        let gone = |id: &str| !tasks.iter().any(|task| task.id == id);
        if self.results.take_if(|(id, ..)| gone(id)).is_some() {
            self.search = None;
        }
        self.errors.take_if(|(id, _)| gone(id));
        self.retry
            .take_if(|(id, index)| engine.retry_destination(id, *index).is_none());
        let resolved = |id: &mut String| {
            !tasks
                .iter()
                .any(|task| task.conflict.as_ref().is_some_and(|c| c.id == *id))
        };
        self.all_for.take_if(resolved);
        self.replace_for.take_if(resolved);
        // Leave an open batch review visible with its invalidation message.
    }

    pub(super) fn review_title(&self) -> Option<&'static str> {
        if self.history.clear.is_some() {
            return Some("清理任务记录");
        }
        if self.recovery.is_some() {
            return Some("核对中断的文件任务");
        }
        self.review.as_ref().map(|(review, _)| match review {
            Review::Transfer(batch) if batch.after_cancel() => "核对剩余文件",
            Review::Transfer(_) => "核对重试文件",
            Review::Undo(_) => "核对撤销移动",
        })
    }

    pub(super) fn cancel_confirmation(&mut self) -> bool {
        if self.history.clear.take().is_some() {
            return true;
        }
        if let Some(state) = &mut self.recovery {
            if !state.back() {
                self.recovery = None;
            }
            return true;
        }
        self.replace_for.take().is_some()
            || self.retry.take().is_some()
            || self.review.take().is_some()
    }
}

impl Files {
    fn conflict(&self, i: usize, task: &FileTask, conflict: &Conflict, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let common = conflict.source.as_deref().is_some_and(|path| {
            path.file_name().is_some() && path.file_name() == conflict.destination.file_name()
        });
        let details = |label: &'static str, path: Option<&Path>, info: Option<&ConflictInfo>| {
            let mut card = col()
                .flex_1()
                .bg(p.surface)
                .p_2()
                .rounded_md()
                .gap_1()
                .child(div().text_xs().text_color(p.muted).child(label))
                .child(div().font_weight(FontWeight::MEDIUM).child(info_line(info)));
            if let Some(path) = path {
                let full = path.display().to_string();
                let parent = path.parent().unwrap_or(path);
                let peer = if path == conflict.destination {
                    conflict.source.as_deref()
                } else {
                    Some(conflict.destination.as_path())
                }
                .and_then(Path::parent);
                let location = peer.map_or_else(
                    || parent.display().to_string(),
                    |other| paired_location(parent, other),
                );
                if !common {
                    card = card.child(div().truncate().text_ellipsis_middle().child(name(path)));
                }
                card = card.child(
                    div()
                        .id((label, i))
                        .text_xs()
                        .text_color(p.muted)
                        .truncate()
                        .text_ellipsis_middle()
                        .aria_label(full.clone())
                        .child(location)
                        .tooltip(move |w, cx| {
                            gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                        }),
                );
            } else {
                card = card.child(div().text_xs().text_color(p.muted).child(
                    if task.kind == "restore" {
                        platform_label("来自废纸篓", "来自回收站")
                    } else {
                        "所选的多个项目"
                    },
                ));
            }
            card
        };
        let all = self.task_ui.all_for.as_ref() == Some(&conflict.id);
        let confirm = self.task_ui.replace_for.as_ref() == Some(&conflict.id);
        let mut choices = row().gap_2();
        if conflict.can_apply_all && !confirm {
            let token = conflict.id.clone();
            choices = choices.child(
                button(
                    ("apply-others", i),
                    if all { "square-check" } else { "square" },
                    "本任务后续同名普通文件也这样处理",
                    p,
                )
                .text_xs()
                .test_support()
                .when(all, |el| el.bg(p.selected).text_color(p.accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.task_ui.all_for = (!all).then(|| token.clone());
                    this.task_ui.replace_for = None;
                    cx.notify();
                })),
            );
        }
        if confirm {
            choices = choices.child(
                button(("cancel-replace", i), "chevron-left", "返回冲突选项", p)
                    .bg(p.surface)
                    .test_support()
                    .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx))),
            );
        }
        choices = choices.child(div().flex_1());
        for (label, decision) in [
            ("跳过", Decision::Skip),
            ("保留两者", Decision::KeepBoth),
            (
                if confirm { "确认替换" } else { "替换…" },
                Decision::Replace,
            ),
        ] {
            if confirm && decision != Decision::Replace {
                continue;
            }
            let id = task.id.clone();
            let token = conflict.id.clone();
            choices = choices.child(
                button((label, i), "", label, p)
                    .test_support()
                    .bg(p.surface)
                    .when(decision == Decision::Replace, |el| el.text_color(p.danger))
                    .when(decision == Decision::KeepBoth, |el| {
                        el.bg(p.selected).text_color(p.accent)
                    })
                    .on_click(cx.listener(move |this, ev: &ClickEvent, w, cx| {
                        if confirm && ev.click_count() != 1 {
                            return;
                        }
                        if decision == Decision::Replace && !confirm {
                            this.dialog_focus.focus(w, cx);
                            this.task_ui.replace_for = Some(token.clone());
                        } else {
                            if let Err(e) = this.engine.resolve(&id, &token, decision, all) {
                                this.message = e;
                            }
                            this.task_ui = Default::default();
                        }
                        cx.notify();
                    })),
            );
        }
        let warning = if all {
            format!(
                "替换会把本次及后续同名普通文件的原目标移到{TRASH_NAME}。撤销移动不会恢复原目标。"
            )
        } else if conflict
            .destination_info
            .as_ref()
            .is_some_and(|info| info.kind == "文件夹")
        {
            format!("替换会把目标文件夹及其全部内容移到{TRASH_NAME}。请先核对路径。")
        } else {
            format!("替换会把原目标移到{TRASH_NAME}。撤销移动不会恢复原目标。")
        };
        col()
            .gap_2()
            .when(common, |el| {
                el.child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(name(&conflict.destination)),
                )
            })
            .child(
                row()
                    .items_start()
                    .gap_2()
                    .child(details(
                        if task.kind == "unzip" {
                            "压缩包"
                        } else {
                            "来源"
                        },
                        conflict.source.as_deref(),
                        conflict.source_info.as_ref(),
                    ))
                    .child(details(
                        "目标位置已有",
                        Some(&conflict.destination),
                        conflict.destination_info.as_ref(),
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(if confirm { p.danger } else { p.muted })
                    .child(if confirm {
                        warning
                    } else {
                        "保留两者会给新项目自动加上序号，原目标保持不变。".to_owned()
                    }),
            )
            .child(choices)
    }

    fn retry_controls(
        &self,
        control_id: usize,
        task: &FileTask,
        index: usize,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let mut item = col().gap_1();
        if let Some(target) = self.engine.retry_destination(&task.id, index) {
            let id = task.id.clone();
            let confirm = self
                .task_ui
                .retry
                .as_ref()
                .is_some_and(|(key, pos)| *key == id && *pos == index);
            let verb = if task.kind == "move" {
                "确认移动"
            } else {
                "确认复制"
            };
            let handle = button(
                (
                    if confirm {
                        "confirm-retry"
                    } else {
                        "retry-file"
                    },
                    control_id,
                ),
                "refresh-cw",
                if confirm { verb } else { "仅重试此项…" },
                p,
            )
            .bg(p.surface)
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if confirm && ev.click_count() != 1 {
                    return;
                }
                if confirm {
                    this.task_ui.retry = None;
                    this.submitted(this.engine.retry_transfer(&id, index));
                    this.tasks = this.engine.task_summaries();
                } else {
                    this.task_ui.retry = Some((id.clone(), index));
                }
                cx.notify();
            }))
            .test_support();
            item = item
                .when(confirm, |el| {
                    el.child(div().text_color(p.muted).child(format!(
                        "重试目标为 {}。如有同名项目，会再次询问。",
                        target.display()
                    )))
                })
                .child(
                    row()
                        .gap_2()
                        .when(confirm, |el| {
                            el.child(
                                button(("cancel-retry", control_id), "", "取消", p).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.task_ui.retry = None;
                                        cx.notify();
                                    }),
                                ),
                            )
                        })
                        .child(handle),
                );
        }

        item
    }

    fn error_details(&self, i: usize, task: &FileTask, cx: &Context<Self>) -> Div {
        const PAGE: usize = 10;
        let p = colors(cx);
        let offset = self
            .task_ui
            .errors
            .as_ref()
            .filter(|(id, _)| *id == task.id)
            .map(|(_, n)| *n);
        let start = offset.unwrap_or(0);
        let mut details = col().gap_1().text_xs().text_color(p.danger);
        let errors = if offset.is_some() {
            self.engine.task_errors(&task.id, start, PAGE)
        } else {
            task.errors.iter().take(1).cloned().collect()
        };
        for (slot, error) in errors.into_iter().enumerate() {
            let index = start + slot;
            let item = col()
                .gap_1()
                .child(div().child(error))
                .child(self.retry_controls(i * PAGE + slot, task, index, cx));
            details = details.child(item);
        }
        let change = |label: &'static str, next: Option<usize>| {
            let id = task.id.clone();
            button((label, i), "", label, p)
                .bg(p.surface)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.task_ui.retry = None;
                    this.task_ui.errors = next.map(|n| (id.clone(), n));
                    cx.notify();
                }))
        };
        if task.error_count > 1 {
            details = details.child(
                row()
                    .gap_2()
                    .when(offset.is_none(), |el| {
                        el.child(change("查看全部错误", Some(0)))
                    })
                    .when(offset.is_some(), |el| el.child(change("收起错误", None)))
                    .when(start > 0, |el| {
                        el.child(change("上一页", Some(start.saturating_sub(PAGE))))
                    })
                    .when(offset.is_some() && start + PAGE < task.error_count, |el| {
                        el.child(change("下一页", Some(start + PAGE)))
                    })
                    .when(offset.is_some(), |el| {
                        el.child(format!(
                            "{}–{} / {}",
                            start + 1,
                            (start + PAGE).min(task.error_count),
                            task.error_count
                        ))
                    }),
            );
        }
        details
    }

    pub(super) fn task_list(&self, cx: &Context<Self>) -> Div {
        if let Some(review) = &self.task_ui.history.clear {
            return self.clear_review(review, cx);
        }
        if let Some(state) = &self.task_ui.recovery {
            return self.recovery_page(state, cx);
        }
        if let Some((review, start)) = &self.task_ui.review {
            return self.review_task(review, *start, cx);
        }
        let p = colors(cx);
        let mut list = col().gap_2().p_3();
        if self.tasks.is_empty() {
            return list.child("暂无文件任务");
        }
        let mut tasks = self.tasks.iter().collect::<Vec<_>>();
        tasks.sort_by_key(|task| {
            (
                task.conflict.is_none(),
                !task.active(),
                task.queue_position.map_or(0, |n| n + 1),
            )
        });
        if let Some(toolbar) = self.history_toolbar(&mut tasks, cx) {
            list = list.child(toolbar);
        }
        let undo = self.engine.preview_undo_move();
        for (i, t) in tasks.into_iter().enumerate() {
            if t.is_recovery() {
                list = list.child(self.recovery_card(i, t, cx));
                continue;
            }
            let mut card = col()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(p.sidebar)
                .child(
                    row()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if t.error_count > 0 {
                                    p.danger
                                } else if t.conflict.is_some() {
                                    p.accent
                                } else {
                                    p.text
                                })
                                .child(format!("{} · {}", kind(t), status(t))),
                        )
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(p.muted).child(totals(t))),
                )
                .when(
                    !t.current.is_empty()
                        && t.conflict.is_none()
                        && (t.active()
                            || t.transfer_count == 0
                            || self
                                .task_ui
                                .results
                                .as_ref()
                                .is_none_or(|(id, ..)| *id != t.id)),
                    |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .truncate()
                                .text_ellipsis_middle()
                                .child(t.current.clone()),
                        )
                    },
                );
            if let Some(total) = t
                .total_bytes
                .filter(|n| *n > 0 && t.conflict.is_none() && t.active())
            {
                let ratio = (t.bytes as f32 / total as f32).min(1.);
                card = card.child(
                    row()
                        .gap_2()
                        .text_xs()
                        .text_color(p.muted)
                        .child(
                            div().flex_1().rounded_full().h(px(4.)).bg(p.line).child(
                                div()
                                    .w(gpui::relative(ratio))
                                    .h_full()
                                    .rounded_full()
                                    .bg(p.accent),
                            ),
                        )
                        .child(format!("{:.0}%   共 {}", ratio * 100., display_size(total))),
                );
            }
            if t.active() && t.conflict.is_none() && !t.phase.is_empty() {
                card = card.child(div().text_xs().text_color(p.muted).child(t.phase.clone()));
            }
            if !t.active() && t.transfer_count > 0 {
                if t.move_undo != MoveUndo::NotUndone {
                    let complete = t.move_undo == MoveUndo::Undone;
                    card = card.child(
                        div()
                            .text_xs()
                            .text_color(if complete { p.muted } else { p.danger })
                            .child(if complete {
                                "已撤销这次移动。下方保留移动时的记录。"
                            } else {
                                "撤销尚未完成，请核对来源和目标。"
                            }),
                    );
                }
                card = card.child(self.transfer_results(i, t, cx));
            }
            if t.error_count > 0
                && self
                    .task_ui
                    .results
                    .as_ref()
                    .is_none_or(|(id, ..)| *id != t.id)
            {
                card = card.child(self.error_details(i, t, cx));
            }
            if let Some(conflict) = &t.conflict {
                card = card.child(self.conflict(i, t, conflict, cx));
            }
            // A later operation may have placed the original file back there.
            if self.tasks.first().is_some_and(|latest| latest.id == t.id)
                && !t.active()
                && let Some(path) = t.undo_conflict.clone()
            {
                card = card.child(
                    row()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            button(("undo-conflict", i), "folder-open", "定位同名项目", p)
                                .bg(p.surface)
                                .test_support()
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.locate_result(&path, w, cx)
                                })),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child("请先核对原位置的文件，处理后再撤销。"),
                        ),
                );
            }
            let mut buttons = row().gap_2();
            let can_review = undo
                .as_ref()
                .is_some_and(|preview| preview.task_id() == t.id)
                && self.task_ui.search.is_none();
            if can_review {
                let id = t.id.clone();
                buttons = buttons.child(
                    button(("review-move-undo", i), "undo-2", "核对撤销…", p)
                        .test_support()
                        .bg(p.surface)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(review) = this
                                .engine
                                .preview_undo_move()
                                .filter(|r| r.task_id() == id)
                            {
                                this.task_ui.retry = None;
                                this.task_ui.review = Some((Review::Undo(review), 0));
                                this.dialog_focus.focus(w, cx);
                            } else {
                                this.message = "撤销记录已变化，请重新核对".into();
                                this.tasks = this.engine.task_summaries();
                            }
                            cx.notify();
                        })),
                );
            }
            if t.replaced > 0 {
                card = card.child(div().text_xs().text_color(p.muted).child(format!(
                    "原目标已移到{TRASH_NAME}。撤销移动不会恢复原目标。"
                )));
                buttons = buttons.child(
                    self.dialog_control(
                        ("recover-original", i),
                        "trash",
                        platform_label("在废纸篓查找原目标", "在回收站查找原目标"),
                        Action::Bin,
                        cx,
                    )
                    .bg(p.surface),
                );
            }
            if let Some(position) = t.queue_position {
                buttons = buttons.child(format!("队列第 {} 项", position + 1));
                for (dir, label) in [("up", "上移"), ("down", "下移")] {
                    let id = t.id.clone();
                    buttons = buttons.child(button((dir, i), "", label, p).bg(p.surface).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Err(e) = this.engine.reorder(&id, dir) {
                                this.message = e;
                            }
                            cx.notify();
                        }),
                    ));
                }
            }
            if t.active() {
                for label in ["暂停", "继续", "取消任务"] {
                    if (label == "暂停" && (!t.can_pause || t.status == "paused"))
                        || (label == "继续" && t.status != "paused")
                    {
                        continue;
                    }
                    let id = t.id.clone();
                    buttons = buttons.child(
                        button((label, i), "", label, p)
                            .test_support()
                            .bg(p.surface)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let result = match label {
                                    "暂停" => this.engine.pause(&id),
                                    "继续" => this.engine.resume(&id),
                                    _ => this.engine.cancel(&id),
                                };
                                if let Err(e) = result {
                                    this.message = e;
                                }
                                cx.notify();
                            })),
                    );
                }
            }
            list = list.child(card.when(t.active() || t.replaced > 0 || can_review, |el| {
                el.child(buttons)
            }));
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_conflict_is_counted_separately_from_the_untouched_suffix() {
        let mut task = FileTask {
            status: "cancelled".into(),
            kind: "move".into(),
            transfer_count: 5,
            completed: 1,
            skipped: 1,
            cancelled_item: true,
            unstarted_count: 2,
            unfinished_count: 4,
            remaining_count: 3,
            ..Default::default()
        };
        assert_eq!(
            totals(&task),
            "完成 1 项  ·  跳过 1 项  ·  取消 1 项  ·  未执行 2 项"
        );
        let notice = task_notice(&[&task]).unwrap();
        assert!(notice.contains("取消 1 项") && notice.contains("未完成的 4 项"));
        task.cancelled_item = false;
        task.unstarted_count = 3;
        assert!(!totals(&task).contains("取消"));
    }

    #[test]
    fn partial_or_cancelled_staging_never_reports_bytes_as_moved() {
        let mut task = FileTask {
            status: "error".into(),
            kind: "move".into(),
            transfer_count: 1,
            unfinished_count: 1,
            has_partial: true,
            bytes: 2048,
            error_count: 1,
            ..Default::default()
        };
        assert_eq!(status(&task), "部分完成");
        assert_eq!(totals(&task), "完成 0 项  ·  1 条错误");
        assert!(task_notice(&[&task]).unwrap().contains("核对来源和目标"));
        task.status = "cancelled".into();
        task.error_count = 0;
        task.completed = 2;
        task.merge_count = 3;
        assert_eq!(totals(&task), "完成 2 项（含子项）");
        task.status = "done".into();
        task.completed = 1;
        task.skipped = 1;
        assert_eq!(totals(&task), "完成 1 项（含子项）  ·  跳过 1 项");
        assert_eq!(status(&task), "部分跳过");
    }

    #[test]
    fn skipped_items_are_never_reported_as_successes() {
        let mut task = FileTask {
            status: "done".into(),
            kind: "copy".into(),
            skipped: 1,
            ..Default::default()
        };
        let notice = task_notice(&[&task]).unwrap();
        assert!(notice.contains("全部跳过") && notice.contains("完成 0 项"));
        task.completed = 3;
        let notice = task_notice(&[&task]).unwrap();
        assert!(notice.contains("部分跳过") && notice.contains("跳过 1 项"));
        task.error_count = 108;
        task.status = "error".into();
        assert!(task_notice(&[&task]).unwrap().contains("108 条错误"));
    }
}
