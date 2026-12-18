//! Sidebar popups operate on the shortcut that was clicked. File selection
//! in either pane is unrelated, even while keyboard shortcuts are pressed.
use super::*;
use gpui::{
    Focusable, WeakEntity,
    component::menu::{PopupMenu, PopupMenuItem},
};

type Owner = WeakEntity<Files>;

fn track(
    owner: &Owner,
    key: &str,
    menu: &PopupMenu,
    cx: &mut Context<PopupMenu>,
) -> Option<Entity<Files>> {
    let view = owner.upgrade()?;
    let focus = menu.focus_handle(cx).downgrade();
    view.update(cx, |view, cx| {
        view.sidebar_popup = Some((key.to_owned(), focus));
        cx.notify();
    });
    Some(view)
}

fn item(
    owner: &Owner,
    label: impl Into<gpui::SharedString>,
    run: impl Fn(&mut Files, &mut Window, &mut Context<Files>) + 'static,
) -> PopupMenuItem {
    let owner = owner.clone();
    PopupMenuItem::new(label).on_click(move |_, w, cx| {
        let _ = owner.update(cx, |view, cx| {
            if view.explorer_visible() {
                view.dismiss(w, cx);
            }
            if matches!(view.panel, Panel::None) {
                run(view, w, cx);
                cx.notify();
            }
        });
    })
}

fn settings(owner: &Owner, section: &str) -> PopupMenuItem {
    let section = section.to_owned();
    item(owner, "侧栏设置…", move |v, w, cx| {
        v.sidebar_tab = section.clone();
        v.act(Action::ManageSidebar, w, cx);
    })
}

fn hide(owner: &Owner, key: &str, label: &'static str) -> PopupMenuItem {
    let key = key.to_owned();
    item(owner, label, move |v, _, cx| {
        v.change_sidebar(cx, |p| {
            if p.sidebar.visible(&key) {
                p.sidebar.toggle_visible(&key);
            }
        });
        v.message = "已隐藏，可在「设置」的「侧栏」页恢复".into();
    })
}

fn folder_actions(owner: &Owner, path: &Path, menu: PopupMenu) -> PopupMenu {
    let tab = path.to_owned();
    let other = tab.clone();
    let reveal = tab.clone();
    let copy = tab.clone();
    menu.item(item(owner, "在新标签页中打开", move |v, _, _| {
        let side = v.browser.active_pane;
        v.navigate(side, |b| b.new_tab(side, tab.clone()));
    }))
    .item(item(owner, "在另一栏中打开", move |v, w, cx| {
        if !v.browser.split {
            v.act(Action::Split, w, cx);
        }
        let side = 1 - v.browser.active_pane;
        v.navigate(side, |b| b.go(side, other.clone()));
    }))
    .item(item(
        owner,
        if cfg!(windows) {
            "在资源管理器中显示"
        } else {
            "在访达中显示"
        },
        move |_, _, cx| cx.reveal_path(&reveal),
    ))
    .item(item(owner, "复制路径", move |v, _, cx| {
        if let Some(text) = copy.to_str() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
            v.message = "已复制文件夹路径".into();
        } else {
            v.message = "路径包含剪贴板不支持的字符".into();
        }
    }))
}

