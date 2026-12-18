//! Navigation and its preferences use the same inventory, including offline
//! bookmarks. A disclosure changes expansion, never the visibility preference.
mod bookmarks;
mod manage;
mod menu;
mod sections;
mod tree;
pub(super) use tree::Tree;

use super::*;
use crate::profile::{Favorite, Profile};
pub(super) use bookmarks::PendingFavorite;
use bookmarks::Removal;
use gpui::{Div, FontWeight, Role, Stateful, TestSupportExt, component::menu::ContextMenuExt};
use sections::{Link, Section, sections};

fn outline(target: bool, el: Stateful<Div>, p: Palette) -> Stateful<Div> {
    el.when(target, |el| {
        el.relative().child(
            div()
                .absolute()
                .inset_0()
                .rounded_md()
                .border_1()
                .border_color(p.accent),
        )
    })
}

fn link_popup(
    el: Stateful<Div>,
    item: &Link,
    target: Option<&str>,
    cx: &Context<Files>,
) -> impl IntoElement + use<> {
    let owner = cx.weak_entity();
    let link = item.clone();
    outline(target == Some(&link.key), el, colors(cx))
        .test_support()
        .context_menu(move |menu, window, cx| menu::link_menu(&owner, &link, menu, window, cx))
        .occlude(true)
}

#[derive(Clone)]
struct Bookmark {
    favorite: Favorite,
    section: String,
    position: usize,
}

impl Render for Bookmark {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = colors(cx);
        row()
            .shadow_md()
            .rounded_md()
            .bg(p.surface)
            .p_2()
            .gap_2()
            .child(icon(
                sections::folder_icon(&self.favorite.path),
                15.,
                p.accent,
            ))
            .child(
                div()
                    .max_w(px(210.))
                    .truncate()
                    .child(self.favorite.name.clone()),
            )
    }
}

impl Files {
    // A secondary click outlines the shortcut without navigating or changing
    // the selection in either pane. No extra selection survives menu dismissal.
    pub(super) fn sidebar_popup_target(&self, w: &Window, cx: &App) -> Option<&str> {
        let (key, focus) = self.sidebar_popup.as_ref()?;
        let focus = focus.upgrade()?;
        (focus.is_focused(w) || focus.contains_focused(w, cx)).then_some(key.as_str())
    }

