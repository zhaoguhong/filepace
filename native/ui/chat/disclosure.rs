use super::*;

impl Chat {
    pub(super) fn disclosure(&self) -> String {
        let mut count = 0;
        let mut lines = self.attachment.as_ref().map_or(0, |a| a.lines.len());
        for turn in recent(&self.turns, self.include_history) {
            count += 1;
            lines += turn.context.as_ref().map_or(0, |a| a.lines.len());
        }
        match (count, lines) {
            (0, 0) => "发送范围 · 仅当前问题".into(),
            (0, _) => format!("发送范围 · {lines} 行清单"),
            (_, 0) => format!("发送范围 · {count} 轮历史"),
            _ => format!("发送范围 · {count} 轮历史 · {lines} 行清单"),
        }
    }
}

impl Files {
    pub(in crate::ui) fn chat_scope(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let chat = &self.chat;
        let label = chat
            .providers
            .get(chat.active)
            .map_or("尚未选择助手", |p| p.label);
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
                card = card
                    .child(div().text_color(p.accent).child(attachment.label.clone()))
                    .children(
                        attachment
                            .lines
                            .iter()
                            .map(|line| div().flex_shrink_0().text_xs().child(line.clone())),
                    );
            }
            card
        };
        let toggle = button(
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
        let mut body = col()
            .p_3()
            .gap_2()
            .child(
                row()
                    .gap_2()
                    .child(icon("sparkles", 16., p.accent))
                    .child(label)
                    .child(div().flex_1())
                    .child(toggle),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("下方列出下一次提问会附带的内容。历史回答每条最多 3,000 字。清单仅含显示的文字，不附文件内容。"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("第三方助手可能联网并使用账号额度。ACP 助手还可能以自己的权限调用本机工具。"),
            )
            .child(div().font_weight(FontWeight::SEMIBOLD).child("当前问题"))
            .child(request(
                chat.input.read(cx).value().trim(),
                chat.attachment.as_ref(),
            ));
        for (index, t) in recent(&chat.turns, chat.include_history).enumerate() {
            let answer = t.history_excerpt();
            body = body
                .child(
                    div()
                        .mt_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("附带对话 {}", index + 1)),
                )
                .child(request(&t.question, t.context.as_ref()))
                .child(div().flex_shrink_0().text_color(p.muted).child(answer));
        }
        body.child(
            row().justify_end().child(
                button("back-chat", "", "返回编辑", p)
                    .bg(p.selected)
                    .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx))),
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
