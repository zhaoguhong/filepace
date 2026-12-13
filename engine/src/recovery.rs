//! Durable intent records. Restarting only reports interrupted work; it never
//! guesses whether a rename committed or removes a surviving source/backup.
use crate::{open_regular_file, strpath, transfer::Source, Shared, TaskState};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Default)]
pub(crate) struct RecoveryLog {
    directory: Mutex<Option<PathBuf>>,
    notices: Mutex<HashMap<String, Source>>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    copies: Vec<(PathBuf, PathBuf)>,
}

pub(crate) struct Guard {
    file: Option<PathBuf>,
    record: Record,
    retain: bool,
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
            if let Ok(source) = Source::at(path.clone()) {
                if source.check_transferable().is_ok() {
                    self.notices.lock().unwrap().insert(id.clone(), source);
                }
            }
            let task = match open_regular_file(&path, false).ok().and_then(|file| {
                serde_json::from_reader::<_, Record>(std::io::BufReader::new(file)).ok()
            }) {
                Some(record) => {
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
                    if !record.renames.is_empty() {
                        errors.push(format!(
                            "{} 个项目的原名与新名记录在 {}",
                            record.renames.len(),
                            path.display()
                        ));
                    }
                    TaskState {
                        kind: if !record.renames.is_empty() {
                            "rename"
                        } else if record.moving {
                            "move"
                        } else {
                            "copy"
                        }
                        .into(),
                        current: strpath(&record.target),
                        phase: "中断后待核对".into(),
                        errors,
                        ..Default::default()
                    }
                }
                None => TaskState {
                    phase: "恢复记录需要检查".into(),
                    errors: vec![format!("恢复记录无法读取，已保留记录：{}", path.display())],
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
        *self.directory.lock().unwrap() = Some(directory);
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
            .map(|directory| directory.join(format!("{id}.json")));
        record.id = id;
        let guard = Guard {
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
        let source = notices.get(id).ok_or("恢复记录不存在或无法安全核对")?;
        source.check()?;
        fs::remove_file(&source.path).map_err(|error| error.to_string())?;
        sync_directory(source.path.parent().ok_or("恢复记录路径无效")?)?;
        notices.remove(id);
        Ok(())
    }
}

impl Guard {
    pub(crate) fn copy_index(&self, source: &Path, target: &Path) -> Option<usize> {
        self.record
            .copies
            .iter()
            .position(|(from, to)| source == from && target == to)
    }

    fn persist(&self) -> Result<(), String> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        let parent = path.parent().ok_or("恢复记录路径无效")?;
        let mut file =
            tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
        let bytes = serde_json::to_vec(&self.record).map_err(|error| error.to_string())?;
        file.write_all(&bytes).map_err(|error| error.to_string())?;
        file.as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        file.persist(path).map_err(|error| error.to_string())?;
        sync_directory(parent)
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
        if let Some(file) = &self.file {
            fs::remove_file(file).map_err(|error| error.to_string())?;
            sync_directory(file.parent().ok_or("恢复记录路径无效")?)?;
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
        let first = fs::read(guard.file.as_ref().unwrap()).unwrap();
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
