//! The live window's side of the machine: [`run`] does what the window asks of Windows (the shell's file operations, the bar's menu,
//! a drag, the clipboard, the copier), the places of the sidebar, the picture worker, and the little that the window host cannot do for
//! an app: messages that are not the host's (the bar's answers to the menu, the menu's timer) and the work that must run once the
//! host has finished with the window's own call.
//!
//! Anything that may run a modal loop is queued ([`defer`]) and runs after the host's handling of the current message, with nothing
//! of the window borrowed: the host's event path then works as usual while the shell's progress dialog or a drag is up.
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::c_void,
    path::PathBuf,
    sync::{OnceLock, mpsc::Sender},
};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::{BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, ClientToScreen, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{ChangeWindowMessageFilterEx, IsIconic, IsWindow, KillTimer, MSGFLT_ALLOW, PostMessageW, SW_RESTORE, SendMessageW, SetTimer, ShowWindow, WM_APP, WM_APPCOMMAND, WM_COPYDATA, WM_DEVICECHANGE, WM_ENDSESSION, WM_LBUTTONUP, WM_NCDESTROY, WM_TIMER},
    },
};
use winrust_common::{deskmenu, filemenu, t, tf};

use super::{
    backend::{BinOp, DriveInfo, Do, Place, Places},
    look::{DriveKind, IconKind, Special},
};

pub const MSG_THUMB: u32 = WM_APP + 2;
pub const MSG_TICK: u32 = WM_APP + 9;
pub const MSG_RELOAD: u32 = WM_APP + 10;
pub const MSG_DONE: u32 = WM_APP + 11;
pub const MSG_PLACES: u32 = WM_APP + 12;
pub const MSG_MENU_OWN: u32 = WM_APP + 13;
pub const MSG_DRAG_DONE: u32 = WM_APP + 14;
pub const MSG_RENAME: u32 = WM_APP + 16;
pub const MSG_OPEN: u32 = WM_APP + 17;
pub const MSG_NEWTAB: u32 = WM_APP + 18;
pub const MSG_REGISTER: u32 = WM_APP + 15;
pub const MSG_BACK: u32 = WM_APP + 19;
/// The watcher: `wp` 0 something in the folder changed, 1 the folder is gone.
pub const MSG_WATCH: u32 = WM_APP + 21;
pub const MSG_FORWARD: u32 = WM_APP + 20;
/// The Recycle Bin's worker is done: `wp` is a `Box<BinDone>`.
pub const MSG_BIN_DONE: u32 = WM_APP + 22;
/// The shell's call that starts a file returned: `wp` is a `Box<(PathBuf, isize)>`, the file and the shell's answer (33 and up: started).
pub const MSG_OPENED: u32 = WM_APP + 23;
/// The login for a share (`Do::NetConnect`) is over: `wp` is a `Box<(PathBuf, bool)>`, the path and whether it is a folder now.
pub const MSG_NET: u32 = WM_APP + 24;
/// Files dragged over a tab long enough: `wp` is the tab to show.
pub const MSG_TAB_HOP: u32 = WM_APP + 25;
/// Something to say in a toast: `wp` is a `Box<String>` (`post_boxed`).
pub const MSG_SAY: u32 = WM_APP + 26;
/// The clipboard changed: the window asks it again for the files that are cut or copied (#681).
pub const MSG_CLIPCUE: u32 = WM_APP + 27;
/// A search is done: `wp` is a `Box<(u32, Found)>`, its number and what it found.
pub const MSG_FOUND: u32 = WM_APP + 28;
/// The Recycle Bin has been read: `wp` is a `Box<(u32, Vec<BinItem>)>`, the number of the asking and the items.
pub const MSG_BIN_ITEMS: u32 = WM_APP + 29;
/// The registered file types of "New" have been read: `wp` is a `Box<Vec<NewType>>`.
pub const MSG_NEWTYPES: u32 = WM_APP + 30;
/// Another window's tab was let go over this one: `lp` is a `Box<PathBuf>`, the folder.
pub const MSG_TAKETAB: u32 = WM_APP + 31;
/// A native Paste or Drop hit existing destination names: `wp` is a `Box<PendingTransfer>`.
pub const MSG_CONFLICT: u32 = WM_APP + 32;
/// `dwData` of the WM_COPYDATA that hands a tab to a window: its folder in UTF-16.
pub const COPY_TAB: usize = 0x5753_5442;
/// WM_CLIPBOARDUPDATE, which `AddClipboardFormatListener` makes the window get.
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
/// Posted to wake the subclass so that it runs what was queued.
const MSG_WAKE: u32 = WM_APP + 60;
/// The timer that waits for a plugged-in drive to settle: a drive's arrival is several messages, and the first of them comes before
/// the volume can be asked how full it is.
const DRIVES_TIMER: usize = 0x4452;

