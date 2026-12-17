//! A model supplies only group membership. Both the target and confirmation
//! come from the desktop. CutSelection binds source identities without ever
//! publishing a clipboard operation.
use super::*;
use filepace_engine::CutSelection;
use std::sync::{Arc, atomic::AtomicBool};

#[derive(PartialEq)]
struct SourceGroup {
    owner: gpui::EntityId,
    turn: usize,
    group: usize,
    label: String,
    paths: Vec<PathBuf>,
}

struct Review {
    cut: CutSelection,
    destination: PathBuf,
}

impl Review {
    fn new(cut: CutSelection, folder: PathBuf) -> Result<Self, String> {
        if !folder.is_absolute() || !folder.is_dir() {
            return Err("请选择现有文件夹。".into());
        }
        let destination = folder
            .canonicalize()
            .map_err(|e| format!("无法读取目标文件夹。{e}"))?;
        for path in cut.paths() {
            let from = path
                .canonicalize()
                .map_err(|e| format!("无法核对源项目。{e}"))?;
            if from.parent() == Some(&destination) {
                return Err("组内有项目已经在目标文件夹中，请选择其他位置。".into());
            }
            if destination.starts_with(&from) {
                return Err("不能将文件夹移到自身或子目录中。".into());
            }
        }
        Ok(Self { cut, destination })
    }

    fn submit(self, engine: &Engine) -> Result<String, String> {
        engine.move_cut(self.cut, self.destination)
    }
}

pub(in crate::ui) struct GroupMove {
    source: SourceGroup,
    ticket: Arc<AtomicBool>,
    ready: Option<Review>,
}

impl Drop for GroupMove {
    fn drop(&mut self) {
        self.ticket.store(true, Ordering::Relaxed);
    }
}

impl Files {
    fn source_group(&self, i: usize, index: usize) -> Option<SourceGroup> {
        let turn = self.chat.turns.get(i)?;
        let side = self.browser.active_pane;
        let tab = self.browser.tab(side);
        let context = turn.context.as_ref()?;
        let original = context.selection.as_deref()?;
        if !self.chat.visible
            || self.chat.busy()
            || turn.error.is_some()
            || turn.side != side
            || context.side != side
            || tab.path != turn.directory
            || context.directory.as_ref() != Some(&tab.path)
            || tab.loading
            || tab.unavailable
            || original.len() < context.lines.len()
        {
            return None;
        }
        let Plan::Organize(groups) = plan(turn)? else {
            return None;
        };
        let group = groups.get(index)?;
        let previous = turn.active_group.and_then(|n| groups.get(n));
        let rows = group_rows(&self.browser, original, previous, Some(group))?;
        let entries = self.browser.entries(side);
        let mut paths = Vec::new();
        for (&row, &number) in rows.iter().zip(&group.items) {
            let entry = &entries[row];
            if context.items.get(number - 1) != Some(&Source::entry(entry)) {
                return None;
            }
            paths.push(entry.path.clone());
        }
        Some(SourceGroup {
            owner: self.chat.input.entity_id(),
            turn: i,
            group: index,
            label: group.label.clone(),
            paths,
        })
    }

    fn begin_group_move(
        &mut self,
        i: usize,
        group: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Arc<AtomicBool>, Vec<PathBuf>)> {
        if !matches!(self.panel, Panel::None) {
            return None;
        }
        let Some(source) = self.source_group(i, group) else {
            self.chat.notice = Some(if self.chat.busy() {
                "请等待助手完成回复再移动。".into()
            } else {
                STALE.into()
            });
            cx.notify();
            return None;
        };
        let paths = source.paths.clone();
        let ticket = Arc::new(AtomicBool::new(false));
        self.chat.notice = None;
        self.panel = Panel::GroupMove(Box::new(GroupMove {
            source,
            ticket: ticket.clone(),
            ready: None,
        }));
        self.dialog_focus.focus(w, cx);
        cx.notify();
        Some((ticket, paths))
    }

