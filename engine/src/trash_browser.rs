//! Opaque item IDs bind each restore to a previously enumerated system item.
//! Cached rows are hints only. The worker checks the native identity again.
#[cfg(not(windows))]
use crate::fs_safety::Identity;
#[cfg(not(windows))]
use crate::transfer::{Source, Transfer};
use crate::{fs_safety::Directory, strpath, update, Engine, Shared, TRASH_NAME};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashItem {
    pub id: String,
    pub name: String,
    pub original_path: Option<String>,
    pub deleted_at: Option<i64>,
    pub size: Option<u64>,
    pub is_dir: bool,
    /// Read-only Finder results lack the identity required to restore safely.
    pub can_restore: bool,
}

#[derive(Clone)]
#[cfg_attr(windows, derive(Serialize, Deserialize))]
struct NativeItem {
    item: TrashItem,
    path: PathBuf,
    #[cfg(not(windows))]
    identity: Option<Identity>,
}

#[derive(Default)]
pub(crate) struct TrashState {
    items: Mutex<HashMap<String, NativeItem>>,
    #[cfg(target_os = "macos")]
    ledger: PathBuf,
}

impl TrashState {
    pub(crate) fn new(_dir: &Path) -> Self {
        Self {
            #[cfg(target_os = "macos")]
            ledger: _dir.join("trash-index.json"),
            items: Mutex::default(),
        }
    }
}

#[derive(Default)]
#[cfg_attr(windows, derive(Serialize, Deserialize))]
struct Listing {
    items: Vec<NativeItem>,
    warnings: Vec<String>,
    access_denied: bool,
}

#[derive(Debug, Clone)]
pub struct TrashReport {
    pub items: Vec<TrashItem>,
    pub warnings: Vec<String>,
    /// A direct read of the macOS Trash was denied. Other failures do not
    /// imply that a user should grant broader access.
    pub access_denied: bool,
}

fn token(path: &str, fingerprint: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("{path}\0{fingerprint}").as_bytes())
    )
}

impl Engine {
    /// Native enumeration may wait for system services. Call off the UI thread.
    pub fn list_trash(&self) -> Result<TrashReport, String> {
        let Listing {
            items,
            warnings,
            access_denied,
        } = platform::list(&self.0.trash)?;
        let mut result = items
            .iter()
            .map(|item| item.item.clone())
            .collect::<Vec<_>>();
        result.sort_by(|a, b| {
            b.deleted_at
                .cmp(&a.deleted_at)
                .then_with(|| a.name.cmp(&b.name))
        });
        let mut cache = self.0.trash.items.lock().unwrap();
        if cache.len() > 50_000 {
            cache.clear();
        }
        cache.extend(items.into_iter().map(|item| (item.item.id.clone(), item)));
        Ok(TrashReport {
            items: result,
            warnings,
            access_denied,
        })
    }