/// How many pictures the worker has brought to a window (what the self-test looks at).
static PICTURES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[must_use]
pub fn pictures() -> usize {
    PICTURES.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn count_picture() {
    PICTURES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// A picture a worker made.
pub struct ThumbMsg {
    pub era: u32,
    /// The picture is the file's icon (a program's own), not a thumbnail of what is in it.
    pub icon: bool,
    pub path: PathBuf,
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

fn hw(owner: isize) -> HWND {
    owner as HWND
}

// ---------------------------------------------------------------------------------------------------------------------
// the window's subclass and the queue

type Job = Box<dyn FnOnce()>;

thread_local! {
    static QUEUE: RefCell<VecDeque<Job>> = const { RefCell::new(VecDeque::new()) };
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static DRAINING: Cell<bool> = const { Cell::new(false) };
    /// The folder the window shows, watched.
    static WATCH: RefCell<Option<(PathBuf, isize, crate::watch::Watch)>> = const { RefCell::new(None) };
}

/// Queues `f` to run on the window's thread once the host has handled the message it is in.
pub fn defer(f: impl FnOnce() + 'static) {
    QUEUE.with_borrow_mut(|q| q.push_back(Box::new(f)));
    let h = OWNER.get();
    if h != 0 {
        // SAFETY: a message to our own window wakes the subclass, which runs the queue.
        unsafe { PostMessageW(hw(h), MSG_WAKE, 0, 0) };
    }
}

fn drain() {
    if DRAINING.replace(true) {
        return;
    }
    while let Some(j) = QUEUE.with_borrow_mut(VecDeque::pop_front) {
        j();
    }
    DRAINING.set(false);
}

/// What the file manager's window does for the rows of the bar's menu that act on the window: it is told with messages.
struct WinHost;

fn boxed(p: PathBuf) -> isize {
    Box::into_raw(Box::new(p)) as isize
}

impl crate::shellmenu::Win for WinHost {
    fn reload(&self, h: *mut c_void) {
        // SAFETY: a message to the window.
        unsafe { PostMessageW(h, MSG_RELOAD, 0, 0) };
    }

    fn focus(&self, h: *mut c_void) {
        raise(h as isize);
    }

    fn rename(&self, h: *mut c_void) {
        raise(h as isize);
        // SAFETY: a message to the window.
        unsafe { PostMessageW(h, MSG_RENAME, 0, 0) };
    }

    fn rename_path(&self, h: *mut c_void, p: &std::path::Path) {
        raise(h as isize);
        let raw = boxed(p.to_path_buf());
        // SAFETY: `App::message` reclaims the box on delivery; reclaim here if posting fails.
        if unsafe { PostMessageW(h, MSG_RENAME, 0, raw) } == 0 {
            drop(unsafe { Box::from_raw(raw as *mut PathBuf) });
        }
    }

    fn open(&self, h: *mut c_void, p: PathBuf) {
        // SAFETY: the box is taken back by `App::message` for this message.
        unsafe { PostMessageW(h, MSG_OPEN, 0, boxed(p)) };
    }

    fn new_tab(&self, h: *mut c_void, p: PathBuf) {
        // SAFETY: the box is taken back by `App::message` for this message.
        unsafe { PostMessageW(h, MSG_NEWTAB, 0, boxed(p)) };
    }

    fn toggle_pin(&self, h: *mut c_void, p: PathBuf) {
        toggle_pin(h as isize, &p);
    }
}

unsafe extern "system" fn subclass(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    // the desktop's stand-in for this folder hands over the file "Show in folder" asked for (shellwin::hand_to_open_window)
    if m == WM_COPYDATA {
        // SAFETY: WM_COPYDATA's lp is a COPYDATASTRUCT that lives for the call.
        let cds = unsafe { &*(lp as *const windows::Win32::System::DataExchange::COPYDATASTRUCT) };
        if cds.dwData == crate::shellwin::COPY_SELECT && !cds.lpData.is_null() {
            // SAFETY: cbData bytes of UTF-16 at lpData, as the stand-in sent them.
            let w = unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) };
            let path = PathBuf::from(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(w));
            // SAFETY: a message to our own window; WM_SHELL_SELECT takes the box back.
            unsafe { PostMessageW(h, crate::shellwin::WM_SHELL_SELECT, 0, Box::into_raw(Box::new(path)) as LPARAM) };
            return 1;
        }
        // a tab pulled off another window and let go over this one
        if cds.dwData == COPY_TAB && !cds.lpData.is_null() {
            // SAFETY: cbData bytes of UTF-16 at lpData, as the other window sent them.
            let w = unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) };
            let path = PathBuf::from(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(w));
            // SAFETY: a message to our own window, which takes the box back.
            unsafe { PostMessageW(h, MSG_TAKETAB, 0, boxed(path)) };
            return 1;
        }
        // the "Choose an app" window (a process of its own) could not start what was chosen: this window, which asked, says so
        if cds.dwData == crate::openwith::COPY_SAY && !cds.lpData.is_null() {
            // SAFETY: cbData bytes of UTF-16 at lpData, as the chooser sent them; a toast's worth of them is read.
            let w = unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, (cds.cbData as usize / 2).min(300)) };
            post_boxed(h as isize, MSG_SAY, String::from_utf16_lossy(w));
            return 1;
        }
    }
    // what the bar's menu answered: the host knows no registered message
    if m == filemenu::act_msg() {
        crate::shellmenu::act_with(&WinHost, h, wp, lp);
        drain();
        return 0;
    }
    // a window of ours (this one, another file manager, the desktop) pinned or unpinned a folder of Quick access
    if m == crate::pins::changed_msg() {
        // SAFETY: a message to our own window.
        unsafe { PostMessageW(h, MSG_PLACES, 0, 0) };
        return 0;
    }
    // the timer that drains what the shell's menu worker says (`shellmenu::offer` set it on this window)
    if m == WM_TIMER && wp == crate::shellmenu::TIMER {
        crate::shellmenu::tick(h);
        return 0;
    }
    // the mouse's back and forward buttons (and the keyboard's browser keys) arrive as APPCOMMAND_BROWSER_BACKWARD / _FORWARD
    if m == WM_APPCOMMAND {
        match (lp >> 16) & 0x0FFF {
            1 => {
                // SAFETY: a message to our own window.
                unsafe { PostMessageW(h, MSG_BACK, 0, 0) };
                return 1;
            }
            2 => {
                // SAFETY: a message to our own window.
                unsafe { PostMessageW(h, MSG_FORWARD, 0, 0) };
                return 1;
            }
            _ => {}
        }
    }
    // a drive came or went (the device tree changed, a volume arrived or was removed): the sidebar lists the drives again (#186)
    if m == WM_DEVICECHANGE && matches!(wp, 0x0007 | 0x8000 | 0x8004) {
        // SAFETY: a timer on our own window, one for the whole burst.
        unsafe { SetTimer(h, DRIVES_TIMER, 500, None) };
    }
    if m == WM_TIMER && wp == DRIVES_TIMER {
        // SAFETY: our own timer and window.
        unsafe {
            KillTimer(h, DRIVES_TIMER);
            crate::jobs::clear_seek_cache(); // a letter may be another disk now; the drives are asked again with the places
            PostMessageW(h, MSG_PLACES, 0, 0);
        }
        return 0;
    }
    // signing out or shutting down: a copy stops cleanly, and is never waited for long
    if m == WM_ENDSESSION && wp != 0 {
        crate::jobs::stop_and_wait(std::time::Duration::from_secs(3));
    }
    if m == WM_CLIPBOARDUPDATE {
        // SAFETY: a message to our own window; the clipboard is read in the window's own handling of it, not inside the host's.
        unsafe { PostMessageW(h, MSG_CLIPCUE, 0, 0) };
        return 0;
    }
    if m == WM_NCDESTROY {
        // SAFETY: our own window, which stops being told of the clipboard.
        unsafe { let _ = windows::Win32::System::DataExchange::RemoveClipboardFormatListener(windows::Win32::Foundation::HWND(h)); };
        // SAFETY: removes the subclass this function was installed as.
        unsafe { RemoveWindowSubclass(h, Some(subclass), 1) };
    }
    // SAFETY: the next procedure of the chain: the host's.
    let r = unsafe { DefSubclassProc(h, m, wp, lp) };
    drain();
    r
}

