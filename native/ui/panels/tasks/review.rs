//! Read-only review of an exact set of files or the latest move journal.
use super::*;
use filepace_engine::{UndoMovePreview, UndoMoveStep};
use outcomes::result_path;

pub(super) enum Review {
    Transfer(RetryBatch),
    Undo(UndoMovePreview),
}

impl TaskUi {
    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn checked_files(&self) -> Option<usize> {
        match self.review.as_ref()? {
            (Review::Transfer(batch), _) => Some(batch.selected_count()),
            (Review::Undo(_), _) => None,
        }
    }

    pub(in crate::ui) fn review_key(&mut self, key: &str, mods: gpui::Modifiers) -> bool {
        let Some((review, start)) = &mut self.review else {
            return false;
        };
        if mods.alt {
            return false;
        }
        let count = match review {
            Review::Transfer(batch) => {
                if key == "a" && shortcuts::primary_modifier(mods) && batch.count() > 1 {
                    batch.select_all(!mods.shift);
                    return true;
                }
                batch.count()
            }
            Review::Undo(preview) => preview.count(),
        };
        let Some(next) = page_key(key, mods, *start, count, PAGE) else {
            return false;
        };
        *start = next;
        true
    }
}

impl Files {
    pub(super) fn review_task(&self, review: &Review, start: usize, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let (id, count) = match review {
            Review::Transfer(batch) => (batch.task_id(), batch.count()),
            Review::Undo(preview) => (preview.task_id(), preview.count()),
        };
        let steps = match review {
            Review::Undo(preview) => self.engine.undo_move_steps(preview, start, PAGE),
            Review::Transfer(_) => None,
        };
        let undo = matches!(review, Review::Undo(_));
        let selected = match review {
            Review::Transfer(batch) => batch.selected_count(),
            Review::Undo(_) => count,
        };
        let end = (start + PAGE).min(count);
        let back = button("cancel-batch-retry", "", "返回任务列表", p)
            .test_support()
            .on_click(cx.listener(|this, _, w, cx| {
                this.task_ui.review = None;
                this.dialog_focus.focus(w, cx);
                cx.notify();
            }));
        let mut content = col().gap_2().p_3();
        let Some(task) = self.tasks.iter().find(|task| {
            task.id == id
                && match review {
                    Review::Undo(_) => steps.is_some(),
                    Review::Transfer(batch) if batch.after_cancel() => {
                        task.remaining_count == batch.total_count()
                    }
                    Review::Transfer(batch) => task.retry_count == batch.total_count(),
                }
        }) else {
            return content
                .child(div().text_color(p.danger).child(if undo {
                    "任务记录已变化或有任务正在执行。请返回任务列表重新核对。"
                } else {
                    "有文件已另行提交或原任务已清除。请返回任务列表重新核对。"
                }))
                .child(row().child(back));
        };
        let verb = kind(task);
        let (title, help) = if undo {
            (
                format!("撤销这次移动，共 {count} 步"),
                if task.replaced > 0 {
                    platform_label(
                        "只移回本次移动的项目。被替换的旧文件仍需从废纸篓找回。",
                        "只移回本次移动的项目。被替换的旧文件仍需从回收站找回。",
                    )
                } else {
                    "按下列顺序撤销。执行前会检查原位置，遇到同名项目时停止，不覆盖已有文件。"
                },
            )
        } else if matches!(review, Review::Transfer(batch) if batch.after_cancel()) {
            (
                format!("取消后可继续{verb}的普通文件"),
                "只为勾选的文件新建任务。未选的文件可以稍后处理。源文件变更时不传输，重名时重新询问。",
            )
        } else {
            (
                format!("{verb}失败的普通文件"),
                "只重试勾选的文件。未选的文件可以稍后重试。源文件变更时不传输，重名时重新询问。",
            )
        };
        let title = if matches!(review, Review::Transfer(batch) if batch.filtered()) {
            format!("{title}（仅匹配项）")
        } else {
            title
        };
        let page = |id: &'static str, label: &'static str, offset: usize| {
            button(id, "", label, p)
                .test_support()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some((_, start)) = &mut this.task_ui.review {
                        *start = offset;
                    }
                    cx.notify();
                }))
        };
        content = content
            .child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().flex_1())
                    .when(start > 0, |el| {
                        el.child(page("batch-prev", "上一页", start.saturating_sub(PAGE)))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("{}–{end} / {count}", start + 1)),
                    )
                    .when(end < count, |el| {
                        el.child(page("batch-next", "下一页", end))
                    }),
            )
            .when_some(
                match review {
                    Review::Transfer(batch) => Some(batch.destination()),
                    Review::Undo(_) => None,
                },
                |el, destination| el.child(result_path("目标文件夹", destination, 0, p)),
            )
            .child(div().text_xs().text_color(p.muted).child(help))
            .child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .child(back)
                    .when(!undo && count > 1, |el| {
                        el.child(
                            button(
                                "review-select-all",
                                "",
                                if selected == count {
                                    "全部取消勾选"
                                } else {
                                    "全选"
                                },
                                p,
                            )
                            .test_support()
                            .on_click(cx.listener(
                                move |this, ev: &ClickEvent, _, cx| {
                                    if ev.click_count() == 1
                                        && let Some((Review::Transfer(batch), _)) =
                                            &mut this.task_ui.review
                                    {
                                        batch.select_all(selected != count);
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child(format!("已选 {selected} / {count} 项")),
                        )
                    })
                    .when(selected > 0, |el| {
                        el.child(
                            button(
                                if undo {
                                    "confirm-move-undo"
                                } else {
                                    "confirm-batch-retry"
                                },
                                if undo { "undo-2" } else { "refresh-cw" },
                                &if undo {
                                    format!("确认撤销全部 {count} 步")
                                } else {
                                    format!("确认{verb} {selected} 项")
                                },
                                p,
                            )
                            .test_support()
                            .bg(p.selected)
                            .text_color(p.accent)
                            .on_click(cx.listener(
                                |this, event: &ClickEvent, w, cx| {
                                    if event.click_count() != 1 {
                                        return;
                                    }
                                    if let Some((reviewed, _)) = this.task_ui.review.take() {
                                        this.submitted(match reviewed {
                                            Review::Transfer(batch) => {
                                                this.engine.retry_batch(batch)
                                            }
                                            Review::Undo(preview) => this.engine.undo_move(preview),
                                        });
                                        this.tasks = this.engine.task_summaries();
                                        this.task_ui = Default::default();
                                        this.dialog_focus.focus(w, cx);
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                    }),
            );
        if let Some(steps) = steps {
            for (i, step) in steps.iter().enumerate() {
                let (label, primary, original) = match step {
                    UndoMoveStep::MoveBack { current, original } => {
                        ("移回", current, Some(original))
                    }
                    UndoMoveStep::RecreateFolder(path) => ("重建原文件夹", path, None),
                    UndoMoveStep::RemoveIfEmpty(path) => ("仅为空时移除", path, None),
                    UndoMoveStep::RestorePermissions(path) => ("恢复权限", path, None),
                };
                content = content.child(
                    col()
                        .bg(p.sidebar)
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .child(
                            div()
                                .truncate()
                                .text_ellipsis_middle()
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!("{}.  {label}  {}", start + i + 1, name(primary))),
                        )
                        .child(result_path(
                            if original.is_some() { "从" } else { "路径" },
                            primary,
                            i,
                            p,
                        ))
                        .when_some(original, |el, to| el.child(result_path("回到", to, i, p))),
                );
            }
            return content;
        }
        let Review::Transfer(batch) = review else {
            return content;
        };
        for (i, source) in batch.sources().skip(start).take(PAGE).enumerate() {
            let index = start + i;
            let checked = batch.selected(index);
            content = content.child(
                row()
                    .id(("review-row", index))
                    .aria_label(source.to_string_lossy().into_owned())
                    .aria_selected(checked)
                    .test_support()
                    .bg(if checked && count > 1 {
                        p.selected
                    } else {
                        p.sidebar
                    })
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .when(count > 1, |el| {
                        el.role(gpui::Role::Button)
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(move |s| s.border_2().border_color(p.accent))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.hover))
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                if ev.click_count() == 1
                                    && let Some((Review::Transfer(batch), _)) =
                                        &mut this.task_ui.review
                                {
                                    batch.toggle(index);
                                    cx.notify();
                                }
                            }))
                            .child(icon(
                                if checked { "square-check" } else { "square" },
                                16.,
                                if checked { p.accent } else { p.muted },
                            ))
                    })
                    .child(
                        div()
                            .w(px(146.))
                            .flex_shrink_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{}.  {}", start + i + 1, name(source))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(result_path("来源", source, i, p)),
                    ),
            );
        }
        content
    }
}
