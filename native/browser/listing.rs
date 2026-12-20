//! A live subscription owns its watcher and read worker. Dropping it cancels
//! enumeration and disconnects its channel, so an old result cannot replace a
//! newer one, even when navigating away and back to the same path.
use super::{Search, search};
use notify::{EventKind, RecursiveMode, Watcher};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};
use walkdir::WalkDir;

#[cfg_attr(feature = "ui-smoke", derive(Clone))]
#[derive(Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub cloud: Option<crate::cloud::State>,
    pub size: u64,
    pub modified: u64,
    pub hidden: bool,
    folded: String,
}

impl Entry {
    pub(crate) fn read(path: PathBuf, meta: &fs::Metadata) -> Self {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let is_link = is_link(meta);
        let cloud = crate::cloud::state(&path, meta);
        let is_dir = if is_link && cloud.is_none() {
            path.is_dir()
        } else {
            meta.is_dir()
        };
        Self {
            hidden: hidden(&name, meta),
            folded: name.to_lowercase(),
            name,
            path,
            is_link,
            cloud,
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            modified: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |t| t.as_secs()),
        }
    }

    pub fn tooltip(&self) -> String {
        let mut tip = self.path.display().to_string();
        if let Some(state) = self.cloud {
            tip.push('\n');
            tip.push_str(state.label());
        }
        tip
    }

    pub fn package(&self) -> bool {
        !self.is_link && crate::file_kind::package(&self.path, self.is_dir)
    }

    pub fn navigable(&self) -> bool {
        self.is_dir && !self.package()
    }

    pub fn starts_with(&self, prefix: &str) -> bool {
        self.folded.starts_with(prefix)
    }

    /// The caller folds its query once before scanning the visible rows.
    pub(crate) fn matches(&self, needle: &str) -> bool {
        needle.is_empty() || self.folded.contains(needle)
    }

    fn order(a: &Arc<Self>, b: &Arc<Self>) -> Ordering {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| natural(a.folded.as_bytes(), b.folded.as_bytes()))
            .then_with(|| a.path.cmp(&b.path))
    }
}

fn hidden(name: &str, meta: &fs::Metadata) -> bool {
    if name.starts_with('.') && (!cfg!(windows) || filepace_engine::is_internal_name(name)) {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x2 != 0 // FILE_ATTRIBUTE_HIDDEN
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        meta.st_flags() & 0x8000 != 0 // UF_HIDDEN
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = meta;
        false
    }
}

fn hidden_path(
    path: &Path,
    meta: &fs::Metadata,
    current: &Path,
    parents: &mut HashMap<PathBuf, bool>,
) -> bool {
    path.file_name()
        .is_some_and(|name| hidden(&name.to_string_lossy(), meta))
        || path
            .ancestors()
            .skip(1)
            // A user can explicitly open a hidden workspace. Its own
            // ancestors should not hide visible siblings inside that workspace.
            .take_while(|p| !current.starts_with(p))
            .any(|parent| {
                if let Some(&cached) = parents.get(parent) {
                    return cached;
                }
                let invisible = parent.file_name().is_some_and(|name| {
                    fs::symlink_metadata(parent).is_ok_and(|m| hidden(&name.to_string_lossy(), &m))
                });
                parents.insert(parent.to_owned(), invisible);
                invisible
            })
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 // Includes junctions.
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

// Compare digit runs without converting filenames to integers. The runs may
// contain more digits than fit into any machine integer.
fn natural(mut a: &[u8], mut b: &[u8]) -> Ordering {
    fn digits(s: &[u8]) -> (&[u8], &[u8]) {
        let len = s.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let zeroes = s[..len].iter().take_while(|&&byte| byte == b'0').count();
        (&s[zeroes..len], &s[len..])
    }
    while let (Some(x), Some(y)) = (a.first(), b.first()) {
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let (left, rest_a) = digits(a);
            let (right, rest_b) = digits(b);
            let order = left.len().cmp(&right.len()).then_with(|| left.cmp(right));
            if order != Ordering::Equal {
                return order;
            }
            a = rest_a;
            b = rest_b;
        } else {
            if x != y {
                return x.cmp(y);
            }
            a = &a[1..];
            b = &b[1..];
        }
    }
    a.len().cmp(&b.len())
}

