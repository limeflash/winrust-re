//! Shell integration through COM (windows crate): file operations, context menu, drag and drop.

use std::{ffi::c_void, path::PathBuf};
use windows::{core::*, Win32::{Foundation::*, System::{Com::*, DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW}, Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock}, Ole::*, SystemServices::MODIFIERKEYS_FLAGS}, UI::{Shell::{Common::ITEMIDLIST, *}, WindowsAndMessaging::*}}};

#[derive(Clone, Copy)]
pub enum Op {
    Copy,
    Move,
    Delete,
}

/// A known folder where Windows says it is (it may be moved to another drive).
pub fn known_dir(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.map(PathBuf::from)
    }
}

pub fn init() { unsafe { let _ = OleInitialize(None); } }

use winrust_common::wide_os as wide;

/// Copy / move into `to`, or recycle (shell fallback for non-writable UAC destinations or drives without a local Recycle Bin).
pub fn fileop(h: *mut c_void, op: Op, from: &[PathBuf], to: &PathBuf) -> Result<()> {
    if matches!(op, Op::Copy | Op::Move)
        && let Some(why) = crate::jobs::into_itself(from, to)
    {
        return Err(Error::new(E_INVALIDARG, why));
    }
    unsafe {
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        fo.SetOwnerWindow(HWND(h))?;
        fo.SetOperationFlags(if matches!(op, Op::Delete) { FOF_ALLOWUNDO } else { FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR })?;
        let item = |p: &PathBuf| SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide(p).as_ptr()), None);
        let dest = if matches!(op, Op::Delete) { None } else { Some(item(to)?) };
        // a second source of one name goes in under a numbered one: never onto, or into, the first (a delete has no names)
        let names = if dest.is_some() { crate::jobs::batch_names(from, to) } else { Vec::new() };
        for p in from {
            let it = item(p)?;
            let renamed = names.iter().find(|(s, n)| s == p && p.file_name().is_some_and(|own| own.to_string_lossy() != *n)).map(|(_, n)| wide(std::path::Path::new(n)));
            let new = renamed.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
            match (op, &dest) {
                (Op::Copy, Some(d)) => fo.CopyItem(&it, d, new, None)?,
                (Op::Move, Some(d)) => fo.MoveItem(&it, d, new, None)?,
                _ => fo.DeleteItem(&it, None)?,
            }
        }
        fo.PerformOperations()?;
        // a delete, or a paste onto a taken name, that the user cancelled in the shell's dialog is no error of PerformOperations: it
        // says so here (a cut keeps the clipboard, a drop tells its source nothing moved)
        if fo.GetAnyOperationsAborted()?.as_bool() {
            return Err(windows::Win32::Foundation::E_ABORT.into());
        }
        Ok(())
    }
}

/// Moves or copies `from` to exactly `to` (its folder and the name it gets there), as the undo needs it: the shell asks about a clash
/// itself, a replaced file goes to the Recycle Bin. Must not be called while ST is borrowed.
#[cfg(test)]
pub fn place_as(h: *mut c_void, copy: bool, from: &std::path::Path, to: &std::path::Path) -> Result<()> {
    let (Some(dir), Some(name)) = (to.parent(), to.file_name()) else { return Err(E_INVALIDARG.into()) };
    unsafe {
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        fo.SetOwnerWindow(HWND(h))?;
        fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?;
        let (src, dst, new) = (wide(from), wide(dir), wide(name));
        let it: IShellItem = SHCreateItemFromParsingName(PCWSTR(src.as_ptr()), None)?;
        let dest: IShellItem = SHCreateItemFromParsingName(PCWSTR(dst.as_ptr()), None)?;
        if copy { fo.CopyItem(&it, &dest, PCWSTR(new.as_ptr()), None)? } else { fo.MoveItem(&it, &dest, PCWSTR(new.as_ptr()), None)? }
        fo.PerformOperations()?;
        if fo.GetAnyOperationsAborted()?.as_bool() {
            return Err(windows::Win32::Foundation::E_ABORT.into());
        }
        Ok(())
    }
}

