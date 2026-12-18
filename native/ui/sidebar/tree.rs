//! One lens on real directories, independent of pane history. Only a visible
//! disclosure subscribes to a listing. A click or a drop uses the exact path
//! from that row, never the current selection.
use super::*;
use gpui::{DragMoveEvent, ExternalPaths, ScrollHandle};
use std::{
    collections::{BTreeSet, HashMap},
    time::Instant,
};

const PAGE: usize = 48;
pub(super) type Branch = (PathBuf, PathBuf);

enum Child {
    Folder(Box<Link>),
    Status {
        depth: usize,
        parent: PathBuf,
        text: &'static str,
        retry: bool,
    },
    More {
        depth: usize,
        parent: PathBuf,
        remaining: usize,
    },
}

struct Hover {
    key: Branch,
    bounds: Bounds<gpui::Pixels>,
    since: Instant,
}

#[derive(PartialEq, Eq)]
struct Snapshot {
    roots: Vec<PathBuf>,
    open: BTreeSet<Branch>,
    hidden: bool,
}

#[derive(Default)]
pub(in crate::ui) struct Tree {
    snapshot: Option<Snapshot>,
    pub(in crate::ui) cache: crate::browser::TreeCache,
    rows: HashMap<PathBuf, Vec<Child>>,
    pages: HashMap<PathBuf, usize>,
    // Following navigation is local to this window. Never rewrite the
    // user's manual disclosures just because focus switched to another pane.
    followed: Option<(usize, Branch)>,
    automatic: BTreeSet<Branch>,
    reveal: Option<Branch>,
    hover: Option<Hover>,
    pub(in crate::ui) scroll: ScrollHandle,
    pub(super) enabled: bool,
}

impl Link {
    pub(super) fn tree_path(&self) -> Option<&Path> {
        self.folder_path().filter(|_| !self.quick_access)
    }

    pub(super) fn folder_path(&self) -> Option<&Path> {
        if let Action::Go(path) = &self.action
            && self.key != "locations:computer"
        {
            Some(path)
        } else {
            None
        }
    }
}

fn route(roots: &[PathBuf], active: &Path) -> Option<Branch> {
    let current = profile::bookmark_key(active);
    roots
        .iter()
        .filter_map(|root| {
            let key = profile::bookmark_key(root);
            current
                .starts_with(&key)
                .then(|| (key.into_owned(), current.to_path_buf()))
        })
        .max_by_key(|(root, _)| root.components().count())
}

fn key(root: &Path, path: &Path) -> Branch {
    (
        profile::bookmark_key(root).into_owned(),
        profile::bookmark_key(path).into_owned(),
    )
}

impl Tree {
    pub(in crate::ui) fn suspend(&mut self) {
        if !self.enabled {
            return;
        }
        self.snapshot = None;
        self.cache.subscribe(Vec::new());
        self.rows.clear();
        self.hover = None;
        self.followed = None;
        self.automatic.clear();
        self.reveal = None;
        self.enabled = false;
    }

