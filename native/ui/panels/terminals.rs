//! The chooser launches once. Only the settings screen changes defaults.
use super::settings::section_label;
use super::*;
use crate::ui::terminals::appearance;
use crate::{
    profile::Preferences,
    terminal::{self, Terminal},
};
use gpui::{TestSupportExt, rgb};

fn custom_paths(prefs: &Preferences) -> Vec<PathBuf> {
    let mut paths = prefs.custom_terminals.clone();
    // Preserve the single custom executable saved by older Windows versions.
    if let Ok(Terminal::Custom(path)) = Terminal::read(&prefs.terminal)
        && !paths.contains(&path)
    {
        paths.push(path);
    }
    paths
}

fn hint(text: &'static str, p: Palette) -> Div {
    div().text_xs().text_color(p.muted).py_1().child(text)
}

fn title(terminal: &Terminal) -> String {
    match terminal {
        Terminal::Custom(path) => name(path),
        _ => terminal.label().into(),
    }
}

fn select(prefs: &mut Preferences, choice: &Terminal) -> Result<(), String> {
    let value = serde_json::to_value(choice).map_err(|e| format!("无法保存终端路径。{e}"))?;
    prefs.custom_terminals = custom_paths(prefs);
    if let Terminal::Custom(path) = choice
        && !prefs.custom_terminals.contains(path)
    {
        prefs.custom_terminals.push(path.clone());
    }
    prefs.hidden_terminals.retain(|tool| tool != choice);
    prefs.terminal = value;
    Ok(())
}

impl Files {
    pub(in crate::ui) fn show_terminals(
        &mut self,
        directory: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel = Panel::TerminalPicker(directory);
        self.dialog_focus.focus(w, cx);
        self.discover_terminals(cx);
        cx.notify();
    }

    pub(super) fn discover_terminals(&self, cx: &mut Context<Self>) {
        let shared = self.shared.clone();
        let custom = custom_paths(&shared.borrow().profile.preferences);
        let job = cx.background_executor().spawn(async move {
            let tools = terminal::installed(&custom);
            (custom, tools)
        });
        cx.spawn(async move |_, cx| {
            let (custom, tools) = job.await;
            cx.update(|cx| {
                let mut desktop = shared.borrow_mut();
                // A slower scan must not undo an edit from another window.
                if custom == custom_paths(&desktop.profile.preferences)
                    && desktop.terminal_tools.as_ref() != Some(&tools)
                {
                    desktop.terminal_tools = Some(tools);
                    drop(desktop);
                    cx.refresh_windows();
                }
            });
        })
        .detach();
    }

    fn terminal_choice(&self) -> Result<Terminal, String> {
        Terminal::read(&self.shared.borrow().profile.preferences.terminal)
    }

    pub(in crate::ui) fn external_terminal(
        &mut self,
        directory: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.terminal_choice() {
            Ok(tool) => self.open_external(tool, directory, w, cx),
            Err(error) => self.message = error,
        }
    }

    fn open_external(
        &mut self,
        tool: Terminal,
        directory: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss(w, cx);
        if let Terminal::Custom(program) = tool {
            self.panel = Panel::CustomTerminal { program, directory };
            self.dialog_focus.focus(w, cx);
        } else {
            self.launch_terminal(tool, directory, cx);
        }
    }

