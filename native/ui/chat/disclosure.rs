use super::*;

use crate::ui::panels::button as control;
use overview::Scope;

impl Files {
    pub(super) fn disclosure(&self, prior: &[Prior<'_>]) -> String {
        if prior.iter().any(Prior::elsewhere) {
            return "含其他目录或栏的历史".into();
        }
        let count = prior.len();
        let disclosed = |a: &Attachment| a.lines.len() + a.summary().count();
        let mut lines = self.chat.attachment.as_ref().map_or(0, disclosed);
        for item in prior {
            lines += item.turn.context.as_ref().map_or(0, disclosed);
        }
        match (count, lines) {
            (0, 0) => "仅发送问题".into(),
            (0, _)
                if self
                    .chat
                    .attachment
                    .as_ref()
                    .is_some_and(|a| !a.items.is_empty() && !a.needs_review()) =>
            {
                "问题 + 名称和属性".into()
            }
            (0, _) => format!("问题 + {lines} 行摘要"),
            (_, 0) => format!("问题 + {count} 轮历史"),
            _ => format!("问题 + {count} 轮历史 · {lines} 行附件"),
        }
    }

    pub(super) fn show_scope(&mut self, retry: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.panel = Panel::ChatScope { retry };
        self.dialog_focus.focus(w, cx);
        cx.notify();
    }

    fn history_choices(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let mut bar = row()
            .gap_1()
            .text_xs()
            .child(div().text_color(p.muted).child("历史"));
        for (id, label, scope) in [
            ("recent-history", "最近 3 轮", HistoryScope::Recent),
            ("here-history", "仅当前位置", HistoryScope::Here),
            ("no-history", "不附带", HistoryScope::Off),
        ] {
            let selected = self.chat.history == scope;
            bar = bar.child(
                control(id, "", label, p)
                    .aria_selected(selected)
                    .when(selected, |el| el.bg(p.selected).text_color(p.accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chat.history = scope;
                        cx.notify();
                    }))
                    .test_support(),
            );
        }
        bar
    }

