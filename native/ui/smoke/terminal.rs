use super::*;

async fn wait_prompt(files: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    #[cfg(target_os = "macos")]
    wait_screen(files, cx, "%").await;
    #[cfg(windows)]
    wait_screen(files, cx, "PS ").await;
}

async fn wait_screen(files: &Entity<Files>, cx: &mut gpui::AsyncApp, text: &str) {
    let mut output = String::new();
    for _ in 0..400 {
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
        if let Some(terminal) = files.read_with(cx, |v, cx| v.terminals.probe(cx)) {
            output = terminal.with_grid(|grid| {
                (0..grid.size().rows)
                    .map(|row| grid.row_text(row))
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            if output.contains(text) {
                return;
            }
        }
    }
    panic!("waiting for {text} on screen: {output}");
}

pub(super) async fn check(handle: AnyWindowHandle, view: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    let folder = view.read_with(cx, |v, _| v.browser.tab(0).path.join("品牌设计"));
    let file = folder.join("草稿.psd");
    let before = std::fs::read(&file).unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(view.read(cx).terminals.probe(cx).is_none());
            assert!(view.read(cx).shared.borrow().terminal_tools.is_none());
            w.click("chevron-down", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::TerminalPicker(_))
        && v.shared.borrow().terminal_tools.is_some());
    handle
        .update(cx, |_, w, cx| {
            capture("terminal-chooser.png", w, cx);
            assert!(!view.read(cx).terminals.has_tabs());
            w.click("manage-terminals", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(
        v.panel,
        Panel::Settings(SettingsPage::Terminal)
    ) && v
        .shared
        .borrow()
        .terminal_tools
        .is_some());
    handle
        .update(cx, |_, w, cx| {
            capture("terminal-settings.png", w, cx);
            w.click(("terminal-prefer", 1usize), cx);
            assert!(
                view.read(cx)
                    .shared
                    .borrow()
                    .profile
                    .preferences
                    .terminal_external
            );
            draw(w, cx);
            w.click(("terminal-prefer", 0usize), cx);
            w.click(("terminal-shell", 1usize), cx);
            assert_ne!(view.read(cx).shared.borrow().profile.preferences.terminal_shell, crate::terminal::session::Shell::Auto);
            w.click(("terminal-shell", 0usize), cx);
            key("escape", w, cx);
            draw(w, cx);
            let index = view
                .read(cx)
                .browser
                .entries(0)
                .iter()
                .position(|e| e.path == folder)
                .unwrap();
            let doc = view.read(cx).browser.entries(0).iter().position(|e| e.name == "README.md").unwrap();
            w.right_click(("left-label", doc), cx);
            draw(w, cx);
            assert!(matches!(&view.read(cx).panel, Panel::Commands(c) if c.is_menu() && c.system_locations() == 0));
            key("escape", w, cx);
            key(if cfg!(windows) { "ctrl-k" } else { "cmd-k" }, w, cx);
            draw(w, cx);
            assert!(matches!(&view.read(cx).panel, Panel::Commands(c) if !c.is_menu() && c.system_locations() == 2));
            key("escape", w, cx);
            draw(w, cx);
            w.right_click(("left-label", index), cx);
            capture("terminal-folder-menu.png", w, cx);
            let Panel::Commands(commands) = &view.read(cx).panel else {
                panic!("no folder menu")
            };
            assert_eq!(commands.system_locations(), 0);
            let prefs = view.read(cx).shared.clone();
            let external = prefs.borrow().profile.preferences.terminal.clone();
            let program = folder.join("TestTerminal.app");
            prefs.borrow_mut().profile.preferences.terminal = serde_json::json!({"custom": program});
            w.click(("cmd-row", commands.index_of("在外部终端打开")), cx);
            draw(w, cx);
            assert!(matches!(&view.read(cx).panel, Panel::CustomTerminal { program: app, directory } if *app == program && *directory == folder));
            key("escape", w, cx);
            draw(w, cx);
            w.dispatch_event(
                PlatformInput::MouseDown(gpui::MouseDownEvent {
                    button: MouseButton::Right,
                    position: point(w.viewport_size().width - px(46.), w.viewport_size().height - px(55.)),
                    click_count: 1,
                    ..Default::default()
                }), cx,
            );
            draw(w, cx);
            let Panel::Commands(commands) = &view.read(cx).panel else {
                panic!("no blank-space menu")
            };
            assert_eq!(commands.system_locations(), 0);
            commands.index_of("在内置终端打开");
            w.click(("cmd-row", commands.index_of("在外部终端打开")), cx);
            draw(w, cx);
            assert!(matches!(&view.read(cx).panel, Panel::CustomTerminal { directory, .. }
                if *directory == view.read(cx).browser.tab(0).path));
            prefs.borrow_mut().profile.preferences.terminal = external;
            key("escape", w, cx);
            draw(w, cx);
            w.right_click(("left-label", index), cx);
            draw(w, cx);
            let Panel::Commands(commands) = &view.read(cx).panel else {
                panic!("no folder menu")
            };
            w.click(("cmd-row", commands.index_of("在内置终端打开")), cx);
            draw(w, cx);
            assert!(view.read(cx).terminals.visible);
        })
        .unwrap();
    // Mix keystrokes with IME preedit and commit via GPUI's input handler.
    // Sending the preedit as well as the commit would produce the wrong path.
    wait_prompt(view, cx).await;
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(view.read(cx).terminals.has_focus(w));
            #[cfg(target_os = "macos")]
            w.input("test -f '", cx);
            #[cfg(windows)]
            w.input("if (Test-Path -LiteralPath '", cx);
            view.update(cx, |v, cx| v.terminals.compose(w, cx));
            #[cfg(target_os = "macos")]
            w.input(r".psd' && printf '\033[32mREADY%d\033[0m\n' $((20+22))", cx);
            #[cfg(windows)]
            w.input(".psd') { echo ('READY' + (20+22)) }", cx);
            key("enter", w, cx);
        })
        .unwrap();
    wait_screen(view, cx, "READY42").await;
    // Only the disposable Windows runner opts in to replacing the clipboard.
    let clipboard =
        cfg!(windows) && std::env::var("FILEPACE_SMOKE_TERMINAL_CLIPBOARD").as_deref() == Ok("1");
    handle
        .update(cx, |_, w, cx| {
            capture("terminal-single.png", w, cx);
            let dock = &view.read(cx).terminals;
            let term = dock.probe(cx).unwrap();
            let b = w.find("terminal-grid").bounds();
            let style = dock.active_style(cx);
            let text = cx.text_system();
            let font = text.resolve_font(&gpui::font(style.font_family));
            let width = text.em_advance(font, style.font_size).unwrap();
            let height = (text.ascent(font, style.font_size)
                + text.descent(font, style.font_size).abs())
            .ceil();
            let row = term.with_grid(|grid| {
                (0..grid.size().rows)
                    .find(|&r| grid.row_text(r).starts_with("READY42"))
                    .unwrap()
            });
            let pos = |x: f32| b.origin + point(width * x, height * (row as f32 + 0.5));
            for (from, to) in [(0.3, 6.6), (6.6, 0.3)] {
                w.drag(pos(from), pos(to), cx);
                assert_eq!(
                    term.with_grid(|g| g.term.selection_to_string()).as_deref(),
                    Some("READY42")
                );
            }
            capture("terminal-selection.png", w, cx);
            if clipboard {
                key("ctrl-c", w, cx);
                assert_eq!(
                    cx.read_from_clipboard()
                        .and_then(|item| item.text())
                        .as_deref(),
                    Some("READY42")
                );
                w.input("#", cx);
                key("ctrl-v", w, cx);
            } else {
                w.click("terminal-grid", cx);
            }
            assert!(term.with_grid(|g| g.term.selection_to_string()).is_none());
        })
        .unwrap();
    if clipboard {
        wait_screen(view, cx, "#READY42").await;
        eprintln!("Filepace Windows terminal clipboard OK");
    }
    handle
        .update(cx, |_, w, cx| {
            key("ctrl-c", w, cx);
            key("f6", w, cx);
            key("delete", w, cx);
            key("tab", w, cx);
            key("ctrl-c", w, cx);
            assert!(!view.read(cx).browser.split);
            assert!(matches!(view.read(cx).panel, Panel::None));
            assert_eq!(view.read(cx).browser.single_entry(0).unwrap().path, folder);
            w.click("terminal-new", cx);
            draw(w, cx);
        })
        .unwrap();
    wait_prompt(view, cx).await;
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(view.read(cx).terminals.has_focus(w));
            #[cfg(target_os = "macos")]
            w.input("ls", cx);
            #[cfg(windows)]
            w.input(
                "Get-ChildItem -Name | Select-Object -First 6; echo (40+2)",
                cx,
            );
            key("enter", w, cx);
            w.click("terminal-collapse", cx);
            draw(w, cx);
            assert!(!view.read(cx).terminals.visible);
            assert!(view.read(cx).focus.is_focused(w));
        })
        .unwrap();
    #[cfg(target_os = "macos")]
    wait_screen(view, cx, "README.md").await;
    #[cfg(windows)]
    wait_screen(view, cx, "42").await;
    handle
        .update(cx, |_, w, cx| {
            key("ctrl-`", w, cx);
            draw(w, cx);
            assert!(view.read(cx).terminals.has_focus(w));
            let rows = view.read(cx).terminals.probe(cx).unwrap().size().rows;
            let from = w.find("terminal-resize").bounds().center();
            w.drag(from, point(from.x, from.y - px(60.)), cx);
            capture("terminal-tabs.png", w, cx);
            let resized = view.read(cx).terminals.probe(cx).unwrap().size().rows;
            assert!(resized > rows);
            view.update(cx, |v, cx| v.act(Action::DarkMode, w, cx));
            capture("terminal-dark.png", w, cx);
            view.update(cx, |v, cx| v.act(Action::ManageTerminals, w, cx));
            draw(w, cx);
            w.click(("terminal-theme", 1usize), cx);
            w.click("done-settings", cx);
            capture("terminal-ls.png", w, cx);
            view.update(cx, |v, cx| v.act(Action::ManageTerminals, w, cx));
            draw(w, cx);
            w.click(("terminal-theme", 0usize), cx);
            w.click("done-settings", cx);
            draw(w, cx);
            view.update(cx, |v, cx| v.act(Action::DarkMode, w, cx));
            draw(w, cx);
            w.click("terminal-expand", cx);
            capture("terminal-expanded.png", w, cx);
            assert!(view.read(cx).terminals.probe(cx).unwrap().size().rows > resized);
            assert!(w.try_find("terminal").is_none());
            w.click("terminal-expand", cx);
            draw(w, cx);
            assert_eq!(
                view.read(cx).terminals.probe(cx).unwrap().size().rows,
                resized
            );
            w.click(("terminal-tab", 1usize), cx);
            draw(w, cx);
        })
        .unwrap();
    wait_screen(view, cx, "READY42").await;
    let expected = handle
        .update(cx, |_, w, cx| {
            let pid = view
                .read(cx)
                .terminals
                .probe(cx)
                .unwrap()
                .process_id()
                .unwrap();
            view.update(cx, |v, cx| v.act(Action::Settings, w, cx));
            draw(w, cx);
            w.click("settings-terminal", cx);
            draw(w, cx);
            let fonts = terminals::appearance::fonts(cx);
            let font = usize::from(fonts.len() > 1);
            w.click(("terminal-font", font), cx);
            w.click("terminal-larger", cx);
            w.click(("terminal-theme", 1usize), cx);
            capture("terminal-style.png", w, cx);
            let prefs = view.read(cx).shared.borrow().profile.preferences.clone();
            assert_eq!(prefs.terminal_theme, profile::TerminalTheme::TokyoNight);
            assert_eq!(prefs.terminal_font_size, 15);
            assert_eq!(prefs.terminal_font, fonts[font]);
            let live = view.read(cx).terminals.active_style(cx);
            assert_eq!(live, terminals::appearance::style(&prefs, cx));
            assert_eq!(live.palette.background, 0x1a1b26);
            w.click("done-settings", cx);
            capture("terminal-tokyo-night.png", w, cx);
            assert_eq!(
                view.read(cx).terminals.probe(cx).unwrap().process_id(),
                Some(pid)
            );
            prefs
        })
        .unwrap();
    wait_for!(cx, view, |v| profile::Profile::load(&v.shared.borrow().dir)
        .is_ok_and(|saved| {
            let p = saved.preferences;
            p.terminal_font == expected.terminal_font
                && p.terminal_font_size == expected.terminal_font_size
                && p.terminal_theme == expected.terminal_theme
        }));
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::ManageTerminals, w, cx));
            draw(w, cx);
            w.click(("terminal-theme", 0usize), cx);
            w.click(("terminal-font", 0usize), cx);
            w.click("terminal-smaller", cx);
            w.click("done-settings", cx);
            draw(w, cx);
            w.click(("terminal-close", 1usize), cx);
            capture("terminal-confirm.png", w, cx);
            assert!(matches!(view.read(cx).panel, Panel::EndTerminals(_)));
            key("escape", w, cx);
            draw(w, cx);
            assert!(view.read(cx).terminals.has_focus(w));
            w.click(("terminal-close", 1usize), cx);
            draw(w, cx);
            w.click("confirm-terminal-end", cx);
            draw(w, cx);
            assert!(view.read(cx).terminals.has_focus(w));
            w.input("exit", cx);
            key("enter", w, cx);
        })
        .unwrap();
    for _ in 0..200 {
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
        if view.read_with(cx, |v, cx| {
            v.terminals.probe(cx).unwrap().exit_report().is_some()
        }) {
            break;
        }
    }
    handle
        .update(cx, |_, w, cx| {
            assert!(
                view.read(cx)
                    .terminals
                    .probe(cx)
                    .unwrap()
                    .exit_report()
                    .is_some()
            );
            capture("terminal-exited.png", w, cx);
            w.click(("terminal-close", 2usize), cx);
            draw(w, cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
            assert!(!view.read(cx).terminals.visible);
            assert!(view.read(cx).terminals.probe(cx).is_none());
            view.update(cx, |v, cx| {
                v.browser.clear_selection(0);
                cx.notify();
            });
        })
        .unwrap();
    assert_eq!(std::fs::read(file).unwrap(), before);
    // The directory can disappear after a menu is shown. Never silently
    // start at home or redirect terminal keys to the file list on failure.
    let removable = tempfile::tempdir().unwrap();
    let missing = removable.path().join("临时挂载");
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.act(Action::EmbeddedTerminal(Some(missing.clone())), w, cx)
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| v.terminals.failed());
    handle
        .update(cx, |_, w, cx| {
            capture("terminal-unavailable.png", w, cx);
            assert!(view.read(cx).terminals.has_focus(w));
            key("f6", w, cx);
            assert!(!view.read(cx).browser.split);
            std::fs::create_dir(&missing).unwrap();
            w.click("retry-terminal", cx);
        })
        .unwrap();
    wait_prompt(view, cx).await;
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(view.read(cx).terminals.has_focus(w));
            #[cfg(target_os = "macos")]
            key("cmd-w", w, cx);
            #[cfg(windows)]
            w.click(("terminal-close", 3usize), cx);
            draw(w, cx);
            w.click("confirm-terminal-end", cx);
            assert!(!view.read(cx).terminals.has_tabs());
        })
        .unwrap();
    eprintln!("Filepace terminal smoke OK");
}

