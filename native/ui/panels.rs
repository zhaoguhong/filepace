use gpui::TestSupportExt;
mod layouts;
mod terminals;
pub(super) use layouts::SavedEdit;
mod settings;
pub(super) use settings::SettingsPage;
mod preview;
pub(super) use preview::Zoom;
mod batch;
pub(super) use batch::{BatchView, Rule as BatchRule};
mod archives;
mod commands;
pub(super) use commands::Commands;
mod results;
pub(super) use results::{CompareView, DuplicatesView};
mod tasks;
pub(super) use tasks::{TaskUi, task_notice};
mod rows;
mod trash;
pub(super) use trash::TrashView;

use super::*;
use gpui::{Div, FontWeight, rgba};

/// Collapse only a prefix shared by both locations. Keep at least the
/// last two components, including the folder that distinguishes each side.
/// The original absolute path is still available in each tooltip.
fn paired_location(path: &Path, other: &Path) -> String {
    if path != other
        && let Some(grandparent) = other.ancestors().nth(2)
        && let Some(common) = path
            .ancestors()
            .skip(2)
            .find(|p| p.parent().is_some() && grandparent.starts_with(p))
        && let Ok(suffix) = path.strip_prefix(common)
    {
        return Path::new("…").join(suffix).display().to_string();
    }
    path.display().to_string()
}

// Only dialog controls join the tab order. File panes keep Tab for
// switching sides, and command lists have their own arrow-key navigation.
pub(super) fn button(
    id: impl Into<gpui::ElementId>,
    key: &str,
    label: &str,
    p: Palette,
) -> gpui::Stateful<Div> {
    super::style::button(id, key, label, p)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.border_2().border_color(p.accent))
}

