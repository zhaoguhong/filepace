//! Verify the embedded Authenticode signature and read the publisher from
//! the exact signer chain Windows validated, independent of PowerShell.
use super::{Cancel, Ordering, Package, Path, io_error};
use std::{
    fs::File,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    Security::{
        Cryptography::{
            CERT_NAME_ATTR_TYPE, CertGetNameStringW, szOID_COMMON_NAME, szOID_ORGANIZATION_NAME,
        },
        WinTrust::*,
    },
    Storage::FileSystem::FILE_SHARE_READ,
};

pub(super) fn verify(path: &Path, pkg: &Package, stop: &Cancel) -> Result<(), String> {
    // Deny writes and replacement throughout both checks.
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(io_error)?;
    pkg.check(path)?;
    if stop.load(Ordering::Acquire) {
        return Err("已取消安装".into());
    }
    verify_publisher(path, &file)
}

fn verify_publisher(path: &Path, file: &File) -> Result<(), String> {
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        hFile: file.as_raw_handle(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: All inputs are kept alive until CLOSE, also on failed VERIFY.
    // Only a zero status authenticates a signer. Never inspect untrusted data.
    let (status, google) = unsafe {
        let status = WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, (&raw mut data).cast());
        let google = status == 0 && is_google(data.hWVTStateData);
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, (&raw mut data).cast());
        (status, google)
    };
    if status != 0 {
        return Err(format!(
            "Windows 无法验证安装包签名（0x{status:08X}），已取消安装。"
        ));
    }
    if !google {
        return Err("安装包的签名发布者不是 Google LLC，已取消安装。".into());
    }
    Ok(())
}

// SAFETY: state must be a verified WinTrust state kept open by the caller.
unsafe fn is_google(state: HANDLE) -> bool {
    if state.is_null() {
        return false;
    }
    let data = unsafe { WTHelperProvDataFromStateData(state) };
    if data.is_null() {
        return false;
    }
    let signer = unsafe { WTHelperGetProvSignerFromChain(data, 0, 0, 0) };
    if signer.is_null() {
        return false;
    }
    let Some(leaf) = (unsafe { WTHelperGetProvCertFromChain(signer, 0).as_ref() }) else {
        return false;
    };
    if leaf.pCert.is_null() {
        return false;
    }
    [szOID_COMMON_NAME, szOID_ORGANIZATION_NAME]
        .into_iter()
        .all(|oid| {
            let mut name = [0u16; 64];
            // SAFETY: oid is a static ANSI string. The function counts UTF-16
            // code units including the terminator. Reject empty or truncated names.
            let len = unsafe {
                CertGetNameStringW(
                    leaf.pCert,
                    CERT_NAME_ATTR_TYPE,
                    0,
                    oid.cast(),
                    name.as_mut_ptr(),
                    name.len() as u32,
                )
            } as usize;
            (2..name.len()).contains(&len)
                && name[..len - 1]
                    .iter()
                    .copied()
                    .eq("Google LLC".encode_utf16())
        })
}

#[cfg(test)]
#[test]
fn rejects_untrusted_content_and_non_google_programs() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("示例 app.exe");
    std::fs::write(&path, b"invalid application").unwrap();
    assert!(verify_publisher(&path, &File::open(&path).unwrap()).is_err());
    let cmd = filepace_engine::system_process::system_directory()
        .unwrap()
        .join("cmd.exe");
    assert!(verify_publisher(&cmd, &File::open(&cmd).unwrap()).is_err());
}
