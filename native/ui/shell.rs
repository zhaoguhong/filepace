use super::*;
use gpui::{Div, ElementId, FontWeight, Stateful, TestSupportExt, relative};

#[derive(Clone, Copy, PartialEq)]
enum Resize {
    Sidebar,
    Panes,
    Chat,
}

// Keep the docking decision independent of the handle position, so a drag
// never switches the panel between overlay and docked layouts.
fn chat_layout(window: f32, sidebar: f32, split: bool, requested: f32) -> (f32, bool) {
    let available = window - sidebar;
    let floating = available < 940.;
    let max = if floating {
        window - 64.
    } else {
        available - if split { 536. } else { 400. }
    }
    .clamp(1., 840.);
    (requested.clamp(320_f32.min(max), max), floating)
}

impl Render for Resize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Keep the nearest differing folder visible when both panes end in the
/// same name. The arrow becomes an ellipsis for skipped components.
pub(super) fn distinguishing_parent<'a>(path: &'a Path, peer: &Path) -> Option<&'a Path> {
    if path == peer || path.file_name() != peer.file_name() {
        return None;
    }
    let mut other = peer.ancestors().skip(1);
    path.ancestors().skip(1).find(|p| {
        other
            .next()
            .is_none_or(|q| p.file_name() != q.file_name() || (p.parent().is_none() && *p != q))
    })
}

impl Files {
    pub(super) fn sidebar_width(&self) -> f32 {
        let preferences = &self.shared.borrow().profile.preferences;
        if preferences.show_sidebar {
            preferences.sidebar_width.clamp(154., 400.)
        } else {
            0.
        }
    }

    fn chat_layout(&self, window: &Window, width: f32) -> (f32, bool) {
        chat_layout(
            window.viewport_size().width.into(),
            self.sidebar_width(),
            self.browser.split,
            width,
        )
    }

    pub(super) fn dock_width(&self, window: &Window) -> f32 {
        if !self.chat.visible {
            return 0.;
        }
        let (width, floating) =
            self.chat_layout(window, self.shared.borrow().profile.preferences.chat_width);
        if floating { 0. } else { width }
    }
    fn workspace_width(&self, window: &Window) -> f32 {
        (f32::from(window.viewport_size().width) - self.sidebar_width() - self.dock_width(window))
            .max(1.)
    }

    fn ratio(&self, window: &Window) -> f32 {
        let min = (268. / self.workspace_width(window)).clamp(0.25, 0.5);
        self.split_ratio.clamp(min, 1. - min)
    }

    pub(super) fn pane_width(&self, side: usize, window: &Window) -> f32 {
        let width = self.workspace_width(window);
        if !self.browser.split {
            width
        } else if side == 0 {
            width * self.ratio(window)
        } else {
            width * (1. - self.ratio(window))
        }
    }

    fn separator(&self, mode: Resize, cx: &Context<Self>) -> Stateful<Div> {
        let p = colors(cx);
        let id = match mode {
            Resize::Panes => "pane-width",
            Resize::Sidebar => "side-width",
            Resize::Chat => "chat-width",
        };
        div()
            .id(id)
            .absolute()
            .top_0()
            .map(|el| {
                if mode == Resize::Chat {
                    el.left_0().w(px(7.))
                } else {
                    el.right_0().w(px(5.))
                }
            })
            .h_full()
            .cursor_col_resize()
            .hover(move |style| style.bg(p.selected))
            .on_drag(mode, |kind, _, _, cx| cx.new(|_| *kind))
            .on_drag_move(cx.listener(
                move |this, event: &gpui::DragMoveEvent<Resize>, window, cx| {
                    if *event.drag(cx) != mode {
                        return;
                    }
                    let x = f32::from(event.event.position.x);
                    match mode {
                        Resize::Sidebar => {
                            this.shared.borrow_mut().profile.preferences.sidebar_width =
                                x.clamp(154., 400.);
                            cx.refresh_windows();
                        }
                        Resize::Chat => {
                            let requested = f32::from(window.viewport_size().width) - x;
                            let (width, _) = this.chat_layout(window, requested);
                            this.shared.borrow_mut().profile.preferences.chat_width = width;
                            cx.refresh_windows();
                        }
                        Resize::Panes => {
                            this.split_ratio = ((x - this.sidebar_width())
                                / this.workspace_width(window))
                            .clamp(0.25, 0.75);
                            this.split_ratio = this.ratio(window);
                        }
                    }
                    this.last_resize = Some(std::time::Instant::now());
                    cx.notify();
                },
            ))
    }

