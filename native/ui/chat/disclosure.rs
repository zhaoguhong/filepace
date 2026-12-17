use super::*;

impl Files {
    pub(super) fn outgoing_turns(&self) -> &[Turn] {
        let turns = &self.chat.turns;
        if matches!(self.panel, Panel::ChatScope { retry: true })
            && let Some((_, earlier)) = turns.split_last()
        {
            return earlier;
        }
        turns
    }

    pub(super) fn review_history(&self) -> bool {
        recent(self.outgoing_turns(), self.chat.include_history)
            .any(|t| t.directory != self.chat_root() || t.side != self.browser.active_pane)
    }

    pub(super) fn disclosure(&self) -> String {
        if self.review_history() {
            return "含其他目录或栏的历史".into();
        }
        let mut count = 0;
        let disclosed = |a: &Attachment| a.lines.len() + a.summary().count();
        let mut lines = self.chat.attachment.as_ref().map_or(0, disclosed);
        for turn in recent(self.outgoing_turns(), self.chat.include_history) {
            count += 1;
            lines += turn.context.as_ref().map_or(0, disclosed);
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
            _ => format!("问题 + {count} 轮历史 · {lines} 行清单"),
        }
    }

    pub(super) fn show_scope(&mut self, retry: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.panel = Panel::ChatScope { retry };
        self.dialog_focus.focus(w, cx);
        cx.notify();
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
        let toggle = crate::ui::panels::button(
            "include-history",
            if chat.include_history {
                "square-check"
            } else {
                "square"
            },
            "附带最近 3 轮中的已完成对话",
            p,
        )
        .when(chat.include_history, |el| {
            el.bg(p.selected).text_color(p.accent)
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.chat.include_history = !this.chat.include_history;
            cx.notify();
        }))
        .test_support();
        let height = (window.viewport_size().height - px(150.)).clamp(px(350.), px(650.));
        let body = col()
            .max_h(height)
            .p_3()
            .gap_2()
            .child(
                row()
                    .gap_2()
                    .child(icon("sparkles", 16., p.accent))
                    .flex_shrink_0()
                    .child(div().flex_1().truncate().child(label))
                    .child(toggle),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("仅发送下方卡片中的内容和勾选的历史对话。每条历史回答最多 3,000 字。清单不附完整路径或文件正文。"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("第三方助手可能联网并使用账号额度。ACP 助手还可能以自己的权限调用本机工具。"),
            )
            .when(self.review_history(),|el| el.child(div().text_color(p.danger)
                .child("历史中有其他目录或栏的对话。可取消勾选上方的历史选项。")))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("当前问题"))
            .when(chat.attachment.as_ref().is_none_or(|a| a.directory.is_some()), |el| {
                el.child(self.chat_directory("scope-directory", cx))
            })
            .child(self.metadata_controls(cx))
            .when(chat.attachment.is_none() && !self.detached(), |el| {
                let mut bar = row().gap_1();
                for (id, selected, label) in [("scope-list",false,"附加当前列表"),("scope-selection",true,"附加已选项目")] {
                    bar = bar.child(crate::ui::panels::button(id,"paperclip",label,p)
                        .on_click(cx.listener(move |this,_,w,cx| {
                            this.attach_chat(selected,w,cx);
                            this.dialog_focus.focus(w,cx);
                        })).test_support());
                }
                el.child(bar)
            })
            .when_some(chat.notice.clone(),|el,message| el.child(div().text_xs().text_color(p.danger).child(message)))
            ;
        let mut content = col().gap_2().child(request(
            chat.input.read(cx).value().trim(),
            chat.attachment.as_ref(),
        ));
        for (index, t) in recent(self.outgoing_turns(), chat.include_history).enumerate() {
            let answer = t.history_excerpt();
            content = content
                .child(
                    div()
                        .mt_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("附带对话 {} · {}", index + 1, name(&t.directory))),
                )
                .child(request(&t.question, t.context.as_ref()))
                .child(div().flex_shrink_0().text_color(p.muted).child(answer));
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
                    crate::ui::panels::button("back-chat", "", "返回编辑", p)
                        .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx)))
                        .test_support(),
                )
                .when(
                    !chat.busy()
                        && !chat.input.read(cx).value().trim().is_empty()
                        && chat.providers.get(chat.active).is_some(),
                    |el| {
                        el.child(
                            crate::ui::panels::button("scope-send", "arrow-up", "确认发送", p)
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
        let chat = &self.chat;
        assert_eq!(chat.include_history, include);
        let previous = history(&chat.turns, chat.include_history);
        assert_eq!(previous.len(), usize::from(include));
        if include {
            assert_eq!(
                previous[0]["user"]["attachment"].as_array().unwrap().len(),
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
        let sent = history(&turns, true);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["answer"], "文".repeat(3000));
        assert_eq!(sent[0]["answer"], turns[3].history_excerpt());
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
            history(&turns, true)[0]["user"]["attachment"][0],
            "样本.txt"
        );
        assert!(!history(&turns, true)[0].to_string().contains("private"));
        assert!(history(&turns, false).is_empty());
        assert_eq!(recent(&turns, false).count(), 0);
    }
}