impl Files {
    pub(super) fn dialog_control(
        &self,
        id: impl Into<gpui::ElementId>,
        key: &str,
        label: &str,
        action: Action,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        button(id, key, label, colors(cx))
            .on_click(cx.listener(move |this, _, w, cx| this.act(action.clone(), w, cx)))
    }
    pub(super) fn dialog_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = event.keystroke.modifiers;
        if matches!(self.panel, Panel::Tasks)
            && !event.prefer_character_input
            && (self.task_ui.review_key(&event.keystroke.key, mods)
                || self.recovery_key(&event.keystroke.key, mods, cx))
        {
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.keystroke.key == "f"
            && !event.prefer_character_input
            && !event.is_held
            && !mods.alt
            && !mods.shift
            && !mods.function
            && shortcuts::primary_modifier(mods)
            && matches!(self.panel, Panel::Tasks)
            && self.task_ui.filter_visible(&self.tasks)
        {
            self.input.update(cx, |field, cx| {
                field.focus(w, cx);
                field.select_all(w, cx);
            });
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.keystroke.key != "tab"
            || self.explorer_visible()
            || event.prefer_character_input
            || mods.alt
            || mods.control
            || mods.platform
            || matches!(
                self.panel,
                Panel::None
                    | Panel::Editor(
                        Edit::Filter | Edit::Rename(_) | Edit::Folder | Edit::File | Edit::Group(_)
                    )
                    | Panel::Commands(_)
            )
        {
            return;
        }
        // Skip a background composer when the assistant is docked.
        for _ in 0..3 {
            if mods.shift {
                w.focus_prev(cx);
            } else {
                w.focus_next(cx);
            }
            if self.dialog_focus.contains_focused(w, cx) {
                break;
            }
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn cancel_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Panel::Updates {
            confirm_terminals, ..
        } = &mut self.panel
            && confirm_terminals.is_some()
        {
            *confirm_terminals = None;
            cx.notify();
            return;
        }
        if matches!(self.panel, Panel::EndTerminals(_)) {
            self.dismiss(window, cx);
            self.terminals.focus(window, cx);
            return;
        }
        if matches!(self.panel, Panel::Tasks)
            && (self.task_ui.cancel_confirmation() || self.clear_result_search(window, cx))
        {
            self.dialog_focus.focus(window, cx);
            cx.notify();
            return;
        }
        if matches!(self.panel, Panel::Settings(SettingsPage::License)) {
            self.show_settings(SettingsPage::About, window, cx);
            return;
        }
        if matches!(self.panel, Panel::SystemFavorite { manage: true, .. }) {
            self.exit_group_editor(window, cx);
            return;
        }
        if matches!(self.panel, Panel::ChatScope { .. }) {
            self.dismiss(window, cx);
            self.chat.focus(window, cx);
            return;
        }
        if let Panel::SavedEdit(edit) = &self.panel {
            let scroll = edit.scroll.clone();
            self.dismiss(window, cx);
            self.panel = Panel::Layouts(scroll);
            return;
        }
        if let Some(previous) = self.preview_return.take() {
            self.dismiss(window, cx);
            self.panel = *previous;
            return;
        }
        if let Panel::Compare(view) = &mut self.panel
            && view.cancel_confirmation()
        {
            cx.notify();
            return;
        }
        if matches!(
            self.panel,
            Panel::Editor(Edit::SidebarGroup(..))
                | Panel::RemoveGroup { .. }
                | Panel::ChooseGroup(_)
        ) {
            self.exit_group_editor(window, cx);
        } else {
            self.dismiss(window, cx);
        }
    }

    fn preview_controls(&self, cx: &Context<Self>) -> Div {
        let Some((path, source)) = &self.preview_source else {
            return row();
        };
        let p = colors(cx);
        let controls = row().gap_1();
        #[cfg(target_os = "macos")]
        let controls = controls.when(
            !matches!(&self.panel,Panel::Document{data,..} if !data.quick_look),
            |el| {
                el.child(
                    button("quick-look", "eye", "系统快速查看", p).on_click(cx.listener(
                        |this, _, _, cx| {
                            let Some((path, _)) = &this.preview_source else {
                                return;
                            };
                            let file = path.clone();
                            let worker = cx
                                .background_executor()
                                .spawn(async move { crate::preview::quick_look(&file) });
                            cx.spawn(async move |this, cx| {
                                if let Err(e) = worker.await {
                                    let _ = this.update(cx, |this, cx| {
                                        this.message = e;
                                        cx.notify();
                                    });
                                }
                            })
                            .detach();
                        },
                    )),
                )
            },
        );
        let locate = if cfg!(windows) {
            "在资源管理器中定位"
        } else {
            "在访达中显示"
        };
        let path = path.clone();
        controls
            .child(
                button("locate-preview", "external-link", locate, p)
                    .on_click(move |_, _, cx| cx.reveal_path(&path)),
            )
            .when(source.is_some(), |el| {
                el.child(
                    glyph("prev-file", "chevron-up", "上一个文件 · ↑", p)
                        .on_click(cx.listener(|this, _, w, cx| this.step_preview(false, w, cx))),
                )
                .child(
                    glyph("next-file", "chevron-down", "下一个文件 · ↓", p)
                        .on_click(cx.listener(|this, _, w, cx| this.step_preview(true, w, cx))),
                )
            })
    }

    pub(super) fn overlay(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let p = colors(cx);
        let mut body = col().gap(px(8.)).p_3();
        // GPUI stores the scroll offset under the element ID. A new panel
        // must not inherit the offset from the previous panel's long list.
        let (title, content_id) = match &self.panel {
            #[cfg(any(windows, test, feature = "ui-smoke"))]
            Panel::Explorer(_) => unreachable!(),
            Panel::None => unreachable!(),
            Panel::Loading(title, _) => (*title, "panel-loading"),
            Panel::Updates { .. } => {
                body = self.update_panel(cx);
                ("软件更新", "panel-updates")
            }
            Panel::Summary(summary) => {
                body = summary.render(cx);
                ("所选项目汇总", "panel-summary")
            }
            Panel::Extension(path, value) => {
                body = body
                    .child(div().child("更改扩展名可能导致原来的应用无法打开文件。"))
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(format!("{}  →  {}", name(path), value)),
                    )
                    .child(
                        row()
                            .justify_end()
                            .gap_2()
                            .child(
                                button("cancel-extension", "", "取消", p)
                                    .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                            )
                            .child(
                                button("change-extension", "check", "更改扩展名", p)
                                    .text_color(p.danger)
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        if let Panel::Extension(file, value) =
                                            std::mem::take(&mut this.panel)
                                        {
                                            this.dismiss(w, cx);
                                            if this
                                                .browser
                                                .single_entry(this.browser.active_pane)
                                                .is_some_and(|e| e.path == file)
                                            {
                                                this.submitted(this.engine.rename(file, value));
                                            }
                                        }
                                    }))
                                    .test_support(),
                            ),
                    );
                ("确认更改扩展名", "panel-extension")
            }
            Panel::Editor(Edit::Search) => {
                body = self.search_panel(cx);
                ("搜索当前文件夹和子文件夹", "panel-search")
            }
            Panel::Editor(edit) => {
                if let Edit::FolderAt(path) = edit {
                    body = body.child(
                        row().gap_2().child(icon("folder", 16., p.muted)).child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_ellipsis_middle()
                                .child(path.display().to_string()),
                        ),
                    );
                }
                if let Edit::SidebarGroup(None, GroupOrigin::Move(path)) = edit {
                    body = body.child(
                        row().gap_2().child(icon("folder", 16., p.muted)).child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_ellipsis_middle()
                                .child(name(path)),
                        ),
                    );
                }
                body = body.child(
                    Input::new(&self.input)
                        .cleanable(true)
                        .aria_label(edit.title()),
                );
                if matches!(edit, Edit::Tag(_)) {
                    body = body.child(self.tag_color_picker(cx));
                }
                if matches!(edit, Edit::SidebarGroup(..))
                    && let Some(error) = &self.sidebar_error
                {
                    body = body.child(div().text_xs().text_color(p.danger).child(error.clone()));
                }
                body = body.child(
                    row()
                        .justify_end()
                        .gap_2()
                        .child(
                            button("cancel", "", "取消", p)
                                .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx))),
                        )
                        .child(
                            button(
                                "confirm",
                                "",
                                if matches!(edit, Edit::SidebarGroup(None, GroupOrigin::Move(_))) {
                                    "新建并移入"
                                } else {
                                    "确定"
                                },
                                p,
                            )
                            .bg(p.selected)
                            .on_click(cx.listener(|this, _, w, cx| {
                                if let Panel::Editor(edit) = &this.panel {
                                    let value = this.input.read(cx).value().to_string();
                                    this.submit(edit.clone(), value, w, cx);
                                }
                            })),
                        ),
                );
                (edit.title(), "panel-editor")
            }
            Panel::Commands(view) => {
                body = self.command_palette(view, window, cx);
                ("搜索操作", "panel-commands")
            }
            Panel::Compare(view) => {
                body = self.comparison_panel(view, window, cx);
                (
                    if view.confirming() {
                        "核对复制范围"
                    } else {
                        "对比目录"
                    },
                    "panel-comparison",
                )
            }
            Panel::Duplicates(view) => {
                body = self.duplicates_panel(view, window, cx);
                ("检查重复文件", "panel-duplicates")
            }
            Panel::Report { title, report } => {
                body = body.child(div().text_sm().line_height(px(22.)).child(report.clone()));
                (*title, "panel-report")
            }
            Panel::Image { .. } => {
                body = self.image_panel(window, cx);
                ("快速预览", "panel-image")
            }
            Panel::Document { .. } => {
                body = self.document_panel(window, cx);
                ("快速预览", "panel-document")
            }
            Panel::Analysis(report, section) => {
                body = self.analysis(report, *section, cx);
                ("目录分析", "panel-analysis")
            }
            Panel::SystemFavorite { entries, pin, .. } => {
                body = self.favorite_warning(entries, *pin, cx);
                ("同步个人收藏", "panel-system-favorite")
            }
            Panel::ChooseGroup(path) => {
                body = self.group_picker(path, cx);
                ("移动收藏到分组", "panel-group-picker")
            }
            Panel::RemoveGroup { id, .. } => {
                body = self.remove_group_panel(id, cx);
                ("删除分组", "panel-remove-group")
            }
            Panel::TerminalPicker(directory) => {
                body = self.terminal_picker(directory, cx);
                ("在此打开终端", "panel-terminal-chooser")
            }
            Panel::EndTerminals(end) => {
                body = self.confirm_end(*end, cx);
                ("结束终端会话", "panel-end-terminals")
            }
            Panel::CustomTerminal { directory, program } => {
                body = self.confirm_terminal(program, directory, cx);
                ("启动自定义终端", "panel-custom-terminal")
            }
            Panel::GroupMove(_) => {
                body = self.group_move_panel(cx);
                ("核对分组移动", "panel-group-move")
            }
            Panel::ChatScope { .. } => {
                body = self.chat_scope(window, cx);
                ("本次发送内容", "panel-scope")
            }
            Panel::Settings(page) => {
                body = self.settings_body(*page, window, cx);
                ("设置", "panel-settings")
            }
            Panel::Layouts(scroll) => {
                body = self.layout_panel(scroll, window, cx);
                ("工作布局与搜索", "panel-layouts")
            }
            Panel::SavedEdit(edit) => {
                body = self.saved_edit_panel(edit, cx);
                (edit.title(), "panel-saved-edit")
            }
            Panel::Tasks => {
                body = self.task_list(cx);
                if let Some(title) = self.task_ui.review_title() {
                    (title, "panel-retry")
                } else {
                    ("文件任务", "panel-tasks")
                }
            }
            Panel::ConfirmTrash(preview) => {
                let paths = preview.paths();
                body = body.child(format!("将所选的 {} 个项目移到{TRASH_NAME}？", paths.len()));
                for path in paths.take(5) {
                    body = body.child(
                        div()
                            .text_color(p.muted)
                            .truncate()
                            .child(path.display().to_string()),
                    );
                }
                body = body.child(
                    row()
                        .justify_end()
                        .gap_2()
                        .child(
                            button("cancel-trash", "", "取消", p)
                                .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                        )
                        .child(
                            button("confirm-trash", "trash", MOVE_TO_TRASH, p)
                                .text_color(p.danger)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    if let Panel::ConfirmTrash(paths) =
                                        std::mem::take(&mut this.panel)
                                    {
                                        this.submitted(this.engine.trash_confirmed(paths));
                                        this.dismiss(w, cx);
                                    }
                                })),
                        ),
                );
                (MOVE_TO_TRASH, "panel-confirm-trash")
            }
            Panel::Archive(data, scroll) => {
                body = self.archive_preview(data, scroll, window, cx);
                ("压缩包预览", "panel-archive")
            }
            Panel::Extract {
                sources,
                destination,
                scroll,
            } => {
                body = self.extract_panel(sources, destination, scroll, window, cx);
                ("解压 ZIP", "panel-extract")
            }
            Panel::Batch(view) => {
                body = self.batch_panel(view, window, cx);
                ("批量改名", "panel-batch")
            }
            Panel::UndoBatch(preview, scroll) => {
                body = self.undo_batch_panel(preview, scroll, window, cx);
                ("撤销批量改名", "panel-undo-batch")
            }
            Panel::Trash(report) => {
                body = self.trash_panel(report, window, cx);
                (TRASH_NAME, "panel-trash")
            }
            Panel::Tags(paths, catalog, first) => {
                body = self.tag_panel(paths, catalog, first, cx);
                ("编辑文件标签", "panel-tags")
            }
        };
        let narrow = matches!(
            self.panel,
            Panel::Editor(_)
                | Panel::SavedEdit(_)
                | Panel::SystemFavorite { .. }
                | Panel::EndTerminals(_)
                | Panel::TerminalPicker(_)
                | Panel::Summary(_)
                | Panel::Extension(..)
                | Panel::ConfirmTrash(_)
                | Panel::ChooseGroup(_)
                | Panel::RemoveGroup { .. }
        );
        let limit = window.viewport_size().height - px(136.);
        let width = if matches!(self.panel, Panel::Image { .. } | Panel::Document { .. }) {
            preview::width(window)
        } else if matches!(self.panel, Panel::Settings(_)) {
            (window.viewport_size().width - px(48.)).min(px(692.))
        } else if matches!(self.panel, Panel::Compare(_) | Panel::Duplicates(_)) {
            (window.viewport_size().width - px(48.)).min(px(856.))
        } else if narrow {
            px(464.)
        } else {
            px(664.)
        };
        let title = if matches!(&self.panel, Panel::Document { .. } | Panel::Image { .. })
            && let Some((path, _)) = &self.preview_source
        {
            name(path)
        } else {
            title.to_owned()
        };
        let card = col()
            .track_focus(&self.dialog_focus)
            .w(width)
            .bg(p.surface)
            .border_1()
            .border_color(p.line)
            .rounded_xl()
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .h(px(46.))
                    .px_3()
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .child(title),
                    )
                    .when_some(self.settings_page(), |el, page| {
                        el.child(self.settings_tabs(page, cx)).child(div().flex_1())
                    })
                    .when(
                        self.preview_source.is_some()
                            && matches!(
                                self.panel,
                                Panel::Document { .. }
                                    | Panel::Image { .. }
                                    | Panel::Report { .. }
                                    | Panel::Archive(..)
                            ),
                        |el| el.child(self.preview_controls(cx)),
                    )
                    .child(
                        glyph("close-panel", "x", "关闭", p)
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(move |s| s.border_2().border_color(p.accent))
                            .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx))),
                    ),
            )
            .child(
                div()
                    .id(content_id)
                    .max_h(limit)
                    .overflow_y_scroll()
                    .child(body),
            );
        col()
            .absolute()
            .inset_0()
            .size_full()
            .bg(rgba(0x101a303d))
            .items_center()
            .when(matches!(self.panel, Panel::Commands(_)), |el| {
                el.pt(px(56.))
            })
            .when(!matches!(self.panel, Panel::Commands(_)), |el| {
                el.justify_center()
            })
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx)),
            )
            .child(card)
    }
}

#[cfg(test)]
mod location_tests {
    use super::*;

    #[test]
    fn paired_labels_keep_the_branch_that_differs() {
        let root = std::env::temp_dir().join("workspace");
        let left = root.join("本地/备份/照片/选片");
        let right = root.join("云端/备份/照片/选片");
        let l = paired_location(&left, &right);
        let r = paired_location(&right, &left);
        assert!(l.contains("本地") && r.contains("云端"));
        assert!(l.ends_with("选片") && r.ends_with("选片"));
        assert!(!l.contains("workspace"));
        let repeated = root.join("本地/本地/备份");
        let short = root.join("本地/备份");
        assert_ne!(
            paired_location(&short, &repeated),
            paired_location(&repeated, &short)
        );
        assert_eq!(paired_location(&left, &left), left.display().to_string());
        assert_ne!(paired_location(&left, &root), paired_location(&root, &left));
    }
}
