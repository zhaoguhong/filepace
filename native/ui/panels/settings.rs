//! One settings surface, including direct links from the sidebar.
use super::*;
use crate::profile::ColorTheme;
use gpui::{
    TestSupportExt,
    component::{Sizable, switch::Switch},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum SettingsPage {
    General,
    Sidebar,
    Terminal,
    Assistants,
    About,
    License,
}

impl Files {
    pub(in crate::ui) fn show_settings(
        &mut self,
        page: SettingsPage,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if page == SettingsPage::Terminal {
            self.discover_terminals(cx);
        }
        if page == SettingsPage::License {
            self.reset_preview_scroll();
        }
        if page == SettingsPage::Assistants {
            self.open_assistants(w, cx);
            return;
        }
        self.panel = Panel::Settings(page);
        self.dialog_focus.focus(w, cx);
        cx.notify();
    }

    pub(super) fn settings_page(&self) -> Option<SettingsPage> {
        match self.panel {
            Panel::Settings(page) => Some(page),
            _ => None,
        }
    }

    pub(super) fn settings_tabs(&self, page: SettingsPage, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        row()
            .rounded_lg()
            .bg(p.sidebar)
            .p(px(3.))
            .gap(px(2.))
            .children(
                [
                    (
                        SettingsPage::General,
                        "settings-general",
                        "settings",
                        "通用",
                    ),
                    (
                        SettingsPage::Sidebar,
                        "manage-sidebar",
                        "panel-left",
                        "侧栏",
                    ),
                    (
                        SettingsPage::Terminal,
                        "settings-terminal",
                        "terminal",
                        "终端",
                    ),
                    (
                        SettingsPage::Assistants,
                        "settings-assistants",
                        "sparkles",
                        "AI 助手",
                    ),
                    (SettingsPage::About, "settings-about", "info", "更新与关于"),
                ]
                .into_iter()
                .map(|(tab, id, symbol, label)| {
                    let active =
                        tab == page || page == SettingsPage::License && tab == SettingsPage::About;
                    button(id, symbol, label, p)
                        .h(px(28.))
                        .px_3()
                        .aria_selected(active)
                        .when(active, |el| {
                            el.bg(p.surface)
                                .shadow_sm()
                                .text_color(p.accent)
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(!active, |el| el.text_color(p.muted))
                        .on_click(cx.listener(move |this, _, w, cx| this.show_settings(tab, w, cx)))
                        .test_support()
                }),
            )
    }

    pub(super) fn settings_body(
        &self,
        page: SettingsPage,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let content = match page {
            SettingsPage::Terminal => self.terminal_settings(cx),
            SettingsPage::Sidebar => self.sidebar_preferences(cx),
            SettingsPage::Assistants => self.assistants_panel(cx),
            SettingsPage::General => self.general_settings(cx),
            SettingsPage::About => self.about_settings(cx),
            SettingsPage::License => col()
                .relative()
                .size_full()
                .child(
                    col()
                        .id("license-content")
                        .track_scroll(&self.preview_scroll)
                        .size_full()
                        .p_4()
                        .overflow_y_scroll()
                        .text_size(px(13.))
                        .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                        .line_height(px(21.))
                        .child(div().flex_shrink_0().child(concat!(
                            "Filepace  ·  ",
                            env!("CARGO_PKG_LICENSE"),
                            "  ·  © 2026 Filepace contributors\n\n",
                            include_str!("../../../LICENSE"),
                            "\n\n",
                            include_str!("../../../NOTICE")
                        ))),
                )
                .child(
                    gpui::component::scroll::Scrollbar::vertical(&self.preview_scroll)
                        .viewport_from_layout(),
                ),
        };
        let footer = row()
            .border_t_1()
            .border_color(p.line)
            .h(px(50.))
            .px_3()
            .gap_2()
            .flex_shrink_0()
            .when(page == SettingsPage::Sidebar, |footer| {
                footer.child(
                    self.dialog_control(
                        "add-group",
                        "folder-plus",
                        "新建分组",
                        Action::Edit(Edit::SidebarGroup(None, GroupOrigin::Settings)),
                        cx,
                    )
                    .text_color(p.accent)
                    .test_support(),
                )
            })
            .when(page == SettingsPage::License, |footer| {
                footer.child(
                    button("license-back", "chevron-left", "返回关于", p)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.show_settings(SettingsPage::About, w, cx)
                        }))
                        .test_support(),
                )
            })
            .child(div().flex_1())
            .when(page == SettingsPage::Sidebar, |footer| {
                footer.child(
                    button("reset-sidebar", "rotate-ccw", "恢复默认侧栏", p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_sidebar(cx, |profile| {
                                profile.sidebar.reset_display();
                                profile.preferences.show_sidebar = true;
                            });
                        }))
                        .test_support(),
                )
            })
            .child(
                button(
                    "done-settings",
                    "",
                    "完成",
                    Palette {
                        hover: p.accent.opacity(0.92),
                        ..p
                    },
                )
                .px_5()
                .bg(p.accent)
                .text_color(p.surface)
                .on_click(cx.listener(move |this, _, w, cx| {
                    if page == SettingsPage::Assistants {
                        this.save_assistant(true, w, cx);
                    } else {
                        this.dismiss(w, cx);
                    }
                }))
                .test_support(),
            );
        let max_height = if page == SettingsPage::Assistants {
            476.
        } else {
            416.
        };
        let height = (window.viewport_size().height - px(196.)).clamp(px(274.), px(max_height));
        col()
            .child(col().h(height).flex_shrink_0().child(content))
            .child(footer)
    }

    fn general_settings(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let app = self.shared.borrow();
        let prefs = &app.profile.preferences;
        let dark = Theme::global(cx).is_dark();
        let header = row()
            .justify_between()
            .flex_shrink_0()
            .child(section_label("主题", p))
            .child(
                row()
                    .gap_2()
                    .child(
                        row()
                            .id("label-dark-mode")
                            .gap_2()
                            .cursor_pointer()
                            .child(icon("sun-moon", 16., p.muted))
                            .child("深色外观")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.change_preference(Action::DarkMode, cx)
                            }))
                            .test_support(),
                    )
                    .child(
                        Switch::new("dark-mode")
                            .small()
                            .color(p.accent)
                            .checked(dark)
                            .accessibility_label("深色外观")
                            .on_change(cx.listener(|this, _, _, cx| {
                                this.change_preference(Action::DarkMode, cx)
                            })),
                    ),
            );
        let themes = row()
            .flex_shrink_0()
            .gap(px(10.))
            .children(ColorTheme::ALL.into_iter().map(|theme| {
                let active = theme == prefs.theme;
                let sample = theme.palette(dark);
                col()
                    .id(format!("theme-{}", theme.label()))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{}主题", theme.label()))
                    .aria_selected(active)
                    .focusable()
                    .tab_stop(true)
                    .flex_1()
                    .cursor_pointer()
                    .border_2()
                    .border_color(if active { p.accent } else { p.line })
                    .rounded_lg()
                    .overflow_hidden()
                    .when(!active, |el| el.hover(move |s| s.border_color(p.muted)))
                    .focus_visible(move |s| s.border_color(p.accent).bg(p.selected))
                    .child(theme_sample(sample))
                    .child(
                        row()
                            .h(px(32.))
                            .border_t_1()
                            .border_color(p.line)
                            .justify_center()
                            .gap(px(5.))
                            .when(active, |el| {
                                el.bg(p.selected)
                                    .text_color(p.accent)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(icon("check", 14., p.accent))
                            })
                            .child(theme.label()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_preference(Action::SetTheme(theme), cx)
                    }))
                    .test_support()
            }));
        let mut rows = col()
            .rounded_lg()
            .border_1()
            .border_color(p.line)
            .px_3()
            .flex_shrink_0();
        for (id, symbol, title, on, action) in [
            (
                "density",
                "list",
                "紧凑行距",
                prefs.density == "compact",
                Action::Compact,
            ),
            (
                "thumbnails",
                "image",
                "显示文件缩略图",
                prefs.show_thumbnails,
                Action::Thumbnails,
            ),
            (
                "hidden",
                "eye-off",
                "显示隐藏文件",
                self.browser.show_hidden,
                Action::Hidden,
            ),
            (
                "side",
                "panel-left",
                "显示侧栏",
                prefs.show_sidebar,
                Action::Sidebar,
            ),
        ] {
            let requested = action.clone();
            rows = rows.child(
                row()
                    .h(px(44.))
                    .gap_3()
                    .when(id != "density", |row| row.border_t_1().border_color(p.line))
                    .child(
                        row()
                            .id(format!("label-{id}"))
                            .gap_3()
                            .flex_1()
                            .h_full()
                            .cursor_pointer()
                            .child(icon(symbol, 17., p.muted))
                            .child(title)
                            .when(id == "hidden", |el| {
                                el.child(div().text_xs().text_color(p.muted).child("仅当前窗口"))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_preference(action.clone(), cx)
                            }))
                            .test_support(),
                    )
                    .child(
                        Switch::new(id)
                            .small()
                            .color(p.accent)
                            .checked(on)
                            .accessibility_label(title)
                            .on_change(cx.listener(move |this, _, _, cx| {
                                this.change_preference(requested.clone(), cx)
                            })),
                    ),
            );
        }
        let general = col()
            .id("settings-general-scroll")
            .size_full()
            .px_5()
            .py_4()
            .overflow_y_scroll()
            .gap_3()
            .child(header)
            .child(themes)
            .child(section_label("浏览", p))
            .child(rows);
        col().size_full().child(general)
    }

    fn about_settings(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        col().size_full().child(
            col()
                .id("settings-about-scroll")
                .size_full()
                .overflow_y_scroll()
                .p_5()
                .gap_3()
                .child(
                    row()
                        .gap_3()
                        .pb_3()
                        .flex_shrink_0()
                        .child(app_icon(66.))
                        .child(
                            col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(FontWeight::BOLD)
                                        .child("Filepace"),
                                )
                                .child(div().text_sm().text_color(p.muted).child(format!(
                                    "版本 {}  ·  Rust + GPUI",
                                    env!("CARGO_PKG_VERSION")
                                ))),
                        ),
                )
                .child(
                    row()
                        .gap_2()
                        .flex_shrink_0()
                        .child(section_label("GitHub 项目", p))
                        .child(
                            button("project-link", "", env!("CARGO_PKG_REPOSITORY"), p)
                                .text_color(p.accent)
                                .child(icon("arrow-up-right", 14., p.accent))
                                .on_click(|_, _, cx| cx.open_url(env!("CARGO_PKG_REPOSITORY")))
                                .test_support(),
                        )
                        .child(
                            glyph("copy-project-link", "copy", "复制项目地址", p)
                                .on_click(|_, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        env!("CARGO_PKG_REPOSITORY").into(),
                                    ))
                                })
                                .test_support(),
                        ),
                )
                .child(section_label("软件更新", p))
                .child(
                    col()
                        .flex_shrink_0()
                        .border_1()
                        .border_color(p.line)
                        .rounded_lg()
                        .p_2()
                        .child(self.update_settings(cx)),
                )
                .child(section_label("开源许可", p))
                .child(
                    row()
                        .flex_shrink_0()
                        .justify_between()
                        .gap_2()
                        .child(
                            col()
                                .gap_1()
                                .child(format!(
                                    "GNU 通用公共许可证第 3 版  ·  {}",
                                    env!("CARGO_PKG_LICENSE")
                                ))
                                .child(
                                    div().text_xs().text_color(p.muted).child(
                                        "© 2026 Filepace 贡献者。软件按现状提供，不附带担保。",
                                    ),
                                ),
                        )
                        .child(
                            button("license", "scroll-text", "查看许可与声明", p)
                                .text_color(p.accent)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.show_settings(SettingsPage::License, w, cx)
                                }))
                                .test_support(),
                        ),
                ),
        )
    }
}

