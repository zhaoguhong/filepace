//! The only external data is the text visible in "发送范围". Neither a drop
//! nor a reference opens the file, runs an assistant or starts a transfer.
use super::*;
use crate::browser::Entry;

pub(super) fn mention_query(text: &str) -> Option<&str> {
    let (before, query) = text.rsplit_once('@')?;
    if before.ends_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
        || query.contains(char::is_whitespace)
        || query.len() > 255
    {
        return None;
    }
    Some(query)
}

fn reference_candidates<'a>(browser: &'a Browser, query: &str) -> impl Iterator<Item = &'a Entry> {
    let query = query.to_lowercase();
    browser
        .entries(browser.active_pane)
        .iter()
        .map(|e| e.as_ref())
        .filter(move |e| query.is_empty() || e.name.to_lowercase().contains(&query))
        .take(6)
}

impl Attachment {
    pub(super) fn matches(&self, b: &Browser) -> bool {
        let Some(dir) = &self.directory else {
            return true;
        };
        if self.side != b.active_pane || dir != &b.tab(self.side).path {
            return false;
        }
        if let Some(overview) = &self.overview {
            return !overview.stale(b, self.selected, usize::MAX);
        }
        // A folder summary doesn't depend on the visible sample or selection.
        if self.items.is_empty() {
            return !b.tab(self.side).unavailable;
        }
        // A single selection and the current list have no rename snapshot.
        // Recheck the disclosed sample and count for them too. Only perform
        // this check on submission, never while rendering the composer.
        let tab = b.tab(self.side);
        !tab.loading
            && !tab.unavailable
            && Self::snapshot(b, self.selected, self.include_date).is_some_and(|now| {
                now.items == self.items
                    && now.label == self.label
                    && now.selection == self.selection
            })
    }
}

#[derive(Clone, Copy)]
pub(in crate::ui) enum Idea {
    Search,
    Organize,
    Rename,
    Explain,
}

impl Idea {
    pub(super) fn detail(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Search => (
                "search",
                "智能搜索",
                "找出当前文件夹和子文件夹里最近 7 天修改、至少 10 MiB 的图片。",
            ),
            Self::Organize => (
                "folder-tree",
                "整理文件分组",
                "根据文件名、类型和修改日期设计文件夹分组，列出每组用途。",
            ),
            Self::Rename => (
                "pencil",
                "批量改名",
                "给已选项目按当前顺序编号，保留原名和扩展名。",
            ),
            Self::Explain => (
                "file-text",
                "解释文件类型",
                "根据清单中的文件名说明文件类型、用途和常见打开方式。",
            ),
        }
    }
}

impl Files {
    pub(in crate::ui) fn start_idea(&mut self, idea: Idea, w: &mut Window, cx: &mut Context<Self>) {
        if !self.chat.visible {
            self.toggle_chat(w, cx);
        }
        if self.detached() {
            self.chat.notice = Some("请先返回固定目录，或取消固定。".into());
            cx.notify();
            return;
        }
        let side = self.browser.active_pane;
        let count = self.browser.tab(side).selected.len();
        if self.chat.busy() {
            self.chat.notice = Some("请先停止生成，再开始新任务。".into());
            cx.notify();
            return;
        }
        if matches!(idea, Idea::Rename) && !(2..=10_000).contains(&count) {
            self.chat.notice = Some("请先在同一文件夹选择 2 至 10,000 项。".into());
            cx.notify();
            return;
        }
        let mut context = None;
        if !matches!(idea, Idea::Search) {
            context = if matches!(idea, Idea::Organize) {
                Attachment::snapshot(&self.browser, count > 0, true)
            } else {
                Attachment::entries(&self.browser, count > 0)
            };
            if context.is_none() {
                self.chat.notice = Some("当前列表中没有可用的项目。".into());
                cx.notify();
                return;
            }
            if matches!(idea, Idea::Rename)
                && context
                    .as_ref()
                    .and_then(|a| a.selection.as_ref())
                    .is_none_or(|items| {
                        items.iter().any(|(p, _)| p.parent() != items[0].0.parent())
                    })
            {
                self.chat.notice = Some("请等列表载入完成，并选择同一文件夹内的项目。".into());
                cx.notify();
                return;
            }
        }
        let pins = self.chat.pinned.clone();
        self.chat.begin_draft(context, idea.detail().2, w, cx);
        self.chat.pinned = pins;
    }

