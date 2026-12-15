use super::*;
use crate::ui::panels::button;
use crate::updates;
use gpui::TestSupportExt;

impl Files {
    pub(super) fn update_settings(&self, cx: &Context<Self>) -> gpui::Div {
        let p = colors(cx);
        let automatic = self.shared.borrow().profile.preferences.auto_update;
        row()
            .justify_between()
            .child(
                button(
                    "toggle-auto-update",
                    if automatic {
                        "square-check-big"
                    } else {
                        "square"
                    },
                    "启动时自动检查更新",
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let mut desktop = this.shared.borrow_mut();
                    let current = desktop.profile.preferences.auto_update;
                    desktop.profile.preferences.auto_update = !current;
                    desktop.save();
                    if let Some(error) = desktop.flush_error.clone() {
                        desktop.profile.preferences.auto_update = current;
                        this.panel = update_error(error);
                    }
                    drop(desktop);
                    cx.refresh_windows();
                })),
            )
            .child(
                button("check-updates", "refresh-cw", "检查更新", p).on_click(cx.listener(
                    |this, _, _, cx| {
                        let shared = this.shared.clone();
                        this.prepare_cancellable(
                            "正在检查更新…",
                            cx,
                            |cancel| Ok(updates::check_cancellable(cancel)),
                            move |result| {
                                if let Ok(release) = &result {
                                    shared.borrow_mut().update = release.clone();
                                }
                                Panel::Updates(result)
                            },
                        );
                    },
                )),
            )
    }

    pub(super) fn update_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let p = colors(cx);
        let mut body = col()
            .gap_3()
            .p_4()
            .child(div().text_sm().text_color(p.muted).child(format!(
                "当前版本  ·  Filepace {}",
                env!("CARGO_PKG_VERSION")
            )));
        match &self.panel {
            Panel::Updates(Err(reason)) => {
                body = body.child(div().text_sm().child(reason.clone())).child(
                    row().justify_end().child(
                        button("manual-update", "external-link", "手动下载正式版", p)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Err(error) = updates::open_latest() {
                                    this.panel = update_error(error);
                                    cx.notify();
                                }
                            }))
                            .test_support(),
                    ),
                );
            }
            Panel::Updates(Ok(None)) => {
                body = body.child("此设备暂无可用的新版正式安装包。");
            }
            Panel::Updates(Ok(Some(release))) => {
                body = body.child(format!("Filepace {} 已发布", release.version));
                let page = release.clone();
                let mut buttons = row().justify_end().gap_2().child(
                    button("update-page", "external-link", "查看官方发布页", p).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Err(error) = page.open_page() {
                                this.panel = update_error(error);
                                cx.notify();
                            }
                        }),
                    ),
                );
                if release.can_install() {
                    let download = release.clone();
                    let label = format!("下载并验证签名 · {}", display_size(release.size()));
                    buttons = buttons.child(
                        button("download-update", "download", &label, p)
                            .bg(p.selected)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let download = download.clone();
                                this.prepare_cancellable(
                                    "正在下载并校验签名，关闭即可取消…",
                                    cx,
                                    move |cancel| Ok(download.download(cancel)),
                                    |result| match result {
                                        Err(error) => Panel::Updates(Err(error)),
                                        Ok(installer) => Panel::Installer {
                                            installer,
                                            confirm_terminals: false,
                                            error: None,
                                        },
                                    },
                                );
                            })),
                    );
                } else {
                    body = body.child("此版本未提供更新签名，请前往官方发布页查看手动安装说明。");
                }
                body = body.child(buttons);
            }
            Panel::Installer {
                installer,
                confirm_terminals,
                error,
            } => {
                body = body
                    .child(format!("Filepace {} 的安装包已通过签名校验。", installer.version()))
                    .child(if cfg!(windows) {
                        "Filepace 将保存工作区并退出。请在安装向导中完成更新。"
                    } else {
                        "Filepace 将保存工作区并退出。请在打开的磁盘映像中将 Filepace 拖到“应用程序”文件夹。"
                    });
                if let Some(error) = error {
                    body = body.child(div().text_color(p.danger).child(error.clone()));
                }
                if *confirm_terminals {
                    body = body.child(
                        div()
                            .text_color(p.danger)
                            .child("退出会结束所有窗口的内置终端，正在运行的命令可能中断。"),
                    );
                }
                if self.engine.has_active() {
                    body = body.child(
                        div()
                            .text_color(p.muted)
                            .child("请等待文件任务结束后再安装。"),
                    );
                } else {
                    body = body.child(
                        row()
                            .justify_end()
                            .gap_2()
                            .child(
                                button(
                                    "later-update",
                                    "",
                                    if *confirm_terminals {
                                        "取消"
                                    } else {
                                        "稍后"
                                    },
                                    p,
                                )
                                .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx))),
                            )
                            .child(
                                button(
                                    "install-update",
                                    "",
                                    if *confirm_terminals {
                                        "结束终端并安装"
                                    } else {
                                        "退出并打开安装包"
                                    },
                                    p,
                                )
                                .test_support()
                                .bg(p.selected)
                                .on_click(cx.listener(|this, _, _, cx| this.launch_update(cx))),
                            ),
                    );
                }
            }
            _ => unreachable!(),
        }
        body
    }

    fn launch_update(&mut self, cx: &mut Context<Self>) {
        self.save();
        // During dispatch the originating window is borrowed by GPUI. Defer
        // to include its hidden terminals as well as those in other windows.
        let view = cx.weak_entity();
        let app: &mut App = cx;
        app.defer(move |cx| {
            let running = terminals::running_owner(cx).is_some();
            let _ = view.update(cx, |this, cx| this.finish_update(running, cx));
        });
    }

    fn finish_update(&mut self, running: bool, cx: &mut Context<Self>) {
        let Panel::Installer {
            confirm_terminals,
            error,
            ..
        } = &mut self.panel
        else {
            return;
        };
        if running && !*confirm_terminals {
            *confirm_terminals = true;
            cx.notify();
            return;
        }
        *confirm_terminals = false;
        if let Err(reason) = self.shared.borrow_mut().prepare_exit() {
            *error = Some(reason);
            cx.notify();
            return;
        }
        let engine = self.engine.clone();
        match engine.close_with(|| {
            let Panel::Installer { installer, .. } = std::mem::take(&mut self.panel) else {
                unreachable!()
            };
            installer.launch()
        }) {
            Err(reason) => {
                if let Panel::Installer { error, .. } = &mut self.panel {
                    *error = Some(reason);
                } else {
                    self.panel = update_error(reason);
                }
                cx.notify();
            }
            Ok(()) => cx.quit(),
        }
    }
}

fn update_error(message: String) -> Panel {
    Panel::Report {
        title: "软件更新",
        report: message,
    }
}
