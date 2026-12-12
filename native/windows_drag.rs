//! Promote an in-window drag to an OLE file drop, on GPUI's OLE-initialized STA.
//! The source only publishes paths. Only the receiving Filepace window can ask
//! the task engine to move anything, even if a target reports a move to OLE.

use std::{cell::RefCell, io::Write, mem::size_of, path::PathBuf, ptr};
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC,
            E_NOTIMPL, E_OUTOFMEMORY, GlobalFree, HWND, OLE_E_ADVISENOTSUPPORTED, S_OK,
        },
        System::{
            Com::{
                DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject,
                IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0,
                TYMED_HGLOBAL,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DoDragDrop, IDropSource, IDropSource_Impl,
            },
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, GetCapture, ReleaseCapture, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
            },
            Shell::{DROPFILES, SHCreateStdEnumFmtEtc},
            WindowsAndMessaging::{GetSystemMetrics, KillTimer, SM_SWAPBUTTON, SetTimer},
        },
    },
    core::{BOOL, HRESULT, Ref, Result as WinResult, implement},
};

struct Pending {
    timer: usize,
    owner: HWND,
    paths: Vec<PathBuf>,
    data: IDataObject,
}

thread_local! {
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
    static SOURCE: RefCell<Option<Vec<PathBuf>>> = const { RefCell::new(None) };
}

/// Call from on_drag_move, followed immediately by cx.stop_active_drag(window)
/// on success. DoDragDrop pumps messages, including our own IDropTarget calls.
/// A thread timer lets GPUI first return its App borrow and put the temporarily
/// removed input callback back. No GPUI handle or RefCell borrow crosses OLE.
pub fn start(paths: &[PathBuf]) -> Result<(), String> {
    if PENDING.with_borrow(Option::is_some) || SOURCE.with_borrow(Option::is_some) {
        return Err("已有文件拖放进行中".into());
    }
    let data = FileList::new(paths)?;
    // SAFETY: GPUI calls SetCapture on mouse down. A timer with no HWND is
    // dispatched on the caller's thread, with its own system-assigned ID.
    let owner = unsafe { GetCapture() };
    if owner.is_invalid() {
        return Err("拖放已失去鼠标捕获".into());
    }
    let timer = unsafe { SetTimer(None, 0, 1, Some(begin)) };
    if timer == 0 {
        return Err("无法启动系统拖放".into());
    }
    PENDING.set(Some(Pending {
        timer,
        owner,
        paths: paths.to_vec(),
        data: data.into(),
    }));
    Ok(())
}

/// Escape can arrive between the GPUI handoff and the first OLE callback.
/// Leave GPUI's capture intact so it still sees the matching button-up.
pub fn cancel_pending() -> bool {
    let Some(pending) = PENDING.take() else {
        return false;
    };
    // SAFETY: Thread-local storage owns this thread's timer ID.
    let _ = unsafe { KillTimer(None, pending.timer) };
    true
}

/// External drops default to copy. Never infer provenance from paths retained
/// after a drop, cancellation, or failure.
pub fn is_source(paths: &[PathBuf]) -> bool {
    SOURCE.with_borrow(|active| {
        active.as_ref().is_some_and(|items| {
            items
                .iter()
                .map(|p| p.as_os_str())
                .eq(paths.iter().map(|p| p.as_os_str()))
        })
    })
}

unsafe extern "system" fn begin(_: HWND, _: u32, id: usize, _: u32) {
    let Some(pending) = PENDING.with_borrow_mut(|slot| slot.take_if(|pending| pending.timer == id))
    else {
        return;
    };
    // SAFETY: Only the original UI thread can dispatch this timer. Do not
    // release a different window's capture, or promote an already-ended drag.
    unsafe {
        let _ = KillTimer(None, id);
        if GetCapture() != pending.owner {
            return;
        }
        let primary = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        if ReleaseCapture().is_err()
            || GetAsyncKeyState(primary.0.into()) >= 0
            || GetAsyncKeyState(VK_ESCAPE.0.into()) < 0
        {
            return;
        }
        let source: IDropSource = DropSource.into();
        SOURCE.set(Some(pending.paths));
        let mut ignored = DROPEFFECT::default();
        let result = DoDragDrop(&pending.data, &source, DROPEFFECT_COPY, &mut ignored);
        SOURCE.set(None);
        if let Err(error) = result.ok() {
            let _ = writeln!(std::io::stderr(), "系统拖放失败：{error}");
        }
    }
}

#[implement(IDropSource)]
struct DropSource;

