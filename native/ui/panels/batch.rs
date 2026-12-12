use super::{rows::virtual_rows, *};
use filepace_engine::{RenameIssue, RenamePreview, UndoRenamePreview};
use gpui::TestSupportExt;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Number,
    Replace,
    Affix,
}

impl Mode {
    fn fields(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Number => ("编号模板", None),
            Self::Replace => ("查找文字", Some("替换为（留空即移除）")),
            Self::Affix => ("前缀", Some("后缀")),
        }
    }
}

#[derive(Clone)]
pub(in crate::ui) struct Rule {
    mode: Mode,
    first: String,
    second: String,
}

impl Rule {
    pub(in crate::ui) fn number(template: String) -> Self {
        Self {
            mode: Mode::Number,
            first: template,
            second: String::new(),
        }
    }

    pub(in crate::ui) fn replace(find: String, replace: String) -> Self {
        Self {
            mode: Mode::Replace,
            first: find,
            second: replace,
        }
    }

    pub(in crate::ui) fn affix(prefix: String, suffix: String) -> Self {
        Self {
            mode: Mode::Affix,
            first: prefix,
            second: suffix,
        }
    }

    pub(in crate::ui) fn target(
        &self,
        path: &Path,
        folder: bool,
        index: usize,
    ) -> Result<String, String> {
        let file = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("名称包含无法编辑的字符")?;
        let stem = if folder {
            file
        } else {
            path.file_stem().and_then(|s| s.to_str()).unwrap_or(file)
        };
        let mut result = match self.mode {
            Mode::Number => self
                .first
                .replace("{n}", &format!("{:03}", index + 1))
                .replace("{name}", stem),
            Mode::Replace if self.first.is_empty() => return Err("请输入要查找的文字".into()),
            Mode::Replace => stem.replace(&self.first, &self.second),
            Mode::Affix => format!("{}{}{}", self.first, stem, self.second),
        };
        if result.trim().is_empty() {
            return Err("名称不能为空".into());
        }
        result.push_str(&file[stem.len()..]);
        Ok(result)
    }
}

pub(in crate::ui) struct BatchView {
    entries: Arc<[(PathBuf, bool)]>,
    mode: Mode,
    template: Entity<InputState>,
    find: Entity<InputState>,
    replace: Entity<InputState>,
    prefix: Entity<InputState>,
    suffix: Entity<InputState>,
    checking: Option<Arc<()>>,
    preview: Option<RenamePreview>,
    issue: Option<RenameIssue>,
    scroll: UniformListScrollHandle,
}

impl BatchView {
    fn active(&self) -> (&Entity<InputState>, Option<&Entity<InputState>>) {
        match self.mode {
            Mode::Number => (&self.template, None),
            Mode::Replace => (&self.find, Some(&self.replace)),
            Mode::Affix => (&self.prefix, Some(&self.suffix)),
        }
    }

    fn rule(&self, cx: &App) -> Rule {
        let (first, second) = self.active();
        Rule {
            mode: self.mode,
            first: first.read(cx).value().to_string(),
            second: second
                .map(|s| s.read(cx).value().to_string())
                .unwrap_or_default(),
        }
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn ready(&self) -> (Option<usize>, Option<usize>) {
        (
            self.preview.as_ref().map(|p| p.changes().len()),
            self.issue.as_ref().and_then(|issue| issue.index),
        )
    }

    fn invalidate(&mut self) {
        self.preview = None;
        self.checking = None;
        self.issue = None;
    }
}

fn check(
    engine: Engine,
    items: &[(PathBuf, bool)],
    rule: Rule,
    token: &std::sync::Weak<()>,
) -> Result<RenamePreview, RenameIssue> {
    let mut edits = Vec::with_capacity(items.len());
    for (index, (path, folder)) in items.iter().enumerate() {
        if token.strong_count() == 0 {
            return Err(RenameIssue {
                index: None,
                message: "已取消".into(),
            });
        }
        let name = rule
            .target(path, *folder, index)
            .map_err(|message| RenameIssue {
                index: Some(index),
                message,
            })?;
        edits.push((path.clone(), name));
    }
    engine.check_batch_rename(edits)
}

impl Files {
    pub(in crate::ui) fn open_batch(
        &mut self,
        selected: Vec<(PathBuf, bool)>,
        pattern: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_batch_rule(selected, Rule::number(pattern.to_owned()), window, cx);
    }

