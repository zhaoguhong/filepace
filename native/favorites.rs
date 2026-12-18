//! A single queue per application serializes reads and explicit pin changes.
//! Reading the system sidebar must never write back a restored profile.
#[cfg(target_os = "macos")]
pub(crate) mod eject;
#[cfg(target_os = "macos")]
#[path = "favorites/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "favorites/windows.rs"]
mod platform;

#[cfg(windows)]
pub(crate) use platform::{open_place, read_home};

use crate::profile::{Favorite, Profile, bookmark_key};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
pub const SOURCE: &str = "访达";
#[cfg(windows)]
pub const SOURCE: &str = "快速访问";

/// A single volume snapshot shared by all windows. No capacity queries on hover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VolumeSpace {
    total: u64,
    available: u64,
}

impl VolumeSpace {
    pub(crate) fn new(total: u64, available: u64) -> Option<Self> {
        (total > 0 && available <= total).then_some(Self { total, available })
    }

    pub fn used_fraction(self) -> f32 {
        ((self.total - self.available) as f64 / self.total as f64) as f32
    }

    pub fn summary(self) -> String {
        use crate::tools::display_size;
        format!(
            "已用 {}（{:.1}%）\n可用 {}，总容量 {}",
            display_size(self.total - self.available),
            self.used_fraction() * 100.,
            display_size(self.available),
            display_size(self.total),
        )
    }
}

#[cfg(any(windows, test, feature = "ui-smoke"))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Explorer {
    pub home: bool,
    pub gallery: bool,
    pub linux: bool,
    pub known: Vec<Favorite>,
}

#[cfg(any(windows, test, feature = "ui-smoke"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Gallery,
    Network,
    Linux,
}

#[cfg(any(windows, test, feature = "ui-smoke"))]
#[derive(Default)]
pub struct Home {
    pub frequent: Vec<Favorite>,
    pub files: Vec<Favorite>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    #[cfg(any(windows, test, feature = "ui-smoke"))]
    Explorer(Explorer),
    Cloud(Favorite),
    #[cfg(target_os = "macos")]
    ICloud {
        root: PathBuf,
        documents: Option<PathBuf>,
        desktop: Option<PathBuf>,
    },
    #[cfg(target_os = "macos")]
    Computer(String),
    #[cfg(target_os = "macos")]
    Network,
    Volume {
        folder: Favorite,
        space: Option<VolumeSpace>,
        #[cfg(target_os = "macos")]
        target: Option<eject::Target>,
    },
}

pub struct System {
    pub available: bool,
    pub locations: Vec<Location>,
    read_locations: bool,
    #[cfg(target_os = "macos")]
    pub ejecting: Option<eject::Target>,
    pub error: Option<String>,
    pub locations_error: Option<String>,
    busy: bool,
    writing: bool,
    next: Option<Instant>,
    pending: BTreeMap<PathBuf, bool>,
}

struct Request {
    edits: BTreeMap<PathBuf, bool>,
    sync: bool,
}

struct Snapshot {
    pins: Option<Result<(Vec<Favorite>, bool), String>>,
    places: Result<Vec<Location>, String>,
    writes: BTreeMap<PathBuf, bool>,
    failure: Option<String>,
}

impl Request {
    fn run(self) -> Snapshot {
        #[cfg(target_os = "macos")]
        {
            objc2::rc::autoreleasepool(|_| self.execute())
        }
        #[cfg(windows)]
        {
            self.execute()
        }
    }

    fn execute(self) -> Snapshot {
        let mut failure = None;
        for (path, pin) in &self.edits {
            if let Err(error) = platform::set(path, *pin) {
                failure.get_or_insert(error);
            }
        }
        let pins = self.sync.then(|| {
            #[cfg(target_os = "macos")]
            {
                platform::read()
            }
            #[cfg(windows)]
            {
                platform::read().map(|items| (items, false))
            }
        });
        let places = platform::locations();
        Snapshot {
            pins,
            places,
            writes: self.edits,
            failure,
        }
    }
}