/// Puts `paths` on the system clipboard like Explorer: the shell's own data object plus the "Preferred DropEffect"
/// marker (copy or cut), so Ctrl+V works in a real Explorer window and in other file managers.
pub fn clip_set(h: *mut c_void, paths: &[PathBuf], cut: bool) -> Result<()> {
    unsafe {
        let data: IDataObject = ui(HWND(h), paths)?;
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let hg = GlobalAlloc(GMEM_MOVEABLE, 4)?;
        let effect = GlobalLock(hg) as *mut u32;
        if effect.is_null() { // a failed lock must not be written through
            let _ = GlobalFree(Some(hg));
            return Err(windows::core::Error::from_thread());
        }
        *effect = if cut { DROPEFFECT_MOVE.0 } else { DROPEFFECT_COPY.0 };
        let _ = GlobalUnlock(hg);
        let med = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
        data.SetData(&fmt, &med, true)?; // the data object owns the memory from here
        OleSetClipboard(&data)
    }
}

/// Something Paste can take is on the clipboard: files, shell items such as a phone's (#160), or virtual files such as those
/// copied in a remote desktop session (#617, after upstream v0.8.4). Without any of them it is greyed out (#438).
pub fn can_paste() -> bool {
    let has = |n: PCWSTR| unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(n)).is_ok() };
    let files = unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() };
    files || has(w!("Shell IDList Array")) || has(w!("FileGroupDescriptorW")) || has(w!("FileGroupDescriptor"))
}

fn has_format(data: &IDataObject, name: PCWSTR) -> bool {
    unsafe {
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(name) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        data.QueryGetData(&fmt) == S_OK
    }
}

/// Files with no path of their own (`FileGroupDescriptorW` + `FileContents`), as the remote desktop clipboard has them.
pub(crate) fn has_virtual_files(data: &IDataObject) -> bool {
    has_format(data, w!("FileGroupDescriptorW")) || has_format(data, w!("FileGroupDescriptor"))
}

/// The "Preferred DropEffect" the copying program put next to its data.
fn preferred_drop_effect(o: &IDataObject) -> Option<u32> {
    unsafe {
        let fmt = FORMATETC { cfFormat: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut m = o.GetData(&fmt).ok()?;
        let p = GlobalLock(m.u.hGlobal) as *const u32;
        let v = (!p.is_null()).then(|| *p);
        let _ = GlobalUnlock(m.u.hGlobal);
        ReleaseStgMedium(&mut m);
        v
    }
}

/// Virtual files go to the folder's own shell drop target, which is what Explorer's Paste does with them: IFileOperation
/// cannot read them (#617).
fn drop_onto_folder(h: HWND, data: &IDataObject, dest: &IShellItem) -> Result<()> {
    unsafe {
        let folder: IShellFolder = dest.BindToHandler(None, &BHID_SFObject)?;
        let target: IDropTarget = folder.CreateViewObject(h)?;
        let mut eff = preferred_drop_effect(data)
            .map(|v| DROPEFFECT(v & (DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0)))
            .filter(|&e| e != DROPEFFECT_NONE)
            .unwrap_or(DROPEFFECT_COPY | DROPEFFECT_MOVE);
        target.DragEnter(data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut eff)?;
        if eff == DROPEFFECT_NONE {
            let _ = target.DragLeave();
            return Err(E_FAIL.into());
        }
        target.Drop(data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut eff)
    }
}

/// Files with no place on disk that were dropped (a mail attachment): the folder `to`'s own drop target writes them, as when they
/// are pasted. Must not be called while ST is borrowed.
pub fn drop_virtual(h: *mut c_void, data: &IDataObject, to: &std::path::Path) -> Result<()> {
    let dest: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(wide(to).as_ptr()), None)? };
    drop_onto_folder(HWND(h), data, &dest)
}

/// [`clip_get`] for the marks on the rows: asked at every change of the clipboard, so a clipboard with no files is told by the format
/// alone, without being opened.
pub fn clip_files() -> Option<(Vec<PathBuf>, bool)> {
    // ponytail: read on the window's thread, as Paste does; a program that holds the clipboard and never renders it can stall this
    if unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32) }.is_err() {
        return None;
    }
    clip_get()
}

/// What is on the system clipboard as files: (paths, cut?). None = no files there.
pub fn clip_get() -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        let o = OleGetClipboard().ok()?;
        let paths = hdrop_paths(&o).ok().filter(|p| !p.is_empty())?;
        let cut = preferred_drop_effect(&o).is_some_and(|v| v & DROPEFFECT_MOVE.0 != 0);
        Some((paths, cut))
    }
}

