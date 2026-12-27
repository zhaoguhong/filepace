//! A dock belongs to one window. Only shell and application preferences
//! are durable. Terminal input, screen contents and sessions never enter the
//! browser history, saved layouts, file task engine or assistant protocols.
pub(super) mod appearance;
mod input;
mod surface;
mod view;

use super::*;
use crate::terminal::session;
use gpui::{Div, Focusable, Stateful, TestSupportExt};
use gpui_terminal::TerminalEvent;
use std::sync::Arc;
use surface::View;

#[derive(Default)]
pub(super) struct Dock {
    tabs: Vec<Tab>,
    active: usize,
    serial: usize,
    pub(super) visible: bool,
    pub(super) expanded: bool,
    height: Option<f32>,
}

struct Tab {
    id: usize,
    directory: PathBuf,
    focus: FocusHandle,
    state: State,
}

enum State {
    Starting(Arc<()>),
    Ready { shell: String, view: Entity<View> },
    Failed(String),
}

impl Tab {
    fn running(&self, cx: &App) -> bool {
        match &self.state {
            State::Starting(_) => true,
            State::Ready { view, .. } => view.read(cx).session.exit_report().is_none(),
            State::Failed(_) => false,
        }
    }
}

impl Dock {
    #[cfg(feature = "ui-smoke")]
    pub(super) fn probe(&self, cx: &App) -> Option<session::Session> {
        match &self.tabs.get(self.active)?.state {
            State::Ready { view, .. } => Some(view.read(cx).session.clone()),
            State::Failed(error) => panic!("{error}"),
            State::Starting(_) => None,
        }
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn active_style(&self, cx: &App) -> gpui_terminal::TerminalStyle {
        let State::Ready { view, .. } = &self.tabs[self.active].state else {
            panic!("no live view")
        };
        view.read(cx).style.clone()
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn failed(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|t| matches!(t.state, State::Failed(_)))
    }

    fn running(&self, cx: &App) -> bool {
        self.tabs.iter().any(|tab| tab.running(cx))
    }

    pub(super) fn has_focus(&self, w: &Window) -> bool {
        self.visible
            && self
                .tabs
                .get(self.active)
                .is_some_and(|tab| tab.focus.is_focused(w))
    }

    pub(super) fn maximized(&self) -> bool {
        self.visible && self.expanded
    }

    pub(super) fn has_tabs(&self) -> bool {
        !self.tabs.is_empty()
    }

    pub(super) fn focus(&self, w: &mut Window, cx: &mut App) {
        if self.visible
            && let Some(tab) = self.tabs.get(self.active)
        {
            tab.focus.focus(w, cx);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum End {
    Tab(usize),
    Window,
    Quit,
}

// Identify sessions across windows so a terminal opened while the installer
// is staging cannot inherit consent given for another one.
pub(super) fn running_sessions(cx: &App) -> Vec<(usize, usize)> {
    let mut sessions = Vec::new();
    for handle in cx.windows() {
        if let Some(files) = handle
            .downcast::<gpui::base::Root>()
            .and_then(|w| w.read(cx).ok())
            .and_then(|root| root.view().clone().downcast::<Files>().ok())
        {
            let files = files.read(cx);
            sessions.extend(
                files
                    .terminals
                    .tabs
                    .iter()
                    .filter(|t| t.running(cx))
                    .map(|t| (files.id, t.id)),
            );
        }
    }
    sessions
}

// Called after key dispatch, once even the originating window can be read.
// A hidden dock or a session in a second window also needs protection.
pub(super) fn running_owner(cx: &App) -> Option<(gpui::AnyWindowHandle, Entity<Files>)> {
    cx.windows().into_iter().find_map(|handle| {
        let window = handle.downcast::<gpui::base::Root>()?;
        let files = window
            .read(cx)
            .ok()?
            .view()
            .clone()
            .downcast::<Files>()
            .ok()?;
        files
            .read(cx)
            .terminals
            .running(cx)
            .then_some((handle, files))
    })
}

pub(crate) fn confirm_quit(cx: &mut App) -> bool {
    let Some((owner, files)) = running_owner(cx) else {
        return false;
    };
    owner
        .update(cx, |_, w, cx| {
            w.activate_window();
            files.update(cx, |this, cx| this.ask_end(End::Quit, w, cx));
        })
        .is_ok()
}

impl Files {
    pub(super) fn new_terminal(
        &mut self,
        directory: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_overlapping_chat(w);
        let dock = &mut self.terminals;
        dock.serial += 1;
        let id = dock.serial;
        dock.visible = true;
        dock.active = dock.tabs.len();
        dock.tabs.push(Tab {
            id,
            directory,
            focus: cx.focus_handle(),
            state: State::Starting(Arc::new(())),
        });
        self.start_terminal(w, cx);
    }

    fn start_terminal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let dock = &mut self.terminals;
        let Some(tab) = dock.tabs.get_mut(dock.active) else {
            return;
        };
        if matches!(tab.state, State::Failed(_)) {
            tab.state = State::Starting(Arc::new(()));
        }
        let State::Starting(ticket) = &tab.state else {
            return;
        };
        let pending = Arc::downgrade(ticket);
        let id = tab.id;
        let directory = tab.directory.clone();
        tab.focus.focus(w, cx);
        cx.notify();

        // Shell startup can involve a network filesystem or a Windows console
        // allocation. A later switch, close or collapse must win that race.
        let shell = self.shared.borrow().profile.preferences.terminal_shell;
        let job = cx.background_executor().spawn(async move {
            session::start(&directory, shell, || pending.upgrade().is_some())
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(tab) = this.terminals.tabs.iter_mut().find(|tab| tab.id == id) else {
                    return;
                };
                let focus = tab.focus.is_focused(w)
                    && this.terminals.visible
                    && matches!(this.panel, Panel::None);
                tab.state = match result {
                    Ok((shell, terminal)) => {
                        let style =
                            appearance::style(&this.shared.borrow().profile.preferences, cx);
                        let view = cx.new(|cx| View::new(terminal, style, w, cx));
                        cx.subscribe(&view, |this, _, event: &TerminalEvent, cx| {
                            match event {
                                TerminalEvent::TransportFailed(error) => {
                                    this.message = format!("终端连接异常。{error}");
                                }
                                TerminalEvent::Exited(_) => {}
                                // No automatic clipboard writes or untrusted titles.
                                _ => return,
                            }
                            cx.notify();
                        })
                        .detach();
                        tab.focus = view.read(cx).focus_handle(cx);
                        if focus {
                            tab.focus.focus(w, cx);
                        }
                        State::Ready { shell, view }
                    }
                    Err(error) => State::Failed(error),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_terminal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.terminals.tabs.is_empty() {
            self.new_terminal(
                self.browser.tab(self.browser.active_pane).path.clone(),
                w,
                cx,
            );
            return;
        }
        self.terminals.visible = !self.terminals.visible;
        if self.terminals.visible {
            self.hide_overlapping_chat(w);
            self.terminals.focus(w, cx);
        } else {
            self.terminals.expanded = false;
            self.focus.focus(w, cx);
        }
        cx.notify();
    }

    fn hide_overlapping_chat(&mut self, w: &Window) {
        if self.chat.visible && self.dock_width(w) == 0. {
            self.chat.visible = false;
        }
    }

    fn switch_terminal(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if index < self.terminals.tabs.len() {
            self.terminals.active = index;
            self.terminals.focus(w, cx);
            cx.notify();
        }
    }

    pub(super) fn close_active_terminal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.terminals.tabs.get(self.terminals.active) {
            self.request_end(tab.id, w, cx);
        }
    }

    fn request_end(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .terminals
            .tabs
            .iter()
            .any(|tab| tab.id == id && tab.running(cx))
        {
            self.ask_end(End::Tab(id), w, cx);
        } else {
            self.remove_terminal(id, w, cx);
        }
    }

    fn remove_terminal(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        let dock = &mut self.terminals;
        let Some(index) = dock.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        dock.tabs.remove(index);
        if dock.tabs.is_empty() {
            dock.active = 0;
            dock.visible = false;
            dock.expanded = false;
            self.focus.focus(w, cx);
        } else {
            if index < dock.active || dock.active == dock.tabs.len() {
                dock.active -= 1;
            }
            dock.focus(w, cx);
        }
        cx.notify();
    }

    pub(super) fn request_close(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.terminals.running(cx) {
            self.ask_end(End::Window, w, cx);
            return false;
        }
        self.allow_close(cx)
    }

    fn ask_end(&mut self, end: End, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(w, cx);
        self.panel = Panel::EndTerminals(end);
        self.dialog_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn confirm_end(&self, end: End, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let (detail, action) = match end {
            End::Tab(id) => {
                let path = self
                    .terminals
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| tab.directory.display().to_string())
                    .unwrap_or_default();
                (format!("关闭从「{path}」启动的终端？"), "结束会话")
            }
            End::Window => (
                "关闭窗口会结束此窗口中的所有内置终端会话。".into(),
                "关闭窗口",
            ),
            End::Quit => (
                "退出 Filepace 会结束所有窗口中的内置终端会话。".into(),
                "退出 Filepace",
            ),
        };
        col()
            .gap_3()
            .p_4()
            .child(detail)
            .child(
                div()
                    .text_color(p.muted)
                    .child("正在运行的命令可能会中断。收起面板可以保留会话。"),
            )
            .child(
                row()
                    .justify_end()
                    .gap_2()
                    .child(
                        panels::button("cancel-terminal-end", "", "取消", p)
                            .test_support()
                            .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx))),
                    )
                    .child(
                        panels::button("confirm-terminal-end", "", action, p)
                            .test_support()
                            .text_color(p.danger)
                            .on_click(cx.listener(|this, _, w, cx| {
                                let Panel::EndTerminals(end) = this.panel else {
                                    return;
                                };
                                this.dismiss(w, cx);
                                match end {
                                    End::Tab(id) => this.remove_terminal(id, w, cx),
                                    End::Window => {
                                        if this.allow_close(cx) {
                                            w.remove_window();
                                        }
                                    }
                                    End::Quit => crate::quit_now(&this.shared, cx),
                                }
                            })),
                    ),
            )
    }

    pub(super) fn terminal_menu_actions(
        &self,
        root: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        use gpui::component::input;
        root.on_action(
            cx.listener(|this, _: &input::Copy, w, cx| this.terminal_clipboard(false, w, cx)),
        )
        .on_action(
            cx.listener(|this, _: &input::Paste, w, cx| this.terminal_clipboard(true, w, cx)),
        )
    }

    fn terminal_clipboard(&self, paste: bool, w: &Window, cx: &mut Context<Self>) {
        if self.terminals.has_focus(w)
            && let State::Ready { view, .. } = &self.terminals.tabs[self.terminals.active].state
        {
            view.update(cx, |view, cx| {
                if paste {
                    view.paste_clipboard(cx)
                } else {
                    view.copy_selection(cx);
                }
            });
        }
    }
}
