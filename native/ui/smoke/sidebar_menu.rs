//! Exercise the actual popup dispatch and drops against isolated bookmarks.
use super::*;

fn popup_open(w: &Window) -> bool {
    w.context_stack().iter().any(|c| c.contains("PopupMenu"))
}

fn popup(
    handle: AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
    target: impl Into<gpui::ElementId>,
    action: impl FnOnce(&mut Window, &mut App),
) {
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(!popup_open(w));
            w.right_click(target, cx);
        })
        .unwrap();
    // ContextMenuExt builds the popup at the end of pointer dispatch.
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(popup_open(w));
            action(w, cx);
        })
        .unwrap();
}

fn click(w: &mut Window, item: usize, cx: &mut App) {
    w.within("popup-menu").click(item, cx);
}

pub(super) fn check(handle: AnyWindowHandle, view: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    let (before, home, selected, group) = view.update(cx, |v, cx| {
        let mut app = v.shared.borrow_mut();
        let old = app.profile.clone();
        let tab = v.browser.tab(0);
        for name in ["品牌设计", "摄影作品"] {
            let path = tab.path.join(name);
            app.profile
                .sidebar
                .pinned
                .insert(profile::bookmark_key(&path).into_owned());
            app.profile.favorites.push(profile::Favorite {
                name: name.into(),
                path,
            });
        }
        let id = app.profile.sidebar.add_group("设计项目").unwrap();
        app.profile.sidebar.add_group("旅行计划").unwrap();
        cx.notify();
        (old, tab.path.clone(), tab.selected.clone(), id)
    });
    let first = "sidebar-link-common:0";
    let second = "sidebar-link-common:1";
    let brand = home.join("品牌设计");
    let saved = |cx: &App| profile::Profile::load(&view.read(cx).shared.borrow().dir).unwrap();
    popup(handle, cx, second, |w, cx| {
        assert_eq!(view.read(cx).sidebar_popup_target(w, cx), Some("common:1"));
        capture("sidebar-menu.png", w, cx);
        key("delete", w, cx);
        key("space", w, cx);
        assert!(matches!(view.read(cx).panel, Panel::None));
        key("escape", w, cx);
    });
    // The keyboard selection belongs to the menu, not the file list.
    popup(handle, cx, second, |w, cx| {
        key("down", w, cx);
        key("enter", w, cx);
    });
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).browser.tab(0).path, brand);
            view.update(cx, |v, cx| v.act(Action::CloseTab(1), w, cx));
            assert_eq!(view.read(cx).browser.tab(0).selected, selected);
        })
        .unwrap();
    popup(handle, cx, second, |w, cx| click(w, 1, cx));
    handle
        .update(cx, |_, w, cx| {
            let browser = &view.read(cx).browser;
            assert!(browser.split);
            assert_eq!(browser.tab(1).path, brand);
            assert_eq!(browser.tab(0).selected, selected);
            view.update(cx, |v, cx| v.act(Action::CloseTab(0), w, cx));
            assert!(!view.read(cx).browser.split);
        })
        .unwrap();
    popup(handle, cx, second, |w, cx| click(w, 6, cx));
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(saved(cx).favorites[0].path, brand);
            assert!(saved(cx).sidebar.local_order);
            draw(w, cx);
            w.drag_to(first, second, cx);
            assert_eq!(saved(cx).favorites[0].path, home);
        })
        .unwrap();
    popup(handle, cx, second, |w, cx| {
        click(w, 10, cx);
        assert!(
            matches!(&view.read(cx).panel,Panel::SystemFavorite{entries,pin:false,..} if entries.len()==1 && entries[0].path==brand)
        );
    });
    handle
        .update(cx, |_, w, cx| {
            capture("sidebar-system.png", w, cx);
            w.click("stop-favorite", cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
            assert!(!view.read(cx).shared.borrow().system.writing());
        })
        .unwrap();
    // Simulate another window moving the pin during confirmation.
    popup(handle, cx, second, |w, cx| click(w, 10, cx));
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.change_sidebar(cx, |p| p.sidebar.assign(&brand, &group).unwrap())
            });
            draw(w, cx);
            w.click("allow-favorite", cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
            assert!(!view.read(cx).shared.borrow().system.writing());
            assert!(!view.read(cx).shared.borrow().profile.sidebar.sync_explained);
            assert_eq!(saved(cx).sidebar.group_of(&brand), group);
            view.update(cx, |v, cx| {
                v.change_sidebar(cx, |p| p.sidebar.assign(&brand, "common").unwrap());
                v.message.clear();
            });
        })
        .unwrap();
    popup(handle, cx, second, |w, cx| {
        w.within("popup-menu").hover(5usize, cx);
        capture("sidebar-move.png", w, cx);
        w.within("submenu").click(1usize, cx);
        assert_eq!(saved(cx).sidebar.group_of(&brand), group);
    });
    // Returning a grouped Finder favorite never unpins it.
    popup(handle, cx, format!("sidebar-link-{group}:1"), |w, cx| {
        capture("sidebar-grouped.png", w, cx);
        click(w, 10, cx);
        assert_eq!(saved(cx).sidebar.group_of(&brand), "common");
        assert!(saved(cx).is_pinned(&brand));
    });
    popup(handle, cx, second, |w, cx| click(w, 9, cx));
    popup(handle, cx, first, |w, cx| click(w, 12, cx));
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).sidebar_tab, "common");
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::Sidebar)
            ));
            assert!(!saved(cx).sidebar.favorite_visible(&brand));
            capture("sidebar-restore.png", w, cx);
            let index = if cfg!(target_os = "macos") {
                2usize
            } else {
                1usize
            };
            w.click(("toggle-link", index), cx);
            assert!(saved(cx).sidebar.favorite_visible(&brand));
            w.click("system-order", cx);
            assert!(!saved(cx).sidebar.local_order);
            w.click(format!("forget-fav-{index}"), cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::SystemFavorite { manage: true, .. }
            ));
            key("escape", w, cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::Sidebar)
            ));
            w.click("done-settings", cx);
        })
        .unwrap();
    popup(handle, cx, second, |w, cx| {
        w.within("popup-menu").hover(5usize, cx);
        draw(w, cx);
        w.within("submenu").click(4usize, cx);
    });
    let created = handle
        .update(cx, |_, w, cx| {
            capture("sidebar-new-group.png", w, cx);
            view.update(cx, |v, cx| {
                let Panel::Editor(edit @ Edit::SidebarGroup(None, GroupOrigin::Move(path))) =
                    &v.panel
                else {
                    panic!("expected new group for shortcut")
                };
                assert_eq!(path, &brand);
                let edit = edit.clone();
                v.submit(edit.clone(), "设计项目".into(), w, cx);
                assert!(v.sidebar_error.is_some());
                v.submit(edit, "视觉资源".into(), w, cx);
                assert!(matches!(v.panel, Panel::None));
                v.sidebar_tab.clone()
            })
        })
        .unwrap();
    let heading = format!("disclose-{created}");
    popup(handle, cx, heading.clone(), |w, cx| {
        assert_eq!(saved(cx).sidebar.group_of(&brand), created);
        capture("sidebar-heading.png", w, cx);
        click(w, 4, cx);
        assert_eq!(saved(cx).sidebar.groups[2].id, created);
    });
    popup(handle, cx, heading.clone(), |w, cx| click(w, 2, cx));
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                let Panel::Editor(edit @ Edit::SidebarGroup(Some(id), GroupOrigin::Sidebar)) =
                    &v.panel
                else {
                    panic!("expected rename")
                };
                assert_eq!(id, &created);
                v.submit(edit.clone(), "拍摄资料".into(), w, cx);
                assert!(matches!(v.panel, Panel::None));
            });
            assert_eq!(saved(cx).sidebar.groups[2].name, "拍摄资料");
        })
        .unwrap();
    for confirm in [false, true] {
        popup(handle, cx, heading.clone(), |w, cx| click(w, 11, cx));
        handle
            .update(cx, |_, w, cx| {
                assert!(matches!(
                    view.read(cx).panel,
                    Panel::RemoveGroup { manage: false, .. }
                ));
                if !confirm {
                    capture("sidebar-delete-group.png", w, cx);
                } else {
                    draw(w, cx);
                }
                w.click(
                    if confirm {
                        "confirm-remove"
                    } else {
                        "cancel-remove"
                    },
                    cx,
                );
                assert!(matches!(view.read(cx).panel, Panel::None));
                assert_eq!(
                    saved(cx).sidebar.group_of(&brand),
                    if confirm { "common" } else { &created }
                );
            })
            .unwrap();
    }
    popup(handle, cx, "sidebar-link-tags:红色", |w, cx| {
        capture("sidebar-tag-menu.png", w, cx);
        click(w, 3, cx);
    });
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).sidebar_tab, "tags");
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::Sidebar)
            ));
            key("escape", w, cx);
        })
        .unwrap();
    popup(handle, cx, "sidebar-trash", |w, cx| click(w, 2, cx));
    let private = format!("sidebar-link-{group}:1");
    handle
        .update(cx, |_, w, cx| {
            assert!(!saved(cx).sidebar.visible("footer:trash"));
            view.update(cx, |v, cx| {
                v.message.clear();
                v.change_sidebar(cx, |p| {
                    p.sidebar
                        .pinned
                        .remove(profile::bookmark_key(&brand).as_ref());
                    p.sidebar.assign(&brand, &group).unwrap();
                });
            });
            // Missing the group when dropping should never publish a private shortcut.
            draw(w, cx);
            w.drag_to(private.clone(), "disclose-locations", cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
            assert_eq!(saved(cx).sidebar.group_of(&brand), group);
        })
        .unwrap();
    popup(handle, cx, private.clone(), |w, cx| {
        for _ in 0..5 {
            key("down", w, cx);
        }
        draw(w, cx);
        key("right", w, cx);
        draw(w, cx);
        assert_eq!(
            view.read(cx).sidebar_popup_target(w, cx),
            Some(format!("{group}:1").as_str())
        );
        key("space", w, cx);
        assert!(matches!(view.read(cx).panel, Panel::None));
        capture("sidebar-publish.png", w, cx);
        key("enter", w, cx);
    });
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::SystemFavorite { pin: true, .. }
            ));
            key("escape", w, cx);
            assert!(!view.read(cx).shared.borrow().system.writing());
            assert_eq!(saved(cx).sidebar.group_of(&brand), group);
        })
        .unwrap();
    popup(handle, cx, private, |w, cx| {
        capture("sidebar-local.png", w, cx);
        click(w, 10, cx);
        assert!(!saved(cx).has_bookmark(&brand));
    });
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(
                std::fs::read(brand.join("草稿.psd")).unwrap(),
                vec![0; 320000]
            );
            let v = view.read(cx);
            assert!(v.sidebar_popup_target(w, cx).is_none());
            assert_eq!(v.browser.tab(0).path, home);
            assert_eq!(v.browser.tab(0).selected, selected);
            assert!(!v.shared.borrow().system.writing());
            view.update(cx, |v, cx| {
                let mut app = v.shared.borrow_mut();
                app.profile = before;
                app.save();
                v.sidebar_tab = "common".into();
                v.message.clear();
                cx.notify();
            });
        })
        .unwrap();
}

