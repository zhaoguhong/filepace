//! Profile.favorites is the only collection of bookmarks. The sidebar stores
//! display preferences and exceptions to the default group, never file data.
use super::Favorite;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const COMMON: &str = "common";
const PERSONAL: &str = "个人收藏";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidebar {
    pub groups: Vec<Group>,
    pub sync_favorites: bool,
    pub sync_explained: bool,
    pub pinned: BTreeSet<PathBuf>,
    pub show_tools: bool,
    // Only the personal section follows platform order by default. Once
    // arranged here, keep its order locally without writing it to the OS.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub local_order: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    members: BTreeMap<PathBuf, String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    hidden: BTreeSet<String>,
    // Persist even an empty set: it means the user expanded Tools.
    collapsed: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    hidden_favorites: BTreeSet<PathBuf>,
    #[serde(skip)]
    pub(super) legacy_layout: bool,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            sync_favorites: true,
            sync_explained: false,
            pinned: BTreeSet::new(),
            show_tools: false,
            local_order: false,
            groups: vec![Group {
                id: COMMON.into(),
                name: PERSONAL.into(),
            }],
            members: BTreeMap::new(),
            hidden: BTreeSet::new(),
            collapsed: BTreeSet::from(["tools".into()]),
            hidden_favorites: BTreeSet::new(),
            legacy_layout: false,
        }
    }
}

// Match the legacy drive/UNC comparison without probing removable media or
// following symlinks. The original spelling stays in Favorite.path.
pub(crate) fn key(path: &Path) -> Cow<'_, Path> {
    #[cfg(windows)]
    if let Some(text) = path.to_str() {
        let mut text = text.replace('/', "\\").to_lowercase();
        if let Some(rest) = text.strip_prefix(r"\\?\unc\") {
            text = format!(r"\\{rest}");
        } else if let Some(rest) = text.strip_prefix(r"\\?\") {
            text = rest.to_owned();
        }
        return Cow::Owned(PathBuf::from(text));
    }
    Cow::Borrowed(path)
}

fn toggle<T: Ord>(set: &mut BTreeSet<T>, value: T) {
    if !set.remove(&value) {
        set.insert(value);
    }
}

fn custom_id(id: &str) -> bool {
    #[cfg(target_os = "macos")]
    if id == "icloud" {
        return false;
    }
    !matches!(
        id,
        "" | COMMON
            | "locations"
            | "drives"
            | "tools"
            | "footer"
            | "favorites"
            | "trash"
            | "recent"
            | "tags"
            | "searches"
            | "layouts"
            | "settings"
    ) && !id.contains(':')
        && !id.chars().any(char::is_control)
}

impl Sidebar {
    pub(super) fn legacy() -> Self {
        Self {
            legacy_layout: true,
            ..Self::default()
        }
    }
    pub fn group_of(&self, path: &Path) -> &str {
        self.members
            .get(key(path).as_ref())
            .map_or(COMMON, String::as_str)
    }

    pub fn visible(&self, key: &str) -> bool {
        if key == "tools" {
            return self.show_tools && !self.hidden.contains(key);
        }
        !self.hidden.contains(key)
    }
    pub fn toggle_visible(&mut self, key: &str) {
        if key == "tools" {
            self.show_tools = !self.visible(key);
            self.hidden.remove(key);
            return;
        }
        toggle(&mut self.hidden, key.to_owned());
    }
    pub fn collapsed(&self, key: &str) -> bool {
        self.collapsed.contains(key)
    }
    pub fn toggle_collapsed(&mut self, key: &str) {
        toggle(&mut self.collapsed, key.to_owned());
    }
    pub fn favorite_visible(&self, path: &Path) -> bool {
        !self.hidden_favorites.contains(key(path).as_ref())
    }
    pub fn toggle_favorite(&mut self, path: &Path) {
        toggle(&mut self.hidden_favorites, key(path).into_owned());
    }

    pub fn reset_display(&mut self) {
        self.hidden.clear();
        self.show_tools = false;
        self.hidden_favorites.clear();
        self.collapsed = Self::default().collapsed;
    }

    fn fresh_id(&self) -> String {
        (self.groups.len()..)
            .map(|i| format!("group-{i}"))
            .find(|id| !self.groups.iter().any(|g| g.id == *id))
            .unwrap()
    }