pub(super) fn section_label(label: &'static str, p: Palette) -> Div {
    div()
        .flex_shrink_0()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.muted)
        .child(label)
}

// A miniature sidebar and three rows use the same colors and corner radii
// as the file list, including the selection in the current appearance.
fn theme_sample(p: Palette) -> Div {
    let bar = |width, color| div().w(px(width)).h(px(3.)).rounded_full().bg(color);
    row()
        .h(px(68.))
        .bg(p.surface)
        .child(
            col()
                .w(px(32.))
                .h_full()
                .bg(p.sidebar)
                .border_r_1()
                .border_color(p.line)
                .items_center()
                .justify_center()
                .gap(px(7.))
                .child(bar(18., p.muted.opacity(0.45)))
                .child(bar(18., p.accent))
                .child(bar(18., p.muted.opacity(0.45)))
                .child(bar(18., p.muted.opacity(0.45))),
        )
        .child(
            col()
                .flex_1()
                .px(px(5.))
                .children([30., 39., 24.].into_iter().enumerate().map(|(i, width)| {
                    row()
                        .h(px(18.))
                        .gap(px(5.))
                        .px(px(5.))
                        .rounded(p.radius * 0.5)
                        .when(i == 1, |el| el.bg(p.selected))
                        .child(folder(12., p))
                        .child(bar(
                            width,
                            if i == 1 {
                                p.accent
                            } else {
                                p.muted.opacity(0.45)
                            },
                        ))
                })),
        )
}
