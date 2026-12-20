//! Shared, window-independent file operations. No UI runtime is needed to
//! validate or commit operations, handle conflicts, or recover after a crash.
mod archives;
mod batch_rename;
mod comparison;
pub use batch_rename::{RenameIssue, RenamePreview, UndoRenamePreview};
pub use comparison::{Comparison, Difference, DifferenceKind};
mod duplicates;
pub use duplicates::DuplicateGroups;
#[cfg(windows)]
pub mod directory_watches;
mod fs_safety;
mod history;
pub use fs_safety::{is_internal_name, is_placeholder};
pub use history::{HistoryReview, HistoryScope};
mod recovery;
pub use recovery::{
    RecoveryGroup, RecoveryItem, RecoveryLocation, RecoveryOverview, RecoveryPage, RecoveryState,
};
mod retry;
pub mod system_process;
mod task_control;
mod transfer;
mod transfer_results;
use retry::Retry;
pub use retry::RetryBatch;
pub use transfer_results::{
    LaterTransfer, TransferFilter, TransferItem, TransferMatches, TransferOutcome, TransferSearch,
};
/// The system location used for deletions and recovery.
pub const TRASH_NAME: &str = if cfg!(target_os = "macos") {
    "废纸篓"
} else {
    "回收站"
};
mod trash_browser;
#[cfg(target_os = "macos")]
mod trash_metadata;

#[cfg(windows)]
pub use trash_browser::write_trash_listing;
pub use trash_browser::{TrashItem, TrashReport};
mod undo;
pub use undo::{MoveUndo, UndoMovePreview, UndoMoveStep};
#[cfg(windows)]
mod windows_sparse;

use fs_safety::{entry_path, is_link, missing, rename_exclusive, Directory, Snapshot};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Instant,
};
use task_control::TaskExecution;
use transfer::{Source, Transfer};
use undo::Change;

/// All windows clone the same engine. Ordering and exit checks are process-wide.
#[derive(Clone)]
pub struct Engine(Arc<Shared>);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Decision {
    Skip,
    KeepBoth,
    Replace,
}

/// A worker-side snapshot for a conflict prompt. Never follow a link just
/// to display its size or infer the scope of a replacement decision.
#[derive(Debug, Clone)]
pub struct ConflictInfo {
    pub kind: &'static str,
    pub size: Option<u64>,
    pub modified: Option<std::time::SystemTime>,
}