    /// None restores to the recorded original parent. A missing parent or
    /// unknown original location requires an explicit destination folder.
    pub fn restore_trash(
        &self,
        ids: Vec<String>,
        destination: Option<PathBuf>,
    ) -> Result<String, String> {
        if ids.is_empty() {
            return Err(format!("请选择{TRASH_NAME}项目"));
        }
        let mut seen = HashSet::new();
        let cache = self.0.trash.items.lock().unwrap();
        let items = ids
            .into_iter()
            .filter(|id| seen.insert(id.clone()))
            .map(|id| {
                cache
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| format!("{TRASH_NAME}项目已变化，请刷新后重新选择"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        drop(cache);
        #[cfg(target_os = "macos")]
        if items.iter().any(|item| item.identity.is_none()) {
            return Err(format!("无法核实{TRASH_NAME}项目，请重新读取后再恢复。"));
        }
        self.prepare("restore", items[0].item.name.clone(), move |state, id| {
            let folder = destination.as_deref().map(crate::canonical).transpose()?;
            let mut jobs = Vec::with_capacity(items.len());
            for item in items {
                crate::check_cancelled(state, id)?;
                let target = restore_target(&item, folder.as_deref())?;
                let parent = Directory::parent(&target).map_err(|e| e.to_string())?;
                jobs.push((item, target, parent));
            }
            Ok(Box::new(move |shared, id, execution| {
                for (item, target, parent) in jobs {
                    execution.checkpoint(id)?;
                    update(shared, id, |task| {
                        task.current = item.item.name.clone();
                        task.phase = format!("恢复{TRASH_NAME}项目");
                    });
                    let result = parent
                        .check()
                        .and_then(|_| crate::fs_safety::ensure_mutation_path(&target))
                        .and_then(|_| restore_current(shared, id, &item, &target, &parent));
                    if let Err(error) = result {
                        update(shared, id, |task| {
                            task.errors.push(format!("{}：{error}", item.item.name))
                        });
                    }
                }
                Ok(())
            }))
        })
    }
}

fn restore_target(item: &NativeItem, chosen: Option<&Path>) -> Result<PathBuf, String> {
    crate::valid_name(&item.item.name)?;
    let target = match chosen {
        Some(folder) => folder.join(&item.item.name),
        None => PathBuf::from(
            item.item
                .original_path
                .as_ref()
                .ok_or("原位置记录不可用，请选择恢复目标文件夹")?,
        ),
    };
    if target.file_name().and_then(|s| s.to_str()) != Some(&item.item.name)
        || target
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err("恢复位置记录无效，请选择其他目标文件夹".into());
    }
    let parent = crate::canonical(target.parent().ok_or("恢复目标无效")?)
        .map_err(|_| "原文件夹已不存在或无法访问，请选择其他恢复目标文件夹".to_owned())?;
    let folder = Directory::at(&parent).map_err(|e| e.to_string())?;
    let target = folder.path.join(&item.item.name);
    crate::fs_safety::ensure_mutation_path(&target)?;
    if platform::inside_trash(&target) || item.path.starts_with(&target) {
        return Err(format!("恢复目标不能位于{TRASH_NAME}或包含源项目"));
    }
    Ok(target)
}

#[cfg(not(windows))]
fn restore_current(
    state: &Shared,
    id: &str,
    item: &NativeItem,
    target: &Path,
    parent: &Directory,
) -> Result<(), String> {
    platform::check(item)?;
    restore(state, id, item, target, parent)
}

#[cfg(windows)]
fn restore_current(
    state: &Shared,
    id: &str,
    item: &NativeItem,
    target: &Path,
    parent: &Directory,
) -> Result<(), String> {
    platform::restore_via_system(state, id, item, target, parent)
}

#[cfg(not(windows))]
fn restore(
    shared: &Shared,
    id: &str,
    item: &NativeItem,
    target: &Path,
    parent: &Directory,
) -> Result<(), String> {
    let source = Source::at(item.path.clone())?;
    if item.identity.as_ref() != Some(source.identity()) {
        return Err(format!("{TRASH_NAME}项目已被替换，请刷新"));
    }
    #[cfg(unix)]
    if item
        .path
        .symlink_metadata()
        .map_err(|e| e.to_string())?
        .file_type()
        .is_symlink()
    {
        // Moving the directory entry directly preserves the link, including
        // a broken link. Cross-volume renames must fail without following it.
        let Some((actual, replace)) =
            crate::resolve_conflict(shared, id, Some(&item.path), target.to_owned())?
        else {
            return Ok(());
        };
        source.check()?;
        parent.check()?;
        crate::transfer::commit_staged(&item.path, &actual, parent, replace.as_ref(), shared, id)?;
        update(shared, id, |task| {
            task.completed += 1;
            task.file_changes.push(crate::FileChange {
                from: strpath(&item.path),
                to: Some(strpath(&actual)),
                kind: "move".into(),
            });
        });
        platform::after_transfer(&shared.trash, item);
        return Ok(());
    }
    let mut transfer = Transfer::new(shared, id, true);
    let result = transfer.run(&source, target, parent);
    transfer.flush_changes();
    if result? {
        platform::after_transfer(&shared.trash, item);
    }
    Ok(())
}

pub(crate) fn trash_item(_state: &Shared, path: &Path, _original: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return platform::trash_item(&_state.trash, path, _original);
    #[cfg(not(target_os = "macos"))]
    trash::delete(path).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
#[path = "trash_macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "trash_windows.rs"]
mod platform;
#[cfg(windows)]
pub use platform::write_trash_listing;
#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::*;
    pub(super) fn list(_: &TrashState) -> Result<Listing, String> {
        Err("当前系统暂不支持回收站浏览".into())
    }
    pub(super) fn check(_: &NativeItem) -> Result<(), String> {
        Err("当前系统暂不支持回收站恢复".into())
    }
    pub(super) fn inside_trash(_: &Path) -> bool {
        false
    }
    pub(super) fn after_transfer(_: &TrashState, _: &NativeItem) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(path: &Path, original: &Path) -> NativeItem {
        NativeItem {
            item: TrashItem {
                id: "fixture".into(),
                name: "sample.txt".into(),
                original_path: Some(strpath(original)),
                deleted_at: None,
                size: Some(14),
                is_dir: false,
                can_restore: true,
            },
            path: path.to_owned(),
            #[cfg(not(windows))]
            identity: Some(Identity::at(path).unwrap()),
        }
    }
    #[test]
    fn restore_refuses_missing_original_parent_and_allows_an_explicit_folder() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("trashed");
        fs::write(&source, b"retained bytes").unwrap();
        let item = item(&source, &root.path().join("missing/sample.txt"));
        assert!(restore_target(&item, None).is_err());
        let target = restore_target(&item, Some(root.path())).unwrap();
        assert_eq!(
            target,
            dunce::canonicalize(root.path()).unwrap().join("sample.txt")
        );
        assert_eq!(fs::read(source).unwrap(), b"retained bytes");
    }
    #[cfg(not(windows))]
    #[test]
    fn restoration_keeps_both_contents_on_conflict_and_rejects_replaced_sources() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("trashed");
        let target = root.path().join("sample.txt");
        fs::write(&source, b"restored contents").unwrap();
        fs::write(&target, b"existing contents").unwrap();
        let original = item(&source, &target);
        let shared = Shared::default();
        shared.tasks.lock().unwrap().insert(
            "restore".into(),
            crate::TaskState {
                policy: Some(crate::Decision::KeepBoth),
                ..Default::default()
            },
        );
        restore(
            &shared,
            "restore",
            &original,
            &target,
            &Directory::parent(&target).unwrap(),
        )
        .unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"existing contents");
        assert_eq!(
            fs::read(root.path().join("sample (2).txt")).unwrap(),
            b"restored contents"
        );
        assert!(!source.exists());
        fs::write(&source, b"different contents").unwrap();
        assert!(restore(
            &shared,
            "restore",
            &original,
            &target,
            &Directory::parent(&target).unwrap()
        )
        .is_err());
        assert_eq!(fs::read(source).unwrap(), b"different contents");
    }

    #[cfg(not(windows))]
    #[test]
    fn cancelled_folder_restore_publishes_completed_moves_and_preserves_remaining_bytes() {
        use std::{
            sync::Arc,
            thread,
            time::{Duration, Instant},
        };
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("trashed");
        let target = root.path().join("restored");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&target).unwrap();
        for name in ["one.txt", "two.txt", "three.txt"] {
            fs::write(source.join(name), name.as_bytes()).unwrap();
        }
        // Use the actual directory order so cancellation is deterministic on
        // filesystems that enumerate names differently.
        let names: Vec<_> = fs::read_dir(&source)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        fs::write(target.join(&names[1]), b"existing destination").unwrap();
        let original = item(&source, &target);
        let shared = Arc::new(Shared::default());
        shared
            .tasks
            .lock()
            .unwrap()
            .insert("restore".into(), crate::TaskState::default());
        let worker_shared = shared.clone();
        let worker_target = target.clone();
        let worker = thread::spawn(move || {
            restore(
                &worker_shared,
                "restore",
                &original,
                &worker_target,
                &Directory::parent(&worker_target).unwrap(),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let reached_conflict = loop {
            if shared.tasks.lock().unwrap()["restore"].status == "conflict" {
                break true;
            }
            if Instant::now() >= deadline || worker.is_finished() {
                break false;
            }
            thread::sleep(Duration::from_millis(5));
        };
        update(&shared, "restore", |task| task.cancelled = true);
        shared.task_wake.notify_all();
        assert!(worker.join().unwrap().is_err());
        assert!(reached_conflict);
        assert!(!source.join(&names[0]).exists());
        assert_eq!(
            fs::read(target.join(&names[0])).unwrap(),
            names[0].to_string_lossy().as_bytes()
        );
        for name in &names[1..] {
            assert_eq!(
                fs::read(source.join(name)).unwrap(),
                name.to_string_lossy().as_bytes()
            );
        }
        assert_eq!(
            fs::read(target.join(&names[1])).unwrap(),
            b"existing destination"
        );
        assert!(!target.join(&names[2]).exists());
        let tasks = shared.tasks.lock().unwrap();
        assert_eq!(tasks["restore"].file_changes.len(), 1);
        assert_eq!(
            tasks["restore"].file_changes[0].from,
            strpath(&source.join(&names[0]))
        );
        assert_eq!(
            tasks["restore"].file_changes[0].to.as_deref(),
            Some(strpath(&target.join(&names[0])).as_str())
        );
    }

    #[cfg(unix)]
    #[test]
    fn restoring_a_symlink_moves_only_the_link() {
        let tmp = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(tmp.path()).unwrap();
        let outside = root.join("outside");
        fs::write(&outside, b"must remain").unwrap();
        let source = root.join("link-in-trash");
        std::os::unix::fs::symlink(&outside, &source).unwrap();
        let target = root.join("sample.txt");
        let original = item(&source, &target);
        let state = Shared::default();
        state
            .tasks
            .lock()
            .unwrap()
            .insert("restore".into(), crate::TaskState::default());
        restore(
            &state,
            "restore",
            &original,
            &target,
            &Directory::parent(&target).unwrap(),
        )
        .unwrap();
        assert!(source.symlink_metadata().is_err());
        assert_eq!(fs::read_link(&target).unwrap(), outside);
        assert_eq!(fs::read(&outside).unwrap(), b"must remain");
    }
}
