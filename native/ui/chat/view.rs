use super::*;

impl Files {
    fn providers(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let chat = &self.chat;
        let current = chat.providers.get(chat.active);
        let mut bar = col()
            .flex_shrink_0()
            .gap_1()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(p.line);
        let model = current.map_or("模型设置".into(), |a| {
            let mut caption = if a.model.is_empty() {
                "默认模型".to_string()
            } else {
                assistant::model_label(&a.model)
            };
            if !a.effort.is_empty() {
                caption.push_str(&format!(" · {}", a.effort));
            }
            caption
        });
        let label = current.map_or(
            if chat.scanning {
                "正在检测…"
            } else {
                "选择助手"
            },
            |a| a.label.as_str(),
        );
        let header = row()
            .h(px(38.))
            .flex_shrink_0()
            .gap_1()
            .child(icon("sparkles", 17., p.accent))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("文件助手"))
            .child(
                div().flex_1().min_w_0().child(
                    button("providers", "", "", p)
                        .aria_label(label.to_owned())
                        .w_full()
                        .max_w(px(156.))
                        .text_color(p.accent)
                        .child(div().min_w_0().truncate().child(label.to_owned()))
                        .child(icon(
                            if chat.choosing {
                                "chevron-up"
                            } else {
                                "chevron-down"
                            },
                            14.,
                            p.muted,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.chat.busy() {
                                this.chat.choosing = !this.chat.choosing;
                                this.chat.show_history = false;
                                cx.notify();
                            }
                        }))
                        .test_support(),
                ),
            )
            .child(
                glyph("new-conversation", "square-pen", "新对话", p)
                    .on_click(cx.listener(|this, _, w, cx| this.chat.conversation(None, w, cx)))
                    .test_support(),
            )
            .child(
                glyph("conversations", "clock", "此助手的最近对话", p)
                    .when(chat.show_history, |el| el.bg(p.selected))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.chat.busy() {
                            this.chat.show_history = !this.chat.show_history;
                            this.chat.choosing = false;
                            cx.notify();
                        }
                    })),
            )
            .child(
                glyph("hide-chat", "x", "收起助手", p)
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_chat(w, cx))),
            );
        bar = bar.child(header);
        if chat.choosing {
            let mut choices = col().gap_1().pt_1().child(
                button("chat-model", "settings-2", "", p)
                    .justify_start()
                    .bg(p.sidebar)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("模型与思考强度 · {model}")),
                    )
                    .aria_label("选择模型与思考强度")
                    .on_click(cx.listener(|this, _, w, cx| this.open_assistants(w, cx)))
                    .test_support(),
            );
            for (i, a) in chat.providers.iter().enumerate() {
                let path = a.executable.display().to_string();
                choices = choices.child(
                    button(
                        ("provider", i),
                        if chat.active == i {
                            "check"
                        } else {
                            "terminal"
                        },
                        "",
                        p,
                    )
                    .aria_label(a.label.clone())
                    .justify_start()
                    .when(chat.active == i, |el| el.bg(p.selected))
                    .child(div().flex_1().min_w_0().truncate().child(a.label.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(chat.management.status(a)),
                    )
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                    })
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.chat.select_provider(i, w, cx)),
                    )
                    .test_support(),
                );
            }
            bar = bar
                .child(
                    choices
                        .id("provider-list")
                        .max_h(px(150.))
                        .overflow_y_scroll(),
                )
                .child(
                    row()
                        .justify_between()
                        .text_xs()
                        .child(
                            button(
                                "discover",
                                "refresh-cw",
                                if chat.scanning {
                                    "检测中…"
                                } else {
                                    "重新检测"
                                },
                                p,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.chat.scanning {
                                    this.refresh_assistants(cx);
                                }
                            })),
                        )
                        .child(
                            button("manage-providers", "settings", "管理助手", p)
                                .text_color(p.accent)
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.open_assistants(w, cx)),
                                ),
                        ),
                );
        }
        bar
    }

    fn feed(&self, cx: &Context<Self>) -> Div {
        let chat = &self.chat;
        let p = colors(cx);
        let mut feed = col().gap_3().px_4().py_3();
        if chat.turns.is_empty() || chat.show_tools {
            if chat.attachment.is_none() && chat.input.read(cx).value().trim().is_empty() {
                feed = feed.child(self.suggestions(cx));
            } else if chat.local_task(&chat.input.read(cx).value()).is_some() {
                feed = feed.child(
                    div()
                        .text_color(p.muted)
                        .child("将在本机查询，问题和结果不会发送给助手。"),
                );
            } else {
                feed = feed.child(
                    col()
                        .pt_2()
                        .gap_2()
                        .child(icon("sparkles", 24., p.accent))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("核对后再发送"),
                        )
                        .child(
                            div()
                                .text_color(p.muted)
                                .line_height(px(21.))
                                .child("点击输入框下方的眼睛图标，核对清单和对话历史。"),
                        ),
                );
            }
        }
        if chat.show_tools {
            return feed.child(self.local_tools(cx));
        }
        for (i, t) in chat.turns.iter().enumerate() {
            let last = i + 1 == chat.turns.len();
            let text = plans::answer_text(&t.answer);
            feed = feed.child(
                col()
                    .flex_shrink_0()
                    .gap_1()
                    .ml_6()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(p.selected)
                    .when(t.local.is_none() && t.directory != self.chat_root(), |el| {
                        let path = t.directory.display().to_string();
                        el.child(
                            row()
                                .gap_1()
                                .text_xs()
                                .text_color(p.muted)
                                .child(icon("folder", 13., p.muted))
                                .child(
                                    div()
                                        .id(("question-folder", i))
                                        .flex_1()
                                        .truncate()
                                        .child(name(&t.directory))
                                        .tooltip(move |w, cx| {
                                            gpui::component::tooltip::Tooltip::new(format!(
                                                "提问时的目录（仅本机）\n{path}"
                                            ))
                                            .build(w, cx)
                                        }),
                                ),
                        )
                    })
                    .when_some(t.context.as_ref(), |el, a| {
                        el.child(div().text_xs().text_color(p.accent).child(a.label.clone()))
                    })
                    .child(t.question.clone()),
            );
            if let Some(result) = &t.local {
                feed = feed.child(self.local_card(i, t, result, cx));
                continue;
            }
            let caption = chat
                .providers
                .get(chat.active)
                .map_or_else(|| "助手".to_owned(), |p| p.label.clone());
            let heading = row()
                .gap_1()
                .child(icon("sparkles", 15., p.accent))
                .child(div().text_color(p.accent).child(caption))
                .child(div().flex_1())
                .when(last && !chat.busy(), |el| {
                    el.child(
                        glyph("regenerate", "rotate-ccw", "重新生成上一次回答", p)
                            .on_click(cx.listener(|this, _, w, cx| this.retry_chat(w, cx)))
                            .test_support(),
                    )
                })
                .when(!text.is_empty(), |el| {
                    el.child(glyph(("copy-answer", i), "copy", "复制回答", p).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(turn) = this.chat.turns.get(i) {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    plans::answer_text(&turn.answer).to_owned(),
                                ));
                            }
                        }),
                    ))
                });
            feed = feed.child(
                col()
                    .gap_1()
                    .flex_shrink_0()
                    .child(heading)
                    .when(!text.is_empty(), |el| {
                        el.child(
                            div()
                                .line_height(px(21.))
                                .child(read_only_markdown(("chat-answer", i), text.to_string())),
                        )
                    })
                    .when_some(self.plan_card(i, t, cx), |el, card| el.child(card))
                    .when(last && chat.busy() && text.is_empty(), |el| {
                        el.child(div().text_color(p.muted).child("正在等待回复…"))
                    })
                    .when_some(t.error.clone(), |el, e| {
                        el.child(div().text_color(p.danger).child(e))
                    }),
            );
        }
        if chat.turns.is_empty() && chat.report.is_none() && chat.attachment.is_none() {
            feed = feed.child(self.local_tools(cx));
        }
        feed
    }

    pub(super) fn chat_directory(&self, id: &'static str, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let side = self.browser.active_pane;
        let root = self.chat_root();
        let path = root.display().to_string();
        let pinned = self.chat.pinned.is_some();
        let controls = id == "chat-directory";
        let mut scope = row()
            .gap_1()
            .text_xs()
            .text_color(p.muted)
            .flex_shrink_0()
            .child(icon("folder", 14., p.muted))
            .child(if pinned {
                "已固定"
            } else if self.browser.split {
                if side == 0 { "左栏" } else { "右栏" }
            } else {
                "当前目录"
            })
            .child(
                div()
                    .id(id)
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_ellipsis_middle()
                    .child(if controls { name(root) } else { path.clone() })
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(format!(
                            "{path}\n路径仅在本机使用。"
                        ))
                        .build(w, cx)
                    }),
            );
        if !controls {
            return scope;
        }
        if self.browser.split && !pinned {
            scope = scope
                .child(
                    button(
                        "chat-pane",
                        "",
                        if side == 0 {
                            "切到右栏"
                        } else {
                            "切到左栏"
                        },
                        p,
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.focus_pane(1 - side);
                        this.chat.notice = None;
                        this.chat.focus(w, cx);
                    }))
                    .test_support(),
                )
                .child(
                    glyph("chat-compare", "columns-2", "对比左右目录", p)
                        .on_click(cx.listener(|this, _, w, cx| this.act(Action::Compare, w, cx)))
                        .test_support(),
                );
        }
        if self.detached() {
            scope = scope.child(
                button("chat-return", "folder-open", "返回目录", p)
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(path) = this.chat.pinned.clone() {
                            if this.browser.split && this.browser.tab(1 - side).path == path {
                                this.focus_pane(1 - side);
                            } else {
                                this.navigate(side, |b| b.new_tab(side, path));
                            }
                            this.chat.notice = None;
                            this.chat.focus(w, cx);
                        }
                    }))
                    .test_support(),
            );
        }
        if !self.chat.turns.is_empty()
            && !self.chat.busy()
            && self.chat.attachment.is_none()
            && self.chat.input.read(cx).value().trim().is_empty()
        {
            scope = scope.child(
                glyph(
                    "chat-tools",
                    "layout-grid",
                    if self.chat.show_tools {
                        "返回对话"
                    } else {
                        "常用操作与本机工具"
                    },
                    p,
                )
                .when(self.chat.show_tools, |el| el.bg(p.selected))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.chat.show_tools = !this.chat.show_tools;
                    this.chat.show_history = false;
                    this.chat.choosing = false;
                    cx.notify();
                }))
                .test_support(),
            );
        }
        scope.child(
            glyph(
                "chat-pin",
                if pinned { "pin-off" } else { "pin" },
                if pinned {
                    "取消固定，跟随当前目录"
                } else {
                    "固定此对话的目录"
                },
                p,
            )
            .when(pinned, |el| el.bg(p.selected))
            .on_click(cx.listener(move |this, _, w, cx| {
                this.chat.pinned = (!pinned).then(|| this.browser.tab(side).path.clone());
                this.chat.notice = None;
                this.chat.focus(w, cx);
            }))
            .test_support(),
        )
    }

    fn attachment_bar(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        if let Some(a) = &self.chat.attachment {
            let selected = a.selected;
            let changed = a.stale(&self.browser);
            let label = if changed {
                if selected {
                    "选区已变，请更新或移除".to_string()
                } else {
                    "列表已变，请更新或移除".to_string()
                }
            } else if a.overview.is_some() {
                a.label.clone()
            } else if a.total > a.items.len() {
                format!("已附前 {} 项 · 共 {} 项", a.items.len(), a.total)
            } else if !a.items.is_empty() {
                format!(
                    "已附 {} 项 · {}",
                    a.items.len(),
                    if a.include_date {
                        "名称、属性和日期"
                    } else {
                        "名称和属性"
                    }
                )
            } else {
                a.label.clone()
            };
            return col()
                .rounded_md()
                .gap_1()
                .px_2()
                .pb_2()
                .bg(p.sidebar)
                .child(
                    row()
                        .gap_1()
                        .child(icon("paperclip", 14., p.accent))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_xs()
                                .truncate()
                                .when(changed, |el| el.text_color(p.danger))
                                .child(label),
                        )
                        .when(
                            a.directory.is_some() && (!a.items.is_empty() || a.overview.is_some()),
                            |el| {
                                el.child(
                                    glyph(
                                        "update-context",
                                        "refresh-cw",
                                        "更新为当前选区或列表",
                                        p,
                                    )
                                    .on_click(
                                        cx.listener(|this, _, w, cx| {
                                            this.refresh_attachment(w, cx)
                                        }),
                                    )
                                    .test_support(),
                                )
                            },
                        )
                        .child(
                            glyph("remove-context", "x", "移除附件", p)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.chat.attachment = None;
                                    this.chat.notice = None;
                                    this.chat.focus(w, cx);
                                }))
                                .test_support(),
                        ),
                )
                .child(
                    col()
                        .id("attached")
                        .max_h(px(54.))
                        .overflow_y_scroll()
                        .text_xs()
                        .text_color(p.muted)
                        .children(a.lines.iter().chain(a.summary()).enumerate().map(
                            |(n, line)| {
                                row()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_ellipsis_middle()
                                            .child(line.clone()),
                                    )
                                    .when(a.references && n < a.items.len(), |el| {
                                        el.child(
                                            glyph(("remove-reference", n), "x", "移除此项引用", p)
                                                .h(px(24.))
                                                .on_click(cx.listener(move |this, _, w, cx| {
                                                    if let Some(a) = this.chat.attachment.as_mut() {
                                                        a.remove_reference(n);
                                                        if a.items.is_empty() {
                                                            this.chat.attachment = None;
                                                        }
                                                        this.chat.notice = None;
                                                        this.chat.focus(w, cx);
                                                    }
                                                }))
                                                .test_support(),
                                        )
                                    })
                            },
                        )),
                );
        }
        if self.detached() {
            return row()
                .text_xs()
                .text_color(p.muted)
                .child("返回固定目录后可附上选区或列表。");
        }
        let count = self.browser.tab(self.browser.active_pane).selected.len();
        let selected = format!("附上所选 {count} 项");
        row()
            .gap_1()
            .flex_wrap()
            .text_xs()
            .when(count > 0, |el| {
                el.child(
                    button("attach-selection", "paperclip", &selected, p)
                        .bg(p.sidebar)
                        .on_click(cx.listener(|this, _, w, cx| this.attach_chat(true, w, cx)))
                        .test_support(),
                )
            })
            .child(
                button("attach-list", "list", "附上列表", p)
                    .bg(p.sidebar)
                    .on_click(cx.listener(|this, _, w, cx| this.attach_chat(false, w, cx))),
            )
            .child(
                glyph("attach-space", "hard-drive", "附上磁盘空间摘要", p)
                    .bg(p.sidebar)
                    .on_click(cx.listener(|this, _, w, cx| this.review_space(false, w, cx)))
                    .test_support(),
            )
            .child(div().flex_1())
            .child(
                glyph("reference", "at-sign", "引用当前列表中的文件", p)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.chat.mention = if this.chat.mention.is_some() {
                            None
                        } else {
                            Some(Mention::from(""))
                        };
                        this.chat.focus(w, cx);
                    }))
                    .test_support(),
            )
    }

    pub(in crate::ui) fn chat_panel(&self, width: f32, floating: bool, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let chat = &self.chat;
        let question = chat.input.read(cx).value();
        let local = chat.local_task(&question).is_some();
        let prior = self.prior_turns(false);
        let suggested = self.suggest_overview(&question, &prior);
        let action = if chat.busy() {
            button("stop-chat", "square", "停止", p)
                .text_color(p.danger)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.chat.running = None;
                    this.chat.respondent = None;
                    if let Some(t) = this.chat.turns.last_mut() {
                        t.error = Some("已停止生成".into());
                    }
                    cx.notify();
                }))
                .test_support()
        } else if local {
            button("send-chat", "hard-drive", "本机查询", p)
                .bg(p.selected)
                .text_color(p.accent)
                .on_click(cx.listener(|this, _, w, cx| this.send_chat(w, cx)))
                .test_support()
        } else if let Some(a) = chat.attachment.as_ref().filter(|a| a.stale(&self.browser)) {
            let update = self.can_refresh_attachment(a);
            button(
                "refresh-stale",
                if update { "refresh-cw" } else { "x" },
                if update {
                    "更新附件"
                } else {
                    "移除附件"
                },
                p,
            )
            .bg(p.selected)
            .text_color(p.accent)
            .on_click(cx.listener(move |this, _, w, cx| {
                if update {
                    this.refresh_attachment(w, cx)
                } else {
                    this.chat.attachment = None;
                    this.chat.notice = None;
                    this.chat.focus(w, cx)
                }
            }))
            .test_support()
        } else if chat.providers.get(chat.active).is_none() && !chat.scanning {
            button("setup-chat", "settings", "配置助手", p)
                .bg(p.selected)
                .text_color(p.accent)
                .on_click(cx.listener(|this, _, w, cx| this.open_assistants(w, cx)))
                .test_support()
        } else {
            let review = chat
                .attachment
                .as_ref()
                .is_some_and(Attachment::needs_review)
                || prior.iter().any(Prior::elsewhere)
                || suggested.is_some()
                || chat.suggest_space(&question);
            button(
                "send-chat",
                if review { "eye" } else { "arrow-up" },
                if review { "核对" } else { "发送" },
                p,
            )
            .bg(p.selected)
            .text_color(p.accent)
            .on_click(cx.listener(|this, _, w, cx| this.send_chat(w, cx)))
            .test_support()
        };
        let external = chat
            .providers
            .get(chat.active)
            .is_some_and(Provider::external_tools);
        let composer = col()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .gap_1()
            .border_t_1()
            .border_color(p.line)
            .when_some(
                chat.mention.as_ref().filter(|_| !self.detached()),
                |el, q| {
                    use gpui::component::input::{Escape, MoveDown, MoveUp};
                    use sources::ReferenceAction::*;
                    el.capture_action(
                        cx.listener(|this, _: &MoveUp, w, cx| {
                            this.reference_action(Previous, w, cx)
                        }),
                    )
                    .capture_action(
                        cx.listener(|this, _: &MoveDown, w, cx| this.reference_action(Next, w, cx)),
                    )
                    .capture_action(
                        cx.listener(|this, _: &Escape, w, cx| this.reference_action(Close, w, cx)),
                    )
                    .child(self.references(q, cx))
                },
            )
            .when(chat.mention.is_none() || self.detached(), |el| {
                el.child(self.attachment_bar(cx))
            })
            .when_some(chat.notice.clone(), |el, t| {
                el.child(div().text_xs().text_color(p.danger).child(t))
            })
            .child(Textarea::new(&chat.input))
            .child(
                row()
                    .justify_between()
                    .gap_1()
                    .child(
                        col()
                            .flex_1()
                            .text_xs()
                            .child(
                                button(
                                    "chat-disclosure",
                                    "eye",
                                    &if local {
                                        "改用助手…".into()
                                    } else if let Some(scope) =
                                        suggested.filter(|_| !prior.iter().any(Prior::elsewhere))
                                    {
                                        format!("建议附上{}", scope.label())
                                    } else {
                                        self.disclosure(&prior)
                                    },
                                    p,
                                )
                                .text_color(p.accent)
                                .justify_start()
                                .px_0()
                                .tooltip(|w, cx| {
                                    gpui::component::tooltip::Tooltip::new(
                                        "发送范围 · 查看清单和历史。外部助手可能联网并消耗额度。",
                                    )
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(|this, _, w, cx| this.preview_context(w, cx)))
                                .test_support(),
                            )
                            .when(external && !local, |el| {
                                el.child(
                                    div()
                                        .text_color(p.muted)
                                        .child("ACP 可使用本机权限、联网并消耗额度"),
                                )
                            }),
                    )
                    .child(action),
            );
        let pane = col()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(p.line)
            .bg(p.surface)
            .occlude()
            .when(floating, |el| el.absolute().right_0().top_0().shadow_lg())
            .child(self.providers(cx))
            .child(
                self.chat_directory("chat-directory", cx)
                    .px_3()
                    .py_1()
                    .border_b_1()
                    .border_color(p.line),
            )
            .when(chat.report.is_some(), |el| el.child(self.report_links(cx)))
            .child(
                div()
                    .id("chat-feed")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&chat.scroll)
                    .child(if chat.show_history {
                        chat.recent_menu(cx)
                    } else {
                        self.feed(cx)
                    }),
            )
            .child(composer);
        col()
            .h_full()
            .when(floating, |el| el.absolute().right_0().top_0().w(px(width)))
            .when(!floating, |el| el.relative().flex_shrink_0().w(px(width)))
            .child(self.chat_drop(pane, cx))
    }
}
