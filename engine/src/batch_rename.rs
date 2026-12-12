//! Preview binds names to the selected filesystem objects. The caller owns
//! the only handle to the plan and hands it to the queue on confirmation.
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    check_cancelled,
    fs_safety::{ensure_mutation_path, entry_path, missing, rename_exclusive, Directory, Identity},
    recovery::sync_directory,
    strpath,
    transfer::Source,
    undo::{self, Change},
    update, valid_name, Engine, FileChange, Shared,
};

pub(crate) struct Renamed {
    from: PathBuf,
    to: PathBuf,
    identity: Identity,
}

/// Index refers to the original selection, including unchanged rows.
#[derive(Debug)]
pub struct RenameIssue {
    pub index: Option<usize>,
    pub message: String,
}

impl RenameIssue {
    fn at(index: usize, message: String) -> Self {
        Self {
            index: Some(index),
            message,
        }
    }
    fn general(message: impl Into<String>) -> Self {
        Self {
            index: None,
            message: message.into(),
        }
    }
}

/// The preview and the journal share an immutable, transaction-specific record.
pub struct UndoRenamePreview(Arc<[Renamed]>);

impl UndoRenamePreview {
    pub fn changes(&self) -> impl ExactSizeIterator<Item = (&Path, &Path)> {
        self.0
            .iter()
            .map(|item| (item.to.as_path(), item.from.as_path()))
    }
    pub(crate) fn matches(&self, changes: &[Change]) -> bool {
        matches!(changes,[Change::BatchRename(items)] if Arc::ptr_eq(items,&self.0))
    }
}

struct Plan {
    parent: Directory,
    items: Vec<(Source, PathBuf)>,
}

/// A one-use preview. Both sources and destinations are checked again at
/// execution, after any earlier queued file operations have completed.
pub struct RenamePreview {
    plan: Plan,
    created: Instant,
}

impl RenamePreview {
    pub fn changes(&self) -> impl ExactSizeIterator<Item = (&Path, &Path)> {
        self.plan
            .items
            .iter()
            .map(|(source, target)| (source.path.as_path(), target.as_path()))
    }
}

impl std::fmt::Debug for RenamePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenamePreview")
            .field("count", &self.plan.items.len())
            .finish()
    }
}

impl Engine {
    /// Reads source metadata. Call on a background thread for large selections.
    pub fn preview_batch_rename(
        &self,
        edits: Vec<(PathBuf, String)>,
    ) -> Result<RenamePreview, String> {
        self.check_batch_rename(edits)
            .map_err(|issue| issue.message)
    }

    pub fn preview_undo_rename(&self) -> Option<UndoRenamePreview> {
        let history = self.0.undo.lock().unwrap();
        let [Change::BatchRename(changes)] = history.last()?.changes.as_slice() else {
            return None;
        };
        Some(UndoRenamePreview(changes.clone()))
    }

    pub fn check_batch_rename(
        &self,
        edits: Vec<(PathBuf, String)>,
    ) -> Result<RenamePreview, RenameIssue> {
        Ok(RenamePreview {
            plan: prepare(edits)?,
            created: Instant::now(),
        })
    }

    pub fn batch_rename(&self, preview: RenamePreview) -> Result<String, String> {
        if preview.created.elapsed() >= Duration::from_secs(300) {
            return Err("改名预览已过期，请重新检查".into());
        }
        let plan = preview.plan;
        self.submit(
            "rename",
            strpath(&plan.parent.path),
            Box::new(move |state, id, _| {
                let changes = execute(&plan, state, id)?;
                undo::record(
                    state,
                    "撤销批量改名",
                    vec![Change::BatchRename(changes.into())],
                );
                Ok(())
            }),
        )
    }
}

fn validate(parent: &Directory, items: &[(Source, PathBuf)]) -> Result<(), RenameIssue> {
    parent.check().map_err(RenameIssue::general)?;
    let mut aliases: HashMap<_, Vec<_>> = HashMap::new();
    for (source, _) in items {
        if let Some(name) = source.path.file_name().and_then(|name| name.to_str()) {
            aliases
                .entry(name.to_ascii_lowercase())
                .or_default()
                .push(source.identity());
        }
    }
    let mut source_paths = HashSet::new();
    let mut names = HashSet::new();
    let sources: HashSet<_> = items
        .iter()
        .map(|(source, _)| source.path.as_path())
        .collect();
    for (index, (source, target)) in items.iter().enumerate() {
        let mut check = || -> Result<(), String> {
            if source.path.parent() != Some(&parent.path) || target.parent() != Some(&parent.path) {
                return Err("批量改名需要同一文件夹内的项目".into());
            }
            ensure_mutation_path(&source.path)?;
            ensure_mutation_path(target)?;
            source.check()?;
            let name = target
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("目标名称无效")?;
            valid_name(name)?;
            if !source_paths.insert(&source.path) || !names.insert(name.to_lowercase()) {
                return Err(format!("改名结果中存在重复项目：{name}"));
            }
            if !missing(target).map_err(|error| error.to_string())? {
                let selected = sources.contains(target.as_path())
                    || aliases
                        .get(&name.to_ascii_lowercase())
                        .is_some_and(|entries| {
                            Identity::at(target)
                                .ok()
                                .is_some_and(|id| entries.contains(&&id))
                        });
                if !selected {
                    return Err(format!("目标名称已存在：{name}"));
                }
            }
            Ok(())
        };
        check().map_err(|message| RenameIssue::at(index, message))?;
    }
    Ok(())
}