impl System {
    pub fn new() -> Self {
        let available = !cfg!(any(test, feature = "ui-smoke"))
            && std::env::var_os("FILEPACE_DATA_DIR").is_none();
        let read_locations = available;
        // On macOS, a bare executable sees a spurious empty Finder
        // snapshot. Never reconcile that with a real user profile.
        #[cfg(target_os = "macos")]
        let available = available
            && std::env::current_exe().is_ok_and(|p| {
                p.parent()
                    .is_some_and(|dir| dir.ends_with("Contents/MacOS"))
                    && p.ancestors()
                        .nth(3)
                        .and_then(|d| d.extension())
                        .is_some_and(|e| e == "app")
            });
        Self {
            available,
            read_locations,
            locations: Vec::new(),
            #[cfg(target_os = "macos")]
            ejecting: None,
            error: None,
            locations_error: None,
            busy: false,
            writing: false,
            next: None,
            pending: BTreeMap::new(),
        }
    }
    pub fn active(&self, profile: &Profile) -> bool {
        self.available && profile.sidebar.sync_favorites
    }
    pub fn refresh(&mut self) {
        self.next = None;
    }
    pub fn writing(&self) -> bool {
        self.writing || !self.pending.is_empty()
    }
    pub fn queue(&mut self, path: PathBuf, pin: bool) {
        if !self.available {
            return;
        }
        self.pending.insert(path, pin);
        self.refresh();
    }
    fn request(&mut self, sync: bool) -> Option<Request> {
        if !self.read_locations || self.busy || self.next.is_some_and(|next| next > Instant::now())
        {
            return None;
        }
        self.busy = true;
        self.writing = !self.pending.is_empty();
        self.next = Some(Instant::now() + Duration::from_secs(if cfg!(windows) { 30 } else { 5 }));
        Some(Request {
            sync,
            edits: std::mem::take(&mut self.pending),
        })
    }
}

impl crate::Desktop {
    pub fn starred(&self, path: &Path) -> bool {
        if self.system.active(&self.profile) {
            self.profile.is_pinned(path)
        } else {
            self.profile.has_bookmark(path)
        }
    }

    fn received(&mut self, snapshot: Snapshot) -> bool {
        let system = &mut self.system;
        system.busy = false;
        system.writing = false;
        let mut changed = false;
        let old = system.locations_error.take();
        match snapshot.places {
            Ok(items) if items != system.locations => {
                system.locations = items;
                changed = true;
            }
            Err(e) => system.locations_error = Some(e),
            _ => {}
        }
        changed |= old != system.locations_error;
        if let Some(result) = snapshot.pins
            && system.active(&self.profile)
        {
            let old = system.error.take();
            let mut failed = snapshot.failure;
            match result {
                Err(e) => {
                    if !snapshot.writes.is_empty() {
                        failed.get_or_insert(e.clone());
                    }
                    system.error = Some(e);
                }
                Ok((pins, partial)) => {
                    let mut assigned = false;
                    for (path, wanted) in snapshot.writes {
                        if pins
                            .iter()
                            .any(|f| bookmark_key(&f.path) == bookmark_key(&path))
                            != wanted
                        {
                            failed.get_or_insert_with(|| {
                                format!("{SOURCE} 未确认收藏更改，请刷新后重试")
                            });
                        } else if wanted {
                            assigned |= self.profile.sidebar.assign(&path, "common").is_ok();
                        } else {
                            self.profile
                                .sidebar
                                .pinned
                                .remove(bookmark_key(&path).as_ref());
                            if self.profile.sidebar.group_of(&path) == "common" {
                                self.profile.remove_bookmark(&path);
                            }
                            assigned = true;
                        }
                    }
                    if partial {
                        system.error = Some("有收藏暂时离线，已保留上次记录".into());
                    }
                    if self.profile.merge_system(pins, partial) || assigned {
                        changed = true;
                        self.save();
                    }
                }
            }
            if let Some(err) = failed {
                self.flush_error = Some(format!("同步收藏失败。{err}"));
                changed = true;
            }
            changed |= old != self.system.error;
        }
        changed
    }
}

pub fn poll(shared: &crate::Shared, cx: &mut gpui::App) {
    let request = {
        let mut app = shared.borrow_mut();
        let sync = app.system.active(&app.profile);
        app.system.request(sync)
    };
    let Some(request) = request else { return };
    let shared = shared.clone();
    let task = cx.background_executor().spawn(async move { request.run() });
    cx.spawn(async move |cx| {
        let snapshot = task.await;
        if shared.borrow_mut().received(snapshot) {
            cx.update(|app| app.refresh_windows());
        }
    })
    .detach();
}