    fn launch_terminal(&mut self, choice: Terminal, directory: PathBuf, cx: &mut Context<Self>) {
        let job = cx
            .background_executor()
            .spawn(async move { terminal::launch(&directory, choice) });
        cx.spawn(async move |this, cx| {
            if let Err(error) = job.await {
                let _ = this.update(cx, |this, cx| {
                    this.message = error;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn change_terminal_options(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Preferences) -> Result<(), String>,
    ) {
        let mut app = self.shared.borrow_mut();
        let paths = custom_paths(&app.profile.preferences);
        match change(&mut app.profile.preferences) {
            Ok(()) => {
                if custom_paths(&app.profile.preferences) == paths {
                    app.writer.schedule();
                    self.message.clear();
                } else {
                    app.save();
                    self.message = app.flush_error.clone().unwrap_or_default();
                }
            }
            Err(error) => self.message = error,
        }
        let paths_changed = custom_paths(&app.profile.preferences) != paths;
        if paths_changed {
            app.terminal_tools = None;
        }
        drop(app);
        if paths_changed {
            self.discover_terminals(cx);
        }
        cx.refresh_windows();
    }

    fn choose_executable(&mut self, cx: &mut Context<Self>) {
        let current = self.shared.borrow().profile.preferences.terminal.clone();
        let kind = if cfg!(windows) { ".exe" } else { ".app" };
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(format!("选择终端程序 ({kind})").into()),
        });
        cx.spawn(async move |this, cx| {
            let selected = match picker.await {
                Ok(Ok(Some(files))) => files
                    .into_iter()
                    .next()
                    .ok_or_else(|| "请选择程序".to_string()),
                Ok(Err(error)) => Err(error.to_string()),
                _ => return,
            };
            let choice = cx
                .background_executor()
                .spawn(async move {
                    selected.and_then(|path| {
                        terminal::valid_custom(&path)
                            .then_some(Terminal::Custom(path))
                            .ok_or_else(|| format!("请选择有效的 {kind} 终端程序"))
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !matches!(this.panel, Panel::Settings(SettingsPage::Terminal)) {
                    return;
                }
                if current != this.shared.borrow().profile.preferences.terminal {
                    this.message = "终端设置已变更，请重新选择".into();
                } else {
                    this.change_terminal_options(cx, |prefs| select(prefs, &choice?));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn terminal_picker(&self, directory: &Path, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        col()
            .gap_1()
            .p_3()
            .child(self.terminal_actions(directory, cx))
            .child(self.external_terminals(Some(directory), &self.shared.borrow(), cx))
            .child(
                row().mt_2().pt_2().border_t_1().border_color(p.line).child(
                    self.dialog_control(
                        "manage-terminals",
                        "settings-2",
                        "终端设置…",
                        Action::ManageTerminals,
                        cx,
                    )
                    .test_support(),
                ),
            )
    }

    fn terminal_actions(&self, dir: &Path, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let path = dir.display().to_string();
        col()
            .gap_1()
            .child(
                div()
                    .id("terminal-at")
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_middle()
                    .text_color(p.muted)
                    .px_1()
                    .pb_2()
                    .child(path.clone())
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                    }),
            )
            .child(
                self.dialog_control(
                    "open-embedded",
                    "terminal",
                    "新建内置终端标签",
                    Action::EmbeddedTerminal(Some(dir.to_owned())),
                    cx,
                )
                .justify_start()
                .h(px(35.))
                .bg(p.sidebar)
                .test_support(),
            )
            .when(self.terminals.has_tabs(), |el| {
                let label = if self.terminals.visible {
                    "收起内置终端"
                } else {
                    "显示已有会话"
                };
                el.child(
                    self.dialog_control(
                        "restore-terminal",
                        "panel-bottom",
                        label,
                        Action::ToggleTerminal,
                        cx,
                    )
                    .justify_start()
                    .child(div().flex_1())
                    .child(hint("Ctrl+`", p)),
                )
            })
            .child(hint("外部终端", p))
    }

    pub(super) fn terminal_settings(&self, cx: &Context<Self>) -> Div {
        let desktop = self.shared.borrow();

        let p = colors(cx);
        let prefs = &desktop.profile.preferences;
        let installed = desktop.terminal_tools.as_deref();
        let mut buttons = row()
            .gap_1()
            .mb_2()
            .child(div().flex_1().child("工具栏终端按钮"));
        for (external, label) in [(false, "内置终端"), (true, "外部终端")] {
            buttons = buttons.child(
                button(("terminal-prefer", usize::from(external)), "", label, p)
                    .aria_selected(prefs.terminal_external == external)
                    .when(prefs.terminal_external == external, |el| {
                        el.bg(p.selected).text_color(p.accent)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_terminal_options(cx, |prefs| {
                            prefs.terminal_external = external;
                            Ok(())
                        });
                    }))
                    .test_support(),
            );
        }
        let mut shells = row().min_w_0().gap_1().flex_wrap().justify_end();
        let choices = terminal::session::Shell::choices(installed.unwrap_or_default());
        for (i, shell) in choices.iter().copied().enumerate() {
            shells = shells.child(
                button(("terminal-shell", i), "", shell.label(), p)
                    .aria_selected(prefs.terminal_shell == shell)
                    .when(prefs.terminal_shell == shell, |el| {
                        el.bg(p.selected).text_color(p.accent)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_terminal_options(cx, |prefs| {
                            prefs.terminal_shell = shell;
                            Ok(())
                        });
                    }))
                    .test_support(),
            );
        }
        let built_in = col()
            .w(px(382.))
            .flex_shrink_0()
            .gap_2()
            .pr_4()
            .child(section_label("内置终端", p))
            .child(
                row()
                    .gap_2()
                    .mb_2()
                    .child(div().flex_shrink_0().child("默认 Shell"))
                    .child(div().flex_1())
                    .child(shells),
            )
            .when(
                installed.is_some() && !choices.contains(&prefs.terminal_shell),
                |el| {
                    el.child(
                        div()
                            .text_color(p.danger)
                            .child("原来的 Shell 不可用，请重新选择。"),
                    )
                },
            )
            .child(self.terminal_appearance(prefs, cx))
            .child(hint("提示符和命令高亮由 Shell 配置决定。", p));
        let external = col()
            .flex_1()
            .min_w_0()
            .gap_2()
            .pl_4()
            .border_l_1()
            .border_color(p.line)
            .child(section_label("外部终端", p))
            .child(self.external_terminals(None, &desktop, cx))
            .child(
                button("choose-terminal", "plus", "添加自定义终端…", p)
                    .text_color(p.accent)
                    .justify_start()
                    .on_click(cx.listener(|this, _, _, cx| this.choose_executable(cx))),
            )
            .child(hint("点击设为默认。隐藏的终端可在这里恢复。", p))
            .when(cfg!(windows), |el| {
                el.child(hint(
                    "自动选择时优先使用 PowerShell 7，其次使用 Windows PowerShell。",
                    p,
                ))
            });
        col().size_full().child(
            col()
                .id("terminal-settings-scroll")
                .size_full()
                .overflow_y_scroll()
                .px_4()
                .py_3()
                .child(
                    buttons
                        .flex_shrink_0()
                        .pb_2()
                        .border_b_1()
                        .border_color(p.line),
                )
                .when(!self.message.is_empty(), |el| {
                    el.child(div().text_color(p.danger).child(self.message.clone()))
                })
                .child(
                    row()
                        .items_stretch()
                        .flex_shrink_0()
                        .pt_1()
                        .child(built_in)
                        .child(external),
                ),
        )
    }

    fn terminal_appearance(&self, prefs: &Preferences, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let style = appearance::style(prefs, cx);
        let size = f32::from(style.font_size) as u8;
        let swatches = row().justify_between().children(
            profile::TerminalTheme::ALL
                .into_iter()
                .enumerate()
                .map(|(i, theme)| {
                    let palette = theme.palette(p, Theme::global(cx).is_dark());
                    let active = theme == prefs.terminal_theme;
                    button(("terminal-theme", i), "", "", p)
                        .aria_label(theme.label())
                        .aria_selected(active)
                        .w(px(46.))
                        .h(px(36.))
                        .p(px(2.))
                        .border_2()
                        .border_color(if active { p.accent } else { p.surface })
                        .tooltip(move |w, cx| {
                            gpui::component::tooltip::Tooltip::new(theme.label()).build(w, cx)
                        })
                        .child(
                            row()
                                .size_full()
                                .rounded_sm()
                                .border_1()
                                .border_color(p.line)
                                .bg(rgb(palette.background))
                                .justify_center()
                                .gap(px(3.))
                                .children([1, 2, 4].map(|index| {
                                    div()
                                        .size(px(7.))
                                        .rounded_full()
                                        .bg(rgb(palette.ansi[index]))
                                })),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change_terminal_options(cx, |prefs| {
                                prefs.terminal_theme = theme;
                                Ok(())
                            })
                        }))
                        .test_support()
                }),
        );
        let mut fonts = row().gap_1().child(div().flex_1().child("字体"));
        for (i, &family) in appearance::fonts(cx).iter().enumerate() {
            let active = family == style.font_family.as_ref();
            fonts = fonts.child(
                button(("terminal-font", i), "", family, p)
                    .aria_selected(active)
                    .when(active, |el| el.bg(p.selected).text_color(p.accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_terminal_options(cx, |prefs| {
                            prefs.terminal_font = family.to_owned();
                            Ok(())
                        })
                    }))
                    .test_support(),
            );
        }
        let step = |id, label, value| {
            let button = button(id, "", label, p).bg(p.sidebar);
            if appearance::SIZES.contains(&value) {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    this.change_terminal_options(cx, |prefs| {
                        prefs.terminal_font_size = value;
                        Ok(())
                    })
                }))
            } else {
                inactive(button)
            }
            .test_support()
        };
        let palette = style.palette;
        let sample = col()
            .rounded_md()
            .px_3()
            .py_2()
            .border_1()
            .border_color(p.line)
            .bg(rgb(palette.background))
            .text_color(rgb(palette.foreground))
            .font_family(style.font_family)
            .text_size(style.font_size)
            .line_height(style.font_size + px(5.))
            .child(
                row()
                    .gap_2()
                    .child(div().text_color(rgb(palette.ansi[4])).child("~/Filepace"))
                    .child(div().text_color(rgb(palette.ansi[2])).child("❯"))
                    .child("ls"),
            )
            .child(
                row()
                    .gap_2()
                    .child(div().text_color(rgb(palette.ansi[6])).child("docs/"))
                    .child(div().text_color(rgb(palette.ansi[3])).child("src/"))
                    .child("README.md"),
            );
        col()
            .gap_2()
            .child(
                row().justify_between().child("颜色主题").child(
                    div()
                        .text_color(p.muted)
                        .child(prefs.terminal_theme.label()),
                ),
            )
            .child(swatches)
            .child(sample)
            .child(fonts)
            .child(
                row()
                    .gap_2()
                    .child(div().flex_1().child("字号"))
                    .child(step("terminal-smaller", "−", size - 1))
                    .child(div().w(px(24.)).text_center().child(size.to_string()))
                    .child(step("terminal-larger", "+", size + 1)),
            )
    }

    fn external_terminals(
        &self,
        directory: Option<&Path>,
        desktop: &Desktop,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let Some(available) = desktop.terminal_tools.as_deref() else {
            return hint("正在查找已安装的终端…", p);
        };
        let prefs = &desktop.profile.preferences;
        let current = Terminal::read(&prefs.terminal);
        let mut body = col().gap_1();
        if !current.as_ref().is_ok_and(|c| available.contains(c)) {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .child("原来的终端不可用，请重新选择。"),
            );
        }
        // Keep removed or unmounted custom applications editable in settings
        // while offering only verified launch targets in the chooser.
        let tools = available
            .iter()
            .filter(|tool| !matches!(tool, Terminal::Custom(_)))
            .cloned()
            .chain(custom_paths(prefs).into_iter().map(Terminal::Custom));
        for (i, tool) in tools.enumerate() {
            let active = current.as_ref() == Ok(&tool);
            let hidden = prefs.hidden_terminals.contains(&tool) && !active;
            let ready = available.contains(&tool);
            if directory.is_some() && (hidden || !ready) {
                continue;
            }
            let target = directory.map(Path::to_owned);
            let choice = tool.clone();
            let mut item = button(
                ("terminal-choice", i),
                if active { "check" } else { "square-terminal" },
                "",
                p,
            )
            .aria_label(title(&tool))
            .aria_selected(active)
            .justify_start()
            .min_w_0()
            .flex_1()
            .flex_shrink(1.)
            .h(px(34.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_middle()
                    .child(title(&tool)),
            )
            .when(active && ready, |el| {
                el.bg(p.selected)
                    .text_color(p.accent)
                    .child(div().flex_1())
                    .child(hint("默认", p))
            })
            .when(!ready, |el| {
                inactive(el.child(div().flex_1()).child(hint("不可用", p)))
            })
            .when(hidden, |el| el.opacity(0.6))
            .when(ready, |el| {
                el.on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(path) = &target {
                        this.open_external(choice.clone(), path.clone(), w, cx);
                    } else {
                        this.change_terminal_options(cx, |prefs| select(prefs, &choice));
                    }
                }))
            });
            if let Terminal::Custom(path) = &tool {
                let tip = path.display().to_string();
                item = item.tooltip(move |w, cx| {
                    gpui::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                });
            }
            let mut line = row().gap_1().child(item.test_support());
            if directory.is_none() {
                if let Terminal::Custom(path) = tool {
                    line = line.child(
                        glyph(("terminal-remove", i), "x", "从列表移除，不删除应用", p)
                            .test_support()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_terminal_options(cx, |prefs| {
                                    if Terminal::read(&prefs.terminal)
                                        == Ok(Terminal::Custom(path.clone()))
                                    {
                                        select(prefs, &Terminal::Auto)?;
                                    }
                                    prefs.custom_terminals.retain(|v| v != &path);
                                    Ok(())
                                });
                            })),
                    );
                } else if !active {
                    let (symbol, label) = if hidden {
                        ("eye-off", "在列表显示")
                    } else {
                        ("eye", "从列表隐藏")
                    };
                    line = line.child(
                        glyph(("terminal-hide", i), symbol, label, p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_terminal_options(cx, |prefs| {
                                    prefs.hidden_terminals.retain(|item| item != &tool);
                                    if !hidden
                                        && Terminal::read(&prefs.terminal) != Ok(tool.clone())
                                    {
                                        prefs.hidden_terminals.push(tool.clone());
                                    }
                                    Ok(())
                                });
                            }))
                            .test_support(),
                    );
                }
            }
            body = body.child(line);
        }
        body
    }

    pub(super) fn confirm_terminal(
        &self,
        program: &Path,
        directory: &Path,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        col()
            .gap_2()
            .p_3()
            .child("请确认要运行的程序")
            .child(
                div()
                    .text_color(p.accent)
                    .child(program.display().to_string()),
            )
            .child(
                div()
                    .text_color(p.muted)
                    .child(format!("起始目录 · {}", directory.display())),
            )
            .child(
                row()
                    .gap_2()
                    .justify_end()
                    .child(
                        button("cancel-terminal", "", "取消", p)
                            .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                    )
                    .child(
                        button("start-terminal", "terminal", "启动", p)
                            .bg(p.selected)
                            .on_click(cx.listener(|this, _, w, cx| {
                                let Panel::CustomTerminal { program, directory } =
                                    std::mem::take(&mut this.panel)
                                else {
                                    return;
                                };
                                this.dismiss(w, cx);
                                this.launch_terminal(Terminal::Custom(program), directory, cx);
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_legacy_apps_and_keeps_shell_preferences_separate() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("旧终端.exe");
        let new = temp.path().join("另一个终端.exe");
        let mut profile: profile::Profile = serde_json::from_value(json!({
            "preferences": {"terminal": {"custom": old}}
        }))
        .unwrap();
        let prefs = &mut profile.preferences;
        assert_eq!(custom_paths(prefs), std::slice::from_ref(&old));
        assert_eq!(prefs.terminal_shell, terminal::session::Shell::Auto);
        assert!(!prefs.terminal_external);
        assert_eq!(prefs.terminal_theme, profile::TerminalTheme::Follow);
        assert_eq!(prefs.terminal_font_size, 14);
        select(prefs, &Terminal::Custom(new.clone())).unwrap();
        select(prefs, &Terminal::Custom(new.clone())).unwrap();
        prefs.hidden_terminals = vec![Terminal::Wt, Terminal::ITerm];
        select(prefs, &Terminal::Wt).unwrap();
        prefs.terminal_external = true;
        assert_eq!(prefs.terminal, json!("windowsTerminal"));
        assert_eq!(prefs.hidden_terminals, [Terminal::ITerm]);
        assert_eq!(custom_paths(prefs), [old, new]);
        profile.save(temp.path()).unwrap();
        let reopened = profile::Profile::load(temp.path()).unwrap();
        assert_eq!(reopened.preferences, profile.preferences);
        assert!(reopened.windows.is_empty());
    }

    #[test]
    fn discovery_skips_missing_custom_paths() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("removed.app");
        let tools = terminal::installed(&[missing]);
        assert!(!tools.iter().any(|tool| matches!(tool, Terminal::Custom(_))));
    }
}