fn prepare(edits: Vec<(PathBuf, String)>) -> Result<Plan, RenameIssue> {
    if edits.len() < 2 || edits.len() > 10_000 {
        return Err(RenameIssue::general("请选择 2 到 10,000 个项目"));
    }
    let mut items = Vec::with_capacity(edits.len());
    for (index, (path, name)) in edits.into_iter().enumerate() {
        let issue = |message| RenameIssue::at(index, message);
        valid_name(&name).map_err(issue)?;
        let path = entry_path(&path).map_err(issue)?;
        let target = path.with_file_name(name);
        items.push((Source::at(path).map_err(issue)?, target));
    }
    let parent =
        Directory::parent(&items[0].0.path).map_err(|e| RenameIssue::general(e.to_string()))?;
    validate(&parent, &items)?;
    items.retain(|(source, target)| &source.path != target);
    if items.is_empty() {
        return Err(RenameIssue::general("文件名没有变化"));
    }
    Ok(Plan { parent, items })
}

fn execute(plan: &Plan, state: &Shared, id: &str) -> Result<Vec<Renamed>, String> {
    validate(&plan.parent, &plan.items).map_err(|issue| issue.message)?;
    let temporary_directory = tempfile::Builder::new()
        .prefix(".filepace-stage-")
        .tempdir_in(&plan.parent.path)
        .map_err(|error| error.to_string())?;
    let stage = Directory::at(temporary_directory.path()).map_err(|e| e.to_string())?;
    let mut recovery = state.recovery.begin(
        id,
        Some(&plan.parent.path),
        &plan.parent.path,
        Some(&stage.path),
        true,
        "批量改名，暂存目录保留各项目原名",
    )?;
    recovery.record_renames(
        plan.items
            .iter()
            .map(|(source, target)| (source.path.clone(), target.clone()))
            .collect(),
    )?;
    // Once we park any original, recursive temporary-directory cleanup
    // would delete user data. Keep it even if the worker panics.
    let _ = temporary_directory.keep();
    recovery.retain();
    let temporary: Vec<_> = plan
        .items
        .iter()
        .map(|(source, _)| stage.path.join(source.path.file_name().unwrap()))
        .collect();
    let mut parked = 0;
    let mut published = 0;
    let mut committed_identities = Vec::with_capacity(plan.items.len());
    let result = (|| {
        for ((source, _), path) in plan.items.iter().zip(&temporary) {
            check_cancelled(state, id)?;
            source.check()?;
            stage.check()?;
            rename_exclusive(&source.path, path).map_err(|error| error.to_string())?;
            parked += 1;
        }
        sync_directory(&stage.path)?;
        sync_directory(&plan.parent.path)?;
        recovery.phase("批量改名，逐项提交新名称")?;
        for ((source, target), path) in plan.items.iter().zip(&temporary) {
            check_cancelled(state, id)?;
            plan.parent.check()?;
            stage.check()?;
            if !Identity::at(path)
                .is_ok_and(|current| source.identity().same_file_after_rename(&current))
            {
                return Err("暂存项目已变更".into());
            }
            rename_exclusive(path, target).map_err(|error| error.to_string())?;
            published += 1;
            let identity = Identity::at(target).map_err(|error| error.to_string())?;
            if !source.identity().same_file_after_rename(&identity) {
                return Err("已改名项目已变更".into());
            }
            committed_identities.push(identity);
        }
        Ok(())
    })();
    if let Err(error) = result {
        let mut recovered = true;
        for ((source, target), path) in plan.items.iter().zip(&temporary).take(published).rev() {
            if plan.parent.check().is_err()
                || stage.check().is_err()
                || !Identity::at(target)
                    .is_ok_and(|current| source.identity().same_file_after_rename(&current))
                || rename_exclusive(target, path).is_err()
            {
                recovered = false;
            }
        }
        for ((source, _), path) in plan.items.iter().zip(&temporary).take(parked).rev() {
            if plan.parent.check().is_err()
                || stage.check().is_err()
                || !Identity::at(path)
                    .is_ok_and(|current| source.identity().same_file_after_rename(&current))
                || rename_exclusive(path, &source.path).is_err()
            {
                recovered = false;
            }
        }
        return if recovered {
            finish_batch(&stage, &plan.parent, &mut recovery)?;
            Err(error)
        } else {
            Err(format!(
                "批量改名未能完整恢复。请检查原位置和 {}：{error}",
                stage.path.display()
            ))
        };
    }
    // All names committed. Even if syncing fails, retain the undo record
    // and report the durability error to the user.
    if let Err(error) = finish_batch(&stage, &plan.parent, &mut recovery) {
        update(state, id, |task| task.errors.push(error));
    }
    update(state, id, |task| {
        task.completed += published as u64;
        task.file_changes
            .extend(plan.items.iter().map(|(source, target)| FileChange {
                from: strpath(&source.path),
                to: Some(strpath(target)),
                kind: "rename".into(),
            }));
    });
    Ok(plan
        .items
        .iter()
        .zip(committed_identities)
        .map(|((source, target), identity)| Renamed {
            from: source.path.clone(),
            to: target.clone(),
            identity,
        })
        .collect())
}

