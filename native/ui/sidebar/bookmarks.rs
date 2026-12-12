//! Manage bookmark membership and system pinning. Every pending confirmation
//! is checked against the latest shared profile before changing a system pin.
use super::*;

/// Choose the operation from the actual pin state, never just the group
/// name. A pin filed in a local group is still a system favorite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Removal {
    Forget,
    Return,
    Unpin,
}

impl Removal {
    pub(super) fn for_path(app: &Desktop, path: &Path) -> Self {
        if app.system.active(&app.profile) && app.profile.is_pinned(path) {
            if app.profile.sidebar.group_of(path) == "common" {
                Self::Unpin
            } else {
                Self::Return
            }
        } else {
            Self::Forget
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Unpin if cfg!(windows) => "从快速访问取消固定",
            Self::Unpin => "从访达个人收藏移除",
            Self::Return => "移回个人收藏",
            Self::Forget => "移除收藏",
        }
    }
}

impl Files {
    pub(in crate::ui) fn toggle_favorite(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let mut app = self.shared.borrow_mut();
        if app.system.active(&app.profile) {
            let pinned = app.profile.is_pinned(&path);
            if !app.profile.sidebar.sync_explained {
                drop(app);
                self.ask_favorite(vec![path], !pinned, cx);
                return;
            }
            app.system.queue(path, !pinned);
            drop(app);
            crate::favorites::poll(&self.shared, cx);
            cx.refresh_windows();
            return;
        }
        drop(app);
        self.change_sidebar(cx, |profile| {
            if profile.has_bookmark(&path) {
                profile.remove_bookmark(&path);
            } else if profile.sidebar.assign(&path, "common").is_ok() {
                profile.favorites.push(Favorite {
                    name: name(&path),
                    path,
                });
            }
        });
    }

    pub(super) fn remove_favorite(
        &mut self,
        path: &Path,
        expected: Removal,
        cx: &mut Context<Self>,
    ) {
        let mut app = self.shared.borrow_mut();
        // Another window or a Finder refresh may have moved or removed this
        // shortcut while the menu was open. Never turn a local action into
        // an OS write, or re-add a shortcut that no longer exists.
        if !app.profile.has_bookmark(path) || Removal::for_path(&app, path) != expected {
            self.message = "收藏已更改，请重新选择".into();
            cx.notify();
            return;
        }
        match expected {
            Removal::Unpin => {
                if !app.profile.sidebar.sync_explained {
                    drop(app);
                    self.ask_favorite(vec![path.to_owned()], false, cx);
                    return;
                }
                app.system.queue(path.to_owned(), false);
                drop(app);
                crate::favorites::poll(&self.shared, cx);
            }
            Removal::Return | Removal::Forget => {
                if expected == Removal::Return {
                    let _ = app.profile.sidebar.assign(path, "common");
                    self.message = "已移回个人收藏".into();
                } else {
                    app.profile.remove_bookmark(path);
                    self.message = "已移除收藏，原文件夹保留在原处".into();
                }
                app.save();
            }
        }
        cx.refresh_windows();
    }

    pub(super) fn follow_system_order(&mut self, cx: &mut Context<Self>) {
        let mut app = self.shared.borrow_mut();
        app.profile.sidebar.local_order = false;
        app.system.refresh();
        app.save();
        drop(app);
        crate::favorites::poll(&self.shared, cx);
        cx.refresh_windows();
    }

    pub(super) fn reorder_favorite(&mut self, path: &Path, target: &Path, cx: &mut Context<Self>) {
        let mut app = self.shared.borrow_mut();
        if app.profile.reorder_bookmark(path, target) {
            app.save();
            self.message = "已调整收藏顺序，仅在 Filepace 中生效".into();
            cx.refresh_windows();
        }
    }

    pub(super) fn add_bookmarks(
        &mut self,
        id: &str,
        paths: impl IntoIterator<Item = PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let mut app = self.shared.borrow_mut();
        let Some(group) = app.profile.sidebar.groups.iter().find(|g| g.id == id) else {
            self.message = "该分组已不存在".into();
            return;
        };
        let label = group.name.clone();
        let paths = paths
            .into_iter()
            .filter(|p| p.is_absolute() && p.to_str().is_some())
            .collect::<Vec<_>>();
        if id == "common"
            && app.system.active(&app.profile)
            && !app.profile.sidebar.sync_explained
            && paths.iter().any(|p| !app.profile.is_pinned(p))
        {
            drop(app);
            self.ask_favorite(paths, true, cx);
            return;
        }
        let mut count = 0;
        let mut queued = false;
        for path in paths {
            if id == "common" && app.system.active(&app.profile) && !app.profile.is_pinned(&path) {
                app.system.queue(path, true);
                queued = true;
                continue;
            }
            let profile = &mut app.profile;
            if profile.sidebar.assign(&path, id).is_err() {
                break;
            }
            if !profile.has_bookmark(&path) {
                profile.favorites.push(Favorite {
                    name: name(&path),
                    path,
                });
            }
            count += 1;
        }
        if count > 0 {
            app.save()
        }
        drop(app);
        if queued {
            crate::favorites::poll(&self.shared, cx);
        }
        self.message = if queued {
            String::new()
        } else if count == 0 {
            "只能将文件夹加入收藏分组".into()
        } else {
            format!("已将 {count} 个文件夹加入「{label}」")
        };
        cx.refresh_windows();
    }

