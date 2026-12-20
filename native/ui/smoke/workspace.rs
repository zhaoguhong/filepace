use super::*;

pub(super) fn references(handle: AnyWindowHandle, view: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    // Each text input or submit emits an event at the end of its update.
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.demo_connect_fixture();
                v.chat.visible = true;
                v.chat.focus(w, cx);
            });
            draw(w, cx);
            assert!(view.read(cx).chat.has_focus(w, cx));
            w.input("核对 @", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            capture("reference-first.png", w, cx);
            assert!(w.try_find(("mention", 0usize)).is_some());
            key("up", w, cx);
            capture("reference-last.png", w, cx);
            key("enter", w, cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            view.read(cx).check_reference("核对", Some(5), cx);
            view.update(cx, |v, cx| v.demo_reset(w, cx));
            draw(w, cx);
            w.input("保留草稿 @", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            key("down", w, cx);
            draw(w, cx);
            key("escape", w, cx);
            draw(w, cx);
            view.read(cx).check_reference("保留草稿 @", None, cx);
            assert!(view.read(cx).chat.has_focus(w, cx));
            view.update(cx, |v, cx| {
                v.demo_reset(w, cx);
                v.act(Action::Assistant, w, cx);
            });
        })
        .unwrap();
}

pub(super) async fn check(handle: AnyWindowHandle, view: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    let assistant_key = if cfg!(target_os = "macos") {
        "cmd-j"
    } else {
        "ctrl-j"
    };
    handle
        .update(cx, |_, window, cx| {
            assert_eq!(view.read(cx).browser.entries(0).len(), 13);
            draw(window, cx);
            window.click("folder-plus", cx);
            assert!(matches!(view.read(cx).panel, Panel::Editor(Edit::Folder)));
            key("escape", window, cx);
            draw(window, cx);
            assert!(window.try_find("eye").is_none());
            assert!(window.try_find("undo-2").is_none());
            assert!(window.try_find("pencil").is_none());
            assert!(window.try_find("new-menu").is_none());
            capture("toolbar-new.png", window, cx);
            window.click("file-plus", cx);
            assert!(matches!(view.read(cx).panel, Panel::Editor(Edit::File)));
            assert_eq!(
                view.read(cx).input.read(cx).value().as_ref(),
                "新建文件.txt"
            );
            key("escape", window, cx);
            key("down", window, cx);
            assert_eq!(view.read(cx).browser.tab(0).selected.len(), 1);
            view.update(cx, |this, _| {
                let mut app = this.shared.borrow_mut();
                app.system.available = true;
                app.profile
                    .sidebar
                    .pinned
                    .insert(profile::bookmark_key(&this.browser.tab(0).path).into_owned());
                use crate::favorites::{Location, VolumeSpace};
                #[cfg(target_os = "macos")]
                {
                    let volume = |path: &str, free| Location::Volume {
                        space: VolumeSpace::new(2 << 40, free),
                        folder: profile::Favorite {
                            name: "设计素材".into(),
                            path: app.dir.join(path),
                        },
                        target: Some(crate::favorites::eject::Target::fixture(app.dir.join(path))),
                    };
                    app.system.locations = vec![
                        Location::Computer("MacBook Pro".into()),
                        Location::Volume {
                            folder: profile::Favorite {
                                name: "Macintosh HD".into(),
                                path: "/".into(),
                            },
                            space: VolumeSpace::new(512 << 30, 128 << 30),
                            target: None,
                        },
                        volume("设计素材", 720 << 30),
                        volume("设计素材 1", 320 << 30),
                        Location::Network,
                    ];
                }
                #[cfg(windows)]
                {
                    app.system.locations = vec![Location::Volume {
                        space: VolumeSpace::new(512 << 30, 128 << 30),
                        folder: profile::Favorite {
                            name: "Windows (C:)".into(),
                            path: app.dir.clone(),
                        },
                    }];
                }
                let cloud = app.dir.join("Cloud");
                std::fs::create_dir_all(&cloud).unwrap();
                #[cfg(target_os = "macos")]
                {
                    let documents = cloud.join("Documents");
                    let desktop = cloud.join("Desktop");
                    std::fs::create_dir_all(&documents).unwrap();
                    std::fs::create_dir_all(&desktop).unwrap();
                    app.system.locations.insert(
                        0,
                        Location::ICloud {
                            root: cloud,
                            documents: Some(documents),
                            desktop: Some(desktop),
                        },
                    );
                }
                #[cfg(windows)]
                app.system.locations.insert(
                    0,
                    Location::Cloud(profile::Favorite {
                        name: "OneDrive".into(),
                        path: cloud,
                    }),
                );
                assert!(!app.profile.sidebar.visible("tools"));
            });
            capture("files.png", window, cx);
            #[cfg(target_os = "macos")]
            {
                for key in [
                    "common:recents",
                    "common:applications",
                    "common:downloads",
                    "common:home",
                    "icloud:drive",
                    "icloud:documents",
                    "icloud:desktop",
                    "icloud:shared",
                ] {
                    assert!(
                        window.try_find(format!("sidebar-link-{key}")).is_some(),
                        "{key}"
                    );
                }
                window.click("disclose-icloud", cx);
            }
            view.update(cx, |v, cx| {
                v.browser.demo_cloud(true);
                cx.notify();
            });
            capture("assistant-cloud.png", window, cx);
            view.update(cx, |v, cx| {
                v.browser.demo_cloud(false);
                cx.notify();
            });
        })
        .unwrap();
    super::appearance::check(handle, view, cx).await;
    sidebar_menu::disk(handle, view, cx).await;
    sidebar_menu::check(handle, view, cx);
    // The menu checks close a tab and start a new directory read. The old
    // rows can still be on screen, but they cannot be sent to an assistant.
    wait_for!(cx, view, |v| !v.browser.tab(0).loading);
    handle
        .update(cx, |_, window, cx| {
            view.update(cx, |this, cx| this.act(Action::Favorite, window, cx));
            assert!(matches!(
                &view.read(cx).panel,
                Panel::SystemFavorite { pin: false, .. }
            ));
            assert!(!view.read(cx).shared.borrow().system.writing());
            capture("sync-favorite.png", window, cx);
            window.click("stop-favorite", cx);
            assert!(!view.read(cx).shared.borrow().profile.sidebar.sync_explained);
            assert!(!view.read(cx).shared.borrow().system.writing());
            draw(window, cx);
            #[cfg(target_os = "macos")]
            {
                let folder = view.read(cx).shared.borrow().dir.join("设计素材 1");
                let current = view.read(cx).browser.tab(0).path.clone();
                window.click(format!("eject-locations:{}", folder.display()), cx);
                assert_eq!(view.read(cx).browser.tab(0).path, current);
                assert_eq!(
                    view.read(cx).shared.borrow().system.ejecting.as_ref(),
                    Some(&crate::favorites::eject::Target::fixture(folder))
                );
            }
            window.click("disclose-locations", cx);
            assert!(
                view.read(cx)
                    .shared
                    .borrow()
                    .profile
                    .sidebar
                    .collapsed("locations")
            );
            key(if cfg!(windows) { "ctrl-," } else { "cmd-," }, window, cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::General)
            ));
            capture("settings-general.png", window, cx);
            window.click("settings-assistants", cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::Assistants)
            ));
            draw(window, cx);
            let item = |id: &str| {
                (
                    "assistant-item",
                    crate::assistant::CATALOG
                        .iter()
                        .position(|p| p.id == id)
                        .unwrap(),
                )
            };
            window.click(item("qwen"), cx);
            window.click("assistant-hide", cx);
            assert!(
                view.read(cx)
                    .shared
                    .borrow()
                    .profile
                    .preferences
                    .assistants
                    .hidden
                    .contains("qwen")
            );
            window.click("assistant-hide", cx);
            assert!(
                view.read(cx)
                    .shared
                    .borrow()
                    .profile
                    .preferences
                    .assistants
                    .hidden
                    .is_empty()
            );
            view.update(cx, |this, cx| this.demo_assistant_settings(window, cx));
            capture("settings-assistants.png", window, cx);
            window.click("assistant-models", cx);
            window.click(("assistant-model", 1usize), cx);
            window.click(("assistant-effort", 2usize), cx);
            window.click("assistant-reset", cx);
            view.update(cx, |v, cx| v.demo_model_list(window, cx));
            draw(window, cx);
            window.click("assistant-models", cx);
            capture("assistant-deepseek.png", window, cx);
            window.click(("assistant-model", 1usize), cx);
            window.click(("assistant-effort", 1usize), cx);
            view.read(cx).demo_model_chosen(cx);
            capture("assistant-deepseek-chosen.png", window, cx);
            window.click("assistant-reset", cx);
            view.update(cx, |v, _| v.demo_antigravity_desktop());
            window.click(item("antigravity"), cx);
            draw(window, cx);
            window.click("agy-install", cx);
            capture("assistant-antigravity.png", window, cx);
            window.click("agy-back", cx);
            for (id, shot) in [
                ("zcode", "assistant-zcode.png"),
                ("custom-acp", "assistant-custom.png"),
            ] {
                let i = crate::assistant::CATALOG
                    .iter()
                    .position(|p| p.id == id)
                    .unwrap();
                window.click(("assistant-item", i), cx);
                capture(shot, window, cx);
            }
            window.click("settings-general", cx);
            window.click("label-thumbnails", cx);
            assert!(
                !view
                    .read(cx)
                    .shared
                    .borrow()
                    .profile
                    .preferences
                    .show_thumbnails
            );
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::General)
            ));
            window.click("label-thumbnails", cx);
            window.click("label-dark-mode", cx);
            assert!(Theme::global(cx).is_dark());
            window.click("label-side", cx);
            window.click("done-settings", cx);
            draw(window, cx);
            assert!(
                !view
                    .read(cx)
                    .shared
                    .borrow()
                    .profile
                    .preferences
                    .show_sidebar
            );
            key(if cfg!(windows) { "ctrl-," } else { "cmd-," }, window, cx);
            draw(window, cx);
            window.click("label-side", cx);
            assert!(
                view.read(cx)
                    .shared
                    .borrow()
                    .profile
                    .preferences
                    .show_sidebar
            );
            window.click("manage-sidebar", cx);
            capture("settings-dark.png", window, cx);
            window.click("settings-general", cx);
            window.click("label-dark-mode", cx);
            assert!(!Theme::global(cx).is_dark());
            window.click("settings-about", cx);
            capture("settings-about.png", window, cx);
            assert!(window.try_find("project-link").is_some());
            assert!(window.try_find("copy-project-link").is_some());
            let prefs = || view.read(cx).shared.borrow().profile.preferences.clone();
            assert!(prefs().auto_update && prefs().auto_download);
            window.click("toggle-auto-download", cx);
            draw(window, cx);
            assert!(
                !view
                    .read(cx)
                    .shared
                    .borrow()
                    .profile
                    .preferences
                    .auto_download
            );
            window.click("toggle-auto-download", cx);
            draw(window, cx);
            window.click("toggle-auto-update", cx);
            draw(window, cx);
            assert!(
                !view
                    .read(cx)
                    .shared
                    .borrow()
                    .profile
                    .preferences
                    .auto_update
            );
            window.click("toggle-auto-update", cx);
            draw(window, cx);
            window.click("license", cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::License)
            ));
            capture("settings-license.png", window, cx);
            key("end", window, cx);
            assert!(view.read(cx).preview_scroll.offset().y < px(0.));
            capture("settings-notice.png", window, cx);
            key("home", window, cx);
            assert_eq!(view.read(cx).preview_scroll.offset().y, px(0.));
            key("escape", window, cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::About)
            ));
            draw(window, cx);
            window.click("manage-sidebar", cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::Sidebar)
            ));
            window.click("settings-general", cx);
            window.click("done-settings", cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
            draw(window, cx);
            window.click("new-sidebar-group", cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Editor(Edit::SidebarGroup(None, GroupOrigin::Sidebar))
            ));
            view.update(cx, |this, cx| {
                this.submit(
                    Edit::SidebarGroup(None, GroupOrigin::Sidebar),
                    "   ".into(),
                    window,
                    cx,
                );
                assert!(this.sidebar_error.is_some());
                this.submit(
                    Edit::SidebarGroup(None, GroupOrigin::Sidebar),
                    "设计项目".into(),
                    window,
                    cx,
                );
                assert_eq!(this.shared.borrow().profile.sidebar.groups.len(), 2);
            });
            assert!(matches!(view.read(cx).panel, Panel::None));
            draw(window, cx);
            window.click("sidebar-settings", cx);
            capture("sidebar-group.png", window, cx);
            window.click("manage-common", cx);
            capture("sidebar-sync.png", window, cx);
            window.click("sync-favorites", cx);
            assert!(!view.read(cx).shared.borrow().profile.sidebar.sync_favorites);
            window.click("sync-favorites", cx);
            assert!(view.read(cx).shared.borrow().profile.sidebar.sync_favorites);
            window.click("show-section", cx);
            assert!(
                !view
                    .read(cx)
                    .shared
                    .borrow()
                    .profile
                    .sidebar
                    .visible("common")
            );
            window.click("show-section", cx);
            window.click("manage-tools", cx);
            window.click("show-section", cx);
            window.click("manage-tags", cx);
            window.click(("toggle-link", 0usize), cx);
            window.click("show-section", cx);
            view.update(cx, |this, _| {
                let saved = profile::Profile::load(&this.shared.borrow().dir).unwrap();
                assert!(saved.sidebar.collapsed("locations"));
                assert!(!saved.sidebar.visible("tags"));
                assert!(!saved.sidebar.visible("tags:红色"));
                assert_eq!(saved.sidebar.groups[1].name, "设计项目");
            });
            window.click("show-section", cx);
            capture("sidebar-settings.png", window, cx);
            window.click(("toggle-link", 0usize), cx);
            #[cfg(target_os = "macos")]
            {
                window.click("manage-icloud", cx);
                capture("sidebar-icloud.png", window, cx);
                assert!(window.try_find("remove-group").is_none());
                window.click(("toggle-link", 3usize), cx);
                window.click("show-section", cx);
                let saved = profile::Profile::load(&view.read(cx).shared.borrow().dir).unwrap();
                assert!(!saved.sidebar.visible("icloud"));
                assert!(!saved.sidebar.visible("icloud:shared"));
                window.click("show-section", cx);
                window.click(("toggle-link", 3usize), cx);
            }
            window.click("manage-locations", cx);
            capture("sidebar-locations.png", window, cx);
            view.update(cx, |this, cx| this.dismiss(window, cx));
            draw(window, cx);
            let id = view.read(cx).shared.borrow().profile.sidebar.groups[1]
                .id
                .clone();
            window.drag_to("sidebar-link-common:0", format!("disclose-{id}"), cx);
            view.update(cx, |this, _| {
                let saved = profile::Profile::load(&this.shared.borrow().dir).unwrap();
                assert_eq!(saved.sidebar.group_of(&saved.favorites[0].path), id);
                assert_eq!(this.browser.tab(0).selected.len(), 1);
            });
            capture("sidebar.png", window, cx);
            window.click("disclose-tools", cx);
            capture("sidebar-tools.png", window, cx);
            window.click("disclose-tools", cx);
            window.click("disclose-locations", cx);
            draw(window, cx);
            key(assistant_key, window, cx);
            assert!(view.read(cx).chat.visible);
            view.update(cx, |this, cx| this.demo_connections(window, cx));
            capture("assistant.png", window, cx);
            check_chat_resize(window, cx, view);
            window.click("providers", cx);
            capture("assistant-picker.png", window, cx);
            window.click("providers", cx);
            draw(window, cx);
            assert!(view.read(cx).chat.has_focus(window, cx));
            key("delete", window, cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
            window.click("attach-space", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::ChatScope { .. }));
    handle
        .update(cx, |_, window, cx| {
            draw(window, cx);
            assert!(!view.read(cx).chat.busy());
            window.click("volume", cx);
            window.click("back-chat", cx);
            view.update(cx, |this, cx| this.demo_space_question(window, cx));
            draw(window, cx);
            window.click("send-chat", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::None));
    handle
        .update(cx, |_, window, cx| {
            assert!(!view.read(cx).chat.busy());
            draw(window, cx);
            capture("assistant-space.png", window, cx);
            window.click(("local-share", 0usize), cx);
            assert!(matches!(view.read(cx).panel, Panel::ChatScope { .. }));
            draw(window, cx);
            window.click("scope-send", cx);
            view.update(cx, |this, cx| this.demo_space_sent(window, cx));
            draw(window, cx);
            window.click("idea-disk", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::None));
    handle
        .update(cx, |_, window, cx| {
            draw(window, cx);
            window.click(("local-folder", 0usize), cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::None));
    handle.update(cx, |_,window,cx| {
            capture("assistant-cleanup.png",window,cx);
            assert!(!view.read(cx).chat.busy());
            assert!(window.try_find(("locate-large",3usize)).is_some());
            assert!(window.try_find(("local-choose",1usize)).is_none());
            window.click(("local-results",1usize),cx);
            assert!(matches!(&view.read(cx).panel, Panel::Analysis(report,analysis::Section::Diagnosis) if report.root == view.read(cx).browser.tab(0).path && !report.findings.is_empty()));
            key("escape",window,cx);
            draw(window,cx);
            window.click(("local-share",1usize),cx);
            assert!(matches!(view.read(cx).panel, Panel::ChatScope { .. }));
            assert!(!view.read(cx).chat.busy());
            window.click("back-chat",cx);
            view.update(cx, |this,cx| this.demo_local_reset(window,cx));
            draw(window,cx);
            window.click("idea-selected", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::None));
    handle.update(cx,|_,window,cx|{
            draw(window,cx);
            window.click(("local-results",0usize),cx);
            let selected = view.read(cx).browser.single_entry(0).unwrap().path.clone();
            assert!(matches!(&view.read(cx).panel, Panel::Analysis(report, _) if report.root == selected));
            key("escape", window, cx);
            view.update(cx,|v,cx|{
                v.demo_local_reset(window,cx);
                v.browser.select(0,1,false,true);
                cx.notify();
            });
            draw(window,cx);
            capture("assistant-multiple.png",window,cx);
            view.update(cx,|v,cx| v.chat.draft("这些文件适合怎么分类？",window,cx));
            draw(window,cx);
            window.click("send-chat",cx);
            view.read(cx).demo_overview(true, false);
            capture("assistant-overview.png",window,cx);
            window.click("overview-list",cx);
            view.read(cx).demo_overview(false, false);
            draw(window,cx);
            window.click("scope-selection",cx);
            view.read(cx).demo_overview(true, true);
            draw(window,cx);
            window.click("scope-remove",cx);
            draw(window,cx);
            window.click("overview-selection",cx);
            view.read(cx).demo_overview(true, false);
            // A changed selection of the same size must not be confirmed.
            view.update(cx, |v, cx| {
                let count = v.browser.tab(0).selected.len();
                v.browser.select_box(0, 3..3 + count, false);
                assert_eq!(v.browser.tab(0).selected.len(), count);
                cx.notify();
            });
            draw(window,cx);
            assert!(window.try_find("scope-send").is_none());
            capture("assistant-review-stale.png",window,cx);
            window.click("scope-refresh",cx);
            view.read(cx).demo_overview(true, false);
            draw(window,cx);
            window.click("scope-send",cx);
            view.update(cx,|v,cx| v.demo_overview_sent(window,cx));
            draw(window,cx);
            window.click("attach-selection",cx);
            view.update(cx,|v,cx|{v.browser.select(0,0,false,false);cx.notify();});
            draw(window,cx);
            capture("assistant-stale.png",window,cx);
            window.click("refresh-stale",cx);
            draw(window,cx);
            assert!(window.try_find("refresh-stale").is_none());
            window.click("remove-context",cx);
            draw(window,cx);
            window.click("chat-map", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !matches!(v.panel, Panel::Loading(..)));
    handle
        .update(cx, |_, window, cx| {
            assert!(matches!(
                view.read(cx).panel,
                Panel::Analysis(_, analysis::Section::Treemap)
            ));
            key("escape", window, cx);
            view.update(cx, |this, cx| this.demo_question(window, cx));
            draw(window, cx);
            window.click("chat-disclosure", cx);
            window.click("modified", cx);
        })
        .unwrap();
    for id in ["direct", "recursive", "volume", "analysis"] {
        handle
            .update(cx, |_, window, cx| {
                draw(window, cx);
                window.click(id, cx);
            })
            .unwrap();
        wait_for!(cx, view, |v| !matches!(v.panel, Panel::Loading(..)));
        assert!(view.read_with(cx, |v, _| matches!(v.panel, Panel::ChatScope { .. })));
    }
    handle
        .update(cx, |_, window, cx| {
            draw(window, cx);
            window.click("folder-names", cx);
            capture("assistant-metadata.png", window, cx);
            window.click("back-chat", cx);
            assert!(!view.read(cx).chat.busy());
            draw(window, cx);
            window.click("send-chat", cx);
            assert!(matches!(view.read(cx).panel, Panel::ChatScope { .. }));
            assert!(!view.read(cx).chat.busy());
            draw(window, cx);
            window.click("scope-send", cx);
            view.update(cx, |v, cx| v.demo_enriched_sent(window, cx));
            view.update(cx, |this, cx| this.demo_question(window, cx));
            draw(window, cx);
            key("enter", window, cx);
        })
        .unwrap();
    // Textarea emits PressEnter at the end of the window update.
    cx.background_executor()
        .timer(Duration::from_millis(80))
        .await;
    handle
        .update(cx, |_, window, cx| {
            draw(window, cx);
            view.update(cx, |this, cx| this.demo_answer(window, cx));
            capture("assistant-reply.png", window, cx);
            window.click("chat-disclosure", cx);
            assert!(matches!(view.read(cx).panel, Panel::ChatScope { .. }));
            capture("assistant-history.png", window, cx);
            view.read(cx).demo_disclosure(true);
            window.click("no-history", cx);
            view.read(cx).demo_disclosure(false);
            capture("assistant-private.png", window, cx);
            key("escape", window, cx);
            view.update(cx, |this, cx| this.demo_rule(window, cx));
            view.update(cx, |this, cx| this.demo_plans(window, cx));
            let selection = view.read(cx).browser.lead(0).unwrap();
            view.update(cx, |this, cx| this.demo_action_card(window, cx));
            capture("assistant-rename.png", window, cx);
            window.click(("suggest-rename", 0usize), cx);
            assert!(matches!(view.read(cx).panel, Panel::Batch(_)));
            key("escape", window, cx);
            view.update(cx, |this, cx| {
                this.browser.select(0, selection, false, false);
                this.demo_reset(window, cx)
            });
            key(assistant_key, window, cx);
            assert!(!view.read(cx).chat.visible);
            draw(window, cx);
            view.update(cx, |this, cx| {
                this.act(Action::Edit(Edit::Search), window, cx)
            });
            capture("search.png", window, cx);
            key("escape", window, cx);
            draw(window, cx);
            key("f6", window, cx);
            assert!(view.read(cx).browser.split);
            capture("split.png", window, cx);
            key("tab", window, cx);
            key("down", window, cx);
            assert_eq!(view.read(cx).browser.tab(1).selected.len(), 1);
            key("f2", window, cx);
            assert!(matches!(view.read(cx).panel, Panel::Editor(_)));
            capture("rename-single.png", window, cx);
            key("escape", window, cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
            assert_eq!(view.read(cx).browser.tab(0).selected.len(), 1);
            view.update(cx, |this, cx| {
                this.act(Action::View(View::Grid), window, cx)
            });
            capture("grid.png", window, cx);
            view.update(cx, |this, cx| {
                this.shared.borrow_mut().save();
                let profile = profile::Profile::load(&this.shared.borrow().dir).unwrap();
                let restored = restore(&profile.windows[0]);
                assert_eq!(restored.active_pane, 1);
                assert_eq!(restored.tab(1).view, Some(View::Grid));
                assert_eq!(restored.tab(0).view, None);
                this.act(Action::NewTab, window, cx);
                assert_eq!(this.view(1), View::List);
                this.act(Action::CloseTab(1), window, cx);
                assert_eq!(this.view(1), View::Grid);
            });
            view.update(cx, |this, cx| this.act(Action::DarkMode, window, cx));
            capture("dark.png", window, cx);
            view.update(cx, |this, cx| this.act(Action::Commands, window, cx));
            capture("commands.png", window, cx);
        })
        .expect("native window still open");
}

pub(super) fn check_chat_resize(window: &mut Window, cx: &mut App, view: &Entity<Files>) {
    draw(window, cx);
    let start = window.find("chat-width").bounds().center();
    let initial = view.read(cx).shared.borrow().profile.preferences.chat_width;
    let docked = view.read(cx).dock_width(window) > 0.;
    window.drag(start, start - point(px(90.), px(0.)), cx);
    capture(
        if docked {
            "assistant-wide.png"
        } else {
            "assistant-floating.png"
        },
        window,
        cx,
    );
    let handle = window.find("chat-width").bounds().center();
    assert!(handle.x < start.x - px(70.));
    assert_eq!(view.read(cx).dock_width(window) > 0., docked);
    window.drag(
        handle,
        point(window.viewport_size().width - px(initial), handle.y),
        cx,
    );
    draw(window, cx);
    assert!((window.find("chat-width").bounds().center().x - start.x).abs() < px(2.));
}
