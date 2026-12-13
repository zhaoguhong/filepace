use super::rows::virtual_rows;
use super::*;
use gpui::TestSupportExt;
use std::sync::Arc;

fn folder_name(path: &Path) -> &std::ffi::OsStr {
    path.file_stem().unwrap_or_default()
}

impl Files {
    pub(super) fn archive_preview(
        &self,
        data: &tools::Archive,
        scroll: &UniformListScrollHandle,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let count = data.entries.len();
        let height = (window.viewport_size().height - px(280.))
            .clamp(px(96.), px(450.))
            .min(px(count.max(3) as f32 * 32.));
        col()
            .p_3()
            .gap_2()
            .child(
                row()
                    .gap_2()
                    .child(icon("archive", 18., p.accent))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_ellipsis_middle()
                            .child(name(&data.path)),
                    )
                    .child(format!("{count} 项  ·  {}", display_size(data.size)))
                    .child(self.ask_results_button(cx)),
            )
            .child(div().text_xs().text_color(p.muted).child(format!(
                "只读预览。解压时将创建「{}」文件夹，可另选目标位置。",
                folder_name(&data.path).to_string_lossy()
            )))
            .child(virtual_rows(
                "archive-entries",
                count,
                scroll,
                height,
                |this, i, cx| {
                    let Panel::Archive(data, _) = &this.panel else {
                        return None;
                    };
                    let (name, size) = data.entries.get(i)?;
                    let p = colors(cx);
                    let folder = name.ends_with('/');
                    let (glyph, tint) = file_icon(Path::new(name), folder, p);
                    let full = name.clone();
                    Some(
                        row()
                            .h(px(32.))
                            .px_2()
                            .gap_2()
                            .w_full()
                            .when(i % 2 == 0, |el| el.bg(p.sidebar))
                            .child(icon(glyph, 16., tint))
                            .child(
                                div()
                                    .id(("archive-file", i))
                                    .flex_1()
                                    .truncate()
                                    .text_ellipsis_middle()
                                    .child(name.clone())
                                    .tooltip(move |w, cx| {
                                        gpui::component::tooltip::Tooltip::new(full.clone())
                                            .build(w, cx)
                                    }),
                            )
                            .child(div().text_xs().text_color(p.muted).child(if folder {
                                "文件夹".into()
                            } else {
                                display_size(*size)
                            })),
                    )
                },
                cx,
            ))
    }

    fn choose_extraction_folder(&mut self, cx: &mut Context<Self>) {
        let Panel::Extract { sources, .. } = &self.panel else {
            return;
        };
        let ticket = Arc::downgrade(sources);
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择解压目录".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                if let Panel::Extract {
                    sources,
                    destination,
                    ..
                } = &mut this.panel
                    && ticket.ptr_eq(&Arc::downgrade(sources))
                {
                    match result {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.into_iter().next() {
                                *destination = path;
                            }
                        }
                        Ok(Err(e)) => this.message = format!("无法选择目录。{e}"),
                        _ => {}
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn extract_panel(
        &self,
        sources: &[PathBuf],
        destination: &Path,
        scroll: &UniformListScrollHandle,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = colors(cx);
        let count = sources.len();
        let height = (window.viewport_size().height - px(340.))
            .clamp(px(96.), px(352.))
            .min(px(52. * count as f32));
        let switch = |side: usize, label: &'static str| {
            let tab = self.browser.tab(side);
            button(("unzip-target", side), "folder", label, p)
                .when(destination == tab.path, |el| {
                    el.bg(p.selected).text_color(p.accent)
                })
                .when(tab.unavailable, inactive)
                .when(!tab.unavailable, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        if let Panel::Extract { destination, .. } = &mut this.panel {
                            *destination = this.browser.tab(side).path.clone();
                            cx.notify();
                        }
                    }))
                })
                .test_support()
        };
        col()
            .gap_2()
            .p_3()
            .child(
                row()
                    .gap_2()
                    .child(format!("解压 {count} 个压缩包到"))
                    .child(div().flex_1())
                    .child(switch(
                        0,
                        if self.browser.split {
                            "左栏"
                        } else {
                            "当前目录"
                        },
                    ))
                    .when(self.browser.split, |el| el.child(switch(1, "右栏")))
                    .child(
                        button("choose-extraction", "", "选择文件夹…", p).on_click(
                            cx.listener(|this, _, _, cx| this.choose_extraction_folder(cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .text_color(p.accent)
                    .p_2()
                    .bg(p.sidebar)
                    .rounded_md()
                    .child(destination.display().to_string()),
            )
            .child(virtual_rows(
                "unzip-entries",
                count,
                scroll,
                height,
                |this, i, cx| {
                    let Panel::Extract {
                        sources,
                        destination,
                        ..
                    } = &this.panel
                    else {
                        return None;
                    };
                    let src = sources.get(i)?;
                    let output = destination.join(folder_name(src)).display().to_string();
                    let p = colors(cx);
                    Some(
                        row()
                            .w_full()
                            .h(px(52.))
                            .gap_2()
                            .px_2()
                            .child(icon("archive", 18., p.muted))
                            .child(
                                col()
                                    .flex_1()
                                    .gap_1()
                                    .child(div().truncate().text_ellipsis_middle().child(name(src)))
                                    .child(
                                        div()
                                            .id(("unzip-out", i))
                                            .text_xs()
                                            .text_color(p.muted)
                                            .truncate()
                                            .text_ellipsis_middle()
                                            .child(output.clone())
                                            .tooltip(move |w, cx| {
                                                gpui::component::tooltip::Tooltip::new(
                                                    output.clone(),
                                                )
                                                .build(w, cx)
                                            }),
                                    ),
                            ),
                    )
                },
                cx,
            ))
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(p.muted)
                            .child("每个包解到单独的文件夹，遇到同名项目会询问。"),
                    )
                    .child(
                        button("cancel-extraction", "", "取消", p)
                            .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                    )
                    .child(
                        button("extract-all", "archive-restore", "开始解压", p)
                            .bg(p.selected)
                            .text_color(p.accent)
                            .on_click(cx.listener(|this, _, w, cx| {
                                let Panel::Extract {
                                    sources,
                                    destination,
                                    ..
                                } = std::mem::take(&mut this.panel)
                                else {
                                    return;
                                };
                                let result = this
                                    .engine
                                    .extract_many(sources.to_vec(), destination.clone());
                                this.dismiss(w, cx);
                                if result.is_ok() {
                                    this.panel = Panel::Tasks;
                                }
                                let active = this.browser.active_pane;
                                let side = if this.browser.split
                                    && this.browser.tab(active).path != destination
                                    && this.browser.tab(1 - active).path == destination
                                {
                                    1 - active
                                } else {
                                    active
                                };
                                this.submitted_to(side, result);
                            }))
                            .test_support(),
                    ),
            )
    }
}