#[derive(Clone, Eq, Hash, PartialEq)]
pub(super) struct Query {
    path: PathBuf,
    search: Search,
    include_hidden: bool,
    tree: bool,
}

impl Query {
    pub(super) fn new(path: &Path, search: &Search, hidden: bool) -> Self {
        Self {
            path: path.to_path_buf(),
            search: search.clone(),
            // Ordinary listings always include hidden entries in the cache.
            include_hidden: !search.is_empty() && hidden,
            tree: false,
        }
    }
}

const MAX_RESULTS: usize = 10_000;

// Canonical Windows disk paths have a verbatim prefix; Search returns normal
// display paths. Keep the canonical form for the final containment check.
fn relative_hit<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    if let Ok(relative) = path.strip_prefix(root) {
        return Some(relative);
    }
    #[cfg(windows)]
    if let Some(disk) = root.to_str()?.strip_prefix(r"\\?\") {
        return path.strip_prefix(disk).ok();
    }
    None
}

// A stale index can refer to a moved item, a now-hidden ancestor or a link
// that points outside the original scope. Reject these before publishing.
fn indexed_entry(root: &Path, query: &Query, path: &Path) -> Option<Entry> {
    let relative = relative_hit(path, root)?;
    let mut actual = root.to_owned();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        let std::path::Component::Normal(name) = part else {
            return None;
        };
        #[cfg(windows)]
        if name.to_string_lossy().contains(':') {
            return None;
        }
        actual.push(name);
        let meta = actual.symlink_metadata().ok()?;
        if is_link(&meta) || (!query.include_hidden && hidden(&name.to_string_lossy(), &meta)) {
            return None;
        }
        if parts.peek().is_none() {
            let display = query.path.join(relative);
            if !(meta.is_dir() || meta.is_file()) || !display.canonicalize().ok()?.starts_with(root)
            {
                return None;
            }
            let entry = Entry::read(display, &meta);
            return query.search.matches(&entry).then_some(entry);
        }
        if !meta.is_dir() || crate::file_kind::package(&actual, true) {
            return None;
        }
    }
    None
}

type Rows = Vec<Arc<Entry>>;
enum Update {
    Partial(Rows),
    Complete(Rows, Option<String>, bool, bool),
    Failed(String),
}

struct Scan<'a> {
    tx: &'a SyncSender<Update>,
    ready: &'a async_channel::Sender<()>,
    cancelled: &'a AtomicBool,
    rows: Rows,
    publish: bool,
    last: Instant,
    first_batch: usize,
    used_index: bool,
}

