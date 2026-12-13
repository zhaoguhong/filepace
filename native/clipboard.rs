//! Publish standard file URLs on macOS and CF_HDROP on Windows. All the
//! windows on the UI thread share a one-use ticket for a local cut. Leave
//! other applications' pasteboards alone, even while a transfer is queued.
use clipboard_rs::{Clipboard, ClipboardContext};
use filepace_engine::{CutSelection, Engine};
use std::{cell::RefCell, path::PathBuf};

#[derive(Default)]
struct Intent {
    revision: Option<u64>,
    cut: Option<CutSelection>,
    dimmed: std::collections::HashSet<PathBuf>,
}

thread_local! {
    static INTENT: RefCell<Intent> = RefCell::default();
}

#[cfg(target_os = "macos")]
pub fn revision() -> u64 {
    objc2_app_kit::NSPasteboard::generalPasteboard().changeCount() as u64
}

#[cfg(windows)]
pub fn revision() -> u64 {
    // SAFETY: This reads the current window station's clipboard sequence.
    unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() as u64 }
}

pub fn has_cut() -> bool {
    INTENT.with_borrow(|i| i.cut.is_some())
}
pub fn expire(stamp: u64) {
    INTENT.with_borrow_mut(|i| {
        if i.revision != Some(stamp) {
            *i = Intent::default()
        }
    });
}
pub fn dimmed(path: &std::path::Path) -> bool {
    INTENT.with_borrow(|i| i.cut.is_some() && i.dimmed.contains(path))
}

impl Intent {
    fn paste(
        &mut self,
        engine: &Engine,
        destination: PathBuf,
        revision: u64,
        paths: Vec<PathBuf>,
        external_move: bool,
    ) -> Result<String, String> {
        if self.revision == Some(revision) {
            let cut = self
                .cut
                .as_ref()
                .ok_or("这次剪切已使用。如需重试，请重新选择并剪切。")?;
            if cut.paths() != paths {
                return Err("剪贴板已变更，请重新剪切".into());
            }
            if paths.iter().any(|p| p.parent() == Some(&destination)) {
                return Err("文件已在该目录中，请选择其他目标文件夹".into());
            }
            // Consume on submission so a second window cannot race the first.
            // A failed or partially completed move requires a fresh selection.
            self.dimmed = Default::default();
            return engine.move_cut(self.cut.take().unwrap(), destination);
        }
        *self = Self::default();
        if external_move {
            if paths.iter().any(|p| p.parent() == Some(&destination)) {
                return Err("文件已在该目录中，请选择其他目标文件夹".into());
            }
            // An Explorer cut or explicit macOS move-paste is one-use.
            // Never move a replacement at the same path on a second paste.
            self.revision = Some(revision);
            engine.move_items(paths, destination)
        } else {
            engine.copy(paths, destination)
        }
    }
}

pub fn copy(paths: &[PathBuf]) -> Result<(), String> {
    publish(paths, false)?;
    INTENT.set(Intent::default());
    Ok(())
}

pub fn cut(selection: CutSelection, expected: u64) -> Result<(), String> {
    if revision() != expected {
        return Err("剪贴板已变更，请重新剪切".into());
    }
    let stamp = publish(selection.paths(), true)?;
    INTENT.set(Intent {
        revision: Some(stamp),
        dimmed: selection.paths().iter().cloned().collect(),
        cut: Some(selection),
    });
    Ok(())
}

