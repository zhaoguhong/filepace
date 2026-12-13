//! Native single-item actions; one cancellable, read-only summary for a batch.
use super::*;
use std::collections::HashSet;

pub(super) const INFO: &str = if cfg!(windows) {
    "属性"
} else {
    "显示简介"
};

#[cfg(target_os = "macos")]
pub(super) fn native(path: &Path, open_with: bool) -> Result<(), String> {
    // Pass the path as argv. Filenames must never become AppleScript source.
    let script = if open_with {
        r#"on run argv
            set theFile to POSIX file (item 1 of argv) as alias
            try
                set chosen to choose application with prompt "选择打开此文件的应用" as alias
            on error number -128
                return
            end try
            do shell script "/usr/bin/open -a " & quoted form of (POSIX path of chosen) & " " & quoted form of (POSIX path of theFile)
        end run"#
    } else {
        r#"on run argv
            set theFile to POSIX file (item 1 of argv) as alias
            tell application "Finder"
                open information window of theFile
                activate
            end tell
        end run"#
    };
    let output = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr);
        if err.contains("-1743") {
            Err("请在系统设置 → 隐私与安全性 → 自动化中允许 Filepace 控制访达".into())
        } else {
            Err(format!("无法打开系统窗口。{}", err.trim()))
        }
    }
}

#[cfg(windows)]
pub(super) fn native(path: &Path, open_with: bool) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            UI::Shell::{
                OAIF_EXEC, OPENASINFO, SHOP_FILEPATH, SHObjectProperties, SHOpenWithDialog,
            },
        },
        core::PCWSTR,
    };
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // Use a dedicated STA. The path buffer and COM apartment outlive the dialog.
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let file = PCWSTR(path.as_ptr());
        let result = if open_with {
            let info = OPENASINFO {
                pcszFile: file,
                pcszClass: PCWSTR::null(),
                oaifInFlags: OAIF_EXEC,
            };
            match SHOpenWithDialog(None, &info) {
                Err(e) if e.code().0 as u32 == 0x800704c7 => Ok(()),
                r => r.map_err(|e| e.to_string()),
            }
        } else if SHObjectProperties(None, SHOP_FILEPATH, file, PCWSTR::null()).as_bool() {
            Ok(())
        } else {
            Err("无法打开系统属性".to_string())
        };
        CoUninitialize();
        result
    })
    .join()
    .map_err(|_| "系统窗口初始化失败".to_string())?
}

pub(super) struct Summary {
    total: usize,
    files: usize,
    folders: usize,
    pub(super) bytes: u64,
    location: String,
    skipped: usize,
}

impl Summary {
    pub(super) fn render(&self, cx: &App) -> gpui::Div {
        let p = colors(cx);
        let pair = |label: &'static str, value: String| {
            row()
                .gap_3()
                .child(
                    div()
                        .w(px(64.))
                        .flex_shrink_0()
                        .text_color(p.muted)
                        .child(label),
                )
                .child(div().min_w_0().flex_1().child(value))
        };
        let full = self.location.clone();
        col()
            .p_4()
            .gap_3()
            .child(
                row().gap_3().child(icon("files", 26., p.accent)).child(
                    col()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(format!("已选择 {} 项", self.total)),
                        )
                        .child(div().text_xs().text_color(p.muted).child(format!(
                            "{} 个文件　·　{} 个文件夹",
                            self.files, self.folders
                        ))),
                ),
            )
            .child(div().h(px(1.)).bg(p.line))
            .child(pair(
                "总大小",
                if self.bytes < 1024 {
                    format!("{} 字节", self.bytes)
                } else {
                    format!("{}（{} 字节）", display_size(self.bytes), self.bytes)
                },
            ))
            .child(
                row()
                    .gap_3()
                    .child(
                        div()
                            .w(px(64.))
                            .flex_shrink_0()
                            .text_color(p.muted)
                            .child("所在位置"),
                    )
                    .child(
                        div()
                            .id("summary-location")
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_ellipsis_middle()
                            .child(self.location.clone())
                            .tooltip(move |w, cx| {
                                gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                            }),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.muted)
                    .child("大小包括子目录中的文件，不跟随符号链接。"),
            )
            .when(self.skipped > 0, |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(p.danger)
                        .child(format!("有 {} 项无法读取，大小统计不完整。", self.skipped)),
                )
            })
    }
}

pub(super) fn summary(paths: Vec<PathBuf>, cancel: &Cancel) -> Result<Summary, String> {
    let parents: HashSet<_> = paths.iter().filter_map(|p| p.parent()).collect();
    let location = if parents.len() == 1 {
        parents.iter().next().unwrap().display().to_string()
    } else {
        format!("{} 个位置", parents.len())
    };
    let mut folders = 0;
    let mut files = 0;
    let mut bytes = 0u64;
    let mut skipped = 0;
    let selected: HashSet<_> = paths.iter().map(PathBuf::as_path).collect();
    for path in &paths {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() && !m.is_symlink() => folders += 1,
            Ok(_) => files += 1,
            Err(_) => {
                skipped += 1;
                continue;
            }
        }
        if path.ancestors().skip(1).any(|p| selected.contains(p)) {
            continue;
        }
        for item in walkdir::WalkDir::new(path)
            .follow_root_links(false)
            .follow_links(false)
        {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消".into());
            }
            match item.and_then(|e| e.metadata()) {
                Ok(m) if !m.is_dir() => bytes = bytes.saturating_add(m.len()),
                Ok(_) => (),
                Err(_) => skipped += 1,
            }
        }
    }
    Ok(Summary {
        total: paths.len(),
        files,
        folders,
        bytes,
        location,
        skipped,
    })
}
