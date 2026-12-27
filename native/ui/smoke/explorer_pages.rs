//! Inject a Windows inventory on a graphical desktop. No system pin changes,
//! real recent documents, mounted drives or shell processes are involved.
use super::*;
use crate::{
    favorites::{Explorer, Home, Location, VolumeSpace},
    profile::Favorite,
};
use std::fs;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    v: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let drive = root.join("Windows");
    let work = drive.join("项目");
    let art = drive.join("设计资源");
    let docs = drive.join("文档");
    let cloud = drive.join("OneDrive");
    let recent = docs.join("冬季拍摄计划.md");
    for path in [&work, &art, &docs, &cloud] {
        fs::create_dir_all(path).unwrap();
    }
    fs::write(&recent, b"recent document").unwrap();
    let item = |name: &str, path: &Path| Favorite {
        name: name.to_owned(),
        path: path.to_owned(),
    };
    let volume = |title: &str, path: &Path, free| Location::Volume {
        folder: item(title, path),
        space: VolumeSpace::new(512 << 30, free),
        #[cfg(target_os = "macos")]
        target: None,
    };
    let home = "sidebar-link-explorer:home";
    let pc = "sidebar-link-locations:computer";
    let peer = handle
        .update(cx, |_, w, cx| {
            v.update(cx, |f, cx| {
                f.dismiss(w, cx);
                f.chat.visible = false;
                f.terminals.visible = false;
                f.message.clear();
                {
                    let mut app = f.shared.borrow_mut();
                    app.profile.preferences.show_sidebar = true;
                    app.profile.preferences.sidebar_width = 225.;
                    app.profile.sidebar = Default::default();
                    app.profile.favorites = vec![item("文档", &docs), item("设计资源", &art)];
                    // An old saved disclosure must not turn a shortcut back into a tree.
                    let key = profile::bookmark_key(&docs).into_owned();
                    app.profile.sidebar.expanded.insert((key.clone(), key));
                    app.system.available = false;
                    app.system.locations = vec![
                        Location::Explorer(Explorer {
                            home: true,
                            gallery: true,
                            linux: true,
                            known: vec![],
                        }),
                        Location::Cloud(item("OneDrive 个人", &cloud)),
                        volume("Windows (C:)", &drive, 182 << 30),
                        volume("项目资料 (D:)", &work, 25 << 30),
                    ];
                }
                if !f.browser.split {
                    f.act(Action::Split, w, cx);
                }
                f.focus_pane(0);
                f.navigate(0, |b| b.new_tab(0, art.clone()));
                f.act(Action::Go(work.clone()), w, cx);
                f.tree.scroll.set_offset(Default::default());
                let other = f.browser.tab(1);
                (other.path.clone(), other.selected.clone())
            })
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.browser.tab(0).loading
        && !f.browser.tab(1).loading);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(w.try_find("sidebar-link-common:recents").is_none());
            assert!(w.try_find("disclose-icloud").is_none());
            assert!(w.try_find("sidebar-link-explorer:gallery").is_some());
            assert!(w.try_find("sidebar-link-network:linux").is_some());
            assert!(w.try_find("disclose-explorer").is_none());
            assert!(w.try_find("disclose-cloud").is_none());
            assert!(w.try_find("disclose-network").is_none());
            assert!(w.try_find("sidebar-link-common:0").is_some());
            assert!(w.try_find("tree-toggle-common:0").is_none());
            assert!(
                w.try_find(format!("tree-toggle-locations:{}", drive.display()))
                    .is_some()
            );
            capture("explorer-shortcuts.png", w, cx);
            let disk = format!("sidebar-link-locations:{}", drive.display());
            assert!(w.try_find(disk.clone()).is_some());
            w.click("disclose-locations", cx);
            draw(w, cx);
            assert!(w.try_find(disk.clone()).is_none());
            assert!(matches!(v.read(cx).panel, Panel::None));
            w.click("disclose-locations", cx);
            draw(w, cx);
            assert!(w.try_find(disk).is_some());
            w.click(home, cx);
            v.update(cx, |f, cx| {
                let Panel::Explorer(page) = &mut f.panel else {
                    panic!("expected Home")
                };
                page.home = Some(Ok(Home {
                    frequent: vec![item("文档", &docs), item("OneDrive 个人", &cloud)],
                    files: vec![item("冬季拍摄计划.md", &recent)],
                }));
                cx.notify();
            });
            capture("explorer-home.png", w, cx);
            assert_eq!(v.read(cx).browser.tab(0).path, work);
            w.click(("home-file", 0usize), cx);
            assert_eq!(v.read(cx).browser.tab(0).path, docs);
            assert!(matches!(v.read(cx).panel, Panel::None));
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.browser.tab(0).loading);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(v.read(cx).browser.tab(0).path, docs);
            assert!(
                v.read(cx).browser.tab(0).selected.contains(&recent),
                "{}",
                v.read(cx).message
            );
            w.click(pc, cx);
            capture("explorer-computer.png", w, cx);
            w.click("explorer-refresh", cx);
            draw(w, cx);
            w.click("explorer-back", cx);
            draw(w, cx);
            assert!(matches!(v.read(cx).panel, Panel::None));
            assert!(v.read(cx).browser.tab(0).selected.contains(&recent));
            w.click(pc, cx);
            draw(w, cx);
            w.click(("pc-diagnose", 0usize), cx);
        })
        .unwrap();
    wait_for!(
        cx,
        v,
        |f| matches!(&f.panel, Panel::Analysis(report, analysis::Section::Diagnosis) if report.root == drive)
    );
    handle
        .update(cx, |_, w, cx| {
            key("escape", w, cx);
            draw(w, cx);
            w.click(pc, cx);
            draw(w, cx);
            w.click(("pc-usage", 1usize), cx);
        })
        .unwrap();
    wait_for!(
        cx,
        v,
        |f| matches!(&f.panel, Panel::Analysis(report, analysis::Section::Children) if report.root == work)
    );
    handle
        .update(cx, |_, w, cx| {
            key("escape", w, cx);
            draw(w, cx);
            w.click(pc, cx);
            draw(w, cx);
            w.click(("pc-open", 0usize), cx);
            assert_eq!(v.read(cx).browser.tab(0).path, drive);
            let other = v.read(cx).browser.tab(1);
            assert_eq!(other.path, peer.0);
            assert_eq!(other.selected, peer.1);
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.browser.tab(0).loading);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click("sidebar-link-common:0", cx);
            assert_eq!(v.read(cx).browser.tab(0).path, docs);
            v.update(cx, |f, cx| f.act(Action::View(View::List), w, cx));
        })
        .unwrap();
    wait_for!(cx, v, |f| !f.browser.tab(0).loading
        && f.browser.entries(0).len() == 1);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert!(w.try_find("tree-toggle-common:0").is_none());
            w.drag_to(("left-label", 0usize), "sidebar-link-common:1", cx);
        })
        .unwrap();
    let moved = art.join(recent.file_name().unwrap());
    wait_for!(cx, v, |f| !f.engine.has_active() && moved.is_file());
    assert_eq!(fs::read(moved).unwrap(), b"recent document");
    assert!(!recent.exists());
    assert_eq!(
        v.read_with(cx, |f, _| f.shared.borrow().profile.favorites.len()),
        2
    );
    {
        handle
            .update(cx, |_, w, cx| {
                v.update(cx, |f, cx| {
                    f.shared.borrow_mut().update.simulate_ready();
                    cx.notify();
                });
                draw(w, cx);
                w.click("update-details", cx);
                draw(w, cx);
                assert!(w.try_find("install-update").is_some());
                capture("update-details.png", w, cx);
                key("escape", w, cx);
                draw(w, cx);
                w.click("update-now", cx);
            })
            .unwrap();
        wait_for!(
            cx,
            v,
            |f| matches!(&f.panel,Panel::Updates{error:Some(message),..} if message.contains("模拟安装器"))
        );
        handle
            .update(cx, |_, w, cx| {
                draw(w, cx);
                assert!(w.try_find("install-update").is_some());
                assert!(v.read(cx).shared.borrow().update.ready.is_some());
                assert_eq!(v.read(cx).browser.tab(0).path, docs);
                key("escape", w, cx);
                v.read(cx).shared.borrow_mut().update = crate::updates::State::new();
            })
            .unwrap();
        eprintln!("Filepace update launch failure retained the window and verified download");
    }
    eprintln!("Filepace Explorer page smoke OK");
}
