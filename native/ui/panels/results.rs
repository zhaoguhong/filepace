use super::rows::{Rows, virtual_rows};
use super::*;
use filepace_engine::{Comparison, DifferenceKind};
use gpui::TestSupportExt;
use std::sync::Arc;

pub(in crate::ui) struct DuplicatesView {
    data: tools::Duplicates,
    rows: Rows,
}

impl DuplicatesView {
    pub(in crate::ui) fn assistant_rows(&self) -> (&tools::Duplicates, &[usize]) {
        (&self.data, &self.rows.visible)
    }

    pub(in crate::ui) fn panel(mut data: tools::Duplicates) -> Panel {
        let rows = Rows::new(std::mem::take(&mut data.keys));
        Panel::Duplicates(Box::new(Self { data, rows }))
    }
    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn verified(&self) -> bool {
        self.data.verified
    }
    pub(in crate::ui) fn filter(&mut self, value: &str) {
        self.rows.filter(value, |_| true);
    }
}

pub(in crate::ui) struct CompareView {
    data: Arc<Comparison>,
    rows: Rows,
    from: usize,
    category: Option<DifferenceKind>,
    eligible: usize,
    review: Option<(Vec<usize>, UniformListScrollHandle)>,
    error: Option<String>,
}

impl CompareView {
    pub(in crate::ui) fn assistant_rows(&self) -> Option<(&Comparison, &[usize])> {
        (!self.confirming()).then_some((&self.data, &self.rows.visible))
    }

    fn new(data: Comparison, keys: Vec<String>, from: usize) -> Self {
        let mut view = Self {
            data: data.into(),
            rows: Rows::new(keys),
            from,
            category: None,
            eligible: 0,
            review: None,
            error: None,
        };
        view.filter("");
        view
    }

    pub(in crate::ui) fn filter(&mut self, text: &str) {
        if self.confirming() {
            return;
        }
        let category = self.category;
        let rows = self.data.rows();
        self.rows.filter(text, |i| {
            category.map_or(rows[i].kind() != DifferenceKind::Same, |kind| {
                rows[i].kind() == kind
            })
        });
        self.eligible = self
            .rows
            .visible
            .iter()
            .filter(|&&i| rows[i].can_copy(self.from))
            .count();
    }

    fn direction(&mut self, side: usize) {
        if side != self.from {
            self.from = side;
            self.rows.selected.clear();
            self.eligible = self
                .rows
                .visible
                .iter()
                .filter(|&&i| self.data.rows()[i].can_copy(side))
                .count();
        }
    }

    fn toggle_all(&mut self) {
        if self.rows.selected.len() == self.eligible {
            self.rows.selected.clear();
        } else {
            self.rows.selected = self
                .rows
                .visible
                .iter()
                .copied()
                .filter(|&i| self.data.rows()[i].can_copy(self.from))
                .collect();
        }
    }

    fn indices(&self) -> &[usize] {
        self.review
            .as_ref()
            .map_or(&self.rows.visible, |(indices, _)| indices)
    }

    pub(super) fn confirming(&self) -> bool {
        self.review.is_some()
    }

    pub(super) fn cancel_confirmation(&mut self) -> bool {
        self.error = None;
        self.review.take().is_some()
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn counts(&self) -> (usize, usize) {
        (self.rows.visible.len(), self.rows.selected.len())
    }
}

fn location(label: &'static str, path: &Path, peer: Option<&Path>, p: Palette) -> Div {
    let full = path.display().to_string();
    row()
        .gap_1()
        .flex_1()
        .min_w_0()
        .text_xs()
        .child(
            div()
                .text_color(p.accent)
                .font_weight(FontWeight::SEMIBOLD)
                .child(label),
        )
        .child(
            div()
                .id(label)
                .flex_1()
                .truncate()
                .text_ellipsis_middle()
                .aria_label(full.clone())
                .child(peer.map_or_else(|| full.clone(), |other| paired_location(path, other)))
                .tooltip(move |w, cx| {
                    gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                }),
        )
}

enum ResultSource {
    Duplicates,
    Comparison,
}

fn file_actions(
    index: usize,
    path: PathBuf,
    preview: bool,
    source: ResultSource,
    cx: &Context<Files>,
) -> Div {
    let p = colors(cx);
    let file = path.clone();
    // Keep an in-progress comparison and its copy decisions open.
    let internal = matches!(source, ResultSource::Duplicates);
    let (symbol, tip) = if internal {
        ("folder-open", "在 Filepace 中定位")
    } else if cfg!(windows) {
        ("external-link", "在资源管理器中显示")
    } else {
        ("external-link", "在访达中显示")
    };
    row()
        .gap_1()
        .when(preview, |el| {
            el.child(
                glyph(("preview-row", index), "eye", "快速预览", p)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.preview_result(file.clone(), w, cx);
                    }))
                    .test_support(),
            )
        })
        .child(
            glyph(("reveal-row", index), symbol, tip, p)
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    if internal {
                        this.locate_result(&path, w, cx);
                    } else {
                        cx.reveal_path(&path);
                    }
                }))
                .test_support(),
        )
}

