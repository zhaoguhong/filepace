//! Connect gpui-terminal to the system PTY through portable-pty. A foreground
//! program can leave its input pipe full indefinitely. Keep the writer off
//! the window thread and independent of resize, output and shutdown.
use gpui_terminal::{DEFAULT_GRID_SIZE, Error, ExitReport, GridSize, Result, Transport};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    io::{self, Read, Write},
    sync::{Arc, Mutex},
    thread,
};

type Master = Box<dyn MasterPty + Send>;

pub struct LocalPty {
    master: Arc<Mutex<Option<Master>>>,
    input: async_channel::Sender<Vec<u8>>,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    pid: Option<u32>,
}

fn size(grid: GridSize) -> PtySize {
    PtySize {
        cols: grid.columns.clamp(1, u16::MAX as usize) as u16,
        rows: grid.rows.clamp(1, u16::MAX as usize) as u16,
        ..Default::default()
    }
}

impl LocalPty {
    #[cfg(test)]
    pub(super) fn fixture(input: async_channel::Sender<Vec<u8>>) -> Self {
        Self {
            master: Arc::default(),
            input,
            killer: None,
            pid: None,
        }
    }

    pub(super) fn spawn(
        command: CommandBuilder,
        sink: super::screen::Screen,
        startup: Option<tempfile::TempDir>,
        input: async_channel::Sender<Vec<u8>>,
        queue: async_channel::Receiver<Vec<u8>>,
    ) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(size(DEFAULT_GRID_SIZE))
            .map_err(Error::transport)?;
        let mut reader = pair.master.try_clone_reader().map_err(Error::transport)?;
        #[cfg(windows)]
        let mut writer = pair.master.take_writer().map_err(Error::transport)?;
        #[cfg(unix)]
        let mut writer = {
            // portable-pty's Unix writer sends a newline before EOF on drop.
            // Closing a tab must never submit a partially typed command.
            use std::os::fd::BorrowedFd;
            let fd = pair.master.as_raw_fd().ok_or(Error::Closed)?;
            // SAFETY: pair.master owns the descriptor until after this clone.
            let owned = unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned()?;
            std::fs::File::from(owned)
        };
        let output = sink.clone();
        let drain = thread::Builder::new()
            .name("terminal-output".into())
            .spawn(move || {
                let mut buffer = [0; 8192];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(n) => output.output(&buffer[..n]),
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })?;
        thread::Builder::new()
            .name("terminal-input".into())
            .spawn(move || {
                while let Ok(bytes) = queue.recv_blocking() {
                    if queue.is_closed() || writer.write_all(&bytes).is_err() {
                        break;
                    }
                }
            })?;

        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(Error::transport)?;
        drop(pair.slave);
        let master = Arc::new(Mutex::new(Some(pair.master)));
        let pty = Self {
            master: master.clone(),
            input: input.clone(),
            killer: Some(child.clone_killer()),
            pid: child.process_id(),
        };
        // A Windows pseudoconsole can keep its output pipe open after the
        // shell quits. Wait independently, then close it on this worker while
        // the reader drains the final frame. Never wait on the UI thread.
        thread::Builder::new()
            .name("terminal-exit".into())
            .spawn(move || {
                let code = loop {
                    match child.wait() {
                        Ok(status) => break Some(status.exit_code() as i32),
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break None,
                    }
                };
                drop(startup);
                input.close();
                let console = master.lock().unwrap().take();
                drop(console);
                let _ = drain.join();
                sink.exited(ExitReport::new(code));
            })?;
        Ok(pty)
    }
}

impl Transport for LocalPty {
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.input.try_send(bytes.to_vec()).map_err(|e| {
            if e.is_closed() {
                Error::Closed
            } else {
                Error::transport("终端未能及时读取输入，请稍后重试。")
            }
        })
    }

    fn resize(&mut self, grid: GridSize) -> Result<()> {
        if let Some(master) = self.master.lock().unwrap().as_ref() {
            master.resize(size(grid)).map_err(Error::transport)?;
        }
        Ok(())
    }

    fn process_id(&self) -> Option<u32> {
        self.pid.filter(|_| self.master.lock().unwrap().is_some())
    }

    fn terminate(&mut self) -> Result<()> {
        let Some(mut killer) = self.killer.take() else {
            return Ok(());
        };
        let master = self.master.lock().unwrap();
        if master.is_none() {
            return Ok(());
        }
        self.input.close();
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            let job = master.as_ref().and_then(|m| m.process_group_leader());
            hang_up(pid as libc::pid_t, job, &self.master);
        }
        killer.kill().map_err(Error::from)
    }
}

#[cfg(unix)]
fn hang_up(pid: libc::pid_t, foreground: Option<libc::pid_t>, master: &Arc<Mutex<Option<Master>>>) {
    // The shell may be waiting for an interactive job with its own group.
    // Only address this PTY's process groups, never a detached session.
    let signal = move |group: libc::pid_t, how| {
        // SAFETY: query the group leader's session before signaling its group.
        unsafe {
            if group > 1 && group != libc::getpgrp() && libc::getsid(group) == pid {
                libc::killpg(group, how);
            }
        }
    };
    if let Some(group) = foreground.filter(|g| *g != pid) {
        signal(group, libc::SIGHUP);
        signal(group, libc::SIGCONT);
    }
    let console = Arc::downgrade(master);
    let _ = thread::Builder::new()
        .name("terminal-hangup".into())
        .spawn(move || {
            thread::sleep(std::time::Duration::from_millis(500));
            if let Some(console) = console.upgrade()
                && let Some(master) = console.lock().unwrap().as_ref()
            {
                if let Some(group) = master.process_group_leader() {
                    signal(group, libc::SIGKILL);
                }
                signal(pid, libc::SIGKILL);
            }
        });
}

impl Drop for LocalPty {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}
