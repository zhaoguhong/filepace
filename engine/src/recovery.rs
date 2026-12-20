//! Durable intent records. Restarting only reports interrupted work; it never
//! guesses whether a rename committed or removes a surviving source/backup.
use crate::{
    fs_safety::{Directory, Identity, Snapshot},
    open_regular_file, strpath,
    transfer::Source,
    Shared, TaskState,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
mod review;
pub use review::{
    RecoveryGroup, RecoveryItem, RecoveryLocation, RecoveryOverview, RecoveryPage, RecoveryState,
};

#[derive(Default)]
pub(crate) struct RecoveryLog {
    directory: Mutex<Option<Directory>>,
    notices: Mutex<HashMap<String, (Source, Arc<Record>)>>,
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    id: String,
    task: String,
    source: Option<PathBuf>,
    target: PathBuf,
    stage: Option<PathBuf>,
    backup: Option<PathBuf>,
    moving: bool,
    phase: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    renames: Vec<(PathBuf, PathBuf)>,
    // Direct moves use the same list of rename pairs as batch renaming,
    // but never park the sources under a temporary name.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    direct_moves: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    copies: Vec<(PathBuf, PathBuf)>,
}

pub(crate) struct Guard {
    file: Option<JournalFile>,
    record: Record,
    retain: bool,
}

struct JournalFile {
    folder: Directory,
    path: PathBuf,
    // Nothing belongs to this guard until its first exclusive publication.
    written: Option<Snapshot>,
}

impl JournalFile {
    fn check(&self) -> Result<(), String> {
        self.folder.check().map_err(|_| {
            format!(
                "文件任务记录目录已变更或不可用，请恢复原目录：{}",
                self.folder.path.display()
            )
        })?;
        if self
            .written
            .as_ref()
            .is_some_and(|expected| !expected.matches(&self.path))
        {
            return Err(format!(
                "文件任务记录已变更，请核对来源和目标：{}",
                self.path.display()
            ));
        }
        Ok(())
    }

    fn publish(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.check()?;
        let parent = &self.folder.path;
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(write_error)?;
        file.write_all(bytes).map_err(write_error)?;
        file.as_file().sync_all().map_err(write_error)?;
        let identity = Identity::from_file(file.as_file()).map_err(write_error)?;
        self.check()?;
        let published = if self.written.is_some() {
            file.persist(&self.path)
        } else {
            file.persist_noclobber(&self.path)
        }
        .map_err(|e| write_error(e.error))?;
        // A Windows writer can publish the final timestamp only on close.
        drop(published);
        let meta = self.path.symlink_metadata().map_err(write_error)?;
        let current = Snapshot::at(&self.path, &meta).map_err(write_error)?;
        if !identity.same_file_after_rename(&current.identity) || meta.len() != bytes.len() as u64 {
            return Err("文件任务记录在写入后已变更，请核对来源和目标".into());
        }
        self.written = Some(current);
        sync_directory(parent).map_err(|error| format!("无法同步文件任务记录目录：{error}"))
    }
}

fn write_error(error: io::Error) -> String {
    use io::ErrorKind;
    match error.kind() {
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
            "无法保存文件任务记录，请检查 Filepace 配置目录的写入权限".into()
        }
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            "无法保存文件任务记录，请检查配置目录所在磁盘的可用空间".into()
        }
        ErrorKind::NotFound | ErrorKind::NotADirectory => {
            "文件任务记录目录不可用，请检查 Filepace 配置目录".into()
        }
        _ => format!("无法保存文件任务记录：{error}"),
    }
}

pub(crate) fn sync_directory(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    fs::File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|error| error.to_string())?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