    pub(super) fn prepare(
        &mut self,
        sections: &[Section],
        profile: &Profile,
        side: usize,
        active: &Path,
        hidden: bool,
    ) {
        let prefs = &profile.sidebar;
        if !prefs.tree_enabled {
            self.suspend();
            return;
        }
        self.enabled = true;
        let roots: Vec<_> = sections
            .iter()
            .filter(|s| prefs.visible(&s.id) && s.expanded(profile))
            .flat_map(|s| &s.links)
            .filter(|link| link.visible(profile))
            .filter_map(|link| link.tree_path().map(Path::to_owned))
            .collect();
        let followed = if prefs.follow_folder {
            route(&roots, active).map(|r| (side, r))
        } else {
            None
        };
        let route_changed = self.followed != followed;
        if route_changed {
            self.automatic.clear();
            self.reveal = followed.as_ref().map(|(_, branch)| branch.clone());
            if let Some((_, (root, target))) = &followed {
                for path in target
                    .ancestors()
                    .skip(1)
                    .take_while(|p| p.starts_with(root))
                {
                    self.automatic.insert((root.clone(), path.to_owned()));
                }
            }
            self.followed = followed;
        }
        // The GPUI render loop also runs on hovers, typing and animations.
        // Reuse the paged rows until a disclosure, route or listing changes.
        let snapshot = Snapshot {
            roots,
            open: prefs.expanded.union(&self.automatic).cloned().collect(),
            hidden,
        };
        if !self.cache.take_changed() && !route_changed && self.snapshot.as_ref() == Some(&snapshot)
        {
            return;
        }
        self.rows.clear();
        let mut watch = Vec::new();
        for (index, root) in snapshot.roots.iter().enumerate() {
            if !snapshot.open.contains(&key(root, root)) {
                continue;
            }
            let mut branch = Layout {
                tree: self,
                open: &snapshot.open,
                hidden,
                root,
                root_id: index,
                rows: vec![],
                watch: &mut watch,
            };
            branch.visit(root, 1);
            let rows = branch.rows;
            self.rows.insert(root.clone(), rows);
        }
        self.pages.retain(|path, _| watch.contains(path));
        self.cache.subscribe(watch);
        self.snapshot = Some(snapshot);
    }

    pub(super) fn added_height(&self) -> f32 {
        self.rows.values().map(|rows| rows.len() as f32 * 27.).sum()
    }

    fn manual(&mut self, branch: &Branch, open: bool, prefs: &mut profile::Sidebar) {
        let (root, path) = branch;
        self.reveal = None;
        if open {
            if root.to_str().is_some() && path.to_str().is_some() {
                // Persist its parents too, even if they were auto-opened.
                for parent in path.ancestors().take_while(|p| p.starts_with(root)) {
                    prefs.expanded.insert((root.clone(), parent.to_owned()));
                }
            } else {
                self.automatic.insert(branch.clone());
            }
        } else {
            self.automatic
                .retain(|(r, p)| r != root || !p.starts_with(path));
            prefs.expanded.remove(branch);
        }
    }

    pub(in crate::ui) fn drag_position(&mut self, pos: gpui::Point<gpui::Pixels>) {
        if self
            .hover
            .as_ref()
            .is_some_and(|h| !h.bounds.contains(&pos))
        {
            self.hover = None;
        }
    }

    fn consider(&mut self, branch: &Branch, bounds: Bounds<gpui::Pixels>, w: &mut Window) {
        if self.hover.as_ref().is_none_or(|h| h.key != *branch) {
            self.hover = Some(Hover {
                key: branch.clone(),
                bounds,
                since: Instant::now(),
            });
        }
        w.refresh();
    }
}

struct Layout<'a> {
    tree: &'a Tree,
    open: &'a BTreeSet<Branch>,
    hidden: bool,
    root: &'a Path,
    root_id: usize,
    rows: Vec<Child>,
    watch: &'a mut Vec<PathBuf>,
}