/// Pastes shell items that have no file paths into `to`: files copied in Explorer from inside a .zip or from a phone put only the
/// shell's item list on the clipboard, no file names (#160). They are copied by the shell straight from the clipboard's data object;
/// a "cut" of them pastes as a copy, as in Explorer. Virtual files from a remote desktop session are pasted too (#617).
/// Ok(false) = neither is there (plain text, nothing): nothing is done.
pub fn paste_items(h: *mut c_void, to: &PathBuf) -> Result<bool> {
    let o = unsafe { OleGetClipboard()? };
    paste_data_object(HWND(h), &o, to)
}

fn paste_data_object(h: HWND, o: &IDataObject, to: &PathBuf) -> Result<bool> {
    unsafe {
        let dest: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide(to).as_ptr()), None)?;
        if has_format(o, w!("Shell IDList Array")) {
            let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            fo.SetOwnerWindow(h)?;
            fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)?; // a taken name is asked about, like Explorer (#433)
            fo.CopyItems(o, &dest)?;
            fo.PerformOperations()?;
            return Ok(true);
        }
        if has_virtual_files(o) {
            drop_onto_folder(h, o, &dest)?;
            return Ok(true);
        }
        Ok(false)
    }
}

pub fn clip_clear() { unsafe { let _ = OleSetClipboard(None); } }

struct Pidls(Vec<*mut ITEMIDLIST>);
impl Drop for Pidls { fn drop(&mut self) { for p in &self.0 { unsafe { CoTaskMemFree(Some(*p as *const c_void)) }; } } }

/// Whether all the items sit in one folder. The desktop lists the user's Desktop and the Public one together, and search results
/// come from anywhere, so a selection can span folders (and hold the same name twice).
pub(crate) fn one_folder(paths: &[PathBuf]) -> bool {
    paths.windows(2).all(|p| p[0].parent() == p[1].parent())
}

/// A shell UI object (IContextMenu, IDataObject...) for the items. Items of one folder are asked of that folder; items of several
/// are asked of the desktop folder by their full item id lists, so none is taken for a same-named file of the first one's folder.
pub(crate) fn ui<T: Interface>(h: HWND, paths: &[PathBuf]) -> Result<T> {
    unsafe {
        let mut abs = Pidls(vec![]);
        for p in paths {
            let mut pidl = std::ptr::null_mut();
            SHParseDisplayName(PCWSTR(wide(p).as_ptr()), None, &mut pidl, 0, None)?;
            abs.0.push(pidl);
        }
        if !one_folder(paths) {
            let ids: Vec<*const ITEMIDLIST> = abs.0.iter().map(|p| p.cast_const()).collect();
            return SHGetDesktopFolder()?.GetUIObjectOf(h, &ids, None);
        }
        let parent: IShellFolder = SHBindToParent(abs.0[0], None)?;
        let kids: Vec<*const ITEMIDLIST> = abs.0.iter().map(|&p| ILFindLastID(p) as *const _).collect();
        parent.GetUIObjectOf(h, &kids, None)
    }
}

/// Windows' one Properties window for several files and folders (their count and size together).
pub fn properties_of(h: *mut c_void, paths: &[PathBuf]) {
    if let Ok(data) = ui::<IDataObject>(HWND(h), paths) {
        // SAFETY: a data object of the shell's own for these items.
        let _ = unsafe { SHMultiFileProperties(&data, 0) };
    }
}

/// The name Windows shows for its own "Send to > Compressed (zipped) folder": the stem of the .ZFSendToTarget file in SendTo.
pub(crate) fn system_zip_name() -> Option<String> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\SendTo");
    let f = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ZFSendToTarget")))?;
    f.file_stem().map(|s| s.to_string_lossy().into_owned())
}

unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
    unsafe { (*(lp.0 as *mut Vec<isize>)).push(h.0 as isize); }
    TRUE
}

pub(crate) fn top_windows() -> Vec<isize> {
    let mut v: Vec<isize> = vec![];
    unsafe { let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut _ as isize)); }
    v
}