impl Profile {
    /// A pin may also be filed into a private group. Keep one shortcut for
    /// that path and never translate group edits into Shell/Finder removals.
    pub fn is_pinned(&self, path: &Path) -> bool {
        self.sidebar.pinned.contains(bookmark_key(path).as_ref())
    }
    pub fn has_bookmark(&self, path: &Path) -> bool {
        self.bookmark_index(path).is_some()
    }
    fn bookmark_index(&self, path: &Path) -> Option<usize> {
        let key = bookmark_key(path);
        self.favorites
            .iter()
            .position(|f| bookmark_key(&f.path) == key)
    }

    pub fn neighbor_bookmark(&self, path: &Path, up: bool) -> Option<&Path> {
        let start = self.bookmark_index(path)?;
        let group = self.sidebar.group_of(path);
        let same_group = |item: &&Favorite| {
            self.sidebar.group_of(&item.path) == group && self.sidebar.favorite_visible(&item.path)
        };
        if up {
            self.favorites[..start].iter().rev().find(same_group)
        } else {
            self.favorites[start + 1..].iter().find(same_group)
        }
        .map(|f| f.path.as_path())
    }

    /// Move a visible shortcut to the target row. Only rotate visible slots
    /// in this group, leaving hidden items and other groups in place.
    pub fn reorder_bookmark(&mut self, path: &Path, target: &Path) -> bool {
        let (Some(from), Some(to)) = (self.bookmark_index(path), self.bookmark_index(target))
        else {
            return false;
        };
        let group = self.sidebar.group_of(path);
        if from == to
            || group != self.sidebar.group_of(target)
            || !self.sidebar.favorite_visible(path)
            || !self.sidebar.favorite_visible(target)
        {
            return false;
        }
        let mut slot = from;
        let mut i = from;
        while i != to {
            i = if i < to { i + 1 } else { i - 1 };
            let candidate = &self.favorites[i].path;
            if self.sidebar.group_of(candidate) == group && self.sidebar.favorite_visible(candidate)
            {
                self.favorites.swap(slot, i);
                slot = i;
            }
        }
        if group == "common" {
            self.sidebar.local_order = true;
        }
        true
    }

    pub fn remove_bookmark(&mut self, path: &Path) {
        self.favorites
            .retain(|item| bookmark_key(&item.path) != bookmark_key(path));
        self.sidebar.forget(path);
    }

    pub fn delete_custom_group(&mut self, id: &str, synced: bool) -> Result<(), String> {
        let members = self
            .favorites
            .iter()
            .filter(|f| self.sidebar.group_of(&f.path) == id && !self.is_pinned(&f.path))
            .map(|f| f.path.clone())
            .collect::<Vec<_>>();
        self.sidebar.remove_group(id)?;
        if synced {
            for path in members {
                self.remove_bookmark(&path)
            }
        }
        Ok(())
    }