impl Layout<'_> {
    fn visit(&mut self, parent: &Path, depth: usize) {
        self.watch.push(parent.to_owned());
        let listing = self.tree.cache.children(parent);
        let limit = self.tree.pages.get(parent).copied().unwrap_or(PAGE);
        let mut shown = 0;
        let mut remaining = 0;
        let hidden = self.hidden;
        let parent_key = profile::bookmark_key(parent);
        let root_key = profile::bookmark_key(self.root);
        let is_child = |(r, p): &Branch| r == &*root_key && p.parent() == Some(&parent_key);
        let children: BTreeSet<_> = self
            .open
            .iter()
            .filter(|b| is_child(b))
            .map(|b| b.1.as_path())
            .collect();
        let target = self
            .tree
            .followed
            .as_ref()
            .filter(|(_, b)| is_child(b))
            .map(|(_, b)| b.1.as_path());
        for entry in listing.rows.iter().filter(|e| hidden || !e.hidden) {
            let path = &entry.path;
            let (expanded, on_route) = if children.is_empty() && target.is_none() {
                (false, false)
            } else {
                let current = profile::bookmark_key(path);
                (
                    children.contains(current.as_ref()),
                    Some(current.as_ref()) == target,
                )
            };
            if shown >= limit && !expanded && !on_route {
                remaining += 1;
                continue;
            }
            shown += 1;
            self.rows.push(Child::Folder(Box::new(Link::subfolder(
                self.root,
                self.root_id,
                depth,
                entry,
            ))));
            if expanded {
                self.visit(path, depth + 1);
            }
        }
        if remaining > 0 {
            self.rows.push(Child::More {
                depth,
                parent: parent.to_owned(),
                remaining,
            });
        } else if shown == 0 {
            let (text, retry) = if listing.error.is_some() {
                ("无法读取，重试", true)
            } else if listing.loading {
                ("正在读取…", false)
            } else {
                ("无子文件夹", false)
            };
            self.rows.push(Child::Status {
                depth,
                parent: parent.to_owned(),
                text,
                retry,
            });
        }
    }
}

impl Files {
    fn set_tree_open(&mut self, branch: &Branch, open: bool, cx: &mut Context<Self>) {
        let mut app = self.shared.borrow_mut();
        self.tree.manual(branch, open, &mut app.profile.sidebar);
        app.writer.schedule();
        cx.refresh_windows();
    }

    pub(in crate::ui) fn tree_hover(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(hover) = &self.tree.hover else {
            return;
        };
        if !cx.has_active_drag()
            || !(matches!(self.panel, Panel::None) || self.explorer_visible())
            || !self.tree.enabled
        {
            self.tree.hover = None;
        } else if hover.since.elapsed() >= Duration::from_millis(700) {
            let branch = self.tree.hover.take().unwrap().key;
            self.set_tree_open(&branch, true, cx);
        } else {
            w.request_animation_frame();
        }
    }

    pub(super) fn expand_roots(
        &mut self,
        roots: &[PathBuf],
        section: &str,
        open: bool,
        cx: &mut Context<Self>,
    ) {
        let mut app = self.shared.borrow_mut();
        let prefs = &mut app.profile.sidebar;
        if open && prefs.collapsed(section) {
            prefs.toggle_collapsed(section);
        }
        for root in roots {
            let branch = key(root, root);
            self.tree.manual(&branch, open, prefs);
            if !open {
                prefs.expanded.retain(|(r, _)| r != &branch.0);
            }
        }
        app.writer.schedule();
        cx.refresh_windows();
    }

    fn tree_indent(&self, depth: usize) -> f32 {
        (depth as f32 * 14.).min((self.sidebar_width() - 122.).max(28.))
    }