pub(super) fn link_menu(
    owner: &Owner,
    link: &Link,
    mut menu: PopupMenu,
    w: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(view) = track(owner, &link.key, &menu, cx) else {
        return menu;
    };
    let app = view.read(cx).shared.clone();
    let app = app.borrow();
    let profile = &app.profile;
    let section = link.section();
    menu = menu
        .min_w(px(206.))
        .max_h(w.viewport_size().height - px(30.))
        .scrollable(true)
        .accessibility_label(link.title.clone());
    if let Action::Go(path) = &link.action {
        menu = folder_actions(owner, path, menu).separator();
        if link.space.is_some() || link.icon == "hard-drive" {
            for (label, section) in [
                ("目录分析", analysis::Section::Children),
                ("智能诊断", analysis::Section::Diagnosis),
            ] {
                let root = path.clone();
                menu = menu.item(item(owner, label, move |v, w, cx| {
                    v.act(Action::Analyze(root.clone(), section), w, cx);
                }));
            }
            menu = menu.separator();
        }
    }
    if link.depth > 0
        && let Action::Go(path) = &link.action
    {
        let folder = path.clone();
        let target = path.clone();
        return menu
            .item(item(owner, "新建文件夹…", move |v, w, cx| {
                v.act(Action::Edit(Edit::FolderAt(folder.clone())), w, cx)
            }))
            .item(
                item(
                    owner,
                    platform_label("添加到个人收藏", "固定到快速访问"),
                    move |v, _, cx| v.add_bookmarks("common", [target.clone()], cx),
                )
                .disabled(profile.has_bookmark(path)),
            );
    }
    let Some(path) = link.bookmark() else {
        if !matches!(link.action, Action::Go(_)) {
            let action = link.action.clone();
            menu = menu
                .item(item(owner, link.title.clone(), move |v, w, cx| {
                    v.act(action.clone(), w, cx)
                }))
                .separator();
        }
        #[cfg(target_os = "macos")]
        if let Some(target) = link.eject.clone() {
            menu = menu
                .item(
                    item(owner, "推出", move |v, _, cx| {
                        v.eject_volume(target.clone(), cx)
                    })
                    .disabled(app.system.ejecting.is_some()),
                )
                .separator();
        }
        if let Some(path) = link.folder_path() {
            menu = menu.item(new_folder(owner, path));
        }
        if link.computer() {
            return menu
                .item(hide(owner, section, "隐藏此电脑"))
                .item(settings(owner, section));
        }
        return menu
            .item(hide(owner, &link.visibility_key(), "从侧栏隐藏"))
            .item(settings(owner, section));
    };
    let groups = profile.sidebar.groups.clone();
    let current = profile.sidebar.group_of(path).to_owned();
    let publish = app.system.active(profile) && !profile.is_pinned(path);
    let dest = path.to_owned();
    let parent = owner.clone();
    menu = menu.submenu("移动到分组", w, cx, move |mut sub, w, _| {
        sub = sub
            .min_w(px(176.))
            .max_w(px(320.))
            .max_h(w.viewport_size().height - px(36.))
            .scrollable(true);
        for group in &groups {
            let id = group.id.clone();
            let selected = id == current;
            let path = dest.clone();
            let label = if id == "common" && !selected && publish {
                format!("{}（同步到{}）", group.name, crate::favorites::SOURCE)
            } else {
                group.name.clone()
            };
            sub = sub.item(
                item(&parent, label, move |v, _, cx| {
                    v.move_bookmark(&path, &id, cx)
                })
                .checked(selected)
                .disabled(selected),
            );
        }
        let path = dest.clone();
        sub.separator()
            .item(item(&parent, "新建分组…", move |v, w, cx| {
                v.act(
                    Action::Edit(Edit::SidebarGroup(None, GroupOrigin::Move(path.clone()))),
                    w,
                    cx,
                )
            }))
    });
    for (label, up) in [("上移", true), ("下移", false)] {
        let enabled = profile.neighbor_bookmark(path, up).is_some();
        let source = path.to_owned();
        menu = menu.item(
            item(owner, label, move |v, _, cx| {
                let target = v
                    .shared
                    .borrow()
                    .profile
                    .neighbor_bookmark(&source, up)
                    .map(Path::to_owned);
                if let Some(target) = target {
                    v.reorder_favorite(&source, &target, cx);
                }
            })
            .disabled(!enabled),
        );
    }
    let hidden = path.to_owned();
    let remove = path.to_owned();
    let removal = Removal::for_path(&app, path);
    let label = if removal == Removal::Unpin && !profile.sidebar.sync_explained {
        format!("{}…", removal.label())
    } else {
        removal.label().to_owned()
    };
    menu.separator()
        .item(item(owner, "仅在 Filepace 中隐藏", move |v, _, cx| {
            v.change_sidebar(cx, |p| {
                if p.has_bookmark(&hidden) && p.sidebar.favorite_visible(&hidden) {
                    p.sidebar.toggle_favorite(&hidden);
                }
            });
            v.message = "已隐藏收藏，可在「设置」的「侧栏」页恢复".into();
        }))
        .item(item(owner, label, move |v, _, cx| {
            v.remove_favorite(&remove, removal, cx)
        }))
        .separator()
        .item(settings(owner, section))
        .item(new_folder(owner, path))
}

