use super::*;
mod disclosure;
mod history;
use history::{HistoryScope, Prior};
mod local;
mod manage;
mod metadata;
use metadata::{Details, Review, Source};
#[cfg(all(test, unix, not(feature = "ui-smoke")))]
mod offline;
mod overview;
use overview::Rows;
mod plans;
mod reports;
mod sessions;
mod sources;
use sources::Mention;
mod suggestions;
pub(super) use plans::GroupMove;
pub(super) use sources::Idea;
mod view;
use crate::assistant::{self, Event, Provider, Running};
use gpui::{
    Div, ScrollHandle,
    component::input::{Textarea, TextareaState},
};
use gpui::{Focusable, FontWeight, TestSupportExt};
use serde_json::{Value, json};
use std::sync::mpsc::TryRecvError;

#[derive(Clone, Default, PartialEq)]
struct Attachment {
    side: usize,
    // Metadata for a snapshot stays local. A typed reference never implies read permission.
    directory: Option<PathBuf>,
    references: bool,
    selected: bool,
    total: usize,
    include_date: bool,
    items: Vec<Source>,
    overview: Option<Vec<String>>,
    rows: Option<Rows>,
    review: Review,
    details: Details,
    label: String,
    lines: Vec<String>,
    // Only the displayed lines are serialized. Keep exact local paths
    // separately for an optional, user-initiated rename preview.
    selection: Option<Vec<(PathBuf, bool)>>,
}

impl Attachment {
    fn entries(browser: &Browser, selected: bool) -> Option<Self> {
        Self::snapshot(browser, selected, false)
    }
    fn snapshot(browser: &Browser, selected: bool, include_date: bool) -> Option<Self> {
        let side = browser.active_pane;
        let tab = browser.tab(side);
        let snapshot = Self {
            include_date,
            selected,
            side,
            review: Review::new(browser, selected),
            directory: Some(tab.path.clone()),
            ..Default::default()
        };
        let items = browser
            .entries(side)
            .iter()
            .filter(|e| !selected || tab.selected.contains(&e.path))
            .take(20)
            .map(|e| Source::entry(e))
            .collect::<Vec<_>>();
        let total = if selected {
            tab.selected.len()
        } else {
            browser.entries(side).len()
        };
        if selected && (tab.select_after_load || tab.restoring_selection()) {
            return None;
        }
        let (selection, rows) = match (selected, total) {
            (true, 2..=10_000) => {
                let paths = browser.selected_items(side);
                if paths.len() != total {
                    return None;
                }
                (Some(paths), None)
            }
            (true, 10_001..) => (None, Some(Rows::selection(browser)?)),
            _ => (None, None),
        };
        let count = if total > items.len() {
            format!("{total} 项 · 发前 {} 项", items.len())
        } else {
            format!("{total} 项")
        };
        if items.is_empty() {
            return None;
        }
        let mut data = Self {
            label: format!("{} · {count}", Self::list_label(browser, selected)),
            selection,
            rows,
            total,
            items,
            ..snapshot
        };
        data.refresh_lines();
        Some(data)
    }
}

#[derive(Default)]
struct Turn {
    local: Option<local::ResultCard>,
    asked_on: chrono::NaiveDate,
    side: usize,
    directory: PathBuf,
    active_group: Option<usize>,
    question: String,
    context: Option<Attachment>,
    answer: String,
    error: Option<String>,
}

impl Turn {
    fn send(&self, provider: Provider, history: Vec<Value>) -> Running {
        assistant::ask_with_instructions(provider, self.request(), history, plans::INSTRUCTIONS)
    }

    fn history_excerpt(&self) -> String {
        self.answer.chars().take(3000).collect()
    }

    fn request(&self) -> Value {
        let mut request =
            json!({"question":self.question,"attachment":self.context.as_ref().map(|a|&a.lines)});
        if let Some(a) = &self.context {
            request["scope"] = json!(a.label);
            let summary: Vec<_> = a.summary().collect();
            if !summary.is_empty() {
                request["summary"] = json!(summary);
            }
        }
        request
    }
}

pub(super) struct Chat {
    pub(super) visible: bool,
    input: Entity<TextareaState>,
    providers: Vec<Provider>,
    all_providers: Vec<Provider>,
    management: manage::Management,
    prefs: profile::AssistantPrefs,
    sessions: sessions::Sessions,
    scanning: bool,
    scan_id: u64,
    disconnected: bool,
    pinned: Option<PathBuf>,
    show_history: bool,
    show_tools: bool,
    mention: Option<Mention>,
    report: Option<(Box<Panel>, String)>,
    respondent: Option<Provider>,
    active: usize,
    choosing: bool,
    history: HistoryScope,
    turns: Vec<Turn>,
    running: Option<Running>,
    attachment: Option<Attachment>,
    notice: Option<String>,
    scroll: ScrollHandle,
}