    fn validate(&self, except: Option<&str>, name: &str) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err("请输入有效的分组名称".into());
        }
        if self
            .groups
            .iter()
            .any(|g| Some(g.id.as_str()) != except && g.name.to_lowercase() == name.to_lowercase())
        {
            return Err("已有同名分组，请换个名称".into());
        }
        Ok(name.to_owned())
    }

    pub fn add_group(&mut self, name: &str) -> Result<String, String> {
        let name = self.validate(None, name)?;
        let id = self.fresh_id();
        self.groups.push(Group {
            id: id.clone(),
            name,
        });
        Ok(id)
    }

    pub(crate) fn local_group(&mut self) -> String {
        if let Some(group) = self.groups.iter().skip(1).find(|g| g.name == "本地收藏") {
            return group.id.clone();
        }
        self.add_group("本地收藏").expect("unique local group name")
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        self.groups
            .iter()
            .position(|g| g.id == id)
            .ok_or_else(|| "该收藏分组已不存在".into())
    }

    pub fn rename_group(&mut self, id: &str, name: &str) -> Result<(), String> {
        let i = self.index(id)?;
        if !custom_id(id) {
            return Err("系统分组仅可隐藏".into());
        }
        self.groups[i].name = self.validate(Some(id), name)?;
        Ok(())
    }

    pub fn remove_group(&mut self, id: &str) -> Result<(), String> {
        let i = self.index(id)?;
        if !custom_id(id) {
            return Err("系统分组仅可隐藏".into());
        }
        self.groups.remove(i);
        self.members.retain(|_, group| group != id);
        self.hidden.remove(id);
        self.collapsed.remove(id);
        Ok(())
    }

    pub fn shift_group(&mut self, id: &str, up: bool) {
        let Ok(index) = self.index(id) else {
            return;
        };
        if index == 0 {
            return;
        }
        let target = if up { index - 1 } else { index + 1 };
        if target > 0 && target < self.groups.len() {
            self.groups.swap(index, target);
        }
    }

    pub fn assign(&mut self, path: &Path, id: &str) -> Result<(), String> {
        self.index(id)?;
        self.set_group(path, id);
        if id != COMMON {
            self.hidden.remove(id);
        }
        self.collapsed.remove(id);
        self.hidden_favorites.remove(key(path).as_ref());
        Ok(())
    }

    pub fn forget(&mut self, path: &Path) {
        self.members.remove(key(path).as_ref());
        self.hidden_favorites.remove(key(path).as_ref());
    }

    pub(crate) fn set_group(&mut self, path: &Path, id: &str) {
        if id == COMMON {
            self.members.remove(key(path).as_ref());
        } else {
            self.members.insert(key(path).into_owned(), id.to_owned());
        }
    }

    pub(super) fn load_group(&mut self, id: &str, name: &str, collapsed: bool) -> String {
        let name = name.trim();
        if id == COMMON {
            if collapsed {
                self.collapsed.insert(COMMON.into());
            }
            return COMMON.into();
        }
        if let Some(group) = self.groups.iter().find(|g| g.id == id && g.name == name) {
            return group.id.clone();
        }
        let id = if custom_id(id) && self.index(id).is_err() {
            id.to_owned()
        } else {
            self.fresh_id()
        };
        let name = if name.is_empty() {
            "未命名分组"
        } else {
            name
        };
        self.groups.push(Group {
            id: id.clone(),
            name: name.to_owned(),
        });
        if collapsed {
            self.collapsed.insert(id.clone());
        }
        id
    }

    pub(super) fn reconcile(&mut self, favorites: &mut Vec<Favorite>) {
        let mut paths = BTreeSet::new();
        favorites.retain(|f| paths.insert(key(&f.path).into_owned()));
        self.pinned.retain(|p| paths.contains(p));
        #[cfg(target_os = "macos")]
        {
            // Older profiles allowed an imported group to use this identifier.
            // Keep its contents, name and display state under a fresh local ID.
            if let Ok(index) = self.index("icloud") {
                let id = self.fresh_id();
                self.groups[index].id.clone_from(&id);
                for group in self.members.values_mut().filter(|g| *g == "icloud") {
                    group.clone_from(&id);
                }
                for keys in [&mut self.hidden, &mut self.collapsed] {
                    if keys.remove("icloud") {
                        keys.insert(id.clone());
                    }
                }
            }
            // The cloud drive used to be a path-keyed entry under Locations.
            if let Some(root) = dirs::home_dir().map(|home| home.join(crate::cloud::ICLOUD))
                && self.hidden.remove(&format!("locations:{}", root.display()))
            {
                self.hidden.insert("icloud:drive".into());
            }
        }
        let mut ids = BTreeSet::new();
        self.groups
            .retain(|g| custom_id(&g.id) && ids.insert(g.id.clone()));
        self.groups.insert(
            0,
            Group {
                name: PERSONAL.into(),
                id: COMMON.into(),
            },
        );
        self.members
            .retain(|path, id| paths.contains(path) && ids.contains(id));
        self.hidden_favorites.retain(|path| paths.contains(path));
    }
}
