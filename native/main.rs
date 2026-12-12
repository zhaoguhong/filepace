#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod assistant;
mod browser;
mod clipboard;
mod favorites;
mod file_kind;
mod preview;
mod profile;
mod tags;
#[cfg(any(windows, test))]
mod terminal;
mod tools;
mod ui;
mod updates;
mod usage;
#[cfg(windows)]
mod windows_drag;

use filepace_engine::Engine;
use gpui::{App, KeyBinding, WindowId, actions};
use profile::{Profile, Window as SavedWindow};
use std::{cell::RefCell, collections::BTreeMap, path::PathBuf, rc::Rc, sync::Arc};

actions!(filepace, [Quit, NewWindow, NextPane, CancelPanel]);

/// Each desktop window owns its browser. Only durable user settings, the open
/// window snapshots and the file operation queue belong to the application.
struct Desktop {
    dir: PathBuf,
    profile: Profile,
    system: favorites::System,
    update: Option<updates::Release>,
    sessions: BTreeMap<usize, SavedWindow>,
    pending_changes: BTreeMap<usize, Vec<Arc<browser::Changes>>>,
    // Progress is global. Only interrupt the window that queued a task.
    task_windows: BTreeMap<String, usize>,
    next_id: usize,
    engine: Engine,
    writer: profile::Writer,
    flush_error: Option<String>,
    _lock: std::fs::File,
}

type Shared = Rc<RefCell<Desktop>>;

impl Desktop {
    fn load(dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join("application.lock"))
            .map_err(|e| e.to_string())?;
        fs2::FileExt::try_lock_exclusive(&lock)
            .map_err(|e| format!("无法独占配置目录，请检查 Filepace 是否已打开。{e}"))?;
        let mut profile = Profile::load(&dir)?;
        let mut windows = std::mem::take(&mut profile.windows);
        #[cfg(not(feature = "ui-smoke"))]
        if let Some(path) = std::env::args_os()
            .skip(1)
            .map(PathBuf::from)
            .find(|p| p.is_dir())
        {
            windows.push(one_window(
                std::path::absolute(path).map_err(|e| e.to_string())?,
            ));
        }
        if windows.is_empty() {
            windows.push(one_window(dirs::home_dir().ok_or("未找到主目录")?));
        }
        Ok(Self {
            next_id: windows.len(),
            sessions: windows.into_iter().enumerate().collect(),
            pending_changes: Default::default(),
            task_windows: Default::default(),
            profile,
            system: favorites::System::new(),
            update: None,
            engine: Engine::new(dir.clone())?,
            writer: Default::default(),
            dir,
            flush_error: None,
            _lock: lock,
        })
    }

    fn prompt_window(&self, task: &str) -> Option<usize> {
        self.task_windows
            .get(task)
            .copied()
            .filter(|id| self.sessions.contains_key(id))
            .or_else(|| self.sessions.keys().next().copied())
    }

    fn distribute_changes(&mut self) {
        for batch in self.engine.take_change_batches() {
            let changes = Arc::new(browser::Changes::new(batch));
            for &id in self.sessions.keys() {
                self.pending_changes
                    .entry(id)
                    .or_default()
                    .push(changes.clone());
            }
        }
    }

    fn snapshot_windows(&mut self) {
        // Cmd-Q can arrive before a different window has handled its events.
        // Project pending changes onto the copy we persist, not onto the
        // original snapshot, which the window will reconcile exactly once.
        self.distribute_changes();
        self.profile.windows = self
            .sessions
            .iter()
            .map(|(id, session)| {
                let mut session = session.clone();
                if let Some(changes) = self.pending_changes.get(id) {
                    for change in changes {
                        change.apply_saved(&mut session);
                    }
                }
                session
            })
            .collect();
    }

    fn poll_writer(&mut self) -> bool {
        let mut changed = false;
        if let Some(result) = self.writer.finished() {
            changed = self.flush_error.is_some() || result.is_err();
            self.flush_error = result.err();
        }
        if self.writer.ready() {
            self.snapshot_windows();
            if let Err(error) = self.writer.start(self.dir.clone(), self.profile.clone()) {
                self.flush_error = Some(error);
                changed = true;
            }
        }
        changed
    }

    fn save(&mut self) {
        self.snapshot_windows();
        self.flush_error = self.writer.flush(&self.dir, &self.profile).err();
        if let Some(error) = &self.flush_error {
            eprintln!("保存工作区失败：{error}");
        }
    }

    fn register_window(&mut self, state: &SavedWindow) -> usize {
        self.distribute_changes();
        let id = self.next_id;
        self.next_id += 1;
        self.sessions.insert(id, state.clone());
        id
    }

    fn open(shared: Shared, state: SavedWindow, cx: &mut App) {
        let id = shared.borrow_mut().register_window(&state);
        ui::open(shared, id, state, cx);
    }

    fn close(&mut self, id: usize) -> bool {
        if self.sessions.len() <= 1 {
            if self.system.writing() || !self.engine.try_close() {
                return false;
            }
        } else {
            self.sessions.remove(&id);
            self.pending_changes.remove(&id);
        }
        self.save();
        true
    }
}