    pub(in crate::ui) fn open_batch_rule(
        &mut self,
        selected: Vec<(PathBuf, bool)>,
        rule: Rule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if selected.len() > 10_000 {
            self.message = "每次最多改名 10,000 项，请缩小选择范围".into();
            return;
        }
        if selected
            .iter()
            .any(|(p, _)| p.parent() != selected[0].0.parent())
        {
            self.message = "请选择同一文件夹中的项目进行批量改名".into();
            return;
        }
        let mut field = |placeholder: &'static str, initial: &str| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(initial.to_string())
            });
            cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
                let Panel::Batch(view) = &mut this.panel else {
                    return;
                };
                let (a, b) = view.active();
                if a != input && b != Some(input) {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        view.invalidate();
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.check_batch(cx),
                    _ => {}
                }
            })
            .detach();
            input
        };
        let initial = |mode, fallback| {
            if rule.mode == mode {
                (rule.first.as_str(), rule.second.as_str())
            } else {
                (fallback, "")
            }
        };
        let (template, _) = initial(Mode::Number, "{n}-{name}");
        let (find, replace) = initial(Mode::Replace, "");
        let (prefix, suffix) = initial(Mode::Affix, "");
        let view = BatchView {
            entries: selected.into(),
            mode: rule.mode,
            template: field("编号模板", template),
            find: field("查找文字", find),
            replace: field("替换为（留空即移除）", replace),
            prefix: field("前缀", prefix),
            suffix: field("后缀", suffix),
            checking: None,
            preview: None,
            issue: None,
            scroll: Default::default(),
        };
        view.active().0.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        self.panel = Panel::Batch(Box::new(view));
        cx.notify();
    }

    fn check_batch(&mut self, cx: &mut Context<Self>) {
        let Panel::Batch(view) = &mut self.panel else {
            return;
        };
        if view.checking.is_some() {
            return;
        }
        view.invalidate();
        let engine = self.engine.clone();
        let items = view.entries.clone();
        let rule = view.rule(cx);
        let token = Arc::downgrade(view.checking.insert(Arc::new(())));
        let worker_token = token.clone();
        let job = cx
            .background_executor()
            .spawn(async move { check(engine, &items, rule, &worker_token) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Panel::Batch(view) = &mut this.panel else {
                    return;
                };
                if token.strong_count() == 0 {
                    return;
                }
                view.checking = None;
                match result {
                    Ok(preview) => view.preview = Some(preview),
                    Err(issue) => {
                        if let Some(index) = issue.index {
                            view.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                        }
                        view.issue = Some(issue);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn rename_row(&self, index: usize, cx: &Context<Self>) -> Option<Div> {
        let p = colors(cx);
        let (from, to, issue) = match &self.panel {
            Panel::Batch(view) => {
                let (path, folder) = view.entries.get(index)?;
                let rule = view.rule(cx);
                let value = rule.target(path, *folder, index);
                (
                    name(path),
                    value.unwrap_or_else(|_| "—".into()),
                    view.issue.as_ref().and_then(|e| e.index) == Some(index),
                )
            }
            Panel::UndoBatch(preview, _) => {
                let (from, to) = preview.changes().nth(index)?;
                (name(from), name(to), false)
            }
            _ => return None,
        };
        let changed = from != to;
        let field = |key: &'static str, name: String, tint: gpui::Hsla| {
            div()
                .id((key, index))
                .min_w_0()
                .flex_1()
                .truncate()
                .text_ellipsis_middle()
                .text_color(tint)
                .child(name.clone())
                .tooltip(move |w, cx| {
                    gpui::component::tooltip::Tooltip::new(name.clone()).build(w, cx)
                })
        };
        Some(
            row()
                .w_full()
                .h(px(34.))
                .px_2()
                .gap_2()
                .when(index.is_multiple_of(2), |el| el.bg(p.sidebar))
                .when(issue, |el| el.bg(p.selected))
                .child(
                    div()
                        .w(px(42.))
                        .text_xs()
                        .text_color(if issue { p.danger } else { p.muted })
                        .child(format!("{}", index + 1)),
                )
                .child(field("rename-from", from, p.text))
                .child(icon(
                    if issue {
                        "triangle-alert"
                    } else {
                        "arrow-right"
                    },
                    15.,
                    if issue { p.danger } else { p.muted },
                ))
                .child(field(
                    "rename-to",
                    to,
                    if issue {
                        p.danger
                    } else if changed {
                        p.accent
                    } else {
                        p.muted
                    },
                )),
        )
    }

    pub(super) fn batch_panel(&self, view: &BatchView, window: &Window, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let count = view.entries.len();
        let height = (window.viewport_size().height - px(340.))
            .clamp(px(90.), px(372.))
            .min(px(count as f32 * 34.));
        let mut modes = row().gap_1();
        for (index, (mode, label)) in [
            (Mode::Number, "编号模板"),
            (Mode::Replace, "查找替换"),
            (Mode::Affix, "前缀和后缀"),
        ]
        .into_iter()
        .enumerate()
        {
            modes = modes.child(
                button(("rename-mode", index), "", label, p)
                    .when(mode == view.mode, |el| {
                        el.bg(p.selected).text_color(p.accent)
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Panel::Batch(view) = &mut this.panel {
                            if view.mode != mode {
                                view.mode = mode;
                                view.invalidate();
                            }
                            view.active().0.update(cx, |state, cx| {
                                state.focus(w, cx);
                                state.select_all(w, cx);
                            });
                            cx.notify();
                        }
                    }))
                    .test_support(),
            );
        }
        let (first, second) = view.active();
        let (label, other) = view.mode.fields();
        let field = |input: &Entity<InputState>, label: &'static str| {
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(input).cleanable(true).aria_label(label))
        };
        let note = match view.mode {
            Mode::Number => "{n} 表示从 001 开始的序号，{name} 表示原名。保留文件扩展名。",
            Mode::Replace => "区分大小写，替换全部匹配文字。保留文件扩展名。",
            Mode::Affix => "可只填一项。后缀会加在文件扩展名之前。",
        };
        let mut status = div().flex_1().text_xs();
        if let Some(issue) = &view.issue {
            let prefix = issue
                .index
                .map(|i| format!("第 {} 项 · ", i + 1))
                .unwrap_or_default();
            status = status
                .text_color(p.danger)
                .child(format!("{prefix}{}", issue.message));
        } else if let Some(preview) = &view.preview {
            status = status.text_color(p.accent).child(format!(
                "检查通过 · {} 项改名，{} 项不变",
                preview.changes().len(),
                count - preview.changes().len()
            ));
        } else {
            status = status
                .text_color(p.muted)
                .child(if view.checking.is_some() {
                    "正在检查重名和路径…"
                } else {
                    "预览随输入更新。按回车检查，确认后才会改名。"
                });
        }
        let apply = view
            .preview
            .as_ref()
            .map(|preview| format!("应用 {} 项改名", preview.changes().len()));
        col()
            .p_3()
            .gap_2()
            .child(
                modes
                    .child(div().flex_1())
                    .child(div().text_color(p.muted).child(format!("已选 {count} 项"))),
            )
            .child(
                row()
                    .gap_2()
                    .child(field(first, label))
                    .when_some(second.zip(other), |el, (input, label)| {
                        el.child(field(input, label))
                    }),
            )
            .child(div().text_xs().text_color(p.muted).child(note))
            .child(virtual_rows(
                "rename-rows",
                count,
                &view.scroll,
                height,
                Self::rename_row,
                cx,
            ))
            .child(
                row()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(p.line)
                    .child(status)
                    .when_some(view.issue.as_ref().and_then(|e| e.index), |el, index| {
                        el.child(
                            button("locate-rename", "", "定位冲突", p).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Panel::Batch(view) = &this.panel {
                                        view.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                    })
                    .child(
                        button("check-rename", "", "检查改名", p)
                            .when(apply.is_none(), |el| el.bg(p.selected).text_color(p.accent))
                            .when(view.checking.is_some(), inactive)
                            .on_click(cx.listener(|this, _, _, cx| this.check_batch(cx)))
                            .test_support(),
                    )
                    .when_some(apply, |el, text| {
                        el.child(
                            button("apply-rename", "check", &text, p)
                                .bg(p.selected)
                                .text_color(p.accent)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    let Panel::Batch(view) = &mut this.panel else {
                                        return;
                                    };
                                    let Some(preview) = view.preview.take() else {
                                        return;
                                    };
                                    match this.engine.batch_rename(preview) {
                                        Ok(id) => {
                                            this.submitted(Ok(id));
                                            this.dismiss(w, cx);
                                        }
                                        Err(message) => {
                                            view.issue = Some(RenameIssue {
                                                index: None,
                                                message,
                                            });
                                            cx.notify();
                                        }
                                    }
                                }))
                                .test_support(),
                        )
                    }),
            )
    }

    pub(super) fn undo_batch_panel(
        &self,
        preview: &UndoRenamePreview,
        scroll: &UniformListScrollHandle,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let count = preview.changes().len();
        let height = (window.viewport_size().height - px(260.))
            .clamp(px(90.), px(408.))
            .min(px(count as f32 * 34.));
        let parent = preview
            .changes()
            .next()
            .and_then(|(path, _)| path.parent())
            .unwrap_or(Path::new(""));
        col()
            .p_3()
            .gap_2()
            .child(
                div()
                    .text_color(p.muted)
                    .child(format!("将恢复 {count} 个原名 · {}", parent.display())),
            )
            .child(virtual_rows(
                "undo-rows",
                count,
                scroll,
                height,
                Self::rename_row,
                cx,
            ))
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.muted)
                            .child("执行前会再次核对全部项目，不会覆盖同名文件。"),
                    )
                    .child(
                        button("cancel-undo", "", "取消", p)
                            .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                    )
                    .child(
                        button("confirm-undo", "", "恢复原名", p)
                            .bg(p.selected)
                            .text_color(p.accent)
                            .on_click(cx.listener(|this, _, w, cx| {
                                if let Panel::UndoBatch(review, _) = std::mem::take(&mut this.panel)
                                {
                                    this.submitted(this.engine.undo_rename(review));
                                    this.dismiss(w, cx);
                                }
                            }))
                            .test_support(),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules_preserve_extensions_and_treat_a_dotted_directory_as_one_name() {
        let rule = |mode, first: &str, second: &str| Rule {
            mode,
            first: first.into(),
            second: second.into(),
        };
        let template = rule(Mode::Number, "{n}-{name}", "");
        assert_eq!(
            template
                .target(Path::new("图{n}.tar.gz"), false, 4)
                .unwrap(),
            "005-图{n}.tar.gz"
        );
        let affix = rule(Mode::Affix, "发-", "-终");
        assert_eq!(
            affix.target(Path::new("2026.04"), true, 0).unwrap(),
            "发-2026.04-终"
        );
        assert_eq!(
            affix.target(Path::new(".env"), false, 0).unwrap(),
            "发-.env-终"
        );
        assert_eq!(
            affix.target(Path::new("照片.heic"), false, 0).unwrap(),
            "发-照片-终.heic"
        );
        let replace = rule(Mode::Replace, "草稿", "");
        assert_eq!(
            replace
                .target(Path::new("草稿项目草稿.草稿"), false, 0)
                .unwrap(),
            "项目.草稿"
        );
        assert!(replace.target(Path::new("草稿.md"), false, 0).is_err());
        assert!(
            rule(Mode::Replace, "", "a")
                .target(Path::new("foo"), false, 0)
                .is_err()
        );
    }
}
