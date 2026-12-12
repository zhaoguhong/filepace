//! Space opens one read-only surface. A stable title bar keeps file navigation
//! separate from PDF page navigation, source switching and zoom.
use super::*;
use crate::{
    file_kind::Kind,
    preview::{Body, Formatted, Table},
};
use gpui::{
    TestSupportExt,
    component::text::{MarkdownExtensions, TextView},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::ui) enum Zoom {
    #[default]
    Fit,
    Width,
    Step(i8),
}

pub(super) fn width(window: &Window) -> gpui::Pixels {
    (window.viewport_size().width - px(48.)).min(px(1040.))
}

fn canvas(window: &Window) -> (f32, f32) {
    (
        (f32::from(width(window)) - 26.).max(100.),
        (f32::from(window.viewport_size().height) - 204.).max(144.),
    )
}

impl Files {
    fn preview_viewport(&self, content: impl IntoElement, height: f32) -> Div {
        let scroll = div()
            .id(("preview-viewport", self.preview_serial))
            .max_h(px(height))
            .w_full()
            .overflow_scroll()
            .track_scroll(&self.preview_scroll)
            .child(content);
        div().relative().w_full().child(scroll).child(
            gpui::component::scroll::Scrollbar::new(&self.preview_scroll).viewport_from_layout(),
        )
    }

    pub(in crate::ui) fn zoom_preview(
        &mut self,
        delta: i8,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let old = match self.preview_zoom {
            Zoom::Step(n) => n,
            Zoom::Fit => 0,
            Zoom::Width => {
                let Panel::Image { path, image, .. } = &self.panel else {
                    return;
                };
                let (w, h) = canvas(window);
                let size = image.size(0);
                let width = w / size.width.0 as f32;
                let mut fit = width.min(h / size.height.0 as f32);
                if Kind::for_path(path, false) != Kind::Pdf {
                    fit = fit.min(1.);
                }
                ((width / fit).log2() * 3.).round().min(9.) as i8
            }
        };
        let next = (old + delta).clamp(-3, 9);
        self.preview_zoom = if delta == 0 || next == 0 {
            Zoom::Fit
        } else {
            Zoom::Step(next)
        };
        cx.notify();
    }

