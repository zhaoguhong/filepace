//! Startup reports have no reliable completed count. Offer a read-only
//! metadata check, optional byte comparison and separate removal confirmation.
mod compare;
use super::*;
use filepace_engine::{
    RecoveryGroup, RecoveryLocation, RecoveryOverview, RecoveryPage, RecoveryState,
};
use outcomes::result_path;
use std::sync::Arc;

const PER_PAGE: usize = 3;

pub(super) struct Check {
    id: String,
    start: usize,
    page: Option<Result<RecoveryPage, String>>,
    cancel: Cancel,
    confirm: bool,
    full: bool,
    overview: Option<RecoveryOverview>,
    group: Option<RecoveryGroup>,
    comparisons: compare::Comparisons,
}

enum Inspection {
    Page(RecoveryPage),
    All(RecoveryOverview),
}

impl Check {
    fn count(&self, total: usize) -> usize {
        self.overview
            .as_ref()
            .map_or(total, |scan| scan.count(self.group))
    }

    fn select(&mut self, group: Option<RecoveryGroup>, start: usize) {
        let Some(scan) = &self.overview else { return };
        self.comparisons.stop();
        // A refresh may empty the current group. Return to All in that case.
        self.group = group.filter(|_| scan.count(group) > 0);
        let last = scan.count(self.group).saturating_sub(1) / PER_PAGE * PER_PAGE;
        self.start = start.min(last);
        self.confirm = false;
        self.page = Some(Ok(scan.page(self.group, self.start, PER_PAGE)));
    }

    pub(super) fn back(&mut self) -> bool {
        if self.comparisons.stop() || std::mem::take(&mut self.confirm) {
            return true;
        }
        if self.overview.is_some() && self.group.is_some() {
            self.select(None, 0);
            return true;
        }
        false
    }
}

impl Drop for Check {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl TaskUi {
    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn recovery_group_size(&self) -> Option<usize> {
        let state = self.recovery.as_ref()?;
        Some(state.overview.as_ref()?.count(state.group))
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn recovery_start(&self) -> Option<usize> {
        let check = self.recovery.as_ref()?;
        check.page.as_ref()?.as_ref().ok().map(|_| check.start)
    }
}

impl Files {
    pub(in crate::ui) fn recovery_key(
        &mut self,
        key: &str,
        mods: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = &self.task_ui.recovery else {
            return false;
        };
        let Some(task) = self.tasks.iter().find(|task| task.id == state.id) else {
            return false;
        };
        let Some(next) = page_key(
            key,
            mods,
            state.start,
            state.count(task.recovery_count),
            PER_PAGE,
        ) else {
            return false;
        };
        if !state.confirm && next != state.start && !(state.full && state.overview.is_none()) {
            self.recovery_go(next, cx);
        }
        true
    }

    fn recovery_go(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(state) = &mut self.task_ui.recovery else {
            return;
        };
        if state.overview.is_some() {
            state.select(state.group, start);
            cx.notify();
        } else if !state.full {
            let id = state.id.clone();
            self.check_interruption(id, start, false, cx);
        }
    }

