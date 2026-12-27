use super::*;
use crate::ui::panels::button;
use crate::updates;
use gpui::TestSupportExt;

impl Files {
    pub(super) fn show_updates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(w, cx);
        self.panel = Panel::Updates {
            confirm_terminals: None,
            #[cfg(target_os = "macos")]
            preparing: false,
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
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("Filepace {version} 已就绪 · 更新后会恢复工作区")),
            )
            .child(
                style::button("update-details", "", "更新内容", p)
                    .test_support()
                    .on_click(cx.listener(|this, _, w, cx| this.show_updates(w, cx))),
            )
            .child(
                style::button("remind-later", "", "稍后提醒", p)
                    .test_support()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shared.borrow_mut().update.later();
                        cx.refresh_windows();
                    })),
            )
            .child(
                style::button("update-now", "", "安装并重启", p)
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
            ..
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
        if let Some(release) = &state.release
            && !release.notes.is_empty()
            && !state.installing()
        {
            body = body.child(
                col()
                    .gap_1()
                    .rounded_md()
                    .bg(p.sidebar)
                    .p_3()
                    .child(format!("{} 更新内容", release.version))
                    .child(div().text_sm().child(release.notes.clone())),
            );
        }
        if let Some(installer) = &state.ready {
            let version = installer.version().to_owned();
            if state.installing() {
                return body
                    .child(format!("正在准备安装 Filepace {version}…"))
                    .child(platform_label(
                        "正在核对应用和安装位置。准备完成后将保存工作区并重启。",
                        "安装完成后 Filepace 会自动重启。如果 Windows 显示安全提示，请先处理提示。",
                    ))
                    .child(
                        row().justify_end().child(
                            button(
                                "hide-setup",
                                "",
                                platform_label("取消安装", "返回文件列表"),
                                p,
                            )
                            .on_click(cx.listener(|this, _, w, cx| this.cancel_overlay(w, cx))),
                        ),
                    );
            }
            if let Some(reason) = &state.error {
                body = body.child(div().text_color(p.danger).child(reason.clone()));
            }
            if error.is_some() || state.error.is_some() {
                body = body.child(
                    button(
                        "open-installer-folder",
                        "folder-open",
                        platform_label("手动安装", "打开安装包文件夹"),
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let result = this
                            .shared
                            .borrow()
                            .update
                            .ready
                            .as_ref()
                            .map(|i| i.manual_download());
                        if let Some(Err(reason)) = result
                            && let Panel::Updates { error, .. } = &mut this.panel
                        {
                            *error = Some(reason);
                            cx.notify();
                        }
                    })),
                );
            }
            let confirm = confirm_terminals
                .as_ref()
                .is_some_and(|(v, _)| *v == version);
            body = body
                .child(format!("Filepace {version} 已就绪，安装包已通过签名校验。"))
                .child("安装前会保存所有窗口，重启后自动恢复标签页和分栏。");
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
                                    "结束终端并安装"
                                } else {
                                    "安装并重启"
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
            let label = if let Some((done, retry)) = state.progress() {
                let release = state.release.as_ref().unwrap();
                let total = release.size();
                let fraction = (done as f32 / total.max(1) as f32).min(1.);
                body = body.child(
                    div().h(px(6.)).w_full().rounded_full().bg(p.sidebar).child(
                        div()
                            .w(gpui::relative(fraction))
                            .rounded_full()
                            .h_full()
                            .bg(p.accent),
                    ),
                );
                let phase = if done >= total {
                    "正在验证签名".to_owned()
                } else if retry > 0 {
                    format!("第 {retry} 次重试")
                } else {
                    "正在下载".to_owned()
                };
                format!(
                    "{phase} · Filepace {} · {} / {}（{}%）",
                    release.version,
                    display_size(done),
                    display_size(total),
                    done.saturating_mul(100) / total.max(1)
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
            let running = terminals::running_sessions(cx);
            let _ = view.update(cx, |this, cx| this.finish_update(version, running, cx));
        });
    }

    fn finish_update(
        &mut self,
        version: String,
        running: Vec<(usize, usize)>,
        cx: &mut Context<Self>,
    ) {
        let Panel::Updates {
            confirm_terminals,
            error,
            ..
        } = &mut self.panel
        else {
            return;
        };
        let mut desktop = self.shared.borrow_mut();
        if desktop.update.installing()
            || desktop.update.ready.as_ref().map(|i| i.version()) != Some(version.as_str())
        {
            return;
        }
        let approved = confirm_terminals
            .take()
            .filter(|(v, _)| *v == version)
            .map(|(_, ids)| ids)
            .unwrap_or_default();
        if running.iter().any(|id| !approved.contains(id)) {
            *confirm_terminals = Some((version, running));
            cx.notify();
            return;
        }
        *error = desktop.prepare_exit().err();
        if error.is_some() {
            cx.notify();
            return;
        }
        desktop.update.error = None;
        #[cfg(windows)]
        {
            *error = desktop.update.launch_setup().err();
            if error.is_none() {
                desktop.update.approved_terminals = running;
            }
            cx.refresh_windows();
        }
        #[cfg(target_os = "macos")]
        {
            let installer = desktop.update.ready.clone().unwrap();
            desktop.update.preparing = true;
            desktop.update.cancel();
            if let Panel::Updates { preparing, .. } = &mut self.panel {
                *preparing = true;
            }
            let shared = self.shared.clone();
            let task = cx.background_executor().spawn(async move {
                let result = updates::macos::prepare(&installer);
                let valid = result.is_ok() || installer.still_valid();
                (result, valid)
            });
            cx.refresh_windows();
            cx.spawn(async move |this, cx| {
                let (prepared, valid) = task.await;
                {
                    let mut desktop = shared.borrow_mut();
                    desktop.update.preparing = false;
                    if !valid {
                        desktop.update.ready = None;
                        desktop.update.error =
                            Some("安装包已经变化，请重新下载并验证签名。".into());
                    }
                }
                cx.update(|cx| {
                    cx.refresh_windows();
                    let current = terminals::running_sessions(cx);
                    let _ = this.update(cx, |view, cx| {
                        // Closing or replacing the panel during staging cancels the handoff.
                        let Panel::Updates {
                            preparing,
                            confirm_terminals,
                            error,
                        } = &mut view.panel
                        else {
                            return;
                        };
                        if !std::mem::take(preparing) || !valid {
                            return;
                        }
                        if current.iter().any(|id| !running.contains(id)) {
                            *confirm_terminals = Some((version, current));
                            return;
                        }
                        let mut desktop = shared.borrow_mut();
                        let result = prepared.and_then(|staged| {
                            desktop.prepare_exit()?;
                            desktop.engine.close_with(|| staged.launch())
                        });
                        match result {
                            Ok(()) => cx.quit(),
                            Err(reason) => *error = Some(reason),
                        }
                    });
                });
            })
            .detach();
        }
    }
}

fn update_error(message: String) -> Panel {
    Panel::Report {
        title: "软件更新",
        report: message,
    }
}