/// Pins or unpins a folder of Quick access. The sidebar is listed again (every open window is told the list changed, this one too);
/// what was done, or that the list could not be saved, is said in a toast.
fn toggle_pin(owner: isize, p: &std::path::Path) {
    let done = crate::pins::toggle_pin(p);
    if let Ok(pinned) = done {
        let name = pin_title(p, &crate::pins::known_dirs()).0;
        post_boxed(owner, MSG_SAY, if pinned { tf!("«{}» в быстром доступе", "Pinned \u{201C}{}\u{201D} to Quick access", ja: "「{}」をクイック アクセスにピン留めしました", pt: "\u{201C}{}\u{201D} fixado no Acesso rápido", zh: "已将「{}」固定到快速访问", name) } else { tf!("«{}» откреплено", "Unpinned \u{201C}{}\u{201D}", ja: "「{}」のピン留めを解除しました", pt: "\u{201C}{}\u{201D} desafixado", zh: "已取消固定「{}」", name) });
    }
    pin_done(owner, done.map(|_| ()));
}

/// A pin dragged to another place of Quick access (#692).
fn move_pin(owner: isize, p: &std::path::Path, before: Option<&std::path::Path>) {
    pin_done(owner, crate::pins::move_pin(p, before));
}

fn pin_done(owner: isize, r: Result<(), String>) {
    match r {
        Ok(()) => post(owner, MSG_PLACES),
        Err(e) => _ = post_boxed(owner, MSG_SAY, e),
    }
}

/// Called once the window exists: the subclass, and the permission for the bar (which may run elevated) to answer the menu.
pub fn attach(hwnd: isize) {
    OWNER.set(hwnd);
    // SAFETY: our own window; the subclass lives as long as it.
    unsafe {
        SetWindowSubclass(hw(hwnd), Some(subclass), 1, 0);
        // the window is told when the clipboard changes (and once now), so that what is cut or copied is marked (#681)
        let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(windows::Win32::Foundation::HWND(hwnd as *mut c_void));
        ChangeWindowMessageFilterEx(hw(hwnd), filemenu::act_msg(), MSGFLT_ALLOW, std::ptr::null_mut());
        ChangeWindowMessageFilterEx(hw(hwnd), crate::pins::changed_msg(), MSGFLT_ALLOW, std::ptr::null_mut()); // from a window that is not elevated when this one is
    }
}

/// Brings the window forward ("Show in folder" from another app).
pub fn raise(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    // SAFETY: plain calls on our own window.
    unsafe {
        if IsIconic(hw(hwnd)) != 0 {
            ShowWindow(hw(hwnd), SW_RESTORE);
        }
        // a plain SetForegroundWindow is refused when the asking app is not in front: the window opened behind it (#792)
        winrust_common::fg::force(hw(hwnd));
    }
}

/// Whether the bar is there to draw the menu of the shell's items.
pub fn bar() -> bool {
    !deskmenu::bar().is_null()
}

// ---------------------------------------------------------------------------------------------------------------------
// doing what was asked

/// Screen pixels of a point of the window's client area in DIPs.
fn screen_of(owner: isize, (x, y): (f32, f32)) -> (i32, i32) {
    // SAFETY: plain queries of our own window.
    unsafe {
        let s = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hw(owner)) as f32 / 96.0;
        let mut p = POINT { x: (x * s).round() as i32, y: (y * s).round() as i32 };
        ClientToScreen(hw(owner), &mut p);
        (p.x, p.y)
    }
}

fn post(owner: isize, msg: u32) {
    winrust_ui::window::post(owner, msg, 0, 0);
}

