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

// Retain only row numbers with the current draft. A new query gets a fresh
// list and a different pane, sort, filter or watcher snapshot changes its version.
#[derive(Clone, Copy)]
struct Candidates {
    version: u64,
    indices: [Option<usize>; 6],
    cursor: usize,
}

pub(super) enum ReferenceAction {
    Previous,
    Next,
    Close,
}

pub(super) struct Mention {
    query: String,
    shown: std::cell::Cell<Option<Candidates>>,
    scroll: ScrollHandle,
}

impl From<&str> for Mention {
    fn from(query: &str) -> Self {
        Self {
            query: query.to_owned(),
            shown: Default::default(),
            scroll: ScrollHandle::new(),
        }
    }
}

impl Mention {
    pub(super) fn query(&self) -> &str {
        &self.query
    }

    fn stale(&self, browser: &Browser) -> bool {
        self.shown
            .get()
            .is_some_and(|c| c.version != browser.row_version(browser.active_pane))
    }

    pub(super) fn cursor(&self) -> usize {
        self.shown.get().map_or(0, |c| c.cursor)
    }

    fn step(&self, down: bool) -> bool {
        let Some(mut list) = self.shown.get() else {
            return false;
        };
        let count = list.indices.iter().flatten().count();
        if count == 0 {
            return false;
        }
        list.cursor = (list.cursor + if down { 1 } else { count - 1 }) % count;
        self.scroll.scroll_to_item(list.cursor);
        self.shown.set(Some(list));
        true
    }

    fn candidates<'a>(&self, browser: &'a Browser) -> impl Iterator<Item = &'a Entry> {
        let side = browser.active_pane;
        let version = browser.row_version(side);
        let entries = browser.entries(side);
        let shown = self
            .shown
            .get()
            .filter(|c| c.version == version)
            .unwrap_or_else(|| {
                let needle = self.query.to_lowercase();
                let mut matches = entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, row)| row.matches(&needle).then_some(i));
                let list = Candidates {
                    version,
                    indices: std::array::from_fn(|_| matches.next()),
                    cursor: 0,
                };
                self.scroll.scroll_to_item(0);
                self.shown.set(Some(list));
                list
            });
        shown
            .indices
            .into_iter()
            .flatten()
            .map(move |i| entries[i].as_ref())
    }
}