impl ConflictInfo {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        let regular = meta.is_file() && !is_link(meta);
        Self {
            kind: if regular {
                "文件"
            } else if is_link(meta) {
                "链接"
            } else if meta.is_dir() {
                "文件夹"
            } else {
                "其他项目"
            },
            size: regular.then_some(meta.len()),
            modified: meta.modified().ok(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Conflict {
    pub id: String,
    pub source: Option<PathBuf>,
    pub destination: PathBuf,
    pub source_info: Option<ConflictInfo>,
    pub destination_info: Option<ConflictInfo>,
    pub can_apply_all: bool,
}

#[derive(Debug, Clone)]
pub struct FileChange {
    pub from: String,
    pub to: Option<String>,
    pub kind: String,
}

fn moved_file_changes(journal: &[Change]) -> Vec<FileChange> {
    journal
        .iter()
        .filter_map(|change| match change {
            Change::Moved { from, to, .. } | Change::RemovedDirectory { from, to, .. } => {
                Some(FileChange {
                    from: strpath(from),
                    to: Some(strpath(to)),
                    kind: "move".into(),
                })
            }
            _ => None,
        })
        .collect()
}

/// Snapshot suitable for UI polling. Source lists and operation journals
/// stay on the worker side, even during transfers of very large directories.
#[derive(Clone, Debug, Default)]
pub struct Task {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub current: String,
    /// First committed top-level result, never a staging path.
    pub output: Option<PathBuf>,
    /// Canonical destination shared by this copy, including nested merges.
    /// None when there is no single known scope (e.g. duplicates across folders).
    pub copy_destination: Option<PathBuf>,
    pub phase: String,
    pub completed: u64,
    pub skipped: u64,
    pub replaced: u64,
    pub error_count: usize,
    /// Entries in a valid interrupted operation. No outcomes are inferred.
    pub recovery_count: usize,
    /// Original top-level selections, independent of recursive progress.
    pub transfer_count: usize,
    pub unfinished_count: usize,
    /// Untouched suffix of the selection, including a preflight failure.
    pub unstarted_count: usize,
    /// The one in-flight top-level item stopped before committing anything.
    pub cancelled_item: bool,
    /// Zero-based row responsible for a failed check, if it is item-specific.
    pub failed_check: Option<usize>,
    /// Ordinary files that failed before commit, excluding submitted retries.
    pub retry_count: usize,
    /// Validated ordinary files left by a cancellation, pending a new review.
    pub remaining_count: usize,
    /// Undo status of this move. The original item outcomes remain immutable.
    pub move_undo: MoveUndo,
    /// Existing item that prevented this undo. Never a write destination.
    pub undo_conflict: Option<PathBuf>,
    pub merge_count: usize,
    pub has_partial: bool,
    pub bytes: u64,
    pub total_bytes: Option<u64>,
    pub current_bytes: u64,
    pub current_total_bytes: Option<u64>,
    pub transfer_millis: u64,
    pub errors: Vec<String>,
    pub conflict: Option<Conflict>,
    pub can_pause: bool,
    pub queue_position: Option<usize>,
}

impl Task {
    pub fn active(&self) -> bool {
        is_active(&self.status)
    }

    pub fn is_recovery(&self) -> bool {
        self.id.starts_with("recovery-")
    }
}

fn is_active(status: &str) -> bool {
    matches!(
        status,
        "preparing" | "queued" | "running" | "conflict" | "pausing" | "paused" | "resuming"
    )
}

#[derive(Clone, Default)]
struct TaskState {
    id: String,
    sequence: u64,
    kind: String,
    status: String,
    current: String,
    output: Option<PathBuf>,
    phase: String,
    recovery_count: usize,
    completed: u64,
    skipped: u64,
    replaced: u64,
    bytes: u64,
    total_bytes: Option<u64>,
    current_bytes: u64,
    current_total_bytes: Option<u64>,
    transfer_millis: u64,
    file_changes: Vec<FileChange>,
    transfer_clock: Option<Instant>,
    transfer_base_millis: u64,
    errors: Vec<String>,
    retries: std::collections::BTreeMap<usize, Arc<Retry>>,
    remaining: Option<Arc<retry::Remaining>>,
    follow_ups: Vec<transfer_results::FollowUp>,
    move_undo: MoveUndo,
    undo_conflict: Option<PathBuf>,
    results: Arc<transfer_results::TransferResults>,
    conflict: Option<Conflict>,
    decision: Option<Decision>,
    policy: Option<Decision>,
    cancelled: bool,
    // The final item was processed before the worker published its status.
    transfer_finished: bool,
    can_pause: bool,
    pause_requested: bool,
    queue_position: Option<usize>,
}

impl TaskState {
    fn snapshot(&self) -> Task {
        self.snapshot_with_errors(100)
    }

    fn snapshot_with_errors(&self, limit: usize) -> Task {
        Task {
            id: self.id.clone(),
            kind: self.kind.clone(),
            status: self.status.clone(),
            current: self.current.clone(),
            output: self.output.clone(),
            copy_destination: self.results.copy_destination.clone(),
            phase: self.phase.clone(),
            completed: self.completed,
            skipped: self.skipped,
            replaced: self.replaced,
            error_count: self.errors.len(),
            recovery_count: self.recovery_count,
            transfer_count: self.results.len(),
            unfinished_count: self.results.unfinished(),
            unstarted_count: self.results.unstarted(),
            cancelled_item: self.results.cancelled_item(),
            failed_check: self.results.failed_check.filter(|_| self.status == "error"),
            retry_count: if self.can_retry() {
                self.retries.len()
            } else {
                0
            },
            remaining_count: self.remaining_files().map_or(0, |files| files.len()),
            move_undo: self.move_undo,
            undo_conflict: self.undo_conflict.clone(),
            merge_count: self.results.merged.len(),
            has_partial: self.results.has_partial,
            bytes: self.bytes,
            total_bytes: self.total_bytes,
            current_bytes: self.current_bytes,
            current_total_bytes: self.current_total_bytes,
            transfer_millis: self.transfer_millis,
            errors: self.errors.iter().take(limit).cloned().collect(),
            conflict: self.conflict.clone(),
            can_pause: self.can_pause
                && matches!(self.status.as_str(), "preparing" | "queued" | "running"),
            queue_position: self.queue_position,
        }
    }

    fn check_progress_total(&mut self) {
        if self.skipped > 0
            || !self.errors.is_empty()
            || self.total_bytes.is_some_and(|total| {
                self.bytes > total || (self.status == "done" && self.bytes != total)
            })
        {
            self.total_bytes = None;
        }
        if !self.errors.is_empty() {
            self.current_total_bytes = None;
        }
    }

    fn begin_transfer(&mut self, path: &Path, size: u64) {
        self.phase = "写入暂存文件".into();
        self.current = strpath(path);
        self.current_bytes = 0;
        self.current_total_bytes = Some(size);
        self.transfer_clock = Some(Instant::now());
        self.transfer_base_millis = self.transfer_millis;
    }

    fn advance_transfer(&mut self, bytes: u64) {
        self.bytes = self.bytes.saturating_add(bytes);
        self.current_bytes = self.current_bytes.saturating_add(bytes);
        if let Some(clock) = self.transfer_clock {
            self.transfer_millis = self
                .transfer_base_millis
                .saturating_add(clock.elapsed().as_millis().min(u64::MAX as u128) as u64);
        }
    }
}

type TaskWork = Box<dyn FnOnce(&Shared, &str, &mut TaskExecution<'_>) -> Result<(), String> + Send>;

#[derive(Default)]
struct TaskQueue {
    pending: VecDeque<(String, TaskWork)>,
    running: bool,
    generation: u64,
}

#[derive(Default)]
struct Shared {
    tasks: Mutex<HashMap<String, TaskState>>,
    recovery: recovery::RecoveryLog,
    trash: trash_browser::TrashState,
    task_queue: Mutex<TaskQueue>,
    task_sequence: AtomicU64,
    task_wake: Condvar,
    mutation: Mutex<()>,
    closing: AtomicBool,
    undo: Mutex<Vec<undo::UndoRecord>>,
    revision: AtomicU64,
    changes: Mutex<VecDeque<Vec<FileChange>>>,
}

impl Shared {
    fn touch(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    fn publish(&self, batch: Vec<FileChange>) {
        // The desktop drains this on each observed revision, including
        // before a session save. Dropping an earlier commit on overflow
        // would detach open tabs from their folders after a later rename.
        self.changes.lock().unwrap().push_back(batch);
        self.touch();
    }
}

fn strpath(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
fn valid_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name == "."
        || name == ".."
        || name.chars().any(|c| c == '/' || c == '\\' || c == '\0')
    {
        return Err("文件名无效".into());
    }
    #[cfg(windows)]
    {
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].into_iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
        if reserved
            || name.ends_with([' ', '.'])
            || name
                .chars()
                .any(|c| c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        {
            return Err("Windows 文件名无效或为系统保留名称".into());
        }
    }
    Ok(())
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("请选择绝对文件路径".into());
    }
    dunce::canonicalize(path).map_err(|error| {
        let message = match error.kind() {
            ErrorKind::NotFound => "找不到项目或链接目标，请核对位置。",
            ErrorKind::PermissionDenied => "无法访问此位置，请检查读取权限。",
            ErrorKind::NotADirectory => "路径中的某一级已不是文件夹，请重新选择位置。",
            _ => return format!("无法访问 {}: {error}", path.display()),
        };
        format!("{}: {message}", path.display())
    })
}

use trash_browser::trash_item;

fn open_regular_file(path: &Path, follow_symlinks: bool) -> Result<fs::File, String> {
    let metadata = if follow_symlinks {
        fs::metadata(path)
    } else {
        fs::symlink_metadata(path)
    }
    .map_err(|error| error.to_string())?;
    if !metadata.is_file() || (!follow_symlinks && is_link(&metadata)) {
        return Err("只支持读取普通文件".into());
    }

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut flags = libc::O_NONBLOCK;
        if !follow_symlinks {
            flags |= libc::O_NOFOLLOW;
        }
        options.custom_flags(flags);
    }
    #[cfg(windows)]
    if !follow_symlinks {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || (!follow_symlinks && is_link(&metadata)) {
        return Err("只支持读取普通文件".into());
    }
    Ok(file)
}

fn update(shared: &Shared, id: &str, f: impl FnOnce(&mut TaskState)) {
    if let Some(t) = shared.tasks.lock().unwrap().get_mut(id) {
        f(t);
        t.check_progress_total();
        shared.touch();
    }
}
fn cancelled(shared: &Shared, id: &str) -> bool {
    shared
        .tasks
        .lock()
        .unwrap()
        .get(id)
        .map(|t| t.cancelled)
        .unwrap_or(true)
}
const TASK_CANCELLED: &str = "任务已取消";

fn check_cancelled(state: &Shared, id: &str) -> Result<(), String> {
    if cancelled(state, id) {
        Err(TASK_CANCELLED.into())
    } else {
        Ok(())
    }
}

fn unique_target(path: &Path, directory: bool) -> Result<PathBuf, String> {
    for i in 2.. {
        let mut name = if directory {
            path.file_name()
        } else {
            path.file_stem()
        }
        .unwrap_or_default()
        .to_owned();
        name.push(format!(" ({i})"));
        if let Some(extension) = path.extension().filter(|_| !directory) {
            name.push(".");
            name.push(extension);
        }
        let p = path.with_file_name(name);
        if missing(&p).map_err(|error| error.to_string())? {
            return Ok(p);
        }
    }
    unreachable!()
}
fn choose(
    shared: &Shared,
    id: &str,
    source: Option<&Path>,
    dst: &Path,
    metadata: Option<&fs::Metadata>,
) -> Result<Decision, String> {
    let source_info = source
        .and_then(|path| path.symlink_metadata().ok())
        .as_ref()
        .map(ConflictInfo::from_metadata);
    let destination_info = metadata.map(ConflictInfo::from_metadata);
    let regular_files = source_info.as_ref().is_some_and(|info| info.size.is_some())
        && destination_info
            .as_ref()
            .is_some_and(|info| info.size.is_some());
    let mut tasks = shared.tasks.lock().unwrap();
    let task = tasks.get_mut(id).ok_or("文件任务已结束")?;
    let transfer = matches!(task.kind.as_str(), "copy" | "move");
    if task.cancelled {
        return Err(TASK_CANCELLED.into());
    }
    if let Some(policy) = task.policy.filter(|_| !transfer || regular_files) {
        return Ok(policy);
    }
    let conflict = Conflict {
        id: uuid::Uuid::new_v4().to_string(),
        source: source.map(Path::to_owned),
        destination: dst.to_owned(),
        source_info,
        destination_info,
        can_apply_all: transfer && regular_files,
    };
    task.conflict = Some(conflict);
    task.status = "conflict".into();
    task.decision = None;
    shared.touch();
    let mut tasks = shared
        .task_wake
        .wait_while(tasks, |tasks| {
            tasks
                .get(id)
                .is_some_and(|task| !task.cancelled && task.decision.is_none())
        })
        .unwrap();
    let task = tasks.get_mut(id).ok_or("文件任务已结束")?;
    task.conflict = None;
    if task.cancelled {
        return Err(TASK_CANCELLED.into());
    }
    task.status = "running".into();
    shared.touch();
    task.decision.take().ok_or_else(|| "无效的冲突处理".into())
}

fn resolve_conflict(
    shared: &Shared,
    id: &str,
    source: Option<&Path>,
    dst: PathBuf,
) -> Result<Option<(PathBuf, Option<Snapshot>)>, String> {
    resolve_existing(shared, id, source, dst, None)
}

fn resolve_existing(
    shared: &Shared,
    id: &str,
    source: Option<&Path>,
    dst: PathBuf,
    expected: Option<&Snapshot>,
) -> Result<Option<(PathBuf, Option<Snapshot>)>, String> {
    if expected.is_none() && missing(&dst).map_err(|error| error.to_string())? {
        return Ok(Some((dst, None)));
    }
    let metadata = dst.symlink_metadata();
    let before = metadata
        .as_ref()
        .map_err(ToString::to_string)
        .and_then(|meta| Snapshot::at(&dst, meta).map_err(|error| error.to_string()));
    if expected.is_some() && before.as_ref().ok() != expected {
        return Err(format!("对比后目标已变更，请重新对比：{}", dst.display()));
    }
    match choose(shared, id, source, &dst, metadata.as_ref().ok())? {
        Decision::Skip => {
            update(shared, id, |task| task.skipped += 1);
            Ok(None)
        }
        Decision::KeepBoth => {
            let directory = source.is_some_and(|path| {
                path.symlink_metadata()
                    .is_ok_and(|meta| meta.is_dir() && !is_link(&meta))
            });
            Ok(Some((unique_target(&dst, directory)?, None)))
        }
        Decision::Replace => {
            let identity = before?;
            Ok(Some((dst, Some(identity))))
        }
    }
}

#[cfg(test)]
fn copy_entry(
    src: &Path,
    dst: &Path,
    shared: &Shared,
    id: &str,
    moving: bool,
    journal: &mut Vec<Change>,
) -> Result<bool, String> {
    let source = Source::at(src.to_owned())?;
    let parent = Directory::parent(dst).map_err(|error| error.to_string())?;
    let mut operation = Transfer::new(shared, id, moving);
    let result = operation.run(&source, dst, &parent);
    journal.extend(operation.journal);
    result
}

type TransferItems = Arc<Vec<(Source, Option<PathBuf>)>>;

struct TransferPlan {
    // Only a group move creates its destination. The directory already
    // carries its identity, so ordinary plans need no embedded undo step.
    created_folder: bool,
    folder: Option<Directory>,
    items: TransferItems,
    // A retry can reject a changed source while keeping its original position.
    blocked: HashMap<usize, String>,
    reviewed: Option<HashMap<PathBuf, Option<Snapshot>>>,
}

/// A cut binds the paths written to the clipboard to the actual objects chosen
/// by the user. The ticket is consumed when submitting the move, never cloned.
pub struct CutSelection {
    paths: Vec<PathBuf>,
    originals: Vec<Source>,
}

impl CutSelection {
    pub fn capture(paths: Vec<PathBuf>, cancelled: &AtomicBool) -> Result<Self, String> {
        if paths.is_empty() {
            return Err("请先选择要剪切的项目".into());
        }
        let plan = plan_transfer(&paths, None, false, &|| {
            if cancelled.load(Ordering::Relaxed) {
                return Err("已取消剪切".into());
            }
            Ok(())
        })?;
        let originals = Arc::unwrap_or_clone(plan.items)
            .into_iter()
            .map(|(source, _)| source)
            .collect();
        Ok(Self { paths, originals })
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

/// A one-use selection bound to the file identities shown for confirmation.
pub struct TrashPreview {
    plan: TransferPlan,
    owner: std::sync::Weak<Shared>,
}

impl TrashPreview {
    pub fn paths(&self) -> impl ExactSizeIterator<Item = &Path> {
        self.plan
            .items
            .iter()
            .map(|(source, _)| source.path.as_path())
    }
}

impl std::fmt::Debug for TrashPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrashPreview")
            .field("count", &self.plan.items.len())
            .finish()
    }
}

fn plan_transfer(
    sources: &[PathBuf],
    destination: Option<&Path>,
    copy: bool,
    check: &dyn Fn() -> Result<(), String>,
) -> Result<TransferPlan, String> {
    check_plan(sources, destination, copy, check, &mut None)
}

fn check_plan(
    sources: &[PathBuf],
    destination: Option<&Path>,
    copy: bool,
    check: &dyn Fn() -> Result<(), String>,
    inspecting: &mut Option<usize>,
) -> Result<TransferPlan, String> {
    check()?;
    let folder = destination
        .map(|path| Directory::at(&canonical(path)?).map_err(|e| e.to_string()))
        .transpose()?;
    let mut items = Vec::with_capacity(sources.len());
    let mut seen = HashSet::new();
    let mut targets = HashSet::new();
    for (index, source) in sources.iter().enumerate() {
        check()?;
        *inspecting = Some(index);
        let path = entry_path(source)?;
        fs_safety::ensure_mutation_path(&path)?;
        if !seen.insert(path.clone()) {
            continue;
        }
        let target = if let Some(folder) = &folder {
            let resolved = canonical(source)?;
            let target = folder
                .path
                .join(path.file_name().ok_or("需要选择文件或文件夹")?);
            fs_safety::ensure_mutation_path(&target)?;
            if resolved.parent().is_none() || folder.path.starts_with(&resolved) {
                return Err("不能复制或移动到自身或子目录".into());
            }
            // A replacement must never move a parent of any selected
            // source into the trash (for example /x/x moved into /).
            // Only an exact, same-parent copy gets a fresh name. The actual
            // name is reserved by exclusive commit, never by overwriting.
            if !copy || target != path {
                targets.insert(dunce::canonicalize(&target).unwrap_or_else(|_| target.clone()));
            }
            Some(target)
        } else {
            None
        };
        items.push((Source::at(path)?, target));
    }
    // Overlapping paths concern the whole selection, not the last source.
    *inspecting = None;
    for path in &seen {
        check()?;
        if path.ancestors().any(|ancestor| targets.contains(ancestor)) {
            return Err("目标与所选项目相同，或包含所选项目".into());
        }
        if path.ancestors().skip(1).any(|parent| seen.contains(parent)) {
            return Err("请勿同时选择文件夹和其中的项目".into());
        }
    }
    Ok(TransferPlan {
        created_folder: false,
        folder,
        items: Arc::new(items),
        blocked: HashMap::new(),
        reviewed: None,
    })
}

fn execute_transfer_plan(
    state: &Shared,
    id: &str,
    kind: &str,
    plan: TransferPlan,
    checkpoint: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    let TransferPlan {
        created_folder,
        items,
        folder,
        mut blocked,
        reviewed,
    } = plan;
    if kind == "copy" {
        update(state, id, |task| task.phase = "正在统计总量".into());
        let total = transfer::total_copy_bytes(
            items
                .iter()
                .enumerate()
                .filter_map(|(i, (source, _))| (!blocked.contains_key(&i)).then_some(source)),
            || checkpoint().is_err(),
        );
        update(state, id, |task| {
            task.total_bytes = total;
            task.phase = "准备传输".into();
        });
    }
    let mut operation = Transfer::new(state, id, kind == "move");
    if let Some(created) = folder.as_ref().filter(|_| created_folder) {
        operation.journal.push(Change::MadeDirectory {
            path: created.path.clone(),
            identity: created.identity().clone(),
        });
    }
    operation.set_checkpoint(checkpoint);
    let mut interrupted = false;
    let mut batch_result = Ok(());
    let mut batch = 0..0;
    let grouped =
        reviewed.is_none() && (kind == "copy" || (kind == "move" && cfg!(target_os = "macos")));
    const BATCH_SIZE: usize = 64;
    for (index, (source, target)) in items.iter().enumerate() {
        if operation.checkpoint().is_err() {
            interrupted = true;
            break;
        }
        if grouped && index == batch.end {
            if let Some(parent) = &folder {
                batch_result = operation.finish_batch();
                if batch_result.is_err() {
                    break;
                }
                let end = items.len().min(index + BATCH_SIZE);
                let end = (index..end)
                    .find(|i| blocked.contains_key(i))
                    .unwrap_or(end);
                // If a group cannot be staged or journaled, process one file
                // through its normal checks and mandatory individual intent.
                let count = if index == end {
                    1
                } else {
                    operation
                        .begin_batch(&items[index..end], parent)
                        .unwrap_or(1)
                };
                batch = index..index + count;
            }
        }
        if let Some(error) = blocked.remove(&index) {
            update(state, id, |task| {
                let before = task.progress();
                task.current = strpath(&source.path);
                task.errors
                    .push(transfer_results::item_error(&task.current, &error));
                task.finish_item(index, before, None, false, false);
            });
            continue;
        }
        #[cfg(target_os = "macos")]
        if kind == "copy" && (index - batch.start) % transfer::FLUSH_GROUP == 0 && index < batch.end
        {
            operation.prepare_copies(&items[index..batch.end]);
        }
        let path = strpath(&source.path);
        operation.resolved_target = None;
        operation.target_committed = false;
        let mut before = transfer_results::Progress::default();
        update(state, id, |task| {
            task.current = path.clone();
            before = task.progress();
        });
        let regular_transfer =
            reviewed.is_none() && target.as_ref().is_some_and(|to| to != &source.path);
        let result = match (target, folder.as_ref()) {
            (Some(target), Some(folder)) if reviewed.is_some() => {
                let expected = reviewed
                    .as_ref()
                    .and_then(|map| map.get(target))
                    .ok_or("未核对的复制目标")?;
                operation.copy_reviewed(source, target, folder, expected.as_ref())
            }
            (Some(target), Some(folder)) if kind == "copy" && target == &source.path => {
                operation.duplicate(source, folder)
            }
            (Some(target), Some(folder)) => operation.run(source, target, folder).map(|_| ()),
            (None, None) if kind == "copy" => Directory::parent(&source.path)
                .map_err(|e| e.to_string())
                .and_then(|parent| operation.duplicate(source, &parent)),
            (None, None) if kind == "trash" => fs_safety::ensure_mutation_path(&source.path)
                .and_then(|_| source.check())
                .and_then(|_| trash_item(state, &source.path, &source.path))
                .map(|_| {
                    update(state, id, |task| {
                        task.completed += 1;
                        task.file_changes.push(FileChange {
                            from: path.clone(),
                            to: None,
                            kind: "trash".into(),
                        });
                    })
                }),
            _ => Err("目标路径无效".to_owned()),
        };
        interrupted = result.as_ref().err().map(String::as_str) == Some(TASK_CANCELLED)
            && cancelled(state, id);
        if let Some(error) = result.err().filter(|_| !interrupted) {
            let retry = folder
                .as_ref()
                .filter(|_| {
                    regular_transfer && !cancelled(state, id) && operation.retryable_file(source)
                })
                .map(|destination| Retry {
                    row: index,
                    source: source.clone(),
                    destination: destination.clone(),
                });
            update(state, id, |task| {
                if let Some(retry) = retry {
                    task.retries.insert(task.errors.len(), Arc::new(retry));
                }
                task.errors
                    .push(transfer_results::item_error(&path, &error))
            });
        }
        if kind != "trash" {
            update(state, id, |task| {
                if interrupted && !operation.before_commit() {
                    task.results_mut().cancelled_during_commit = true;
                }
                task.finish_item(
                    index,
                    before,
                    operation.resolved_target.take(),
                    operation.target_committed,
                    interrupted,
                )
            });
        }
        if interrupted {
            break;
        }
    }
    // A failed flush cannot undo a committed rename. Always publish those
    // changes and make the actual committed subset available for undo.
    let finished = batch_result.and_then(|()| operation.finish_batch());
    operation.flush_changes();
    undo::record(state, "撤销移动", operation.journal, Some(id));
    if !interrupted && finished.is_ok() {
        update(state, id, |task| task.transfer_finished = true);
    }
    finished
}

enum Action<'a> {
    Pause,
    Resume,
    Cancel,
    Resolve(&'a str, Decision, bool),
}

fn act_on_task(shared: &Shared, id: &str, action: Action<'_>) -> Result<(), String> {
    let mut queue = shared.task_queue.lock().unwrap();
    let mut tasks = shared.tasks.lock().unwrap();
    let task = tasks.get_mut(id).ok_or("任务不存在")?;
    if !is_active(&task.status) || task.cancelled {
        return Err("任务已结束或已取消".into());
    }
    match action {
        Action::Cancel => {
            task.cancelled = true;
            task.pause_requested = false;
            task.can_pause = false;
            if let Some(index) = queue.pending.iter().position(|(pending, _)| pending == id) {
                queue.pending.remove(index);
                task.queue_position = None;
                task.status = "cancelled".into();
            }
        }
        Action::Pause
            if task.can_pause
                && matches!(task.status.as_str(), "queued" | "running" | "preparing") =>
        {
            task.pause_requested = true;
            task.status = if task.status == "queued" {
                "paused"
            } else {
                "pausing"
            }
            .into();
        }
        Action::Resume if task.pause_requested => {
            task.pause_requested = false;
            task.status = if task.queue_position.is_some() {
                "queued"
            } else if task.status == "pausing" {
                "running"
            } else {
                "resuming"
            }
            .into();
        }
        Action::Resolve(token, decision, all)
            if task.status == "conflict"
                && task.decision.is_none()
                && task
                    .conflict
                    .as_ref()
                    .is_some_and(|conflict| conflict.id == token) =>
        {
            if all {
                if !task
                    .conflict
                    .as_ref()
                    .is_some_and(|conflict| conflict.can_apply_all)
                {
                    return Err("批量处理只适用于复制或移动时的普通文件同名冲突".into());
                }
                task.policy = Some(decision);
            }
            task.decision = Some(decision);
        }
        _ => return Err("文件任务状态已变更，请刷新后重试".into()),
    }
    shared.touch();
    drop(tasks);
    task_control::refresh_positions(shared, &queue);
    shared.task_wake.notify_all();
    Ok(())
}

impl Engine {
    pub fn new(data_directory: PathBuf) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            trash: trash_browser::TrashState::new(&data_directory),
            ..Default::default()
        });
        shared
            .recovery
            .initialize(data_directory.join("transfer-recovery"), &shared)?;
        shared.touch();
        Ok(Self(shared))
    }

    pub fn revision(&self) -> u64 {
        self.0.revision.load(Ordering::Acquire)
    }

    pub fn tasks(&self) -> Vec<Task> {
        self.collect_tasks(TaskState::snapshot)
    }

    /// The task panel only needs the first diagnostic until a user expands
    /// a card. Keep the full counts and page older messages via task_errors.
    pub fn task_summaries(&self) -> Vec<Task> {
        self.collect_tasks(|task| task.snapshot_with_errors(1))
    }

    fn collect_tasks(&self, snapshot: fn(&TaskState) -> Task) -> Vec<Task> {
        let tasks = self.0.tasks.lock().unwrap();
        let mut sorted: Vec<_> = tasks.values().collect();
        sorted.sort_unstable_by_key(|task| std::cmp::Reverse(task.sequence));
        sorted.into_iter().map(snapshot).collect()
    }

    /// Read older errors only on demand, so a large failure doesn't make
    /// the routine progress snapshots expensive.
    pub fn task_errors(&self, id: &str, offset: usize, limit: usize) -> Vec<String> {
        self.0
            .tasks
            .lock()
            .unwrap()
            .get(id)
            .map(|task| {
                task.errors
                    .iter()
                    .skip(offset)
                    .take(limit.min(100))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A single UI coordinator can drain recent mutation notifications to
    /// reconcile paths. A directory refresh is still authoritative.
    pub fn take_changes(&self) -> Vec<FileChange> {
        self.take_change_batches().into_iter().flatten().collect()
    }

    /// Remap every path at most once per commit. Later commits may build
    /// on its result, including a subsequent undo.
    pub fn take_change_batches(&self) -> Vec<Vec<FileChange>> {
        self.0.changes.lock().unwrap().drain(..).collect()
    }

    pub fn has_active(&self) -> bool {
        self.0
            .tasks
            .lock()
            .unwrap()
            .values()
            .any(|task| is_active(&task.status))
    }

    pub fn can_undo(&self) -> bool {
        !self.has_active() && !self.0.undo.lock().unwrap().is_empty()
    }

    /// Closing and task registration are ordered by the same mutex. Use
    /// only on final application exit, never to close an individual pane.
    pub fn try_close(&self) -> bool {
        let tasks = self.0.tasks.lock().unwrap();
        if tasks.values().any(|task| is_active(&task.status)) {
            return false;
        }
        !self.0.closing.swap(true, Ordering::Relaxed)
    }

    /// Reserve shutdown while handing control to an external installer.
    /// A failed handoff must leave the current workspace usable.
    pub fn close_with(&self, handoff: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        if !self.try_close() {
            return Err("文件任务尚未结束，请先完成或取消任务".into());
        }
        let result = handoff();
        if result.is_err() {
            self.0.closing.store(false, Ordering::Relaxed);
        }
        result
    }

    fn register(
        &self,
        kind: &str,
        current: String,
        parent: Option<&str>,
    ) -> Result<String, String> {
        let mut tasks = self.0.tasks.lock().unwrap();
        if parent.is_some_and(|id| !tasks.contains_key(id)) {
            return Err("原任务已清除，请重新选择项目".into());
        }
        if self.0.closing.load(Ordering::Relaxed) {
            return Err("窗口正在关闭，无法开始文件操作".into());
        }
        if tasks
            .values()
            .any(|task| task.kind == "undo" && is_active(&task.status))
        {
            return Err("正在撤销文件操作，请稍后重试".into());
        }
        if kind == "undo" {
            if tasks.values().any(|task| is_active(&task.status)) {
                return Err("请等文件任务结束后再撤销".into());
            }
            if self.0.undo.lock().unwrap().is_empty() {
                return Err("当前会话没有可撤销的操作".into());
            }
        }
        // Recovery notices are retained until the user explicitly acknowledges them.
        let evicted = if tasks
            .values()
            .filter(|task| !task.id.starts_with("recovery-"))
            .count()
            >= 100
        {
            // Do not let a new retry evict its own parent. Prefer ordinary
            // successes over interrupted work, unsubmitted files and the
            // linked jobs which explain where those files ended up.
            let linked = history::linked(&tasks);
            let oldest = tasks
                .values()
                .filter(|task| {
                    !is_active(&task.status)
                        && !task.id.starts_with("recovery-")
                        && Some(task.id.as_str()) != parent
                })
                .min_by_key(|task| {
                    (
                        task.can_retry() || task.remaining_files().is_some(),
                        linked.contains(task.id.as_str()),
                        task.status != "done" || task.skipped > 0 || task.replaced > 0,
                        task.sequence,
                    )
                })
                .ok_or("文件任务队列已满，请等待任务完成")?
                .id
                .clone();
            tasks.remove(&oldest)
        } else {
            None
        };
        let id = uuid::Uuid::new_v4().to_string();
        tasks.insert(
            id.clone(),
            TaskState {
                id: id.clone(),
                sequence: self.0.task_sequence.fetch_add(1, Ordering::Relaxed),
                kind: kind.into(),
                status: "preparing".into(),
                can_pause: matches!(kind, "copy" | "move" | "trash" | "metadata"),
                current,
                ..Default::default()
            },
        );
        self.0.touch();
        drop(tasks);
        drop(evicted);
        Ok(id)
    }

    fn enqueue(&self, id: &str, work: TaskWork) {
        let mut queue = self.0.task_queue.lock().unwrap();
        let mut ready = false;
        update(&self.0, id, |task| {
            task.status = if task.cancelled {
                "cancelled"
            } else if task.pause_requested {
                "paused"
            } else {
                "queued"
            }
            .into();
            ready = !task.cancelled;
        });
        if ready {
            queue.pending.push_back((id.to_owned(), work));
            task_control::refresh_positions(&self.0, &queue);
            task_control::start_worker(&self.0, &mut queue);
        }
    }

    fn submit(&self, kind: &str, current: String, work: TaskWork) -> Result<String, String> {
        let id = self.register(kind, current, None)?;
        self.enqueue(&id, work);
        Ok(id)
    }

    fn prepare(
        &self,
        kind: &'static str,
        current: String,
        prepare: impl FnOnce(&Shared, &str) -> Result<TaskWork, String> + Send + 'static,
    ) -> Result<String, String> {
        self.prepare_for(kind, current, None, prepare)
    }

    fn prepare_for(
        &self,
        kind: &'static str,
        current: String,
        parent: Option<&str>,
        prepare: impl FnOnce(&Shared, &str) -> Result<TaskWork, String> + Send + 'static,
    ) -> Result<String, String> {
        let id = self.register(kind, current, parent)?;
        let engine = self.clone();
        let task_id = id.clone();
        // Snapshot source identities before entering the write queue. A
        // conflict in a different job must not delay this validation.
        std::thread::Builder::new()
            .name("filepace-prepare".into())
            .spawn(move || {
                let id = &task_id;
                let prepared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    prepare(&engine.0, id)
                }))
                .unwrap_or_else(|_| Err("文件检查意外停止，请检查源和目标位置".into()));
                match prepared {
                    Ok(work) => engine.enqueue(id, work),
                    Err(error) => update(&engine.0, id, |task| {
                        task.can_pause = false;
                        task.status = if task.cancelled {
                            "cancelled"
                        } else {
                            task.errors.push(error);
                            "error"
                        }
                        .into();
                    }),
                }
            })
            .map_err(|error| {
                update(&self.0, &id, |task| {
                    task.can_pause = false;
                    task.status = "error".into();
                    task.errors.push(error.to_string());
                });
                error.to_string()
            })?;
        Ok(id)
    }

    fn transfer(
        &self,
        kind: &'static str,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        cut: Option<Vec<Source>>,
    ) -> Result<String, String> {
        let first = sources.first().ok_or("请选择文件或文件夹")?;
        self.prepare(kind, strpath(first), move |state, id| {
            let plan =
                TransferPlan::prepare(state, id, &sources, Some(&destination), kind == "copy")?;
            let checked_cut = cut.is_some();
            if let Some(originals) = cut {
                let mismatch = originals
                    .iter()
                    .zip(plan.items.iter())
                    .position(|(original, (current, _))| !original.matches_selection(current));
                if originals.len() != plan.items.len() || mismatch.is_some() {
                    if let Some(index) = mismatch {
                        update(state, id, |task| task.failed_check(index));
                    }
                    return Err("剪切的项目已变更，未移动文件。请重新选择并剪切。".into());
                }
            } else {
                plan.remember_files(state, id);
            }
            Ok(Box::new(move |state, id, execution| {
                execution.checkpoint(id)?;
                if checked_cut {
                    for (index, (source, _)) in plan.items.iter().enumerate() {
                        execution.checkpoint(id)?;
                        source.check_transferable().inspect_err(|_| {
                            update(state, id, |task| task.failed_check(index));
                        })?;
                    }
                }
                execute_transfer_plan(state, id, kind, plan, &mut || execution.checkpoint(id))
            }))
        })
    }

    /// Schedule metadata changes on selected regular files/directories. The
    /// caller performs only the platform-specific metadata operation.
    pub fn edit_metadata(
        &self,
        paths: Vec<PathBuf>,
        mut edit: impl FnMut(&Path) -> Result<(), String> + Send + 'static,
    ) -> Result<String, String> {
        self.edit_metadata_batched(paths, 1, || Ok(()), move |_, path| edit(path), |_| Ok(()))
    }

    /// Commit the application's sidecar database once per bounded batch.
    /// Ownership of a batch never crosses a scheduler checkpoint. On pause
    /// or cancellation, flush edits already made before yielding the lock.
    pub fn edit_metadata_batched<B: 'static>(
        &self,
        paths: Vec<PathBuf>,
        batch_size: usize,
        mut begin: impl FnMut() -> Result<B, String> + Send + 'static,
        mut edit: impl FnMut(&mut B, &Path) -> Result<(), String> + Send + 'static,
        mut commit: impl FnMut(B) -> Result<(), String> + Send + 'static,
    ) -> Result<String, String> {
        let first = paths.first().ok_or("请选择文件或文件夹")?;
        self.prepare("metadata", strpath(first), move |state, id| {
            let mut selected = Vec::new();
            let mut seen = HashSet::new();
            for path in paths {
                check_cancelled(state, id)?;
                let path = entry_path(&path)?;
                if seen.insert(path.clone()) {
                    fs_safety::ensure_mutation_path(&path)?;
                    let source = Source::at(path)?;
                    source.check_transferable()?;
                    selected.push(source);
                }
            }
            Ok(Box::new(move |state, id, execution| {
                let mut remaining = selected.into_iter().peekable();
                while remaining.peek().is_some() {
                    execution.checkpoint(id)?;
                    let mut batch = begin()?;
                    let mut count = 0;
                    for _ in 0..batch_size.clamp(1, 64) {
                        let interrupted = state
                            .tasks
                            .lock()
                            .unwrap()
                            .get(id)
                            .is_none_or(|task| task.cancelled || task.pause_requested);
                        if interrupted {
                            break;
                        }
                        let Some(source) = remaining.next() else {
                            break;
                        };
                        update(state, id, |task| task.current = strpath(&source.path));
                        let result = fs_safety::ensure_mutation_path(&source.path)
                            .and_then(|_| source.check_transferable())
                            .and_then(|_| edit(&mut batch, &source.path));
                        match result {
                            Ok(()) => count += 1,
                            Err(error) => update(state, id, |task| {
                                task.errors
                                    .push(format!("{}：{error}", source.path.display()))
                            }),
                        }
                    }
                    if count > 0 {
                        commit(batch).map_err(|error| {
                            format!(
                                "有 {count} 项的元数据记录未能保存，系统属性可能已更改。{error}"
                            )
                        })?;
                        update(state, id, |task| task.completed += count);
                    }
                }
                Ok(())
            }))
        })
    }