pub fn run(owner: isize, d: Do) {
    let h = hw(owner);
    match d {
        Do::Open(p) => crate::open_file(h, p, MSG_OPENED),
        Do::RunAs(p) => crate::run_as(h, &p),
        Do::Command { exe, args, dir } => {
            let name = exe.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            crate::run_in(h, &exe, &args, &dir, move |code| {
                // 5 is also "No" to the security warning or the UAC prompt
                if code <= 32 && code != 5 {
                    post_boxed(owner, MSG_SAY, tf!("Не удаётся открыть «{}»", "Can\u{2019}t open \u{201C}{}\u{201D}", ja: "「{}」を開けません", pt: "Não foi possível abrir \u{201C}{}\u{201D}", zh: "无法打开「{}」", name));
                }
            });
        }
        Do::TearTab(dir) => {
            if !hand_tab(owner, &dir) && let Err(e) = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(window_args(&dir)).spawn()) {
                post_boxed(owner, MSG_SAY, e.to_string());
            }
        }
        Do::OpenFiles { exe, files } => {
            std::thread::spawn(move || {
                let files: Vec<String> = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
                // never with more rights than the desktop's: an elevated window hands the start to the session's own token
                if !winrust_common::launch::open_files_with(&exe.to_string_lossy(), "", &files) {
                    let name = exe.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    post_boxed(owner, MSG_SAY, tf!("Не удаётся открыть «{}»", "Can\u{2019}t open \u{201C}{}\u{201D}", ja: "「{}」を開けません", pt: "Não foi possível abrir \u{201C}{}\u{201D}", zh: "无法打开「{}」", name));
                }
            });
        }
        Do::TabHop(i) => winrust_ui::window::post(owner, MSG_TAB_HOP, i, 0),
        Do::NetConnect(p) => {
            std::thread::spawn(move || {
                // a bare \\server asks for its login through IPC$ and lists the shares; a share or a folder in it opens the share
                let ok = match crate::files::unc_server(&p) {
                    Some(server) => crate::files::net_list_shares(hw(owner), &server),
                    None => crate::files::net_connect(hw(owner), &p),
                };
                post_boxed(owner, MSG_NET, (p, ok));
            });
        }
        Do::MapDrive => {
            std::thread::spawn(move || {
                crate::files::map_drive_dialog(hw(owner));
                post(owner, MSG_PLACES);
            });
        }
        Do::Clip { paths, cut } => _ = crate::sh::clip_set(h, &paths, cut),
        Do::Paste(dir) => defer(move || {
            if crate::zipx::split_zip(&dir).is_some() {
                return;
            }
            let Some((paths, cut)) = crate::sh::clip_get() else {
                crate::paste(hw(owner), &dir);
                post(owner, MSG_RELOAD);
                return;
            };
            if let Some(pending) = pending_conflict(&paths, &dir, cut, true) {
                post_boxed(owner, MSG_CONFLICT, pending);
                return;
            }
            crate::files::transfer(hw(owner), paths, dir, cut, true, Some(crate::jobs::Conflict::Rename));
            post(owner, MSG_RELOAD);
        }),
        Do::Shortcuts { dir, of } => defer(move || {
            let of = if of.is_empty() { crate::sh::clip_get().map(|c| c.0).unwrap_or_default() } else { of };
            if let Err(e) = crate::make_shortcuts(&dir, &of) {
                post_boxed(owner, MSG_SAY, e);
            }
            post(owner, MSG_RELOAD);
        }),
        Do::Delete { paths, .. } => defer(move || {
            crate::files::delete_to_bin(hw(owner), paths);
        }),
        Do::Purge { paths, .. } => defer(move || {
            // the window asked already; delete permanently in pure Rust with progress
            crate::files::purge_files(hw(owner), paths);
        }),
        Do::Props(p) => crate::properties(&p),
        Do::PropsOf(paths) => defer(move || crate::sh::properties_of(hw(owner), &paths)),
        Do::Undo => defer(move || undo_redo(owner, true)),
        Do::Redo => defer(move || undo_redo(owner, false)),
        Do::ItemMenu { dir, paths, at } => defer(move || {
            let at = at.map(|p| screen_of(owner, p));
            if !crate::shellmenu::offer(hw(owner), &dir, &paths, at) {
                // no bar, or it does not answer: the window shows its own menu
                post(owner, MSG_MENU_OWN);
            }
        }),
        Do::Drag(paths) => defer(move || {
            let mut dropped = false;
            match crate::real_paths(&paths) {
                Ok(real) if !real.is_empty() => {
                    dropped = crate::sh::drag(hw(owner), &real).unwrap_or(false);
                }
                Ok(_) => {}
                Err(e) => crate::warn(hw(owner), &e),
            }
            // the drag took the mouse button's release: the window is told, away from anything it has
            // SAFETY: a message to our own window, sent with no borrow of the host held.
            unsafe { SendMessageW(hw(owner), WM_LBUTTONUP, 0, -1 as LPARAM) };
            post(owner, MSG_DRAG_DONE);
            post(owner, MSG_RELOAD);
            if dropped {
                bin_left(owner, paths);
            }
        }),
        Do::DropOn { paths, to, copy } => defer(move || {
            if let Some(pending) = pending_conflict(&paths, &to, !copy, false) {
                post_boxed(owner, MSG_CONFLICT, pending);
                return;
            }
            crate::files::transfer(hw(owner), paths, to, !copy, false, Some(crate::jobs::Conflict::Rename));
            post(owner, MSG_RELOAD);
        }),
        Do::Transfer { paths, to, cut, from_clip, conflict } => defer(move || {
            crate::files::transfer(hw(owner), paths, to, cut, from_clip, Some(conflict));
            post(owner, MSG_RELOAD);
        }),
        Do::Zip { dir, paths } => {
            let base = if paths.len() == 1 { paths[0].file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { dir.file_name().map_or("Archive".into(), |n| n.to_string_lossy().into_owned()) };
            let dest = crate::jobs::free_name(&dir, &format!("{base}.zip"), false);
            crate::jobs::zip(owner, paths, dest);
        }
        Do::Extract { dir, paths } => {
            if crate::zipx::split_zip(&dir).is_some() {
                // out of an archive being looked into: next to the archive, in a new folder named after it
                if let Some((arc, names)) = crate::zip_names(&paths)
                    && let (Some(parent), Some(stem)) = (arc.parent(), arc.file_stem())
                {
                    let out = parent.join(stem);
                    let _ = crate::jobs::extract_selected(owner, arc, names, out);
                }
            } else {
                let _ = crate::jobs::extract(owner, paths, dir);
            }
        }
        Do::CopyPaths(paths) => crate::shellmenu::copy_paths_text(h, &paths),
        Do::Wallpaper(p) => crate::shellmenu::set_wallpaper(&p),
        Do::Pin(p) => toggle_pin(owner, &p),
        Do::MovePin { path, before } => move_pin(owner, &path, before.as_deref()),
        Do::Terminal(dir) => crate::shellmenu::terminal(&dir),
        Do::DiskUsage(dir) => {
            // WinRust Disk takes the drive letter and asks for admin rights itself
            let drive: String = dir.to_string_lossy().chars().take(2).collect();
            if let Some(exe) = crate::tool("winrust-disk") {
                let _ = std::process::Command::new(exe).arg(drive).spawn();
            }
        }
        Do::Sizes { dir, names } => crate::folder_sizes(h, dir, names),
        Do::Thumb { path, icon, size } => {
            let _ = thumbs_tx(owner).send(ThumbReq { era: crate::GEN.load(std::sync::atomic::Ordering::Relaxed), path, icon, size });
        }
        Do::Eject(_) => {}
        Do::JobCancel => _ = crate::jobs::cancel(),
        Do::JobPause(on) => crate::jobs::pause(on),
        Do::JobRetry(id) => crate::retry(owner, id),
        Do::JobForget(id) => drop(crate::jobs::take_retry(id)),
        Do::JobDrop(id) => crate::drop_queued(id),
        Do::Apps(file) => crate::openwith::gather(owner, file),
        Do::OpenWith { app, file } => crate::openwith::start_app(app, file),
        Do::BrowseApp(file) => crate::openwith::browse(file),
        Do::Navigated(dir) => {
            crate::shellwin::navigated(&dir);
            // the same folder listed again is watched already
            if WATCH.with_borrow(|w| w.as_ref().is_some_and(|(d, o, _)| *d == dir && *o == owner)) {
                return;
            }
            let w = crate::watch::Watch::start(&dir, move |e| winrust_ui::window::post(owner, MSG_WATCH, usize::from(e == crate::watch::Event::Gone), 0));
            WATCH.set(w.map(|w| (dir, owner, w)));
        }
        Do::Unwatch => WATCH.set(None),
        Do::SearchStop => crate::search::LATEST.store(0, std::sync::atomic::Ordering::Relaxed),
        Do::Start => {
            attach(owner);
            crate::pins::import_explorer_once();
            std::thread::spawn(move || {
                // SAFETY: COM for this thread: the shell is asked what it calls the types.
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
                }
                post_boxed(owner, MSG_NEWTYPES, super::newtypes::scan());
            });
            post(owner, MSG_REGISTER);
        }
        Do::Register => crate::shellwin::register(owner),
        Do::BinRestore(ids) => bin_work(owner, BinOp::Restore, ids),
        Do::BinPurge(ids) => bin_work(owner, BinOp::Purge, ids),
        Do::BinEmpty(ids) => bin_work(owner, BinOp::Empty, ids),
        Do::BinTake { ids, to } => {
            std::thread::spawn(move || {
                let done = crate::recycle::run_into(&ids, &to);
                post_boxed(owner, MSG_BIN_DONE, done);
            });
        }
    }
}

