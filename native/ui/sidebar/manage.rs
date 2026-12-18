use super::*;
use crate::ui::panels::button;

impl Files {
    pub(in crate::ui) fn exit_group_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let manage = matches!(
            &self.panel,
            Panel::Editor(Edit::SidebarGroup(_, GroupOrigin::Settings))
                | Panel::RemoveGroup { manage: true, .. }
                | Panel::SystemFavorite { manage: true, .. }
                | Panel::ChooseGroup(_)
        );
        self.dismiss(w, cx);
        if manage {
            self.show_settings(SettingsPage::Sidebar, w, cx);
        }
    }

    pub(in crate::ui) fn submit_group(
        &mut self,
        id: Option<&str>,
        origin: &GroupOrigin,
        value: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = {
            let mut app = self.shared.borrow_mut();
            let profile = &mut app.profile;
            match origin {
                GroupOrigin::Move(path) if !profile.has_bookmark(path) => {
                    Err("此收藏已被移除".into())
                }
                GroupOrigin::Move(path) => profile.sidebar.add_group(value).and_then(|id| {
                    profile.sidebar.assign(path, &id)?;
                    Ok(id)
                }),
                _ => match id {
                    Some(id) => profile
                        .sidebar
                        .rename_group(id, value)
                        .map(|()| id.to_owned()),
                    None => profile.sidebar.add_group(value),
                },
            }
            .inspect(|_| app.save())
        };
        match result {
            Ok(key) => {
                self.sidebar_tab = key;
                self.exit_group_editor(w, cx);
                cx.refresh_windows();
            }
            Err(error) => {
                self.sidebar_error = Some(error);
                cx.notify();
            }
        }
    }

    pub(super) fn choose_group(&mut self, path: &Path, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(w, cx);
        self.sidebar_tab = self.shared.borrow().profile.sidebar.group_of(path).into();
        self.panel = Panel::ChooseGroup(path.to_owned());
        self.dialog_focus.focus(w, cx);
    }

    pub(in crate::ui) fn group_picker(&self, path: &Path, cx: &Context<Self>) -> Div {
        let app = self.shared.borrow();
        let profile = &app.profile;
        let p = colors(cx);
        let mut body = col().p_3().gap_1().child(
            div()
                .truncate()
                .text_color(p.muted)
                .mb_1()
                .child(path.display().to_string()),
        );
        for (i, g) in profile.sidebar.groups.iter().enumerate() {
            let active = profile.sidebar.group_of(path) == g.id;
            let id = g.id.clone();
            let path = path.to_owned();
            body = body.child(
                button(
                    ("pick-group", i),
                    if active { "check" } else { "folder" },
                    "",
                    p,
                )
                .aria_label(g.name.clone())
                .justify_start()
                .child(div().min_w_0().truncate().child(g.name.clone()))
                .when(active, |el| el.bg(p.selected).text_color(p.accent))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.sidebar_tab = id.clone();
                    this.exit_group_editor(w, cx);
                    if !active {
                        this.move_bookmark(&path, &id, cx);
                    }
                })),
            );
        }
        body.child(
            row().justify_end().mt_2().child(
                button("group-back", "", "返回", p)
                    .on_click(cx.listener(|this, _, w, cx| this.exit_group_editor(w, cx))),
            ),
        )
    }

    pub(in crate::ui) fn remove_group_panel(&self, id: &str, cx: &Context<Self>) -> Div {
        let app = self.shared.borrow();
        let p = colors(cx);
        let mut body = col().p_4().gap_3();
        let groups = &app.profile.sidebar.groups;
        let Some(group) = groups.iter().find(|g| g.id == id && id != "common") else {
            return body.child("分组已不存在");
        };
        let synced = app.system.active(&app.profile);
        let mut restore = 0;
        let mut remove = 0;
        for f in app
            .profile
            .favorites
            .iter()
            .filter(|f| app.profile.sidebar.group_of(&f.path) == id)
        {
            if synced && !app.profile.is_pinned(&f.path) {
                remove += 1;
            } else {
                restore += 1;
            }
        }
        let id = id.to_owned();
        body = body.child(
            div()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("删除「{}」？", group.name)),
        );
        if restore > 0 {
            body = body.child(format!("{restore} 条收藏将移回「{}」。", groups[0].name));
        }
        if remove > 0 {
            body = body.child(format!("{remove} 条仅在 Filepace 保存的收藏将被移除。"));
        }
        if restore + remove > 0 {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("原文件夹和系统收藏都将保留。"),
            );
        }
        body.child(
            row()
                .justify_end()
                .gap_2()
                .child(
                    button("cancel-remove", "", "取消", p)
                        .test_support()
                        .on_click(cx.listener(|this, _, w, cx| this.exit_group_editor(w, cx))),
                )
                .child(
                    button("confirm-remove", "trash", "删除分组", p)
                        .test_support()
                        .text_color(p.danger)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.change_sidebar(cx, |profile| {
                                let _ = profile.delete_custom_group(&id, synced);
                            });
                            this.sidebar_tab = "common".into();
                            this.exit_group_editor(w, cx);
                        })),
                ),
        )
    }

    pub(in crate::ui) fn sidebar_preferences(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let app = self.shared.borrow();
        let profile = &app.profile;
        let prefs = &profile.sidebar;
        let sections = sections(&app, &self.tag_names);
        let current = sections
            .iter()
            .find(|s| s.id == self.sidebar_tab)
            .unwrap_or(&sections[0]);
        let mut left = col()
            .id("sections")
            .w(px(180.))
            .h_full()
            .flex_shrink_0()
            .p_2()
            .overflow_y_scroll()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.line);
        for s in &sections {
            if matches!(s.id.as_str(), "icloud" | "locations" | "tags") {
                left = left.child(div().h(px(1.)).flex_shrink_0().bg(p.line).mx_1().my_2());
            }
            let id = s.id.clone();
            let selected = current.id == id;
            left = left.child(
                button(format!("manage-{id}"), s.icon, "", p)
                    .aria_label(s.title.clone())
                    .aria_selected(selected)
                    .justify_start()
                    .h(px(33.))
                    .gap_2()
                    .when(selected, |el| el.bg(p.selected).text_color(p.accent))
                    .child(div().flex_1().min_w_0().truncate().child(s.title.clone()))
                    .when(!prefs.visible(&id), |el| {
                        el.child(icon("eye-off", 14., p.muted))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sidebar_tab = id.clone();
                        cx.notify();
                    }))
                    .test_support(),
            );
        }
        let mut heading = row().gap_1().flex_shrink_0().child(
            div()
                .flex_1()
                .truncate()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(current.title.clone()),
        );
        if !current.bookmarks || current.id == "common" {
            heading = heading.child(div().text_xs().text_color(p.muted).child("系统分组"));
        }
        if current.id != "footer" {
            let index = sections.iter().position(|s| s.id == current.id).unwrap();
            let order: Vec<_> = sections.iter().map(|s| s.id.clone()).collect();
            let arrow = |up: bool| {
                let id = current.id.clone();
                let order = order.clone();
                small_icon(
                    if up { "up-group" } else { "down-group" },
                    if up { "arrow-up" } else { "arrow-down" },
                    if up { "上移分组" } else { "下移分组" },
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_sidebar(cx, |p| p.sidebar.reorder_sections(order.clone(), &id, up))
                }))
            };
            heading = heading
                .when(index > 0, |el| el.child(arrow(true)))
                .when(index + 2 < sections.len(), |el| el.child(arrow(false)));
        }
        if current.bookmarks && current.id != "common" {
            let id = current.id.clone();
            heading = heading
                .child(
                    small_icon("rename-group", "pencil", "重命名分组", p).on_click(cx.listener(
                        move |this, _, w, cx| {
                            this.act(
                                Action::Edit(Edit::SidebarGroup(
                                    Some(id.clone()),
                                    GroupOrigin::Settings,
                                )),
                                w,
                                cx,
                            );
                        },
                    )),
                )
                .map(|el| {
                    let id = current.id.clone();
                    el.child(small_icon("remove-group", "trash", "删除分组", p).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.panel = Panel::RemoveGroup {
                                id: id.clone(),
                                manage: true,
                            };
                            cx.notify();
                        }),
                    ))
                });
        }
        let shown = prefs.visible(&current.id);
        let key = current.id.clone();
        let mut options = row().justify_between().flex_shrink_0().gap_2().child(
            checkbox("show-section", "在侧栏中显示", shown, p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_sidebar(cx, |p| p.sidebar.toggle_visible(&key))
                }))
                .test_support(),
        );
        if current.id == "tags" {
            options = options.child(
                checkbox(
                    "tag-badges",
                    "文件名旁显示色点",
                    prefs.visible("badges:tags"),
                    p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.change_sidebar(cx, |p| p.sidebar.toggle_visible("badges:tags"))
                })),
            );
        }
        if current.bookmarks {
            let id = current.id.clone();
            let path = self.browser.tab(self.browser.active_pane).path.clone();
            let saved = profile.has_bookmark(&path);
            if !saved || prefs.group_of(&path) != id || !prefs.favorite_visible(&path) {
                options = options.child(
                    button(
                        "add-current",
                        "plus",
                        if saved {
                            "将当前收藏移到此组"
                        } else {
                            "添加当前目录"
                        },
                        p,
                    )
                    .text_color(p.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.add_bookmarks(&id, [path.clone()], cx)
                    })),
                );
            }
        }
        let syncing = app.system.active(profile);
        let sync_row = if current.id == "common" && app.system.available {
            let label = if cfg!(windows) {
                "与快速访问双向同步"
            } else {
                "与访达双向同步"
            };
            Some(
                row()
                    .justify_between()
                    .flex_shrink_0()
                    .child(
                        checkbox("sync-favorites", label, syncing, p)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let mut app = this.shared.borrow_mut();
                                if app.system.writing() {
                                    return;
                                }
                                let enabled = !app.profile.sidebar.sync_favorites;
                                app.profile.sidebar.sync_favorites = enabled;
                                app.profile.sidebar.sync_explained = false;
                                app.system.error = None;
                                if !enabled {
                                    app.profile.sidebar.pinned.clear();
                                }
                                app.system.refresh();
                                app.save();
                                drop(app);
                                crate::favorites::poll(&this.shared, cx);
                                cx.refresh_windows();
                            }))
                            .test_support(),
                    )
                    .when(syncing && prefs.local_order, |el| {
                        el.child(
                            button(
                                "system-order",
                                "rotate-ccw",
                                if cfg!(windows) {
                                    "跟随快速访问排序"
                                } else {
                                    "跟随访达排序"
                                },
                                p,
                            )
                            .text_color(p.accent)
                            .on_click(cx.listener(|this, _, _, cx| this.follow_system_order(cx)))
                            .test_support(),
                        )
                    })
                    .when(syncing, |row| {
                        row.child(
                            small_icon("refresh-favorites", "refresh-cw", "重新同步", p).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.shared.borrow_mut().system.refresh();
                                    crate::favorites::poll(&this.shared, cx);
                                }),
                            ),
                        )
                    }),
            )
        } else {
            None
        };
        let mut items = col()
            .id(format!("options-{}", current.id))
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .gap_1();
        for (i, link) in current.links.iter().enumerate() {
            if link.computer() && link.enabled(profile) {
                continue;
            }
            let key = link.visibility_key().into_owned();
            let path = link.bookmark().map(Path::to_owned);
            let visible = link.enabled(profile);
            let mut line = row()
                .gap_2()
                .rounded_md()
                .px_1()
                .flex_shrink_0()
                .hover(move |s| s.bg(p.sidebar));
            let mut title = col()
                .flex_1()
                .gap(px(2.))
                .child(div().truncate().child(link.title.clone()));
            if let Action::Go(pth) = &link.action {
                title = title.child(
                    div()
                        .truncate()
                        .text_ellipsis_middle()
                        .text_xs()
                        .text_color(p.muted)
                        .child(pth.display().to_string()),
                );
            }
            let bookmark = path.clone();
            line = line.child(
                row()
                    .id(("toggle-link", i))
                    .role(Role::Button)
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |s| s.border_1().border_color(p.accent))
                    .aria_label(link.title.clone())
                    .aria_selected(visible)
                    .h(px(if matches!(link.action, Action::Go(_)) {
                        46.
                    } else {
                        32.
                    }))
                    .cursor_pointer()
                    .min_w_0()
                    .flex_1()
                    .gap_3()
                    .child(check(visible, p))
                    .child(link.symbol(p, false))
                    .child(title)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_sidebar(cx, |profile| {
                            if let Some(path) = &bookmark {
                                if profile.has_bookmark(path) {
                                    profile.sidebar.toggle_favorite(path);
                                }
                            } else {
                                profile.sidebar.toggle_visible(&key);
                            }
                        });
                    }))
                    .test_support(),
            );
            if let Some(path) = path {
                let target = path.clone();
                let removal = Removal::for_path(&app, &path);
                line = line
                    .child(
                        small_icon(format!("move-fav-{i}"), "folder-input", "移动到分组", p)
                            .on_click(
                                cx.listener(move |this, _, w, cx| {
                                    this.choose_group(&target, w, cx)
                                }),
                            ),
                    )
                    .child(
                        small_icon(format!("forget-fav-{i}"), "star-off", removal.label(), p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_favorite(&path, removal, cx)
                            }))
                            .test_support(),
                    );
            }
            items = items.child(line);
        }
        if current.links.is_empty() {
            items = items.child(
                col()
                    .items_center()
                    .pt_8()
                    .gap_2()
                    .text_color(p.muted)
                    .child(icon("folder-open", 25., p.muted))
                    .child(if current.bookmarks {
                        "将文件夹拖到分组，或在这里添加当前目录"
                    } else {
                        "暂无可用项目"
                    }),
            );
        }
        let hint = match current.id.as_str() {
            _ if !shown => "这个分组已隐藏。勾选「在侧栏中显示」即可恢复。",
            "common" if syncing => app
                .system
                .error
                .as_deref()
                .unwrap_or("增删收藏会同步到系统。取消勾选只在 Filepace 中隐藏。"),
            "explorer" => "主页在 Filepace 中打开，图库由资源管理器打开。",
            "cloud" => "显示系统可用的同步目录。已在快速访问中显示的目录会省略。",
            "network" => "在资源管理器中浏览网络和已安装的 Linux 发行版。",
            "icloud" => "文稿和桌面开启 iCloud 同步后会在这里显示。「共享」在访达中打开。",
            "locations" if current.links.first().is_some_and(Link::computer) => app
                .system
                .locations_error
                .as_deref()
                .unwrap_or("点击「此电脑」查看磁盘，点击箭头展开或收起驱动器。"),
            "locations" => app
                .system
                .locations_error
                .as_deref()
                .unwrap_or("跟随系统显示可用位置。已在收藏中显示的位置会省略。"),
            "tags" => "点击标签查找文件，拖放到标签上即可为文件添加标签。",
            "tools" => "所有工具都可以从顶部「更多操作」打开。",
            "footer" => "即使隐藏设置，也可以从顶部「更多操作」重新打开。",
            _ if current.bookmarks => "取消勾选只会隐藏收藏，文件夹会保留在原处。",
            _ => "勾选需要在侧栏显示的项目。",
        };
        let right = col()
            .h_full()
            .flex_1()
            .p_4()
            .gap_2()
            .child(heading)
            .when(current.id == "common", |el| {
                el.child(
                    row()
                        .gap_3()
                        .flex_shrink_0()
                        .flex_wrap()
                        .child(
                            checkbox(
                                "sidebar-tree",
                                platform_label("显示目录树", "显示目录树（快速访问除外）"),
                                prefs.tree_enabled,
                                p,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.change_sidebar(cx, |p| {
                                    p.sidebar.tree_enabled = !p.sidebar.tree_enabled
                                })
                            }))
                            .test_support(),
                        )
                        .when(prefs.tree_enabled, |row| {
                            row.child(
                                checkbox("sidebar-follow", "跟随当前目录", prefs.follow_folder, p)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.change_sidebar(cx, |p| {
                                            p.sidebar.follow_folder = !p.sidebar.follow_folder
                                        })
                                    }))
                                    .test_support(),
                            )
                        }),
                )
            })
            .child(options)
            .when_some(sync_row, |el, row| el.child(row))
            .child(div().h(px(1.)).bg(p.line).flex_shrink_0())
            .child(items)
            .child(
                div()
                    .text_xs()
                    .text_color(if shown { p.muted } else { p.accent })
                    .child(hint.to_owned()),
            );
        row().items_start().size_full().child(left).child(right)
    }
}

fn check(on: bool, p: Palette) -> Div {
    row()
        .size(px(16.))
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .flex_shrink_0()
        .border_color(if on { p.accent } else { p.muted })
        .when(on, |el| {
            el.bg(p.accent).child(icon("check", 13., p.surface))
        })
}
fn checkbox(id: &'static str, label: &'static str, on: bool, p: Palette) -> Stateful<Div> {
    row()
        .id(id)
        .role(Role::Button)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.border_1().border_color(p.accent))
        .aria_label(label)
        .aria_selected(on)
        .h(px(30.))
        .cursor_pointer()
        .gap_2()
        .child(check(on, p))
        .child(label)
}
