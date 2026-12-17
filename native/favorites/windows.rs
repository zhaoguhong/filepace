//! Explorer Quick Access mixes pins, frequent folders and recent documents.
//! Ask the Shell for its pin flag instead of guessing from localized menu text.
use super::{Location, VolumeSpace};
use crate::profile::Favorite;
use filepace_engine::system_process;
use std::{
    path::{Component, Path, Prefix},
    process::Command,
    time::Duration,
};

pub(super) fn locations() -> Result<Vec<Location>, String> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        return Err("无法读取系统驱动器".into());
    }
    let mut rows: Vec<_> = crate::cloud::locations()
        .into_iter()
        .map(Location::Cloud)
        .collect();
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let drive = char::from(b'A' + i);
        let path = format!("{drive}:\\");
        let (label, space) = drive_info(&path);
        let name = label.map_or_else(
            || format!("{drive}:"),
            |label| format!("{label} ({drive}:)"),
        );
        rows.push(Location::Volume {
            folder: Favorite {
                name,
                path: path.into(),
            },
            space,
        });
    }
    Ok(rows)
}

fn drive_info(path: &str) -> (Option<String>, Option<VolumeSpace>) {
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW},
        System::{
            Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode},
            WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
        },
    };
    let root = path.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut label = [0u16; 261];
    let (mut total, mut free, mut previous) = (0, 0, 0);
    // SAFETY: root is terminated and each output buffer lives through its call.
    // Avoid reconnecting mapped drives and suppress system prompts for empty slots.
    let (named, known) = unsafe {
        if !matches!(
            GetDriveTypeW(root.as_ptr()),
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK
        ) || SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut previous) == 0
        {
            return (None, None);
        }
        let known = GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, null_mut()) != 0;
        let named = known
            && GetVolumeInformationW(
                root.as_ptr(),
                label.as_mut_ptr(),
                label.len() as u32,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                0,
            ) != 0;
        SetThreadErrorMode(previous, null_mut());
        (named, known)
    };
    let name = named
        .then(|| {
            String::from_utf16_lossy(
                &label[..label.iter().position(|c| *c == 0).unwrap_or(label.len())],
            )
        })
        .filter(|name| !name.trim().is_empty());
    (
        name,
        if known {
            VolumeSpace::new(total, free)
        } else {
            None
        },
    )
}

