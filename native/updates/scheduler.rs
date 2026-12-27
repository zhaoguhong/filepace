//! One scheduler per desktop. Every window can poll it or open the same download.
use super::{DownloadProgress, Installer, Release, check_cancellable};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const INTERVAL: Duration = Duration::from_secs(6 * 3600);
const REMINDER: Duration = Duration::from_secs(3600);
const RETRIES: [Duration; 3] = [
    Duration::from_secs(300),
    Duration::from_secs(900),
    Duration::from_secs(3600),
];

enum Completed {
    Checked(Option<Release>),
    Downloaded(Installer),
}
struct Pending {
    automatic: bool,
    progress: Option<Arc<DownloadProgress>>,
    shown: (u64, usize),
    cancelled: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<Completed, String>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

pub struct State {
    enabled: bool,
    next_check: Instant,
    retries: usize,
    pending: Option<Pending>,
    remind_at: Option<Instant>,
    pub release: Option<Release>,
    pub ready: Option<Arc<Installer>>,
    pub rolled_back: bool,
    #[cfg(target_os = "macos")]
    pub preparing: bool,
    #[cfg(windows)]
    pub approved_terminals: Vec<(usize, usize)>,
    #[cfg(windows)]
    wizard: Option<super::setup::Wizard>,
    pub error: Option<String>,
}

impl State {
    pub fn new() -> Self {
        Self {
            enabled: !cfg!(feature = "ui-smoke") && std::env::var_os("FILEPACE_DATA_DIR").is_none(),
            next_check: Instant::now(),
            retries: 0,
            pending: None,
            remind_at: None,
            release: None,
            ready: None,
            rolled_back: std::env::args_os().nth(1).as_deref()
                == Some(std::ffi::OsStr::new("--filepace-update-rollback")),
            #[cfg(target_os = "macos")]
            preparing: false,
            #[cfg(windows)]
            approved_terminals: vec![],
            #[cfg(windows)]
            wizard: None,
            error: None,
        }
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn downloading(&self) -> bool {
        self.progress().is_some()
    }
    pub fn progress(&self) -> Option<(u64, usize)> {
        let job = self.pending.as_ref()?;
        job.progress.as_ref().map(|_| job.shown)
    }
    pub fn installing(&self) -> bool {
        #[cfg(windows)]
        return self.wizard.is_some();
        #[cfg(target_os = "macos")]
        return self.preparing;
        #[cfg(not(any(windows, target_os = "macos")))]
        false
    }

    #[cfg(windows)]
    pub fn launch_setup(&mut self) -> Result<(), String> {
        if self.installing() {
            return Ok(());
        }
        let Some(installer) = self.ready.as_mut().and_then(Arc::get_mut) else {
            return Err("请重新下载更新。".into());
        };
        self.error = None;
        #[cfg(feature = "ui-smoke")]
        if installer.version() == "test" {
            return Err("模拟安装器未启动".into());
        }
        let wizard = super::setup::Wizard::open(&installer.path)?;
        // The installer may still be extracting when Filepace exits. A cancelled
        // wizard restores automatic cleanup and retains the verified retry.
        installer.keep_for_setup(true);
        self.wizard = Some(wizard);
        self.pending = None;
        Ok(())
    }

    pub fn reminder(&self) -> Option<&str> {
        if self.rolled_back || self.installing() {
            return None;
        }
        self.ready
            .as_ref()
            .filter(|_| self.remind_at.is_none())
            .map(|i| i.version())
    }
    #[cfg(feature = "ui-smoke")]
    pub fn simulate_ready(&mut self) {
        self.release = Some(Release {
            version: "test".into(),
            notes: "支持安装并重启，更新后恢复工作区。".into(),
            name: "fixture".into(),
            size: 100,
            signed: true,
        });
        self.complete(
            Ok(Completed::Downloaded(Installer::smoke_fixture())),
            Instant::now(),
            false,
        );
    }

    pub fn later(&mut self) {
        self.remind_at = Some(Instant::now() + REMINDER);
    }

    pub fn cancel(&mut self) {
        self.pending = None;
        self.schedule(Instant::now(), false);
    }

    pub fn configure(&mut self, check: bool, download: bool) {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.automatic && (!check || (p.progress.is_some() && !download)))
        {
            self.cancel();
        }
        if check && download {
            self.next_check = Instant::now();
        }
    }

    fn schedule(&mut self, now: Instant, retry: bool) {
        if retry && let Some(delay) = RETRIES.get(self.retries) {
            self.next_check = now + *delay;
            self.retries += 1;
        } else {
            self.next_check = now + INTERVAL;
            self.retries = 0;
        }
    }

    pub fn check(&mut self, automatic: bool, cx: &gpui::App) {
        self.start(None, automatic, cx);
    }

    pub fn download(&mut self, automatic: bool, cx: &gpui::App) {
        if self.ready.is_none()
            && let Some(release) = self.release.clone()
        {
            self.start(Some(release), automatic, cx);
        }
    }