    fn check_interruption(&mut self, id: String, start: usize, full: bool, cx: &mut Context<Self>) {
        let cancel = Cancel::default();
        let engine = self.engine.clone();
        self.task_ui.retry = None;
        let group = self
            .task_ui
            .recovery
            .as_ref()
            .filter(|s| full && s.id == id)
            .and_then(|s| s.group);
        self.task_ui.recovery = Some(Check {
            id: id.clone(),
            start,
            page: None,
            cancel: cancel.clone(),
            confirm: false,
            full,
            overview: None,
            comparisons: Default::default(),
            group,
        });
        cx.spawn(async move |this, cx| {
            let token = cancel.clone();
            let page = cx
                .background_executor()
                .spawn(async move {
                    if full {
                        engine
                            .inspect_all_recovery(&id, &token)
                            .map(Inspection::All)
                    } else {
                        engine
                            .inspect_recovery(&id, start, PER_PAGE, &token)
                            .map(Inspection::Page)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(state) = &mut this.task_ui.recovery
                    && Arc::ptr_eq(&state.cancel, &cancel)
                {
                    match page {
                        Ok(Inspection::All(overview)) => {
                            state.overview = Some(overview);
                            state.select(group, start);
                        }
                        Ok(Inspection::Page(page)) => state.page = Some(Ok(page)),
                        Err(error) => state.page = Some(Err(error)),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn recovery_card(&self, i: usize, task: &FileTask, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let id = task.id.clone();
        let count = task.recovery_count;
        let card = col().gap_1().p_3().rounded_md().bg(p.sidebar);
        if count == 0 {
            return card
                .child(div().text_color(p.danger).child("恢复记录需要检查"))
                .child(
                    div()
                        .text_xs()
                        .child(task.errors.first().cloned().unwrap_or_default()),
                )
                .child(
                    row()
                        .gap_2()
                        .child(
                            button(("hide-interruption", i), "", "暂时隐藏", p)
                                .test_support()
                                .bg(p.surface)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(e) = this.engine.hide_unverified_recovery(&id) {
                                        this.message = e;
                                    }
                                    this.tasks = this.engine.task_summaries();
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child("下次打开 Filepace 时会再次检查。"),
                        ),
                );
        }
        card.child(
            row()
                .gap_2()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{} · 中断后待核对", kind(task))),
                )
                .child(div().flex_1())
                .child(
                    button(
                        ("review-interruption", i),
                        "search",
                        &format!("核对 {count} 项…"),
                        p,
                    )
                    .test_support()
                    .bg(p.surface)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.check_interruption(id.clone(), 0, false, cx);
                        this.dialog_focus.focus(w, cx);
                    })),
                ),
        )
        .child(result_path("记录目标", Path::new(&task.current), i, p))
        .child(
            div()
                .text_xs()
                .text_color(p.muted)
                .child("上次操作中断，完成情况未知。核对位置或对比内容都不会改动文件。"),
        )
    }

    fn recovery_location(
        &self,
        label: &'static str,
        location: &RecoveryLocation,
        i: usize,
        pair_member: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let (status, present) = match location.state {
            RecoveryState::File(bytes) => (format!("文件 · {}", display_size(bytes)), true),
            RecoveryState::Folder => ("文件夹".into(), true),
            RecoveryState::Link => ("链接".into(), true),
            RecoveryState::Placeholder => ("云端占位".into(), true),
            RecoveryState::Missing => ("未找到".into(), false),
            RecoveryState::Unknown => ("无法核实".into(), false),
        };
        let path = location.path.clone();
        let open_folder = !pair_member && location.state == RecoveryState::Folder;
        let available = present
            && path.file_name().is_some()
            && (pair_member
                || matches!(
                    location.state,
                    RecoveryState::Folder | RecoveryState::File(_)
                ));
        let key = if pair_member {
            "locate-interruption"
        } else {
            "inspect-supporting-file"
        };
        row()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(result_path(label, &path, i, p)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(if present { p.text } else { p.muted })
                    .child(status),
            )
            .when(available, |el| {
                el.child(
                    button(
                        (key, i),
                        "",
                        if open_folder {
                            "新标签页查看"
                        } else {
                            "定位"
                        },
                        p,
                    )
                    .test_support()
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if open_folder {
                            // A staging folder is hidden in its parent.
                            // Open it directly without changing either pane's filters.
                            this.dismiss(w, cx);
                            let side = this.browser.active_pane;
                            this.navigate(side, |b| b.new_tab(side, path.clone()));
                        } else {
                            this.locate_result(&path, w, cx);
                        }
                    })),
                )
            })
    }

    pub(super) fn recovery_page(&self, state: &Check, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let mut content = col().gap_1().p_3();
        let back = button("recovery-back", "", "返回任务列表", p)
            .test_support()
            .on_click(cx.listener(|this, _, w, cx| {
                this.task_ui.recovery = None;
                this.dialog_focus.focus(w, cx);
                cx.notify();
            }));
        let Some(task) = self.tasks.iter().find(|t| t.id == state.id) else {
            return content
                .child("这条记录已在另一窗口移除。")
                .child(row().child(back));
        };
        let start = state.start;
        if state.full && state.page.is_none() {
            return content
                .child(row().child(back))
                .child("正在检查全部位置… 按 Esc 可停止检查并返回。");
        }
        let count = state.count(task.recovery_count);
        let end = (start + PER_PAGE).min(count);
        let page_button = |key: &'static str, title: &'static str, offset| {
            button(key, "", title, p)
                .test_support()
                .on_click(cx.listener(move |this, _, _, cx| this.recovery_go(offset, cx)))
        };
        let inspect = |key: &'static str, title: &'static str, full: bool| {
            let id = task.id.clone();
            button(key, "", title, p)
                .test_support()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.check_interruption(id.clone(), start, full, cx);
                }))
        };
        content = content.child(
            row()
                .gap_2()
                .flex_wrap()
                .child(back)
                .when(!state.confirm, |el| {
                    el.child(inspect(
                        "recovery-refresh",
                        if state.full {
                            "重新检查全部"
                        } else {
                            "重新检查"
                        },
                        state.full,
                    ))
                })
                .when(!state.full && !state.confirm && count > PER_PAGE, |el| {
                    el.child(inspect("recovery-scan", "检查全部位置", true))
                })
                .when(
                    !state.confirm
                        && !state.comparisons.busy()
                        && state.group.is_none()
                        && matches!(state.page, Some(Ok(_))),
                    |el| {
                        el.child(
                            button("recovery-remove", "check", "已核对，移除记录…", p)
                                .test_support()
                                .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                    if ev.click_count() == 1
                                        && let Some(state) = &mut this.task_ui.recovery
                                    {
                                        state.confirm = true;
                                        cx.notify();
                                    }
                                })),
                        )
                    },
                )
                .child(div().flex_1())
                .when(start > 0, |el| {
                    el.child(page_button(
                        "recovery-prev",
                        "上一页",
                        start.saturating_sub(PER_PAGE),
                    ))
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(format!("{}–{end} / {count}", start + 1)),
                )
                .when(end < count, |el| {
                    el.child(page_button("recovery-next", "下一页", end))
                }),
        );
        let page = match &state.page {
            None => return content.child("正在检查当前位置…"),
            Some(Err(e)) => return content.child(div().text_color(p.danger).child(e.clone())),
            Some(Ok(page)) => page,
        };
        if let Some(overview) = state.overview.as_ref().filter(|_| !state.confirm) {
            use RecoveryGroup::*;
            let mut filters = row().gap_1().flex_wrap().text_xs();
            for (key, title, group) in [
                ("positions-all", "全部", None),
                ("positions-source", "只在来源", Some(SourceOnly)),
                ("positions-target", "只在目标", Some(TargetOnly)),
                ("positions-both", "两处都有", Some(Both)),
                ("positions-neither", "两处都找不到", Some(Neither)),
                ("positions-uncertain", "需核实", Some(Uncertain)),
            ] {
                let n = overview.count(group);
                if n == 0 {
                    continue;
                }
                filters = filters.child(
                    button(key, "", &format!("{title} {n}"), p)
                        .test_support()
                        .when(state.group == group, |el| {
                            el.bg(p.selected).text_color(p.accent)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(state) = &mut this.task_ui.recovery {
                                state.select(group, 0);
                                cx.notify();
                            }
                        })),
                );
            }
            content = content.child(filters);
        }
        if state.confirm {
            let id = task.id.clone();
            content = content
                .child(div().text_color(p.danger).text_xs().child(format!(
                    "将移除整条记录，共 {count} 项。来源、目标、暂存文件和备份都会保留。"
                )))
                .child(
                    row()
                        .gap_2()
                        .child(
                            button("recovery-cancel", "", "取消", p)
                                .test_support()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.task_ui.cancel_confirmation();
                                    cx.notify();
                                })),
                        )
                        .child(
                            button("recovery-confirm", "", "确认移除记录", p)
                                .test_support()
                                .text_color(p.danger)
                                .on_click(cx.listener(move |this, ev: &ClickEvent, w, cx| {
                                    if ev.click_count() != 1 {
                                        return;
                                    }
                                    match this.engine.acknowledge_recovery(&id) {
                                        Ok(()) => {
                                            this.task_ui.recovery = None;
                                            this.tasks = this.engine.task_summaries();
                                            this.dialog_focus.focus(w, cx);
                                        }
                                        Err(error) => {
                                            if let Some(state) = &mut this.task_ui.recovery {
                                                state.confirm = false;
                                                state.page = Some(Err(error));
                                            }
                                        }
                                    }
                                    cx.notify();
                                })),
                        ),
                );
        }
        content = content.child(div().text_xs().truncate().child(format!(
            "{}中断前的记录  {}",
            kind(task),
            page.phase
        )));
        if !state.confirm {
            let hint =
                if state.comparisons.busy() {
                    "正在读取两处的文件。按 Esc 停止对比，原文件会保留。"
                } else if page.backup.as_ref().is_some_and(|b| {
                    matches!(b.state, RecoveryState::File(_) | RecoveryState::Folder)
                }) {
                    "请先核对旧目标备份和当前目标。移除记录不会还原旧目标。"
                } else if page.items.iter().any(|item| item.can_compare()) {
                    "点「对比内容」可逐字节比较两个文件。文件有变化时请重新检查。"
                } else if state.full {
                    "分组显示上次检查时的位置。重新接入磁盘或文件有变化时，点「重新检查全部」。"
                } else {
                    "这里只显示检查时的位置。重新接入磁盘或文件有变化时，点「重新检查」。"
                };
            content = content.child(div().text_xs().text_color(p.muted).child(hint));
        }
        if let Some(backup) = &page.backup {
            content = content.child(self.recovery_location("旧目标备份", backup, 0, false, cx));
        }
        if let Some(stage) = &page.stage {
            content = content.child(self.recovery_location("暂存位置", stage, 1, false, cx));
        }
        for (i, item) in page.items.iter().enumerate() {
            let mut entry = col().px_2().py_1().rounded_md().bg(p.sidebar);
            if let Some(source) = &item.source {
                entry =
                    entry.child(self.recovery_location("来源", source, (start + i) * 2, true, cx));
            }
            let target =
                self.recovery_location("目标", &item.target, (start + i) * 2 + 1, true, cx);
            let mut line = row().gap_2().child(target.flex_1().min_w_0());
            if let Some(label) = self.comparison_label(state, item, cx) {
                line = line.child(label);
            }
            entry = entry.child(line);
            if let Some(error) = self.comparison_error(state, item) {
                entry = entry.child(div().text_xs().text_color(p.danger).child(error.to_owned()));
            }
            content = content.child(entry);
        }
        content
    }
}