    pub(super) fn refresh_tags(&mut self, cx: &mut Context<Self>) {
        self.tag_load += 1;
        let request = self.tag_load;
        let dir = self.shared.borrow().dir.clone();
        let task = cx
            .background_executor()
            .spawn(async move { crate::tags::sidebar(&dir) });
        cx.spawn(async move |this, cx| {
            let reply = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.tag_load != request {
                    return;
                }
                match reply {
                    Ok(names) => this.tag_names = names,
                    Err(e) => this.message = e,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn change_sidebar(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Profile),
    ) {
        let mut app = self.shared.borrow_mut();
        change(&mut app.profile);
        app.save();
        drop(app);
        cx.refresh_windows();
    }

    fn collapse_section(&mut self, key: &str, cx: &mut Context<Self>) {
        self.change_sidebar(cx, |profile| profile.sidebar.toggle_collapsed(key));
    }

    fn bookmark_target(
        &self,
        el: Stateful<Div>,
        section: Option<&str>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = colors(cx);
        let id = section.unwrap_or("common");
        let dest = id.to_owned();
        let group = dest.clone();
        let label = self
            .shared
            .borrow()
            .profile
            .sidebar
            .groups
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.name.to_string())
            .unwrap_or_else(|| platform_label("个人收藏", "快速访问").into());
        let el = files::drag_hint(el, files::Target::Group(label), p).on_drop(cx.listener(
            move |this, drag: &files::Drag, _, cx| {
                if matches!(this.panel, Panel::None) {
                    this.add_bookmarks(
                        &dest,
                        drag.items()
                            .iter()
                            .filter(|(_, is_dir)| *is_dir)
                            .map(|(path, _)| path.clone()),
                        cx,
                    );
                }
            },
        ));
        // Only an explicit group accepts existing shortcuts. Dropping a private
        // favorite on blank space must never pin it in Finder or Quick Access.
        let Some(section) = section else {
            return el;
        };
        let heading = section.to_owned();
        el.drag_over::<Bookmark>(move |s, item, _, _| {
            if item.section == heading {
                s
            } else {
                s.bg(p.selected)
            }
        })
        .on_drop(cx.listener(move |this, item: &Bookmark, _, cx| {
            cx.stop_propagation();
            if matches!(this.panel, Panel::None) && item.section != group {
                this.move_bookmark(&item.favorite.path, &group, cx);
            }
        }))
    }

    fn sidebar_link(
        &self,
        item: &Link,
        compact: bool,
        target: Option<&str>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = colors(cx);
        let tab = self.browser.tab(self.browser.active_pane);
        let active = match &item.action {
            #[cfg(any(windows, test, feature = "ui-smoke"))]
            Action::Explorer(kind) => {
                matches!(&self.panel, Panel::Explorer(page) if page.kind == *kind)
            }
            _ if self.explorer_visible() => false,
            Action::Go(path) => {
                profile::bookmark_key(path) == profile::bookmark_key(&tab.path)
                    && tab.search.tag_filter().is_none()
            }
            Action::FilterTag(name, color) => {
                tab.search.tag_filter() == Some((name.as_str(), *color))
            }
            _ => false,
        };
        let action = item.action.clone();
        let mut el = row()
            .id(format!("sidebar-link-{}", item.key))
            .role(Role::Button)
            .aria_label(item.path_hint.as_ref().map_or_else(
                || item.title.clone(),
                |path| format!("{} · {path}", item.title),
            ))
            .aria_selected(active)
            .rounded(p.radius)
            .h(px(item.height()))
            .px(px(10.))
            .gap(px(9.))
            .flex_shrink_0()
            .cursor_pointer()
            .when_some(item.space, |el, space| el.aria_description(space.summary()))
            .when(active, |s| s.bg(p.selected).text_color(p.accent))
            .when(!active, |s| s.hover(move |s| s.bg(p.hover)))
            .when_some(
                item.tree_path().filter(|_| self.tree.enabled),
                |el, path| self.folder_control(el, item, path, cx),
            )
            .when(
                self.tree.enabled && !compact && !item.computer() && item.tree_path().is_none(),
                |el| el.pl(px(24.)).gap(px(5.)),
            )
            .when(item.computer(), |el| {
                let expanded = !self.shared.borrow().profile.sidebar.collapsed("locations");
                el.pl(px(2.)).gap(px(5.)).child(
                    row()
                        .id("disclose-locations")
                        .w(px(17.))
                        .h(px(25.))
                        .justify_center()
                        .role(Role::Button)
                        .aria_expanded(expanded)
                        .aria_label(if expanded {
                            "收起此电脑"
                        } else {
                            "展开此电脑"
                        })
                        .rounded_sm()
                        .hover(move |s| s.bg(p.muted.opacity(0.13)))
                        .child(icon(
                            if expanded {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            13.,
                            p.muted,
                        ))
                        .on_click(cx.listener(|this, _, w, cx| {
                            cx.stop_propagation();
                            this.focus.focus(w, cx);
                            this.collapse_section("locations", cx);
                        }))
                        .test_support(),
                )
            })
            .child(item.symbol(p, active))
            .when(compact, |el| {
                let title = item.title.clone();
                el.px_0()
                    .min_w_0()
                    .flex_1()
                    .max_w(px(30.))
                    .justify_center()
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                    })
            })
            .when(!compact, |el| {
                el.child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(item.title.clone()))
                        .when_some(item.path_hint.clone(), |el, path| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .truncate()
                                    .text_ellipsis_middle()
                                    .child(path),
                            )
                        })
                        .when_some(item.space, |el, space| {
                            el.child(
                                div()
                                    .id(format!("space-{}", item.key))
                                    .mt(px(4.))
                                    .h(px(3.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(p.muted.opacity(0.20))
                                    .child(
                                        div()
                                            .id(format!("used-{}", item.key))
                                            .h_full()
                                            .w(gpui::relative(space.used_fraction()))
                                            .rounded_full()
                                            .bg(if space.used_fraction() >= 0.9 {
                                                p.danger
                                            } else {
                                                p.accent
                                            })
                                            .test_support(),
                                    )
                                    .test_support(),
                            )
                        }),
                )
            })
            .on_click(cx.listener(move |this, _, w, cx| this.act(action.clone(), w, cx)));
        #[cfg(any(windows, test, feature = "ui-smoke"))]
        if matches!(item.action, Action::Place(_)) {
            el = el.tooltip(|w, cx| {
                gpui::component::tooltip::Tooltip::new("在资源管理器中打开").build(w, cx)
            });
        }
        if let Some(path) = item.folder_path() {
            el = self.drop_target(el, path.to_owned(), cx);
        }
        #[cfg(target_os = "macos")]
        if matches!(item.action, Action::Finder(_)) {
            el = el.tooltip(|w, cx| {
                gpui::component::tooltip::Tooltip::new("在访达中打开").build(w, cx)
            });
        }
        if let Action::Go(path) = &item.action {
            use gpui::component::tooltip::Tooltip;
            let path = path.display().to_string();
            let space = item.space;
            let name = item.title.clone();
            el = el.tooltip(move |w, cx| {
                let Some(space) = space else {
                    return Tooltip::new(path.clone()).build(w, cx);
                };
                let heading = format!("{name}  ·  {path}");
                Tooltip::element(move |_, cx| {
                    col()
                        .id("volume-tooltip")
                        .max_w(px(376.))
                        .py_1()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(heading.clone()),
                        )
                        .child(div().text_color(colors(cx).muted).child(space.summary()))
                        .test_support()
                })
                .build(w, cx)
            });
        }
        #[cfg(target_os = "macos")]
        if let Some(target) = &item.eject
            && let Action::Go(path) = &item.action
        {
            let label = format!("推出「{}」 · {}", item.title, path.display());
            let busy = self.shared.borrow().system.ejecting.as_ref() == Some(target);
            let target = target.clone();
            el = el.pr(px(4.)).child(
                small_icon(
                    format!("eject-{}", item.key),
                    if busy { "loader" } else { "eject" },
                    &label,
                    p,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.eject_volume(target.clone(), cx);
                }))
                .test_support(),
            );
        }
        if let Some(path) = item.bookmark() {
            let section = item.section().to_owned();
            let position = item.position;
            let favorite = Bookmark {
                favorite: Favorite {
                    name: item.title.clone(),
                    path: path.to_owned(),
                },
                section: section.clone(),
                position,
            };
            let path = path.to_owned();
            el = el
                .on_drag(favorite, |fav, _, _, cx| cx.new(|_| fav.clone()))
                .drag_over::<Bookmark>(move |s, drag, _, _| {
                    if drag.section != section || drag.position == position {
                        return s;
                    }
                    let s = s.border_color(p.accent);
                    if drag.position < position {
                        s.border_b_2()
                    } else {
                        s.border_t_2()
                    }
                })
                .on_drop(cx.listener(move |this, item: &Bookmark, _, cx| {
                    cx.stop_propagation();
                    if !matches!(this.panel, Panel::None) && !this.explorer_visible() {
                        return;
                    }
                    let source = &item.favorite.path;
                    let (from, to) = {
                        let app = this.shared.borrow();
                        if !app.profile.has_bookmark(&path) {
                            return;
                        }
                        let prefs = &app.profile.sidebar;
                        (
                            prefs.group_of(source).to_owned(),
                            prefs.group_of(&path).to_owned(),
                        )
                    };
                    if from == to {
                        this.reorder_favorite(source, &path, cx);
                    } else {
                        this.move_bookmark(source, &to, cx);
                    }
                }));
        } else if let Action::FilterTag(name, color) = &item.action {
            let tag = (name.clone(), *color);
            el = files::drag_hint(el, files::Target::Tag(tag.0.clone()), p).on_drop(cx.listener(
                move |this, drag: &files::Drag, _, cx| {
                    if !matches!(this.panel, Panel::None) {
                        return;
                    }
                    let dir = this.shared.borrow().dir.clone();
                    let paths = drag.items().iter().map(|(p, _)| p.clone()).collect();
                    this.submitted(crate::tags::edit(
                        &this.engine,
                        &dir,
                        paths,
                        [tag.clone()].into(),
                        vec![],
                    ));
                    cx.notify();
                },
            ));
        }
        link_popup(el, item, target, cx)
    }

    #[cfg(target_os = "macos")]
    fn eject_volume(&mut self, target: crate::favorites::eject::Target, cx: &mut Context<Self>) {
        let mut desktop = self.shared.borrow_mut();
        if desktop.system.ejecting.is_some() {
            self.message = "正在推出磁盘，请稍候".into();
            return;
        }
        if desktop.engine.tasks().iter().any(|t| t.active()) {
            self.message = "请等待文件任务完成后再推出磁盘".into();
            return;
        }
        desktop.system.ejecting = Some(target.clone());
        drop(desktop);
        cx.refresh_windows();
        let shared = self.shared.clone();
        let task = cx
            .background_executor()
            .spawn(async move { target.eject() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            {
                let mut desktop = shared.borrow_mut();
                desktop.system.ejecting = None;
                desktop.system.refresh();
            }
            let _ = this.update(cx, |this, cx| {
                this.message = result.err().unwrap_or_else(|| "磁盘已推出".into());
                crate::favorites::poll(&this.shared, cx);
                cx.refresh_windows();
            });
        })
        .detach();
    }

    fn sidebar_section(
        &self,
        section: &Section,
        compact: bool,
        target: Option<&str>,
        profile: &Profile,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = colors(cx);
        let id = section.id.clone();
        let expanded = section.expanded(profile);
        let visible = section
            .links
            .iter()
            .filter(|l| l.visible(profile))
            .collect::<Vec<_>>();
        let computer = visible.first().is_some_and(|link| link.computer());
        if section.inline() || computer {
            let mut body = col().id(format!("group-{id}")).flex_shrink_0().mt(px(6.));
            for link in visible {
                if link.computer() {
                    body = body.child(self.sidebar_link(link, false, target, cx));
                } else if expanded {
                    let mut children = col()
                        .id(format!("branch-{}", link.key))
                        .flex_shrink_0()
                        .when(computer, |el| el.pl(px(15.)))
                        .child(self.sidebar_link(link, false, target, cx));
                    children = self.tree_rows(children, link, target, cx);
                    body = body.child(children);
                }
            }
            return body;
        }
        let tools = id == "tools";
        let header = row()
            .id(format!("disclose-{id}"))
            .role(Role::Button)
            .aria_label(section.title.clone())
            .aria_expanded(expanded)
            .h(px(29.))
            .px(px(5.))
            .gap_1()
            .rounded_md()
            .flex_1()
            .min_w_0()
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.muted)
            .child(icon(
                if expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
                p.muted,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(section.title.clone()),
            )
            .when(!expanded && !visible.is_empty(), |el| {
                el.child(
                    div()
                        .pr_1()
                        .font_weight(FontWeight::NORMAL)
                        .child(visible.len().to_string()),
                )
            })
            .on_click(cx.listener(move |this, _, w, cx| {
                this.focus.focus(w, cx);
                this.collapse_section(&id, cx);
            }));
        let owner = cx.weak_entity();
        let key = section.id.clone();
        let group = section.bookmarks;
        let header = outline(target == Some(key.as_str()), header, p)
            .test_support()
            .context_menu(move |menu, _, cx| menu::section_menu(&owner, &key, group, menu, cx))
            .occlude(true);
        let mut heading = row().gap_1().flex_shrink_0().child(header);
        if section.bookmarks {
            let group = section.id.clone();
            let path = self.browser.tab(self.browser.active_pane).path.clone();
            let saved = profile.has_bookmark(&path);
            let in_group = saved
                && profile.sidebar.group_of(&path) == section.id
                && profile.sidebar.favorite_visible(&path);
            let label = if saved {
                "将当前目录的收藏移到此组"
            } else {
                "收藏当前目录到此组"
            };
            if !in_group {
                heading = heading.child(
                    small_icon(format!("add-to-{group}"), "plus", label, p).on_click(cx.listener(
                        move |this, _, _, cx| this.add_bookmarks(&group, [path.clone()], cx),
                    )),
                );
            }
        } else if section.id == "tags" {
            heading = heading.child(
                small_icon("tag-settings", "sliders-horizontal", "管理标签显示", p).on_click(
                    cx.listener(|this, _, w, cx| {
                        this.sidebar_tab = "tags".into();
                        this.act(Action::ManageSidebar, w, cx);
                    }),
                ),
            );
        }
        let mut body = col()
            .id(format!("group-{}", section.id))
            .rounded_md()
            .flex_shrink_0()
            .when(!tools, |s| s.mt(px(6.)))
            .child(heading);
        if expanded {
            if visible.is_empty() {
                let id = section.id.clone();
                let hint = if section.bookmarks && section.links.is_empty() {
                    "拖入文件夹"
                } else {
                    "管理显示项目"
                };
                body = body.child(
                    button(format!("empty-{id}"), "", hint, p)
                        .justify_start()
                        .pl_6()
                        .text_xs()
                        .text_color(p.muted)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.sidebar_tab = id.clone();
                            this.act(Action::ManageSidebar, w, cx);
                        })),
                );
            } else {
                if compact && visible.iter().any(|link| link.swatch()) {
                    body = body.child(
                        row().flex_shrink_0().children(
                            visible
                                .iter()
                                .filter(|link| link.swatch())
                                .map(|link| self.sidebar_link(link, true, target, cx)),
                        ),
                    );
                }
                if compact {
                    let items = visible
                        .into_iter()
                        .filter(|l| !l.swatch())
                        .map(|link| self.sidebar_link(link, false, target, cx));
                    body = body.child(
                        col()
                            .id("custom-tags")
                            .max_h(px(90.))
                            .overflow_y_scroll()
                            .children(items),
                    );
                } else {
                    for link in visible {
                        body = body.child(self.sidebar_link(link, false, target, cx));
                        body = self.tree_rows(body, link, target, cx);
                    }
                }
            }
        }
        if section.bookmarks {
            self.bookmark_target(body, Some(&section.id), cx)
        } else {
            body
        }
    }

    pub(super) fn sidebar(&mut self, window: &Window, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let app = self.shared.borrow();
        let profile = &app.profile;
        let list = sections(&app, &self.tag_names);
        let side = self.browser.active_pane;
        self.tree.prepare(
            &list,
            profile,
            side,
            &self.browser.tab(side).path,
            self.browser.show_hidden,
        );
        let target = self.sidebar_popup_target(window, cx);
        let heading = row()
            .h(px(TOOLBAR_HEIGHT))
            .pl(px(1.))
            .pr_1()
            .gap(px(3.))
            .flex_shrink_0()
            .child(app_icon(32.))
            .when(self.sidebar_width() >= 177., |el| {
                el.child(
                    div()
                        .ml_1()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Filepace"),
                )
            })
            .child(div().flex_1())
            .child(
                small_icon("sidebar-settings", "sliders-horizontal", "侧栏设置", p)
                    .on_click(cx.listener(|this, _, w, cx| this.act(Action::ManageSidebar, w, cx)))
                    .test_support(),
            )
            .child(
                small_icon("collapse", "panel-left", "收起侧栏", p)
                    .on_click(cx.listener(|this, _, w, cx| this.act(Action::Sidebar, w, cx))),
            );
        let mut links = col()
            .id("sidebar-places")
            .track_scroll(&self.tree.scroll)
            .flex_1()
            .overflow_y_scroll()
            .pb_2();
        let mut footer = col()
            .flex_shrink_0()
            .py_1()
            .border_t_1()
            .border_color(p.line);
        let shortcuts = list
            .iter()
            .find(|s| s.id == "footer" && profile.sidebar.visible(&s.id));
        let shortcut = |key: &str| {
            shortcuts?
                .links
                .iter()
                .find(|l| l.key == key && l.enabled(profile))
        };
        let mut add = shortcut("footer:new-group");
        let after_groups = list.iter().rposition(|s| s.bookmarks).map_or(0, |i| i + 1);
        // Keep the compact footer when only bookmarks or upper sections move.
        let ordered = !list
            .iter()
            .rev()
            .take(3)
            .map(|s| s.id.as_str())
            .eq(["footer", "tools", "tags"]);
        // Reserve room for the standard colors even when a long list of
        // bookmarks would push the tag section below the fold.
        let mut height = TOOLBAR_HEIGHT + 9. + 8. + self.tree.added_height();
        if add.is_some() {
            height += 34.;
        }
        if app.update.release.is_some() {
            height += 30.;
        }
        for section in &list {
            if !section.shown(profile) {
                continue;
            }
            if section.id == "footer" {
                height += 30.
                    + if profile.sidebar.visible("footer:trash") {
                        30.
                    } else {
                        0.
                    };
                continue;
            }
            let computer = section
                .links
                .first()
                .is_some_and(|link| link.computer() && link.visible(profile));
            if section.inline() || computer {
                height += 6.
                    + section
                        .links
                        .iter()
                        .filter(|link| {
                            link.visible(profile) && (link.computer() || section.expanded(profile))
                        })
                        .map(Link::height)
                        .sum::<f32>();
                continue;
            }
            height += if section.id == "tools" { 29. } else { 35. };
            if section.id == "tags" || !profile.sidebar.collapsed(&section.id) {
                let rows = section
                    .links
                    .iter()
                    .filter(|link| link.visible(profile))
                    .map(Link::height)
                    .sum::<f32>();
                height += rows.max(30.);
            }
        }
        let compact = height > f32::from(window.viewport_size().height);
        let mut tag_strip = None;
        for (index, section) in list.iter().enumerate() {
            if index == after_groups
                && let Some(link) = add.take()
            {
                let button = self
                    .control(
                        "new-sidebar-group",
                        link.icon,
                        &link.title,
                        link.action.clone(),
                        cx,
                    )
                    .mt_1()
                    .justify_start()
                    .pl(px(10.))
                    .text_color(p.muted);
                links = links.child(link_popup(button, link, target, cx));
            }
            if !section.shown(profile) {
                continue;
            }
            match section.id.as_str() {
                "tags" if compact && !ordered => {
                    tag_strip = Some(self.sidebar_section(section, true, target, profile, cx))
                }
                "tools" if !ordered => {
                    footer = footer.child(self.sidebar_section(section, false, target, profile, cx))
                }
                "footer" => {
                    if let Some(link) = shortcut("footer:trash") {
                        let button = self
                            .control(
                                "sidebar-trash",
                                link.icon,
                                &link.title,
                                link.action.clone(),
                                cx,
                            )
                            .justify_start()
                            .pl(px(10.));
                        footer = footer.child(link_popup(button, link, target, cx));
                    }
                    let tasks = shortcut("footer:tasks");
                    let settings = shortcut("footer:settings");
                    if tasks.is_some() || settings.is_some() {
                        let mut controls = row().gap_1();
                        if let Some(link) = tasks {
                            let count = self.tasks.iter().filter(|t| t.active()).count();
                            let button = self
                                .control(
                                    "sidebar-tasks",
                                    link.icon,
                                    &link.title,
                                    link.action.clone(),
                                    cx,
                                )
                                .justify_start()
                                .min_w_0()
                                .flex_1()
                                .flex_shrink(1.)
                                .when(count > 0, |el| {
                                    el.child(div().text_color(p.accent).child(count.to_string()))
                                });
                            controls = controls.child(link_popup(button, link, target, cx));
                        }
                        if let Some(link) = settings {
                            let label = if tasks.is_some() && self.sidebar_width() < 200. {
                                ""
                            } else {
                                &link.title
                            };
                            let button = self
                                .control("sidebar-pref", link.icon, label, link.action.clone(), cx)
                                .aria_label(link.title.clone());
                            controls = controls.child(link_popup(button, link, target, cx));
                        }
                        footer = footer.child(controls);
                    }
                }
                _ => links = links.child(self.sidebar_section(section, false, target, profile, cx)),
            }
        }
        let links = self.bookmark_target(links, None, cx);
        col()
            .relative()
            .w(px(self.sidebar_width()))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.line)
            .px(px(10.))
            .child(heading)
            .child(links)
            .when_some(tag_strip, |el, tags| el.child(tags.mb_1()))
            .when_some(app.update.release.as_ref(), |el, release| {
                el.child(
                    button(
                        "new-release",
                        "download",
                        &format!(
                            "{} {}",
                            if app.update.installing() {
                                "正在安装"
                            } else if app.update.ready.is_some() {
                                "更新已就绪"
                            } else if app.update.downloading() {
                                "正在下载"
                            } else {
                                "更新至"
                            },
                            release.version
                        ),
                        p,
                    )
                    .bg(p.selected)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.show_updates(w, cx);
                    })),
                )
            })
            .when(
                (!ordered && profile.sidebar.visible("tools")) || profile.sidebar.visible("footer"),
                |s| s.child(footer),
            )
    }
}

fn small_icon(id: impl Into<gpui::ElementId>, key: &str, label: &str, p: Palette) -> Stateful<Div> {
    glyph(id, key, label, p)
        .min_w(px(25.))
        .w(px(25.))
        .h(px(25.))
        .px_0()
}
