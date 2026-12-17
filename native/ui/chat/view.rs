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
        bar = bar.child(
            row()
                .gap_1()
                .child(
                    button("providers", "terminal", "", p)
                        .aria_label(label.to_owned())
                        .max_w(px(174.))
                        .child(div().flex_1().min_w_0().truncate().child(label.to_owned()))
                        .text_color(p.accent)
                        .bg(p.sidebar)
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
                )
                .child(
                    div().flex_1().min_w_0().child(
                        button("chat-model", "", "", p)
                            .w_full()
                            .text_xs()
                            .text_color(p.muted)
                            .justify_end()
                            .child(div().truncate().child(model))
                            .child(icon("settings-2", 15., p.muted))
                            .aria_label("选择模型与思考强度")
                            .on_click(cx.listener(|this, _, w, cx| this.open_assistants(w, cx)))
                            .test_support(),
                    ),
                ),
        );
        if chat.choosing {
            let mut choices = col().gap_1().pt_1();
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

    fn suggestions(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let chat = &self.chat;
        let total = self.browser.tab(self.browser.active_pane).selected.len();
        let missing = chat.providers.is_empty() && !chat.scanning;
        let mut body = col().gap_2().pt_2().flex_shrink_0();
        if missing {
            body = body
                .child(div().font_weight(FontWeight::SEMIBOLD).child(
                    if chat.all_providers.is_empty() {
                        "未找到本机助手"
                    } else {
                        "没有启用的助手"
                    },
                ))
                .child(
                    div()
                        .line_height(px(20.))
                        .text_color(p.muted)
                        .child("可指定程序路径，或在设置中查看支持的工具和登录方式。"),
                )
                .child(
                    button("get-assistant", "settings", "管理助手", p)
                        .bg(p.selected)
                        .text_color(p.accent)
                        .on_click(cx.listener(|this, _, w, cx| this.open_assistants(w, cx))),
                )
                .child(
                    button("rescan-empty", "refresh-cw", "重新检测", p)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_assistants(cx))),
                );
            return body;
        }
        let subtitle = if total == 0 {
            "可以直接提问，也可以拖入文件或输入 @ 引用。".to_owned()
        } else {
            format!("当前选中 {total} 项。选择任务后，先核对要发送的清单。")
        };
        body = body
            .child(icon("sparkles", 24., p.accent))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("想怎么处理文件？"),
            )
            .child(
                div()
                    .text_color(p.muted)
                    .line_height(px(20.))
                    .child(subtitle),
            );
        let tasks = if total >= 2 {
            [Idea::Rename, Idea::Organize, Idea::Search, Idea::Explain]
        } else {
            [Idea::Search, Idea::Organize, Idea::Explain, Idea::Rename]
        };
        for (i, idea) in tasks.into_iter().enumerate() {
            if matches!(idea, Idea::Rename) && total < 2 {
                continue;
            }
            let (key, label, _) = idea.detail();
            body = body.child(
                button(("idea", i), key, label, p)
                    .justify_start()
                    .h(px(37.))
                    .px_3()
                    .border_1()
                    .border_color(p.line)
                    .child(div().flex_1())
                    .child(icon("arrow-up-right", 14., p.muted))
                    .on_click(cx.listener(move |this, _, w, cx| this.start_idea(idea, w, cx)))
                    .test_support(),
            );
        }
        body
    }

    fn local_tools(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let path = &self.browser.tab(self.browser.active_pane).path;
        let action = |id, glyph, label, command: Action| {
            button(id, glyph, label, p)
                .bg(p.sidebar)
                .justify_start()
                .flex_1()
                .on_click(cx.listener(move |this, _, w, cx| this.act(command.clone(), w, cx)))
                .test_support()
        };
        let mut tools = col()
            .flex_shrink_0()
            .gap_1()
            .text_xs()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("本机工具 · 当前目录"),
            )
            .child(
                row()
                    .gap_1()
                    .child(action("chat-usage", "chart-pie", "目录分析", Action::Usage))
                    .child(action(
                        "chat-map",
                        "panels-top-left",
                        "矩形树图",
                        Action::Analyze(path.clone(), analysis::Section::Treemap),
                    )),
            )
            .child(
                row()
                    .gap_1()
                    .child(action(
                        "chat-diagnosis",
                        "hard-drive",
                        "智能诊断",
                        Action::Analyze(path.clone(), analysis::Section::Diagnosis),
                    ))
                    .child(action(
                        "chat-duplicates",
                        "copy",
                        "查找重复文件",
                        Action::Duplicates,
                    )),
            );
        if self.chat.turns.is_empty() {
            tools = tools.child(div().line_height(px(18.)).text_color(p.muted)
                .child("想清理磁盘？打开「智能诊断」，再将摘要交给助手。查重会在本机读取文件并核对内容。"))
                .child(div().mt_1().line_height(px(18.)).text_color(p.muted)
                    .child("助手可解释清单、建议分组和改名。Filepace 不自动发送文件正文，也不会按回答改动文件。"));
        }
        tools
    }

    fn feed(&self, cx: &Context<Self>) -> Div {
        let chat = &self.chat;
        let p = colors(cx);
        let mut feed = col().gap_3().px_4().py_3();
        if chat.turns.is_empty() {
            if chat.attachment.is_none() && chat.input.read(cx).value().trim().is_empty()
                || (chat.providers.is_empty() && !chat.scanning)
            {
                feed = feed.child(self.suggestions(cx));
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
                                .child("可以编辑下方问题，点击「发送范围」查看清单和对话历史。"),
                        ),
                );
            }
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
                    .when_some(t.context.as_ref(), |el, a| {
                        el.child(div().text_xs().text_color(p.accent).child(a.label.clone()))
                    })
                    .child(t.question.clone()),
            );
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
                        el.child(div().line_height(px(21.)).child(text.to_string()))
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
        if !chat.busy() && chat.report.is_none() {
            feed = feed.child(self.local_tools(cx));
        }
        feed
    }

    fn attachment_bar(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        if let Some(a) = &self.chat.attachment {
            let selected = a.selected;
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
                                .child(a.label.clone()),
                        )
                        .when(a.directory.is_some(), |el| {
                            el.child(
                                glyph("update-context", "refresh-cw", "更新为当前选区或列表", p)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.attach_chat(selected, w, cx)
                                    })),
                            )
                        })
                        .child(
                            glyph("remove-context", "x", "移除附件", p).on_click(cx.listener(
                                |this, _, w, cx| {
                                    this.chat.attachment = None;
                                    this.chat.notice = None;
                                    this.chat.focus(w, cx);
                                },
                            )),
                        ),
                )
                .child(
                    col()
                        .id("attached")
                        .max_h(px(54.))
                        .overflow_y_scroll()
                        .text_xs()
                        .text_color(p.muted)
                        .children(
                            a.lines
                                .iter()
                                .chain(a.summary())
                                .map(|line| div().truncate().flex_shrink_0().child(line.clone())),
                        ),
                );
        }
        let count = self.browser.tab(self.browser.active_pane).selected.len();
        let selected = if count == 0 {
            "已选项目".to_string()
        } else {
            format!("已选 {count} 项")
        };
        row()
            .gap_1()
            .text_xs()
            .child(
                button("attach-selection", "paperclip", &selected, p)
                    .bg(p.sidebar)
                    .on_click(cx.listener(|this, _, w, cx| this.attach_chat(true, w, cx)))
                    .test_support(),
            )
            .child(
                button("attach-list", "list", "当前列表", p)
                    .bg(p.sidebar)
                    .on_click(cx.listener(|this, _, w, cx| this.attach_chat(false, w, cx))),
            )
            .child(div().flex_1())
            .child(
                glyph("reference", "at-sign", "引用当前列表中的文件", p)
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.chat.mention = if this.chat.mention.is_some() {
                            None
                        } else {
                            Some(String::new())
                        };
                        this.chat.focus(w, cx);
                    }))
                    .test_support(),
            )
    }

    pub(in crate::ui) fn chat_panel(&self, floating: bool, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let chat = &self.chat;
        let header = row()
            .h(px(48.))
            .flex_shrink_0()
            .px_3()
            .gap_1()
            .child(icon("sparkles", 18., p.accent))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("文件助手"))
            .child(div().flex_1())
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
                glyph("manage-assistants", "settings", "管理助手", p)
                    .on_click(cx.listener(|this, _, w, cx| this.open_assistants(w, cx)))
                    .test_support(),
            )
            .child(
                glyph("hide-chat", "x", "收起助手", p)
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_chat(w, cx))),
            );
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
        } else {
            let review = chat
                .attachment
                .as_ref()
                .is_some_and(Attachment::needs_review);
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
            .p_3()
            .gap_2()
            .border_t_1()
            .border_color(p.line)
            .when_some(chat.mention.as_deref(), |el, q| {
                el.child(self.references(q, cx))
            })
            .when(chat.mention.is_none(), |el| {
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
                                button("chat-disclosure", "eye", &self.disclosure(), p)
                                    .text_color(p.accent)
                                    .justify_start()
                                    .px_0()
                                    .on_click(
                                        cx.listener(|this, _, w, cx| this.show_scope(false, w, cx)),
                                    )
                                    .test_support(),
                            )
                            .child(div().text_color(p.muted).child(if external {
                                "ACP 可使用本机权限、联网并消耗额度"
                            } else {
                                "助手可能联网并消耗额度"
                            })),
                    )
                    .child(action),
            );
        let pane = col()
            .w(px(356.))
            .h_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(p.line)
            .bg(p.surface)
            .occlude()
            .when(floating, |el| el.absolute().right_0().top_0().shadow_lg())
            .child(header)
            .child(self.providers(cx))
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
            .when(floating, |el| el.absolute().right_0().top_0().w(px(356.)))
            .when(!floating, |el| el.flex_shrink_0().w(px(356.)))
            .child(self.chat_drop(pane, cx))
    }
}
