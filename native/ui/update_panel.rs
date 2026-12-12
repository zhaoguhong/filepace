use super::*;
use crate::ui::panels::button;
use crate::updates;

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
                            |cancel| updates::check_cancellable(cancel),
                            move |release| {
                                shared.borrow_mut().update = release.clone();
                                Panel::Updates(release)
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
            Panel::Updates(None) => {
                body = body.child("此设备暂无可用的新版正式安装包。");
            }
            Panel::Updates(Some(release)) => {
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
                                    move |cancel| download.download(cancel),
                                    Panel::Installer,
                                );
                            })),
                    );
                } else {
                    body = body.child("此版本未提供更新签名，请前往官方发布页查看手动安装说明。");
                }
                body = body.child(buttons);
            }
            Panel::Installer(installer) => {
                body = body
                    .child(format!("Filepace {} 的安装包已通过签名校验。", installer.version()))
                    .child(if cfg!(windows) {
                        "Filepace 将保存工作区并退出。请在安装向导中完成更新。"
                    } else {
                        "Filepace 将保存工作区并退出。请在打开的磁盘映像中将 Filepace 拖到“应用程序”文件夹。"
                    });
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
                                button("later-update", "", "稍后", p)
                                    .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                            )
                            .child(
                                button("install-update", "", "退出并打开安装包", p)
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
        if !matches!(self.panel, Panel::Installer(_)) || self.engine.has_active() {
            cx.notify();
            return;
        }
        self.save();
        self.shared.borrow_mut().save();
        if let Some(error) = self.shared.borrow().flush_error.clone() {
            self.panel = update_error(error);
            cx.notify();
            return;
        }
        let Panel::Installer(installer) = std::mem::take(&mut self.panel) else {
            return;
        };
        match installer.launch() {
            Err(error) => self.panel = update_error(error),
            Ok(()) if self.engine.try_close() => cx.quit(),
            Ok(()) => self.panel = update_error("文件任务尚未完成，请先关闭安装程序。".into()),
        }
        cx.notify();
    }
}

fn update_error(message: String) -> Panel {
    Panel::Report {
        title: "软件更新",
        report: message,
    }
}