/// Checks if a local native transfer hits existing names in `to` so `Fm` can show its own dark dialog instead of `IFileOperation`.
fn pending_conflict(paths: &[PathBuf], to: &std::path::Path, cut: bool, from_clip: bool) -> Option<super::model::PendingTransfer> {
    if !crate::jobs::can_fast_copy(paths, to) || !crate::jobs::writable(to) || !crate::jobs::clashes(paths, to) {
        return None;
    }
    let clashes: Vec<String> = paths
        .iter()
        .filter_map(|p| {
            let n = p.file_name()?;
            let dst = to.join(n);
            (std::fs::symlink_metadata(&dst).is_ok() && !crate::jobs::is_itself(p, &dst)).then(|| n.to_string_lossy().into_owned())
        })
        .collect();
    (!clashes.is_empty()).then(|| super::model::PendingTransfer { paths: paths.to_vec(), to: to.to_path_buf(), cut, from_clip, clashes })
}

/// What is still to be seen gone for a window that had items of the bin dropped on a window of ours: (window, their `$R` files, until when).
static LEFT: std::sync::Mutex<Vec<(isize, Vec<PathBuf>, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

/// Items of the bin were dropped on a window of ours, which may be another process's (the desktop): that one puts them back on a worker
/// of its own. The window they came from lists the bin again as their `$R` files go. One watcher per window, for 30 seconds at most:
/// another drop in the meantime adds its files and the time to it, and a window that is gone ends it.
fn bin_left(owner: isize, data: Vec<PathBuf>) {
    use std::time::{Duration, Instant};
    let until = Instant::now() + Duration::from_secs(30);
    {
        let mut w = LEFT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(e) = w.iter_mut().find(|e| e.0 == owner) {
            e.1.extend(data);
            e.2 = until;
            return;
        }
        w.push((owner, data, until));
    }
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let mut w = LEFT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(i) = w.iter().position(|e| e.0 == owner) else { return };
            // SAFETY: a plain question about a window handle.
            if unsafe { IsWindow(hw(owner)) } == 0 || Instant::now() > w[i].2 {
                w.remove(i);
                return;
            }
            let before = w[i].1.len();
            w[i].1.retain(|p| std::fs::symlink_metadata(p).is_ok());
            let (changed, done) = (w[i].1.len() != before, w[i].1.is_empty());
            if done {
                w.remove(i);
            }
            drop(w);
            if changed {
                post(owner, MSG_RELOAD);
            }
            if done {
                return;
            }
        }
    });
}

