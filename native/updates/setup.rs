//! A per-process, session-local request for the same exit path as Ctrl+Q.
//! A single signal covers every window, including hidden terminal sessions.
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0},
    System::Threading::{CreateEventW, WaitForSingleObject},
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
