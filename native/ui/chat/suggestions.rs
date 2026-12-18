use super::*;

impl Files {
    pub(super) fn suggestions(&self, cx: &Context<Self>) -> Div {
        use local::Task;
        let p = colors(cx);
        let tab = self.browser.tab(self.browser.active_pane);
        let count = if self.detached() {
            0
        } else {
            tab.selected.len()
        };
        let root = self.chat_root();
        let folder = name(root).to_lowercase();
        let missing = self.chat.providers.get(self.chat.active).is_none() && !self.chat.scanning;
        let single = if count == 1 {
            self.browser.single_entry(self.browser.active_pane)
        } else {
            None
        };
        let mut body = col().gap_2().flex_shrink_0();
        if let Some(entry) = single {
            let (key, color) = file_icon(&entry.path, entry.is_dir, p);
            let mut kind =
                crate::file_kind::Kind::for_path(&entry.path, entry.is_dir).label(&entry.path);
            if !entry.is_dir {
                kind.push_str(&format!(" · {}", display_size(entry.size)));
            }
            body = body.child(
                row()
                    .gap_2()
                    .rounded_lg()
                    .p_2()
                    .bg(p.sidebar)
                    .child(icon(key, 23., color))
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .text_ellipsis_middle()
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .truncate()
                                    .child(format!("{kind} · 已选，未附上")),
                            ),
                    )
                    .child(
                        glyph("selection-info", "info", "显示所选项信息", p)
                            .on_click(cx.listener(|this, _, w, cx| this.act(Action::Info, w, cx))),
                    ),
            );
        } else {
            body = body.child(div().font_weight(FontWeight::SEMIBOLD).child(if count > 1 {
                format!("已选 {count} 项 · 尚未附上")
            } else {
                "可以直接问".to_owned()
            }));
        }
        let item = |id: &'static str, key: &str, label: &str, local: bool| {
            button(id, key, label, p)
                .justify_start()
                .h(px(36.))
                .px_2()
                .border_1()
                .border_color(p.line)
                .child(div().flex_1())
                .child(div().text_xs().text_color(p.muted).child(if local {
                    "本机"
                } else {
                    "AI 草稿"
                }))
                .test_support()
        };
        let query = |id, key, label: &'static str, task| {
            item(id, key, label, true).on_click(
                cx.listener(move |this, _, w, cx| this.run_local(task, label.into(), w, cx)),
            )
        };
        let operation = |id, key, label, command: Action| {
            item(id, key, label, true)
                .on_click(cx.listener(move |this, _, w, cx| this.act(command.clone(), w, cx)))
        };
        let idea = |id, label, task: Idea| {
            item(id, task.detail().0, label, false)
                .on_click(cx.listener(move |this, _, w, cx| this.start_idea(task, w, cx)))
        };
        if self.detached() {
            body = body
                .child(query(
                    "idea-size",
                    "folder",
                    "这个文件夹有多大？",
                    Task::Size,
                ))
                .child(query(
                    "idea-largest",
                    "list",
                    "哪几个文件最大？",
                    Task::Largest,
                ));
        } else if count >= 2 {
            body = body.child(operation(
                "idea-rename",
                "pencil",
                "批量改名与预览",
                Action::Rename,
            ));
            if missing && self.can_run(&Action::GroupSelection) {
                body = body.child(operation(
                    "idea-group",
                    "folder-plus",
                    "移入新文件夹…",
                    Action::GroupSelection,
                ));
            } else {
                body = body.child(idea("idea-organize", "按类型分组", Idea::Organize));
            }
            body = body
                .child(query("idea-zip", "file-archive", "打包为 ZIP…", Task::Zip))
                .child(idea("idea-rule", "让助手设计改名规则", Idea::Rename));
        } else if let Some(entry) = single {
            if entry.is_dir && !entry.is_link {
                body = body
                    .child(query(
                        "idea-selected",
                        "chart-pie",
                        "统计所选文件夹",
                        Task::SelectedFolder,
                    ))
                    .child(operation(
                        "idea-open",
                        "folder-open",
                        "在新标签页打开",
                        Action::FolderTab,
                    ));
            } else {
                body = body
                    .child(operation(
                        "idea-preview",
                        "eye",
                        "预览所选文件",
                        Action::Preview,
                    ))
                    .child(idea("idea-explain", "了解这种文件的用途", Idea::Explain));
            }
            body = body.child(query(
                "idea-disk",
                "hard-drive",
                "磁盘还剩多少空间？",
                Task::Capacity,
            ));
        } else if matches!(folder.as_str(), "downloads" | "下载") {
            body = body
                .child(query(
                    "idea-installers",
                    "package",
                    "查找应用与安装包",
                    Task::Installers,
                ))
                .child(query("idea-largest", "list", "找出大文件", Task::Largest))
                .child(query(
                    "idea-cleanup",
                    "chart-pie",
                    "这个文件夹怎么清理？",
                    Task::Cleanup,
                ))
                .child(idea("idea-organize", "整理下载文件", Idea::Organize));
        } else if matches!(
            folder.as_str(),
            "photos" | "pictures" | "dcim" | "照片" | "图片" | "相册"
        ) {
            body = body
                .child(operation(
                    "idea-duplicates",
                    "copy",
                    "查找重复文件",
                    Action::Duplicates,
                ))
                .child(
                    item("idea-date", "folder-tree", "按修改日期分组", false).on_click(
                        cx.listener(|this, _, w, cx| {
                            this.start_idea(Idea::Organize, w, cx);
                            if this.chat.attachment.is_some() {
                                this.chat.draft(
                                    "请按文件的修改年月分组，用 YYYY-MM 给出各组名称。",
                                    w,
                                    cx,
                                );
                            }
                        }),
                    ),
                )
                .child(
                    item("idea-images", "image", "选中图片以批量改名", true).on_click(cx.listener(
                        |this, _, _, cx| {
                            let side = this.browser.active_pane;
                            let rows = this
                                .browser
                                .entries(side)
                                .iter()
                                .enumerate()
                                .filter_map(|(i, e)| {
                                    (crate::file_kind::Kind::for_path(&e.path, e.is_dir)
                                        == crate::file_kind::Kind::Picture)
                                        .then_some(i)
                                })
                                .collect::<Vec<_>>();
                            if rows.len() < 2 {
                                this.chat.notice =
                                    Some("当前列表中可供批量改名的图片不足两张。".into());
                            } else {
                                this.browser.select_box(side, rows.into_iter(), false);
                                this.chat.notice = None;
                            }
                            cx.notify();
                        },
                    )),
                );
        } else {
            body = body
                .child(query(
                    "idea-disk",
                    "hard-drive",
                    "磁盘还剩多少空间？",
                    Task::Capacity,
                ))
                .child(query(
                    "idea-largest",
                    "list",
                    "哪几个文件最大？",
                    Task::Largest,
                ))
                .child(query(
                    "idea-cleanup",
                    "chart-pie",
                    "这个文件夹怎么清理？",
                    Task::Cleanup,
                ))
                .child(query(
                    "idea-today",
                    "clock",
                    "今天修改了哪些文件？",
                    Task::Today,
                ))
                .child(idea("idea-search", "自定义搜索条件", Idea::Search));
        }
        if missing {
            body = body.child(
                button("get-assistant", "settings", "配置助手以发送其他问题", p)
                    .text_xs()
                    .text_color(p.accent)
                    .on_click(cx.listener(|this, _, w, cx| this.open_assistants(w, cx))),
            );
        }
        body
    }

    pub(super) fn local_tools(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let path = self.chat_root().to_owned();
        let action = |id, glyph, label, command: Action| {
            button(id, glyph, label, p)
                .bg(p.sidebar)
                .justify_start()
                .flex_1()
                .on_click(cx.listener(move |this, _, w, cx| this.act(command.clone(), w, cx)))
                .test_support()
        };
        let mut tools = col()
            .flex_shrink_0()
            .gap_1()
            .text_xs()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("本机工具"))
            .child(
                row()
                    .gap_1()
                    .child(action(
                        "chat-usage",
                        "chart-pie",
                        "目录分析",
                        Action::Analyze(path.clone(), analysis::Section::Children),
                    ))
                    .child(action(
                        "chat-map",
                        "panels-top-left",
                        "矩形树图",
                        Action::Analyze(path.clone(), analysis::Section::Treemap),
                    )),
            )
            .child(
                row()
                    .gap_1()
                    .child(action(
                        "chat-diagnosis",
                        "hard-drive",
                        "智能诊断",
                        Action::Analyze(path.clone(), analysis::Section::Diagnosis),
                    ))
                    .when(!self.detached(), |el| {
                        el.child(action(
                            "chat-duplicates",
                            "copy",
                            "查找重复文件",
                            Action::Duplicates,
                        ))
                    }),
            );
        if !self.detached() {
            tools = tools.child(
                div()
                    .line_height(px(18.))
                    .text_color(p.muted)
                    .child("查重会在本机读取文件内容。"),
            );
        }
        tools
    }
}
