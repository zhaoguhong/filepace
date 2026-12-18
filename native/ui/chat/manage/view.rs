use super::*;
use crate::ui::panels::button;

impl Files {
    fn assistant_list(
        &self,
        selected_product: usize,
        prefs: &AssistantPrefs,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let found = &self.chat.all_providers;
        let scanning = self.chat.scanning;
        let active = |on: bool, control: gpui::Stateful<Div>| {
            control
                .aria_selected(on)
                .when(on, |b| b.bg(p.selected).text_color(p.accent))
        };

        let mut items = col()
            .id("assistant-list")
            .flex_1()
            .overflow_y_scroll()
            .gap(px(1.))
            .p_2();
        for (idx, item) in assistant::CATALOG.iter().enumerate() {
            let method = preferred(idx, prefs, found);
            let seen = found.iter().any(|a| a.method == method);
            let selected = idx == selected_product;
            let title = if item.id == "custom-acp" && !prefs.custom_name.is_empty() {
                format!("{} · ACP", prefs.custom_name)
            } else {
                item.label.to_string()
            };
            let label = button(("assistant-item", idx), "", "", p)
                .aria_label(title.clone())
                .h(px(28.))
                .justify_start()
                .child(div().flex_1().truncate().child(title))
                .when(!seen && !selected, |b| b.text_color(p.muted))
                .child(if prefs.hidden.contains(item.id) {
                    icon("eye-off", 14., p.muted)
                } else if prefs.default == item.id {
                    icon("star", 14., p.accent)
                } else if item.id == "antigravity" && !seen && self.chat.management.agy_desktop {
                    icon("monitor", 14., p.muted)
                } else if seen {
                    icon("check", 14., p.accent)
                } else {
                    icon("minus", 14., p.line)
                });
            items = items.child(
                active(selected, label)
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.select_assistant(idx, None, w, cx)),
                    )
                    .test_support(),
            );
        }
        col()
            .w(px(186.))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.line)
            .child(items)
            .child(
                row()
                    .justify_center()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(p.line)
                    .py_1()
                    .child(
                        button(
                            "assistant-rescan",
                            "refresh-cw",
                            if scanning {
                                "查找中…"
                            } else {
                                "重新检测"
                            },
                            p,
                        )
                        .when(scanning, inactive)
                        .when(!scanning, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.refresh_assistants(cx)))
                        })
                        .test_support(),
                    ),
            )
    }

    fn assistant_model(&self, edit: &Editor, provider: &Provider, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let models = self
            .chat
            .management
            .checks
            .get(provider.method)
            .filter(|c| {
                c.provider.executable == provider.executable && c.provider.args == provider.args
            })
            .map(|c| &c.models);
        let value = edit.model.read(cx).value().to_string();
        let title = models.map_or_else(|| assistant::model_label(&value), |m| m.label(&value));
        let show_title = provider.external_tools() && !value.is_empty() && value != title;
        let mut field = row()
            .flex_shrink_0()
            .gap_2()
            .child(div().text_xs().text_color(p.muted).child("模型"));
        if show_title {
            let tip = value.clone();
            field = field.child(
                row()
                    .flex_1()
                    .min_w_0()
                    .rounded_md()
                    .bg(p.sidebar)
                    .pl_2()
                    .gap_1()
                    .child(
                        div()
                            .id("chosen-model")
                            .flex_1()
                            .truncate()
                            .child(title)
                            .tooltip(move |w, cx| {
                                gpui::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                            }),
                    )
                    .child(
                        glyph("clear-model", "x", "清空并使用默认模型", p)
                            .on_click(cx.listener(|this, _, w, cx| {
                                if let Some(editor) = &mut this.chat.management.editor {
                                    editor
                                        .model
                                        .update(cx, |field, cx| field.set_value("", w, cx));
                                    editor.effort.clear();
                                    editor.choosing_model = false;
                                    cx.notify();
                                }
                            }))
                            .test_support(),
                    ),
            );
        } else {
            field = field.child(
                div().flex_1().min_w_0().child(
                    Input::new(&edit.model)
                        .cleanable(true)
                        .aria_label("默认模型 ID"),
                ),
            );
        }
        if models.is_some_and(|m| !m.ids.is_empty()) {
            field = field.child(
                button(
                    "assistant-models",
                    if edit.choosing_model {
                        "chevron-up"
                    } else {
                        "chevron-down"
                    },
                    "选择",
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(editor) = &mut this.chat.management.editor {
                        editor.choosing_model = !editor.choosing_model;
                        cx.notify();
                    }
                }))
                .test_support(),
            );
        }
        let mut body = col().gap_1().flex_shrink_0().child(field);
        if edit.choosing_model
            && let Some(models) = models.filter(|m| !m.ids.is_empty())
        {
            let mut menu = col()
                .id("assistant-model-menu")
                .flex_shrink_0()
                .max_h(px(120.))
                .overflow_y_scroll()
                .rounded_md()
                .bg(p.sidebar);
            let current = edit.model.read(cx).value();
            for (i, id) in models.ids.iter().enumerate() {
                let model = id.clone();
                let selected =
                    current.as_str() == id.as_str() || current.is_empty() && models.current == *id;
                let provider_is_acp = provider.external_tools();
                let title = models.label(id);
                menu = menu.child(
                    button(
                        ("assistant-model", i),
                        if selected { "check" } else { "" },
                        "",
                        p,
                    )
                    .child(div().flex_1().truncate().child(title.clone()))
                    .aria_label(title)
                    .aria_selected(selected)
                    .when(selected, |el| el.bg(p.selected).text_color(p.accent))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(editor) = &mut this.chat.management.editor {
                            if provider_is_acp && editor.model.read(cx).value().as_str() != model {
                                editor.effort.clear();
                            }
                            editor
                                .model
                                .update(cx, |field, cx| field.set_value(model.clone(), w, cx));
                            editor.choosing_model = false;
                            cx.notify();
                        }
                    }))
                    .test_support(),
                );
            }
            body = body.child(menu);
        }
        body
    }

    fn antigravity_setup(
        &self,
        provider: Option<&Provider>,
        pending: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let manager = &self.chat.management;
        let edit = manager.editor.as_ref().unwrap();
        let mut box_view = col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(p.sidebar)
            .flex_shrink_0()
            .text_xs();
        let mut actions = row().gap_2().flex_wrap();
        if let Some(install) = &manager.agy_install {
            box_view = box_view.child("正在从 Google 下载并验证 Antigravity CLI…");
            let stopping = install.0.load(std::sync::atomic::Ordering::Acquire);
            actions = actions.child(
                button(
                    "agy-cancel",
                    "square",
                    if stopping {
                        "正在取消…"
                    } else {
                        "取消安装"
                    },
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(job) = &this.chat.management.agy_install {
                        job.0.store(true, std::sync::atomic::Ordering::Release);
                        cx.notify();
                    }
                })),
            );
        } else if let Some(provider) = provider {
            let provider = provider.clone();
            let note = if manager.agy_desktop {
                "已检测到桌面版和 CLI。文件助手使用 CLI 的登录，首次连接可能需要单独登录。"
            } else {
                "先检查连接。已有的 CLI 登录可直接使用，也可以在浏览器中登录 Google。"
            };
            box_view = box_view.child(note);
            if manager.testing.is_none() && !pending {
                actions = actions.child(
                    button("agy-login", "external-link", "使用 Google 登录", p)
                        .text_color(p.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.login_antigravity(provider.clone(), cx)
                        }))
                        .test_support(),
                );
            }
        } else if !edit.initial.path.is_empty() {
            return box_view.child("当前路径不可用。可选择 agy 程序，或清空路径并应用后重新检测。");
        } else {
            let confirm = edit.confirm_install;
            box_view = box_view.child(if confirm {
                "从 Google 下载并校验 CLI，保存在 Filepace 用户目录中。不会修改系统 PATH 或覆盖已有程序。"
            } else if manager.agy_desktop {
                "桌面版已安装。还需要官方 CLI 才能在这里对话，安装后可以直接在浏览器登录。"
            } else {
                "使用 Google 官方 CLI 连接，无需安装桌面版。"
            });
            if confirm {
                actions = actions.child(
                    button("agy-back", "", "取消", p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(edit) = &mut this.chat.management.editor {
                                edit.confirm_install = false;
                            }
                            cx.notify();
                        }))
                        .test_support(),
                );
            }
            actions = actions.child(
                button(
                    "agy-install",
                    "download",
                    if confirm {
                        "确认下载安装"
                    } else {
                        "安装 Antigravity CLI"
                    },
                    p,
                )
                .text_color(p.accent)
                .bg(p.selected)
                .when(pending, inactive)
                .when(!pending, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.install_antigravity(cx)))
                })
                .test_support(),
            );
        }
        if let Some(result) = &manager.agy_message {
            box_view = box_view.child(match result {
                Ok(s) => div().text_color(p.accent).child(s.clone()),
                Err(s) => div().text_color(p.danger).child(s.clone()),
            });
        }
        box_view.child(actions)
    }

    fn assistant_diagnostics(&self, provider: Option<Provider>, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let manager = &self.chat.management;
        let hint = |s: String| div().flex_shrink_0().text_xs().text_color(p.muted).child(s);
        let mut body = col().gap_2().flex_shrink_0();
        if let Some(test) = &manager.testing {
            body =
                body.child(
                    row()
                        .flex_shrink_0()
                        .gap_2()
                        .child(hint(format!(
                            "正在{} {}…",
                            if test.login {
                                "等待浏览器登录"
                            } else if test.live {
                                "测试回复"
                            } else {
                                "检查连接"
                            },
                            test.provider.label
                        )))
                        .child(button("assistant-stop", "square", "停止", p).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.chat.management.testing = None;
                                cx.notify()
                            }),
                        )),
                );
        } else if let Some(a) = provider {
            let confirm = manager.confirm.as_ref() == Some(&a);
            let message = if confirm {
                "将发送一条固定测试消息，可能消耗额度。不附带文件信息和历史。"
            } else if a.external_tools() {
                "此程序有本机权限。检查连接可读取助手提供的模型列表。"
            } else if a.method == "codex" {
                "检查连接可读取模型列表。测试回复可能消耗账号额度。"
            } else {
                "检查连接不会提问。测试回复可能消耗账号额度。"
            };
            body = body.child(hint(message.into()).when(confirm, |el| el.text_color(p.accent)));
            if let Some(check) = manager.checked(&a) {
                if let Some(info) = &check.probe {
                    body = body.child(hint(info.clone()).text_color(p.accent));
                }
                if !check.models.current.is_empty() {
                    let mut active =
                        format!("当前模型 · {}", check.models.label(&check.models.current));
                    if !check.models.current_effort.is_empty() {
                        active.push_str(&format!(" · 推理 {}", check.models.current_effort));
                    }
                    body = body.child(hint(active));
                }
                if let Some(error) = &check.error {
                    body = body.child(hint(error.clone()).text_color(p.danger));
                }
            }
            let probe = a.clone();
            body = body.child(
                row()
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        button(
                            "assistant-probe",
                            "",
                            if confirm { "取消" } else { "检查连接" },
                            p,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if confirm {
                                this.chat.management.confirm = None;
                                cx.notify()
                            } else {
                                this.check_assistant(probe.clone(), false, cx)
                            }
                        }))
                        .test_support(),
                    )
                    .child(
                        button(
                            "assistant-test",
                            "",
                            if confirm {
                                "确认发送测试消息"
                            } else {
                                "测试回复"
                            },
                            p,
                        )
                        .bg(p.selected)
                        .text_color(p.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.check_assistant(a.clone(), true, cx)
                        }))
                        .test_support(),
                    ),
            );
        }

        body
    }

    pub(in crate::ui) fn assistants_panel(&self, cx: &Context<Self>) -> Div {
        let manager = &self.chat.management;
        let Some(edit) = manager.editor.as_ref() else {
            return col();
        };
        let p = colors(cx);
        let desktop = self.shared.borrow();
        let prefs = &desktop.profile.preferences.assistants;
        let product = assistant::CATALOG[edit.product];
        let id = product.id;
        let hidden = prefs.hidden.contains(id);
        let default = prefs.default == id;
        let method = edit.method;
        let found = &self.chat.all_providers;
        let provider = found
            .iter()
            .find(|a| a.method == method)
            .map(|a| prefs.configure(a.clone()));
        let scanning = self.chat.scanning;
        let hint = |s: String| div().flex_shrink_0().text_xs().text_color(p.muted).child(s);
        let dirty = edit.read(cx) != edit.initial;
        let pending = dirty || edit.busy || method != edit.original_method;
        let active = |on: bool, control: gpui::Stateful<Div>| {
            control
                .aria_selected(on)
                .when(on, |b| b.bg(p.selected).text_color(p.accent))
        };

        let sidebar = self.assistant_list(edit.product, prefs, cx);
        let status = if scanning {
            "检测中"
        } else if let Some(a) = &provider {
            manager.status(a)
        } else if id == "antigravity" && manager.agy_desktop && !prefs.paths.contains_key(method) {
            "仅检测到桌面版"
        } else if prefs.paths.contains_key(method) {
            "路径不可用"
        } else if id == "custom-acp" {
            "待设置"
        } else {
            "未找到"
        };
        let header = row()
            .gap_2()
            .flex_shrink_0()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(product.label))
            .child(
                hint(status.into())
                    .when(matches!(status, "已回复" | "已验证程序"), |el| {
                        el.text_color(p.accent)
                    })
                    .when(
                        matches!(status, "需登录" | "路径不可用" | "连接失败"),
                        |el| el.text_color(p.danger),
                    ),
            )
            .child(div().flex_1())
            .child(
                button(
                    "assistant-default",
                    "star",
                    if default {
                        "已设默认"
                    } else {
                        "设为默认"
                    },
                    p,
                )
                .when(default, |b| b.text_color(p.accent))
                .when(pending || (!default && provider.is_none()), inactive)
                .when(!pending && (default || provider.is_some()), |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_assistant_settings(cx, |prefs| {
                            if default {
                                prefs.default.clear()
                            } else {
                                prefs.default = id.to_owned();
                                prefs.set_hidden(id, false);
                            }
                        });
                    }))
                })
                .test_support(),
            )
            .child(
                button(
                    "assistant-hide",
                    if hidden { "eye" } else { "eye-off" },
                    if hidden { "显示" } else { "隐藏" },
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_assistant_settings(cx, |prefs| prefs.set_hidden(id, !hidden))
                }))
                .test_support(),
            );
        let mut body = col()
            .id("assistant-options")
            .size_full()
            .p_4()
            .gap_2()
            .overflow_y_scroll()
            .child(header);
        if id == "antigravity" && !scanning {
            body = body.child(self.antigravity_setup(provider.as_ref(), pending, cx));
        }
        if let Some(acp) = product.adapter() {
            let mut methods = row().flex_shrink_0().gap_1().child(hint("连接方式".into()));
            for (kind, title) in [(id, "原生"), (acp, "ACP 适配器")] {
                let idx = edit.product;
                let selected = kind == method;
                methods = methods.child(
                    active(
                        selected,
                        button(format!("assistant-mode-{kind}"), "", title, p),
                    )
                    .when(dirty || edit.busy, inactive)
                    .when(!dirty && !edit.busy, |b| {
                        b.on_click(cx.listener(move |this, _, w, cx| {
                            this.select_assistant(idx, Some(kind), w, cx);
                        }))
                    })
                    .test_support(),
                );
            }
            body = body.child(methods);
        }
        let command = if method == id {
            product.command
        } else {
            method
        };
        if id == "custom-acp" {
            body = body
                .child(hint(
                    "仅连接你信任的 ACP 程序。参数会明文保存在本机，请勿填写密钥。".into(),
                ))
                .child(
                    row()
                        .gap_2()
                        .flex_shrink_0()
                        .child(hint("名称".into()))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&edit.name)
                                    .cleanable(true)
                                    .aria_label("自定义 ACP 名称"),
                            ),
                        ),
                );
        }
        let path = provider
            .as_ref()
            .map(|a| a.executable.display().to_string())
            .unwrap_or_else(|| {
                if id == "custom-acp" {
                    "选择支持 ACP 标准输入输出的可执行文件。".into()
                } else {
                    format!("找不到 {command}，安装后请重新检测或选择程序。")
                }
            });
        body = body
            .child(
                row()
                    .flex_shrink_0()
                    .gap_2()
                    .child(hint("程序".into()))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&edit.path)
                                .cleanable(true)
                                .aria_label("自定义助手程序路径"),
                        ),
                    )
                    .child(
                        button("assistant-browse", "folder-open", "选择", p)
                            .on_click(cx.listener(|this, _, w, cx| this.browse_assistant(w, cx)))
                            .test_support(),
                    ),
            )
            .child(
                div()
                    .id("assistant-path")
                    .pl(px(32.))
                    .truncate()
                    .text_ellipsis_middle()
                    .text_xs()
                    .text_color(p.muted)
                    .flex_shrink_0()
                    .child(path.clone())
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                    }),
            );
        if id == "custom-acp" {
            body = body.child(
                row()
                    .gap_2()
                    .flex_shrink_0()
                    .child(hint("参数".into()))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&edit.args)
                                .cleanable(true)
                                .aria_label("ACP 启动参数"),
                        ),
                    ),
            );
            if !edit.initial.path.is_empty() {
                body = body.child(
                    button("assistant-clear-custom", "x", "清空自定义配置", p).on_click(
                        cx.listener(|this, _, w, cx| {
                            if let Some(e) = &mut this.chat.management.editor {
                                for input in [&e.name, &e.path, &e.args, &e.model] {
                                    input.update(cx, |field, cx| field.set_value("", w, cx));
                                }
                                e.effort.clear();
                                e.choosing_model = false;
                                cx.notify();
                            }
                        }),
                    ),
                );
            }
        } else if id == "zcode" {
            body=body.child(hint("请先登录 ZCode，再配置可信的第三方适配器 zcode-acp-server。Filepace 仅使用 plan 模式。".into()));
        } else if id == "deepseek" && provider.is_none() {
            body=body.child(hint(if cfg!(windows) {
                r"选择 dsh.cmd 或 dsh.exe，例如 npm-cache\_npx\…\node_modules\.bin\dsh.cmd。"
            } else {"选择 dsh 可执行文件，例如 ~/.npm/_npx/…/node_modules/.bin/dsh 或 pnpm 全局目录中的 dsh。"}.into()));
            if let Some(path) = manager
                .cached_dsh
                .as_ref()
                .and_then(|p| p.to_str())
                .map(str::to_owned)
            {
                let hint_path = path.clone();
                body = body.child(
                    button(
                        "assistant-use-npx",
                        "folder-open",
                        "填入检测到的 npx 路径",
                        p,
                    )
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(hint_path.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(e) = &mut this.chat.management.editor {
                            e.path
                                .update(cx, |field, cx| field.set_value(path.clone(), w, cx));
                        }
                    }))
                    .test_support(),
                );
            }
        }
        if let Some(a) = &provider {
            if a.supports_model() {
                body = body.child(self.assistant_model(edit, a, cx));
            }
            let mut levels: Vec<&str> = a.efforts().to_vec();
            if a.external_tools()
                && let Some(check) = manager.checks.get(a.method).filter(|check| {
                    check.provider.executable == a.executable && check.provider.args == a.args
                })
            {
                levels.extend(check.models.efforts.iter().map(String::as_str));
            }
            if !levels.is_empty() || !edit.effort.is_empty() {
                let mut modes = row()
                    .gap_1()
                    .flex_shrink_0()
                    .flex_wrap()
                    .child(hint("推理强度".into()));
                for (i, level) in std::iter::once("").chain(levels).enumerate() {
                    let label = match level {
                        "" => "默认",
                        "off" => "关闭",
                        "low" => "低",
                        "medium" => "中",
                        "high" => "高",
                        "xhigh" => "很高",
                        "max" => "最高",
                        other => other,
                    };
                    let value = level.to_owned();
                    modes = modes.child(
                        active(
                            level == edit.effort,
                            button(("assistant-effort", i), "", label, p),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(e) = &mut this.chat.management.editor {
                                e.effort = value.clone();
                                e.error = None;
                                this.chat.management.confirm = None;
                                cx.notify();
                            }
                        }))
                        .test_support(),
                    );
                }
                body = body.child(modes);
            }
            if a.external_tools() && (pending || manager.checked(a).is_none()) {
                body = body.child(hint(
                    if !edit.initial.model.is_empty() || !edit.model.read(cx).value().is_empty() {
                        "切换模型后，应用并检查连接可刷新支持的推理强度。"
                    } else {
                        "点「检查连接」可读取默认模型和支持的推理强度。"
                    }
                    .into(),
                ));
            }
        }
        if let Some(error) = edit.error.as_ref().or(desktop.flush_error.as_ref()) {
            body = body.child(hint(error.clone()).text_color(p.danger));
        }
        if pending {
            let idx = edit.product;
            body = body.child(
                row()
                    .flex_shrink_0()
                    .gap_2()
                    .child(hint("仅使用信任的程序，不要粘贴密钥。".into()))
                    .child(div().flex_1())
                    .child(
                        button("assistant-reset", "", "放弃更改", p)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.select_assistant(idx, None, w, cx)
                            }))
                            .test_support(),
                    )
                    .child(
                        button(
                            "assistant-apply",
                            "",
                            if edit.busy { "检查中…" } else { "应用" },
                            p,
                        )
                        .bg(p.selected)
                        .text_color(p.accent)
                        .on_click(cx.listener(|this, _, w, cx| this.save_assistant(false, w, cx)))
                        .test_support(),
                    ),
            );
        }
        body = body.child(
            row()
                .gap_1()
                .flex_shrink_0()
                .when(
                    !matches!(id, "custom-acp" | "zcode" | "antigravity"),
                    |row| row.child(hint(format!("在终端运行 {} 完成登录", product.login))),
                )
                .child(
                    button(
                        "assistant-help",
                        "external-link",
                        if id == "custom-acp" {
                            "ACP 协议说明"
                        } else {
                            "安装说明"
                        },
                        p,
                    )
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = open::that_detached(product.help)
                            && let Some(e) = &mut this.chat.management.editor
                        {
                            e.error = Some(format!("无法打开安装说明。{error}"));
                            cx.notify();
                        }
                    })),
                ),
        );
        if manager.testing.is_some() || (provider.is_some() && !pending && !scanning) {
            body = body.child(self.assistant_diagnostics(provider, cx));
        }
        row()
            .size_full()
            .items_start()
            .child(sidebar)
            .child(div().flex_1().h_full().min_w_0().child(body))
    }
}