    pub(super) fn choose_group_folder(
        &mut self,
        i: usize,
        group: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((ticket, paths)) = self.begin_group_move(i, group, w, cx) else {
            return;
        };
        let cancel = ticket.clone();
        let snapshot = cx
            .background_executor()
            .spawn(async move { CutSelection::capture(paths, &cancel) });
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择移动到的文件夹".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 && !ticket.load(Ordering::Relaxed) => {
                    let path = paths.pop().unwrap();
                    let cut = snapshot.await;
                    cx.background_executor()
                        .spawn(async move { Review::new(cut?, path).map(Some) })
                        .await
                }
                Ok(Err(e)) => Err(format!("无法选择目标文件夹。{e}")),
                _ => Ok(None),
            };
            let _ = this.update_in(cx, |this, w, cx| {
                this.finish_group_picker(&ticket, result, w, cx)
            });
        })
        .detach();
    }

    fn finish_group_picker(
        &mut self,
        ticket: &Arc<AtomicBool>,
        result: Result<Option<Review>, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Panel::GroupMove(panel) = &self.panel else {
            return;
        };
        if !Arc::ptr_eq(&panel.ticket, ticket) || panel.ready.is_some() {
            return;
        }
        let source = &panel.source;
        let error = match result {
            Ok(Some(review))
                if self.source_group(source.turn, source.group).as_ref() == Some(source)
                    && review.cut.paths() == source.paths =>
            {
                if let Panel::GroupMove(panel) = &mut self.panel {
                    panel.ready = Some(review);
                    cx.notify();
                }
                return;
            }
            Ok(Some(_)) => Some(STALE.to_owned()),
            Ok(None) => None,
            Err(e) => Some(e),
        };
        let same_owner = source.owner == self.chat.input.entity_id();
        self.dismiss(w, cx);
        if same_owner {
            self.chat.notice = error;
            self.chat.focus(w, cx);
        }
    }

    fn confirm_group_move(
        &mut self,
        ticket: &Arc<AtomicBool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Panel::GroupMove(panel) = &self.panel else {
            return;
        };
        if !Arc::ptr_eq(&panel.ticket, ticket) || panel.ready.is_none() {
            return;
        }
        let source = &panel.source;
        if self.source_group(source.turn, source.group).as_ref() != Some(source) {
            let same_owner = source.owner == self.chat.input.entity_id();
            self.dismiss(w, cx);
            if same_owner {
                self.chat.notice = Some(STALE.into());
            }
            return;
        }
        let Panel::GroupMove(panel) = &mut self.panel else {
            return;
        };
        if let Some(review) = panel.ready.take() {
            self.dismiss(w, cx);
            self.submitted(review.submit(&self.engine));
        }
    }

    pub(in crate::ui) fn group_move_panel(&self, cx: &Context<Self>) -> Div {
        let Panel::GroupMove(panel) = &self.panel else {
            return col();
        };
        let p = colors(cx);
        let ticket = panel.ticket.clone();
        let mut body = col().p_3().gap_2();
        let mut footer = row().gap_2().justify_end().child(
            panels::button("cancel-group-move", "", "取消", p)
                .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx)))
                .test_support(),
        );
        if let Some(review) = &panel.ready {
            let paths = review.cut.paths();
            let mut list = col().gap_1().p_2().bg(p.sidebar).rounded_md();
            for path in paths {
                list = list.child(div().flex_shrink_0().child(path.display().to_string()));
            }
            body = body
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                    "{} · 共 {} 项",
                    panel.source.label,
                    paths.len()
                )))
                .child(
                    list.id("group-move-sources")
                        .max_h(px(224.))
                        .overflow_y_scroll(),
                )
                .child(div().text_xs().text_color(p.muted).child("目标文件夹"))
                .child(
                    div()
                        .text_color(p.accent)
                        .child(review.destination.display().to_string()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child("确认后开始移动，遇到同名项目会提示处理。"),
                );
            footer = footer.child(
                panels::button("confirm-group-move", "folder", "确认移动", p)
                    .bg(p.selected)
                    .text_color(p.accent)
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.confirm_group_move(&ticket, w, cx)),
                    )
                    .test_support(),
            );
        } else {
            body = body.child("请选择目标文件夹，核对清单后再移动。");
        }
        body.child(footer)
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn demo_group_move(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let target = tempfile::tempdir().unwrap();
        let (old, _) = self.begin_group_move(i, 0, w, cx).unwrap();
        self.dismiss(w, cx);
        let (ticket, paths) = self.begin_group_move(i, 1, w, cx).unwrap();
        assert_eq!(paths.len(), 1);
        let before = self.engine.tasks().len();
        let source = paths[0].clone();
        let cut = CutSelection::capture(paths, &ticket).unwrap();
        self.finish_group_picker(&old, Ok(None), w, cx);
        assert!(matches!(self.panel, Panel::GroupMove(_)));
        let review = Review::new(cut, target.path().into()).unwrap();
        self.finish_group_picker(&ticket, Ok(Some(review)), w, cx);
        assert!(matches!(&self.panel,Panel::GroupMove(panel) if panel.ready.is_some()));
        let _ = self.group_move_panel(cx);
        self.cancel_overlay(w, cx);
        self.confirm_group_move(&ticket, w, cx);
        assert!(matches!(self.panel, Panel::None));
        assert_eq!(before, self.engine.tasks().len());
        assert!(source.exists() && target.path().read_dir().unwrap().next().is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};

    #[test]
    fn move_review_rejects_invalid_destinations_and_binds_the_sources_before_confirmation() {
        for replace in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let source = root.join("发票.pdf");
            let other = root.join("合同.pdf");
            let destination = root.join("归档");
            fs::create_dir(&destination).unwrap();
            fs::write(&source, b"invoice").unwrap();
            fs::write(&other, b"contract").unwrap();
            let capture =
                |path: &Path| CutSelection::capture(vec![path.to_owned()], &false.into()).unwrap();
            for target in [root, other.as_path(), Path::new("relative")] {
                assert!(Review::new(capture(&source), target.to_owned()).is_err());
            }
            assert!(Review::new(capture(&destination), destination.clone()).is_err());
            let engine = Engine::new(root.join("profile")).unwrap();
            let review = Review::new(capture(&source), destination.clone()).unwrap();
            assert!(engine.tasks().is_empty());
            if replace {
                fs::rename(&source, root.join("备份.pdf")).unwrap();
                fs::write(&source, b"changed").unwrap();
            }
            let id = review.submit(&engine).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let task = engine.tasks().into_iter().find(|t| t.id == id).unwrap();
                if !task.active() {
                    assert_eq!(task.status, if replace { "error" } else { "done" });
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(fs::read(&other).unwrap(), b"contract");
            if replace {
                assert_eq!(fs::read(&source).unwrap(), b"changed");
                assert_eq!(fs::read(root.join("备份.pdf")).unwrap(), b"invoice");
                assert!(destination.read_dir().unwrap().next().is_none());
            } else {
                assert!(!source.exists());
                assert_eq!(fs::read(destination.join("发票.pdf")).unwrap(), b"invoice");
            }
        }
    }
}