    /// Copy each item beside its own source, including multi-folder search results.
    pub fn duplicate(&self, sources: Vec<PathBuf>) -> Result<String, String> {
        let first = sources.first().ok_or("请选择文件或文件夹")?;
        self.prepare("copy", strpath(first), move |state, id| {
            let plan = TransferPlan::prepare(state, id, &sources, None, true)?;
            Ok(Box::new(move |state, id, execution| {
                execute_transfer_plan(state, id, "copy", plan, &mut || execution.checkpoint(id))
            }))
        })
    }

    pub fn copy(&self, sources: Vec<PathBuf>, destination: PathBuf) -> Result<String, String> {
        self.transfer("copy", sources, destination, None)
    }

    pub fn move_items(
        &self,
        sources: Vec<PathBuf>,
        destination: PathBuf,
    ) -> Result<String, String> {
        self.transfer("move", sources, destination, None)
    }

    pub fn move_cut(&self, cut: CutSelection, destination: PathBuf) -> Result<String, String> {
        self.transfer("move", cut.paths, destination, Some(cut.originals))
    }

    /// Run on a background thread before showing the confirmation dialog.
    pub fn preview_trash(&self, sources: Vec<PathBuf>) -> Result<TrashPreview, String> {
        if sources.is_empty() {
            return Err("请选择文件或文件夹".into());
        }
        Ok(TrashPreview {
            plan: plan_transfer(&sources, None, false, &|| Ok(()))?,
            owner: Arc::downgrade(&self.0),
        })
    }