/// Dialogs the shell opens for a command ("Open with" > choose another app, Properties) can land partly off screen on some
/// setups. For a few seconds after the command, any new window that sticks out of its monitor is moved back inside.
pub(crate) fn keep_on_screen(before: Vec<isize>) {
    std::thread::spawn(move || unsafe {
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            for h in top_windows().into_iter().filter(|h| !before.contains(h)) {
                let h = HWND(h as *mut c_void);
                // only what the command put up for our window (a dialog owned by it, or one of this process): the app that "Open"
                // started is placed by its own settings, and a window meant to straddle two monitors is left where it is
                let pid_of = |w: HWND| { let mut p = 0u32; GetWindowThreadProcessId(w, Some(&mut p)); p };
                let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
                let mine = std::process::id();
                if pid_of(h) != mine && (owner.0.is_null() || pid_of(owner) != mine) { continue; }
                let mut r = RECT::default();
                if !IsWindowVisible(h).as_bool() || IsZoomed(h).as_bool() || GetWindowRect(h, &mut r).is_err() || r.right <= r.left { continue; }
                let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO { cbSize: size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32, ..Default::default() };
                let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(h, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST);
                if !windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() { continue; }
                let a = mi.rcWork;
                if r.right - r.left > a.right - a.left || r.bottom - r.top > a.bottom - a.top { continue; } // maximized-like: not a stray dialog
                let x = r.left.min(a.right - (r.right - r.left)).max(a.left);
                let y = r.top.min(a.bottom - (r.bottom - r.top)).max(a.top);
                if (x, y) != (r.left, r.top) {
                    let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
    });
}

/// A small popup of our own rows (`extra`: id, text; id 0 is a greyed line), at the pointer: the id picked, None when nothing was. It
/// never asks the shell for a context menu, which can hang (see `shellmenu`).
pub fn own_menu(h: *mut c_void, extra: &[(u32, &str)]) -> Option<u32> {
    unsafe {
        let hwnd = HWND(h);
        let menu = CreatePopupMenu().ok()?;
        for (id, text) in extra {
            let t: Vec<u16> = text.encode_utf16().chain([0]).collect();
            let _ = AppendMenuW(menu, if *id == 0 { MF_STRING | MF_GRAYED } else { MF_STRING }, *id as usize, PCWSTR(t.as_ptr()));
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let id = TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0, pt.x, pt.y, hwnd, None).0;
        let _ = DestroyMenu(menu);
        u32::try_from(id).ok().filter(|i| *i > 0)
    }
}

/// Starts an OLE drag of `paths` (blocks until dropped). True when it ended in a drop on something the drag source may drop on: always
/// false for ordinary files (nobody asks); for items out of the Recycle Bin, whether the drop went to a window of ours (see [`BinSource`]).
pub fn drag(h: *mut c_void, paths: &[PathBuf]) -> Result<bool> { drag_with(h, paths, None) }

/// The picture the shell shows next to the pointer during a drag: a 32-bit bitmap with alpha (the shell owns it from the call on) and its size.
pub struct Ghost { pub bitmap: windows::Win32::Graphics::Gdi::HBITMAP, pub w: i32, pub h: i32 }

/// [`drag`] with a picture of its own to show, translucent (through `IDragSourceHelper`), in place of the shell's plain cursor.
pub fn drag_with(h: *mut c_void, paths: &[PathBuf], ghost: Option<Ghost>) -> Result<bool> {
    unsafe {
        let hwnd = HWND(h);
        let data: IDataObject = ui(hwnd, paths)?;
        // the helper stays alive until the drag is over
        let helper = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        if let Some(g) = ghost.filter(|g| !g.bitmap.is_invalid() && g.w > 0 && g.h > 0) {
            let shdi = SHDRAGIMAGE { sizeDragImage: SIZE { cx: g.w, cy: g.h }, ptOffset: POINT { x: g.w / 2, y: g.h / 2 }, hbmpDragImage: g.bitmap, crColorKey: COLORREF(0x00FF_00FF) };
            // not taken: the bitmap is still ours
            if helper.as_ref().is_none_or(|hp| hp.InitializeFromBitmap(&shdi, &data).is_err()) { let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(g.bitmap.0)); }
        }
        if !paths.is_empty() && paths.iter().all(|p| crate::recycle::is_bin_data(p)) {
            let dropped = std::rc::Rc::new(std::cell::Cell::new(false));
            let src: IDropSource = BinSource { dropped: dropped.clone() }.into();
            // no link: a shortcut to a `$R` file is not what anyone means
            SHDoDragDrop(Some(hwnd), &data, &src, DROPEFFECT_COPY | DROPEFFECT_MOVE)?;
            return Ok(dropped.get());
        }
        SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
        Ok(false)
    }
}

/// The drag source of items out of the Recycle Bin. What they carry are the bin's own `$R` files, which only our windows know how to put
/// back (under the old name, with their `$I` taken away): anything else would take a file called `$R3F9A2B.zip` and leave the bin's
/// record of it behind. So the drag may end only on a window of ours: over any other the cursor says "no" and letting go cancels.
#[implement(IDropSource)]
struct BinSource {
    dropped: std::rc::Rc<std::cell::Cell<bool>>,
}

impl IDropSource_Impl for BinSource_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() || keys.0 & 2 != 0 { // 2 = MK_RBUTTON
            return DRAGDROP_S_CANCEL;
        }
        if keys.0 & 1 != 0 { // 1 = MK_LBUTTON: still held
            return S_OK;
        }
        if ours_at_pointer() {
            self.dropped.set(true);
            DRAGDROP_S_DROP
        } else {
            DRAGDROP_S_CANCEL
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        if ours_at_pointer() {
            return DRAGDROP_S_USEDEFAULTCURSORS;
        }
        // SAFETY: a stock cursor, set for the drag.
        unsafe { SetCursor(LoadCursorW(None, IDC_NO).ok()) };
        S_OK
    }
}

