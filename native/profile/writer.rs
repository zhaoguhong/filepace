//! Coalesce frequent navigation snapshots. Only one writer may replace the
//! profile, and the final synchronous save always wins over an older snapshot.
use super::Profile;
use std::{
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Writer {
    dirty: Option<Instant>,
    in_flight: Option<JoinHandle<Result<(), String>>>,
}

impl Writer {
    pub(crate) fn schedule(&mut self) {
        // Bound the delay even for a continuous stream of navigation.
        self.dirty.get_or_insert_with(Instant::now);
    }

    pub(crate) fn ready(&self) -> bool {
        self.in_flight.is_none()
            && self
                .dirty
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(250))
    }

    pub(crate) fn start(&mut self, dir: PathBuf, profile: Profile) -> Result<(), String> {
        debug_assert!(self.in_flight.is_none());
        self.dirty = None;
        self.in_flight = Some(
            thread::Builder::new()
                .name("filepace-session".into())
                .spawn(move || profile.save(&dir))
                .map_err(|e| format!("无法保存工作区：{e}"))?,
        );
        Ok(())
    }

    pub(crate) fn finished(&mut self) -> Option<Result<(), String>> {
        if !self.in_flight.as_ref().is_some_and(JoinHandle::is_finished) {
            return None;
        }
        Some(
            self.in_flight
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("保存工作区时发生错误".into())),
        )
    }

    pub(crate) fn flush(&mut self, dir: &Path, profile: &Profile) -> Result<(), String> {
        self.dirty = None;
        if let Some(previous) = self.in_flight.take() {
            let _ = previous.join();
        }
        profile.save(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exit_during_a_write_cannot_restore_an_old_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut writer = Writer::default();
        let mut profile = Profile::default();
        profile.windows.push(crate::one_window(dir.join("old")));
        writer.schedule();
        writer.schedule();
        assert!(!writer.ready());
        writer.start(dir.to_owned(), profile.clone()).unwrap();
        profile.windows = vec![crate::one_window(dir.join("new"))];
        writer.schedule();
        writer.flush(dir, &profile).unwrap();
        assert_eq!(Profile::load(dir).unwrap().windows, profile.windows);
        assert!(writer.finished().is_none() && !writer.ready());
    }
}