    pub(super) fn control(
        &self,
        id: impl Into<ElementId>,
        key: &str,
        label: &str,
        action: Action,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        button(id, key, label, colors(cx))
            .on_click(cx.listener(move |this, _, window, cx| this.act(action.clone(), window, cx)))
    }

    fn toolbar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let side = self.browser.active_pane;
        let width = self.workspace_width(window);
        let wide = width >= 830.;
        let narrow = width < 690.;
        let tool = |key: &'static str, tip: &'static str, action: Action| {
            let enabled = self.can_run(&action);
            glyph(key, key, tip, p)
                .when(!enabled, inactive)
                .test_support()
                .when(enabled, |el| {
                    el.on_click(cx.listener(move |this, _, w, cx| this.act(action.clone(), w, cx)))
                })
        };
        let line = || div().w(px(1.)).mx(px(5.)).h(px(16.)).bg(p.line);
        let view_button = |mode: View, icon: &'static str, title| {
            tool(icon, title, Action::View(mode))
                .when(self.view(side) == mode, |el| el.bg(p.selected))
        };
        let pending = self.tasks.iter().filter(|task| task.active()).count();
        let desktop = self.shared.borrow();
        let external = desktop.profile.preferences.terminal_external;
        let (terminal_label, terminal_action) = if external {
            ("在外部终端打开", Action::Terminal(None))
        } else {
            ("显示或收起内置终端 · Ctrl+`", Action::ToggleTerminal)
        };
        let show_side = desktop.profile.preferences.show_sidebar;
        let show_tasks = show_side
            && desktop.profile.sidebar.visible("footer")
            && desktop.profile.sidebar.visible("footer:tasks");
        row()
            .px(px(if narrow { 6. } else { 14. }))
            .gap(px(if narrow { 2. } else { 4. }))
            .h(px(TOOLBAR_HEIGHT))
            .flex_shrink_0()
            .border_b_1()
            .border_color(p.line)
            .when(!show_side, |el| {
                el.child(tool("panel-left", "展开侧栏", Action::Sidebar))
            })
            .child(tool(
                "folder-plus",
                platform_label("新建文件夹 · ⇧⌘N", "新建文件夹 · Ctrl+Shift+N"),
                Action::Edit(Edit::Folder),
            ))
            .child(tool("file-plus", "新建文件", Action::Edit(Edit::File)))
            .when(self.engine.can_undo(), |el| {
                el.child(tool(
                    "undo-2",
                    platform_label("撤销 · ⌘Z", "撤销 · Ctrl+Z"),
                    Action::Undo,
                ))
            })
            .child(div().flex_1())
            .child(
                row()
                    .rounded(p.radius + px(2.))
                    .bg(p.sidebar)
                    .p(px(2.))
                    .child(view_button(View::List, "list", "列表"))
                    .child(view_button(View::Columns, "columns-3", "列视图"))
                    .child(view_button(View::Grid, "layout-grid", "图标")),
            )
            .when(!narrow, |el| {
                el.child(
                    self.control("split", "columns-2", "双栏", Action::Split, cx)
                        .aria_selected(self.browser.split)
                        .when(self.browser.split, |el| {
                            el.bg(p.selected).text_color(p.accent)
                        }),
                )
            })
            .when(narrow, |el| {
                el.child(
                    tool("columns-2", "切换双栏", Action::Split)
                        .when(self.browser.split, |el| el.bg(p.selected)),
                )
            })
            .child(line())
            .when(wide, |el| {
                el.child(self.control("find", "search", "搜索", Action::Edit(Edit::Search), cx))
            })
            .when(!wide, |el| {
                el.child(tool("search", "搜索", Action::Edit(Edit::Search)))
            })
            .when(!show_tasks, |el| {
                el.child(
                    tool("list-checks", "文件任务", Action::Tasks)
                        .when(pending > 0, |el| el.bg(p.selected)),
                )
            })
            .when(wide && !show_tasks && pending > 0, |el| {
                el.child(format!("{pending}"))
            })
            .child(
                row()
                    .rounded(p.radius)
                    .when(self.terminals.visible, |el| el.bg(p.selected))
                    .child(tool("terminal", terminal_label, terminal_action))
                    .child(
                        tool("chevron-down", "选择终端或管理终端", Action::TerminalPicker)
                            .min_w(px(18.))
                            .px_0(),
                    ),
            )
            .child(
                tool(
                    "sparkles",
                    platform_label("AI 助手 · ⌘J", "AI 助手 · Ctrl+J"),
                    Action::Assistant,
                )
                .when(self.chat.visible, |el| {
                    el.bg(p.selected).text_color(p.accent)
                }),
            )
            .child(tool(
                "ellipsis",
                platform_label("搜索操作 · ⌘K", "搜索操作 · Ctrl+K"),
                Action::Commands,
            ))
    }

    fn pane(&mut self, side: usize, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let pane = &self.browser.panes[side];
        let focused = self.browser.active_pane == side;
        let show_tabs = pane.tabs.len() > 1
            || (self.browser.split && self.browser.panes[1 - side].tabs.len() > 1);
        let tab = self.browser.tab(side);
        let control = |key: &'static str, tip: &'static str, action: Action| {
            let enabled = match action {
                Action::Back => tab.index > 0,
                Action::Forward => tab.index + 1 < tab.history.len(),
                Action::Up => tab.path.parent().is_some(),
                _ => true,
            };
            glyph((key, side), key, tip, p)
                .when(!enabled, inactive)
                .when(enabled, |el| {
                    el.on_click(cx.listener(move |this, _, w, cx| {
                        this.focus_pane(side);
                        this.act(action.clone(), w, cx);
                    }))
                })
        };
        // Reveal a keyboard-selected tab once, without undoing manual scrolling.
        if show_tabs && self.shown_tab[side] != Some(pane.active) {
            self.tab_scroll[side].scroll_to_item(pane.active);
        }
        self.shown_tab[side] = show_tabs.then_some(pane.active);
        let mut tabs = row()
            .id(("tabs", side))
            .track_scroll(&self.tab_scroll[side])
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .gap(px(4.));
        for (index, t) in pane.tabs.iter().enumerate() {
            let active = index == pane.active;
            let full_path = t.path.display().to_string();
            tabs = tabs.child(
                row()
                    .id(("tab", index))
                    .test_support()
                    .on_aux_click(cx.listener(move |this, ev: &ClickEvent, w, cx| {
                        if ev.is_middle_click() && matches!(this.panel, Panel::None) {
                            cx.stop_propagation();
                            this.close_tab(side, index, w, cx);
                            cx.notify();
                        }
                    }))
                    .gap(px(6.))
                    .px_2()
                    .h(px(32.))
                    .rounded(p.radius)
                    .max_w(px(188.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .when(active, |el| {
                        el.bg(p.surface).border_1().border_color(p.line)
                    })
                    .when(!active, |el| el.hover(move |s| s.bg(p.hover)))
                    .child(icon("folder", 15., p.folder))
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(full_path.clone()).build(w, cx)
                    })
                    .child(div().truncate().text_ellipsis_middle().child(name(&t.path)))
                    .child(
                        row()
                            .id(("close", index))
                            .rounded_sm()
                            .p(px(3.))
                            .hover(move |s| s.bg(p.hover))
                            .child(icon("x", 12., p.muted))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.close_tab(side, index, w, cx);
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.focus_pane(side);
                        this.act(Action::Activate(index), w, cx);
                    })),
            );
        }
        let tabs = row()
            .bg(p.sidebar)
            .h(px(43.))
            .px(px(8.))
            .gap_1()
            .flex_shrink_0()
            .child(tabs)
            .child(control("plus", "新建标签页", Action::NewTab))
            .border_b_1()
            .border_color(p.line);
        let desktop = self.shared.borrow();
        let pinned = desktop.starred(&tab.path);
        let linked = desktop.system.active(&desktop.profile);
        drop(desktop);
        let full_path = tab.path.display().to_string();
        let width = self.pane_width(side, window);
        let narrow = width < 385.;
        let peer = &self.browser.tab(1 - side).path;
        let same = self.browser.split && tab.path == *peer;
        let distinct = self
            .browser
            .split
            .then(|| distinguishing_parent(&tab.path, peer))
            .flatten();
        let mut crumbs = row()
            .id(("location", side))
            .aria_label(full_path.clone())
            .tooltip(move |w, cx| {
                gpui::component::tooltip::Tooltip::new(full_path.clone()).build(w, cx)
            })
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .mx(px(3.))
            .h(px(32.))
            .rounded_md()
            .px_1()
            .cursor_text()
            .gap_1()
            .hover(move |s| s.bg(p.sidebar))
            .on_click(cx.listener(move |this, _, w, cx| {
                this.focus_pane(side);
                this.act(Action::Edit(Edit::Address), w, cx);
            }));
        let ancestors: Vec<_> = if self.browser.split {
            distinct
                .or_else(|| (width >= 446.).then(|| tab.path.parent()).flatten())
                .into_iter()
                .collect()
        } else {
            tab.path
                .ancestors()
                .skip(1)
                .take(if width < 620. { 1 } else { 2 })
                .collect()
        };
        for (i, path) in ancestors.into_iter().rev().enumerate() {
            let target = path.to_path_buf();
            crumbs = crumbs
                .child(
                    div()
                        .id(("crumb", side * 10 + i))
                        .rounded_sm()
                        .px_1()
                        .max_w(px(if self.browser.split {
                            (width * 0.25).min(135.)
                        } else {
                            135.
                        }))
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_middle()
                        .cursor_pointer()
                        .text_color(p.muted)
                        .hover(move |s| s.text_color(p.accent))
                        .child(name(path))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            cx.stop_propagation();
                            this.focus_pane(side);
                            this.act(Action::Go(target.clone()), w, cx);
                        })),
                )
                .child(icon(
                    if distinct.is_some() && tab.path.parent() != Some(path) {
                        "ellipsis"
                    } else {
                        "chevron-right"
                    },
                    13.,
                    p.muted,
                ));
        }
        crumbs = crumbs.child(
            div()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .min_w_0()
                .truncate()
                .text_ellipsis_middle()
                .child(name(&tab.path)),
        );

        let location = row()
            .h(px(48.))
            .flex_shrink_0()
            .px(px(10.))
            .when(self.browser.split, |el| {
                el.border_b_2()
                    .border_color(if focused { p.accent } else { p.line })
            })
            .when(self.browser.split && focused, |el| el.bg(p.sidebar))
            .child(control("chevron-left", "后退", Action::Back))
            .when(!narrow, |el| {
                el.child(control("chevron-right", "前进", Action::Forward))
            })
            .child(control("arrow-up", "上一级", Action::Up))
            .child(crumbs)
            .when(!narrow, |el| {
                el.child(
                    control(
                        "star",
                        if linked && pinned {
                            if cfg!(windows) {
                                "从快速访问取消固定"
                            } else {
                                "从访达个人收藏移除"
                            }
                        } else if linked {
                            if cfg!(windows) {
                                "固定到快速访问"
                            } else {
                                "添加到访达个人收藏"
                            }
                        } else if pinned {
                            "取消收藏"
                        } else {
                            "收藏当前目录"
                        },
                        Action::Favorite,
                    )
                    .when(pinned, |el| el.bg(p.selected)),
                )
            })
            .when(!narrow, |el| {
                el.child(control("refresh-cw", "刷新", Action::Refresh))
            })
            .child(control("list-filter", "筛选", Action::Edit(Edit::Filter)))
            .when(!show_tabs && width >= 310., |el| {
                el.child(control("plus", "新建标签页", Action::NewTab))
            });
        let mut body = col()
            .relative()
            .h_full()
            .overflow_hidden()
            .when(self.browser.split && side == 0, |el| {
                el.w(relative(self.ratio(window)))
                    .border_r_1()
                    .border_color(p.line)
            })
            .when(!self.browser.split || side == 1, |el| el.flex_1())
            .when(show_tabs, |el| el.child(tabs))
            .child(location);
        let count = self.browser.entries(side).len();
        let strip = || {
            row()
                .px_2()
                .bg(p.selected)
                .h(px(33.))
                .gap_1()
                .flex_shrink_0()
        };
        if !tab.search.is_empty() {
            let tag = tab.search.tag_filter().is_some();
            let method = if tag {
                "标签"
            } else if tab.loading {
                "搜索中"
            } else if tab.unavailable {
                "读取失败"
            } else if tab.used_index {
                "系统索引"
            } else {
                "逐层扫描"
            };
            let label = if tag || tab.search.fields().exhaustive && !tab.loading && !tab.unavailable
            {
                tab.search.to_string()
            } else {
                format!("{method} · {}", tab.search)
            };
            let tip = if tag {
                label.clone()
            } else {
                format!("{label} · {} · 最多 1 万项", tab.path.display())
            };
            body = body.child(
                strip()
                    .child(
                        div()
                            .id(("query-state", side))
                            .flex_1()
                            .truncate()
                            .child(label)
                            .tooltip(move |w, cx| {
                                gpui::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                            }),
                    )
                    .when(!tag && !tab.loading && tab.used_index, |el| {
                        el.child(
                            glyph(
                                ("full-scan", side),
                                "scan-search",
                                "索引可能遗漏文件，改用完整扫描",
                                p,
                            )
                            .when(!narrow, |el| el.child("完整扫描"))
                            .on_click(cx.listener(
                                move |this, _, w, cx| {
                                    this.focus_pane(side);
                                    this.act(Action::FullScan, w, cx);
                                },
                            )),
                        )
                    })
                    .when(!tag, |el| {
                        el.child(control("bookmark", "保存搜索", Action::SaveSearch))
                    })
                    .when(tag, |el| {
                        el.child(control("refresh-cw", "重新查询标签", Action::Refresh))
                    })
                    .child(control("x", "关闭搜索，保留筛选", Action::ClearSearch)),
            );
        }
        if focused && matches!(self.panel, Panel::Editor(Edit::Filter)) {
            body = body.child(
                strip()
                    .h(px(46.))
                    .child(icon("list-filter", 16., p.accent))
                    .child(
                        div().min_w_0().flex_1().child(
                            Input::new(&self.input)
                                .cleanable(true)
                                .aria_label("筛选当前列表"),
                        ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("{count} 项")),
                    )
                    .child(
                        glyph(("use-filter", side), "check", "保留筛选 · Enter", p).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, w, cx| {
                                this.commit_inline_filter();
                                this.dismiss(w, cx);
                                cx.stop_propagation();
                            }),
                        ),
                    )
                    .child(
                        glyph(("cancel-filter", side), "x", "恢复原筛选和选择 · Esc", p)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, w, cx| {
                                    this.cancel_overlay(w, cx);
                                    cx.stop_propagation();
                                }),
                            ),
                    ),
            );
        } else if !tab.filter.is_empty() {
            body = body.child(
                strip()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(format!("筛选 · {}", tab.filter)),
                    )
                    .child(control("pencil", "修改筛选", Action::Edit(Edit::Filter)))
                    .child(
                        glyph(("clear-filter", side), "x", "清除筛选，保留搜索", p)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.focus_pane(side);
                                this.act(Action::ClearFilter, w, cx);
                            }))
                            .test_support(),
                    ),
            );
        }
        let label = if let Some(n) = self.marquee_count(side) {
            format!("框内 {n} 项 · Esc 取消")
        } else if tab.select_after_load {
            format!("读取后全选 · 已读取 {count} 项 · Esc 取消")
        } else if tab.restoring_selection() {
            tab.selection_message()
        } else if tab.loading && !tab.selected.is_empty() {
            format!("已选 {} 项 · 已读取 {count} 项", tab.selected.len())
        } else if tab.loading {
            format!("正在读取 · {count} 项")
        } else if !tab.watching && tab.selected.is_empty() && !tab.unavailable {
            format!("{count} 项 · 监听不可用，每 15 秒刷新")
        } else if tab.selected.is_empty() {
            format!("{count} 项")
        } else if narrow {
            format!("已选 {} / {count}", tab.selected.len())
        } else {
            format!("已选择 {} 项，共 {count} 项", tab.selected.len())
        };
        let label = if same && tab.selected.is_empty() && !tab.loading {
            format!("{label} · 同一目录")
        } else {
            label
        };
        let mut footer = row()
            .gap_1()
            .h(px(if self.browser.split { 38. } else { 32. }))
            .flex_shrink_0()
            .px(px(if narrow { 6. } else { 12. }))
            .text_xs()
            .border_t_1()
            .border_color(p.line)
            .text_color(p.muted)
            .child(
                div()
                    .id(("selection-summary", side))
                    .truncate()
                    .flex_1()
                    .child(label.clone())
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                    }),
            );
        if self.view(side) == View::Grid && (!self.browser.split || width > 490.) {
            let size = tab.grid_size;
            let resize =
                |id: &'static str, symbol: &'static str, label: &'static str, delta: i8| {
                    let control = glyph((id, side), symbol, label, p)
                        .h(px(26.))
                        .min_w(px(26.));
                    if size.step(delta) == size && delta != 0 {
                        inactive(control)
                    } else {
                        control.on_click(cx.listener(move |this, _, w, cx| {
                            this.focus_pane(side);
                            this.act(Action::ResizeGrid(delta), w, cx);
                        }))
                    }
                };
            footer = footer.child(
                row()
                    .child(resize("grid-smaller", "minus", "缩小图标", -1).test_support())
                    .child(
                        button(
                            ("grid-reset", side),
                            "",
                            match size {
                                GridSize::Small => "小图标",
                                GridSize::Medium => "中图标",
                                GridSize::Large => "大图标",
                            },
                            p,
                        )
                        .h(px(26.))
                        .text_xs()
                        .aria_label("恢复默认图标大小")
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.focus_pane(side);
                            this.act(Action::ResizeGrid(0), w, cx);
                        })),
                    )
                    .child(resize("grid-larger", "plus", "放大图标", 1).test_support()),
            );
        }
        if self.browser.split {
            let arrow = if side == 0 {
                "arrow-right"
            } else {
                "arrow-left"
            };
            let across = |moving: bool| {
                let key = if moving { "move-across" } else { "copy-across" };
                let label = if same {
                    if moving { "移动" } else { "创建副本" }
                } else if narrow {
                    if moving { "移动" } else { "复制" }
                } else {
                    match (side, moving) {
                        (0, true) => "移到右栏",
                        (0, false) => "复制到右栏",
                        (_, true) => "移到左栏",
                        (_, false) => "复制到左栏",
                    }
                };
                let enabled = !tab.selected.is_empty()
                    && !tab.restoring_selection()
                    && !self.browser.tab(1 - side).unavailable
                    && !(same && moving);
                let tip = if tab.restoring_selection() {
                    tab.selection_message()
                } else if tab.select_after_load {
                    "读取完成后将选中全部匹配项".into()
                } else if self.browser.tab(1 - side).unavailable {
                    "请先恢复目标目录的访问".into()
                } else if tab.selected.is_empty() {
                    "请先在本栏选择文件或文件夹".into()
                } else if same {
                    "两栏在同一目录，在原文件旁创建副本".into()
                } else {
                    format!("{}  ·  {}", label, peer.display())
                };
                button((key, side), if same { "copy" } else { arrow }, label, p)
                    .when(!enabled, inactive)
                    .test_support()
                    .h(px(26.))
                    .gap_1()
                    .px_1()
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .when(enabled, |el| {
                        el.text_color(p.accent).bg(p.sidebar).on_click(cx.listener(
                            move |this, _, w, cx| {
                                this.focus_pane(side);
                                this.act(
                                    if same {
                                        Action::Duplicate
                                    } else {
                                        Action::CopyToOther(moving)
                                    },
                                    w,
                                    cx,
                                );
                            },
                        ))
                    })
            };
            footer = footer
                .child(across(false))
                .when(!same, |el| el.child(across(true)));
        }
        body.child(self.contents(side, window, cx))
            .child(footer)
            .when(self.browser.split && side == 0, |el| {
                el.child(self.separator(Resize::Panes, cx))
            })
    }
}