    pub fn trash_confirmed(&self, preview: TrashPreview) -> Result<String, String> {
        if !preview.owner.ptr_eq(&Arc::downgrade(&self.0)) {
            return Err(format!("请重新确认移到{TRASH_NAME}的项目"));
        }
        let plan = preview.plan;
        self.submit(
            "trash",
            strpath(&plan.items[0].0.path),
            Box::new(move |state, id, execution| {
                // Check the entire selection before any mutation, then recheck
                // each entry immediately before calling the system trash API.
                for (source, _) in plan.items.iter() {
                    execution.checkpoint(id)?;
                    fs_safety::ensure_mutation_path(&source.path)?;
                    source.check()?;
                }
                execute_transfer_plan(state, id, "trash", plan, &mut || execution.checkpoint(id))
            }),
        )
    }

    pub fn rename(&self, path: PathBuf, name: String) -> Result<String, String> {
        valid_name(&name)?;
        self.prepare("rename", strpath(&path), move |_, _| {
            let from = entry_path(&path)?;
            let to = from.parent().ok_or("不能重命名根目录")?.join(name);
            fs_safety::ensure_mutation_path(&from)?;
            fs_safety::ensure_mutation_path(&to)?;
            let source = Source::at(from.clone())?;
            Ok(Box::new(move |state, id, _| {
                #[cfg(windows)]
                let _paused = directory_watches::pause(&from);
                source.check()?;
                if from == to {
                    return Ok(());
                }
                fs_safety::ensure_mutation_path(&from)?;
                fs_safety::ensure_mutation_path(&to)?;
                check_cancelled(state, id)?;
                rename_exclusive(&from, &to).map_err(name_error)?;
                let identity = fs_safety::Identity::at(&to).map_err(|e| e.to_string())?;
                if !source.identity().same_file_after_rename(&identity) {
                    return Err("项目在改名后已变更".into());
                }
                update(state, id, |task| {
                    task.completed = 1;
                    task.file_changes.push(FileChange {
                        from: strpath(&from),
                        to: Some(strpath(&to)),
                        kind: "rename".into(),
                    });
                });
                undo::record(
                    state,
                    "撤销改名",
                    vec![Change::Moved {
                        from,
                        to,
                        identity,
                        original_parent: source.parent_identity(),
                    }],
                    None,
                );
                Ok(())
            }))
        })
    }