/// Ctrl+Z / Ctrl+Y: what came of it is said to the window (a refusal says why), and the folder is listed again.
fn undo_redo(owner: isize, undo: bool) {
    let r = if undo { crate::undo::undo(hw(owner)) } else { crate::undo::redo(hw(owner)) };
    post_boxed(owner, MSG_SAY, r.unwrap_or_else(|e| e));
    post(owner, MSG_RELOAD);
}

/// The Recycle Bin's work (restoring, deleting for good) on a worker: a bin of thousands of files takes seconds, and the window keeps
/// drawing. The window is told how it went.
fn bin_work(owner: isize, op: BinOp, ids: Vec<PathBuf>) {
    std::thread::spawn(move || {
        let done = crate::recycle::run(op, &ids);
        post_boxed(owner, MSG_BIN_DONE, done);
    });
}

/// Posts `v`, boxed, as the `wp` of `msg` to the window `owner` (the window takes it back with `Box::from_raw`). When the post fails
/// (the window is gone) the box is taken back here: `true` when it was posted.
pub(crate) fn post_boxed<T>(owner: isize, msg: u32, v: T) -> bool {
    let p = Box::into_raw(Box::new(v));
    // SAFETY: a post to a window; the box is the receiver's once it is posted, ours again when it was not.
    if unsafe { PostMessageW(hw(owner), msg, p as usize, 0) } == 0 {
        drop(unsafe { Box::from_raw(p) });
        return false;
    }
    true
}

/// Looks for `q` on a thread of its own (a walk, or the services and a look at every hit): the window stays alive meanwhile.
pub fn search(owner: isize, seq: u32, dir: PathBuf, q: String, scope: Option<crate::search::Scope>) {
    use std::sync::atomic::Ordering::Relaxed;
    crate::search::LATEST.store(seq, Relaxed);
    std::thread::spawn(move || {
        let found = crate::search_rows(&dir, &q, scope, &|| crate::search::LATEST.load(Relaxed) != seq);
        post_boxed(owner, MSG_FOUND, (seq, found));
    });
}

/// Reads the Recycle Bin of every drive on a thread of its own: a big one takes seconds.
pub fn read_bin(owner: isize, seq: u32) {
    std::thread::spawn(move || {
        let items = crate::recycle::list();
        post_boxed(owner, MSG_BIN_ITEMS, (seq, items));
    });
}

/// The command line of a window on `dir` (the places that are no folders have their own words).
fn window_args(dir: &std::path::Path) -> Vec<std::ffi::OsString> {
    if dir == super::model::pc_dir() {
        vec!["shell:MyComputerFolder".into()]
    } else if dir == super::model::bin_dir() {
        vec!["--bin".into()]
    } else {
        vec![dir.into()]
    }
}