impl Scan<'_> {
    fn add(&mut self, row: Entry) -> bool {
        self.rows.push(Arc::new(row));
        if self.publish
            && (self.rows.len() == self.first_batch
                || self.last.elapsed() >= Duration::from_millis(80))
        {
            self.rows.sort_by(Entry::order);
            if self.tx.send(Update::Partial(self.rows.clone())).is_err() {
                return false;
            }
            let _ = self.ready.try_send(());
            self.last = Instant::now();
        }
        true
    }

    fn list(&mut self, directory: &Path, tree: bool) -> io::Result<Option<String>> {
        for item in fs::read_dir(directory)? {
            if self.cancelled.load(Relaxed) {
                break;
            }
            let item = item?;
            if tree && item.file_type().is_ok_and(|t| !t.is_dir()) {
                continue;
            }
            let meta = match item.metadata() {
                Ok(meta) => meta,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if tree && (!meta.is_dir() || crate::file_kind::package(&item.path(), true)) {
                continue;
            }
            let entry = Entry::read(item.path(), &meta);
            // Never recursively follow a junction or symlink. Cloud folders
            // can also be reparse points on Windows.
            if tree && entry.is_link && entry.cloud.is_none() {
                continue;
            }
            if !self.add(entry) {
                break;
            }
        }
        Ok(None)
    }

    fn search(&mut self, query: &Query) -> io::Result<Option<String>> {
        if let Some(tag) = &query.search.tag {
            let mut capped = false;
            let mut parents = HashMap::new();
            let cancelled = self.cancelled;
            let warning = tag
                .visit(&query.path, cancelled, |path, meta| {
                    if !query.include_hidden && hidden_path(&path, meta, &query.path, &mut parents)
                    {
                        return true;
                    }
                    if self.rows.len() == MAX_RESULTS {
                        capped = true;
                        return false;
                    }
                    self.add(Entry::read(path, meta))
                })
                .map_err(io::Error::other)?;
            return Ok(if capped {
                Some(format!("仅显示前 {MAX_RESULTS} 个标签结果"))
            } else {
                warning
            });
        }
        self.search_using(query, search::index)
    }

    fn search_using(
        &mut self,
        query: &Query,
        index: impl FnOnce(&Path, &Search, &AtomicBool) -> Option<Vec<u8>>,
    ) -> io::Result<Option<String>> {
        if self.cancelled.load(Relaxed) {
            return Ok(None);
        }
        let root = query.path.canonicalize()?;
        // System indexes commonly omit hidden subtrees. Explicitly showing
        // hidden files, or supplying conditions only, requires a full walk.
        self.used_index = false;
        if !query.include_hidden
            && !query.search.fields().exhaustive
            && let Some(output) = index(&root, &query.search, self.cancelled)
        {
            self.used_index = true;
            let mut seen = HashSet::new();
            for record in output.split(|&byte| byte == 0) {
                if self.cancelled.load(Relaxed) {
                    return Ok(None);
                }
                let Ok(path) = std::str::from_utf8(record) else {
                    continue;
                };
                let Some(entry) = indexed_entry(&root, query, Path::new(path)) else {
                    continue;
                };
                if !seen.insert(entry.path.clone()) {
                    continue;
                }
                if self.rows.len() == MAX_RESULTS {
                    return Ok(Some(format!("仅显示前 {MAX_RESULTS} 个搜索结果")));
                }
                if !self.add(entry) {
                    return Ok(None);
                }
            }
            if !self.rows.is_empty() {
                return Ok(None);
            }
        }
        if self.cancelled.load(Relaxed) {
            return Ok(None);
        }
        self.used_index = false;
        let mut walker = WalkDir::new(&root)
            .min_depth(1)
            .follow_links(false)
            .follow_root_links(false)
            .same_file_system(true)
            .into_iter();
        let mut skipped = 0;
        while let Some(item) = walker.next() {
            if self.cancelled.load(Relaxed) {
                break;
            }
            let item = match item {
                Ok(item) => item,
                Err(e) if e.depth() == 0 => return Err(e.into()),
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let meta = match item.metadata() {
                Ok(meta) => meta,
                Err(_) => {
                    skipped += 1;
                    if item.file_type().is_dir() {
                        walker.skip_current_dir();
                    }
                    continue;
                }
            };
            let name = item.file_name().to_string_lossy();
            if is_link(&meta) || (!query.include_hidden && hidden(&name, &meta)) {
                if item.file_type().is_dir() {
                    walker.skip_current_dir();
                }
                continue;
            }
            if !(meta.is_dir() || meta.is_file()) {
                continue;
            }
            let relative = item.path().strip_prefix(&root).map_err(io::Error::other)?;
            let entry = Entry::read(query.path.join(relative), &meta);
            // Finder treats a bundle as one result. "显示包内容" makes
            // it an explicit search root when the user wants to look inside.
            if entry.package() {
                walker.skip_current_dir();
            }
            if !query.search.matches(&entry) {
                continue;
            }
            if !entry
                .path
                .canonicalize()
                .is_ok_and(|path| path.starts_with(&root))
            {
                skipped += 1;
                continue;
            }
            if self.rows.len() == MAX_RESULTS {
                return Ok(Some(format!("仅显示前 {MAX_RESULTS} 个搜索结果")));
            }
            if !self.add(entry) {
                break;
            }
        }
        Ok((skipped != 0).then(|| format!("已跳过 {skipped} 个无法访问的项目")))
    }
}

pub(super) struct Listing {
    pub rows: Rows,
    pub error: Option<String>,
    pub failed: bool,
    pub used_index: bool,
    pub watching: bool,
    loading: bool,
    complete: bool,
    // An open tab can spell the engine's canonical destination through a
    // symlink, junction or mount alias. Resolve it only on the read worker.
    resolved: Arc<Mutex<Option<PathBuf>>>,
    cancelled: Arc<AtomicBool>,
    changed: Arc<AtomicBool>,
    refresh_after: Option<Instant>,
    requests: SyncSender<bool>,
    results: Receiver<Update>,
}

impl Drop for Listing {
    fn drop(&mut self) {
        self.cancelled.store(true, Relaxed);
    }
}

fn watch_directory(path: &Path, changed: Arc<AtomicBool>) -> notify::Result<impl Send> {
    #[cfg(windows)]
    let refresh = changed.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if !matches!(event, Ok(event) if matches!(event.kind, EventKind::Access(_))) {
            changed.store(true, Relaxed);
        }
    })?;
    watcher.watch(path, RecursiveMode::NonRecursive)?;
    #[cfg(windows)]
    let watcher = {
        let watcher = std::sync::Mutex::new(watcher);
        let watched = path.to_owned();
        filepace_engine::directory_watches::register(path, move |active| {
            let mut watcher = watcher.lock().unwrap();
            if active {
                // On failure, restore the original subscription. On success,
                // reconciliation creates a new listing at the new path.
                if watcher.watch(&watched, RecursiveMode::NonRecursive).is_ok() {
                    refresh.store(true, Relaxed);
                }
            } else {
                let _ = watcher.unwatch(&watched);
                // notify queues unwatch. Its synchronous configure reply
                // comes from the same worker, after CloseHandle.
                let _ = watcher.configure(notify::Config::default());
            }
        })
    };
    Ok(watcher)
}