#[allow(non_snake_case)]
impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.contains(MK_LBUTTON) {
            S_OK
        } else {
            DRAGDROP_S_DROP
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

// Offer only a read-only CF_HDROP. This also avoids asking the shell to
// resolve every path (possibly a network path) on the UI thread.
#[implement(IDataObject)]
struct FileList(Vec<u16>);

impl FileList {
    fn new(paths: &[PathBuf]) -> Result<Self, String> {
        if paths.is_empty() {
            return Err("没有可拖放的文件".into());
        }
        let mut names = Vec::new();
        for path in paths {
            // GPUI decodes HDROP via String::from_utf16. Reject a path it
            // would silently skip so a multi-file drop cannot become partial.
            let name = path
                .to_str()
                .filter(|s| path.is_absolute() && !s.contains('\0'))
                .ok_or("无法拖放无效的文件路径")?;
            names.extend(name.encode_utf16());
            names.push(0);
        }
        names.push(0);
        Ok(Self(names))
    }
}

fn file_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

#[allow(non_snake_case)]
impl IDataObject_Impl for FileList_Impl {
    fn QueryGetData(&self, requested: *const FORMATETC) -> HRESULT {
        // SAFETY: The COM caller supplies a FORMATETC for the duration of this call.
        let expected = file_format();
        if unsafe { requested.as_ref() }.is_some_and(|f| {
            f.cfFormat == expected.cfFormat
                && f.dwAspect == expected.dwAspect
                && f.lindex == expected.lindex
                && f.tymed & expected.tymed != 0
        }) {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetData(&self, requested: *const FORMATETC) -> WinResult<STGMEDIUM> {
        self.QueryGetData(requested).ok()?;
        let header = DROPFILES {
            pFiles: size_of::<DROPFILES>() as u32,
            fWide: true.into(),
            ..Default::default()
        };
        let bytes = size_of::<DROPFILES>() + size_of_val(self.0.as_slice());
        // SAFETY: Each caller receives its own movable block with the packed
        // header immediately followed by a double-NUL-terminated UTF-16 list.
        // On success the recipient owns it via ReleaseStgMedium.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes)?;
            let base = GlobalLock(memory).cast::<DROPFILES>();
            if base.is_null() {
                let _ = GlobalFree(Some(memory));
                return Err(E_OUTOFMEMORY.into());
            }
            base.write(header);
            ptr::copy_nonoverlapping(self.0.as_ptr(), base.add(1).cast(), self.0.len());
            // A zero return is also the successful final unlock.
            let _ = GlobalUnlock(memory);
            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: memory },
                ..Default::default()
            })
        }
    }

    fn EnumFormatEtc(&self, direction: u32) -> WinResult<IEnumFORMATETC> {
        if direction != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        // SAFETY: The helper copies the list; our format has no target device.
        unsafe { SHCreateStdEnumFmtEtc(&[file_format()]) }
    }

    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> WinResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> WinResult<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        // SAFETY: COM requires ptd to be null even when not implemented.
        if !out.is_null() {
            unsafe { (*out).ptd = ptr::null_mut() };
        }
        E_NOTIMPL
    }

    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> WinResult<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn DUnadvise(&self, _: u32) -> WinResult<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn EnumDAdvise(&self) -> WinResult<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        System::{Ole::ReleaseStgMedium, SystemServices::MK_CONTROL},
        UI::Shell::{DragQueryFileW, HDROP},
    };

    #[test]
    fn escape_wins_even_when_releasing_the_button() {
        let source: IDropSource = DropSource.into();
        // SAFETY: Call our local COM implementation with simple value arguments.
        unsafe {
            assert_eq!(
                source.QueryContinueDrag(false, MK_LBUTTON | MK_CONTROL),
                S_OK
            );
            assert_eq!(source.QueryContinueDrag(false, MK_CONTROL), DRAGDROP_S_DROP);
            assert_eq!(
                source.QueryContinueDrag(true, MK_LBUTTON),
                DRAGDROP_S_CANCEL
            );
            assert_eq!(
                source.QueryContinueDrag(true, MK_CONTROL),
                DRAGDROP_S_CANCEL
            );
        }
    }

    #[test]
    fn readonly_hdrop_round_trips_multiple_unicode_paths() {
        let paths = [
            PathBuf::from(r"C:\文件\示例 🏕.txt"),
            PathBuf::from(r"\\server\share\folder"),
        ];
        let data: IDataObject = FileList::new(&paths).unwrap().into();
        let format = file_format();
        // SAFETY: The receiver uses the same Win32 APIs as GPUI and releases
        // each independently returned medium after the last use of its HDROP.
        unsafe {
            assert_eq!(data.QueryGetData(&format), S_OK);
            assert_eq!(data.QueryGetData(&FORMATETC::default()), DV_E_FORMATETC);
            for _ in 0..2 {
                let mut medium = data.GetData(&format).unwrap();
                assert!(data.SetData(&format, &medium, false).is_err());
                let drop = HDROP(medium.u.hGlobal.0);
                assert_eq!(DragQueryFileW(drop, u32::MAX, None), 2);
                for (i, expected) in paths.iter().enumerate() {
                    let mut name = [0; 256];
                    let n = DragQueryFileW(drop, i as u32, Some(&mut name)) as usize;
                    assert_eq!(
                        PathBuf::from(String::from_utf16(&name[..n]).unwrap()),
                        *expected
                    );
                }
                ReleaseStgMedium(&mut medium);
            }
        }
    }

    #[test]
    fn reject_ambiguous_paths_and_partial_matches() {
        let paths = [PathBuf::from(r"C:\a"), PathBuf::from(r"C:\b")];
        assert!(FileList::new(&[]).is_err());
        assert!(FileList::new(&[PathBuf::from("relative")]).is_err());
        assert!(FileList::new(&[PathBuf::from("C:\\a\0b")]).is_err());
        assert!(!is_source(&paths));
        SOURCE.set(Some(paths.to_vec()));
        assert!(is_source(&paths));
        assert!(!is_source(&paths[..1]));
        assert!(!is_source(&[paths[1].clone(), paths[0].clone()]));
        SOURCE.set(None);
        assert!(!is_source(&paths));
    }
}