impl Chat {
    fn composer(window: &mut Window, cx: &mut Context<Files>) -> Entity<TextareaState> {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 5)
                .submit_on_enter(true)
                .placeholder("输入问题，或用 @ 引用文件…")
        });
        cx.subscribe_in(&input, window, |this, input, event: &InputEvent, w, cx| {
            if this.chat.input != *input || !this.chat.visible || !matches!(this.panel, Panel::None)
            {
                return;
            }
            if matches!(event, InputEvent::Change) {
                this.chat.show_tools = false;
                this.chat.mention =
                    sources::mention_query(&input.read(cx).value()).map(Mention::from);
                cx.notify();
            } else if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                if let Some(mention) = &this.chat.mention {
                    this.accept_reference(mention.cursor(), w, cx);
                } else {
                    this.send_chat(w, cx);
                }
            }
        })
        .detach();
        input
    }
    pub(super) fn new(window: &mut Window, cx: &mut Context<Files>) -> Self {
        Self {
            visible: false,
            input: Self::composer(window, cx),
            scanning: false,
            scan_id: 0,
            disconnected: false,
            all_providers: vec![],
            management: Default::default(),
            prefs: Default::default(),
            sessions: Default::default(),
            pinned: None,
            show_history: false,
            show_tools: false,
            mention: None,
            report: None,
            respondent: None,
            providers: Vec::new(),
            active: 0,
            choosing: false,
            history: HistoryScope::default(),
            turns: Vec::new(),
            running: None,
            attachment: None,
            notice: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.visible && self.input.read(cx).focus_handle(cx).is_focused(window)
    }
    pub(super) fn busy(&self) -> bool {
        self.running.is_some()
    }

    pub(super) fn poll(&mut self) -> bool {
        let management = self.management.poll();
        let (Some(run), Some(turn)) = (&self.running, self.turns.last_mut()) else {
            return management;
        };
        let mut changed = false;
        for _ in 0..128 {
            let finished = match run.events.try_recv() {
                Ok(Event::Models(_)) => continue,
                Ok(Event::Delta(text)) => {
                    turn.answer.push_str(&text);
                    changed = true;
                    continue;
                }
                Ok(Event::Finished(result)) => result.err(),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => Some("与助手的连接已断开".into()),
            };
            turn.error = finished.or_else(|| {
                turn.answer
                    .trim()
                    .is_empty()
                    .then(|| "助手没有返回内容，请重试。".into())
            });
            if let Some(provider) = self.respondent.take() {
                self.management.record(&provider, turn.error.as_deref());
            }
            self.running = None;
            changed = true;
            break;
        }
        if changed {
            self.scroll.scroll_to_bottom();
        }
        changed || management
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Files>) {
        self.input.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    pub(super) fn draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Files>) {
        self.mention = None;
        self.input.update(cx, |field, cx| {
            field.set_value(text.to_owned(), window, cx);
            field.set_selected_range(text.len()..text.len(), cx);
        });
        self.focus(window, cx);
    }

    #[cfg(feature = "ui-smoke")]
    fn reset(&mut self, w: &mut Window, cx: &mut Context<Files>) {
        self.running = None;
        self.turns.clear();
        self.history = HistoryScope::default();
        self.show_tools = false;
        self.pinned = None;
        self.attachment = None;
        self.choosing = false;
        self.notice = None;
        self.draft("", w, cx);
    }
}

