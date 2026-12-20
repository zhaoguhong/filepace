//! A connection owns its own composer (including native undo state), context
//! and history. No text is carried to another executable by a rescan.
use super::*;
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Connection(&'static str, PathBuf, Vec<String>);

impl From<&Provider> for Connection {
    fn from(p: &Provider) -> Self {
        Self(p.method, p.executable.clone(), p.args.clone())
    }
}

struct Conversation {
    pinned: Option<PathBuf>,
    input: Entity<TextareaState>,
    mention: Option<Mention>,
    turns: Vec<Turn>,
    attachment: Option<Attachment>,
    history: HistoryScope,
    scroll: ScrollHandle,
}

#[derive(Default)]
pub(super) struct Sessions {
    current: Option<Connection>,
    parked: HashMap<Connection, Conversation>,
    recent: VecDeque<(Option<Connection>, Conversation)>,
}

impl Sessions {
    // Drafts can exist before any CLI is installed. Bind them exactly once,
    // when the user first gets a connection in the chat panel.
    fn bind_first(&mut self, key: Connection) {
        debug_assert!(self.current.is_none());
        for (owner, _) in &mut self.recent {
            owner.get_or_insert_with(|| key.clone());
        }
        self.current = Some(key);
    }
}

impl Chat {
    fn park(
        &mut self,
        next: Option<Conversation>,
        w: &mut Window,
        cx: &mut Context<Files>,
    ) -> Conversation {
        let next = next.unwrap_or_else(|| Conversation {
            pinned: None,
            input: Self::composer(w, cx),
            mention: None,
            turns: vec![],
            attachment: None,
            history: HistoryScope::default(),
            scroll: ScrollHandle::new(),
        });
        self.choosing = false;
        self.show_tools = false;
        self.show_history = false;
        self.notice = None;
        self.report = None;
        let prior = Conversation {
            pinned: std::mem::replace(&mut self.pinned, next.pinned),
            input: std::mem::replace(&mut self.input, next.input),
            mention: std::mem::replace(&mut self.mention, next.mention),
            turns: std::mem::replace(&mut self.turns, next.turns),
            attachment: std::mem::replace(&mut self.attachment, next.attachment),
            history: std::mem::replace(&mut self.history, next.history),
            scroll: std::mem::replace(&mut self.scroll, next.scroll),
        };
        self.focus(w, cx);
        prior
    }

    pub(super) fn select_provider(&mut self, i: usize, w: &mut Window, cx: &mut Context<Files>) {
        if self.busy() {
            return;
        }
        let Some(key) = self.providers.get(i).map(Connection::from) else {
            return;
        };
        if self.sessions.current.is_none() {
            self.sessions.bind_first(key);
        } else if self.sessions.current.as_ref() != Some(&key) {
            let next = self.sessions.parked.remove(&key);
            let old = self.park(next, w, cx);
            if let Some(other) = self.sessions.current.replace(key) {
                self.sessions.parked.insert(other, old);
            }
        }
        self.active = i;
        self.disconnected = false;
        self.choosing = false;
        self.show_tools = false;
        self.show_history = false;
        self.focus(w, cx);
    }

    pub(super) fn conversation(
        &mut self,
        which: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Files>,
    ) {
        if self.busy() {
            self.notice = Some("请先停止生成，再切换对话。".into());
            cx.notify();
            return;
        }
        let next = match which {
            Some(i)
                if self
                    .sessions
                    .recent
                    .get(i)
                    .is_some_and(|(owner, _)| owner == &self.sessions.current) =>
            {
                self.sessions.recent.remove(i).map(|(_, c)| c)
            }
            Some(_) => return,
            None => None,
        };
        let prev = self.park(next, w, cx);
        if !prev.turns.is_empty()
            || prev.attachment.is_some()
            || !prev.input.read(cx).value().trim().is_empty()
        {
            self.sessions
                .recent
                .push_front((self.sessions.current.clone(), prev));
            self.sessions.recent.truncate(8);
        }
    }

    pub(super) fn recent_menu(&self, cx: &Context<Files>) -> Div {
        let p = colors(cx);
        let mut menu = col().p_2().gap_1().bg(p.sidebar);
        let mut empty = true;
        for (i, (_, thread)) in self
            .sessions
            .recent
            .iter()
            .enumerate()
            .filter(|(_, (key, _))| key == &self.sessions.current)
        {
            empty = false;
            let text = thread
                .turns
                .first()
                .map(|t| t.question.clone())
                .unwrap_or_else(|| thread.input.read(cx).value().to_string());
            let title = if text.trim().is_empty() {
                "未发送的附件"
            } else {
                text.trim()
            };
            menu = menu.child(
                button(("thread", i), "message-square", "", p)
                    .justify_start()
                    .child(div().flex_1().truncate().child(title.to_owned()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("{} 轮", thread.turns.len())),
                    )
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.chat.conversation(Some(i), w, cx)),
                    ),
            );
        }
        if empty {
            menu = menu.child(
                div()
                    .p_2()
                    .text_color(p.muted)
                    .child("这个助手还没有其他对话"),
            );
        }
        menu.child(
            row()
                .justify_between()
                .text_xs()
                .child(div().text_color(p.muted).child("仅保留在当前窗口"))
                .child(
                    button("erase-threads", "trash", "清空此助手对话", p).on_click(cx.listener(
                        |this, _, w, cx| {
                            let c = &mut this.chat;
                            if c.busy() {
                                return;
                            }
                            c.sessions
                                .recent
                                .retain(|(key, _)| key != &c.sessions.current);
                            c.park(None, w, cx);
                        },
                    )),
                ),
        )
    }

    fn finish_scan(&mut self, all: Vec<Provider>) {
        self.scanning = false;
        self.all_providers = all;
        self.providers = self.prefs.visible(&self.all_providers);
        let index = if let Some(key) = &self.sessions.current {
            self.providers
                .iter()
                .position(|p| key == &Connection::from(p))
        } else {
            self.providers.first().map(|p| {
                if self.visible {
                    self.sessions.bind_first(Connection::from(p));
                }
                0
            })
        };
        self.active = index.unwrap_or(usize::MAX);
        if self.sessions.current.is_some() && index.is_none() {
            self.choosing = true;
            self.notice = Some("原连接已不可用，对话已保留。请选择助手。".into());
        } else if index.is_some() && self.disconnected {
            self.notice = None;
            self.choosing = false;
            self.show_tools = false;
        }
        self.disconnected = index.is_none() && self.sessions.current.is_some();
    }
}

