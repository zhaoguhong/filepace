use super::*;

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let left = root.join("本地文稿/交付");
    let right = root.join("外置备份/交付");
    let source = root.join("压缩包");
    std::fs::create_dir(&source).unwrap();
    let packs = ["草稿-现场照片", "草稿-活动手册"];
    let originals = packs.map(|base| {
        let path = source.join(format!("{base}.zip"));
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        archive
            .start_file("README.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut archive, base.as_bytes()).unwrap();
        archive.finish().unwrap();
        std::fs::read(path).unwrap()
    });
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| {
                this.focus_pane(0);
                this.act(Action::Go(source.clone()), w, cx);
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && v.browser.entries(0).len() == 2);
    handle.update(cx,|_,w,cx|{
            view.update(cx, |this,cx|{
                assert_eq!(this.browser.entries(0).len(),2);
                this.act(Action::SelectAll,w,cx);
                this.act(Action::Unzip,w,cx);
            });
            draw(w,cx);
            w.click(("unzip-target",1usize),cx);
            assert!(matches!(&view.read(cx).panel,Panel::Extract{destination,sources,..} if destination==&right && sources.len()==2));
            capture("extract.png",w,cx);
            w.click("extract-all",cx);
        }).unwrap();
    // An engine completion can precede the UI's directory refresh. Wait
    // for that refresh before selecting the original archives for rename.
    wait_for!(cx, view, |v| !v.engine.has_active()
        && v.revision == v.engine.revision()
        && !v.browser.tab(0).loading
        && v.browser.entries(0).len() == 2);
    for (i, base) in packs.iter().enumerate() {
        assert_eq!(
            std::fs::read(source.join(format!("{base}.zip"))).unwrap(),
            originals[i]
        );
        assert_eq!(
            std::fs::read_to_string(right.join(base).join("README.txt")).unwrap(),
            *base
        );
    }
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| {
                this.act(Action::SelectAll, w, cx);
                this.act(Action::Rename, w, cx);
                assert!(matches!(this.panel, Panel::Batch(..)), "{}", this.message);
            });
            draw(w, cx);
            w.input("同名", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.press("enter", cx);
        })
        .unwrap();
    wait_for!(
        cx,
        view,
        |v| matches!(&v.panel,Panel::Batch(view) if view.ready().1.is_some())
    );
    handle
        .update(cx, |_, w, cx| {
            assert!(
                matches!(&view.read(cx).panel,Panel::Batch(batch) if batch.ready()==(None,Some(1)))
            );
            capture("rename-conflict.png", w, cx);
            w.click(("rename-mode", 1usize), cx);
            draw(w, cx);
            w.input("草稿-", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click("check-rename", cx);
        })
        .unwrap();
    wait_for!(
        cx,
        view,
        |v| matches!(&v.panel,Panel::Batch(view) if view.ready().0.is_some())
    );
    handle
        .update(cx, |_, w, cx| {
            assert!(
                matches!(&view.read(cx).panel,Panel::Batch(batch) if batch.ready()==(Some(2),None))
            );
            capture("rename.png", w, cx);
            w.click("apply-rename", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.engine.has_active());
    for (i, base) in packs.iter().enumerate() {
        assert!(!source.join(format!("{base}.zip")).exists());
        assert_eq!(
            std::fs::read(source.join(format!("{}.zip", base.trim_start_matches("草稿-"))))
                .unwrap(),
            originals[i]
        );
    }
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| this.act(Action::Undo, w, cx));
            assert!(matches!(view.read(cx).panel, Panel::UndoBatch(..)));
            capture("undo-rename.png", w, cx);
            w.click("confirm-undo", cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.engine.has_active());
    for (i, base) in packs.iter().enumerate() {
        assert_eq!(
            std::fs::read(source.join(format!("{base}.zip"))).unwrap(),
            originals[i]
        );
        assert!(
            !source
                .join(format!("{}.zip", base.trim_start_matches("草稿-")))
                .exists()
        );
    }
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |this, cx| this.act(Action::Layouts, w, cx));
            draw(w, cx);
            w.click("save-layout", cx);
            draw(w, cx);
            w.input("交付检查", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.press("enter", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            assert!(matches!(view.read(cx).panel, Panel::Layouts(_)));
            assert_eq!(
                view.read(cx).shared.borrow().profile.layouts[0].name,
                "交付检查"
            );
            key("escape", w, cx);
            view.update(cx, |this, cx| {
                this.act(Action::Go(left.clone()), w, cx);
                this.browser.search(0, "说明".into());
                this.act(Action::FullScan, w, cx);
                this.act(Action::SaveSearch, w, cx);
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading);
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).browser.entries(0).len(), 2);
            view.update(cx, |this, cx| {
                this.act(Action::View(View::Grid), w, cx);
                this.act(Action::Edit(Edit::Filter), w, cx);
            });
            draw(w, cx);
            w.input("副本", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            assert_eq!(view.read(cx).browser.entries(0).len(), 1);
            capture("filter-inline.png", w, cx);
            w.press("enter", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            assert_eq!(view.read(cx).browser.tab(0).filter, "副本");
            w.click(("clear-filter", 0usize), cx);
            assert_eq!(view.read(cx).browser.entries(0).len(), 2);
            assert_eq!(view.read(cx).browser.tab(0).search_text(), "说明");
            view.update(cx, |this, cx| this.act(Action::Layouts, w, cx));
            capture("layouts.png", w, cx);
            w.click(("update-saved", 0usize), cx);
            capture("layout-review.png", w, cx);
            w.click("commit-saved", cx);
            assert_eq!(
                view.read(cx).shared.borrow().profile.layouts[0]
                    .window
                    .left
                    .tabs[0]
                    .path,
                left
            );
            draw(w, cx);
            w.click(("rename-saved", 1usize), cx);
            draw(w, cx);
            w.input("所有说明", cx);
        })
        .unwrap();
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            w.click("commit-saved", cx);
            assert_eq!(
                view.read(cx).shared.borrow().profile.saved_searches[0]["name"],
                "所有说明"
            );
            draw(w, cx);
            w.click(("remove-saved", 0usize), cx);
            draw(w, cx);
            key("escape", w, cx);
            assert_eq!(view.read(cx).shared.borrow().profile.layouts.len(), 1);
            assert!(matches!(view.read(cx).panel, Panel::Layouts(_)));
            draw(w, cx);
            w.click(("remove-saved", 0usize), cx);
            draw(w, cx);
            w.click("commit-saved", cx);
            assert!(view.read(cx).shared.borrow().profile.layouts.is_empty());
            assert!(left.join("01-交付说明.txt").exists());
            key("escape", w, cx);
        })
        .unwrap();
}
