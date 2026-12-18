use super::*;
use crate::ui::panels::button;
use crate::updates;
use gpui::TestSupportExt;

impl Files {
    pub(super) fn show_updates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(w, cx);
        self.panel = Panel::Updates {
            confirm_terminals: None,
            error: None,
        };
        self.dialog_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn update_settings(&self, cx: &Context<Self>) -> gpui::Div {
        let p = colors(cx);
        let desktop = self.shared.borrow();
        let prefs = &desktop.profile.preferences;
        let toggle = |download: bool, label: &str, on: bool| {
            let id = if download {
                "toggle-auto-download"
            } else {
                "toggle-auto-update"
            };
            let el = button(id, if on { "square-check-big" } else { "square" }, label, p);
            if download && !prefs.auto_update {
                return inactive(el).test_support();
            }
            el.test_support()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut desktop = this.shared.borrow_mut();
                    let prefs = &mut desktop.profile.preferences;
                    let before = (prefs.auto_update, prefs.auto_download);
                    if download {
                        prefs.auto_download = !prefs.auto_download;
                    } else {
                        prefs.auto_update = !prefs.auto_update;
                    }
                    let after = (prefs.auto_update, prefs.auto_download);
                    desktop.save();
                    if let Some(error) = desktop.flush_error.clone() {
                        let prefs = &mut desktop.profile.preferences;
                        (prefs.auto_update, prefs.auto_download) = before;
                        this.panel = update_error(error);
                    } else {
                        desktop.update.configure(after.0, after.1);
                    }
                    drop(desktop);
                    cx.refresh_windows();
                }))
        };
        let label = if desktop.update.installing() {
            "查看安装进度"
        } else if desktop.update.ready.is_some() {
            "查看已下载版本"
        } else if desktop.update.busy() {
            "查看进度"
        } else {
            "检查更新"
        };
        col()
            .gap_1()
            .child(
                row()
                    .justify_between()
                    .child(toggle(
                        false,
                        "启动时及每 6 小时检查更新",
                        prefs.auto_update,
                    ))
                    .child(
                        button("check-updates", "refresh-cw", label, p).on_click(cx.listener(
                            |this, _, w, cx| {
                                let mut desktop = this.shared.borrow_mut();
                                if desktop.update.ready.is_none() {
                                    desktop.update.check(false, cx);
                                }
                                drop(desktop);
                                this.show_updates(w, cx);
                                cx.refresh_windows();
                            },
                        )),
                    ),
            )
            .child(row().child(toggle(
                true,
                "后台自动下载并验证签名",
                prefs.auto_update && prefs.auto_download,
            )))
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_sm()
                    .text_color(p.muted)
                    .child("安装前会先征得你的确认，并保存工作区。"),
            )
    }

    pub(super) fn update_banner(&self, version: String, cx: &Context<Self>) -> gpui::Div {
        let p = colors(cx);
        row()
            .h(px(38.))
            .flex_shrink_0()
            .px_3()
            .gap_2()
            .bg(p.selected)
            .child(icon("download", 16., p.accent))
            .child(div().flex_1().min_w_0().truncate().child(format!(
                "Filepace {version} 已就绪 · {}",
                platform_label("更新将保存工作区并退出", "在安装窗口确认后退出")
            )))
            .child(
                style::button("remind-later", "", "稍后提醒", p)
                    .test_support()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shared.borrow_mut().update.later();
                        cx.refresh_windows();
                    })),
            )
            .child(
                style::button("update-now", "", "立即更新", p)
                    .test_support()
                    .bg(p.surface)
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if matches!(this.panel, Panel::None) {
                            this.show_updates(w, cx);
                            this.launch_update(version.clone(), cx);
                        }
                    })),
            )
    }

    pub(super) fn update_panel(&self, cx: &Context<Self>) -> gpui::Div {
        let p = colors(cx);
        let desktop = self.shared.borrow();
        let state = &desktop.update;
        let Panel::Updates {
            confirm_terminals,
            error,
        } = &self.panel
        else {
            unreachable!()
        };
        let mut body = col()
            .gap_3()
            .p_4()
            .child(div().text_sm().text_color(p.muted).child(format!(
                "当前版本  ·  Filepace {}",
                env!("CARGO_PKG_VERSION")
            )));
        if let Some(error) = error {
            body = body.child(div().text_color(p.danger).child(error.clone()));
        }
        if let Some(installer) = &state.ready {
            let version = installer.version().to_owned();
            if state.installing() {
                return body.child(format!("正在等待 Filepace {version} 安装程序。"))
                    .child("请在安装窗口中确认更新。若没有看到窗口，请按 Alt+Tab 切换，或检查任务栏中的 Windows 安全提示。")
                    .child(div().text_sm().text_color(p.muted).child("确认后将保存工作区并退出。取消安装可继续使用当前版本。"))
                    .child(row().justify_end().child(button("hide-setup", "", "返回文件列表", p)
                        .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx)))));
            }
            #[cfg(windows)]
            {
                if let Some(reason) = &state.error {
                    body = body.child(div().text_color(p.danger).child(reason.clone()));
                }
                body = body.child(
                    button(
                        "open-installer-folder",
                        "folder-open",
                        "打开安装包文件夹",
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let result = this
                            .shared
                            .borrow()
                            .update
                            .ready
                            .as_ref()
                            .map(updates::Installer::open_folder);
                        if let Some(Err(reason)) = result
                            && let Panel::Updates { error, .. } = &mut this.panel
                        {
                            *error = Some(reason);
                            cx.notify();
                        }
                    })),
                );
            }
            let confirm = confirm_terminals.as_ref() == Some(&version);
            body = body.child(format!("Filepace {version} 已就绪，安装包已通过签名校验。"))
                .child(if cfg!(windows) {
                    "请在安装窗口中确认更新。Filepace 会保存工作区并退出，安装完成后自动重启。"
                } else {
                    "Filepace 将保存工作区并退出。请在打开的磁盘映像中将 Filepace 拖到“应用程序”文件夹。"
                });
            if confirm {
                body = body.child(
                    div()
                        .text_color(p.danger)
                        .child("退出会结束所有窗口的内置终端，正在运行的命令可能中断。"),
                );
            }
            let busy = self.engine.has_active();
            if busy {
                body = body.child(
                    div()
                        .text_color(p.muted)
                        .child("请等待文件任务结束后再安装。"),
                );
            }
            return body.child(
                row()
                    .justify_end()
                    .gap_2()
                    .child(
                        button(
                            "later-update",
                            "",
                            if confirm { "取消" } else { "稍后提醒" },
                            p,
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if !confirm {
                                this.shared.borrow_mut().update.later();
                                cx.refresh_windows();
                            }
                            this.cancel_overlay(w, cx);
                        })),
                    )
                    .when(!busy, |el| {
                        el.child(
                            button(
                                "install-update",
                                "",
                                if confirm {
                                    platform_label("结束终端并安装", "继续打开安装程序")
                                } else {
                                    "立即更新"
                                },
                                p,
                            )
                            .test_support()
                            .bg(p.selected)
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.launch_update(version.clone(), cx),
                            )),
                        )
                    }),
            );
        }
        if state.busy() {
            let label = if state.downloading() {
                let release = state.release.as_ref().unwrap();
                format!(
                    "正在后台下载并验证 Filepace {}（{}）…",
                    release.version,
                    display_size(release.size())
                )
            } else {
                "正在检查更新…".into()
            };
            return body.child(label).child(
                row()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("cancel-update", "", "取消任务", p).on_click(cx.listener(
                            |this, _, w, cx| {
                                this.shared.borrow_mut().update.cancel();
                                this.dismiss(w, cx);
                                cx.refresh_windows();
                            },
                        )),
                    )
                    .child(
                        button("hide-update", "", "在后台继续", p)
                            .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                    ),
            );
        }
        if let Some(reason) = &state.error {
            body = body.child(div().text_sm().child(reason.clone())).child(
                row()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("manual-update", "external-link", "手动下载正式版", p)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Err(error) = updates::open_latest() {
                                    this.panel = update_error(error);
                                    cx.notify();
                                }
                            }))
                            .test_support(),
                    )
                    .child(
                        button("retry-update", "refresh-cw", "重新检查", p).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.shared.borrow_mut().update.check(false, cx);
                                cx.refresh_windows();
                            },
                        )),
                    ),
            );
        }
        if let Some(release) = &state.release {
            body = body.child(format!("Filepace {} 已发布", release.version));
            let page = release.clone();
            let mut buttons = row().justify_end().gap_2().child(
                button("update-page", "external-link", "查看官方发布页", p).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Err(error) = page.open_page() {
                            this.panel = update_error(error);
                            cx.notify();
                        }
                    },
                )),
            );
            if release.can_install() {
                let label = format!("下载并验证签名 · {}", display_size(release.size()));
                buttons = buttons.child(
                    button("download-update", "download", &label, p)
                        .bg(p.selected)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.shared.borrow_mut().update.download(false, cx);
                            cx.refresh_windows();
                        })),
                );
            } else {
                body = body.child("此版本未提供更新签名，请前往官方发布页查看手动安装说明。");
            }
            body = body.child(buttons);
        } else if state.error.is_none() {
            body = body.child("此设备暂无可用的新版正式安装包。");
        }
        body
    }

    fn launch_update(&mut self, version: String, cx: &mut Context<Self>) {
        self.save();
        // Defer so the running terminal check includes the dispatching window.
        let view = cx.weak_entity();
        let app: &mut App = cx;
        app.defer(move |cx| {
            let running = terminals::running_owner(cx).is_some();
            let _ = view.update(cx, |this, cx| this.finish_update(version, running, cx));
        });
    }

    fn finish_update(&mut self, version: String, running: bool, cx: &mut Context<Self>) {
        let Panel::Updates {
            confirm_terminals,
            error,
        } = &mut self.panel
        else {
            return;
        };
        let mut desktop = self.shared.borrow_mut();
        if desktop
            .update
            .ready
            .as_ref()
            .map(updates::Installer::version)
            != Some(&version)
        {
            return;
        }
        if running && confirm_terminals.as_ref() != Some(&version) {
            *confirm_terminals = Some(version);
            cx.notify();
            return;
        }
        *confirm_terminals = None;
        if let Err(reason) = desktop.prepare_exit() {
            *error = Some(reason);
            cx.notify();
            return;
        }
        #[cfg(windows)]
        {
            // The installer requests shutdown only after confirmation. That
            // path rechecks tasks, terminals and saves all windows again.
            *error = desktop.update.launch_setup().err();
            cx.refresh_windows();
        }
        #[cfg(not(windows))]
        match self
            .engine
            .close_with(|| desktop.update.ready.take().unwrap().launch())
        {
            Err(reason) => {
                *error = Some(reason);
                cx.refresh_windows();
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