impl Listing {
    fn start(query: Query, cached: Option<Rows>, ready: async_channel::Sender<()>) -> Self {
        let (requests, commands) = mpsc::sync_channel(1);
        let (tx, results) = mpsc::sync_channel(2);
        let cancelled = Arc::new(AtomicBool::new(false));
        let changed = Arc::new(AtomicBool::new(false));
        let resolved = Arc::new(Mutex::new(None));
        let mut listing = Self {
            requests,
            results,
            cancelled: cancelled.clone(),
            changed: changed.clone(),
            loading: false,
            error: None,
            failed: false,
            used_index: false,
            watching: true,
            refresh_after: None,
            complete: cached.is_some(),
            resolved: resolved.clone(),
            rows: cached.unwrap_or_default(),
        };
        // Register and tear down the watcher off the UI thread. Only visible
        // locations hold workers; two panes on one folder use a single worker.
        let result = thread::Builder::new()
            .name("directory".into())
            .spawn(move || {
                if cancelled.load(Relaxed) {
                    return;
                }
                let mut watch = None;
                while let Ok(publish) = commands.recv() {
                    if cancelled.load(Relaxed) {
                        return;
                    }
                    // Retry the subscription as well as the read after a failed
                    // mount. Subscribe before listing so no changes are missed.
                    if watch.is_none() {
                        watch = watch_directory(&query.path, changed.clone()).ok();
                    }
                    let physical = query.path.canonicalize().ok();
                    *resolved.lock().unwrap() = physical;
                    let mut scan = Scan {
                        used_index: false,
                        tx: &tx,
                        ready: &ready,
                        cancelled: &cancelled,
                        rows: Vec::new(),
                        publish,
                        last: Instant::now(),
                        first_batch: if query.search.is_empty() { 256 } else { 1 },
                    };
                    let status = if query.search.is_empty() {
                        scan.list(&query.path, query.tree)
                    } else {
                        scan.search(&query)
                    };
                    if cancelled.load(Relaxed) {
                        return;
                    }
                    let update = match status {
                        Ok(warning) => {
                            scan.rows.sort_by(Entry::order);
                            Update::Complete(scan.rows, warning, scan.used_index, watch.is_some())
                        }
                        Err(error) => {
                            watch = None;
                            Update::Failed(format!("无法读取 {}，{error}", query.path.display()))
                        }
                    };
                    if tx.send(update).is_err() {
                        break;
                    }
                    let _ = ready.try_send(());
                }
            });
        if let Err(e) = result {
            listing.fail(e.to_string());
        } else {
            listing.refresh();
        }
        listing
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub(super) fn resolves_to(&self, parent_key: &Path) -> bool {
        !self.failed
            && self
                .resolved
                .lock()
                .unwrap()
                .as_deref()
                .is_some_and(|path| super::changes::path_key(path).as_ref() == parent_key)
    }

    fn fail(&mut self, message: String) {
        // An old snapshot must not remain actionable after the folder
        // disappears or is replaced by another object.
        self.error = Some(message);
        self.rows.clear();
        self.complete = false;
        self.failed = true;
        self.used_index = false;
        self.loading = false;
    }

    fn refresh(&mut self) {
        if self.loading {
            self.refresh_after = Some(Instant::now());
            return;
        }
        self.refresh_after = None;
        self.loading = self.requests.try_send(!self.complete).is_ok();
        if self.loading {
            self.error = None;
        } else {
            self.fail("目录读取线程已关闭".into());
        }
    }

    fn poll(&mut self) -> bool {
        let mut updated = false;
        if self.changed.swap(false, Relaxed) {
            self.refresh_after
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(120));
        }
        while self.loading {
            match self.results.try_recv() {
                Ok(Update::Partial(rows)) => self.rows = rows,
                Ok(Update::Complete(rows, warning, used_index, watching)) => {
                    self.watching = watching;
                    if !watching && self.refresh_after.is_none() {
                        self.refresh_after = Some(Instant::now() + Duration::from_secs(15));
                    }
                    self.used_index = used_index;
                    self.rows = rows;
                    self.error = warning;
                    self.failed = false;
                    self.loading = false;
                    self.complete = true;
                }
                Ok(Update::Failed(message)) => self.fail(message),
                Err(TryRecvError::Disconnected) => self.fail("目录读取线程已关闭".into()),
                Err(TryRecvError::Empty) => break,
            }
            updated = true;
        }
        if !self.loading
            && self
                .refresh_after
                .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.refresh();
            updated = true;
        }
        updated
    }
}