impl Attachment {
    pub(super) fn matches(&self, b: &Browser) -> bool {
        let Some(dir) = &self.directory else {
            return true;
        };
        if self.side != b.active_pane || dir != &b.tab(self.side).path {
            return false;
        }
        if let Some(rows) = &self.rows {
            return !rows.stale(b, self.selected);
        }
        // A folder summary doesn't depend on the visible sample or selection.
        if self.items.is_empty() {
            return !b.tab(self.side).unavailable;
        }
        // A single selection and the current list have no rename snapshot.
        // Recheck the disclosed sample, order and count at submission, even
        // if the composer previously checked the same view.
        let tab = b.tab(self.side);
        !tab.loading
            && !tab.unavailable
            && (!self.selected || self.total == tab.selected.len())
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

    pub(super) fn reference_action(
        &mut self,
        action: ReferenceAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mention) = &self.chat.mention else {
            return;
        };
        if !matches!(self.panel, Panel::None) || !self.chat.has_focus(w, cx) || self.detached() {
            return;
        }
        match action {
            ReferenceAction::Close => self.chat.mention = None,
            ReferenceAction::Next | ReferenceAction::Previous => {
                if mention.stale(&self.browser)
                    || !mention.step(matches!(action, ReferenceAction::Next))
                {
                    return;
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn references(&self, mention: &Mention, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let header = row()
            .text_xs()
            .justify_between()
            .child("仅引用名称和属性 · ↑↓ 选择")
            .child(
                glyph("cancel-mention", "x", "关闭引用列表", p).on_click(cx.listener(
                    |this, _, w, cx| {
                        this.chat.mention = None;
                        this.chat.focus(w, cx);
                    },
                )),
            );
        let mut list = col()
            .id("mentions")
            .gap_1()
            .max_h(px(124.))
            .track_scroll(&mention.scroll)
            .overflow_y_scroll();
        let mut empty = true;
        for (index, e) in mention.candidates(&self.browser).enumerate() {
            empty = false;
            let (kind, color) = file_icon(&e.path, e.is_dir, p);
            let path = e.path.clone();
            list = list.child(
                button(("mention", index), "", "", p)
                    .test_support()
                    .aria_selected(index == mention.cursor())
                    .flex_shrink_0()
                    .justify_start()
                    .child(icon(kind, 16., color))
                    .child(div().truncate().flex_1().child(e.name.clone()))
                    .when(index == mention.cursor(), |el| {
                        el.bg(p.selected)
                            .child(icon("corner-down-left", 14., p.muted))
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let Some(q) = &this.chat.mention else { return };
                        if !q.stale(&this.browser)
                            && q.candidates(&this.browser)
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
        col().gap_1().bg(p.sidebar).p_2().child(header).child(list)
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
        // Enter may arrive after a filesystem update but before the new
        // candidates have been drawn. Never substitute an unseen match.
        if q.stale(&self.browser) {
            self.chat.notice = Some("列表已更新，请核对后重新选择引用。".into());
            cx.notify();
            return;
        }
        let Some(e) = q.candidates(&self.browser).nth(index) else {
            return;
        };
        let line = Source::entry(e);
        let text = self.chat.input.read(cx).value();
        let prefix = if mention_query(&text) == Some(q.query()) {
            text.rsplit_once('@').unwrap().0
        } else {
            text.as_ref()
        };
        if self.add_references(vec![line], 1, w, cx) {
            self.chat.draft(prefix, w, cx);
        }
    }

    #[cfg(feature = "ui-smoke")]
    pub(in crate::ui) fn check_reference(&self, text: &str, row: Option<usize>, cx: &App) {
        assert_eq!(self.chat.input.read(cx).value().trim(), text);
        assert!(self.chat.turns.is_empty() && !self.chat.busy());
        assert!(self.chat.mention.is_none());
        let expected =
            row.map(|i| Source::entry(&self.browser.entries(self.browser.active_pane)[i]));
        assert!(
            self.chat.attachment.as_ref().map(|a| a.items.as_slice())
                == expected.as_ref().map(std::slice::from_ref)
        );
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
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn loaded(b: &mut Browser) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while b.tab(b.active_pane).loading {
            b.poll();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn reference_rows_follow_filters_order_and_the_current_pane() {
        let dir = tempfile::tempdir().unwrap();
        for i in 1..=8 {
            fs::write(dir.path().join(format!("旅行-Photo-{i}.JPG")), []).unwrap();
        }
        fs::write(dir.path().join("笔记.txt"), []).unwrap();
        let mut b = Browser::new(dir.path().into());
        loaded(&mut b);
        b.toggle_split();
        let mention = Mention::from("旅行-pHoTO");
        let names = |b: &Browser| {
            mention
                .candidates(b)
                .map(|e| e.name.clone())
                .collect::<Vec<_>>()
        };
        let shown = names(&b);
        assert_eq!(shown.len(), 6);
        assert_eq!(shown[0], "旅行-Photo-1.JPG");
        assert_eq!(shown[5], "旅行-Photo-6.JPG");
        assert!(mention.step(false));
        assert_eq!(mention.cursor(), 5);
        assert!(mention.step(true));
        assert_eq!(mention.cursor(), 0);
        assert!(mention.step(true));
        b.select(0, 3, false, false);
        assert!(!mention.stale(&b));
        assert_eq!(names(&b), shown);
        assert_eq!(mention.cursor(), 1);
        b.sort_by(0, crate::browser::Sort::Name);
        assert!(mention.stale(&b));
        assert_eq!(names(&b)[0], "旅行-Photo-8.JPG");
        assert_eq!(mention.cursor(), 0);
        b.set_filter(0, "笔记".into());
        assert!(mention.stale(&b));
        assert!(names(&b).is_empty());
        assert!(!mention.step(false));
        b.focus(1);
        assert!(mention.stale(&b));
        assert_eq!(names(&b), shown);
        b.set_filter(1, "Photo-2".into());
        assert_eq!(names(&b), ["旅行-Photo-2.JPG"]);
        b.focus(0);
        assert!(mention.stale(&b));
        assert!(names(&b).is_empty());
    }

    #[test]
    #[ignore = "times @ references near the end of a 100,000-file directory"]
    fn benchmark_reference_candidates() {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..100_000 {
            fs::write(dir.path().join(format!("旅途-Photo-{index:05}.JPG")), b"").unwrap();
        }
        let mut b = Browser::new(dir.path().into());
        loaded(&mut b);
        assert_eq!(b.entries(0).len(), 100_000);
        let mut first = Vec::new();
        let mut repeated = Vec::new();
        for n in 0..7 {
            let query = format!("photo-{}.jpg", 99_999 - n);
            let start = Instant::now();
            let mention = Mention::from(query.as_str());
            let result: Vec<_> = mention.candidates(&b).collect();
            first.push(start.elapsed());
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].name, format!("旅途-Photo-{}.JPG", 99_999 - n));
            let start = Instant::now();
            for _ in 0..10 {
                assert_eq!(mention.candidates(&b).count(), 1);
            }
            repeated.push(start.elapsed());
        }
        first.sort();
        repeated.sort();
        eprintln!("@ reference, new query {first:?}, 10 repeats {repeated:?}");
    }

    #[test]
    fn references_do_not_capture_emails_or_completed_words() {
        assert_eq!(mention_query("看看@资料"), Some("资料"));
        assert_eq!(mention_query("a@b.com"), None);
        assert_eq!(mention_query("@file 解释"), None);
        assert_eq!(mention_query("问 @"), Some(""));
    }
}
