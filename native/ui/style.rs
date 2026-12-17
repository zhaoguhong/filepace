use crate::profile::{ColorTheme, Preferences};
use gpui::component::{
    Theme, ThemeMode,
    text::{MarkdownExtensions, TextView},
};
use gpui::{App, Div, ElementId, Hsla, Role, Stateful, Svg, div, prelude::*, px, rgb, svg};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Palette {
    pub surface: Hsla,
    pub sidebar: Hsla,
    pub line: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub folder: Hsla,
    pub danger: Hsla,
    pub radius: gpui::Pixels,
    pub themed_folders: bool,
}

impl gpui::Global for Palette {}

impl ColorTheme {
    pub(super) const ALL: [Self; 5] = [
        Self::Classic,
        Self::Pine,
        Self::Clay,
        Self::Wisteria,
        Self::Graphite,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Classic => "经典蓝",
            Self::Pine => "青松",
            Self::Clay => "陶土",
            Self::Wisteria => "紫藤",
            Self::Graphite => "石墨",
        }
    }

    pub(super) fn palette(self, dark: bool) -> Palette {
        let tone = |light, night| Hsla::from(rgb(if dark { night } else { light }));
        let classic = Palette {
            surface: tone(0xffffff, 0x1c2028),
            sidebar: tone(0xf3f5fa, 0x171a21),
            line: tone(0xe4e8ef, 0x303641),
            hover: tone(0xeceff5, 0x2b323f),
            selected: tone(0xe1ebff, 0x203d66),
            text: tone(0x253045, 0xe4e9f2),
            muted: tone(0x54627a, 0xb2bfd1),
            accent: tone(0x265ac2, 0x9ec4ff),
            folder: tone(0x438de8, 0x7cb9ff),
            danger: tone(0xad3139, 0xffa5a8),
            radius: px(6.),
            themed_folders: self != Self::Classic,
        };
        match self {
            Self::Classic => classic,
            Self::Pine => Palette {
                surface: tone(0xfafdfb, 0x142320),
                sidebar: tone(0xe3f0e9, 0x0e1b19),
                line: tone(0xcedfd6, 0x2c453f),
                hover: tone(0xd9ebe2, 0x213a34),
                selected: tone(0xc3e7d7, 0x1b4c40),
                text: tone(0x203d35, 0xe0f4ec),
                muted: tone(0x455f57, 0xb0cfc3),
                accent: tone(0x00654d, 0x80e5bf),
                folder: tone(0x33a487, 0x58c5a4),
                radius: px(9.),
                ..classic
            },
            Self::Clay => Palette {
                surface: tone(0xfffaf2, 0x291f1c),
                sidebar: tone(0xf5e8d7, 0x201815),
                line: tone(0xe8d6c1, 0x503a32),
                hover: tone(0xf5e1ce, 0x412f27),
                selected: tone(0xffdac0, 0x603521),
                text: tone(0x493225, 0xffebda),
                muted: tone(0x735544, 0xdec3af),
                accent: tone(0x9b3f18, 0xffb185),
                folder: tone(0xde873f, 0xf1a35f),
                radius: px(4.),
                ..classic
            },
            Self::Wisteria => Palette {
                surface: tone(0xfdfbff, 0x221e30),
                sidebar: tone(0xf0eafc, 0x1a1627),
                line: tone(0xe0d6f1, 0x413754),
                hover: tone(0xebe3f7, 0x352d48),
                selected: tone(0xe6d9ff, 0x493273),
                text: tone(0x372f4d, 0xefe9fc),
                muted: tone(0x62537b, 0xc9badd),
                accent: tone(0x6b3cad, 0xd7b6ff),
                folder: tone(0x9772dd, 0xbb9df5),
                radius: px(14.),
                ..classic
            },
            Self::Graphite => Palette {
                surface: tone(0xffffff, 0x191919),
                sidebar: tone(0xededed, 0x101010),
                line: tone(0xd6d6d6, 0x404040),
                hover: tone(0xe6e6e6, 0x303030),
                selected: tone(0xd6d7da, 0x414348),
                text: tone(0x222326, 0xf5f5f5),
                muted: tone(0x515358, 0xc4c6ca),
                accent: tone(0x111216, 0xffffff),
                folder: tone(0x797e89, 0xb6bac3),
                radius: px(2.),
                ..classic
            },
        }
    }
}

// Share one resolved palette across every window. GPUI loads its own colors
// on a mode change, so apply Filepace's component colors afterwards.
pub(crate) fn apply_appearance(prefs: &Preferences, cx: &mut App) {
    let mode = match prefs.mode.as_str() {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        _ => cx.window_appearance().into(),
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx);
    }
    let p = prefs.theme.palette(mode.is_dark());
    cx.set_global(p);
    Theme::update(cx, |theme| {
        let colors = &mut theme.colors;
        colors.background = p.surface;
        colors.foreground = p.text;
        colors.border = p.line;
        colors.input = p.line;
        colors.muted = p.sidebar;
        colors.muted_foreground = p.muted;
        colors.popover = p.surface;
        colors.popover_foreground = p.text;
        colors.primary = p.accent;
        colors.primary_foreground = p.surface;
        colors.accent = p.selected;
        colors.accent_foreground = p.accent;
        colors.selection = p.accent.opacity(0.24);
        colors.caret = p.accent;
        colors.ring = p.accent;
        colors.switch = p.sidebar.blend(p.muted.opacity(0.38));
        colors.switch_thumb = p.surface;
    });
}