pub(super) struct DirectoryCache {
    active: HashMap<Query, Listing>,
    ready: async_channel::Sender<()>,
    pub events: async_channel::Receiver<()>,
    // Least recently used first. Only completed directory snapshots go idle.
    idle: VecDeque<Idle>,
}

struct Idle {
    path: PathBuf,
    resolved: Option<PathBuf>,
    rows: Rows,
}

impl DirectoryCache {
    pub fn new() -> Self {
        // Only an edge is needed. The snapshots themselves stay on the
        // bounded per-directory channels; one wake drains both panes.
        let (ready, events) = async_channel::bounded(1);
        Self {
            active: HashMap::new(),
            idle: VecDeque::new(),
            ready,
            events,
        }
    }
    pub fn invalidate_paths(&mut self, changes: &[Arc<super::Changes>]) {
        self.idle.retain(|cached| {
            let path = &cached.path;
            !changes
                .iter()
                .any(|c| c.affects(path) || c.touches_contents(path, false))
        });
        self.active.retain(|query, listing| {
            if changes.iter().any(|c| c.affects(&query.path)) {
                return false;
            }
            if query.search.tag_filter().is_some()
                || changes
                    .iter()
                    .any(|c| c.touches_contents(&query.path, !query.search.is_empty()))
            {
                listing.refresh();
            }
            true
        });
    }
    #[cfg(test)]
    pub(super) fn limit_rows(&mut self, query: &Query, count: usize) {
        self.active.get_mut(query).unwrap().rows.truncate(count);
    }

    pub fn get(&self, query: &Query) -> Option<&Listing> {
        self.active.get(query)
    }

    pub fn subscribe(&mut self, queries: HashSet<Query>) {
        self.active.retain(|query, listing| {
            if queries.contains(query) {
                return true;
            }
            if !query.tree && query.search.is_empty() && listing.complete && listing.error.is_none()
            {
                self.idle.push_back(Idle {
                    path: query.path.clone(),
                    resolved: listing.resolved.lock().unwrap().clone(),
                    rows: std::mem::take(&mut listing.rows),
                });
            }
            false
        });
        for query in queries {
            if self.active.contains_key(&query) {
                continue;
            }
            let cached = if query.search.is_empty() {
                self.idle
                    .iter()
                    .position(|entry| entry.path == query.path)
                    .and_then(|index| self.idle.remove(index))
                    .map(|entry| entry.rows)
            } else {
                None
            };
            self.active.insert(
                query.clone(),
                Listing::start(query, cached, self.ready.clone()),
            );
        }
        while self.idle.len() > 20
            || self
                .idle
                .iter()
                .map(|entry| entry.rows.len())
                .sum::<usize>()
                > 75_000
        {
            self.idle.pop_front();
        }
    }

    pub fn refresh_existing(&mut self, query: &Query) {
        if let Some(listing) = self.active.get_mut(query) {
            listing.refresh();
        }
    }