// Isolate Shell calls in a bounded STA process. An offline share can block a
// COM call indefinitely. Only the two explicit write modes may invoke a verb.
const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false, $true)
$shell = New-Object -ComObject Shell.Application
function Get-Pins {
    $folder = $shell.NameSpace('shell:::{679F85CB-0220-4080-B29B-5540CC05AAB6}')
    $items = $folder.Items()
    if ($null -eq $items -or $null -eq $items.Count) { throw 'No Quick Access' }
    for ($i = 0; $i -lt $items.Count; $i++) {
        $item = $items.Item($i)
        if ($null -eq $item) { throw 'Incomplete Quick Access' }
        if (!$item.IsFileSystem -or !$item.IsFolder) { continue }
        # Explorer also exposes recent ZIP files as Shell folders.
        $attributes = $item.ExtendedProperty('System.FileAttributes')
        if ($attributes -and !($attributes -band [IO.FileAttributes]::Directory)) { continue }
        $pin = $item.ExtendedProperty('System.Home.IsPinned')
        if ($pin -isnot [bool]) { throw 'Pin state unavailable' }
        if ($pin) { $item }
    }
}
$mode = $env:FILEPACE_PIN_MODE
if ($mode -eq 'read') {
    $rows = @(foreach ($item in Get-Pins) {
        @{name = [string]$item.Name; path = [string]$item.Path}
    })
    [Console]::Write((ConvertTo-Json -InputObject $rows -Compress))
    exit 0
}
if ($mode -notin 'pin','unpin') { throw 'Invalid mode' }
$target = $env:FILEPACE_PIN_TARGET
function Same-Path($item) {
    [string]::Equals($item.Path.TrimEnd('\'), $target.TrimEnd('\'), [StringComparison]::OrdinalIgnoreCase)
}
function Find-Pin {
    foreach ($item in Get-Pins) {
        if (Same-Path $item) { return $item }
    }
}
$wantPin = $mode -eq 'pin'
$current = Find-Pin
if (($null -ne $current) -ne $wantPin) {
    if ($wantPin) {
        if (![IO.Directory]::Exists($target)) { throw 'Folder unavailable' }
        $item = $shell.NameSpace($target).Self
        if (!$item.IsFileSystem -or !$item.IsFolder -or !(Same-Path $item)) { throw 'Different folder' }
        $item.InvokeVerb('pintohome')
    } else {
        $current.InvokeVerb('unpinfromhome')
    }
    for ($n = 0; $n -lt 12; $n++) {
        Start-Sleep -Milliseconds 100
        if (($null -ne (Find-Pin)) -eq $wantPin) { break }
    }
    if ($n -eq 12) { throw 'Change not confirmed' }
}
[Console]::Write('ok')
"#;

// Explorer represents DOS and UNC paths without the extended-length prefix.
// Reject device names, parent traversals and alternate streams before COM.
fn shell_path(path: &Path) -> Option<String> {
    let mut parts = path.components();
    let Component::Prefix(prefix) = parts.next()? else {
        return None;
    };
    let text = path.to_str()?.replace('/', "\\");
    if !path.is_absolute()
        || text.contains('\0')
        || parts.any(|part| {
            matches!(part, Component::CurDir | Component::ParentDir)
                || matches!(part, Component::Normal(n) if n.to_string_lossy().contains(':'))
        })
    {
        return None;
    }
    match prefix.kind() {
        Prefix::Disk(_) | Prefix::UNC(_, _) => Some(text),
        Prefix::VerbatimDisk(_) => Some(text.strip_prefix(r"\\?\")?.to_owned()),
        Prefix::VerbatimUNC(_, _) => Some(format!(r"\\{}", text.strip_prefix(r"\\?\UNC\")?)),
        _ => None,
    }
}

fn command(change: Option<(&Path, bool)>) -> Result<Command, String> {
    let system = system_process::system_directory().ok_or("找不到 Windows 系统目录")?;
    let (mode, target) = match change {
        None => ("read", String::new()),
        Some((path, pin)) => (
            if pin { "pin" } else { "unpin" },
            shell_path(path).ok_or("快速访问仅支持文件夹路径")?,
        ),
    };
    let mut cmd = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    cmd.current_dir(system)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-Command",
            SCRIPT,
        ])
        .env("FILEPACE_PIN_MODE", mode)
        .env("FILEPACE_PIN_TARGET", target);
    Ok(cmd)
}

fn run(change: Option<(&Path, bool)>) -> Result<Vec<u8>, String> {
    let output = system_process::run(command(change)?, || false, Some(Duration::from_secs(8)))
        .map_err(|e| format!("无法访问资源管理器的「快速访问」。{e}"))?;
    if !output.status.success() {
        return Err("资源管理器未能确认「快速访问」的固定状态".into());
    }
    Ok(output.stdout)
}

fn decode(bytes: &[u8]) -> Result<Vec<Favorite>, String> {
    let mut pins: Vec<Favorite> =
        serde_json::from_slice(bytes).map_err(|_| "「快速访问」返回的列表不完整")?;
    for pin in &mut pins {
        pin.path = shell_path(&pin.path)
            .ok_or("「快速访问」返回的路径无效")?
            .into();
        if pin.name.trim().is_empty() {
            pin.name = pin
                .path
                .file_name()
                .unwrap_or(pin.path.as_os_str())
                .to_string_lossy()
                .into_owned();
        }
    }
    Ok(pins)
}

pub(super) fn read() -> Result<Vec<Favorite>, String> {
    decode(&run(None)?)
}

pub(super) fn set(path: &Path, pinned: bool) -> Result<(), String> {
    if run(Some((path, pinned)))? != b"ok" {
        return Err("无法确认「快速访问」是否已更新".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_paths_are_data_and_read_mode_overrides_inherited_settings() {
        let target = r"D:\O'Brien & $(test) [照片]";
        let pin = command(Some((Path::new(target), true))).unwrap();
        assert!(
            pin.get_args()
                .all(|arg| !arg.to_string_lossy().contains(target))
        );
        assert!(
            pin.get_envs()
                .any(|(k, v)| k == "FILEPACE_PIN_TARGET" && v.is_some_and(|s| s == target))
        );
        assert!(
            command(None)
                .unwrap()
                .get_envs()
                .any(|(k, v)| k == "FILEPACE_PIN_MODE" && v.is_some_and(|s| s == "read"))
        );
        for unsafe_path in [
            r"C:relative",
            r"\\.\PhysicalDrive0",
            r"C:\dir:stream",
            r"C:\folder\..",
        ] {
            assert!(command(Some((Path::new(unsafe_path), false))).is_err());
        }
    }

    #[test]
    fn only_complete_pins_survive_the_process_boundary() {
        let data = r#"[
            {"name":"照片","path":"C:\\Pictures"},
            {"name":"","path":"\\\\?\\UNC\\host\\share\\资料"}
        ]"#;
        let pins = decode(data.as_bytes()).unwrap();
        assert_eq!(pins[0].name, "照片");
        assert_eq!(pins[1].path, Path::new(r"\\host\share\资料"));
        assert_eq!(pins[1].name, "资料");
        assert!(decode(b"[]").unwrap().is_empty());
        assert!(decode(b"").is_err());
        assert!(
            decode(br#"[{"name":"one","path":"D:\\one"},{"name":"bad","path":"::"}]"#).is_err()
        );
    }
}
