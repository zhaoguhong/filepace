use super::*;
use profile::ColorTheme;

pub(super) async fn check(handle: AnyWindowHandle, view: &Entity<Files>, cx: &mut gpui::AsyncApp) {
    // AppKit can deliver a real pointer update after the first frame while
    // activating the test window. Re-target the bar if that cancels hover.
    for _ in 0..4 {
        handle
            .update(cx, |_, w, cx| {
                draw(w, cx);
                #[cfg(target_os = "macos")]
                let drive = "locations:/".to_owned();
                #[cfg(windows)]
                let drive = format!("locations:{}", view.read(cx).shared.borrow().dir.display());
                let track = w.find(format!("space-{drive}")).bounds();
                let used = w.find(format!("used-{drive}")).bounds();
                assert!(track.size.width > px(0.));
                assert!((used.size.width - track.size.width * 0.75).abs() <= px(1.));
                w.dispatch_event(
                    PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position: track.center(),
                        pressed_button: None,
                        modifiers: Default::default(),
                    }),
                    cx,
                );
                draw(w, cx);
            })
            .unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(750))
            .await;
        if handle
            .update(cx, |_, w, cx| {
                draw(w, cx);
                w.try_find("volume-tooltip").is_some()
            })
            .unwrap()
        {
            break;
        }
    }
    handle
        .update(cx, |_, w, cx| {
            capture("drive-usage.png", w, cx);
            assert!(w.try_find("volume-tooltip").is_some());
            let selection = view.read(cx).browser.tab(0).selected.clone();
            let open = |w: &mut Window, cx: &mut App| {
                key(if cfg!(windows) { "ctrl-," } else { "cmd-," }, w, cx);
                draw(w, cx);
                assert!(w.try_find("imports").is_none());
            };
            open(w, cx);
            for theme in ColorTheme::ALL {
                w.click(format!("theme-{}", theme.label()), cx);
                for dark in [false, true] {
                    if dark {
                        w.click("label-dark-mode", cx);
                    }
                    draw(w, cx);
                    let mode = if dark { "dark" } else { "light" };
                    let prefs = view.read(cx).shared.borrow().profile.preferences.clone();
                    assert_eq!(prefs.theme, theme);
                    assert_eq!(prefs.mode, mode);
                    assert_eq!(colors(cx), theme.palette(dark));
                    assert_eq!(Theme::global(cx).colors.primary, colors(cx).accent);
                    assert!(matches!(
                        view.read(cx).panel,
                        Panel::Settings(SettingsPage::General)
                    ));
                    if dark && theme == ColorTheme::Wisteria {
                        capture("theme-settings-dark.png", w, cx);
                    }
                    w.click("done-settings", cx);
                    capture(&format!("theme-{theme:?}-{mode}.png"), w, cx);
                    assert_eq!(view.read(cx).browser.tab(0).selected, selection);
                    open(w, cx);
                }
                w.click("label-dark-mode", cx);
            }
        })
        .unwrap();
    wait_for!(cx, view, |v| profile::Profile::load(&v.shared.borrow().dir)
        .is_ok_and(|saved| saved.preferences.theme
            == *ColorTheme::ALL.last().unwrap()
            && saved.preferences.mode == "light"));
    handle
        .update(cx, |_, w, cx| {
            w.click("theme-经典蓝", cx);
            w.click("done-settings", cx);
            draw(w, cx);
            assert_eq!(colors(cx), ColorTheme::Classic.palette(false));
        })
        .unwrap();
}