    /// A copy can merge into any child of its destination. A recursive search
    /// above the destination also needs another pass, even if the watcher
    /// does not see events in that subtree. Keep unrelated subscriptions live.
    pub fn refresh_destinations(&mut self, folders: &[&Path]) -> Vec<Query> {
        use super::changes::path_key;
        let roots: Vec<_> = folders.iter().map(|folder| path_key(folder)).collect();
        let affected = |path: &Path, recursive: bool| {
            let path = path_key(path);
            roots.iter().any(|root| {
                path.starts_with(root.as_ref())
                    || root.parent() == Some(path.as_ref())
                    || (recursive && root.starts_with(path.as_ref()))
            })
        };
        self.idle.retain(|item| {
            !affected(&item.path, false)
                && item
                    .resolved
                    .as_deref()
                    .is_some_and(|path| !affected(path, false))
        });
        let mut changed = Vec::new();
        for (query, listing) in &mut self.active {
            let recursive = !query.search.is_empty();
            if query.search.tag_filter().is_some()
                || affected(&query.path, recursive)
                || listing
                    .resolved
                    .lock()
                    .unwrap()
                    .as_deref()
                    .is_none_or(|path| affected(path, recursive))
            {
                listing.refresh();
                changed.push(query.clone());
            }
        }
        changed
    }

    pub fn refresh(&mut self) {
        for listing in self.active.values_mut() {
            listing.refresh();
        }
    }

    pub fn poll(&mut self) -> Vec<Query> {
        let mut changed = Vec::new();
        for (key, listing) in &mut self.active {
            if listing.poll() {
                changed.push(key.clone());
            }
        }
        changed
    }
}

/// A sidebar watches only disclosed, reachable folders. Its subscriptions
/// never affect the panes, searches or the column view.
pub struct TreeCache {
    inner: DirectoryCache,
    changed: bool,
}

pub struct Children<'a> {
    pub rows: &'a [Arc<Entry>],
    pub error: Option<&'a str>,
    pub loading: bool,
}

impl Default for TreeCache {
    fn default() -> Self {
        Self {
            inner: DirectoryCache::new(),
            changed: true,
        }
    }
}

impl TreeCache {
    fn query(path: &Path) -> Query {
        Query {
            tree: true,
            ..Query::new(path, &Search::default(), false)
        }
    }

    pub fn events(&self) -> async_channel::Receiver<()> {
        self.inner.events.clone()
    }