    fn merge_system(&mut self, mut incoming: Vec<Favorite>, partial: bool) -> bool {
        let mut pinned = BTreeSet::new();
        incoming.retain(|f| {
            f.path.is_absolute()
                && f.path.to_str().is_some()
                && pinned.insert(bookmark_key(&f.path).into_owned())
        });
        let mut local = Vec::new();
        let mut stash = None;
        for f in &self.favorites {
            let key = bookmark_key(&f.path);
            if self.sidebar.group_of(&f.path) != "common" {
                if partial && self.is_pinned(&f.path) {
                    pinned.insert(key.into_owned());
                }
                local.push(f.clone());
            } else if !pinned.contains(key.as_ref()) {
                if self.is_pinned(&f.path) {
                    if partial {
                        pinned.insert(key.into_owned());
                        incoming.push(f.clone());
                    } else {
                        self.sidebar.forget(&f.path);
                    }
                } else {
                    // A first sync must not publish local
                    // bookmarks to the OS, including hidden Finder defaults.
                    let group = stash.get_or_insert_with(|| self.sidebar.local_group());
                    self.sidebar.set_group(&f.path, group);
                    local.push(f.clone());
                }
            }
        }
        incoming.retain(|f| self.sidebar.group_of(&f.path) == "common");
        if self.sidebar.local_order {
            let order: BTreeMap<_, _> = self
                .favorites
                .iter()
                .enumerate()
                .map(|(i, f)| (bookmark_key(&f.path), i))
                .collect();
            // Stable ordering appends newly discovered pins in system order.
            incoming.sort_by_cached_key(|f| {
                order
                    .get(&bookmark_key(&f.path))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        incoming.extend(local);
        if self.favorites == incoming && self.sidebar.pinned == pinned && stash.is_none() {
            return false;
        }
        self.favorites = incoming;
        self.sidebar.pinned = pinned;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn meters_use_the_same_snapshot_for_bytes_and_percent() {
        assert!(VolumeSpace::new(0, 0).is_none());
        assert!(VolumeSpace::new(10, 11).is_none());
        assert_eq!(VolumeSpace::new(10, 10).unwrap().used_fraction(), 0.);
        assert_eq!(VolumeSpace::new(u64::MAX, 0).unwrap().used_fraction(), 1.);
        let space = VolumeSpace::new(512 << 30, 128 << 30).unwrap();
        assert_eq!(space.used_fraction(), 0.75);
        assert_eq!(
            space.summary(),
            "已用 384.0 GB（75.0%）\n可用 128.0 GB，总容量 512.0 GB"
        );
    }

    fn folder(path: PathBuf) -> Favorite {
        Favorite {
            name: crate::tools::name(&path),
            path,
        }
    }
    #[test]
    fn first_sync_keeps_unmatched_shortcuts_and_matches_system_order_without_duplicates() {
        let root = tempfile::tempdir().unwrap();
        let one = folder(root.path().join("shared"));
        let two = folder(root.path().join("local"));
        let three = folder(root.path().join("external"));
        let mut profile = Profile::default();
        profile.favorites = vec![one.clone(), two.clone()];
        profile.sidebar.toggle_favorite(&two.path);
        profile.sidebar.toggle_visible("common");
        assert!(profile.merge_system(vec![three.clone(), one.clone(), one.clone()], false));
        assert_eq!(profile.favorites, [three.clone(), one.clone(), two.clone()]);
        assert!(!profile.sidebar.favorite_visible(&two.path));
        assert!(!profile.sidebar.visible("common"));
        assert_eq!(
            profile.sidebar.group_of(&two.path),
            profile.sidebar.groups[1].id
        );
        assert!(profile.is_pinned(&one.path) && !profile.is_pinned(&two.path));
        profile.save(root.path()).unwrap();
        let mut saved = Profile::load(root.path()).unwrap();
        assert!(!saved.merge_system(vec![three.clone(), one.clone()], false));
        assert!(saved.merge_system(vec![one.clone(), three.clone()], false));
        assert_eq!(saved.favorites[0], one);
        assert!(!saved.merge_system(vec![one.clone()], true));
        assert!(saved.is_pinned(&three.path));
        assert!(saved.merge_system(vec![one.clone()], false));
        assert!(!saved.has_bookmark(&three.path));
        assert_eq!(saved.favorites, [one, two]);
    }
    #[test]
    fn shortcut_order_preserves_hidden_slots_and_survives_new_system_snapshots() {
        let root = tempfile::tempdir().unwrap();
        let [a, b, c, d, e, f] =
            ["a", "b", "c", "d", "e", "f"].map(|name| folder(root.path().join(name)));
        let mut profile = Profile::default();
        let group = profile.sidebar.add_group("设计").unwrap();
        let pins = vec![a.clone(), b.clone(), c.clone(), d.clone(), e.clone()];
        profile.merge_system(pins.clone(), false);
        profile.sidebar.toggle_favorite(&b.path);
        profile.sidebar.assign(&c.path, &group).unwrap();
        assert_eq!(
            profile.neighbor_bookmark(&a.path, false),
            Some(d.path.as_path())
        );
        assert_eq!(
            profile.neighbor_bookmark(&d.path, true),
            Some(a.path.as_path())
        );
        assert!(profile.neighbor_bookmark(&a.path, true).is_none());
        assert!(profile.neighbor_bookmark(&e.path, false).is_none());
        assert!(!profile.reorder_bookmark(&a.path, &b.path));
        assert!(!profile.reorder_bookmark(&a.path, &c.path));
        assert!(!profile.reorder_bookmark(&a.path, &f.path));
        assert!(!profile.sidebar.local_order);
        assert!(profile.reorder_bookmark(&a.path, &e.path));
        assert_eq!(
            profile.favorites,
            [d.clone(), b.clone(), c.clone(), e.clone(), a.clone()]
        );
        assert!(profile.reorder_bookmark(&e.path, &d.path));
        profile.save(root.path()).unwrap();
        let mut restored = Profile::load(root.path()).unwrap();
        assert!(restored.sidebar.local_order);
        let mut new = pins;
        new.insert(0, f.clone());
        assert!(restored.merge_system(new.clone(), false));
        assert_eq!(
            restored.favorites,
            [
                e.clone(),
                b.clone(),
                d.clone(),
                a.clone(),
                f.clone(),
                c.clone()
            ]
        );
        assert!(!restored.merge_system(new.clone(), false));
        restored.sidebar.local_order = false;
        assert!(restored.merge_system(new, false));
        assert_eq!(restored.favorites, [f, a, b, d, e, c]);
    }

    #[test]
    fn local_group_changes_never_unpin_or_publish_to_the_os() {
        let root = tempfile::tempdir().unwrap();
        let pinned = folder(root.path().join("pin"));
        let private = folder(root.path().join("local"));
        let mut p = Profile::default();
        p.merge_system(vec![pinned.clone()], false);
        let group = p.sidebar.add_group("分组").unwrap();
        p.sidebar.assign(&pinned.path, &group).unwrap();
        p.sidebar.assign(&private.path, &group).unwrap();
        p.favorites.push(private.clone());
        assert!(!p.merge_system(vec![pinned.clone()], false));
        assert_eq!(p.favorites.len(), 2);
        assert!(p.delete_custom_group("common", true).is_err());
        assert_eq!(p.favorites.len(), 2);
        p.delete_custom_group(&group, true).unwrap();
        assert_eq!(p.favorites, std::slice::from_ref(&pinned));
        assert!(p.is_pinned(&pinned.path));
        assert_eq!(p.sidebar.group_of(&pinned.path), "common");
        let group = p.sidebar.add_group("再次整理").unwrap();
        p.sidebar.assign(&pinned.path, &group).unwrap();
        assert!(p.merge_system(vec![], false));
        assert_eq!(p.favorites, [pinned]);
    }

    #[test]
    fn system_groups_cannot_be_renamed_or_removed_and_custom_groups_have_no_fixed_cap() {
        let mut p = Profile::default();
        for key in [
            "locations",
            "common",
            "explorer",
            "cloud",
            "network",
            "icloud",
            "tags",
            "tools",
            "footer",
            "drives",
        ] {
            assert!(p.sidebar.rename_group(key, "工作").is_err());
            assert!(p.sidebar.remove_group(key).is_err());
            let shown = p.sidebar.visible(key);
            p.sidebar.toggle_visible(key);
            assert_ne!(shown, p.sidebar.visible(key));
            p.sidebar.toggle_visible(key);
        }
        let groups = (0..128)
            .map(|i| p.sidebar.add_group(&format!("项目 {i}")).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(p.sidebar.groups.len(), 129);
        assert_eq!(
            p.sidebar.groups[0].name,
            if cfg!(windows) {
                "快速访问"
            } else {
                "个人收藏"
            }
        );
        for key in groups {
            p.sidebar.remove_group(&key).unwrap();
        }
        assert_eq!(p.sidebar.groups.len(), 1);
        assert!(!p.sidebar.visible("tools"));
    }

    #[test]
    fn stale_and_failed_reads_cannot_erase_saved_pins() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = crate::Desktop::load(dir.path().to_owned()).unwrap();
        assert!(!app.system.available);
        app.system.available = true;
        let pin = folder(dir.path().join("pin"));
        app.profile.merge_system(vec![pin.clone()], false);
        let snapshot = |pins| Snapshot {
            pins: Some(pins),
            places: Ok(vec![]),
            writes: BTreeMap::new(),
            failure: None,
        };
        assert!(app.received(snapshot(Err("denied".into()))));
        assert!(app.profile.is_pinned(&pin.path));
        app.profile.sidebar.sync_favorites = false;
        app.received(snapshot(Ok((vec![], false))));
        assert_eq!(app.profile.favorites, [pin]);
    }
}