/// Whether an executable's full path is the one this program runs from (case ignored): the file manager windows and the desktop are
/// processes of the same exe; another copy of it, or any other program, is foreign.
fn is_our_exe(other: &std::path::Path) -> bool {
    std::env::current_exe().is_ok_and(|me| me.to_string_lossy().to_lowercase() == other.to_string_lossy().to_lowercase())
}

/// Whether the window under the pointer is one of a program of ours. Anything not known (no window, a process that cannot be asked
/// about) is not.
fn ours_at_pointer() -> bool {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW}};
    // SAFETY: plain queries about the window under the pointer; the process handle is closed.
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        let is_image = |w: HWND| {
            let mut name = [0u16; 32];
            let n = GetClassNameW(w, &mut name) as usize;
            String::from_utf16_lossy(&name[..n]) == "SysDragImage"
        };
        let mut w = WindowFromPoint(pt);
        // the drag image is a window of ours that follows the pointer: what is under it is what counts
        if is_image(w) {
            for _ in 0..512 {
                w = GetWindow(w, GW_HWNDNEXT).unwrap_or_default();
                let mut r = RECT::default();
                if w.0.is_null() || (IsWindowVisible(w).as_bool() && GetWindowRect(w, &mut r).is_ok() && (r.left..r.right).contains(&pt.x) && (r.top..r.bottom).contains(&pt.y) && !is_image(w)) {
                    break;
                }
            }
        }
        if w.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, Some(&mut pid));
        if pid == std::process::id() {
            return true;
        }
        let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(proc);
        ok && is_our_exe(std::path::Path::new(&String::from_utf16_lossy(&buf[..len as usize])))
    }
}

