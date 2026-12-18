//! Window state and preferences live exclusively in Filepace’s native profile.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

mod assistants;
mod legacy;
mod migrate;
mod sidebar;
mod writer;
pub(crate) use assistants::AssistantPrefs;
pub use sidebar::Sidebar;
pub(crate) use sidebar::key as bookmark_key;
pub(crate) use writer::Writer;

const PROFILE: &str = "profile-v1.json";
#[cfg(not(feature = "ui-smoke"))]
const NATIVE_ID: &str = "app.filepace.native";

#[cfg(not(feature = "ui-smoke"))]
pub fn data_dir() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("FILEPACE_DATA_DIR") {
        if path.is_empty() {
            return Err("FILEPACE_DATA_DIR 不能为空".into());
        }
        return Ok(PathBuf::from(path));
    }
    dirs::config_dir()
        .map(|dir| dir.join(NATIVE_ID))
        .ok_or_else(|| "找不到 Filepace 设置目录".to_owned())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    legacy_checked: bool,
    #[serde(deserialize_with = "migrate::read_windows")]
    pub windows: Vec<Window>,
    pub favorites: Vec<Favorite>,
    pub preferences: Preferences,
    pub layouts: Vec<Layout>,
    pub recent: Vec<PathBuf>,
    pub saved_searches: Vec<Value>,
    #[serde(default = "Sidebar::legacy")]
    pub sidebar: Sidebar,
    #[serde(skip_serializing)]
    sidebar_groups: Vec<Value>,
    pub pinned_tags: Value,
    pub storage_baselines: Vec<Value>,
    pub diagnosis: Value,
    #[serde(skip_serializing)]
    drives_collapsed: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SavedTab {
    pub path: PathBuf,
    pub view: Option<crate::browser::View>,
    pub grid_size: crate::browser::GridSize,
    pub sort: crate::browser::Sort,
    pub descending: bool,
    pub history: Vec<PathBuf>,
    pub index: usize,
}

impl SavedTab {
    pub fn new(path: PathBuf) -> Self {
        Self {
            history: vec![path.clone()],
            path,
            ..Default::default()
        }
    }

    pub fn restore(&self) -> crate::browser::Tab {
        let mut tab = crate::browser::Tab::new(self.path.clone());
        tab.view = self.view;
        tab.grid_size = self.grid_size;
        tab.sort = self.sort;
        tab.descending = self.descending;
        if self.history.get(self.index) == Some(&self.path)
            && self.history.iter().all(|p| p.is_absolute())
        {
            tab.history.clone_from(&self.history);
            tab.index = self.index;
        }
        tab
    }
}

impl From<&crate::browser::Tab> for SavedTab {
    fn from(tab: &crate::browser::Tab) -> Self {
        Self {
            path: tab.path.clone(),
            view: tab.view,
            grid_size: tab.grid_size,
            sort: tab.sort,
            descending: tab.descending,
            history: tab.history.clone(),
            index: tab.index,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pane {
    #[serde(deserialize_with = "read_tabs")]
    pub tabs: Vec<SavedTab>,
    pub active: usize,
}

// Early native previews saved each tab as a path before adding view state.
// Accept both representations while reading. All writes use SavedTab.
fn read_tabs<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<SavedTab>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Entry {
        Path(PathBuf),
        Tab(SavedTab),
    }
    let tabs = Vec::<Entry>::deserialize(input)?;
    Ok(tabs
        .into_iter()
        .map(|t| match t {
            Entry::Path(path) => SavedTab::new(path),
            Entry::Tab(tab) => tab,
        })
        .collect())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    pub display: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Window {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<Frame>,
    pub left: Pane,
    pub right: Option<Pane>,
    pub focused_right: bool,
    pub split_ratio: f32,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            left: Pane::default(),
            frame: None,
            right: None,
            focused_right: false,
            split_ratio: 0.5,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Favorite {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Layout {
    pub name: String,
    #[serde(deserialize_with = "migrate::read_window")]
    pub window: Window,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorTheme {
    Pine,
    Clay,
    Wisteria,
    Graphite,
    #[default]
    #[serde(rename = "default", other)]
    Classic,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalTheme {
    TokyoNight,
    CatppuccinMocha,
    OneDark,
    Dracula,
    GitHubLight,
    SolarizedLight,
    #[default]
    #[serde(other)]
    Follow,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Preferences {
    pub mode: String,
    pub theme: ColorTheme,
    pub default_view: String,
    pub density: String,
    pub auto_update: bool,
    pub auto_download: bool,
    pub terminal: Value,
    pub terminal_external: bool,
    pub terminal_shell: crate::terminal::session::Shell,
    pub terminal_theme: TerminalTheme,
    pub terminal_font: String,
    pub terminal_font_size: u8,
    pub custom_terminals: Vec<PathBuf>,
    pub hidden_terminals: Vec<crate::terminal::Terminal>,
    pub sidebar_width: f32,
    pub chat_width: f32,
    pub show_sidebar: bool,
    pub show_thumbnails: bool,
    pub assistants: AssistantPrefs,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            mode: "system".into(),
            theme: ColorTheme::default(),
            default_view: "list".into(),
            density: "comfortable".into(),
            auto_update: true,
            auto_download: true,
            terminal: Value::String("auto".into()),
            terminal_external: false,
            terminal_shell: Default::default(),
            terminal_theme: TerminalTheme::Follow,
            terminal_font: String::new(),
            terminal_font_size: 14,
            custom_terminals: Vec::new(),
            hidden_terminals: Vec::new(),
            sidebar_width: 210.0,
            chat_width: 356.0,
            show_sidebar: true,
            show_thumbnails: true,
            assistants: AssistantPrefs::default(),
        }
    }
}

impl Profile {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let path = dir.join(PROFILE);
        let mut profile = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Self>(&bytes)
                .map_err(|e| format!("无法解析 {}，原文件已保留。{e}", path.display()))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(format!("无法读取 {}。{error}", path.display())),
        };
        for window in &mut profile.windows {
            window.normalize();
        }
        for layout in &mut profile.layouts {
            layout.window.normalize();
        }
        profile.sidebar.reconcile(&mut profile.favorites);
        migrate::restore_sidebar(&mut profile);
        Ok(profile)
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let write = || -> io::Result<()> {
            fs::create_dir_all(dir)?;
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            let mut buffer = io::BufWriter::new(&mut file);
            serde_json::to_writer(&mut buffer, self)?;
            io::Write::flush(&mut buffer)?;
            drop(buffer);
            file.as_file().sync_all()?;
            file.persist(dir.join(PROFILE))?;
            Ok(())
        };
        write().map_err(|error| format!("无法保存 Filepace 设置。{error}"))
    }
}

impl Window {
    fn normalize(&mut self) {
        if self.left.active >= self.left.tabs.len() {
            self.left.active = 0;
        }
        self.right = self.right.take().filter(|pane| !pane.tabs.is_empty());
        if let Some(pane) = &mut self.right {
            if pane.active >= pane.tabs.len() {
                pane.active = 0;
            }
        } else {
            self.focused_right = false;
        }
        if !(0.25..=0.75).contains(&self.split_ratio) {
            self.split_ratio = 0.5;
        }
    }
}

#[cfg(test)]
mod tests;