    fn create(&self, parent: PathBuf, name: String, directory: bool) -> Result<String, String> {
        valid_name(&name)?;
        self.prepare(
            if directory { "mkdir" } else { "create" },
            strpath(&parent.join(&name)),
            move |_, _| {
                let folder = Directory::at(&canonical(&parent)?).map_err(|e| e.to_string())?;
                let target = folder.path.join(name);
                fs_safety::ensure_mutation_path(&target)?;
                Ok(Box::new(move |state, id, _| {
                    folder.check()?;
                    fs_safety::check_ancestors(&target).map_err(|e| e.to_string())?;
                    fs_safety::ensure_mutation_path(&target)?;
                    check_cancelled(state, id)?;
                    if directory {
                        fs::create_dir(&target).map_err(name_error)?;
                    } else {
                        fs::File::create_new(&target).map_err(name_error)?;
                    }
                    update(state, id, |task| {
                        task.completed = 1;
                        task.output = Some(target);
                    });
                    Ok(())
                }))
            },
        )
    }

    /// Create an exclusive sibling folder, then reuse the move journal so
    /// undo restores the sources before attempting to remove the empty folder.
    pub fn group_in_folder(
        &self,
        parent: PathBuf,
        sources: Vec<PathBuf>,
        name: String,
    ) -> Result<String, String> {
        valid_name(&name)?;
        if sources.len() < 2 {
            return Err("请至少选择两项".into());
        }
        self.prepare("move", strpath(&parent.join(&name)), move |state, id| {
            let (base, folder, mut plan) = transfer_results::check_with_report(
                state,
                id,
                &sources,
                Some(&parent.join(&name)),
                |inspecting| {
                    let base = Directory::at(&canonical(&parent)?).map_err(|e| e.to_string())?;
                    let folder = base.path.join(name);
                    fs_safety::ensure_mutation_path(&folder)?;
                    let mut plan = check_plan(
                        &sources,
                        None,
                        false,
                        &|| check_cancelled(state, id),
                        inspecting,
                    )?;
                    if plan.items.len() < 2 {
                        return Err("请至少选择两项".into());
                    }
                    for (src, to) in Arc::make_mut(&mut plan.items) {
                        if src.path.parent() != Some(base.path.as_path()) {
                            return Err("请在同一目录内选择项目".into());
                        }
                        let target = folder.join(src.path.file_name().ok_or("无效文件名")?);
                        fs_safety::ensure_mutation_path(&target)?;
                        *to = Some(target);
                    }
                    Ok((base, folder, plan))
                },
            )?;
            plan.prepare_results(state, id);
            Ok(Box::new(move |state, id, execution| {
                for (index, (source, _)) in plan.items.iter().enumerate() {
                    execution.checkpoint(id)?;
                    source.check_transferable().inspect_err(|_| {
                        update(state, id, |task| task.failed_check(index));
                    })?;
                }
                base.check()?;
                fs_safety::check_ancestors(&folder).map_err(|e| e.to_string())?;
                fs_safety::ensure_mutation_path(&folder)?;
                execution.checkpoint(id)?;
                fs::create_dir(&folder).map_err(name_error)?;
                let dest = Directory::at(&folder).map_err(|e| e.to_string())?;
                dest.check()?;
                plan.created_folder = true;
                plan.folder = Some(dest);
                update(state, id, |t| t.output = Some(folder));
                execute_transfer_plan(state, id, "move", plan, &mut || execution.checkpoint(id))
            }))
        })
    }