    pub fn children(&self, path: &Path) -> Children<'_> {
        match self.inner.get(&Self::query(path)) {
            Some(list) => Children {
                rows: &list.rows,
                error: list.error.as_deref(),
                loading: list.loading,
            },
            None => Children {
                rows: &[],
                error: None,
                loading: true,
            },
        }
    }

    pub fn subscribe(&mut self, roots: Vec<PathBuf>) {
        let mut queries = HashSet::new();
        // Prevent a restored workspace or a group disclosure from launching
        // a burst of simultaneous reads on removable/network drives.
        let mut pending = Vec::new();
        let mut loading = 0usize;
        for path in roots {
            let query = Self::query(&path);
            if let Some(listing) = self.inner.get(&query) {
                if queries.insert(query) && listing.loading {
                    loading += 1;
                }
            } else {
                pending.push(query);
            }
        }
        queries.extend(pending.into_iter().take(6usize.saturating_sub(loading)));
        self.inner.subscribe(queries);
    }

    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    pub fn poll(&mut self) -> bool {
        let changed = !self.inner.poll().is_empty();
        self.changed |= changed;
        changed
    }
    pub fn refresh(&mut self) {
        self.changed = true;
        self.inner.refresh();
    }
    pub fn retry(&mut self, path: &Path) {
        self.changed = true;
        self.inner.refresh_existing(&Self::query(path));
    }
    pub fn refresh_destinations(&mut self, folders: &[&Path]) {
        self.changed |= !self.inner.refresh_destinations(folders).is_empty();
    }
    pub fn invalidate(&mut self, changes: &[Arc<super::Changes>]) {
        self.changed = true;
        self.inner.invalidate_paths(changes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "times projection and Shift+Arrow with 100,000 in-memory entries"]
    fn benchmark_selection_refresh() {
        use crate::browser::Browser;
        const COUNT: usize = 100_000;
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("sample");
        fs::write(&file, []).unwrap();
        let meta = fs::metadata(file).unwrap();
        let row = |i| {
            Arc::new(Entry::read(
                root.path().join(format!("相片-{i:06}.jpg")),
                &meta,
            ))
        };
        let mut b = Browser::new(root.path().into());
        let query = b.tab(0).query(false);
        let listing = b.directories.active.get_mut(&query).unwrap();
        listing.rows = (0..COUNT).map(|i| row(2 * i)).collect();
        listing.loading = false;
        b.update_rows(0);
        b.select_all(0);
        let mut insert = Vec::new();
        let mut remove = Vec::new();
        let mut extend = Vec::new();
        for _ in 0..7 {
            let mid = COUNT / 2;
            let extra = row(COUNT - 1);
            b.directories
                .active
                .get_mut(&query)
                .unwrap()
                .rows
                .insert(mid, extra.clone());
            let start = Instant::now();
            b.project(0, true);
            insert.push(start.elapsed());
            assert_eq!(b.lead(0), Some(COUNT));
            assert_eq!(b.tab(0).selected.len(), COUNT);
            assert!(!b.tab(0).selected.contains(&extra.path));
            b.directories
                .active
                .get_mut(&query)
                .unwrap()
                .rows
                .remove(mid);
            let start = Instant::now();
            b.project(0, true);
            remove.push(start.elapsed());
            assert_eq!(b.lead(0), Some(COUNT - 1));
            assert_eq!(b.tab(0).selected.len(), COUNT);
        }
        for _ in 0..7 {
            b.select_all(0);
            let start = Instant::now();
            for delta in [-1, 1].into_iter().cycle().take(20) {
                b.step(0, delta, true);
            }
            extend.push(start.elapsed());
            assert_eq!(b.tab(0).selected.len(), COUNT);
        }
        let mut drag = Vec::new();
        for _ in 0..7 {
            b.select(0, COUNT - 1, false, false);
            b.select(0, COUNT - 100, true, false);
            let grabbed = &b.entries(0)[COUNT - 12].path;
            let start = Instant::now();
            let batch = b.drag_items(0, grabbed);
            drag.push(start.elapsed());
            assert_eq!(batch.len(), 100);
            assert!(
                batch
                    .iter()
                    .zip(&b.entries(0)[COUNT - 100..])
                    .all(|((path, folder), row)| path == &row.path && !folder)
            );
        }
        drag.sort();
        eprintln!("drag final 100 of {COUNT} rows {drag:?}");
        for mode in ["marquee", "toggle"] {
            let mut times = Vec::new();
            for _ in 0..7 {
                let indices = (COUNT - 200..COUNT).filter(|i| i % 10 < 5);
                if mode == "marquee" {
                    b.select_box(0, indices.clone().rev(), false);
                } else {
                    b.clear_selection(0);
                    for i in indices.clone().rev() {
                        b.select(0, i, false, true);
                    }
                }
                let grabbed = &b.entries(0)[COUNT - 10].path;
                let start = Instant::now();
                let batch = b.drag_items(0, grabbed);
                times.push(start.elapsed());
                assert_eq!(batch.len(), 100);
                assert!(
                    batch
                        .iter()
                        .zip(indices)
                        .all(|((path, _), i)| path == &b.entries(0)[i].path)
                );
            }
            times.sort();
            eprintln!("drag {mode} 100 of the last 200 in {COUNT} rows {times:?}");
        }
        insert.sort();
        remove.sort();
        extend.sort();
        eprintln!(
            "{COUNT} selected, project one addition {insert:?}, one removal {remove:?}, 20 Shift+Arrow {extend:?}"
        );
    }

    #[test]
    fn partial_snapshots_are_immutable_and_cancellation_disconnects_the_request() {
        let root = tempfile::tempdir().unwrap();
        for i in 0..4 {
            fs::write(root.path().join(format!("row{i}")), b"a").unwrap();
        }
        let cancelled = AtomicBool::new(false);
        let (tx, rx) = mpsc::sync_channel(8);
        let (ready, _events) = async_channel::bounded(1);
        let mut scan = Scan {
            used_index: false,
            tx: &tx,
            ready: &ready,
            cancelled: &cancelled,
            rows: Vec::new(),
            publish: true,
            last: Instant::now(),
            first_batch: 1,
        };
        scan.list(root.path(), false).unwrap();
        let Update::Partial(first) = rx.try_recv().unwrap() else {
            panic!("missing batch")
        };
        assert_eq!(first.len(), 1);
        assert_eq!(scan.rows.len(), 4);
        assert!(Arc::ptr_eq(&first[0], &scan.rows[0]));

        cancelled.store(true, Relaxed);
        scan.rows.clear();
        scan.list(root.path(), false).unwrap();
        assert!(scan.rows.is_empty());
        assert_eq!(first[0].size, 1);

        let key = Query::new(root.path(), &Search::default(), false);
        let mut cache = DirectoryCache::new();
        cache.subscribe(HashSet::from([key.clone()]));
        let flag = cache.get(&key).unwrap().cancelled.clone();
        cache.subscribe(HashSet::from([key]));
        assert!(!flag.load(Relaxed));
        cache.subscribe(HashSet::new());
        assert!(flag.load(Relaxed));
        assert!(cache.idle.is_empty());
    }

    #[test]
    fn tag_hits_observe_native_hidden_parents_below_the_open_folder() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("hidden attribute");
        fs::create_dir(&parent).unwrap();
        crate::browser::tests::mark_hidden(&parent);
        let path = parent.join("visible.txt");
        fs::write(&path, b"text").unwrap();
        let meta = fs::metadata(&path).unwrap();
        let mut parents = HashMap::new();
        assert!(hidden_path(&path, &meta, dir.path(), &mut parents));
        assert!(!hidden_path(&path, &meta, &parent, &mut parents));
    }

    #[test]
    fn index_hits_are_untrusted_and_only_valid_matches_disable_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("root");
        let outside = root.with_file_name("root-other");
        fs::create_dir_all(root.join(".private")).unwrap();
        #[cfg(windows)]
        crate::browser::tests::mark_hidden(&root.join(".private"));
        fs::create_dir(&outside).unwrap();
        let first = root.join("hit one.txt");
        let second = root.join("hit two.txt");
        let hidden = root.join(".private/hit.txt");
        let skip = root.join("elsewhere.txt");
        let escape = outside.join("hit.txt");
        for path in [&first, &second, &hidden, &skip, &escape] {
            fs::write(path, b"x").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("alias")).unwrap();
        let query = Query::new(&root, &Search::plain("hit".into()), false);
        let (tx, _rx) = mpsc::sync_channel(1);
        let cancelled = AtomicBool::new(false);
        let (ready, _events) = async_channel::bounded(1);
        let mut scan = Scan {
            used_index: false,
            tx: &tx,
            ready: &ready,
            cancelled: &cancelled,
            rows: vec![],
            publish: false,
            last: Instant::now(),
            first_batch: 1,
        };
        // Preserve the literal parent component returned by an untrusted
        // index. On Windows, joining onto a verbatim canonical path would
        // resolve ".." immediately, turning this into a valid second hit.
        let mut traversal = root.clone().into_os_string();
        for segment in ["..", "root", "hit two.txt"] {
            traversal.push(std::path::MAIN_SEPARATOR_STR);
            traversal.push(segment);
        }
        let mut records = Vec::new();
        for rejected in [
            root.clone(),
            escape,
            hidden,
            skip,
            root.join("hit stale"),
            root.join("alias/hit.txt"),
            PathBuf::from(traversal),
        ] {
            assert!(
                indexed_entry(&root, &query, &rejected).is_none(),
                "unexpected index match: {rejected:?}"
            );
            records.extend_from_slice(rejected.to_str().unwrap().as_bytes());
            records.push(0);
        }
        let mut valid = records.clone();
        for _ in 0..2 {
            valid.extend_from_slice(first.to_str().unwrap().as_bytes());
            valid.push(0);
        }
        scan.search_using(&query, |_, _, _| Some(valid)).unwrap();
        assert_eq!(scan.rows.len(), 1);
        assert_eq!(scan.rows[0].path, first);
        assert!(scan.used_index);
        for unavailable in [None, Some(vec![]), Some(records)] {
            scan.rows.clear();
            scan.search_using(&query, |_, _, _| unavailable).unwrap();
            assert_eq!(scan.rows.len(), 2);
            assert!(!scan.used_index);
        }
        scan.rows.clear();
        scan.search_using(&query, |_, _, stop| {
            stop.store(true, Relaxed);
            None
        })
        .unwrap();
        assert!(scan.rows.is_empty());
    }
}