impl RecoveryLog {
    pub(crate) fn initialize(&self, directory: PathBuf, shared: &Shared) -> Result<(), String> {
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let folder = Directory::at(&directory).map_err(write_error)?;
        let mut tasks = shared.tasks.lock().unwrap();
        for entry in fs::read_dir(&directory).map_err(|error| error.to_string())? {
            let path = entry.map_err(|error| error.to_string())?.path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            if path
                .symlink_metadata()
                .is_ok_and(|metadata| !metadata.is_file() || crate::fs_safety::is_link(&metadata))
            {
                continue;
            }
            let id = format!("recovery-{stem}");
            let task = match Record::load(&path, stem, &folder) {
                Some((journal, record)) => {
                    let mut errors = vec![
                        "上次文件操作中断，请核对以下位置。Filepace 未自动继续传输或删除任何项目。"
                            .into(),
                        format!("最后记录的阶段：{}（实际提交状态需核对）", record.phase),
                    ];
                    if let Some(source) = &record.source {
                        errors.push(format!("源位置：{}", source.display()));
                    }
                    errors.push(format!("目标位置：{}", record.target.display()));
                    if let Some(stage) = &record.stage {
                        errors.push(format!("暂存位置（可能已不存在）：{}", stage.display()));
                    }
                    if let Some(backup) = &record.backup {
                        errors.push(format!(
                            "旧目标备份（如仍存在，请先保留）：{}",
                            backup.display()
                        ));
                    }
                    if !record.copies.is_empty() {
                        errors.push(format!(
                            "{} 个待核对的复制项目，记录位于 {}",
                            record.copies.len(),
                            path.display()
                        ));
                        for (source, target) in &record.copies {
                            errors.push(format!("{} → {}", source.display(), target.display()));
                        }
                    }
                    if record.direct_moves {
                        errors.push(format!(
                            "{} 个待核对的移动项目，记录位于 {}",
                            record.renames.len(),
                            path.display()
                        ));
                    } else if !record.renames.is_empty() {
                        errors.push(format!(
                            "{} 个项目的原名与新名记录在 {}",
                            record.renames.len(),
                            path.display()
                        ));
                    }
                    let task = TaskState {
                        kind: if !record.renames.is_empty() && !record.direct_moves {
                            "rename"
                        } else if record.moving {
                            "move"
                        } else {
                            "copy"
                        }
                        .into(),
                        current: strpath(&record.target),
                        recovery_count: record.count(),
                        phase: "中断后待核对".into(),
                        errors,
                        ..Default::default()
                    };
                    self.notices
                        .lock()
                        .unwrap()
                        .insert(id.clone(), (journal, Arc::new(record)));
                    task
                }
                None => TaskState {
                    phase: "恢复记录需要检查".into(),
                    errors: vec![format!(
                        "无法核实这条记录，已保留原文件：{}",
                        path.display()
                    )],
                    ..Default::default()
                },
            };
            let sequence = shared
                .task_sequence
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tasks.insert(
                id.clone(),
                TaskState {
                    id,
                    sequence,
                    status: "error".into(),
                    ..task
                },
            );
        }
        *self.directory.lock().unwrap() = Some(folder);
        Ok(())
    }

    pub(crate) fn begin(
        &self,
        task: &str,
        source: Option<&Path>,
        target: &Path,
        stage: Option<&Path>,
        moving: bool,
        phase: &str,
    ) -> Result<Guard, String> {
        self.start(Record {
            task: task.into(),
            source: source.map(Path::to_owned),
            target: target.into(),
            stage: stage.map(Path::to_owned),
            moving,
            phase: phase.into(),
            ..Default::default()
        })
    }

    pub(crate) fn begin_moves(
        &self,
        task: &str,
        target: &Path,
        renames: Vec<(PathBuf, PathBuf)>,
    ) -> Result<Guard, String> {
        self.start(Record {
            task: task.into(),
            target: target.into(),
            moving: true,
            direct_moves: true,
            phase: "分批移动。部分文件可能尚未移动，请逐项核对来源和目标。".into(),
            renames,
            ..Default::default()
        })
    }

    pub(crate) fn begin_copies(
        &self,
        task: &str,
        target: &Path,
        stage: &Path,
        copies: Vec<(PathBuf, PathBuf)>,
    ) -> Result<Guard, String> {
        self.start(Record {
            task: task.into(),
            target: target.into(),
            stage: Some(stage.into()),
            phase: "分批复制，源文件保留，部分目标可能已提交".into(),
            copies,
            ..Default::default()
        })
    }