    pub fn create_directory(&self, parent: PathBuf, name: String) -> Result<String, String> {
        self.create(parent, name, true)
    }

    pub fn create_file(&self, parent: PathBuf, name: String) -> Result<String, String> {
        self.create(parent, name, false)
    }

    pub fn compress(&self, sources: Vec<PathBuf>) -> Result<String, String> {
        let first = sources.first().ok_or("请选择文件或文件夹")?;
        self.prepare("zip", strpath(first), move |state, id| {
            archives::prepare_compress(sources, state, id)
        })
    }

    pub fn extract(&self, archive: PathBuf, destination: PathBuf) -> Result<String, String> {
        self.extract_many(vec![archive], destination)
    }

    pub fn extract_many(
        &self,
        archives: Vec<PathBuf>,
        destination: PathBuf,
    ) -> Result<String, String> {
        let first = archives.first().ok_or("请选择 ZIP 压缩包")?;
        self.prepare("unzip", strpath(first), move |state, id| {
            archives::prepare_extract(archives, destination, state, id)
        })
    }

    /// Undo applies to committed moves and renames. A partially reversed
    /// record remains available so the user can resolve collisions and retry.
    pub fn undo(&self) -> Result<String, String> {
        self.submit_undo(None)
    }

    pub fn undo_rename(&self, preview: UndoRenamePreview) -> Result<String, String> {
        self.submit_undo(Some(undo::ExpectedUndo::Rename(preview)))
    }