fn new_folder(owner: &Owner, path: &Path) -> PopupMenuItem {
    let target = path.to_owned();
    item(owner, "新建文件夹…", move |v, w, cx| {
        v.act(Action::Edit(Edit::FolderAt(target.clone())), w, cx)
    })
}

pub(super) fn section_menu(
    owner: &Owner,
    section: &str,
    bookmarks: bool,
    mut menu: PopupMenu,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(view) = track(owner, section, &menu, cx) else {
        return menu;
    };
    let view = view.read(cx);
    let app = view.shared.borrow();
    let prefs = &app.profile.sidebar;
    let custom = bookmarks && section != "common";
    menu = menu.min_w(px(204.));
    if bookmarks {
        let path = view.browser.tab(view.browser.active_pane).path.clone();
        let saved = app.profile.has_bookmark(&path);
        if !saved || prefs.group_of(&path) != section || !prefs.favorite_visible(&path) {
            let id = section.to_owned();
            menu = menu.item(item(
                owner,
                if saved {
                    "将当前收藏移到此组"
                } else {
                    "收藏当前目录到此组"
                },
                move |v, _, cx| v.add_bookmarks(&id, [path.clone()], cx),
            ));
        }
        menu = menu.item(item(owner, "新建分组…", |v, w, cx| {
            v.act(
                Action::Edit(Edit::SidebarGroup(None, GroupOrigin::Sidebar)),
                w,
                cx,
            )
        }));
    }
    if custom {
        let id = section.to_owned();
        menu = menu
            .item(item(owner, "重命名分组…", move |v, w, cx| {
                v.act(
                    Action::Edit(Edit::SidebarGroup(Some(id.clone()), GroupOrigin::Sidebar)),
                    w,
                    cx,
                );
            }))
            .separator();
    } else if section == "common" && app.system.active(&app.profile) && prefs.local_order {
        menu = menu.item(item(
            owner,
            format!("跟随{}排序", crate::favorites::SOURCE),
            |v, _, cx| v.follow_system_order(cx),
        ));
    }
    let list = sections(&app, &view.tag_names);
    let order: Vec<_> = list.iter().map(|s| s.id.clone()).collect();
    if let Some(index) = order.iter().position(|s| s == section) {
        for (label, up, enabled) in [
            ("上移分组", true, index > 0),
            ("下移分组", false, index + 2 < order.len()),
        ] {
            let id = section.to_owned();
            let order = order.clone();
            menu = menu.item(
                item(owner, label, move |v, _, cx| {
                    v.change_sidebar(cx, |p| p.sidebar.reorder_sections(order.clone(), &id, up))
                })
                .disabled(!enabled),
            );
        }
    }
    let id = section.to_owned();
    menu = menu
        .separator()
        .item(item(
            owner,
            if prefs.collapsed(section) {
                "展开分组"
            } else {
                "收起分组"
            },
            move |v, _, cx| v.collapse_section(&id, cx),
        ))
        .item(hide(owner, section, "隐藏分组"))
        .item(settings(owner, section));
    if custom {
        let id = section.to_owned();
        menu = menu.separator().item(
            item(owner, "删除分组…", move |v, w, cx| {
                v.panel = Panel::RemoveGroup {
                    id: id.clone(),
                    manage: false,
                };
                v.dialog_focus.focus(w, cx);
            })
            .danger(),
        );
    }
    if prefs.tree_enabled
        && let Some(s) = list.iter().find(|s| s.id == section)
    {
        let roots: Vec<_> = s
            .links
            .iter()
            .filter(|l| l.visible(&app.profile))
            .filter_map(|l| l.tree_path().map(Path::to_owned))
            .collect();
        if !roots.is_empty() {
            menu = menu.separator();
            for (label, open) in [("展开本组文件夹", true), ("收起全部子目录", false)]
            {
                let roots = roots.clone();
                let id = s.id.clone();
                menu = menu.item(item(owner, label, move |v, _, cx| {
                    v.expand_roots(&roots, &id, open, cx)
                }));
            }
        }
    }
    menu
}