    fn start(&self, mut record: Record) -> Result<Guard, String> {
        let id = uuid::Uuid::new_v4().to_string();
        let file = self
            .directory
            .lock()
            .unwrap()
            .as_ref()
            .map(|folder| JournalFile {
                folder: folder.clone(),
                path: folder.path.join(format!("{id}.json")),
                written: None,
            });
        record.id = id;
        let mut guard = Guard {
            file,
            record,
            retain: false,
        };
        guard.persist()?;
        Ok(guard)
    }

    // Clearing a notice acknowledges only its journal; user files are untouched.
    pub(crate) fn acknowledge(&self, id: &str) -> Result<(), String> {
        // Never derive a filename from a caller's task ID. Only remove
        // records whose identity and metadata still match the startup scan.
        let mut notices = self.notices.lock().unwrap();
        let (source, _) = notices.get(id).ok_or("恢复记录不存在或无法安全核对")?;
        source
            .check()
            .map_err(|_| "恢复记录已变更，已保留现有文件。请重新打开 Filepace 核对。")?;
        fs::remove_file(&source.path).map_err(|error| error.to_string())?;
        sync_directory(source.path.parent().ok_or("恢复记录路径无效")?)?;
        notices.remove(id);
        Ok(())
    }
}

impl Guard {
    pub(crate) fn committed(&self) -> bool {
        self.retain
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        self.file.as_ref().map_or(Ok(()), JournalFile::check)
    }

    pub(crate) fn covers_move(&self, from: &Path, to: &Path) -> Result<bool, String> {
        self.check()?;
        Ok(self.record.direct_moves
            && self
                .record
                .renames
                .iter()
                .any(|(a, b)| a == from && b == to))
    }

    pub(crate) fn copy_index(&self, source: &Path, target: &Path) -> Option<usize> {
        self.record
            .copies
            .iter()
            .position(|(from, to)| source == from && target == to)
    }

    fn persist(&mut self) -> Result<(), String> {
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        let bytes = serde_json::to_vec(&self.record).map_err(|error| error.to_string())?;
        file.publish(&bytes)
    }
    pub(crate) fn phase(&mut self, phase: &str) -> Result<(), String> {
        self.record.phase = phase.into();
        self.persist()
    }
    pub(crate) fn record_renames(
        &mut self,
        renames: Vec<(PathBuf, PathBuf)>,
    ) -> Result<(), String> {
        self.record.renames = renames;
        self.persist()
    }
    pub(crate) fn backup(&mut self, path: &Path) -> Result<(), String> {
        self.record.backup = Some(path.into());
        self.phase("暂存旧目标，准备提交新目标")
    }
    pub(crate) fn retain(&mut self) {
        self.retain = true;
    }
    pub(crate) fn finish(&mut self) -> Result<(), String> {
        if let Some(file) = &mut self.file {
            if file.written.is_some() {
                file.check()?;
                fs::remove_file(&file.path)
                    .map_err(|error| format!("无法清理文件任务记录：{error}"))?;
                file.written = None;
                sync_directory(&file.folder.path)?;
            }
        }
        self.file = None;
        self.retain = false;
        Ok(())
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        if !self.retain {
            let _ = self.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initial_journal_write_never_replaces_or_removes_an_existing_file() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("existing.json");
        fs::write(&path, b"already here").unwrap();
        let mut guard = Guard {
            file: Some(JournalFile {
                folder: Directory::at(fixture.path()).unwrap(),
                path: path.clone(),
                written: None,
            }),
            record: Record::default(),
            retain: false,
        };
        assert!(guard.persist().is_err());
        drop(guard);
        assert_eq!(fs::read(path).unwrap(), b"already here");
        assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 1);
    }