    pub(super) fn image_panel(&self, window: &Window, cx: &Context<Self>) -> Div {
        let Panel::Image {
            path,
            page,
            pending,
            page_error,
            total,
            image,
        } = &self.panel
        else {
            return col();
        };
        let p = colors(cx);
        let page = pending.unwrap_or(*page);
        let size = image.size(0);
        let (iw, ih) = (size.width.0 as f32, size.height.0 as f32);
        let (w, h) = canvas(window);
        let pdf = Kind::for_path(path, false) == Kind::Pdf;
        let fit = (w / iw).min(h / ih).min(if pdf { f32::MAX } else { 1. });
        let (scale, description) = match self.preview_zoom {
            Zoom::Fit => (fit, "适应窗口".to_owned()),
            Zoom::Width => ((w / iw).min(fit * 8.), "适应宽度".to_owned()),
            Zoom::Step(level) => {
                let factor = 2f32.powf(level as f32 / 3.);
                (fit * factor, format!("{:.0}%", factor * 100.))
            }
        };
        let (x, y) = ((iw * scale).round().max(1.), (ih * scale).round().max(1.));
        let action = |id: &'static str, symbol: &'static str, label: &'static str| {
            button(id, symbol, "", p)
                .aria_label(label)
                .tooltip(move |w, cx| gpui::component::tooltip::Tooltip::new(label).build(w, cx))
        };
        let turn = |target: usize, id, symbol, label| {
            let next = target.clamp(1, *total);
            let button = action(id, symbol, label);
            if next == page {
                inactive(button)
            } else {
                button.on_click(cx.listener(move |this, _, _, cx| this.show_page(next, cx)))
            }
        };
        let zoom = |id, symbol, label, delta| {
            action(id, symbol, label)
                .on_click(cx.listener(move |this, _, w, cx| this.zoom_preview(delta, w, cx)))
                .test_support()
        };
        let controls = row()
            .w_full()
            .gap_1()
            .flex_shrink_0()
            .when(*total > 1, |el| {
                el.child(turn(1, "page-first", "chevrons-left", "首页 · Home"))
                    .child(turn(page - 1, "page-prev", "chevron-left", "上一页 · ←").test_support())
                    .child(div().text_sm().px_1().child(format!("{page} / {total}")))
                    .child(
                        turn(page + 1, "page-next", "chevron-right", "下一页 · →").test_support(),
                    )
                    .child(turn(*total, "page-last", "chevrons-right", "末页 · End"))
            })
            .when(*total == 1, |el| {
                el.child(div().text_xs().text_color(p.muted).child(if pdf {
                    "PDF 文稿".into()
                } else {
                    Kind::Picture.label(path)
                }))
            })
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_xs()
                    .when(pending.is_some(), |el| {
                        el.text_color(p.muted).child("正在翻页…")
                    })
                    .when_some(page_error.clone(), |el, msg| {
                        el.text_color(p.danger).child(msg)
                    }),
            )
            .child(zoom("zoom-out", "zoom-out", "缩小", -1))
            .child(
                button("zoom-fit", "", &description, p)
                    .min_w(px(74.))
                    .text_xs()
                    .aria_label("恢复适应窗口")
                    .on_click(cx.listener(|this, _, w, cx| this.zoom_preview(0, w, cx)))
                    .test_support(),
            )
            .child(zoom("zoom-in", "zoom-in", "放大", 1))
            .child(
                action("zoom-width", "move-horizontal", "适应宽度")
                    .when(self.preview_zoom == Zoom::Width, |el| el.bg(p.selected))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.preview_zoom = if this.preview_zoom == Zoom::Width {
                            Zoom::Fit
                        } else {
                            Zoom::Width
                        };
                        cx.notify();
                    }))
                    .test_support(),
            );
        let canvas = row()
            .justify_center()
            .rounded_md()
            .bg(p.sidebar)
            .w(px(w.max(x)))
            .h(px(h.max(y)))
            .child(
                gpui::img(image.clone())
                    .object_fit(gpui::ObjectFit::Contain)
                    .w(px(x))
                    .h(px(y))
                    .flex_shrink_0(),
            );
        let pane = self.preview_viewport(canvas, h);
        col().p_3().gap_2().child(pane).child(controls)
    }

    pub(super) fn document_panel(&self, window: &Window, cx: &Context<Self>) -> Div {
        let Panel::Document {
            data,
            source,
            sheet,
            copied,
        } = &self.panel
        else {
            return col();
        };
        let p = colors(cx);
        let (w, h) = canvas(window);
        let mut controls = row().w_full().gap_1().h(px(30.)).flex_shrink_0().child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_xs()
                .text_color(p.muted)
                .child(data.details.clone()),
        );
        let mut note = None;
        let body = match &data.body {
            Body::Text(doc) => {
                if doc.truncated {
                    note = Some("仅显示前 64 KB");
                }
                if let Some(format) = doc.formatted.as_ref() {
                    let (verb, icon) = match format {
                        Formatted::Markdown => ("阅读", "book-open"),
                        Formatted::Table(_) => ("表格", "table-2"),
                        Formatted::Json(_) => ("格式化", "file-code"),
                    };
                    controls = controls.child(
                        button(
                            "toggle-source",
                            if *source { icon } else { "code-xml" },
                            if *source { verb } else { "原文" },
                            p,
                        )
                        .text_sm()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Panel::Document { source, .. } = &mut this.panel {
                                *source = !*source;
                                this.reset_preview_scroll();
                                cx.notify();
                            }
                        }))
                        .test_support(),
                    );
                }
                if doc.full_text.is_some() {
                    controls = controls.child(
                        button(
                            "copy-text",
                            if *copied { "check" } else { "copy" },
                            if *copied { "已复制" } else { "复制全文" },
                            p,
                        )
                        .text_sm()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Panel::Document { data, copied, .. } = &mut this.panel
                                && let Body::Text(text) = &data.body
                                && let Some(original) = &text.full_text
                            {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    original.clone(),
                                ));
                                *copied = true;
                                cx.notify();
                            }
                        })),
                    );
                }
                if doc.text.is_empty() {
                    row()
                        .h(px(138.))
                        .justify_center()
                        .text_color(p.muted)
                        .child("空白文件")
                } else if !*source && let Some(formatted) = &doc.formatted {
                    match formatted {
                        Formatted::Markdown => div().p_4().text_base().line_height(px(25.)).child(
                            TextView::markdown(("markdown", self.preview_serial), doc.text.clone())
                                .markdown_extensions(MarkdownExtensions::default().raw_html(false))
                                .link(|_, _| None)
                                .on_link_click(|_, _, _, cx| cx.stop_propagation())
                                .image_source(|_| gpui::ImageSource::from("icons/image.svg"))
                                .selectable(true)
                                .scrollable(false),
                        ),
                        Formatted::Table(t) => {
                            if t.clipped {
                                note = Some("仅显示部分行列或单元格，可切换到原文");
                            }
                            table(t, w, p)
                        }
                        Formatted::Json(s) => plain(s, true, p),
                    }
                } else {
                    plain(
                        &doc.text,
                        *source || matches!(data.kind, Kind::Code | Kind::Table),
                        p,
                    )
                }
            }
            Body::Office(doc) => {
                if doc.clipped {
                    note = Some("仅显示部分内容");
                }
                if let Some(part) = doc.parts.get(*sheet)
                    && let Some(t) = part.table.as_ref()
                {
                    let count = doc.parts.len();
                    controls = controls
                        .child(
                            div()
                                .truncate()
                                .max_w(px(180.))
                                .text_sm()
                                .child(part.title.clone()),
                        )
                        .when(count > 1, |el| {
                            el.child(
                                button("sheet-prev", "chevron-left", "", p)
                                    .aria_label("上一张工作表")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.change_sheet(-1, cx)),
                                    )
                                    .test_support(),
                            )
                            .child(format!("{} / {count}", sheet + 1))
                            .child(
                                button("sheet-next", "chevron-right", "", p)
                                    .aria_label("下一张工作表")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.change_sheet(1, cx)),
                                    )
                                    .test_support(),
                            )
                        });
                    table(t, w, p)
                } else {
                    col().p_4().gap_3().children(doc.parts.iter().map(|part| {
                        col()
                            .gap_2()
                            .when(!part.title.is_empty(), |el| {
                                el.child(
                                    div()
                                        .text_sm()
                                        .text_color(p.accent)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(part.title.clone()),
                                )
                            })
                            .child(
                                div()
                                    .text_base()
                                    .line_height(px(26.))
                                    .child(part.text.clone()),
                            )
                    }))
                }
            }
            Body::Cover => row()
                .w_full()
                .bg(p.sidebar)
                .rounded_md()
                .justify_center()
                .when_some(data.image.clone(), |el, img| {
                    el.child(
                        gpui::img(img)
                            .w(px(w))
                            .h(px(h))
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                }),
            Body::Info(info) => {
                let path = self
                    .preview_source
                    .as_ref()
                    .map(|(path, _)| path.as_path())
                    .unwrap_or(Path::new(""));
                let (symbol, tint) = file_icon(
                    path,
                    data.kind == Kind::Folder || data.kind == Kind::Application,
                    p,
                );
                col()
                    .w_full()
                    .p_4()
                    .gap_3()
                    .items_center()
                    .child(if let Some(img) = &data.image {
                        div().child(
                            gpui::img(img.clone())
                                .size(px(116.))
                                .object_fit(gpui::ObjectFit::Contain),
                        )
                    } else {
                        div().child(icon(symbol, 72., tint))
                    })
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name(path)),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_sm()
                            .text_color(p.muted)
                            .child(info.clone()),
                    )
            }
        };
        let scroll = self.preview_viewport(body, if note.is_some() { h - 30. } else { h });
        col()
            .p_3()
            .gap_2()
            .child(controls)
            .when_some(note, |el, msg| {
                el.child(div().text_xs().text_color(p.muted).child(msg))
            })
            .child(scroll)
    }

    fn change_sheet(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Panel::Document { data, sheet, .. } = &mut self.panel
            && let Body::Office(doc) = &data.body
            && !doc.parts.is_empty()
        {
            *sheet = sheet.saturating_add_signed(step).min(doc.parts.len() - 1);
            self.reset_preview_scroll();
            cx.notify();
        }
    }
}

