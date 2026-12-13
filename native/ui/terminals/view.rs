use super::*;
use gpui::{FontWeight, TestSupportExt};
#[derive(Clone)]
struct ResizeDock;
impl Render for ResizeDock {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn clamp_height(height: f32, viewport: f32) -> f32 {
    height.clamp(150., (viewport - 300.).max(150.))
}

fn tab_label<'a>(id: usize, path: &Path, peers: impl Iterator<Item = (usize, &'a Path)>) -> String {
    let mut duplicate = false;
    let mut parent = None;
    for (other, peer) in peers {
        if other == id {
            continue;
        }
        duplicate |= path == peer;
        if let Some(candidate) = shell::distinguishing_parent(path, peer)
            && parent.is_none_or(|p: &Path| p.starts_with(candidate))
        {
            parent = Some(candidate);
        }
    }
    let mut label = name(path);
    if let Some(folder) = parent {
        label = folder
            .parent()
            .and_then(|base| path.strip_prefix(base).ok())
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned();
    }
    if duplicate {
        label.push_str(&format!(" · {id}"));
    }
    label
}

impl Files {
    fn terminal_bar(&self, width: f32, cx: &Context<Self>) -> Div {
        let dock = &self.terminals;
        let p = colors(cx);
        let available = (width - 184.).max(90.);
        let capacity = ((available / 123.) as usize).max(1);
        let many = dock.tabs.len() > capacity;
        let start = dock
            .active
            .saturating_sub(capacity / 2)
            .min(dock.tabs.len().saturating_sub(capacity));
        let visible = capacity.min(dock.tabs.len()).max(1);
        let tab_width = ((available - if many { 58. } else { 0. }) / visible as f32).min(182.);
        let arrow = |next: bool| {
            let (icon, label) = if next {
                ("chevron-right", "下一个终端")
            } else {
                ("chevron-left", "上一个终端")
            };
            let index = if next {
                (dock.active + 1) % dock.tabs.len()
            } else {
                (dock.active + dock.tabs.len() - 1) % dock.tabs.len()
            };
            glyph(("terminal-arrow", usize::from(next)), icon, label, p)
                .min_w(px(24.))
                .px_1()
                .on_click(cx.listener(move |this, _, w, cx| this.switch_terminal(index, w, cx)))
                .test_support()
        };
        let mut bar = row()
            .h(px(40.))
            .px_2()
            .gap_1()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_b_1()
            .border_color(p.line)
            .when(many, |bar| bar.child(arrow(false)));
        for (index, tab) in dock.tabs.iter().enumerate().skip(start).take(capacity) {
            let id = tab.id;
            let active = index == dock.active;
            let tip = format!("起始目录 · {}", tab.directory.display());
            let label = tab_label(
                id,
                &tab.directory,
                dock.tabs.iter().map(|t| (t.id, t.directory.as_path())),
            );
            bar = bar.child(
                row()
                    .id(("terminal-tab", id))
                    .min_w_0()
                    .w(px(tab_width))
                    .h(px(29.))
                    .aria_label(label.clone())
                    .aria_selected(active)
                    .cursor_pointer()
                    .gap_1()
                    .pl_2()
                    .pr_1()
                    .rounded(p.radius)
                    .when(active, |el| {
                        el.bg(p.surface)
                            .text_color(p.accent)
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!active, |el| {
                        el.text_color(p.muted).hover(move |s| s.bg(p.hover))
                    })
                    .child(icon(
                        if tab.running(cx) {
                            "terminal"
                        } else {
                            "circle-stop"
                        },
                        14.,
                        if active { p.accent } else { p.muted },
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_ellipsis_middle()
                            .child(label),
                    )
                    .child(
                        glyph(("terminal-close", id), "x", "关闭终端标签", p)
                            .min_w(px(21.))
                            .px(px(2.))
                            .h(px(21.))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.request_end(id, w, cx);
                            }))
                            .test_support(),
                    )
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, w, cx| this.switch_terminal(index, w, cx)))
                    .test_support(),
            );
        }
        let (expand, tip) = if dock.expanded {
            ("minimize-2", "还原终端")
        } else {
            ("maximize-2", "最大化终端")
        };
        let info = match &dock.tabs[dock.active].state {
            State::Ready { shell, view, .. } => match view.read(cx).terminal().exit_report() {
                Some(report) => report
                    .code
                    .map(|code| format!("已退出 · {code}"))
                    .unwrap_or_else(|| "已退出".into()),
                None => shell.clone(),
            },
            State::Starting(_) => "正在启动".into(),
            State::Failed(_) => "启动失败".into(),
        };
        bar.when(many, |bar| bar.child(arrow(true)))
            .child(
                glyph("terminal-new", "plus", "在当前栏新建终端", p)
                    .on_click(
                        cx.listener(|this, _, w, cx| {
                            this.act(Action::EmbeddedTerminal(None), w, cx)
                        }),
                    )
                    .test_support(),
            )
            .child(div().flex_1())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(p.muted)
                    .child(info),
            )
            .child(
                glyph("terminal-expand", expand, tip, p)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.terminals.expanded = !this.terminals.expanded;
                        this.terminals.focus(w, cx);
                        cx.notify();
                    }))
                    .test_support(),
            )
            .child(
                glyph(
                    "terminal-collapse",
                    "panel-bottom-close",
                    "收起终端，保留会话 · Ctrl+`",
                    p,
                )
                .on_click(cx.listener(|this, _, w, cx| this.act(Action::ToggleTerminal, w, cx)))
                .test_support(),
            )
    }

    pub(in crate::ui) fn terminal_dock(
        &self,
        w: &Window,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let dock = &self.terminals;
        let tab = &dock.tabs[dock.active];
        let viewport = f32::from(w.viewport_size().height);
        let height = clamp_height(dock.height.unwrap_or(viewport * 0.36), viewport);
        let mut panel = col()
            .relative()
            .overflow_hidden()
            .border_t_1()
            .border_color(p.line)
            .when(dock.expanded, |el| el.flex_1())
            .when(!dock.expanded, |el| el.flex_shrink_0().h(px(height)))
            .child(self.terminal_bar(width, cx));
        let body = col().flex_1().overflow_hidden().py_2().px_3();
        panel = panel.child(match &tab.state {
            State::Starting(_) => body
                .track_focus(&tab.focus)
                .text_color(p.muted)
                .child("正在启动终端…"),
            State::Failed(error) => body
                .track_focus(&tab.focus)
                .gap_2()
                .child(
                    div()
                        .text_color(p.danger)
                        .line_clamp(2)
                        .child(error.clone()),
                )
                .child(
                    row()
                        .gap_2()
                        .child(
                            button("retry-terminal", "refresh-cw", "重试", p)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    if this
                                        .terminals
                                        .tabs
                                        .get(this.terminals.active)
                                        .is_some_and(|tab| matches!(tab.state, State::Failed(_)))
                                    {
                                        this.start_terminal(w, cx);
                                    }
                                }))
                                .test_support(),
                        )
                        .child(self.control(
                            "fallback-terminal",
                            "external-link",
                            "用外部终端打开",
                            Action::Terminal(Some(tab.directory.clone())),
                            cx,
                        )),
                ),
            State::Ready { view, input, .. } => {
                let style = appearance::style(&self.shared.borrow().profile.preferences, cx);
                let background = gpui::rgb(style.palette.background);
                if *view.read(cx).style() != style {
                    view.update(cx, |view, cx| view.set_style(style, cx));
                }
                body.bg(background)
                    .cursor_text()
                    .whitespace_nowrap()
                    .child(input.clone())
            }
        });
        if !dock.expanded {
            panel = panel.child(
                div()
                    .id("terminal-resize")
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(px(5.))
                    .cursor_row_resize()
                    .hover(move |s| s.bg(p.selected))
                    .on_drag(ResizeDock, |_, _, _, cx| cx.new(|_| ResizeDock))
                    .on_drag_move(cx.listener(
                        |this, ev: &gpui::DragMoveEvent<ResizeDock>, w, cx| {
                            let viewport = f32::from(w.viewport_size().height);
                            this.terminals.height = Some(clamp_height(
                                viewport - f32::from(ev.event.position.y),
                                viewport,
                            ));
                            cx.notify();
                        },
                    ))
                    .test_support(),
            );
        }
        panel
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;
    #[test]
    fn distinguish_start_folders_before_numbering_identical_tabs() {
        let a = Path::new("交付").join("附件");
        let b = Path::new("独立备份").join("附件");
        let peers = [(1, a.as_path()), (2, b.as_path()), (3, a.as_path())];
        assert_eq!(tab_label(2, &b, peers.into_iter()), b.to_string_lossy());
        assert_eq!(
            tab_label(1, &a, peers.into_iter()),
            format!("{} · 1", a.display())
        );
        assert_eq!(tab_label(1, &a, peers[..1].iter().copied()), "附件");
    }
}
