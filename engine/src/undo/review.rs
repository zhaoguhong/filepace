//! A task card can only undo the latest committed move. The preview holds a
//! key, never a list of user-supplied paths. Page through the journal in the
//! exact order reverse() will use and check the key again on the worker.
use super::{Change, UndoRecord};
use crate::{Engine, UndoRenamePreview};
use std::path::PathBuf;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveUndo {
    #[default]
    NotUndone,
    Incomplete,
    Undone,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MoveToken {
    pub(crate) task: String,
    pub(crate) attempt: u64,
}

impl MoveToken {
    pub(super) fn new(id: &str) -> Self {
        Self {
            task: id.to_owned(),
            attempt: 0,
        }
    }
}

pub struct UndoMovePreview {
    token: MoveToken,
    count: usize,
}

impl UndoMovePreview {
    pub fn task_id(&self) -> &str {
        &self.token.task
    }

    pub fn count(&self) -> usize {
        self.count
    }

    fn matches(&self, record: &UndoRecord) -> bool {
        record.origin.as_ref() == Some(&self.token)
            && self.count == record.changes.len() + record.pending_modes.len()
    }
}

pub(crate) enum ExpectedUndo {
    Rename(UndoRenamePreview),
    Move(UndoMovePreview),
}

impl ExpectedUndo {
    pub(crate) fn matches(&self, record: &UndoRecord) -> bool {
        match self {
            Self::Rename(preview) => preview.matches(&record.changes),
            Self::Move(preview) => preview.matches(record),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum UndoMoveStep {
    MoveBack { current: PathBuf, original: PathBuf },
    RecreateFolder(PathBuf),
    RemoveIfEmpty(PathBuf),
    RestorePermissions(PathBuf),
}

impl UndoRecord {
    fn move_step(&self, i: usize) -> Option<UndoMoveStep> {
        if i >= self.changes.len() {
            let index = i - self.changes.len();
            let pending = self.pending_modes.iter().rev().nth(index)?;
            return Some(UndoMoveStep::RestorePermissions(
                pending.directory.path.clone(),
            ));
        }
        Some(match &self.changes[self.changes.len() - 1 - i] {
            Change::Moved { from, to, .. } => UndoMoveStep::MoveBack {
                current: to.clone(),
                original: from.clone(),
            },
            Change::RemovedDirectory { from, .. } => UndoMoveStep::RecreateFolder(from.clone()),
            Change::MadeDirectory { path, .. } => UndoMoveStep::RemoveIfEmpty(path.clone()),
            Change::BatchRename(_) => return None,
        })
    }
}

impl Engine {
    fn with_latest_move<T>(
        &self,
        f: impl FnOnce(&UndoRecord, &MoveToken) -> Option<T>,
    ) -> Option<T> {
        let tasks = self.0.tasks.lock().unwrap();
        if tasks.values().any(|task| crate::is_active(&task.status)) {
            return None;
        }
        let history = self.0.undo.lock().unwrap();
        let top = history.last()?;
        let token = top.origin.as_ref()?;
        tasks.get(&token.task)?;
        f(top, token)
    }

    pub fn preview_undo_move(&self) -> Option<UndoMovePreview> {
        self.with_latest_move(|record, token| {
            Some(UndoMovePreview {
                token: token.clone(),
                count: record.changes.len() + record.pending_modes.len(),
            })
        })
    }

    pub fn undo_move_steps(
        &self,
        preview: &UndoMovePreview,
        offset: usize,
        limit: usize,
    ) -> Option<Vec<UndoMoveStep>> {
        self.with_latest_move(|top, _| {
            if !preview.matches(top) {
                return None;
            }
            (offset..preview.count())
                .take(limit.min(100))
                .map(|i| top.move_step(i))
                .collect()
        })
    }

    pub fn undo_move(&self, preview: UndoMovePreview) -> Result<String, String> {
        self.with_latest_move(|top, _| preview.matches(top).then_some(()))
            .ok_or("撤销记录已变化，请重新核对")?;
        self.submit_undo(Some(ExpectedUndo::Move(preview)))
    }
}
