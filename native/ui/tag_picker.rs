//! The numeric color is stored in Finder metadata and existing Filepace
//! catalogs. Keep these in Finder order, with zero for a label without color.
use super::*;
use crate::tags;
use crate::ui::panels::button;
use gpui::{Div, rgb};

const COLORS: [(&str, Option<u32>); 8] = [
    ("无色", None),
    ("灰色", Some(0x858991)),
    ("绿色", Some(0x56a747)),
    ("紫色", Some(0x9b6bc5)),
    ("蓝色", Some(0x4f91d5)),
    ("黄色", Some(0xd8b23d)),
    ("红色", Some(0xdc665f)),
    ("橙色", Some(0xe69549)),
];

pub(super) fn tag_dot(color: u8, p: Palette) -> Div {
    let dot = div().size(px(10.)).flex_shrink_0().rounded_full();
    match COLORS.get(usize::from(color)).and_then(|item| item.1) {
        Some(fill) => dot.bg(rgb(fill)),
        None => dot.border_1().border_color(p.muted),
    }
}

impl Files {
    pub(super) fn tag_color_picker(&self, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let mut swatches = row().gap_1();
        for (index, (label, _)) in COLORS.into_iter().enumerate() {
            let color = index as u8;
            let selected = self.tag_color == color;
            swatches = swatches.child(
                button(("tag-color", index), "", "", p)
                    .aria_label(label)
                    .aria_selected(selected)
                    .flex_1()
                    .flex_col()
                    .gap_1()
                    .px_1()
                    .h(px(48.))
                    .text_xs()
                    .when(selected, |el| {
                        el.bg(p.selected)
                            .border_1()
                            .border_color(p.accent)
                            .text_color(p.accent)
                    })
                    .child(tag_dot(color, p))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tag_color = color;
                        cx.notify();
                    })),
            );
        }
        col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("标签颜色（可选）"),
            )
            .child(swatches)
    }

    pub(super) fn tag_panel(
        &self,
        paths: &[PathBuf],
        catalog: &tags::Tags,
        first: &tags::Item,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let batch = paths.len() > 1;
        let heading = match paths {
            [path] => name(path),
            _ => format!("已选择 {} 个项目", paths.len()),
        };
        let mut body = col().p_3().gap_1().child(
            row()
                .gap_2()
                .pb_2()
                .border_b_1()
                .border_color(p.line)
                .child(div().flex_1().min_w_0().truncate().child(heading))
                .child(
                    button("new-tag", "plus", "新增标签", p)
                        .bg(p.selected)
                        .text_color(p.accent)
                        .on_click(cx.listener(|this, _, w, cx| {
                            if let Panel::Tags(paths, _, _) = &mut this.panel {
                                let paths = std::mem::take(paths);
                                this.act(Action::Edit(Edit::Tag(paths)), w, cx);
                            }
                        })),
                ),
        );
        // For a batch, use the catalog color rather than recoloring every
        // item to match whichever file happened to appear first.
        let mut names = catalog.clone();
        for (label, color) in &first.tags {
            if !batch || !names.contains_key(label) {
                names.insert(label.clone(), *color);
            }
        }
        for (i, (label, color)) in names.into_iter().enumerate() {
            // The panel only has authoritative membership for a single
            // selection. Never infer a whole batch's state from its first item.
            let applied = !batch && first.tags.contains_key(&label);
            let action = |remove: bool| {
                let (id, glyph, title) = match (batch, remove) {
                    (true, true) => ("tag-remove", "minus", "全部移除"),
                    (true, false) => ("tag-add", "plus", "全部添加"),
                    (false, true) => ("tag-remove", "minus", "移除"),
                    (false, false) => ("tag-add", "plus", "添加"),
                };
                let label = label.clone();
                button((id, i), glyph, title, p)
                    .aria_label(format!("{title}标签「{label}」"))
                    .text_sm()
                    .h(px(28.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let Panel::Tags(paths, _, _) = &mut this.panel else {
                            return;
                        };
                        let paths = std::mem::take(paths);
                        let dir = this.shared.borrow().dir.clone();
                        let (add, remove) = if remove {
                            (tags::Tags::new(), vec![label.clone()])
                        } else {
                            ([(label.clone(), color)].into(), vec![])
                        };
                        this.submitted(tags::edit(&this.engine, &dir, paths, add, remove));
                        this.dismiss(w, cx);
                    }))
            };
            body = body.child(
                row()
                    .h(px(32.))
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .when(applied, |el| el.bg(p.selected))
                    .child(tag_dot(color, p))
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .when(applied, |el| el.child(icon("check", 15., p.accent)))
                    .when(!applied, |el| el.child(action(false)))
                    .when(applied || batch, |el| el.child(action(true))),
            );
        }
        body.child(
            div()
                .mt_2()
                .text_xs()
                .text_color(p.muted)
                .child(if !batch && first.local {
                    "此项目含本地标签。"
                } else {
                    "系统不支持的标签仅保存在 Filepace 中。"
                }),
        )
    }
}
