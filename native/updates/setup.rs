//! A per-process, session-local request for the same exit path as Ctrl+Q.
//! A single signal covers every window, including hidden terminal sessions.
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0},
    System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
    },
};

pub(crate) struct SetupRequest(OwnedHandle);

impl SetupRequest {
    pub fn listen() -> Option<Self> {
        let name: Vec<_> = format!("Local\\Filepace.Upgrade.{}\0", std::process::id())
            .encode_utf16()
            .collect();
        // Auto-reset ensures only one window handles each request.
        let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        // SAFETY: CreateEventW returned an owned non-null kernel handle.
        let event = Self(unsafe { OwnedHandle::from_raw_handle(handle) });
        (!existing).then_some(event)
    }

    pub fn requested(&self) -> bool {
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }
}

/// A successful process launch alone doesn't prove the new app could load
/// the saved workspace. Setup keeps a rollback copy until this notification.
pub(crate) fn notify_ready() {
    if let Some(argument) = std::env::args_os().nth(1)
        && let Some(argument) = argument.to_str()
        && let Some(pid) = argument.strip_prefix("--filepace-update=")
        && let Ok(pid) = pid.parse::<u32>()
    {
        signal_ready(pid);
    }
}

fn signal_ready(pid: u32) {
    let name: Vec<_> = format!("Local\\Filepace.Ready.{pid}\0")
        .encode_utf16()
        .collect();
    // SAFETY: the name is terminated, and only the installer owns the
    // original event. A normal launch never creates a readiness event.
    let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if !handle.is_null() {
        let event = unsafe { OwnedHandle::from_raw_handle(handle) };
        unsafe { SetEvent(event.as_raw_handle()) };
    }
}

/// Keep Filepace alive until setup stages the new binary and requests
/// normal shutdown. A declined Windows security prompt leaves it running.
pub(super) struct Wizard(OwnedHandle);

impl Wizard {
    pub(super) fn open(path: &std::path::Path) -> Result<Self, String> {
        let installed = windows_registry::CURRENT_USER
            .open(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Filepace")
            .and_then(|key| key.get_string("InstallLocation"))
            .ok()
            .and_then(|dir| {
                std::path::Path::new(dir.trim_matches('"'))
                    .join("filepace.exe")
                    .canonicalize()
                    .ok()
            });
        let current = std::env::current_exe().and_then(|path| path.canonicalize());
        if installed.is_none() || installed != current.ok() {
            return Err(
                "当前程序与已注册的安装位置不符。请从开始菜单打开 Filepace 再更新，或手动安装。"
                    .into(),
            );
        }
        Self::launch(path)
    }

    fn launch(path: &std::path::Path) -> Result<Self, String> {
        use windows::{
            Win32::UI::{
                Shell::{
                    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
                },
                WindowsAndMessaging::SW_SHOWNORMAL,
            },
            core::{HSTRING, PCWSTR, w},
        };
        let file = HSTRING::from(path.as_os_str());
        let arguments = HSTRING::from(format!("/UPDATE /PASSIVE={}", std::process::id()));
        let mut request = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(arguments.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // Keep normal Windows security prompts and never launch a second copy
        // on refusal. The file buffer lives through the synchronous call.
        unsafe { ShellExecuteExW(&mut request) }
            .map_err(|e| format!("Windows 未能打开安装程序。{e}"))?;
        if request.hProcess.is_invalid() {
            return Err("无法确认安装程序是否已启动。请先检查任务栏中的安装窗口。".into());
        }
        // SAFETY: SEE_MASK_NOCLOSEPROCESS transfers this process handle to us.
        Ok(Self(unsafe {
            OwnedHandle::from_raw_handle(request.hProcess.0)
        }))
    }

    pub(super) fn finished(&self) -> Option<String> {
        use windows_sys::Win32::{Foundation::WAIT_TIMEOUT, System::Threading::GetExitCodeProcess};
        let process = self.0.as_raw_handle();
        let mut code = 0;
        // SAFETY: the process handle is owned for both non-blocking queries.
        match unsafe { WaitForSingleObject(process, 0) } {
            WAIT_TIMEOUT => None,
            WAIT_OBJECT_0 if unsafe { GetExitCodeProcess(process, &mut code) } != 0 => {
                Some(match code {
                    0 => "安装程序已退出。请重新打开 Filepace 核对版本。".into(),
                    1 => "已取消安装。可以稍后重试。".into(),
                    2 => "文件仍在使用。请先完成文件任务并检查终端退出提示。".into(),
                    3 => "无法核对当前安装位置，未更改任何文件。请尝试手动安装。".into(),
                    4 => "无法准备更新或保留旧版本。请检查安装目录的可用空间和权限。".into(),
                    _ => format!("安装程序提前退出（代码 {code}）。可以重试或打开安装包文件夹。"),
                })
            }
            _ => Some("无法读取安装进度，请检查任务栏中的安装窗口。".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn shell_launch_tracks_process_exit_without_quitting_the_caller() {
        let _apartment = crate::windows_runtime::Apartment::ui().unwrap();
        // The test executable treats setup arguments as filters matching zero tests.
        let wizard = Wizard::launch(&std::env::current_exe().unwrap()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(message) = wizard.finished() {
                assert!(message.contains("核对版本"), "{message}");
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn ready_signal_reaches_only_the_waiting_installer() {
        let pid = std::process::id();
        let name: Vec<_> = format!("Local\\Filepace.Ready.{pid}\0")
            .encode_utf16()
            .collect();
        let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        assert!(!handle.is_null());
        let event = unsafe { OwnedHandle::from_raw_handle(handle) };
        signal_ready(0);
        assert_ne!(
            unsafe { WaitForSingleObject(event.as_raw_handle(), 0) },
            WAIT_OBJECT_0
        );
        signal_ready(pid);
        assert_eq!(
            unsafe { WaitForSingleObject(event.as_raw_handle(), 0) },
            WAIT_OBJECT_0
        );
    }
}