pub(super) fn colors(cx: &App) -> Palette {
    *cx.global::<Palette>()
}

pub(super) fn app_icon(size: f32) -> gpui::Img {
    use std::sync::{Arc, LazyLock};
    static LOGO: LazyLock<Arc<gpui::RenderImage>> = LazyLock::new(|| {
        let pixels = image::load_from_memory_with_format(
            include_bytes!("../../icons/icon.png"),
            image::ImageFormat::Png,
        )
        .expect("bundled Filepace icon")
        .thumbnail(144, 144)
        .into_rgba8();
        crate::preview::Page { pixels, total: 1 }.into_image()
    });
    gpui::img(LOGO.clone()).size(px(size)).flex_shrink_0()
}

pub(super) fn icon(key: &str, sz: f32, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{key}.svg"))
        .size(px(sz))
        .flex_shrink_0()
        .text_color(color)
}
pub(super) fn row() -> Div {
    div().flex().flex_row().items_center()
}
pub(super) fn col() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
// Both file previews and assistant responses can contain untrusted markup.
pub(super) fn read_only_markdown(id: impl Into<ElementId>, text: String) -> TextView {
    TextView::markdown(id, text)
        .markdown_extensions(MarkdownExtensions::default().raw_html(false))
        .link(|_, _| None)
        .on_link_click(|_, _, _, cx| cx.stop_propagation())
        .image_source(|_| gpui::ImageSource::from("icons/image.svg"))
        .selectable(true)
        .scrollable(false)
}

pub(super) fn button(
    id: impl Into<ElementId>,
    key: &str,
    label: &str,
    p: Palette,
) -> Stateful<Div> {
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(label.to_string())
        .cursor_pointer()
        .rounded(p.radius)
        .gap(px(6.))
        .justify_center()
        .flex_shrink_0()
        .h(px(30.))
        .min_w(px(30.))
        .px(px(7.))
        .text_color(p.text)
        .hover(move |s| s.bg(p.hover))
        .when(!key.is_empty(), |el| el.child(icon(key, 16., p.muted)))
        .when(!label.is_empty(), |el| el.child(label.to_string()))
}
pub(super) fn inactive(el: Stateful<Div>) -> Stateful<Div> {
    el.tab_stop(false)
        .cursor_default()
        .opacity(0.52)
        .aria_description("当前不可用")
}

pub(super) fn glyph(id: impl Into<ElementId>, key: &str, label: &str, p: Palette) -> Stateful<Div> {
    let label = label.to_string();
    button(id, key, "", p)
        .aria_label(label.clone())
        .tooltip(move |window, cx| {
            gpui::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
        })
}
pub(super) fn file_icon(path: &std::path::Path, is_dir: bool, p: Palette) -> (&'static str, Hsla) {
    use crate::file_kind::Kind::*;
    match crate::file_kind::Kind::for_path(path, is_dir) {
        Folder => ("folder", p.folder),
        Picture => ("image", rgb(0x9b66c4).into()),
        Audio => ("music", rgb(0xd87593).into()),
        Video => ("film", rgb(0x8962cc).into()),
        Archive => ("file-archive", rgb(0xc49438).into()),
        Pdf => ("file-text", p.danger),
        Code => ("file-code", rgb(0x158f89).into()),
        Spreadsheet | Table => ("sheet", rgb(0x249169).into()),
        Word => ("file-text", p.folder),
        Slides => ("presentation", rgb(0xd45f36).into()),
        Markdown => ("file-text", p.accent),
        Text => ("file-text", p.muted),
        Application => ("app-window", p.folder),
        Installer => ("package", p.muted),
        Book => ("book-open", rgb(0xc68431).into()),
        Font => ("type", p.muted),
        Design => ("palette", rgb(0x9b66c4).into()),
        Other => ("file", p.muted),
    }
}

pub(super) fn folder(sz: f32, p: Palette) -> Div {
    let u = sz / 20.;
    let back = p.folder.blend(gpui::black().opacity(0.20));
    div()
        .relative()
        .w(px(sz))
        .h(px(17. * u))
        .flex_shrink_0()
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .w(px(9. * u))
                .h(px(6. * u))
                .rounded_t(px(2. * u))
                .bg(back),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(2. * u))
                .w_full()
                .h(px(14. * u))
                .rounded(px(2. * u))
                .bg(back),
        )
        .child(
            div()
                .absolute()
                .left(px(1. * u))
                .top(px(4. * u))
                .w(px(18. * u))
                .h(px(8. * u))
                .rounded(px(1. * u))
                .bg(gpui::white().opacity(0.86)),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(5. * u))
                .w_full()
                .h(px(12. * u))
                .rounded(px(2. * u))
                .bg(p.folder),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Hsla) -> f32 {
        let c = color.to_rgb();
        let linear = |value: f32| {
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }

    #[test]
    fn all_themes_keep_labels_readable_in_both_modes() {
        for theme in ColorTheme::ALL {
            for dark in [false, true] {
                let p = theme.palette(dark);
                for bg in [p.surface, p.sidebar, p.hover, p.selected] {
                    for fg in [p.text, p.muted, p.accent] {
                        let a = luminance(bg) + 0.05;
                        let b = luminance(fg) + 0.05;
                        assert!(a.max(b) / a.min(b) >= 4.5, "{theme:?} {dark} {bg:?} {fg:?}");
                    }
                }
            }
        }
    }
}