    fn start(&mut self, release: Option<Release>, automatic: bool, cx: &gpui::App) {
        if self.busy() || self.installing() {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let (tx, result) = mpsc::channel();
        let progress = release
            .as_ref()
            .map(|_| Arc::new(DownloadProgress::default()));
        self.pending = Some(Pending {
            automatic,
            progress: progress.clone(),
            shown: (0, 0),
            cancelled: cancelled.clone(),
            result,
        });
        self.error = None;
        cx.background_executor()
            .spawn(async move {
                let result = match release {
                    None => check_cancellable(&cancelled).map(Completed::Checked),
                    Some(r) => r
                        .download(&cancelled, progress.as_ref().unwrap())
                        .map(Completed::Downloaded),
                };
                let _ = tx.send(result);
            })
            .detach();
    }

    fn complete(
        &mut self,
        result: Result<Completed, String>,
        now: Instant,
        auto_download: bool,
    ) -> bool {
        match result {
            Err(error) => {
                self.error = Some(error);
                self.schedule(now, true);
                return false;
            }
            Ok(Completed::Checked(release)) => {
                if self.ready.as_ref().map(|i| i.version())
                    != release.as_ref().map(|r| r.version.as_str())
                {
                    self.ready = None;
                    self.remind_at = None;
                }
                self.release = release;
                if auto_download
                    && self.ready.is_none()
                    && self.release.as_ref().is_some_and(Release::can_install)
                {
                    // Keep the retry budget until both check and download succeed.
                    return true;
                }
            }
            Ok(Completed::Downloaded(installer)) => {
                self.ready = Some(Arc::new(installer));
                self.remind_at = None;
            }
        }
        self.schedule(now, false);
        false
    }

    pub fn poll(&mut self, check: bool, download: bool, cx: &gpui::App) -> bool {
        let now = Instant::now();
        #[cfg(windows)]
        if let Some(wizard) = &self.wizard {
            let Some(message) = wizard.finished() else {
                return false;
            };
            self.wizard = None;
            self.approved_terminals.clear();
            if let Some(installer) = self.ready.as_mut().and_then(Arc::get_mut) {
                installer.keep_for_setup(false);
            }
            self.error = Some(message);
            self.later();
            self.schedule(now, false);
            return true;
        }
        if self.installing() {
            return false;
        }
        let automatic = self.enabled && check;
        let remind = self.remind_at.is_some_and(|t| now >= t);
        if remind {
            self.remind_at = None;
        }
        if let Some(job) = &mut self.pending {
            let result = match job.result.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => {
                    if let Some(progress) = &job.progress {
                        let current = (
                            progress.downloaded.load(Ordering::Relaxed),
                            progress.retry.load(Ordering::Relaxed),
                        );
                        if job.shown != current {
                            job.shown = current;
                            return true;
                        }
                    }
                    return remind;
                }
                Err(mpsc::TryRecvError::Disconnected) => Err("更新任务中断，请重试".into()),
            };
            self.pending = None;
            if self.complete(result, now, automatic && download) {
                self.download(true, cx);
            }
            return true;
        }
        if automatic && now >= self.next_check {
            self.check(true, cx);
            return true;
        }
        remind
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str, signed: bool) -> Completed {
        Completed::Checked(Some(Release {
            version: version.into(),
            name: "fixture".into(),
            notes: String::new(),
            size: 123,
            signed,
        }))
    }

    #[test]
    fn only_new_signed_downloads_start_automatically_and_later_reuses_the_verified_file() {
        let now = Instant::now();
        let mut state = State::new();
        assert!(!state.complete(Ok(release("test", false)), now, true));
        assert!(!state.complete(Ok(release("test", true)), now, false));
        assert!(state.complete(Ok(release("test", true)), now, true));
        let installer = Installer::smoke_fixture();
        let path = installer.path.clone();
        state.complete(Ok(Completed::Downloaded(installer)), now, true);
        assert_eq!(state.reminder(), Some("test"));
        state.later();
        assert!(state.reminder().is_none());
        assert!(!state.complete(Ok(release("test", true)), now, true));
        assert!(path.exists());
        assert!(state.reminder().is_none());
        assert!(state.remind_at.unwrap() >= now + REMINDER);
        assert!(state.complete(Ok(release("newer", true)), now, true));
        assert!(!path.exists());
        assert!(state.ready.is_none());
    }

    #[test]
    fn retry_budget_covers_check_and_download_and_resets_on_success() {
        let mut state = State::new();
        let now = Instant::now();
        for delay in RETRIES.into_iter().chain([INTERVAL]) {
            assert!(state.complete(Ok(release("test", true)), now, true));
            assert!(!state.complete(Err("offline".into()), now, true));
            assert_eq!(state.next_check, now + delay);
        }
        state.complete(Err("offline".into()), now, true);
        assert_eq!(state.next_check, now + RETRIES[0]);
        state.complete(Ok(Completed::Checked(None)), now, true);
        assert_eq!(state.next_check, now + INTERVAL);
        assert_eq!(state.retries, 0);
    }

    #[test]
    fn disabling_background_download_drops_stale_results_and_keeps_manual_requests() {
        let mut state = State::new();
        for automatic in [true, false] {
            let (tx, result) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            state.pending = Some(Pending {
                automatic,
                progress: Some(Default::default()),
                shown: (0, 0),
                cancelled: cancelled.clone(),
                result,
            });
            state.configure(true, false);
            assert_eq!(cancelled.load(Ordering::Relaxed), automatic);
            assert_eq!(tx.send(Ok(Completed::Checked(None))).is_err(), automatic);
        }
    }

    #[test]
    fn previous_settings_preserve_opt_out_and_new_download_preference_round_trips() {
        let mut prefs: crate::profile::Preferences =
            serde_json::from_str(r#"{"autoUpdate":false}"#).unwrap();
        assert!(!prefs.auto_update);
        assert!(prefs.auto_download);
        prefs.auto_download = false;
        let saved = serde_json::to_vec(&prefs).unwrap();
        assert_eq!(
            serde_json::from_slice::<crate::profile::Preferences>(&saved).unwrap(),
            prefs
        );
    }
}