fn plain(text: &str, monospace: bool, p: Palette) -> Div {
    div()
        .p_3()
        .line_height(px(23.))
        .text_sm()
        .when(monospace, |el| {
            el.font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                .bg(p.sidebar)
                .rounded_md()
        })
        .child(text.to_owned())
}

fn table(table: &Table, w: f32, p: Palette) -> Div {
    if table.rows.is_empty() {
        return div().p_4().text_color(p.muted).child("空白工作表");
    }
    let cols = table.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let cell = ((w - 2.) / cols as f32).clamp(128., 420.);
    col()
        .w(px(cell * cols as f32))
        .children(table.rows.iter().enumerate().map(|(i, fields)| {
            row()
                .h(px(32.))
                .flex_shrink_0()
                .border_b_1()
                .border_color(p.line)
                .when(i == 0, |el| {
                    el.bg(p.hover).font_weight(FontWeight::SEMIBOLD)
                })
                .when(i > 0 && i % 2 == 0, |el| el.bg(p.sidebar))
                .children((0..cols).map(|j| {
                    let value = fields.get(j).map(String::as_str).unwrap_or("");
                    div()
                        .px_2()
                        .text_sm()
                        .truncate()
                        .w(px(cell))
                        .flex_shrink_0()
                        .child(value.replace(['\r', '\n'], " "))
                }))
        }))
}
