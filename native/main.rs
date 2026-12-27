#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod assistant;
mod browser;
mod clipboard;
mod cloud;
mod favorites;
mod file_kind;
mod preview;
mod profile;
mod tags;
mod terminal;
mod tools;
mod ui;
mod updates;
mod usage;
#[cfg(windows)]
mod windows_drag;
#[cfg(windows)]
mod windows_runtime;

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
    // Shared, on-demand discovery results only. Each window owns its PTYs.
    terminal_tools: Option<Vec<terminal::Terminal>>,
    system: favorites::System,
    update: updates::State,
    #[cfg(windows)]
    setup_request: Option<updates::setup::SetupRequest>,
    sessions: BTreeMap<usize, SavedWindow>,
    // Protect the last known-good session until every restored window opens.
    restoring: std::collections::BTreeSet<usize>,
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
        profile.import_previous_installation(&dir);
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
        let updating = std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg.to_string_lossy().starts_with("--filepace-update="));
        Ok(Self {
            restoring: if updating {
                (0..windows.len()).collect()
            } else {
                Default::default()
            },
            next_id: windows.len(),
            sessions: windows.into_iter().enumerate().collect(),
            pending_changes: Default::default(),
            task_windows: Default::default(),
            profile,
            terminal_tools: None,
            system: favorites::System::new(),
            update: updates::State::new(),
            #[cfg(windows)]
            setup_request: updates::setup::SetupRequest::listen(),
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
        if self.restoring.is_empty() && self.writer.ready() {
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
        self.flush_snapshot();
    }

    fn flush_snapshot(&mut self) {
        if !self.restoring.is_empty() {
            self.flush_error = Some("正在恢复工作区，请稍后重试".to_owned());
            return;
        }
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

    fn prepare_exit(&mut self) -> Result<(), String> {
        if self.system.writing() {
            return Err("正在同步收藏，请稍后重试".into());
        }
        if self.engine.has_active() {
            return Err("文件任务尚未结束，请先完成或取消任务".into());
        }
        self.save();
        self.flush_error.clone().map_or(Ok(()), Err)
    }

    fn exit(&mut self) -> Result<(), String> {
        self.prepare_exit()?;
        self.engine.close_with(|| Ok(()))
    }

    fn close(&mut self, id: usize) -> Result<(), String> {
        if self.sessions.len() <= 1 {
            return self.exit();
        }
        // Keep the session and all pending notifications until the reduced
        // snapshot is durable. A failed save must leave this window usable.
        self.snapshot_windows();
        if let Some(index) = self.sessions.keys().position(|key| *key == id) {
            self.profile.windows.remove(index);
        }
        self.flush_snapshot();
        if let Some(error) = self.flush_error.clone() {
            self.snapshot_windows();
            return Err(error);
        }
        self.sessions.remove(&id);
        self.pending_changes.remove(&id);
        Ok(())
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

fn request_quit(app: Shared, cx: &mut App) {
    cx.defer(move |cx| {
        if !ui::confirm_quit(cx) {
            quit_now(&app, cx);
        }
    });
}

fn quit_now(app: &Shared, cx: &mut App) {
    let result = app.borrow_mut().exit();
    match result {
        Ok(()) => cx.quit(),
        Err(error) => {
            app.borrow_mut().flush_error = Some(format!("退出已取消，请重试。{error}"));
            cx.refresh_windows();
        }
    }
}

fn main() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if let Some(result) = updates::macos::run_helper() {
        return result;
    }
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
    #[cfg(windows)]
    let _runtime =
        windows_runtime::Apartment::ui().map_err(|e| format!("无法初始化 Windows 运行时。{e}"))?;
    // Load the system PDF component before GPUI initializes its Direct3D
    // device. On software-rendered Windows desktops the reverse order can
    // leave the PDF renderer using a WARP timer during process teardown.
    // No document is opened. The desktop still works without PDF support.
    #[cfg(windows)]
    let _pdf_factory = windows::core::factory::<
        windows::Data::Pdf::PdfDocument,
        windows::Data::Pdf::IPdfDocumentStatics,
    >()
    .ok();
    let app = Rc::new(RefCell::new(Desktop::load(dir)?));
    gpui::application()
        .with_assets(gpui::assets::AllAssets)
        .run(move |cx| {
            gpui::init(cx);
            ui::apply_appearance(&app.borrow().profile.preferences, cx);
            let quit = app.clone();
            cx.on_action(move |_: &Quit, cx| {
                request_quit(quit.clone(), cx);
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
            // AppKit can terminate without unwinding main. Release only the
            // smoke fixture we created, after the last window has saved it.
            #[cfg(all(feature = "ui-smoke", target_os = "macos"))]
            let mut smoke_fixture = Some(fixture);
            cx.on_window_closed(move |cx, _: WindowId| {
                if cx.windows().is_empty() {
                    #[cfg(all(feature = "ui-smoke", target_os = "macos"))]
                    if let Some(fixture) = smoke_fixture.take() {
                        fixture.close().expect("remove isolated smoke fixture");
                    }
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

#[cfg(test)]
mod exit_tests {
    use super::*;

    #[test]
    fn incomplete_update_startup_never_overwrites_the_saved_workspace() {
        let temp = tempfile::tempdir().unwrap();
        let mut first = one_window(temp.path().to_owned());
        first.right = Some(first.left.clone());
        first.focused_right = true;
        first.split_ratio = 0.64;
        let second = one_window(temp.path().join("offline"));
        let mut saved = Profile::default();
        saved.windows.extend([first, second]);
        saved.save(temp.path()).unwrap();
        let path = temp.path().join("profile-v1.json");
        let original = std::fs::read(&path).unwrap();
        let mut desktop = Desktop::load(temp.path().to_owned()).unwrap();
        desktop.restoring = desktop.sessions.keys().copied().collect();
        desktop.restoring.remove(&0);
        desktop.sessions.get_mut(&0).unwrap().right = None;
        assert!(desktop.prepare_exit().is_err());
        assert_eq!(std::fs::read(path).unwrap(), original);
        drop(desktop);
        let reopened = Profile::load(temp.path()).unwrap();
        assert_eq!(reopened.windows, saved.windows);
    }

    #[test]
    fn failed_save_keeps_windows_and_engine_open_and_retry_flushes_latest_settings() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("data");
        let mut app = Desktop::load(dir.clone()).unwrap();
        let second = app.register_window(&one_window(temp.path().to_owned()));
        let count = app.sessions.len();
        let blocked = temp.path().join("not-a-directory");
        std::fs::write(&blocked, b"untouched").unwrap();
        app.dir = blocked.clone();
        assert!(app.close(second).is_err());
        assert_eq!(app.sessions.len(), count);
        assert!(app.sessions.contains_key(&second));
        assert!(app.exit().is_err());
        assert_eq!(std::fs::read(&blocked).unwrap(), b"untouched");
        let task = app
            .engine
            .create_file(temp.path().to_owned(), "still-open".into())
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.engine.has_active() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            app.engine
                .tasks()
                .iter()
                .any(|t| t.id == task && t.status == "done")
        );
        app.dir = dir.clone();
        app.close(second).unwrap();
        assert_eq!(app.sessions.len(), count - 1);
        for size in 10..20 {
            app.profile.preferences.terminal_font_size = size;
            app.writer.schedule();
        }
        app.exit().unwrap();
        let saved = Profile::load(&dir).unwrap();
        assert_eq!(saved.windows.len(), count - 1);
        assert_eq!(saved.preferences.terminal_font_size, 19);
    }
}