impl Files {
    pub(super) fn toggle_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let chat = &mut self.chat;
        chat.visible = !chat.visible;
        chat.choosing = false;
        if chat.visible {
            chat.focus(w, cx);
            if !chat.scanning {
                self.refresh_assistants(cx);
            }
        } else {
            self.focus.focus(w, cx);
        }
        cx.notify();
    }

    fn retry_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let chat = &mut self.chat;
        if chat.busy() || chat.turns.is_empty() {
            return;
        }
        if chat.attachment.is_some() || !chat.input.read(cx).value().is_empty() {
            chat.notice = Some("输入框中已有草稿，请先发送或清空草稿。".into());
            cx.notify();
            return;
        }
        let last = chat.turns.last().unwrap();
        let same_place = self.browser.active_pane == last.side
            && self.browser.tab(last.side).path == last.directory;
        let question = last.question.clone();
        chat.attachment = last.context.clone();
        chat.draft(&question, w, cx);
        if same_place {
            self.submit_chat(true, w, cx);
        } else {
            self.chat.notice = Some("所在目录已变化，请核对草稿后重新发送。".into());
        }
    }

    fn send_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let retry = matches!(self.panel, Panel::ChatScope { retry: true });
        self.submit_chat(retry, w, cx);
    }

    fn submit_chat(&mut self, retry: bool, w: &mut Window, cx: &mut Context<Self>) {
        let reviewed = matches!(self.panel, Panel::ChatScope { .. });
        if reviewed {
            self.cancel_overlay(w, cx);
        }
        let chat = &mut self.chat;
        if chat.busy() {
            return;
        }
        let question = chat.input.read(cx).value().trim().to_string();
        if chat.mention.is_some() {
            chat.notice = Some("请先选取引用项目或关闭引用列表。".into());
            cx.notify();
            return;
        }
        if question.is_empty() {
            chat.focus(w, cx);
            return;
        }
        if question.chars().count() > 8000 {
            chat.notice = Some("请把问题缩短到 8,000 字以内".into());
            cx.notify();
            return;
        }
        if !reviewed
            && !retry
            && let Some(task) = chat.local_task(&question)
        {
            self.run_local(task, question, w, cx);
            return;
        }
        if self.detached()
            && self
                .chat
                .attachment
                .as_ref()
                .is_some_and(|a| a.directory.is_some())
        {
            self.chat.notice = Some("请先返回固定目录，或取消固定后更新附件。".into());
            cx.notify();
            return;
        }
        let chat = &mut self.chat;
        if chat.scanning || chat.prefs != self.shared.borrow().profile.preferences.assistants {
            chat.notice = Some("助手列表正在更新，请稍后发送。".into());
            cx.notify();
            return;
        }
        let Some(provider) = chat.providers.get(chat.active).cloned() else {
            chat.notice = Some("请先安装并登录一个支持的助手，然后重新检测。".into());
            cx.notify();
            return;
        };
        let side = self.browser.active_pane;
        let directory = self.browser.tab(side).path.clone();
        if let Some(a) = &chat.attachment
            && !a.matches(&self.browser)
        {
            let reading = a.side == side
                && a.directory.as_ref() == Some(&directory)
                && self.browser.tab(side).loading;
            chat.notice = Some(if reading {
                "正在读取目录，请等列表载入完成后再发送。".into()
            } else {
                "位置、选区或清单内容已变化，请更新或移除附件。".into()
            });
            cx.notify();
            return;
        }
        if !reviewed && chat.suggest_space(&question) {
            self.review_space(retry, w, cx);
            return;
        }
        let prior = self.prior_turns(retry);
        if !reviewed
            && !retry
            && let Some(scope) = self.suggest_overview(&question, &prior)
        {
            self.attach_overview(scope);
            self.show_scope(false, w, cx);
            return;
        }
        if !reviewed
            && (self
                .chat
                .attachment
                .as_ref()
                .is_some_and(Attachment::needs_review)
                || prior.iter().any(Prior::elsewhere))
        {
            self.chat.notice = None;
            self.show_scope(retry, w, cx);
            return;
        }
        let history = prior.iter().map(Prior::request).collect();
        let chat = &mut self.chat;
        chat.notice = None;
        chat.choosing = false;
        chat.show_tools = false;
        chat.show_history = false;
        let turn = Turn {
            asked_on: chrono::Local::now().date_naive(),
            side,
            directory: chat.pinned.clone().unwrap_or(directory),
            local: None,
            active_group: None,
            question,
            context: chat.attachment.take(),
            answer: String::new(),
            error: None,
        };
        // Keep the previous answer while reviewing or editing a retry.
        // It is neither lost on cancellation nor included in its own prompt.
        if retry {
            chat.turns.pop();
        }
        chat.respondent = Some(provider.clone());
        chat.running = Some(turn.send(provider, history));
        if chat.turns.len() >= 30 {
            chat.turns.remove(0);
        }
        chat.turns.push(turn);
        chat.draft("", w, cx);
        chat.scroll.scroll_to_bottom();
    }

    fn can_refresh_attachment(&self, a: &Attachment) -> bool {
        let tab = self.browser.tab(self.browser.active_pane);
        (a.overview.is_some() || !a.items.is_empty())
            && !self.detached()
            && (!a.selected || !tab.selected.is_empty())
    }

    fn refresh_attachment(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.chat.attachment else {
            return;
        };
        if a.overview.is_some() {
            self.attach_overview(if a.selected {
                overview::Scope::Selection
            } else {
                overview::Scope::List
            });
            self.chat.focus(w, cx);
        } else {
            self.attach_chat(a.selected, w, cx);
        }
    }

    fn attach_chat(&mut self, selected: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.detached() {
            self.chat.notice = Some("请先返回固定目录，或取消固定。".into());
            cx.notify();
            return;
        }
        self.chat.show_tools = false;
        let dated = self
            .chat
            .attachment
            .as_ref()
            .is_some_and(|a| a.include_date);
        if let Some(data) = Attachment::snapshot(&self.browser, selected, dated) {
            self.chat.attachment = Some(data);
            self.chat.notice = None;
        } else {
            self.chat.notice = Some(
                if selected {
                    "请先在文件区选择项目"
                } else {
                    "列表中没有项目"
                }
                .into(),
            );
        }
        self.chat.focus(w, cx);
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn demo_local_reset(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        assert!(!self.chat.busy());
        if self
            .chat
            .turns
            .iter()
            .any(|t| matches!(t.local, Some(local::ResultCard::Zip(..))))
        {
            assert!(
                self.chat
                    .notice
                    .as_deref()
                    .is_some_and(|s| s.contains("选区已变化"))
            );
        }
        assert!(self.prior_turns(false).is_empty());
        assert!(
            self.chat
                .turns
                .iter()
                .any(|t| matches!(t.local, Some(local::ResultCard::Folder(..))))
        );
        self.chat.reset(w, cx);
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn demo_space_question(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        assert!(self.chat.attachment.is_none());
        self.chat.draft("磁盘还剩多少空间？", w, cx);
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn demo_space_sent(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.chat.poll();
        assert_eq!(self.chat.turns.len(), 2);
        assert!(matches!(
            self.chat.turns[0].local,
            Some(local::ResultCard::Capacity(..))
        ));
        assert!(self.prior_turns(true).is_empty());
        let request = self.chat.turns[1].request();
        assert_eq!(request["attachment"], json!([]));
        let summary = request["summary"].as_array().unwrap();
        assert_eq!(summary.len(), 1);
        assert!(summary[0].as_str().unwrap().contains("所在卷总容量"));
        self.chat.reset(w, cx);
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn demo_question(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.attach_chat(false, w, cx);
        let a = self.chat.attachment.as_ref().unwrap();
        assert_eq!(a.lines.len(), 13);
        assert!(!a.lines.join("").contains('/'));
        assert!(
            a.matches(&self.browser),
            "fixture list still loading: {}",
            self.browser.tab(a.side).loading
        );
        self.chat.draft("请根据清单建议文件分组。", w, cx);
    }
    #[cfg(feature = "ui-smoke")]
    pub(super) fn demo_enriched_sent(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.chat.poll();
        assert_eq!(self.chat.turns.len(), 1);
        let request = self.chat.turns[0].request();
        assert_eq!(request["attachment"].as_array().unwrap().len(), 13);
        let sent = request.to_string();
        for phrase in [
            "修改时间",
            "递归共 3 项",
            "所在卷总容量",
            "子文件夹",
            "智能诊断",
        ] {
            assert!(sent.contains(phrase), "{phrase}");
        }
        assert!(!sent.contains("草稿.psd") && !sent.contains("工作资料"));
        let answer = self.chat.turns[0].answer.clone();
        assert!(!answer.is_empty());
        self.retry_chat(w, cx);
        assert!(matches!(self.panel, Panel::ChatScope { retry: true }));
        assert!(self.prior_turns(true).is_empty());
        self.cancel_overlay(w, cx);
        assert_eq!(self.chat.turns[0].answer, answer);
        assert!(!self.chat.busy());
        self.chat.attachment = None;
        self.chat.draft("", w, cx);
        self.retry_chat(w, cx);
        assert!(matches!(self.panel, Panel::ChatScope { retry: true }));
        self.send_chat(w, cx);
        assert!(self.chat.busy());
        self.chat.poll();
        assert_eq!(self.chat.turns.len(), 1);
        assert_eq!(self.chat.turns[0].request(), request);
        self.chat.reset(w, cx);
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn demo_answer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.chat.poll();
        assert_eq!(
            self.chat.turns.len(),
            1,
            "send status {:?}",
            self.chat.notice
        );
        assert!(self.chat.turns[0].answer.ends_with("加上日期。"));
        assert!(self.chat.attachment.is_none());
        assert!(self.chat.input.read(cx).value().is_empty());
        assert!(!self.chat.busy());
        self.chat.focus(w, cx);
    }
    #[cfg(feature = "ui-smoke")]
    pub(super) fn demo_reset(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.chat.reset(w, cx);
        self.chat.providers.clear();
        self.chat.sessions = Default::default();
        assert!(self.chat.turns.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_shares_aggregates_only() {
        let report = crate::usage::Report {
            root: "/private/never-send".into(),
            bytes: 47,
            files: 2,
            categories: vec![("视频".to_string(), 47)],
            ..Default::default()
        };
        let attachment = Attachment::report(&report);
        assert!(attachment.lines[1].contains("视频"));
        assert!(!attachment.lines.join("").contains("never-send"));
    }
}