pub(super) async fn disk(handle: AnyWindowHandle, view: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    use crate::favorites::{Location, VolumeSpace};
    let (root, path, selection) = view.update(cx, |v, cx| {
        let mut app = v.shared.borrow_mut();
        let root = app.dir.join("临时磁盘");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("example.txt"), b"disk").unwrap();
        app.system.locations.insert(
            0,
            Location::Volume {
                folder: profile::Favorite {
                    path: root.clone(),
                    name: "临时磁盘".into(),
                },
                space: VolumeSpace::new(2048, 512),
                #[cfg(target_os = "macos")]
                target: None,
            },
        );
        cx.notify();
        (
            root,
            v.browser.tab(0).path.clone(),
            v.browser.tab(0).selected.clone(),
        )
    });
    popup(
        handle,
        cx,
        format!("sidebar-link-locations:{}", root.display()),
        |w, cx| {
            capture("assistant-disk-menu.png", w, cx);
            click(w, 5, cx);
        },
    );
    wait_for!(cx, view, |v| !matches!(v.panel, Panel::Loading(..)));
    handle.update(cx,|_,w,cx| {
        let v = view.read(cx);
        assert!(matches!(&v.panel,Panel::Analysis(report,analysis::Section::Children) if report.bytes==4 && report.root==root));
        assert_eq!(v.browser.tab(0).path,path);
        assert_eq!(v.browser.tab(0).selected,selection);
        key("escape",w,cx);
        view.update(cx,|v,cx|{v.shared.borrow_mut().system.locations.remove(0);cx.notify();});
    }).unwrap();
}