impl Files {
    pub(in crate::ui) fn compare_folders(
        &mut self,
        content: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (left, right, from) = match &self.panel {
            Panel::Compare(view) => (
                view.data.root(0).to_owned(),
                view.data.root(1).to_owned(),
                view.from,
            ),
            _ => (
                self.browser.tab(0).path.clone(),
                self.browser.tab(1).path.clone(),
                self.browser.active_pane,
            ),
        };
        self.input
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.focus.focus(window, cx);
        self.prepare_cancellable(
            if content {
                "正在逐块核对同名文件的内容…"
            } else {
                "正在对比两个目录…"
            },
            cx,
            move |cancel| {
                let data = Comparison::read(&left, &right, content, cancel)?;
                let keys = data
                    .rows()
                    .iter()
                    .map(|row| row.name().to_string_lossy().to_lowercase())
                    .collect();
                Ok((data, keys))
            },
            move |(data, keys)| Panel::Compare(Box::new(CompareView::new(data, keys, from))),
        );
        cx.notify();
    }

    fn review_comparison(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Panel::Compare(view) = &mut self.panel else {
            return;
        };
        if view.rows.selected.is_empty() {
            return;
        }
        if let Some((indices, _)) = &view.review {
            let result = self
                .engine
                .copy_compared(view.data.clone(), view.from, indices.clone());
            match result {
                Err(error) => view.error = Some(error),
                Ok(id) => {
                    self.submitted(Ok(id));
                    self.dismiss(window, cx);
                    self.panel = Panel::Tasks;
                }
            }
        } else {
            self.focus.focus(window, cx);
            view.review = Some((
                view.rows.selected.iter().copied().collect(),
                Default::default(),
            ));
        }
        cx.notify();
    }