/// Two panes open folders with the same name but different contents. A shell
/// belongs to its own starting directory even when pane focus later changes.
pub(super) async fn check_split(
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    main: AnyWindowHandle,
    first: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    // Open the chooser in one window, then change settings from the other.
    main.update(cx, |_, w, cx| {
        first.update(cx, |v, cx| v.act(Action::TerminalPicker, w, cx));
        draw(w, cx);
    })
    .unwrap();
    let has_alternative = handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::ManageTerminals, w, cx));
            draw(w, cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Settings(SettingsPage::Terminal)
            ));
            let has_alternative = w.try_find(("terminal-hide", 1usize)).is_some();
            if has_alternative {
                w.click(("terminal-hide", 1usize), cx);
            }
            w.click(("terminal-prefer", 1usize), cx);
            has_alternative
        })
        .unwrap();
    main.update(cx, |_, w, cx| {
        draw(w, cx);
        assert!(
            first
                .read(cx)
                .shared
                .borrow()
                .profile
                .preferences
                .terminal_external
        );
        assert!(w.try_find(("terminal-choice", 0usize)).is_some());
        assert!(w.try_find(("terminal-choice", 1usize)).is_none());
    })
    .unwrap();
    handle
        .update(cx, |_, w, cx| {
            if has_alternative {
                w.click(("terminal-choice", 1usize), cx);
                draw(w, cx);
                assert!(
                    view.read(cx)
                        .shared
                        .borrow()
                        .profile
                        .preferences
                        .hidden_terminals
                        .is_empty()
                );
                w.click(("terminal-choice", 0usize), cx);
            }
            w.click(("terminal-prefer", 0usize), cx);
            key("escape", w, cx);
        })
        .unwrap();
    main.update(cx, |_, w, cx| {
        draw(w, cx);
        assert_eq!(
            w.try_find(("terminal-choice", 1usize)).is_some(),
            has_alternative
        );
        key("escape", w, cx);
    })
    .unwrap();
    let read_file = |w: &mut Window, cx: &mut App| {
        draw(w, cx);
        #[cfg(target_os = "macos")]
        w.input("cat '01-最终说明.txt'; echo", cx);
        #[cfg(windows)]
        w.input("Get-Content -LiteralPath '01-最终说明.txt'", cx);
        key("enter", w, cx);
    };
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click(("right-label", 0usize), cx);
            assert_eq!(view.read(cx).browser.active_pane, 1);
            w.click("terminal", cx);
        })
        .unwrap();
    wait_prompt(view, cx).await;
    handle.update(cx, |_, w, cx| read_file(w, cx)).unwrap();
    wait_screen(view, cx, "backup").await;
    handle
        .update(cx, |_, w, cx| {
            w.click(("left-label", 0usize), cx);
            assert_eq!(view.read(cx).browser.active_pane, 0);
            assert!(!view.read(cx).terminals.has_focus(w));
            w.click("terminal-new", cx);
        })
        .unwrap();
    wait_prompt(view, cx).await;
    handle.update(cx, |_, w, cx| read_file(w, cx)).unwrap();
    wait_screen(view, cx, "first").await;
    handle
        .update(cx, |_, w, cx| {
            capture("terminal-split.png", w, cx);
            assert!(!first.read(cx).terminals.has_tabs());
        })
        .unwrap();
    for _ in 0..3 {
        handle
            .update(cx, |_, w, cx| {
                draw(w, cx);
                #[cfg(target_os = "macos")]
                key("cmd-t", w, cx);
                #[cfg(windows)]
                w.click("terminal-new", cx);
            })
            .unwrap();
        wait_prompt(view, cx).await;
    }
    handle
        .update(cx, |_, w, cx| {
            capture("terminal-overflow.png", w, cx);
            assert!(w.try_find(("terminal-tab", 5usize)).is_some());
            w.click(("terminal-arrow", 1usize), cx);
            draw(w, cx);
            assert!(w.try_find(("terminal-tab", 1usize)).is_some());
            w.click(("terminal-arrow", 0usize), cx);
            draw(w, cx);
            assert!(w.try_find(("terminal-tab", 5usize)).is_some());
            key("ctrl-`", w, cx);
            draw(w, cx);
            assert!(!view.read(cx).terminals.visible);
            view.update(cx, |v, cx| assert!(!v.request_close(w, cx)));
            assert!(matches!(
                view.read(cx).panel,
                Panel::EndTerminals(terminals::End::Window)
            ));
            draw(w, cx);
            w.click("cancel-terminal-end", cx);
        })
        .unwrap();
    // A failed check offers manual download without opening a browser here.
    main.update(cx, |_, w, cx| {
        first.update(cx, |v, cx| {
            v.shared.borrow_mut().update.error = Some("GitHub API 请求受限（HTTP 403）".into());
            v.show_updates(w, cx);
            v.dialog_focus.focus(w, cx);
            cx.notify();
        });
        draw(w, cx);
        assert!(w.try_find("manual-update").is_some());
        key("escape", w, cx);
    })
    .unwrap();
    // A verified installer must survive cancellation while a second window
    // has a live but collapsed terminal. No real installer is opened.
    main.update(cx, |_, w, cx| {
        first.update(cx, |v, cx| {
            v.shared.borrow_mut().update.error = None;
            v.shared.borrow_mut().update.ready =
                Some(crate::updates::Installer::smoke_fixture().into());
            cx.notify();
        });
        draw(w, cx);
        capture("update-ready.png", w, cx);
        assert!(w.try_find("update-now").is_some());
        w.click("remind-later", cx);
        draw(w, cx);
        assert!(w.try_find("update-now").is_none());
        first.update(cx, |v, cx| v.show_updates(w, cx));
        draw(w, cx);
        w.click("install-update", cx);
    })
    .unwrap();
    wait_for!(cx, first, |v| matches!(
        v.panel,
        Panel::Updates {
            confirm_terminals: Some(_),
            ..
        }
    ));
    main.update(cx, |_, w, cx| {
        draw(w, cx);
        key("escape", w, cx);
        draw(w, cx);
        assert!(matches!(
            &first.read(cx).panel,
            Panel::Updates {
                confirm_terminals: None,
                ..
            }
        ));
        key("escape", w, cx);
        draw(w, cx);
        assert!(matches!(first.read(cx).panel, Panel::None));
        // Release the temporary installer here. AppKit can exit without
        // dropping the entire desktop after the last window closes.
        assert_eq!(
            first
                .read(cx)
                .shared
                .borrow_mut()
                .update
                .ready
                .take()
                .unwrap()
                .version(),
            "test"
        );
    })
    .unwrap();
    main.update(cx, |_, w, cx| w.dispatch_action(Box::new(crate::Quit), cx))
        .unwrap();
    wait_for!(cx, view, |v| matches!(
        v.panel,
        Panel::EndTerminals(terminals::End::Quit)
    ));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            key("escape", w, cx);
            draw(w, cx);
            key("ctrl-`", w, cx);
            draw(w, cx);
            w.click(("terminal-arrow", 1usize), cx);
        })
        .unwrap();
    wait_screen(view, cx, "backup").await;
    handle
        .update(cx, |_, w, cx| {
            for id in 1usize..=5 {
                draw(w, cx);
                w.click(("terminal-close", id), cx);
                draw(w, cx);
                w.click("confirm-terminal-end", cx);
            }
            assert!(!view.read(cx).terminals.has_tabs());
            view.update(cx, |v, cx| {
                for side in 0..=1 {
                    v.browser.clear_selection(side);
                }
                cx.notify();
            });
        })
        .unwrap();
    cx.update(|app| assert!(!super::super::confirm_quit(app)));
    eprintln!("Filepace split terminal smoke OK");
}