fn one_window(path: PathBuf) -> SavedWindow {
    SavedWindow {
        left: profile::Pane {
            tabs: vec![profile::SavedTab::new(path)],
            active: 0,
        },
        split_ratio: 0.5,
        ..Default::default()
    }
}

fn main() -> Result<(), String> {
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--list-windows-trash")) {
        return filepace_engine::write_trash_listing().map_err(|e| e.to_string());
    }
    #[cfg(feature = "ui-smoke")]
    let fixture = ui::smoke::fixture().map_err(|e| e.to_string())?;
    #[cfg(feature = "ui-smoke")]
    let dir = fixture.path().to_path_buf();
    #[cfg(not(feature = "ui-smoke"))]
    let dir = profile::data_dir()?;
    let app = Rc::new(RefCell::new(Desktop::load(dir)?));
    gpui::application()
        .with_assets(gpui::assets::AllAssets)
        .run(move |cx| {
            gpui::init(cx);
            ui::apply_appearance(&app.borrow().profile.preferences, cx);
            // A portable or UI test profile never checks the network on startup.
            if !cfg!(feature = "ui-smoke")
                && std::env::var_os("FILEPACE_DATA_DIR").is_none()
                && app.borrow().profile.preferences.auto_update
            {
                let shared = app.clone();
                let check = cx.background_executor().spawn(async { updates::check() });
                cx.spawn(async move |cx| {
                    if let Ok(Some(release)) = check.await
                        && shared.borrow().profile.preferences.auto_update
                    {
                        shared.borrow_mut().update = Some(release);
                        cx.update(|app| app.refresh_windows());
                    }
                })
                .detach();
            }
            let quit = app.clone();
            cx.on_action(move |_: &Quit, cx| {
                if !quit.borrow().system.writing() && quit.borrow().engine.try_close() {
                    quit.borrow_mut().save();
                    cx.quit();
                } else {
                    quit.borrow_mut().flush_error =
                        Some("文件任务进行中，请先完成或取消任务".into());
                    cx.refresh_windows();
                }
            });
            let new_window = app.clone();
            cx.on_action(move |_: &NewWindow, cx| {
                if let Some(home) = dirs::home_dir() {
                    Desktop::open(new_window.clone(), one_window(home), cx);
                }
            });
            cx.bind_keys([
                KeyBinding::new("tab", NextPane, Some("SplitFiles")),
                KeyBinding::new("shift-tab", NextPane, Some("SplitFiles")),
                KeyBinding::new("escape", CancelPanel, Some("FilePanel")),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-q"
                    } else {
                        "ctrl-q"
                    },
                    Quit,
                    None,
                ),
                KeyBinding::new(
                    if cfg!(target_os = "macos") {
                        "cmd-n"
                    } else {
                        "ctrl-n"
                    },
                    NewWindow,
                    None,
                ),
            ]);
            ui::menus::install(cx);
            cx.on_window_closed(|cx, _: WindowId| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let sessions = app.borrow().sessions.clone();
            for (id, state) in sessions {
                ui::open(app.clone(), id, state, cx);
            }
            cx.activate(true);
        });
    Ok(())
}