    fn attachment_choices(&self, stale: bool, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let mut bar = row().flex_wrap().gap_1().text_xs();
        let attachment = self.chat.attachment.as_ref();
        let overview = attachment.is_some_and(|a| a.overview.is_some());
        if stale {
            if let Some(a) = attachment.filter(|a| self.can_refresh_attachment(a)) {
                let label = if a.overview.is_some() {
                    "更新概况"
                } else {
                    "更新清单"
                };
                bar = bar.child(
                    control("scope-refresh", "refresh-cw", label, p)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.refresh_attachment(w, cx);
                            this.dialog_focus.focus(w, cx);
                        }))
                        .test_support(),
                );
            }
        } else if !self.detached() && (attachment.is_none() || overview) {
            let selected = !self
                .browser
                .tab(self.browser.active_pane)
                .selected
                .is_empty();
            for (id, label, scope, names) in [
                ("overview-list", "列表概况", Scope::List, false),
                ("overview-selection", "选区概况", Scope::Selection, false),
                ("scope-list", "附上列表", Scope::List, true),
                ("scope-selection", "附上所选", Scope::Selection, true),
            ] {
                if scope == Scope::Selection && !selected {
                    continue;
                }
                let active =
                    !names && attachment.is_some_and(|a| a.selected == (scope == Scope::Selection));
                bar = bar.child(
                    control(id, if names { "paperclip" } else { "" }, label, p)
                        .aria_selected(active)
                        .when(active, |el| el.bg(p.selected).text_color(p.accent))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if names {
                                this.attach_chat(scope == Scope::Selection, w, cx);
                                this.dialog_focus.focus(w, cx);
                            } else {
                                this.attach_overview(scope);
                                cx.notify();
                            }
                        }))
                        .test_support(),
                );
            }
        }
        if attachment.is_some() {
            bar = bar.child(div().flex_1()).child(
                control("scope-remove", "x", "移除附件", p)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.chat.attachment = None;
                        this.chat.notice = None;
                        cx.notify();
                    }))
                    .test_support(),
            );
        }
        bar
    }

    pub(in crate::ui) fn chat_scope(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let chat = &self.chat;
        let label = chat
            .providers
            .get(chat.active)
            .map_or_else(|| "尚未选择助手".to_owned(), |p| p.label.clone());
        let request = |question: &str, attachment: Option<&Attachment>| {
            let mut card = col()
                .flex_shrink_0()
                .gap_1()
                .p_2()
                .rounded_md()
                .bg(p.sidebar)
                .child(if question.is_empty() {
                    "还没有输入问题".to_owned()
                } else {
                    question.to_owned()
                });
            if let Some(attachment) = attachment {
                let line = |s: &String| div().flex_shrink_0().text_xs().child(s.clone());
                if attachment.items.is_empty() {
                    card = card
                        .child(div().text_color(p.accent).child(attachment.label.clone()))
                        .children(
                            attachment
                                .lines
                                .iter()
                                .chain(attachment.summary())
                                .map(line),
                        );
                } else {
                    if attachment.summary().next().is_some() {
                        card = card
                            .child(div().text_color(p.accent).child("附加摘要"))
                            .children(attachment.summary().map(line));
                    }
                    card = card
                        .child(div().text_color(p.accent).child(attachment.label.clone()))
                        .children(attachment.lines.iter().map(line));
                }
            }
            card
        };
        let retry = matches!(self.panel, Panel::ChatScope { retry: true });
        let prior = self.prior_turns(retry);
        let height = (window.viewport_size().height - px(136.)).clamp(px(300.), px(650.));
        let body =
            col()
                .max_h(height)
                .p_3()
                .gap_2()
                .when(height < px(450.), |el| el.gap_1())
                .child(
                    row()
                        .gap_2()
                        .flex_shrink_0()
                        .child(icon("sparkles", 16., p.accent))
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .child(self.history_choices(cx)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("目录路径仅在本机显示。清单不含正文，历史回答每条最多 3,000 字。"),
                )
                .child(div().text_xs().text_color(p.muted).child(
                    "第三方助手可能联网并使用账号额度。ACP 助手还可能以自己的权限调用本机工具。",
                ))
                .when(prior.iter().any(Prior::elsewhere), |el| {
                    el.child(div().text_color(p.danger).child(
                        "包含其他目录或栏的历史。选「仅当前位置」可只保留同目录、同栏的对话。",
                    ))
                });
        let attachment = chat.attachment.as_ref();
        let overview = attachment.is_some_and(|a| a.overview.is_some());
        let short = attachment.is_none() || overview;
        let current = request(chat.input.read(cx).value().trim(), attachment);
        let mut content = col()
            .gap_2()
            .child(
                row()
                    .gap_3()
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("当前问题"),
                    )
                    .when(attachment.is_none_or(|a| a.directory.is_some()), |el| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(self.chat_directory("scope-directory", cx)),
                        )
                    }),
            )
            .when_some(chat.notice.clone(), |el, message| {
                el.child(div().text_xs().text_color(p.danger).child(message))
            });
        // Show the question and lightweight summary above the controls, even
        // in a small window. A long list stays below its editing controls.
        let stale = attachment.is_some_and(|a| a.stale(&self.browser));
        let controls = self.attachment_choices(stale, cx);
        if stale {
            content =
                content
                    .child(div().text_color(p.danger).child(
                        "附件与当前列表或选区不符，暂不能发送。请核对位置后更新或移除附件。",
                    ))
                    .child(controls)
                    .child(current);
        } else if short {
            content = content.child(current).child(controls);
            if !self.detached() {
                content = content.child(div().text_xs().text_color(p.muted).child(
                    "本轮概况不含名称。逐项分组请附上清单，批量改名请附上所选（最多发送 20 项）。",
                ));
            }
            if !overview {
                content = content.child(self.metadata_controls(cx));
            }
        } else {
            content = content
                .child(controls)
                .child(self.metadata_controls(cx))
                .child(current);
        }
        for (index, item) in prior.iter().enumerate() {
            let t = item.turn;
            content = content
                .child(
                    row()
                        .mt_1()
                        .gap_2()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                            "附带对话 {} · {}",
                            index + 1,
                            item.location()
                        )))
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_xs()
                                .text_color(p.muted)
                                .child(name(&t.directory)),
                        ),
                )
                .child(request(&t.question, t.context.as_ref()))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.muted)
                        .child(t.history_excerpt()),
                );
        }
        body.child(
            div()
                .id("scope-preview")
                .min_h_0()
                .overflow_y_scroll()
                .child(content),
        )
        .child(
            row()
                .flex_shrink_0()
                .justify_end()
                .gap_2()
                .child(
                    control("back-chat", "", "返回编辑", p)
                        .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx)))
                        .test_support(),
                )
                .when(
                    !stale
                        && !chat.busy()
                        && !chat.input.read(cx).value().trim().is_empty()
                        && chat.providers.get(chat.active).is_some(),
                    |el| {
                        el.child(
                            control("scope-send", "arrow-up", "确认发送", p)
                                .bg(p.selected)
                                .text_color(p.accent)
                                .on_click(cx.listener(|this, _, w, cx| this.send_chat(w, cx)))
                                .test_support(),
                        )
                    },
                ),
        )
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn demo_disclosure(&self, include: bool) {
        assert_eq!(self.chat.history != HistoryScope::Off, include);
        let previous = self.prior_turns(false);
        assert_eq!(previous.len(), usize::from(include));
        if include {
            assert_eq!(
                previous[0].request()["user"]["attachment"]
                    .as_array()
                    .unwrap()
                    .len(),
                13
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_matches_the_disclosed_excerpt_and_turn_window() {
        let mut turns: [Turn; 4] = std::array::from_fn(|_| Turn {
            answer: "不应附带".into(),
            ..Default::default()
        });
        turns[1].error = Some("失败".into());
        turns[2].answer.clear();
        turns[3].answer = "文".repeat(3001);
        let sent = Prior::collect(&turns, HistoryScope::Recent, Path::new(""), 0);
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1].request()["answer"], "文".repeat(3000));
        assert_eq!(sent[1].request()["answer"], turns[3].history_excerpt());
    }

    #[test]
    fn history_respects_opt_out_and_excludes_local_selection_paths() {
        let turn = Turn {
            question: "整理".into(),
            answer: "文字".into(),
            error: None,
            context: Some(Attachment {
                label: "已选".into(),
                lines: vec!["样本.txt".into()],
                selection: Some(vec![(PathBuf::from("/private/example/样本.txt"), false)]),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!turn.request().to_string().contains("private"));
        let turns = [turn];
        assert_eq!(
            Prior::collect(&turns, HistoryScope::Recent, Path::new(""), 0)[0].request()["user"]["attachment"]
                [0],
            "样本.txt"
        );
        assert!(
            !Prior::collect(&turns, HistoryScope::Recent, Path::new(""), 0)[0]
                .request()
                .to_string()
                .contains("private")
        );
        assert!(Prior::collect(&turns, HistoryScope::Off, Path::new(""), 0).is_empty());
    }
}
