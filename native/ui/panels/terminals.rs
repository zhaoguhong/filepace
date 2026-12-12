use super::*;
use crate::terminal::Terminal;

impl Files {
    pub(in crate::ui) fn launch_terminal(
        &mut self,
        choice: Terminal,
        directory: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let job = cx
            .background_executor()
            .spawn(async move { crate::terminal::launch(&directory, choice) });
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

    fn terminal_choice(&self) -> Result<Terminal, String> {
        Terminal::read(&self.shared.borrow().profile.preferences.terminal)
    }

    fn select_terminal(&mut self, choice: Terminal, cx: &mut Context<Self>) {
        let mut desktop = self.shared.borrow_mut();
        match serde_json::to_value(choice) {
            Ok(value) => {
                desktop.profile.preferences.terminal = value;
                desktop.save();
                self.message = desktop.flush_error.clone().unwrap_or_default();
            }
            Err(error) => self.message = format!("无法保存此终端路径。{error}"),
        }
        drop(desktop);
        cx.refresh_windows();
    }

    fn choose_executable(&mut self, cx: &mut Context<Self>) {
        let current = self.shared.borrow().profile.preferences.terminal.clone();
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择终端程序 (.exe)".into()),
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
                        crate::terminal::is_executable(&path)
                            .then_some(Terminal::Custom(path))
                            .ok_or_else(|| "请选择可用的 .exe 文件".into())
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !matches!(this.panel, Panel::Terminals) {
                    return;
                }
                if current != this.shared.borrow().profile.preferences.terminal {
                    this.message = "终端设置已变更，请重新选择".into();
                } else {
                    match choice {
                        Ok(choice) => this.select_terminal(choice, cx),
                        Err(error) => this.message = error,
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn terminal_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let p = colors(cx);
        let title = self
            .terminal_choice()
            .map(|c| c.label())
            .unwrap_or("请重新选择");
        button(
            "terminal-options",
            "terminal",
            &format!("终端 · {title}"),
            p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.panel = Panel::Terminals;
            cx.notify();
        }))
    }

    pub(super) fn terminal_options(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let current = self.terminal_choice();
        let mut body = col().gap_2().p_3().child(
            div()
                .text_xs()
                .text_color(p.muted)
                .child("自动优先使用 PowerShell 7，找不到时使用 Windows PowerShell。"),
        );
        let mut choices = row().gap_1().flex_wrap();
        for (i, tool) in [
            Terminal::Auto,
            Terminal::Pwsh,
            Terminal::WindowsPowerShell,
            Terminal::Cmd,
            Terminal::Wt,
            Terminal::GitBash,
        ]
        .into_iter()
        .enumerate()
        {
            choices = choices.child(
                button(("terminal-choice", i), "", tool.label(), p)
                    .when(current.as_ref() == Ok(&tool), |el| {
                        el.bg(p.selected).text_color(p.accent)
                    })
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.select_terminal(tool.clone(), cx)),
                    ),
            );
        }
        body = body.child(choices).child(
            button("choose-terminal", "folder", "选择自定义终端…", p)
                .on_click(cx.listener(|this, _, _, cx| this.choose_executable(cx))),
        );
        match current {
            Ok(Terminal::Custom(path)) => {
                body = body.child(div().text_color(p.accent).child(path.display().to_string()))
            }
            Err(error) => body = body.child(div().text_color(p.danger).child(error)),
            _ => {}
        }
        body.when(!self.message.is_empty(), |el| {
            el.child(div().text_color(p.danger).child(self.message.clone()))
        })
        .child(row().justify_end().child(
            button("terminal-back", "", "返回设置", p).on_click(cx.listener(|this, _, _, cx| {
                this.panel = Panel::Settings(SettingsPage::General);
                cx.notify();
            })),
        ))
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
