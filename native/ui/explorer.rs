//! In-app Windows overview pages. Opening either page leaves the browser,
//! tabs and selections intact. Only explicit navigation changes the active pane.
use super::*;
use crate::{
    favorites::{Home, Location, VolumeSpace},
    profile::Favorite,
};
use gpui::{Div, FontWeight, Role, TestSupportExt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Home,
    Computer,
}

pub(super) struct Page {
    pub kind: Kind,
    pub home: Option<Result<Home, String>>,
    #[cfg(windows)]
    request: std::sync::Arc<()>,
}

fn heading(text: &'static str, key: &'static str, p: Palette) -> Div {
    row()
        .mt_4()
        .mb_2()
        .gap_2()
        .flex_shrink_0()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(15.))
        .child(icon(key, 17., p.accent))
        .child(text)
}

fn note(text: impl Into<String>, p: Palette) -> Div {
    div()
        .pl_1()
        .py_2()
        .flex_shrink_0()
        .text_color(p.muted)
        .child(text.into())
}

fn recent(tab: &crate::browser::Tab) -> Vec<Favorite> {
    let mut seen = std::collections::HashSet::new();
    tab.history
        .iter()
        .take(tab.index.saturating_add(1))
        .rev()
        .filter(|path| seen.insert(profile::bookmark_key(path)))
        .take(6)
        .map(|path| Favorite {
            name: name(path),
            path: path.to_owned(),
        })
        .collect()
}

