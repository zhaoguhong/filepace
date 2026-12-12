use super::*;
mod disclosure;
mod manage;
mod plans;
mod reports;
mod sessions;
mod sources;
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
    include_date: bool,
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
    fn entry_line(&self, e: &crate::browser::Entry) -> String {
        let mut line = sources::entry_line(e);
        if self.include_date
            && e.modified > 0
            && let Some(stamp) = chrono::DateTime::from_timestamp(e.modified as i64, 0)
        {
            line.push_str(&format!(
                " · 修改于 {}",
                stamp.with_timezone(&chrono::Local).format("%Y-%m-%d")
            ));
        }
        line
    }
    fn snapshot(browser: &Browser, selected: bool, include_date: bool) -> Option<Self> {
        let side = browser.active_pane;
        let tab = browser.tab(side);
        let snapshot = Self {
            include_date,
            selected,
            side,
            directory: Some(tab.path.clone()),
            ..Default::default()
        };
        let lines = browser
            .entries(side)
            .iter()
            .filter(|e| !selected || tab.selected.contains(&e.path))
            .take(20)
            .map(|e| snapshot.entry_line(e))
            .collect::<Vec<_>>();
        let source = if selected {
            "已选项目"
        } else {
            "当前列表"
        };
        let total = if selected {
            tab.selected.len()
        } else {
            browser.entries(side).len()
        };
        let selection = (selected && (2..=10_000).contains(&total) && !tab.select_after_load)
            .then(|| browser.selected_items(side))
            .filter(|paths| paths.len() == total);
        let pane = if browser.split {
            if side == 0 {
                "左栏 · "
            } else {
                "右栏 · "
            }
        } else {
            ""
        };
        let count = if total > lines.len() {
            format!("{total} 项 · 发前 {} 项", lines.len())
        } else {
            format!("{total} 项")
        };
        (!lines.is_empty()).then(|| Self {
            label: format!("{pane}{source} · {count}"),
            selection,
            lines,
            ..snapshot
        })
    }

    fn report(report: &crate::usage::Report) -> Self {
        let mut lines = vec![format!(
            "{} 个文件，共 {}，跳过 {} 项",
            report.files,
            display_size(report.bytes),
            report.skipped
        )];
        lines.extend(
            report
                .categories
                .iter()
                .map(|(k, n)| format!("{k}  ·  {}", display_size(*n))),
        );
        Self {
            label: "目录统计".into(),
            lines,
            ..Default::default()
        }
    }
}

#[derive(Default)]
struct Turn {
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
    fn history_excerpt(&self) -> String {
        self.answer.chars().take(3000).collect()
    }

    fn request(&self) -> Value {
        json!({"question":self.question,"attachment":self.context.as_ref().map(|a|&a.lines)})
    }
}

fn recent(turns: &[Turn], enabled: bool) -> impl Iterator<Item = &Turn> {
    turns[turns.len().saturating_sub(3)..]
        .iter()
        .filter(move |t| enabled && t.error.is_none() && !t.answer.is_empty())
}

fn history(turns: &[Turn], enabled: bool) -> Vec<Value> {
    recent(turns, enabled)
        .map(|turn| json!({"user":turn.request(),"answer":turn.history_excerpt()}))
        .collect()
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
    show_history: bool,
    mention: Option<String>,
    report: Option<(Box<Panel>, String)>,
    respondent: Option<Provider>,
    active: usize,
    choosing: bool,
    include_history: bool,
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
                this.chat.mention =
                    sources::mention_query(&input.read(cx).value()).map(str::to_owned);
                cx.notify();
            } else if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                if this.chat.mention.is_some() {
                    this.accept_reference(0, w, cx);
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
            show_history: false,
            mention: None,
            report: None,
            respondent: None,
            providers: Vec::new(),
            active: 0,
            choosing: false,
            include_history: true,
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
        let last = chat.turns.pop().unwrap();
        chat.attachment = last.context.clone();
        chat.draft(&last.question, w, cx);
        if self.browser.active_pane == last.side
            && self.browser.tab(last.side).path == last.directory
        {
            self.send_chat(w, cx);
        } else {
            self.chat.notice = Some("所在目录已变化，请核对草稿后重新发送。".into());
        }
        if !self.chat.busy() {
            self.chat.turns.push(last);
        }
    }

    fn send_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let chat = &mut self.chat;
        if chat.busy() {
            return;
        }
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
        chat.notice = None;
        chat.choosing = false;
        chat.show_history = false;
        let turn = Turn {
            asked_on: chrono::Local::now().date_naive(),
            side,
            directory,
            active_group: None,
            question,
            context: chat.attachment.take(),
            answer: String::new(),
            error: None,
        };
        chat.respondent = Some(provider.clone());
        chat.running = Some(assistant::ask_with_instructions(
            provider,
            turn.request(),
            history(&chat.turns, chat.include_history),
            plans::INSTRUCTIONS,
        ));
        if chat.turns.len() >= 30 {
            chat.turns.remove(0);
        }
        chat.turns.push(turn);
        chat.draft("", w, cx);
        chat.scroll.scroll_to_bottom();
    }

    fn attach_chat(&mut self, selected: bool, w: &mut Window, cx: &mut Context<Self>) {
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

    #[test]
    fn prior_turns_are_bounded_and_failed_requests_do_not_leak() {
        let turns = (0..5)
            .map(|i| Turn {
                question: i.to_string(),
                context: None,
                answer: "字".repeat(4000),
                error: (i == 3).then(|| "已停止".into()),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        assert!(history(&turns, false).is_empty());
        let prior = history(&turns, true);
        assert_eq!(prior.len(), 2);
        assert_eq!(prior[0]["user"]["question"], "2");
        assert_eq!(prior[1]["answer"].as_str().unwrap().chars().count(), 3000);
    }
}