fn publish(paths: &[PathBuf], cut: bool) -> Result<u64, String> {
    let files: Vec<_> = paths
        .iter()
        .map(|p| {
            p.to_str()
                .map(String::from)
                .ok_or_else(|| "剪贴板不支持该文件名的编码".to_string())
        })
        .collect::<Result<_, _>>()?;
    let clipboard = ClipboardContext::new().map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    {
        let _ = cut; // Finder does not publish a cut operation.
        clipboard
            .set_files(files.clone())
            .map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    {
        use clipboard_rs::ClipboardContent;
        let mut data = vec![
            ClipboardContent::Files(files.clone()),
            ClipboardContent::Other(
                "Preferred DropEffect".into(),
                (if cut { 2u32 } else { 1u32 }).to_le_bytes().to_vec(),
            ),
        ];
        if cut {
            data.push(ClipboardContent::Other("Filepace.Cut".into(), vec![1]));
        }
        clipboard.set(data).map_err(|e| e.to_string())?;
    }
    let stamp = revision();
    if clipboard.get_files().map_err(|e| e.to_string())? != files || stamp != revision() {
        return Err("部分文件无法复制到剪贴板，请重新选择".into());
    }
    Ok(stamp)
}

pub fn paste(engine: &Engine, destination: PathBuf, force_move: bool) -> Result<String, String> {
    let clipboard = ClipboardContext::new().map_err(|e| e.to_string())?;
    let stamp = revision();
    let files = clipboard.get_files().map_err(|_| "剪贴板中没有文件")?;
    if files.is_empty() {
        return Err("剪贴板中没有文件".into());
    }
    #[cfg(target_os = "macos")]
    let external_move = force_move;
    #[cfg(windows)]
    let external_move = {
        debug_assert!(!force_move);
        if stamp == 0 {
            return Err("无法确认剪贴板状态，请重试".into());
        }
        if clipboard.get_buffer("Filepace.Cut").is_ok()
            && !INTENT.with_borrow(|intent| intent.revision == Some(stamp))
        {
            return Err("剪切来自之前的会话，请重新选择并剪切".into());
        }
        clipboard
            .get_buffer("Preferred DropEffect")
            .is_ok_and(|v| v.get(..4) == Some(&2u32.to_le_bytes()))
    };
    if stamp != revision() {
        return Err("粘贴期间剪贴板已变更，请重试".into());
    }
    let paths = files.into_iter().map(PathBuf::from).collect();
    INTENT.with_borrow_mut(|intent| intent.paste(engine, destination, stamp, paths, external_move))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    #[test]
    fn repeated_paste_cannot_take_the_replacement_even_in_another_window() {
        for external in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path();
            let engine = Engine::new(dir.join("profile")).unwrap();
            let second = engine.clone();
            let file = dir.join("报价单.txt");
            let a = dir.join("A");
            let b = dir.join("B");
            fs::create_dir(&a).unwrap();
            fs::create_dir(&b).unwrap();
            fs::write(&file, b"first").unwrap();
            let paths = vec![file.clone()];
            let mut intent = if external {
                Intent::default()
            } else {
                Intent {
                    revision: Some(4),
                    dimmed: Default::default(),
                    cut: Some(CutSelection::capture(paths.clone(), &false.into()).unwrap()),
                }
            };
            let wait = || {
                let start = Instant::now();
                while engine.has_active() {
                    assert!(start.elapsed() < Duration::from_secs(5));
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            intent
                .paste(&engine, a.clone(), 4, paths.clone(), external)
                .unwrap();
            assert!(
                intent
                    .paste(&second, b.clone(), 4, paths.clone(), external)
                    .is_err()
            );
            wait();
            assert!(!file.exists());
            fs::write(&file, b"second").unwrap();
            assert!(
                intent
                    .paste(&second, b.clone(), 4, paths.clone(), external)
                    .is_err()
            );
            assert!(!b.join("报价单.txt").exists());
            assert_eq!(fs::read(a.join("报价单.txt")).unwrap(), b"first");
            assert_eq!(fs::read(&file).unwrap(), b"second");
            // A later ordinary copy of the very same pathname stays a copy.
            intent.paste(&second, b.clone(), 5, paths, false).unwrap();
            wait();
            assert_eq!(fs::read(&file).unwrap(), b"second");
            assert_eq!(fs::read(b.join("报价单.txt")).unwrap(), b"second");
        }
    }
}