impl Render for Files {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = colors(cx);
        if !matches!(self.panel, Panel::None) && self.terminals.has_focus(window) {
            self.dialog_focus.focus(window, cx);
        }
        let expanded = self.terminals.maximized();
        for side in 0..=usize::from(self.browser.split) {
            self.finish_reveal(side, window);
        }
        self.update_drag_hover(window, cx);
        self.tree_hover(window, cx);
        self.refresh_marquee();
        let sidebar = self.shared.borrow().profile.preferences.show_sidebar;
        if !sidebar || expanded {
            self.tree.suspend();
        }
        let message = self
            .shared
            .borrow()
            .flush_error
            .clone()
            .unwrap_or_else(|| self.message.clone());
        let work = col()
            .h_full()
            .flex_1()
            .overflow_hidden()
            .when(!expanded, |el| {
                #[cfg(any(windows, test, feature = "ui-smoke"))]
                if let Panel::Explorer(page) = &self.panel {
                    return el.child(self.explorer_page(page, self.workspace_width(window), cx));
                }
                self.prepare_columns(window, cx);
                let enabled = self.shared.borrow().profile.preferences.show_thumbnails;
                self.thumbnails.get_mut().begin(enabled, cx);
                let mut panes = row().min_h_0().flex_1().child(self.pane(0, window, cx));
                if self.browser.split {
                    panes = panes.child(self.pane(1, window, cx));
                }
                el.child(self.toolbar(window, cx)).child(panes)
            })
            .when(self.terminals.visible, |el| {
                let width = if expanded {
                    window.viewport_size().width.into()
                } else {
                    self.workspace_width(window)
                };
                el.child(self.terminal_dock(window, width, cx))
            })
            .when(!message.is_empty(), |el| {
                el.child(
                    row()
                        .h(px(33.))
                        .px_3()
                        .bg(p.selected)
                        .gap_2()
                        .child(
                            div()
                                .id("status-message")
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(message.clone())
                                .tooltip(move |w, cx| {
                                    gpui::component::tooltip::Tooltip::new(message.clone())
                                        .build(w, cx)
                                }),
                        )
                        .child(glyph("clear-message", "x", "关闭", p).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.shared.borrow_mut().flush_error = None;
                                this.message.clear();
                                cx.notify();
                            },
                        ))),
                )
            });
        let rolled_back = self.shared.borrow().update.rolled_back;
        let work = work.when(rolled_back, |el| {
            el.child(
                row()
                    .px_3()
                    .gap_2()
                    .h(px(38.))
                    .flex_shrink_0()
                    .bg(p.selected)
                    .child(icon("info", 16., p.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child("更新未完成，已恢复原版本和工作区。"),
                    )
                    .child(
                        glyph("dismiss-rollback", "x", "关闭", p).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.shared.borrow_mut().update.rolled_back = false;
                                cx.refresh_windows();
                            },
                        )),
                    ),
            )
        });
        let reminder = self.shared.borrow().update.reminder().map(str::to_owned);
        let work = work.when_some(
            reminder.filter(|_| matches!(self.panel, Panel::None)),
            |el, version| el.child(self.update_banner(version, cx)),
        );
        let main = row()
            .size_full()
            .when(sidebar && !expanded, |el| {
                el.child(
                    self.sidebar(window, cx)
                        .child(self.separator(Resize::Sidebar, cx)),
                )
            })
            .child(work)
            .when(self.chat.visible && !expanded, |el| {
                let (width, floating) =
                    self.chat_layout(window, self.shared.borrow().profile.preferences.chat_width);
                el.child(
                    self.chat_panel(width, floating, cx)
                        .child(self.separator(Resize::Chat, cx).test_support()),
                )
            });
        let mut root = col()
            .id("filepace")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .text_size(px(13.))
            .text_color(p.text)
            .bg(p.surface)
            .font_weight(FontWeight::NORMAL)
            .key_context(if !matches!(self.panel, Panel::None) {
                "FilePanel"
            } else if expanded || self.terminals.has_focus(window) {
                "Terminal"
            } else if self.chat.has_focus(window, cx) {
                "AssistantInput"
            } else if self.browser.split {
                "SplitFiles"
            } else {
                "Files"
            })
            .on_action(cx.listener(|this, _: &crate::NextPane, w, cx| {
                if !this.browser.split
                    || this.sidebar_popup_target(w, cx).is_some()
                    || !matches!(this.panel, Panel::None)
                    || this.chat.has_focus(w, cx)
                    || this.terminals.maximized()
                    || this.terminals.has_focus(w)
                {
                    return;
                }
                this.focus_pane(1 - this.browser.active_pane);
                this.focus.focus(w, cx);
                this.save();
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &crate::CancelPanel, w, cx| this.cancel_overlay(w, cx)),
            )
            .on_drag_move(
                cx.listener(|this, event: &gpui::DragMoveEvent<files::Drag>, _, cx| {
                    let drag = event.drag(cx);
                    drag.clear();
                    this.track_drag(event.event.position, Some(drag.clone()));
                }),
            )
            .on_drag_move(cx.listener(
                |this, event: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, _| {
                    this.track_drag(event.event.position, None)
                },
            ))
            .on_modifiers_changed(|_, w, cx| {
                if cx.has_active_drag() {
                    w.refresh();
                }
            })
            .capture_any_mouse_down(cx.listener(|this, ev: &gpui::MouseDownEvent, w, cx| {
                if let MouseButton::Navigate(direction) = ev.button {
                    // Like Alt+Left/Right, side buttons follow the focused tab.
                    // Handle only the press, before a row can receive the click.
                    if this.focus.is_focused(w)
                        && matches!(this.panel, Panel::None)
                        && this.marquee.is_none()
                        && !cx.has_active_drag()
                    {
                        cx.stop_propagation();
                        let action = match direction {
                            gpui::NavigationDirection::Back => Action::Back,
                            gpui::NavigationDirection::Forward => Action::Forward,
                        };
                        if this.can_run(&action) {
                            this.act(action, w, cx);
                        }
                    }
                    return;
                }
                this.pending_rename = None;
                this.marquee = None;
                this.prefix = None;
            }))
            .capture_key_down(cx.listener(|this, _: &KeyDownEvent, w, cx| {
                this.pending_rename = None;
                if let Some(m) = &mut this.marquee {
                    m.cancel();
                    w.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(Self::command_key))
            .capture_key_down(cx.listener(Self::dialog_key))
            .on_key_down(cx.listener(Self::key))
            .child(main);
        #[cfg(windows)]
        {
            root = root.on_drag_move(cx.listener(Self::windows_drag));
        }
        root = self.menu_actions(root, window, cx);
        if let Panel::Commands(view) = &self.panel
            && view.is_menu()
        {
            root = root.child(self.context_menu(view, window, cx));
        } else if !self.explorer_visible()
            && !matches!(
                self.panel,
                Panel::None
                    | Panel::Editor(
                        Edit::Filter | Edit::Rename(_) | Edit::Folder | Edit::File | Edit::Group(_)
                    )
            )
        {
            root = root.child(self.overlay(window, cx));
        }
        root.child(self.marquee_layer(window, cx))
    }
}

#[cfg(test)]
#[test]
fn chat_resize_keeps_the_file_panes_usable_and_the_handle_on_screen() {
    assert_eq!(chat_layout(1160., 210., false, 356.), (356., false));
    assert_eq!(chat_layout(1160., 210., false, 900.), (550., false));
    assert_eq!(chat_layout(1160., 210., true, 900.), (414., false));
    assert_eq!(chat_layout(800., 210., true, 900.), (736., true));
    assert_eq!(chat_layout(800., 210., true, 0.), (320., true));
}