fn finish_batch(
    stage: &Directory,
    parent: &Directory,
    recovery: &mut crate::recovery::Guard,
) -> Result<(), String> {
    parent.check()?;
    stage.check()?;
    fs::remove_dir(&stage.path)
        .map_err(|e| format!("无法清理暂存目录 {}：{e}", stage.path.display()))?;
    sync_directory(&parent.path)?;
    recovery.finish()
}

pub(crate) fn reverse(changes: &[Renamed], state: &Shared, id: &str) -> Result<(), String> {
    let parent = Directory::parent(&changes[0].from).map_err(|error| error.to_string())?;
    let mut items = Vec::with_capacity(changes.len());
    for item in changes {
        let source = Source::at(item.to.clone())?;
        if source.identity() != &item.identity {
            return Err(format!("项目已变更：{}", item.to.display()));
        }
        items.push((source, item.from.clone()));
    }
    execute(&Plan { parent, items }, state, id).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchanges_names_and_undoes_as_one_batch() {
        let folder = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(folder.path()).unwrap();
        let first = root.join("first.txt");
        let second = root.join("second.txt");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();
        #[cfg(windows)]
        for (index, path) in [&first, &second].into_iter().enumerate() {
            use std::{os::windows::io::AsRawHandle, ptr};
            use windows_sys::Win32::{Foundation::FILETIME, Storage::FileSystem::SetFileTime};
            // Distinct creation times make NTFS name tunneling observable even
            // when the fixtures were originally created in the same clock tick.
            let ticks = 132_537_600_000_000_000_u64 + index as u64 * 10_000_000;
            let time = FILETIME {
                dwLowDateTime: ticks as u32,
                dwHighDateTime: (ticks >> 32) as u32,
            };
            let file = fs::OpenOptions::new().write(true).open(path).unwrap();
            assert_ne!(
                unsafe { SetFileTime(file.as_raw_handle() as _, &time, ptr::null(), ptr::null()) },
                0
            );
        }
        let state = Shared::default();
        state
            .tasks
            .lock()
            .unwrap()
            .insert("task".into(), crate::TaskState::default());
        let plan = prepare(vec![
            (first.clone(), "second.txt".into()),
            (second.clone(), "first.txt".into()),
        ])
        .unwrap();
        let changes = execute(&plan, &state, "task").unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"second");
        assert_eq!(fs::read(&second).unwrap(), b"first");
        {
            let tasks = state.tasks.lock().unwrap();
            let mutations = &tasks["task"].file_changes;
            assert_eq!(mutations.len(), 2);
            assert_eq!(mutations[0].from, strpath(&first));
            assert_eq!(mutations[0].to, Some(strpath(&second)));
            assert_eq!(mutations[1].from, strpath(&second));
            assert_eq!(mutations[1].to, Some(strpath(&first)));
        }
        reverse(&changes, &state, "task").unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"first");
        assert_eq!(fs::read(&second).unwrap(), b"second");
        let tasks = state.tasks.lock().unwrap();
        let mutations = &tasks["task"].file_changes;
        assert_eq!(mutations.len(), 4);
        assert_eq!(mutations[2].from, strpath(&second));
        assert_eq!(mutations[2].to, Some(strpath(&first)));
        assert_eq!(mutations[3].from, strpath(&first));
        assert_eq!(mutations[3].to, Some(strpath(&second)));
    }

    #[test]
    fn refuses_undo_when_a_committed_name_was_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("source.txt");
        let other = folder.path().join("other.txt");
        fs::write(&source, b"original").unwrap();
        fs::write(&other, b"other original").unwrap();
        let state = Shared::default();
        state
            .tasks
            .lock()
            .unwrap()
            .insert("task".into(), crate::TaskState::default());
        let plan = prepare(vec![
            (source.clone(), "renamed.txt".into()),
            (other.clone(), "other-renamed.txt".into()),
        ])
        .unwrap();
        let changes = execute(&plan, &state, "task").unwrap();
        let target = folder.path().join("renamed.txt");
        let parked = folder.path().join("parked.txt");
        fs::rename(&target, &parked).unwrap();
        fs::write(&target, b"replacement").unwrap();
        assert!(reverse(&changes, &state, "task").is_err());
        assert_eq!(fs::read(target).unwrap(), b"replacement");
        assert_eq!(fs::read(parked).unwrap(), b"original");
        assert_eq!(
            fs::read(folder.path().join("other-renamed.txt")).unwrap(),
            b"other original"
        );
        assert!(!source.exists());
    }
}