    pub(super) fn ask_results_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let p = colors(cx);
        let b = button(
            "ask-results",
            "sparkles",
            if self.chat.busy() {
                "助手回复中"
            } else {
                "AI 分析"
            },
            p,
        )
        .text_color(p.accent)
        .bg(p.selected);
        if self.chat.busy() {
            inactive(b).test_support()
        } else {
            b.on_click(cx.listener(|this, _, w, cx| this.discuss_results(w, cx)))
                .test_support()
        }
    }

    pub(super) fn duplicates_panel(
        &self,
        view: &DuplicatesView,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let report = &view.data;
        let count = view.rows.visible.len();
        col()
            .gap_2()
            .p_3()
            .child(
                row()
                    .gap_2()
                    .child(location("范围", &report.root, None, p))
                    .child(self.ask_results_button(cx))
                    .child(
                        button(
                            "verify-duplicates",
                            "refresh-cw",
                            if report.verified {
                                "重新逐字节核对"
                            } else {
                                "重新扫描并逐字节复核"
                            },
                            p,
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            let Panel::Duplicates(view) = &this.panel else {
                                return;
                            };
                            let root = view.data.root.clone();
                            this.focus.focus(w, cx);
                            let query = this.input.read(cx).value().to_string();
                            this.prepare_cancellable(
                                "正在重新扫描并逐字节核对所有候选文件…",
                                cx,
                                move |cancel| tools::duplicates(&root, true, cancel),
                                move |data| {
                                    let mut panel = DuplicatesView::panel(data);
                                    if let Panel::Duplicates(view) = &mut panel {
                                        view.filter(&query);
                                    }
                                    panel
                                },
                            );
                            cx.notify();
                        }))
                        .test_support(),
                    ),
            )
            .child(
                row()
                    .gap_2()
                    .text_xs()
                    .text_color(p.muted)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.accent)
                            .child(if report.verified {
                                "已逐字节核对"
                            } else {
                                "大小与 SHA-256 相同"
                            }),
                    )
                    .child(format!(
                        "{} 组 · 共 {} 项 · 跳过 {} 项",
                        report.groups,
                        report.items.len(),
                        report.skipped
                    )),
            )
            .child(div().text_xs().text_color(p.muted).child(format!(
                "按每组保留一份计算，重复内容共 {}。硬链接等因素会影响实际占用。",
                display_size(report.extra)
            )))
            .child(
                row()
                    .gap_2()
                    .child("文件名或路径")
                    .child(
                        div().flex_1().child(
                            Input::new(&self.input)
                                .cleanable(true)
                                .aria_label("搜索重复文件"),
                        ),
                    )
                    .child(format!("显示 {count} 项")),
            )
            .child(virtual_rows(
                "duplicate-list",
                count,
                &view.rows.scroll,
                (window.viewport_size().height - px(304.))
                    .clamp(px(110.), px(490.))
                    .min(px((count.max(2) * 55) as f32)),
                |this, i, cx| {
                    let Panel::Duplicates(view) = &this.panel else {
                        return None;
                    };
                    let index = *view.rows.visible.get(i)?;
                    let item = view.data.items.get(index)?;
                    let p = colors(cx);
                    let full = item.path.display().to_string();
                    Some(
                        row()
                            .h(px(55.))
                            .w_full()
                            .px_2()
                            .gap_2()
                            .rounded_md()
                            .when(item.group % 2 == 1, |el| el.bg(p.sidebar))
                            .child(this.result_art(&view.rows.images, index, &item.path, cx))
                            .child(
                                col()
                                    .w(px(140.))
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_color(p.accent)
                                            .child(format!("第 {} 组", item.group)),
                                    )
                                    .child(div().text_xs().text_color(p.muted).child(format!(
                                        "{} 份 · 多 {}",
                                        item.count,
                                        display_size(
                                            item.size.saturating_mul((item.count - 1) as u64)
                                        )
                                    ))),
                            )
                            .child(
                                col()
                                    .gap_1()
                                    .flex_1()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_ellipsis_middle()
                                            .child(name(&item.path)),
                                    )
                                    .child(
                                        div()
                                            .id(("dupe-path", index))
                                            .text_xs()
                                            .truncate()
                                            .text_ellipsis_middle()
                                            .text_color(p.muted)
                                            .child(full.clone())
                                            .tooltip(move |w, cx| {
                                                gpui::component::tooltip::Tooltip::new(full.clone())
                                                    .build(w, cx)
                                            }),
                                    ),
                            )
                            .child(display_size(item.size))
                            .child(file_actions(
                                index,
                                item.path.clone(),
                                true,
                                ResultSource::Duplicates,
                                cx,
                            )),
                    )
                },
                cx,
            ))
    }
}