/// Hands the tab to the file manager window under the pointer (not `owner`); false when there is none, or it did not take it.
fn hand_tab(owner: isize, dir: &std::path::Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        System::DataExchange::COPYDATASTRUCT,
        UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetClassNameW, GetCursorPos, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WindowFromPoint},
    };
    let mut text: Vec<u16> = dir.as_os_str().encode_wide().collect();
    // SAFETY: plain queries about the window under the pointer; the data lives until the send returns.
    unsafe {
        let mut at = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut at) == 0 {
            return false;
        }
        let w = GetAncestor(WindowFromPoint(at), GA_ROOT);
        let mut class = [0u16; 32];
        let n = GetClassNameW(w, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        if w.is_null() || w == hw(owner) || String::from_utf16_lossy(&class[..n]) != super::CLASS {
            return false;
        }
        let cds = COPYDATASTRUCT { dwData: COPY_TAB, cbData: (text.len() * 2) as u32, lpData: text.as_mut_ptr().cast() };
        let mut taken = 0;
        SendMessageTimeoutW(w, WM_COPYDATA, owner as WPARAM, (&raw const cds) as LPARAM, SMTO_ABORTIFHUNG, 2000, &mut taken) != 0 && taken == 1
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// the places of the sidebar

/// A pinned network folder (its server may be away: it is not asked of anything).
fn on_a_share(p: &std::path::Path) -> bool {
    p.to_string_lossy().starts_with(r"\\") && !p.to_string_lossy().starts_with(r"\\?\")
}

/// What a pin is called and its icon: a standard folder (`dirs`: `pins::known_dirs`) has a name of its own.
pub(super) fn pin_title(p: &std::path::Path, dirs: &[Option<PathBuf>]) -> (String, IconKind) {
    // in the order of `pins::known_dirs`
    let known = [
        (t!("Рабочий стол", "Desktop", ja: "デスクトップ", pt: "Área de Trabalho", zh: "桌面"), Special::Desktop),
        (t!("Загрузки", "Downloads", ja: "ダウンロード", pt: "Downloads", zh: "下载"), Special::Downloads),
        (t!("Документы", "Documents", ja: "ドキュメント", pt: "Documentos", zh: "文档"), Special::Documents),
        (t!("Изображения", "Pictures", ja: "ピクチャ", pt: "Imagens", zh: "图片"), Special::Pictures),
        (t!("Музыка", "Music", ja: "ミュージック", pt: "Música", zh: "音乐"), Special::Music),
        (t!("Видео", "Videos", ja: "ビデオ", pt: "Vídeos", zh: "视频"), Special::Videos),
    ];
    match dirs.iter().position(|d| d.as_ref().is_some_and(|d| crate::pins::same(d, p))) {
        Some(i) => (known[i].0.to_string(), IconKind::Folder(Some(known[i].1))),
        None if on_a_share(p) => (p.to_string_lossy().trim_end_matches('\\').rsplit('\\').next().unwrap_or_default().to_string(), IconKind::Drive(DriveKind::Net)),
        None => (p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned()), IconKind::Folder(None)),
    }
}

/// Home, the folders pinned to Quick access (the user's known folders among them), and the drives with how full they are.
pub fn places() -> Places {
    let mut quick = Vec::new();
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    if home.is_dir() {
        quick.push(Place { title: t!("Главная", "Home", ja: "ホーム", pt: "Início", zh: "主页").into(), path: home, icon: IconKind::Home, pinned: false });
    }
    let dirs = crate::pins::known_dirs();
    for p in crate::pins::pins() {
        // a pinned network folder stays in the list while its server is away (asking a share whether it is a folder would stall the window)
        if on_a_share(&p) || p.is_dir() {
            let (title, icon) = pin_title(&p, &dirs);
            quick.push(Place { title, path: p, icon, pinned: true });
        }
    }
    Places::new(quick, drives())
}

fn drives() -> Vec<DriveInfo> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
    let mut out = Vec::new();
    // SAFETY: plain queries with NUL-terminated names and buffers of the sizes given.
    unsafe {
        let mask = GetLogicalDrives();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = format!("{letter}:\\");
            let rootw = crate::w(&root);
            let ty = GetDriveTypeW(rootw.as_ptr());
            if ty == 4 {
                // a mapped network drive: listed without its volume label and size, they would stall the window while a share is down;
                // the share it stands for is in this PC's own table and answers at once
                let (local, mut remote) = (crate::w(&format!("{letter}:")), [0u16; 512]);
                let mut len = remote.len() as u32;
                let known = windows_sys::Win32::NetworkManagement::WNet::WNetGetConnectionW(local.as_ptr(), remote.as_mut_ptr(), &mut len) == 0;
                let share = known.then(|| share_title(&crate::wstr(remote.as_ptr()))).flatten();
                out.push(DriveInfo {
                    root: PathBuf::from(root),
                    label: share.map_or_else(|| tf!("Сетевой диск ({}:)", "Network Drive ({}:)", ja: "ネットワーク ドライブ ({}:)", pt: "Unidade de rede ({}:)", zh: "网络驱动器（{}:）", letter), |s| format!("{s} ({letter}:)")),
                    kind: DriveKind::Net,
                    fs: String::new(),
                    total: 0,
                    free: 0,
                    removable: false,
                });
                continue;
            }
            if !matches!(ty, 2 | 3) {
                continue;
            }
            let (mut label, mut fs) = ([0u16; 64], [0u16; 32]);
            let ok = GetVolumeInformationW(rootw.as_ptr(), label.as_mut_ptr(), 64, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), 32);
            let (name, fs) = if ok != 0 { (crate::wstr(label.as_ptr()), crate::wstr(fs.as_ptr())) } else { (String::new(), String::new()) };
            let (mut free, mut total) = (0u64, 0u64);
            let cap = GetDiskFreeSpaceExW(rootw.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) != 0 && total > 0;
            let removable = ty == 2;
            // a fixed disk is a hard disk when its volume says seeking costs time (the copier asks the same), else a flash disk
            let kind = if removable { DriveKind::Usb } else if crate::jobs::seek_penalty(std::path::Path::new(&root)) { DriveKind::Hdd } else { DriveKind::Ssd };
            let base =if !name.is_empty() {
                name
            } else if removable {
                t!("USB-накопитель", "USB Drive", ja: "USB ドライブ", pt: "Unidade USB", zh: "USB 驱动器").into()
            } else {
                t!("Локальный диск", "Local Disk", ja: "ローカル ディスク", pt: "Disco local", zh: "本地磁盘").into()
            };
            out.push(DriveInfo {
                root: PathBuf::from(root),
                label: format!("{base} ({letter}:)"),
                kind,
                fs,
                total: if cap { total } else { 0 },
                free: if cap { free } else { 0 },
                removable,
            });
        }
    }
    out
}

/// `\\server\share` as Explorer names a drive mapped to it: `share (\\server)`.
pub(crate) fn share_title(remote: &str) -> Option<String> {
    let (server, share) = remote.strip_prefix(r"\\")?.trim_end_matches('\\').split_once('\\')?;
    (!server.is_empty() && !share.is_empty()).then(|| format!(r"{share} (\\{server})"))
}

// ---------------------------------------------------------------------------------------------------------------------
// the picture worker

struct ThumbReq {
    era: u32,
    path: PathBuf,
    icon: bool,
    size: i32,
}