    fn submit_undo(&self, preview: Option<undo::ExpectedUndo>) -> Result<String, String> {
        self.submit(
            "undo",
            String::new(),
            Box::new(move |state, id, _| {
                let mut record = {
                    let mut history = state.undo.lock().unwrap();
                    if preview.is_some_and(|p| !history.last().is_some_and(|top| p.matches(top))) {
                        return Err("撤销记录已变化，请重新核对".into());
                    }
                    history.pop().ok_or("没有可撤销的操作")?
                };
                update(state, id, |task| task.phase = record.label.into());
                let before = record.changes.len();
                let result = undo::reverse(&mut record, state, id);
                if let Some(origin) = record.origin.as_mut() {
                    origin.attempt += 1;
                    if result.is_ok() || record.changes.len() < before {
                        update(state, &origin.task, |task| {
                            task.move_undo = if result.is_ok() {
                                MoveUndo::Undone
                            } else {
                                MoveUndo::Incomplete
                            };
                        });
                    }
                }
                if result.is_err() {
                    // A retry also owns any directory modes yet to be restored.
                    state.undo.lock().unwrap().push(record);
                    state.touch();
                } else {
                    update(state, id, |task| task.transfer_finished = true);
                }
                result
            }),
        )
    }

    pub fn resolve(
        &self,
        id: &str,
        conflict_id: &str,
        decision: Decision,
        apply_all: bool,
    ) -> Result<(), String> {
        act_on_task(
            &self.0,
            id,
            Action::Resolve(conflict_id, decision, apply_all),
        )
    }