    pub(super) fn references(&self, query: &str, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let mut list = col().gap_1().bg(p.sidebar).p_2().child(
            row()
                .text_xs()
                .justify_between()
                .child("引用当前列表 · 仅名称和属性")
                .child(
                    glyph("cancel-mention", "x", "关闭引用列表", p).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.chat.mention = None;
                            this.chat.focus(w, cx);
                        },
                    )),
                ),
        );
        let mut empty = true;
        for (index, e) in reference_candidates(&self.browser, query).enumerate() {
            empty = false;
            let (kind, color) = file_icon(&e.path, e.is_dir, p);
            let path = e.path.clone();
            list = list.child(
                button(("mention", index), "", "", p)
                    .justify_start()
                    .child(icon(kind, 16., color))
                    .child(div().truncate().flex_1().child(e.name.clone()))
                    .when(index == 0, |el| {
                        el.bg(p.selected)
                            .child(icon("corner-down-left", 14., p.muted))
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let Some(q) = &this.chat.mention else { return };
                        if reference_candidates(&this.browser, q)
                            .nth(index)
                            .is_some_and(|e| e.path == path)
                        {
                            this.accept_reference(index, w, cx);
                        }
                    })),
            );
        }
        if empty {
            list = list.child(
                div()
                    .p_1()
                    .text_xs()
                    .text_color(p.muted)
                    .child("未找到匹配项，可继续输入或关闭列表"),
            );
        }
        col().child(list.id("mentions").max_h(px(154.)).overflow_y_scroll())
    }

    pub(super) fn accept_reference(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.detached() {
            self.chat.notice = Some("请先返回固定目录，或取消固定。".into());
            self.chat.mention = None;
            cx.notify();
            return;
        }
        let Some(q) = &self.chat.mention else { return };
        let Some(e) = reference_candidates(&self.browser, q).nth(index) else {
            return;
        };
        let line = Source::entry(e);
        let text = self.chat.input.read(cx).value();
        let prefix = if mention_query(&text) == Some(q) {
            text.rsplit_once('@').unwrap().0
        } else {
            text.as_ref()
        };
        if self.add_references(vec![line], 1, w, cx) {
            self.chat.draft(prefix, w, cx);
        }
    }

    fn add_references(
        &mut self,
        lines: Vec<Source>,
        total: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(self.panel, Panel::None) || lines.is_empty() {
            return false;
        }
        let c = &mut self.chat;
        c.show_tools = false;
        c.focus(w, cx);
        if c.attachment.as_ref().is_some_and(|a| !a.references) {
            c.notice = Some("请先移除现有清单，再添加单独引用。".into());
            return false;
        }
        let a = c.attachment.get_or_insert_with(|| Attachment {
            references: true,
            ..Default::default()
        });
        let available = 20usize.saturating_sub(a.lines.len());
        if available == 0 {
            c.notice = Some("单次最多引用 20 项。".into());
            return false;
        }
        a.items.extend(lines.into_iter().take(available));
        a.details = Details::default();
        a.refresh_lines();
        a.label = format!("文件引用 · {} 项", a.lines.len());
        c.notice = (total > available).then(|| format!("本次只添加前 {available} 项。"));
        c.mention = None;
        true
    }

    pub(super) fn chat_drop(&self, el: Div, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let p = colors(cx);
        files::drag_hint(el.id("assistant-drop"), files::Target::Assistant, p)
            .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| s.bg(p.selected))
            .on_drop(cx.listener(|this, drag: &files::Drag, w, cx| {
                cx.stop_propagation();
                let items = drag.items();
                if !matches!(this.panel, Panel::None) || items.is_empty() {
                    return;
                }
                let side = this.browser.active_pane;
                if this.chat.attachment.is_none()
                    && this.browser.tab(side).selected.len() == items.len()
                    && this.browser.selected_items(side) == items
                {
                    this.attach_chat(true, w, cx);
                    return;
                }
                let lines = items
                    .iter()
                    .take(20)
                    .filter_map(|(path, folder)| Source::dropped(path, Some(*folder)))
                    .collect();
                this.add_references(lines, items.len(), w, cx);
            }))
            .on_drop(cx.listener(|this, external: &gpui::ExternalPaths, w, cx| {
                cx.stop_propagation();
                let lines = external
                    .paths()
                    .iter()
                    .take(20)
                    .filter_map(|p| Source::dropped(p, None))
                    .collect();
                this.add_references(lines, external.paths().len(), w, cx);
            }))
    }
}

impl Chat {
    pub(super) fn begin_draft(
        &mut self,
        context: Option<Attachment>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Files>,
    ) {
        // A follow-up from a report or an action belongs to this conversation.
        // Only park it if preparing the draft would overwrite unsent work.
        if self.attachment.is_some() || !self.input.read(cx).value().trim().is_empty() {
            self.conversation(None, w, cx);
        }
        self.attachment = context;
        self.notice = None;
        self.choosing = false;
        self.show_history = false;
        self.draft(text, w, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn references_do_not_capture_emails_or_completed_words() {
        assert_eq!(mention_query("看看@资料"), Some("资料"));
        assert_eq!(mention_query("a@b.com"), None);
        assert_eq!(mention_query("@file 解释"), None);
        assert_eq!(mention_query("问 @"), Some(""));
    }
}