impl Files {
    pub(in crate::ui) fn refresh_assistants(&mut self, cx: &mut Context<Self>) {
        let prefs = self.shared.borrow().profile.preferences.assistants.clone();
        self.chat.prefs = prefs.clone();
        self.chat.scanning = true;
        self.chat.scan_id = self.chat.scan_id.wrapping_add(1);
        let id = self.chat.scan_id;
        let settings = matches!(self.panel, Panel::Settings(SettingsPage::Assistants));
        let managed = assistant::antigravity::managed(&self.shared.borrow().dir);
        let lookup = cx.background_executor().spawn(async move {
            let desktop = settings && assistant::antigravity::desktop_installed();
            let mut paths = prefs.paths.clone();
            if !paths.contains_key("antigravity")
                && managed.is_file()
                && let Some(path) = managed.to_str()
            {
                paths.insert("antigravity".into(), path.into());
            }
            let mut all = assistant::discover_with(&paths);
            if let Some(path) = prefs.paths.get("custom-acp")
                && let Ok(provider) = Provider::custom(&prefs.custom_name, path, &prefs.custom_args)
            {
                all.push(provider);
            }
            let cached = if settings && !all.iter().any(|p| p.id == "deepseek") {
                assistant::npx_deepseek()
            } else {
                None
            };
            (all, cached, desktop)
        });
        cx.spawn(async move |this, cx| {
            let (all, cached, desktop) = lookup.await;
            let _ = this.update(cx, |this, cx| {
                if this.chat.scan_id == id {
                    this.chat.management.cached_dsh = cached;
                    this.chat.management.agy_desktop = desktop;
                    this.chat.finish_scan(all);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ui) fn sync_assistants(&mut self, cx: &mut Context<Self>) {
        if (self.chat.visible || matches!(self.panel, Panel::Settings(SettingsPage::Assistants)))
            && self.shared.borrow().profile.preferences.assistants != self.chat.prefs
        {
            self.refresh_assistants(cx);
        }
    }
}

#[cfg(feature = "ui-smoke")]
impl Files {
    pub(in crate::ui) fn demo_connect_fixture(&mut self) {
        self.chat.scan_id += 1;
        self.chat.finish_scan(vec![assistant::fixture()]);
    }

    pub(in crate::ui) fn demo_connections(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let c = &mut self.chat;
        c.scan_id += 1;
        let first = assistant::fixture();
        let mut second = first.clone();
        second.id = "other";
        second.method = "other";
        second.label = "独立助手".into();
        // Invalidate a stale discovery result even if a Settings job finished first.
        c.sessions = Default::default();
        c.finish_scan(vec![]);
        c.draft("连接前的草稿", w, cx);
        c.conversation(None, w, cx);
        c.finish_scan(vec![first.clone(), second.clone()]);
        c.conversation(Some(0), w, cx);
        assert_eq!(c.input.read(cx).value().trim(), "连接前的草稿");
        c.draft("待发送 @会议纪要", w, cx);
        c.mention = Some("会议纪要".into());
        // Simulate Enter between a row reorder and the next candidate draw.
        let _ = self.references(self.chat.mention.as_ref().unwrap(), cx);
        let side = self.browser.active_pane;
        self.browser.sort_by(side, crate::browser::Sort::Name);
        self.accept_reference(0, w, cx);
        assert!(self.chat.attachment.is_none());
        assert_eq!(self.chat.input.read(cx).value().trim(), "待发送 @会议纪要");
        self.browser.sort_by(side, crate::browser::Sort::Name);
        let _ = self.references(self.chat.mention.as_ref().unwrap(), cx);
        self.accept_reference(0, w, cx);
        let c = &mut self.chat;
        assert!(c.attachment.as_ref().is_some_and(|a| a.lines.len() == 1
            && a.lines[0].contains("会议纪要")
            && !a.lines[0].contains('/')));
        assert_eq!(c.input.read(cx).value().trim(), "待发送");
        c.select_provider(1, w, cx);
        assert!(c.attachment.is_none() && c.input.read(cx).value().is_empty());
        c.draft("独立草稿 @文件", w, cx);
        c.mention = Some("文件".into());
        c.select_provider(0, w, cx);
        assert!(c.mention.is_none());
        assert_eq!(c.input.read(cx).value().trim(), "待发送");
        assert!(c.attachment.is_some());
        c.finish_scan(vec![second.clone()]);
        assert!(c.providers.get(c.active).is_none());
        assert!(c.disconnected);
        c.select_provider(0, w, cx);
        assert!(!c.disconnected);
        assert_eq!(c.mention.as_ref().map(Mention::query), Some("文件"));
        c.finish_scan(vec![second, first]);
        assert_eq!(c.active, 0);
        c.select_provider(1, w, cx);
        assert_eq!(c.active, 1);
        assert_eq!(c.input.read(cx).value().trim(), "待发送");
        c.conversation(None, w, cx);
        assert!(c.input.read(cx).value().is_empty() && c.attachment.is_none());
        c.conversation(Some(0), w, cx);
        assert!(c.attachment.is_some());
        c.reset(w, cx);
    }
    pub(in crate::ui) fn demo_action_card(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // A stale selection gets a draft, never a repeated request.
        self.retry_chat(w, cx);
        assert!(!self.chat.busy());
        assert!(self.chat.notice.is_some());
        self.chat.attachment = None;
        self.chat.draft("", w, cx);
        self.chat.turns[0].context = Attachment::entries(&self.browser, false);
        self.retry_chat(w, cx);
        assert!(self.chat.busy());
        self.chat.poll();
        assert!(self.chat.notice.is_none());
        assert_eq!(self.chat.turns.len(), 1);
        assert!(self.chat.turns[0].error.is_none());
        let side = self.browser.active_pane;
        self.browser.select(side, 4, false, false);
        self.browser.select(side, 5, false, true);
        self.browser.select(side, 6, false, true);
        let turn = &mut self.chat.turns[0];
        turn.context = Attachment::entries(&self.browser, true);
        turn.question = "把选中的文档按顺序编号，保留原名。".into();
        turn.answer="给原名加上三位序号，保留每份文档的扩展名。\nFILEPACE {\"action\":\"number\",\"template\":\"{n}-{name}\"}".into();
        self.message.clear();
        self.chat.scroll.scroll_to_bottom();
        cx.notify();
    }
}
