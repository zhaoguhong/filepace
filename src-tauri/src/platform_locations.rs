use std::process::Command;
#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use std::ffi::{CStr, CString};
    unsafe extern "C" {
        fn fp_volume(path: *const libc::c_char, ejectable: *mut bool) -> *mut libc::c_char;
        fn fp_computer() -> *mut libc::c_char;
        fn fp_tag_catalog() -> *mut libc::c_char;
    }
    fn take(ptr: *mut libc::c_char) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        let value = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe {
            libc::free(ptr.cast());
        }
        Some(value)
    }
    pub fn volume(path: &str) -> (Option<String>, bool) {
        let mut eject = false;
        let name = CString::new(path)
            .ok()
            .and_then(|path| take(unsafe { fp_volume(path.as_ptr(), &mut eject) }));
        (name, eject)
    }
    pub fn computer() -> Option<String> {
        take(unsafe { fp_computer() })
    }
    pub fn catalog() -> std::collections::BTreeMap<String, u8> {
        take(unsafe { fp_tag_catalog() })
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }
}

#[tauri::command]
pub fn computer_name() -> String {
    #[cfg(target_os = "macos")]
    return mac::computer().unwrap_or_else(|| "本机".into());
    #[cfg(not(target_os = "macos"))]
    return "此电脑".into();
}

#[tauri::command]
pub async fn open_network() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let command = (
        "/usr/bin/open",
        "/System/Library/CoreServices/Finder.app/Contents/Applications/Network.app",
    );
    #[cfg(windows)]
    let command = (
        crate::system_process::system_directory()
            .and_then(|dir| dir.parent().map(|p| p.join("explorer.exe")))
            .ok_or("无法定位 Windows 资源管理器")?,
        "shell:NetworkPlacesFolder",
    );
    #[cfg(not(any(target_os = "macos", windows)))]
    return Err("当前系统不支持网络浏览".into());
    #[cfg(any(target_os = "macos", windows))]
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "macos")]
        {
            let result = Command::new(command.0)
                .arg(command.1)
                .output()
                .map_err(|e| e.to_string())?;
            if !result.status.success() {
                return Err(String::from_utf8_lossy(&result.stderr).into());
            }
            Ok(())
        }
        #[cfg(windows)]
        {
            Command::new(command.0)
                .arg(command.1)
                .spawn()
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}