    pub(super) fn folder_control(
        &self,
        el: Stateful<Div>,
        item: &Link,
        path: &Path,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = colors(cx);
        let root = item.root.as_deref().unwrap_or(path);
        let branch = key(root, path);
        let expanded = self.tree.automatic.contains(&branch)
            || self
                .shared
                .borrow()
                .profile
                .sidebar
                .expanded
                .contains(&branch);
        let click = branch.clone();
        let indent = self.tree_indent(item.depth);
        let mut el = el.pl(px(2. + indent)).pr(px(5.)).gap(px(5.)).child(
            row()
                .id(format!("tree-toggle-{}", item.key))
                .w(px(17.))
                .h(px(24.))
                .flex_shrink_0()
                .justify_center()
                .role(Role::Button)
                .aria_expanded(expanded)
                .aria_label(format!(
                    "{}{}",
                    if expanded { "收起" } else { "展开" },
                    item.title
                ))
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
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.focus.focus(w, cx);
                    this.set_tree_open(&click, !expanded, cx);
                }))
                .test_support(),
        );
        if !expanded {
            let external = branch.clone();
            let target = path.to_owned();
            let current = branch.clone();
            el = el
                .on_drag_move(
                    cx.listener(move |v, event: &DragMoveEvent<files::Drag>, w, cx| {
                        if event.bounds.contains(&event.event.position)
                            && event.drag(cx).allows_hover(&target)
                        {
                            v.tree.consider(&current, event.bounds, w);
                        }
                    }),
                )
                .on_drag_move(
                    cx.listener(move |v, event: &DragMoveEvent<ExternalPaths>, w, _| {
                        if event.bounds.contains(&event.event.position) {
                            v.tree.consider(&external, event.bounds, w);
                        }
                    }),
                );
        }
        if self.tree.reveal.as_ref() == Some(&branch) {
            let scroll = self.tree.scroll.clone();
            let owner = cx.weak_entity();
            el = el.map(|node| {
                let branch = branch.clone();
                node.child(
                    gpui::canvas(
                        move |bounds, w, _| {
                            let branch = branch.clone();
                            let scroll = scroll.clone();
                            let owner = owner.clone();
                            w.on_next_frame(move |_, cx| {
                                let _ = owner.update(cx, |v, cx| {
                                    if v.tree.reveal.as_ref() != Some(&branch) {
                                        return;
                                    }
                                    v.tree.reveal = None;
                                    let viewport = scroll.bounds();
                                    let offset = scroll.offset();
                                    let delta = (viewport.top() - bounds.top() + px(16.))
                                        .max(px(0.))
                                        + (viewport.bottom() - bounds.bottom() - px(16.))
                                            .min(px(0.));
                                    if delta != px(0.) {
                                        scroll.set_offset(point(
                                            offset.x,
                                            (offset.y + delta)
                                                .clamp(-scroll.max_offset().y, px(0.)),
                                        ));
                                        cx.notify();
                                    }
                                });
                            });
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
            });
        }
        el
    }

    pub(super) fn tree_rows(
        &self,
        mut body: Stateful<Div>,
        item: &Link,
        target: Option<&str>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(rows) = item.tree_path().and_then(|root| self.tree.rows.get(root)) else {
            return body;
        };
        let p = colors(cx);
        for (idx, child) in rows.iter().enumerate() {
            let id = format!("tree-detail-{}-{idx}", item.key);
            match child {
                Child::Folder(link) => {
                    body = body.child(self.sidebar_link(link, false, target, cx))
                }
                Child::Status {
                    depth,
                    parent,
                    text,
                    retry,
                } => {
                    let folder = parent.clone();
                    let mut line = row()
                        .h(px(27.))
                        .flex_shrink_0()
                        .pl(px(self.tree_indent(*depth) + 22.))
                        .text_xs()
                        .text_color(p.muted);
                    if *retry {
                        line = line.child(button(id, "refresh-cw", text, p).on_click(cx.listener(
                            move |v, _, _, cx| {
                                v.tree.cache.retry(&folder);
                                cx.notify();
                            },
                        )));
                    } else {
                        line = line.child(*text);
                    }
                    body = body.child(line);
                }
                Child::More {
                    depth,
                    parent,
                    remaining,
                } => {
                    let folder = parent.clone();
                    body = body.child(
                        button(
                            id,
                            "chevron-down",
                            &format!("再显示 {} 项", PAGE.min(*remaining)),
                            p,
                        )
                        .h(px(27.))
                        .flex_shrink_0()
                        .justify_start()
                        .text_xs()
                        .text_color(p.accent)
                        .pl(px(self.tree_indent(*depth) + 5.))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            *v.tree.pages.entry(folder.clone()).or_insert(PAGE) += PAGE;
                            v.tree.snapshot = None;
                            cx.notify();
                        })),
                    );
                }
            }
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn follow_reveals_a_path_beyond_the_page_and_drops_unreachable_watches() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = Desktop::load(temp.path().into()).unwrap();
        let root = temp.path().join("top");
        fs::create_dir(&root).unwrap();
        for n in 1..=80 {
            fs::create_dir(root.join(format!("Folder {n}"))).unwrap();
        }
        fs::write(root.join("not-a-folder"), b"keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
        let child = root.join("Folder 80");
        let leaf = child.join("deep");
        fs::create_dir(&leaf).unwrap();
        app.profile.favorites.push(Favorite {
            name: "top".into(),
            path: root.clone(),
        });
        let group = app.profile.sidebar.add_group("Projects").unwrap();
        app.profile.sidebar.set_group(&root, &group);
        app.profile.sidebar.follow_folder = true;
        let list = sections(&app, &Default::default());
        let mut tree = Tree::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            tree.cache.poll();
            tree.prepare(&list, &app.profile, 0, &leaf, false);
            if !tree.cache.children(&child).loading {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let rows = &tree.rows[&root];
        assert_eq!(tree.cache.children(&root).rows.len(), 80);
        assert!(matches!(&rows[1], Child::Folder(l) if l.title == "Folder 2"));
        assert!(matches!(&rows[PAGE], Child::Folder(l) if l.title == "Folder 80"));
        assert!(matches!(&rows[PAGE+1], Child::Folder(l) if l.title == "deep" && l.depth == 2));
        assert!(matches!(
            rows.last(),
            Some(Child::More { remaining: 31, .. })
        ));
        assert!(app.profile.sidebar.expanded.is_empty());
        tree.manual(&key(&root, &child), true, &mut app.profile.sidebar);
        assert_eq!(app.profile.sidebar.expanded.len(), 2);
        tree.prepare(&list, &app.profile, 1, temp.path(), false);
        assert!(!tree.rows.is_empty() && tree.automatic.is_empty());
        app.profile.sidebar.toggle_collapsed(&group);
        tree.prepare(&list, &app.profile, 1, &leaf, false);
        assert!(tree.rows.is_empty());
        assert!(tree.cache.children(&root).rows.is_empty());
        tree.suspend();
        assert!(!tree.enabled);
    }

    #[test]
    fn explorer_follows_the_drive_even_with_saved_pin_disclosures() {
        use crate::favorites::Location;
        let temp = tempfile::tempdir().unwrap();
        let drive = temp.path().to_path_buf();
        let pin = drive.join("Documents");
        let mut app = Desktop::load(drive.clone()).unwrap();
        app.system.locations = vec![
            Location::Explorer(Default::default()),
            Location::Volume {
                folder: Favorite {
                    name: "drive".into(),
                    path: drive.clone(),
                },
                space: None,
                #[cfg(target_os = "macos")]
                target: None,
            },
        ];
        app.profile.favorites.push(Favorite {
            name: "Documents".into(),
            path: pin.clone(),
        });
        app.profile.sidebar.expanded.insert(key(&pin, &pin));
        app.profile.sidebar.follow_folder = true;
        let list = sections(&app, &Default::default());
        let mut tree = Tree::default();
        let active = pin.join("Project");
        tree.prepare(&list, &app.profile, 0, &active, false);
        assert_eq!(tree.followed, Some((0, key(&drive, &active))));
        assert!(!tree.rows.contains_key(&pin));
        assert!(app.profile.sidebar.expanded.contains(&key(&pin, &pin)));
    }

    #[test]
    fn follow_uses_the_nearest_visible_root_not_a_string_prefix() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("Project");
        let b = a.join("draft");
        let names = [a.clone(), b.clone()];
        assert_eq!(
            route(&names, &b.join("selected")),
            Some(key(&b, &b.join("selected")))
        );
        assert!(route(&names, &t.path().join("Projects")).is_none());
        assert_eq!(
            route(&names, &a.join("draft-2")),
            Some(key(&a, &a.join("draft-2")))
        );
    }
}
