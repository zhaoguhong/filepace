//! Own the process tree even if an npm shim or another launcher exits before
//! its worker. Never use the lifetime of a stdio pipe as a process boundary.
use super::Cancel;
use std::{
    io,
    process::{Child, Command},
    sync::atomic::Ordering,
};

#[cfg(windows)]
use std::os::windows::io::OwnedHandle;
#[cfg(unix)]
use std::sync::{Arc, Mutex};

#[cfg(unix)]
static GROUPS: Mutex<Vec<(Cancel, libc::pid_t)>> = Mutex::new(Vec::new());

pub(super) struct Process {
    pub(super) child: Child,
    #[cfg(windows)]
    job: Option<OwnedHandle>,
}

pub(super) fn cancel(stop: &Cancel) {
    stop.store(true, Ordering::Release);
    #[cfg(unix)]
    {
        // The application can exit immediately after its last window closes.
        // Do not depend on the transport worker polling the flag in time.
        let groups = GROUPS.lock().unwrap_or_else(|err| err.into_inner());
        for (token, group) in groups.iter() {
            if Arc::ptr_eq(stop, token) {
                // SAFETY: the group leader cannot be reaped while registered.
                unsafe { libc::killpg(*group, libc::SIGKILL) };
            }
        }
    }
}

impl Process {
    #[cfg(unix)]
    pub(super) fn spawn(command: &mut Command, stop: &Cancel) -> io::Result<Self> {
        use std::os::unix::process::CommandExt;
        let mut groups = GROUPS.lock().unwrap_or_else(|err| err.into_inner());
        if stop.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let child = command.process_group(0).spawn()?;
        groups.push((stop.clone(), child.id() as libc::pid_t));
        Ok(Self { child })
    }

    #[cfg(windows)]
    pub(super) fn spawn(command: &mut Command, stop: &Cancel) -> io::Result<Self> {
        use std::os::windows::{
            io::{AsRawHandle, FromRawHandle},
            process::{ChildExt, CommandExt},
        };
        use windows_sys::Win32::System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
            Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread},
        };
        // SAFETY: null attributes create a private non-inheritable handle.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateJobObjectW returned a new, uniquely owned handle.
        let job = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the handle and correctly sized limits structure remain live.
        if unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }

        // A wrapper must not launch its real process before assignment. From
        // here on Drop also kills a suspended child if either operation fails.
        let child = command
            .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED)
            .spawn()?;
        let process = Self {
            child,
            job: Some(job),
        };
        // SAFETY: process holds both handles until after assignment and resume.
        if unsafe { AssignProcessToJobObject(raw, process.child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if stop.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        // SAFETY: only the suspended primary thread of our own child is resumed.
        match unsafe { ResumeThread(process.child.main_thread_handle().as_raw_handle()) } {
            1 => Ok(process),
            u32::MAX => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other("助手启动线程状态异常")),
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let group = self.child.id() as libc::pid_t;
            // Never try_wait before signalling. Keeping the leader unreaped
            // reserves its PID even if it exited before its descendants.
            // SAFETY: spawn created this dedicated process group.
            if unsafe { libc::killpg(group, libc::SIGTERM) } == 0 {
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            let mut groups = GROUPS.lock().unwrap_or_else(|err| err.into_inner());
            // SAFETY: registration and final signalling precede wait/reuse.
            unsafe { libc::killpg(group, libc::SIGKILL) };
            groups.retain(|(_, id)| *id != group);
        }
        #[cfg(windows)]
        drop(self.job.take());
        // Also handles an assignment failure before the job owned the child.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        process::Stdio,
        sync::mpsc,
        thread,
        time::Duration,
    };

    #[test]
    fn cleanup_reaches_a_descendant_after_the_launcher_exits() {
        // Re-execute only this test as the shim and its worker. No installed
        // assistant or shell is used. The worker inherits the shim's stdout.
        const ROLE: &str = "FILEPACE_TEST_PROCESS_TREE_ROLE";
        let role = std::env::var(ROLE).unwrap_or_default();
        if role == "worker" {
            #[cfg(unix)]
            // SAFETY: only the disposable worker ignores graceful termination.
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_IGN)
            };
            thread::sleep(Duration::from_millis(100));
            io::stdout().write_all(b"worker-ready\n").unwrap();
            thread::sleep(Duration::from_secs(10));
            return;
        }
        let module = module_path!().split_once("::").unwrap().1;
        let test = format!("{module}::cleanup_reaches_a_descendant_after_the_launcher_exits");
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", &test, "--nocapture"])
            .stdin(Stdio::null());
        if role == "shim" {
            command.env(ROLE, "worker").spawn().map(drop).unwrap();
            return;
        }
        let stop = Cancel::default();
        command.env(ROLE, "shim").stdout(Stdio::piped());
        let mut process = Process::spawn(&mut command, &stop).unwrap();
        let mut pipe = BufReader::new(process.child.stdout.take().unwrap());
        let (tx, rx) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut line = String::new();
            while pipe.read_line(&mut line).unwrap() != 0 {
                if line.contains("worker-ready") {
                    tx.send(()).unwrap();
                    break;
                }
                line.clear();
            }
            let mut tail = Vec::new();
            pipe.read_to_end(&mut tail).unwrap();
            tx.send(()).unwrap();
        });
        rx.recv_timeout(Duration::from_secs(4))
            .expect("worker did not start");
        drop(process);
        rx.recv_timeout(Duration::from_secs(3))
            .expect("descendant still holds the pipe");
        reader.join().unwrap();
        #[cfg(unix)]
        assert!(
            !GROUPS
                .lock()
                .unwrap()
                .iter()
                .any(|(token, _)| Arc::ptr_eq(token, &stop))
        );
    }
}