    #[test]
    fn journal_updates_and_cleanup_preserve_any_new_occupant() {
        for replace_parent in [false, true] {
            let fixture = tempfile::tempdir().unwrap();
            let root = fixture.path();
            let directory = root.join("journal");
            let shared = Shared::default();
            shared
                .recovery
                .initialize(directory.clone(), &shared)
                .unwrap();
            let mut guard = shared
                .recovery
                .begin("item", None, &root.join("photo"), None, false, "准备传输")
                .unwrap();
            let file = fs::read_dir(&directory)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let old = fs::read(&file).unwrap();
            let original = if replace_parent {
                let saved = root.join("saved");
                fs::rename(&directory, &saved).unwrap();
                fs::create_dir(&directory).unwrap();
                saved.join(file.file_name().unwrap())
            } else {
                let saved = root.join("original.json");
                fs::rename(&file, &saved).unwrap();
                saved
            };
            fs::write(&file, b"other data").unwrap();
            assert!(guard.phase("准备提交").is_err());
            assert!(guard.finish().is_err());
            drop(guard);
            assert_eq!(fs::read(&file).unwrap(), b"other data");
            assert_eq!(fs::read(original).unwrap(), old);
            if replace_parent {
                let result = shared.recovery.begin(
                    "item2",
                    None,
                    &root.join("photo2"),
                    None,
                    false,
                    "准备传输",
                );
                assert!(result.is_err());
                assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
            }
        }
    }

    #[test]
    fn restart_reports_intent_without_touching_source_target_stage_or_backup() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("source");
        let target = fixture.path().join("target");
        let stage = fixture.path().join("stage");
        let backup = fixture.path().join("backup");
        for (path, bytes) in [
            (&source, b"source".as_slice()),
            (&target, b"target"),
            (&stage, b"staged"),
            (&backup, b"old"),
        ] {
            fs::write(path, bytes).unwrap();
        }
        let directory = fixture.path().join("journal");
        let shared = Shared::default();
        shared
            .recovery
            .initialize(directory.clone(), &shared)
            .unwrap();
        let mut guard = shared
            .recovery
            .begin(
                "task",
                Some(&source),
                &target,
                Some(&stage),
                true,
                "复制到暂存位置，源项目保留",
            )
            .unwrap();
        let first = fs::read(&guard.file.as_ref().unwrap().path).unwrap();
        let first: Record = serde_json::from_slice(&first).unwrap();
        assert_eq!(first.phase, "复制到暂存位置，源项目保留");
        assert_eq!(first.stage.as_deref(), Some(stage.as_path()));
        assert_eq!(first.source.as_deref(), Some(source.as_path()));
        assert_eq!(first.target, target);
        guard.backup(&backup).unwrap();
        guard.retain();
        drop(guard);
        let restarted = Shared::default();
        restarted
            .recovery
            .initialize(directory.clone(), &restarted)
            .unwrap();
        let tasks = restarted.tasks.lock().unwrap();
        assert_eq!(tasks.len(), 1);
        let task = tasks.values().next().unwrap();
        assert_eq!(task.status, "error");
        assert!(task.errors.iter().any(|error| error.contains("旧目标备份")));
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(fs::read(&target).unwrap(), b"target");
        assert_eq!(fs::read(&stage).unwrap(), b"staged");
        assert_eq!(fs::read(&backup).unwrap(), b"old");
        restarted.recovery.acknowledge(&task.id).unwrap();
        assert_eq!(fs::read_dir(directory).unwrap().count(), 0);
        assert_eq!(fs::read(backup).unwrap(), b"old");
    }
    #[test]
    fn normal_completion_and_precommit_failure_do_not_leave_notices() {
        let fixture = tempfile::tempdir().unwrap();
        let directory = fixture.path().join("journal");
        let shared = Shared::default();
        shared
            .recovery
            .initialize(directory.clone(), &shared)
            .unwrap();
        let mut guard = shared
            .recovery
            .begin(
                "task",
                None,
                &fixture.path().join("target"),
                None,
                false,
                "准备传输",
            )
            .unwrap();
        guard.retain();
        guard.finish().unwrap();
        drop(
            shared
                .recovery
                .begin(
                    "failed",
                    None,
                    &fixture.path().join("target"),
                    None,
                    false,
                    "准备传输",
                )
                .unwrap(),
        );
        assert_eq!(fs::read_dir(directory).unwrap().count(), 0);
    }
}