impl Files {
    pub(super) fn comparison_panel(
        &self,
        view: &CompareView,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        use DifferenceKind::*;
        let p = colors(cx);
        let content = view.data.by_content();
        let selected = view.rows.selected.len();
        let count = view.indices().len();
        let review = view.confirming();
        let from = view.from;
        let direction = if from == 0 {
            "从左复制到右"
        } else {
            "从右复制到左"
        };
        let mut body = col().p_3().gap_2().child(
            row()
                .gap_3()
                .bg(p.sidebar)
                .rounded_md()
                .p_2()
                .child(location(
                    if review {
                        if from == 0 { "来源" } else { "目标" }
                    } else {
                        "左栏"
                    },
                    view.data.root(0),
                    Some(view.data.root(1)),
                    p,
                ))
                .child(icon(
                    if from == 0 {
                        "arrow-right"
                    } else {
                        "arrow-left"
                    },
                    16.,
                    p.accent,
                ))
                .child(location(
                    if review {
                        if from == 1 { "来源" } else { "目标" }
                    } else {
                        "右栏"
                    },
                    view.data.root(1),
                    Some(view.data.root(0)),
                    p,
                )),
        );
        if !review {
            let mode = |id: &'static str, label: &'static str, deep: bool| {
                button(id, "", label, p)
                    .when(content == deep, |el| {
                        el.bg(p.selected).text_color(p.accent).aria_selected(true)
                    })
                    .when(content != deep, |el| {
                        el.on_click(
                            cx.listener(move |this, _, w, cx| this.compare_folders(deep, w, cx)),
                        )
                    })
                    .test_support()
            };
            let mut categories = row().gap_1().text_xs();
            for (i, (label, kind)) in [
                ("差异与待核对", None),
                ("仅左", Some(Left)),
                ("仅右", Some(Right)),
                ("有差异", Some(Changed)),
                ("同名目录", Some(Folder)),
                ("未核对", Some(Unchecked)),
                (
                    if content {
                        "内容相同"
                    } else {
                        "属性相同"
                    },
                    Some(Same),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                categories = categories.child(
                    button(("diff-kind", i), "", label, p)
                        .when(view.category == kind, |el| {
                            el.bg(p.selected).text_color(p.accent)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Panel::Compare(view) = &mut this.panel {
                                view.category = kind;
                                match kind {
                                    Some(Left) => view.direction(0),
                                    Some(Right) => view.direction(1),
                                    _ => {}
                                }
                                view.filter(&this.input.read(cx).value());
                                cx.notify();
                            }
                        }))
                        .test_support(),
                );
            }
            body = body
                .child(
                    row()
                        .gap_2()
                        .child(mode("compare-meta", "属性对比", false))
                        .child(mode("compare-content", "核对内容", true))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(p.muted)
                                .child(if content {
                                    "逐字节核对当前层的同名普通文件"
                                } else {
                                    "当前层级，按类型、大小和修改时间对比"
                                }),
                        )
                        .child(self.ask_results_button(cx))
                        .child(
                            glyph("refresh-compare", "refresh-cw", "重新对比", p).on_click(
                                cx.listener(move |this, _, w, cx| {
                                    this.compare_folders(content, w, cx)
                                }),
                            ),
                        ),
                )
                .child(
                    row()
                        .gap_2()
                        .child(categories)
                        .child(div().flex_1())
                        .child(icon("search", 15., p.muted))
                        .child(
                            div().w(px(148.)).child(
                                Input::new(&self.input)
                                    .cleanable(true)
                                    .aria_label("筛选差异文件名"),
                            ),
                        ),
                );
        } else {
            body = body
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{direction}  ·  {selected} 项")),
                )
                .child(div().text_xs().text_color(p.muted).child(
                    "文件夹会连同内部内容复制。同名文件会逐项询问，不会删除目标独有的项目。",
                ));
        }
        let all = selected > 0 && selected == view.eligible;
        let height = (window.viewport_size().height - px(if review { 326. } else { 356. }))
            .clamp(px(110.), px(448.))
            .min(px((count.max(2) * 55) as f32));
        let scroll = view.review.as_ref().map_or(&view.rows.scroll, |(_, s)| s);
        body = body
            .child(
                row()
                    .gap_2()
                    .px_2()
                    .text_xs()
                    .text_color(p.muted)
                    .when(!review, |el| {
                        el.child(
                            glyph(
                                "select-diff",
                                if all { "square-check" } else { "square" },
                                if all {
                                    "取消全选"
                                } else {
                                    "全选当前方向可复制项"
                                },
                                p,
                            )
                            .when(view.eligible == 0, inactive)
                            .when(view.eligible > 0, |el| {
                                el.on_click(cx.listener(|this, _, _, cx| {
                                    if let Panel::Compare(view) = &mut this.panel {
                                        view.toggle_all();
                                        cx.notify();
                                    }
                                }))
                            })
                            .test_support(),
                        )
                    })
                    .child(div().flex_1().child(format!("名称  ·  {count} 项")))
                    .child(div().w(px(192.)).child("左栏"))
                    .child(div().w(px(192.)).child("右栏")),
            )
            .child(virtual_rows(
                "compare-rows",
                count,
                scroll,
                height,
                Self::comparison_row,
                cx,
            ));
        let submit = button(
            "copy-diff",
            if review {
                "check"
            } else {
                if from == 0 {
                    "arrow-right"
                } else {
                    "arrow-left"
                }
            },
            if review {
                "确认复制"
            } else {
                "核对复制范围"
            },
            p,
        )
        .when(selected == 0, inactive)
        .when(selected > 0, |el| {
            el.bg(p.selected)
                .text_color(p.accent)
                .on_click(cx.listener(|this, _, w, cx| this.review_comparison(w, cx)))
        })
        .test_support();
        let switch = |side: usize| {
            button(
                ("diff-direction", side),
                "",
                if side == 0 {
                    "左 → 右"
                } else {
                    "右 → 左"
                },
                p,
            )
            .aria_label(if side == 0 {
                "从左复制到右"
            } else {
                "从右复制到左"
            })
            .when(from == side, |el| el.bg(p.selected).text_color(p.accent))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Panel::Compare(view) = &mut this.panel {
                    view.direction(side);
                    cx.notify();
                }
            }))
            .test_support()
        };
        body.when_some(view.error.clone(), |el, e| {
            el.child(div().text_color(p.danger).text_xs().child(e))
        })
        .child(
            row()
                .border_t_1()
                .border_color(p.line)
                .pt_2()
                .gap_2()
                .when(!review, |el| {
                    el.child(switch(0)).child(switch(1)).child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("已选 {selected} 项，可复制 {} 项", view.eligible)),
                    )
                })
                .child(div().flex_1())
                .when(review, |el| {
                    el.child(
                        button("back-diff", "chevron-left", "返回对比", p)
                            .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx))),
                    )
                })
                .child(submit),
        )
    }

    fn comparison_row(&self, i: usize, cx: &Context<Self>) -> Option<Div> {
        use DifferenceKind::*;
        let Panel::Compare(view) = &self.panel else {
            return None;
        };
        let index = *view.indices().get(i)?;
        let item = &view.data.rows()[index];
        let p = colors(cx);
        let side = |side: usize| {
            let mut cell = row().gap_1().w(px(192.)).flex_shrink_0();
            if let Some(info) = item.info(side) {
                let path = view.data.path(index, side);
                if info.size.is_some()
                    && let Some(path) = &path
                {
                    cell =
                        cell.child(self.result_art(&view.rows.images, index * 2 + side, path, cx));
                }
                let modified = info
                    .modified
                    .map(|time| {
                        use chrono::Datelike;
                        let local = chrono::DateTime::<chrono::Local>::from(time);
                        let format = if local.year() == chrono::Local::now().year() {
                            "%m-%d %H:%M"
                        } else {
                            "%Y-%m-%d"
                        };
                        local.format(format).to_string()
                    })
                    .unwrap_or_default();
                cell = cell.child(
                    col()
                        .gap_1()
                        .flex_1()
                        .child(
                            info.size
                                .map(display_size)
                                .unwrap_or_else(|| info.kind.into()),
                        )
                        .child(
                            div()
                                .id(("compare-time", index * 2 + side))
                                .truncate()
                                .text_color(p.muted)
                                .text_xs()
                                .child(modified)
                                .when_some(info.modified, |el, time| {
                                    el.tooltip(move |w, cx| {
                                        gpui::component::tooltip::Tooltip::new(
                                            chrono::DateTime::<chrono::Local>::from(time)
                                                .format("%Y-%m-%d %H:%M:%S")
                                                .to_string(),
                                        )
                                        .build(w, cx)
                                    })
                                }),
                        ),
                );
                if let Some(path) = path {
                    cell = cell.child(file_actions(
                        index * 2 + side,
                        path,
                        info.size.is_some(),
                        ResultSource::Comparison,
                        cx,
                    ));
                }
            } else {
                cell = cell.text_color(p.muted).child("—");
            }
            cell
        };
        let copy = item.can_copy(view.from);
        let review = view.confirming();
        let checked = view.rows.selected.contains(&index);
        let label = match item.kind() {
            Left => "仅左侧",
            Right => "仅右侧",
            Changed if !copy => "类型不同，需单独处理",
            Changed => "有差异",
            Same if view.data.by_content() => "内容相同",
            Same => "属性相同，未核对内容",
            Folder => "同名文件夹，未检查内部",
            Unchecked => "无法核对或不支持的项目",
        };
        let name = item.name().to_string_lossy().into_owned();
        let line = row()
            .id(("compare-row", index))
            .gap_2()
            .w_full()
            .h(px(55.))
            .px_2()
            .rounded_md()
            .aria_label(name.clone())
            .aria_selected(checked)
            .when(checked && !review, |el| el.bg(p.selected))
            .when(!checked || review, |el| el.hover(move |s| s.bg(p.hover)))
            .when(!review, |el| {
                el.child(row().w(px(30.)).justify_center().when(copy, |el| {
                    el.child(icon(
                        if checked { "square-check" } else { "square" },
                        16.,
                        if checked { p.accent } else { p.muted },
                    ))
                }))
            })
            .when(copy && !review, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Panel::Compare(view) = &mut this.panel
                            && !view.confirming()
                            && view.rows.visible.get(i) == Some(&index)
                            && view.data.rows()[index].can_copy(view.from)
                        {
                            view.rows.toggle(index);
                            cx.notify();
                        }
                    }))
            })
            .child(
                col()
                    .flex_1()
                    .gap_1()
                    .child(
                        div()
                            .id(("diff-name", index))
                            .truncate()
                            .text_ellipsis_middle()
                            .child(name.clone())
                            .tooltip(move |w, cx| {
                                gpui::component::tooltip::Tooltip::new(name.clone()).build(w, cx)
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if copy { p.accent } else { p.muted })
                            .child(label),
                    ),
            )
            .child(side(0))
            .child(side(1));
        Some(div().child(line.test_support()))
    }
}