fn thumbs_tx(owner: isize) -> &'static Sender<ThumbReq> {
    static TX: OnceLock<Sender<ThumbReq>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<ThumbReq>();
        // Four workers: a folder seen for the first time has its pictures made one by one by their handlers (3D models, videos, folders
        // made of their contents), and with one worker the last picture waited for all the others. They share the queue; the one that
        // waits for work holds its lock while it does, and the others wait behind it (#757).
        let shared = std::sync::Arc::new(std::sync::Mutex::new((rx, super::thumbcache::Pending::default())));
        for _ in 0..4 {
        let shared = shared.clone();
        std::thread::spawn(move || {
            use windows::Win32::{
                System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
                UI::Shell::{SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY},
            };
            // SAFETY: COM for this worker thread; the shell's image factory is asked about one path at a time.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                // what was asked while a picture was being made is a new burst, and the newest burst goes first: after a fast scroll
                // the rows in view now are done before the ones that were in view a moment ago (see thumbcache::Pending)
                loop {
                    let next = {
                        let mut g = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        let (rx, pending) = &mut *g;
                        if pending.is_empty() {
                            let Ok(first) = rx.recv() else { break };
                            pending.push_burst(std::iter::once(first).chain(rx.try_iter()));
                        } else {
                            pending.push_burst(rx.try_iter());
                        }
                        pending.pop()
                    };
                    let Some(r) = next else { continue };
                    if r.era != crate::GEN.load(std::sync::atomic::Ordering::Relaxed) {
                        continue;
                    }
                    let flags = SIIGBF_BIGGERSIZEOK | if r.icon { SIIGBF_ICONONLY } else { SIIGBF_THUMBNAILONLY };
                    let Some((w, h, px)) = shell_image(&r.path, r.size, flags) else { continue };
                    post_boxed(owner, MSG_THUMB, ThumbMsg { era: r.era, icon: r.icon, path: r.path, w, h, px });
                }
            }
        });
        }
        tx
    })
}

/// The picture the shell has for the file at `path` (a program's icon, a picture itself), `size` pixels or bigger, as premultiplied
/// BGRA: what the picture worker asks for a row, for one file (the icons of the "Choose an app" window). The caller's thread has COM.
pub(crate) fn shell_picture(path: &std::path::Path, size: i32) -> Option<(i32, i32, Vec<u32>)> {
    shell_image(path, size, windows::Win32::UI::Shell::SIIGBF_BIGGERSIZEOK)
}

/// [`shell_picture`] with the shell's flags: a thumbnail only, an icon only. The one way a picture of a file is made (the
/// rows of this window, the desktop's icons).
pub(crate) fn shell_image(path: &std::path::Path, size: i32, flags: windows::Win32::UI::Shell::SIIGBF) -> Option<(i32, i32, Vec<u32>)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{
            Foundation::SIZE,
            UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName},
        },
        core::PCWSTR,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a NUL-terminated path that outlives the call; the bitmap is ours to read and delete.
    unsafe {
        let f = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide.as_ptr()), None).ok()?;
        let bmp = f.GetImage(SIZE { cx: size, cy: size }, flags).ok()?;
        let got = pixels_of(bmp.0);
        DeleteObject(bmp.0);
        got
    }
}

/// The pixels of a 32-bit bitmap as premultiplied BGRA (a thumbnail with no alpha at all is opaque).
unsafe fn pixels_of(bmp: *mut c_void) -> Option<(i32, i32, Vec<u32>)> {
    // SAFETY: the bitmap is read through GetDIBits into a buffer of exactly width * height pixels.
    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        if GetObjectW(bmp, size_of::<BITMAP>() as i32, (&raw mut bm).cast()) == 0 || bm.bmWidth <= 0 || bm.bmHeight == 0 {
            return None;
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
        let mut px = vec![0u32; (w * h) as usize];
        let dc = GetDC(std::ptr::null_mut());
        let n = GetDIBits(dc, bmp, 0, h as u32, px.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(std::ptr::null_mut(), dc);
        if n == 0 {
            return None;
        }
        if px.iter().all(|p| p >> 24 == 0) {
            px.iter_mut().for_each(|p| *p |= 0xff00_0000);
        } else if px.iter().any(|p| {
            let a = p >> 24;
            (p >> 16 & 255) > a || (p >> 8 & 255) > a || (p & 255) > a
        }) {
            // straight alpha: premultiplied for Direct2D
            for p in &mut px {
                let a = *p >> 24;
                let m = |s: u32| ((*p >> s & 255) * a + 127) / 255;
                *p = a << 24 | m(16) << 16 | m(8) << 8 | m(0);
            }
        }
        Some((w, h, px))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    use super::*;

    static DROPPED: AtomicUsize = AtomicUsize::new(0);

    struct Counted;

    impl Drop for Counted {
        fn drop(&mut self) {
            DROPPED.fetch_add(1, Relaxed);
        }
    }

    #[test]
    fn a_mapped_drive_is_named_after_its_share() {
        assert_eq!(share_title(r"\\nas\leo").as_deref(), Some(r"leo (\\nas)"));
        assert_eq!(share_title(r"\\nas\leo\").as_deref(), Some(r"leo (\\nas)"));
        assert_eq!(share_title(r"\\nas"), None);
        assert_eq!(share_title("leo"), None);
    }

    #[test]
    fn a_boxed_message_that_could_not_be_posted_is_taken_back_and_freed() {
        // 1 is no window: the post fails, and the box is not left behind
        assert!(!post_boxed(1, MSG_BIN_DONE, Counted));
        assert_eq!(DROPPED.load(Relaxed), 1);
    }
}