    pub(super) fn move_bookmark(&mut self, path: &Path, id: &str, cx: &mut Context<Self>) {
        if self.shared.borrow().profile.has_bookmark(path) {
            self.add_bookmarks(id, [path.to_owned()], cx);
        } else {
            self.message = "此收藏已被移除".into();
        }
    }
}

/// A confirmation can outlive a Finder refresh or an edit in a second
/// window. Do not apply it to a shortcut whose membership has changed.
pub(in crate::ui) struct PendingFavorite {
    pub(in crate::ui) path: PathBuf,
    group: Option<String>,
    pinned: bool,
}

impl PendingFavorite {
    fn new(path: PathBuf, profile: &Profile) -> Self {
        Self {
            group: profile
                .has_bookmark(&path)
                .then(|| profile.sidebar.group_of(&path).to_owned()),
            pinned: profile.is_pinned(&path),
            path,
        }
    }

    fn current(&self, profile: &Profile) -> bool {
        self.pinned == profile.is_pinned(&self.path)
            && self.group.as_deref()
                == profile
                    .has_bookmark(&self.path)
                    .then(|| profile.sidebar.group_of(&self.path))
    }
}

impl Files {
    fn ask_favorite(&mut self, paths: Vec<PathBuf>, pin: bool, cx: &mut Context<Self>) {
        let manage = matches!(self.panel, Panel::Settings(SettingsPage::Sidebar));
        let entries = {
            let app = self.shared.borrow();
            paths
                .into_iter()
                .map(|path| PendingFavorite::new(path, &app.profile))
                .collect()
        };
        self.panel = Panel::SystemFavorite {
            entries,
            pin,
            manage,
        };
        cx.notify();
    }

    fn confirm_favorite(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Panel::SystemFavorite {
            entries,
            pin,
            manage,
        } = std::mem::take(&mut self.panel)
        else {
            return;
        };
        self.dismiss(w, cx);
        if manage {
            self.show_settings(SettingsPage::Sidebar, w, cx);
        }
        let mut app = self.shared.borrow_mut();
        if !app.system.active(&app.profile) {
            self.message = "收藏同步已关闭，未更改系统收藏".into();
            return;
        }
        if !entries.iter().all(|e| e.current(&app.profile)) {
            self.message = "收藏已变更，未同步到系统。请重新选择。".into();
            return;
        }
        app.profile.sidebar.sync_explained = true;
        app.writer.schedule();
        let paths = entries.into_iter().map(|e| e.path);
        if pin {
            drop(app);
            self.add_bookmarks("common", paths, cx);
        } else {
            for path in paths {
                if app.profile.has_bookmark(&path) && app.profile.is_pinned(&path) {
                    app.system.queue(path, false);
                }
            }
            drop(app);
            crate::favorites::poll(&self.shared, cx);
        }
        cx.refresh_windows();
    }

    pub(in crate::ui) fn favorite_warning(
        &self,
        entries: &[PendingFavorite],
        pin: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let place = if cfg!(windows) {
            "资源管理器的快速访问"
        } else {
            "访达的个人收藏"
        };
        let count = entries.len();
        let action = if pin {
            format!("将 {count} 个文件夹添加到{place}？")
        } else {
            format!("从{place}移除这 {count} 个文件夹？")
        };
        col().p_4().gap_3()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(action))
            .children(entries.iter().take(4).map(|entry|div().text_xs().text_color(p.muted)
                .child(entry.path.display().to_string())))
            .when(count>4,|el|el.child(format!("其余 {} 项",count-4)))
            .child("这不会移动或删除文件。此后，添加和取消个人收藏也会同步到系统。你可以在「设置」的「侧栏」页关闭同步。")
            .child(row().gap_2().justify_end()
                .child(button("stop-favorite","","取消",p).on_click(cx.listener(|this,_,w,cx|this.cancel_overlay(w,cx))).test_support())
                .child(button("allow-favorite","",if pin {"添加并同步"} else {"移除并同步"},p)
                    .bg(p.selected).text_color(p.accent)
                    .on_click(cx.listener(|this,_,w,cx|this.confirm_favorite(w,cx))).test_support()))
    }
}