impl Files {
    pub(super) fn open_explorer(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let page = Page {
            kind,
            home: Some(Ok(Home::default())),
            #[cfg(windows)]
            request: Default::default(),
        };
        #[cfg(windows)]
        let page = {
            let mut page = page;
            if kind == Kind::Home && self.shared.borrow().system.available {
                page.home = None;
                let token = page.request.clone();
                let task = cx
                    .background_executor()
                    .spawn(async { crate::favorites::read_home() });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if let Panel::Explorer(page) = &mut this.panel
                            && std::sync::Arc::ptr_eq(&token, &page.request)
                        {
                            page.home = Some(result);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            page
        };
        if kind == Kind::Computer {
            self.shared.borrow_mut().system.refresh();
        }
        self.panel = Panel::Explorer(Box::new(page));
        cx.notify();
    }

    fn home_items(
        &self,
        id: &'static str,
        items: &[Favorite],
        files: bool,
        wide: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let mut body = col().flex_shrink_0().gap_1();
        for (i, entry) in items.iter().take(if files { 24 } else { 8 }).enumerate() {
            let path = entry.path.clone();
            let (symbol, color) = file_icon(&path, !files, p);
            let label = div().min_w_0().truncate().child(entry.name.clone());
            let hint = div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_ellipsis_middle()
                .text_xs()
                .text_color(p.muted)
                .child(path.display().to_string());
            let content = if wide {
                row()
                    .flex_1()
                    .min_w_0()
                    .gap_4()
                    .child(label.w(gpui::relative(0.36)))
                    .child(hint)
            } else {
                col().flex_1().child(label).child(hint.flex_none().w_full())
            };
            let help = if files {
                "在文件夹中显示"
            } else {
                "打开文件夹"
            };
            let title = format!("{help} · {}", path.display());
            body = body.child(
                row()
                    .id((id, i))
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .flex_shrink_0()
                    .rounded(p.radius)
                    .px_2()
                    .gap_3()
                    .h(px(if wide { 36. } else { 52. }))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.hover))
                    .child(icon(symbol, 18., color))
                    .child(content)
                    .child(icon(
                        if files {
                            "folder-open"
                        } else {
                            "chevron-right"
                        },
                        15.,
                        p.muted,
                    ))
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if files {
                            this.locate_result(&path, w, cx);
                        } else {
                            this.act(Action::Go(path.clone()), w, cx);
                        }
                    }))
                    .test_support(),
            );
        }
        body
    }

    fn home_page(&self, page: &Page, wide: bool, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let visited = recent(self.browser.tab(self.browser.active_pane));
        let mut body = col()
            .flex_shrink_0()
            .child(heading("最近访问", "clock", p))
            .child(self.home_items("home-visited", &visited, false, wide, cx));
        let home = match &page.home {
            None => return body.child(note("正在读取资源管理器的常用文件夹和最近文件…", p)),
            Some(Err(e)) => return body.child(note(format!("{e}，可点击上方刷新重试。"), p)),
            Some(Ok(data)) => data,
        };
        let app = self.shared.borrow();
        let mut frequent = home.frequent.clone();
        if frequent.is_empty() {
            frequent.extend(
                app.profile
                    .favorites
                    .iter()
                    .filter(|pin| {
                        app.profile.sidebar.group_of(&pin.path) == "common"
                            && app.profile.sidebar.favorite_visible(&pin.path)
                    })
                    .take(8)
                    .cloned(),
            );
        }
        body = body.child(heading("常用文件夹", "folder", p));
        if frequent.is_empty() {
            body = body.child(note("暂无常用文件夹", p));
        } else {
            body = body.child(self.home_items("home-frequent", &frequent, false, wide, cx));
        }
        body = body.child(heading("最近文件", "files", p));
        if home.files.is_empty() {
            body.child(note("资源管理器暂无最近文件", p))
        } else {
            body.child(self.home_items("home-file", &home.files, true, wide, cx))
        }
    }

    fn drive(
        &self,
        i: usize,
        folder: &Favorite,
        space: Option<VolumeSpace>,
        wide: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let mut info = col().min_w_0().flex_1().gap_1().child(
            div()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(folder.name.clone()),
        );
        if let Some(space) = space {
            let used = space.used_fraction();
            let color = if used >= 0.90 { p.danger } else { p.accent };
            info = info
                .child(
                    div()
                        .h(px(6.))
                        .mt_1()
                        .mb_1()
                        .rounded_full()
                        .bg(p.muted.opacity(0.18))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(gpui::relative(used))
                                .bg(color),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(space.summary().replace('\n', "    ")),
                );
        } else {
            info = info.child(note("容量未知", p));
        }
        let path = folder.path.clone();
        let mut drive = row()
            .id(("pc-open", i))
            .role(Role::Button)
            .aria_label(format!("打开 {} · {}", folder.name, folder.path.display()))
            .min_w_0()
            .px_3()
            .py_3()
            .gap_3()
            .rounded(p.radius)
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .child(icon("hard-drive", 26., p.muted))
            .child(info)
            .child(icon("chevron-right", 16., p.muted))
            .on_click(cx.listener(move |this, _, w, cx| this.act(Action::Go(path.clone()), w, cx)))
            .test_support();
        let mut controls = row().gap_1().flex_shrink_0();
        for (id, title, key, part) in [
            (
                "pc-usage",
                "目录分析",
                "chart-pie",
                analysis::Section::Children,
            ),
            (
                "pc-diagnose",
                "智能诊断",
                "hard-drive",
                analysis::Section::Diagnosis,
            ),
        ] {
            controls = controls.child(
                self.control(
                    (id, i),
                    key,
                    title,
                    Action::Analyze(folder.path.clone(), part),
                    cx,
                )
                .test_support(),
            );
        }
        let layout = if wide {
            drive = drive.flex_1();
            row().pr_2()
        } else {
            col().pb_2()
        };
        layout
            .flex_shrink_0()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(p.line)
            .child(drive)
            .child(controls.justify_center())
    }

    fn computer_page(&self, wide: bool, cx: &Context<Self>) -> Div {
        let app = self.shared.borrow();
        let p = colors(cx);
        let mut body =
            col()
                .flex_shrink_0()
                .gap_2()
                .child(heading("设备和驱动器", "hard-drive", p));
        let mut index = 0;
        for location in &app.system.locations {
            if let Location::Volume { folder, space, .. } = location {
                body = body.child(self.drive(index, folder, *space, wide, cx));
                index += 1;
            }
        }
        if let Some(error) = &app.system.locations_error {
            body = body.child(note(error, p));
        } else if index == 0 {
            body = body.child(note("暂无可用驱动器，可在连接设备后刷新。", p));
        }
        body
    }

    pub(super) fn explorer_page(&self, page: &Page, width: f32, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let (key, title, id) = match page.kind {
            Kind::Home => ("house", "主页", "explorer-home"),
            Kind::Computer => ("monitor", "此电脑", "explorer-computer"),
        };
        let toolbar = row()
            .h(px(TOOLBAR_HEIGHT))
            .flex_shrink_0()
            .gap_2()
            .px_3()
            .border_b_1()
            .border_color(p.line)
            .child(
                glyph("explorer-back", "arrow-left", "返回文件夹", p)
                    .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx)))
                    .test_support(),
            )
            .child(icon(key, 17., p.accent))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .child(title),
            )
            .child(div().flex_1())
            .child(
                glyph("explorer-refresh", "refresh-cw", "刷新", p)
                    .on_click(cx.listener(|this, _, w, cx| {
                        if let Panel::Explorer(page) = &this.panel {
                            this.act(Action::Explorer(page.kind), w, cx);
                        }
                    }))
                    .test_support(),
            );
        let body = match page.kind {
            Kind::Computer => self.computer_page(width >= 760., cx),
            Kind::Home => self.home_page(page, width >= 560., cx),
        };
        col().flex_1().bg(p.surface).child(toolbar).child(
            col()
                .id(id)
                .flex_1()
                .overflow_y_scroll()
                .px(px(if width >= 700. { 28. } else { 12. }))
                .pb_6()
                .child(body)
                .test_support(),
        )
    }
}