pub(crate) fn hdrop_paths(o: &IDataObject) -> Result<Vec<PathBuf>> {
    unsafe {
        let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut med = o.GetData(&fmt)?;
        let hd = HDROP(med.u.hGlobal.0);
        let mut out = vec![];
        for i in 0..DragQueryFileW(hd, u32::MAX, None) {
            let mut buf = vec![0u16; DragQueryFileW(hd, i, None) as usize + 1];
            let n = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
        }
        ReleaseStgMedium(&mut med);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Virtual files as a remote desktop session puts them on the clipboard: IFileOperation refuses them, our paste writes them
    /// (folders too); a data object with no files pastes nothing. A data object of the test's own and a temp folder: the system
    /// clipboard is not touched (after upstream v0.8.4, #617).
    #[test]
    fn virtual_files_from_a_remote_desktop_are_pasted() {
        use windows::Win32::System::DataExchange::RegisterClipboardFormatW;

        #[implement(IDataObject)]
        struct VirtualFiles {
            cf_desc: u16,
            cf_contents: u16,
            cf_effect: u16,
            items: Vec<(String, bool, Vec<u8>)>,
        }

        impl IDataObject_Impl for VirtualFiles_Impl {
            fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
                unsafe {
                    let f = &*f;
                    let hglobal = |hg: HGLOBAL| STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: hg }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
                    if f.cfFormat == self.cf_desc && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0 {
                        let (header, elem) = (size_of::<u32>(), size_of::<FILEDESCRIPTORW>());
                        let hg = GlobalAlloc(GMEM_MOVEABLE, header + elem * self.items.len())?;
                        let base = GlobalLock(hg) as *mut u8;
                        std::ptr::write_unaligned(base as *mut u32, self.items.len() as u32);
                        for (i, (name, is_dir, data)) in self.items.iter().enumerate() {
                            let mut fd: FILEDESCRIPTORW = std::mem::zeroed();
                            fd.dwFlags = (FD_ATTRIBUTES.0 | FD_FILESIZE.0) as u32;
                            fd.dwFileAttributes = if *is_dir { 0x10 } else { 0x80 };
                            fd.nFileSizeLow = data.len() as u32;
                            let mut buf = [0u16; 260];
                            for (dst, src) in buf.iter_mut().zip(name.encode_utf16()) {
                                *dst = src;
                            }
                            fd.cFileName = buf;
                            std::ptr::write_unaligned(base.add(header + i * elem) as *mut FILEDESCRIPTORW, fd);
                        }
                        let _ = GlobalUnlock(hg);
                        return Ok(hglobal(hg));
                    }
                    if f.cfFormat == self.cf_contents && (f.tymed & TYMED_ISTREAM.0 as u32) != 0 {
                        let idx = usize::try_from(f.lindex).map_err(|_| Error::from(DV_E_LINDEX))?;
                        let (_, _, data) = self.items.get(idx).ok_or_else(|| Error::from(DV_E_LINDEX))?;
                        let stm = SHCreateMemStream(Some(data)).ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
                        return Ok(STGMEDIUM { tymed: TYMED_ISTREAM.0 as u32, u: STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new(Some(stm)) }, pUnkForRelease: std::mem::ManuallyDrop::new(None) });
                    }
                    if f.cfFormat == self.cf_effect && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0 {
                        let hg = GlobalAlloc(GMEM_MOVEABLE, 4)?;
                        *(GlobalLock(hg) as *mut u32) = DROPEFFECT_COPY.0;
                        let _ = GlobalUnlock(hg);
                        return Ok(hglobal(hg));
                    }
                    Err(DV_E_FORMATETC.into())
                }
            }
            fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> { Err(E_NOTIMPL.into()) }
            fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
                let f = unsafe { &*f };
                let ok = (f.cfFormat == self.cf_desc && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0)
                    || (f.cfFormat == self.cf_contents && (f.tymed & TYMED_ISTREAM.0 as u32) != 0 && (f.lindex == -1 || (f.lindex >= 0 && (f.lindex as usize) < self.items.len())))
                    || (f.cfFormat == self.cf_effect && (f.tymed & TYMED_HGLOBAL.0 as u32) != 0);
                if ok && f.cfFormat != 0 { S_OK } else { DV_E_FORMATETC }
            }
            fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
                unsafe { if !out.is_null() { (*out).ptd = std::ptr::null_mut(); } }
                DATA_S_SAMEFORMATETC
            }
            fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> { Ok(()) }
            fn EnumFormatEtc(&self, dir: u32) -> Result<IEnumFORMATETC> {
                if dir != DATADIR_GET.0 as u32 {
                    return Err(E_NOTIMPL.into());
                }
                let fe = |cf: u16, tymed: i32| FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: tymed as u32 };
                unsafe { SHCreateStdEnumFmtEtc(&[fe(self.cf_desc, TYMED_HGLOBAL.0), fe(self.cf_contents, TYMED_ISTREAM.0), fe(self.cf_effect, TYMED_HGLOBAL.0)]) }
            }
            fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<'_, IAdviseSink>) -> Result<u32> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
            fn DUnadvise(&self, _: u32) -> Result<()> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
            fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> { Err(OLE_E_ADVISENOTSUPPORTED.into()) }
        }

        unsafe { let _ = OleInitialize(None); }
        let dir = std::env::temp_dir().join(format!("rust-explorer-rdp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data: IDataObject = unsafe {
            VirtualFiles {
                cf_desc: RegisterClipboardFormatW(w!("FileGroupDescriptorW")) as u16,
                cf_contents: RegisterClipboardFormatW(w!("FileContents")) as u16,
                cf_effect: RegisterClipboardFormatW(w!("Preferred DropEffect")) as u16,
                items: vec![("hello.txt".into(), false, b"from rdp".to_vec()), ("sub".into(), true, vec![]), (r"sub\nested.txt".into(), false, b"nested payload".to_vec())],
            }
            .into()
        };
        assert!(has_virtual_files(&data));
        assert!(paste_data_object(HWND::default(), &data, &dir).expect("the virtual files are written"));
        assert_eq!(std::fs::read(dir.join("hello.txt")).unwrap(), b"from rdp");
        assert_eq!(std::fs::read(dir.join("sub").join("nested.txt")).unwrap(), b"nested payload");
        // dropped, as a mail program's attachment is
        let dropped = dir.join("dropped");
        std::fs::create_dir_all(&dropped).unwrap();
        drop_virtual(std::ptr::null_mut(), &data, &dropped).expect("the dropped files are written");
        assert_eq!(std::fs::read(dropped.join("hello.txt")).unwrap(), b"from rdp");

        let empty: IDataObject = VirtualFiles { cf_desc: 0, cf_contents: 0, cf_effect: 0, items: vec![] }.into();
        assert!(!has_virtual_files(&empty));
        assert!(!paste_data_object(HWND::default(), &empty, &dir).unwrap(), "no files there: nothing is pasted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only windows of our own program take items out of the bin: the other windows of the file manager and the desktop are processes
    /// of the same exe, wherever it is run from; any other program is not.
    #[test]
    fn a_drag_out_of_the_bin_ends_only_on_a_program_of_ours() {
        let me = std::env::current_exe().unwrap();
        assert!(is_our_exe(&me));
        assert!(is_our_exe(std::path::Path::new(&me.to_string_lossy().to_uppercase())), "any case");
        assert!(!is_our_exe(&std::path::Path::new(r"C:\Program Files\WinRust\plugins").join(me.file_name().unwrap())), "the same name elsewhere is another copy");
        for other in [r"C:\Windows\explorer.exe", r"C:\Program Files\Telegram Desktop\Telegram.exe", r"C:\Program Files\WinRust\topbar.exe", "", r"C:\"] {
            assert!(!is_our_exe(std::path::Path::new(other)), "{other}");
        }
    }

    /// Two folders each with a `same.txt` (the user's Desktop and the Public one): the data object of a selection of both holds each
    /// file once, not the first one's twice. Temp files only; nothing is run.
    #[test]
    fn a_selection_from_two_folders_keeps_same_named_files_distinct() {
        init();
        let root = std::env::temp_dir().join(format!("rx-mixed-desktop-{}", std::process::id()));
        let paths = [root.join("user").join("same.txt"), root.join("public").join("same.txt")];
        for p in &paths {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"desktop selection fixture").unwrap();
        }
        assert!(!one_folder(&paths));
        let data: Result<IDataObject> = ui(HWND::default(), &paths);
        let menu: Result<IContextMenu> = ui(HWND::default(), &paths);
        let got = data.as_ref().ok().and_then(|d| hdrop_paths(d).ok());
        // the shell answers with long names; TEMP may be a short one (RUNNER~1)
        let real = |v: &[PathBuf]| { let mut v: Vec<PathBuf> = v.iter().map(|p| std::fs::canonicalize(p).unwrap()).collect(); v.sort(); v };
        let (got, want) = (got.map(|g| real(&g)), real(&paths));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(got, Some(want));
        assert!(menu.is_ok(), "{:?}", menu.err());
    }

    #[test]
    fn items_of_one_folder_are_bound_to_it() {
        let a = PathBuf::from(r"C:\a\x.txt");
        assert!(one_folder(&[]) && one_folder(&[a.clone()]) && one_folder(&[a.clone(), PathBuf::from(r"C:\a\y.txt")]));
        assert!(!one_folder(&[a, PathBuf::from(r"C:\b\x.txt")]));
    }

    /// The Recycle Bin on the desktop is dragged like any icon: the shell makes a data object for its address, which is what
    /// `drag` hands to the drag loop (nothing is dragged here).
    #[test]
    fn the_shell_makes_a_drag_object_and_a_menu_for_the_recycle_bin_by_its_address() {
        init();
        let bin = [PathBuf::from(crate::recycle::NAME)];
        let data: Result<IDataObject> = ui(HWND::default(), &bin);
        assert!(data.is_ok(), "{:?}", data.err());
        let menu: Result<IContextMenu> = ui(HWND::default(), &bin);
        assert!(menu.is_ok(), "{:?}", menu.err());
    }
}