    pub fn pause(&self, id: &str) -> Result<(), String> {
        act_on_task(&self.0, id, Action::Pause)
    }

    pub fn resume(&self, id: &str) -> Result<(), String> {
        act_on_task(&self.0, id, Action::Resume)?;
        let mut queue = self.0.task_queue.lock().unwrap();
        task_control::start_worker(&self.0, &mut queue);
        Ok(())
    }

    pub fn cancel(&self, id: &str) -> Result<(), String> {
        act_on_task(&self.0, id, Action::Cancel)
    }

    pub fn reorder(&self, id: &str, direction: &str) -> Result<(), String> {
        task_control::reorder(&self.0, id, direction)
    }

    pub fn clear_history(&self) {
        let mut tasks = self.0.tasks.lock().unwrap();
        tasks.retain(|id, task| id.starts_with("recovery-") || is_active(&task.status));
        self.0.touch();
    }

    /// Dismiss one reviewed interruption and remove only its journal.
    pub fn acknowledge_recovery(&self, id: &str) -> Result<(), String> {
        self.0.recovery.acknowledge(id)?;
        self.0.tasks.lock().unwrap().remove(id);
        self.0.touch();
        Ok(())
    }
}

fn name_error(error: std::io::Error) -> String {
    if error.kind() == ErrorKind::AlreadyExists {
        "同名项目已存在，请换个名称".into()
    } else {
        error.to_string()
    }
}

#[cfg(test)]
mod publish_tests {
    use super::*;

    #[test]
    fn a_large_transaction_cannot_discard_pending_renames_or_undos() {
        let state = Shared::default();
        let movement = |from: &str, to: &str| FileChange {
            from: from.into(),
            to: Some(to.into()),
            kind: "move".into(),
        };
        state.publish(vec![movement("source", "renamed")]);
        state.publish(
            (0..10_000)
                .map(|i| movement(&i.to_string(), &format!("{i}.txt")))
                .collect(),
        );
        state.publish(vec![movement("renamed", "source")]);
        let events = state.changes.lock().unwrap();
        assert_eq!(
            events.iter().map(Vec::len).collect::<Vec<_>>(),
            [1, 10_000, 1]
        );
    }
}
