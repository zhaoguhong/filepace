use super::*;
use gpui::{Hsla, Role, component::tooltip::Tooltip, rgb};

use super::layout::{HEIGHT, WIDTH, layout};

pub(super) fn treemap(report: &Report, cx: &Context<Files>) -> Div {
    let p = colors(cx);
    let tiles = layout(report);
    if tiles.is_empty() {
        return div()
            .p_3()
            .text_color(p.muted)
            .child("本次扫描没有非空文件。可在“当前目录”查看空文件夹和零字节文件。");
    }
    let mut chart = div()
        .relative()
        .w_full()
        .h(px(HEIGHT))
        .flex_shrink_0()
        .overflow_hidden();
    let palette = [
        0x2c60b6, 0x147873, 0x6452ac, 0x336c91, 0x9c5362, 0x397448, 0x88572e, 0x455da2,
    ];
    let white = Hsla::from(rgb(0xffffff));
    for (n, tile) in tiles.into_iter().enumerate() {
        let rect = tile.rect;
        let item = tile.index.map(|i| &report.children[i]);
        let path = item.map(|item| item.path.clone());
        let is_dir = item.is_some_and(|item| item.is_dir);
        let label = item
            .map(|item| name(&item.path))
            .unwrap_or_else(|| "其余项目".to_owned());
        let glyph = item
            .map(|item| file_icon(&item.path, item.is_dir, p).0)
            .unwrap_or("files");
        let value = display_size(tile.bytes);
        let ratio = share(tile.bytes, report.bytes);
        let action = match item {
            None => "查看当前目录列表",
            Some(_) if is_dir => "分析此文件夹",
            Some(_) => "在 Filepace 中定位",
        };
        let hint = format!("{label} · {value} · {ratio}　{action}");
        let color = item.map(|_| palette[n % palette.len()]).unwrap_or(0x53637a);
        let mut block = col()
            .id(("usage-tile", n))
            .size_full()
            .overflow_hidden()
            .rounded_md()
            .role(Role::Button)
            .aria_label(hint.clone())
            .bg(rgb(color))
            .text_color(white)
            .cursor_pointer()
            .hover(|s| s.opacity(0.86))
            .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |this, _, w, cx| {
                if let Some(path) = &path {
                    if is_dir {
                        this.scan_folder(Some(path.clone()), cx);
                    } else {
                        this.locate_result(path, w, cx);
                    }
                } else if let Panel::Analysis(_, section) = &mut this.panel {
                    *section = Section::Children;
                    cx.notify();
                }
            }));
        let spacious = rect.w >= 136. && rect.h >= 84.;
        if rect.w >= 54. && rect.h >= 26. {
            block = block
                .p(px(if spacious { 12. } else { 5. }))
                .justify_between()
                .child(
                    row()
                        .min_w_0()
                        .gap_1()
                        .text_xs()
                        .when(rect.w >= 96., |el| el.child(icon(glyph, 15., white)))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(label),
                        )
                        .when(is_dir && spacious, |el| {
                            el.child(icon("chevron-right", 14., white))
                        }),
                );
            if rect.h >= 52. {
                block = block.child(
                    row()
                        .gap_2()
                        .text_xs()
                        .child(
                            div()
                                .when(spacious, |el| {
                                    el.text_size(px(20.)).font_weight(FontWeight::SEMIBOLD)
                                })
                                .child(ratio),
                        )
                        .when(rect.w >= 158., |el| el.child(div().truncate().child(value))),
                );
            }
        } else if rect.w >= 24. && rect.h >= 24. {
            block = block
                .items_center()
                .justify_center()
                .child(icon(glyph, 14., white));
        }
        chart = chart.child(
            div()
                .absolute()
                .left(relative(rect.x / WIDTH))
                .top(px(rect.y))
                .w(relative(rect.w / WIDTH))
                .h(px(rect.h))
                .p(px(2.))
                .child(block),
        );
    }
    col()
        .gap_2()
        .child(chart)
        .child(div().px_1().text_xs().text_color(p.muted).child(
        "面积表示逻辑大小。点击文件夹下钻，点击文件定位。小于 0.25% 或排名 16 以后的项目合并显示。",
    ))
}
