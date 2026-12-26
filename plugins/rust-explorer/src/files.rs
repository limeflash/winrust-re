//! What is done with files, by the file manager and the desktop: open (in our photo viewer or video player, or the file's app), run as
//! administrator, properties, a new folder or file, paste, and things inside a .zip taken out as real files first.

use super::*;

pub(crate) const WM_JOB: u32 = WM_APP + 5; // jobs.rs worker finished: wp = Box<jobs::End> (how it ended)

/// Our own tools installed by the launcher (photoview, videoview, winrust-disk; the terminal is `winrust_common::terminal`): the exe in Program Files, None when not installed.
pub(crate) fn tool(name: &str) -> Option<PathBuf> {
    let pf = winrust_common::system::program_files();
    // the disk map: a copy installed under its old name (wiztree) stays in use until the next update moves it
    if name == winrust_common::disk::NAME {
        return winrust_common::disk::exe_in(&pf);
    }
    let p = pf.join(name).join(format!("{name}.exe"));
    p.is_file().then_some(p)
}

/// `\\server\share` of a path that starts with one (no `\\?\` or `\\.\` form), the part Windows connects to.
pub(crate) fn unc_share(p: &Path) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    match p.components().next()? {
        Component::Prefix(pf) => match pf.kind() {
            Prefix::UNC(server, share) if !share.is_empty() => Some(PathBuf::from(format!(r"\\{}\{}", server.to_string_lossy(), share.to_string_lossy()))),
            _ => None,
        },
        _ => None,
    }
}

/// Opens the share `\\server\share` that `p` is on, and Windows asks for the login when the share needs one (#23). Blocks while the
/// server answers and the box is open: call it on a thread of its own. True when `p` is a folder afterwards.
pub(crate) fn net_connect(h: HWND, p: &Path) -> bool {
    use windows_sys::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_DISK, WNetAddConnection3W};
    let Some(share) = unc_share(p) else { return false };
    let mut name = w(&share.to_string_lossy());
    // SAFETY: a zeroed NETRESOURCEW with only the type and the remote name set, which stays alive during the call.
    unsafe {
        let mut rn: NETRESOURCEW = std::mem::zeroed();
        rn.dwType = RESOURCETYPE_DISK;
        rn.lpRemoteName = name.as_mut_ptr();
        WNetAddConnection3W(h as _, &rn, ptr::null(), ptr::null(), CONNECT_INTERACTIVE | CONNECT_TEMPORARY);
    }
    p.is_dir()
}

/// Server of a bare `\\server` (or `\\server\`): no share part. Such a path lists the server's shares (#764).
pub(crate) fn unc_server(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let rest = s.strip_prefix(r"\\")?;
    if rest.starts_with('?') || rest.starts_with('.') { return None; }
    let rest = rest.trim_end_matches('\\');
    if rest.is_empty() || rest.contains(['\\', '/']) { return None; }
    Some(rest.to_string())
}

/// Server of a `\\server\share` root (not a folder inside the share): the folder above such a root is `\\server`.
pub(crate) fn unc_root_server(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let rest = s.trim_end_matches('\\').strip_prefix(r"\\")?;
    if rest.starts_with('?') || rest.starts_with('.') { return None; }
    let (server, share) = rest.split_once('\\')?;
    if server.is_empty() || share.is_empty() || share.contains(['\\', '/']) { return None; }
    Some(server.to_string())
}

/// The disk shares of `server` (hidden and admin shares left out), sorted. None = the server did not answer.
pub(crate) fn shares_of(server: &str) -> Option<Vec<String>> {
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    use windows_sys::Win32::NetworkManagement::NetManagement::{MAX_PREFERRED_LENGTH, NetApiBufferFree};
    use windows_sys::Win32::Storage::FileSystem::{NetShareEnum, SHARE_INFO_1, STYPE_DISKTREE, STYPE_MASK, STYPE_SPECIAL};
    let name = w(&format!(r"\\{server}"));
    let (mut out, mut resume) = (Vec::new(), 0u32);
    loop {
        let mut buf: *mut u8 = ptr::null_mut();
        let (mut read, mut total) = (0u32, 0u32);
        // SAFETY: the server name is NUL-terminated; the buffer the call allocates is read for `read` items and freed with NetApiBufferFree.
        let rc = unsafe { NetShareEnum(name.as_ptr(), 1, &mut buf, MAX_PREFERRED_LENGTH, &mut read, &mut total, &mut resume) };
        if !buf.is_null() {
            if rc == 0 || rc == ERROR_MORE_DATA {
                for it in unsafe { std::slice::from_raw_parts(buf as *const SHARE_INFO_1, read as usize) } {
                    let ty = it.shi1_type;
                    if ty & STYPE_MASK != STYPE_DISKTREE || ty & STYPE_SPECIAL != 0 || it.shi1_netname.is_null() { continue; }
                    let n = wstr(it.shi1_netname);
                    if !n.is_empty() && !n.ends_with('$') { out.push(n); }
                }
            }
            unsafe { NetApiBufferFree(buf as _) };
        }
        if rc == 0 { break; }
        if rc != ERROR_MORE_DATA { return None; }
    }
    out.sort_by_key(|a| a.to_lowercase());
    Some(out)
}

/// The last share list asked for, and when: `\\server` is listed again on a reload and when going up from a share, and that must not
/// wait on the network (the list a connect just made is used for a little while).
static SHARES: std::sync::Mutex<Option<(String, std::time::Instant, Vec<String>)>> = std::sync::Mutex::new(None);

fn remember_shares(server: &str, v: &[String]) {
    if let Ok(mut g) = SHARES.lock() { *g = Some((server.to_string(), std::time::Instant::now(), v.to_vec())); }
}

/// [`shares_of`], but what the connect (or the last listing) found a few seconds ago is taken as it is.
pub(crate) fn shares_of_cached(server: &str) -> Option<Vec<String>> {
    if let Ok(g) = SHARES.lock()
        && let Some((s, at, v)) = g.as_ref()
        && s.eq_ignore_ascii_case(server) && at.elapsed().as_secs() < 30
    {
        return Some(v.clone());
    }
    let v = shares_of(server)?;
    remember_shares(server, &v);
    Some(v)
}

/// Connects to `\\server` (its IPC$, which asks for a login when the server wants one) and lists its shares. Blocks while the server
/// answers and the box is open: call it on a thread of its own. True when the shares could be listed.
pub(crate) fn net_list_shares(h: HWND, server: &str) -> bool {
    use windows_sys::Win32::NetworkManagement::WNet::{CONNECT_INTERACTIVE, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_ANY, WNetAddConnection3W};
    let mut name = w(&format!(r"\\{server}\IPC$"));
    // SAFETY: a zeroed NETRESOURCEW with only the type and the remote name set, which stays alive during the call.
    let rc = unsafe {
        let mut rn: NETRESOURCEW = std::mem::zeroed();
        rn.dwType = RESOURCETYPE_ANY;
        rn.lpRemoteName = name.as_mut_ptr();
        WNetAddConnection3W(h as _, &rn, ptr::null(), ptr::null(), CONNECT_INTERACTIVE | CONNECT_TEMPORARY)
    };
    if rc != 0 && rc != 1219 { return false; } // 1219 = ERROR_SESSION_CREDENTIAL_CONFLICT: an older login may still work
    match shares_of(server) {
        Some(v) => { remember_shares(server, &v); true }
        None => false,
    }
}

/// Windows' own "Map Network Drive" dialog, owned by `h` (#23). Blocks until it is closed: call it on a thread of its own.
/// True when a drive was connected.
pub(crate) fn map_drive_dialog(h: HWND) -> bool {
    use windows_sys::Win32::NetworkManagement::WNet::{RESOURCETYPE_DISK, WNetConnectionDialog};
    // SAFETY: COM for this thread (the dialog is the shell's wizard), then a plain call with our own window as the owner.
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        WNetConnectionDialog(h as _, RESOURCETYPE_DISK) == 0
    }
}

/// Same list as photoview's EXTS.
pub(crate) fn is_pic(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["jpg", "jpeg", "jfif", "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "avif"].contains(&e.to_ascii_lowercase().as_str()))
}

/// Same list as videoview's EXTS (the one the thumbnails use, `fm::look::is_video`; a test keeps the three in step).
pub(crate) fn is_vid(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| fm::look::is_video(&e.to_ascii_lowercase()))
}

/// Our own viewer for a file, by the name of its tool: the photo viewer for a picture, the video player for a video.
pub(crate) fn viewer_for(p: &std::path::Path) -> Option<&'static str> {
    if is_pic(p) { Some("photoview") } else if is_vid(p) { Some("videoview") } else { None }
}

pub(crate) fn properties(path: &Path) {
    let (f, v) = (w(&path.to_string_lossy()), w("properties"));
    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = 0x0C; // SEE_MASK_INVOKEIDLIST
    sei.lpVerb = v.as_ptr(); sei.lpFile = f.as_ptr(); sei.nShow = SW_SHOW;
    unsafe { ShellExecuteExW(&mut sei) };
}

/// New folder / new empty file with a free name ("New folder", "New folder (2)", ...).
pub(crate) fn new_entry(dir: &Path, base: &str, folder: bool) {
    let _ = new_entry_named(dir, base, folder);
}

/// [`new_entry`] that says what the new item is called.
pub(crate) fn new_entry_named(dir: &Path, base: &str, folder: bool) -> Option<String> {
    if zipx::split_zip(dir).is_some() { return None; }
    // the name is claimed by creating it (create_new / create_dir): a file another program made meanwhile is not truncated, the next name is tried
    let want = dir.join(base);
    let path = if folder { jobs::create_free_dir(&want).ok()? } else { jobs::create_free_file(&want).ok()?.1 };
    undo::record_made(&path, folder);
    path.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// A shortcut to each of `targets` in the folder `dir`, named as Explorer names them ("a - Shortcut.lnk"), over nothing. The first
/// failure is told after the others have been made.
pub(crate) fn make_shortcuts(dir: &Path, targets: &[PathBuf]) -> Result<(), String> {
    use windows::{
        Win32::{System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile}, UI::Shell::{IShellLinkW, ShellLink}},
        core::{Interface, PCWSTR},
    };
    let mut failed = None;
    for target in targets {
        let name = target.file_name().unwrap_or(target.as_os_str()).to_string_lossy();
        // a drive has no name of its own: its letter
        let name = name.trim_end_matches(['\\', ':']);
        let file = jobs::free_name(dir, &tf!("{} — ярлык.lnk", "{} - Shortcut.lnk", ja: "{} - ショートカット.lnk", pt: "{} - Atalho.lnk", zh: "{} - 快捷方式.lnk", name), false);
        let (path, start, link_file) = (w(&target.to_string_lossy()), target.parent().map(|p| w(&p.to_string_lossy())), w(&file.to_string_lossy()));
        // SAFETY: a shell link object of this thread, filled with NUL-terminated paths that outlive the calls, and saved.
        let made = unsafe {
            CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER).and_then(|l| {
                l.SetPath(PCWSTR(path.as_ptr()))?;
                if let Some(d) = &start {
                    l.SetWorkingDirectory(PCWSTR(d.as_ptr()))?;
                }
                l.cast::<IPersistFile>()?.Save(PCWSTR(link_file.as_ptr()), true)
            })
        };
        match made {
            Ok(()) => undo::record_made(&file, false),
            Err(e) => _ = failed.get_or_insert_with(|| e.message()),
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Pastes what is on the system clipboard (files copied or cut here or in any other file manager, or items with no file path that
/// Explorer copied out of a .zip or a phone).
/// All local filesystem copies, moves, and folder merges run in our native Rust engine (`jobs.rs`); only non-filesystem shell items
/// (phones/RDP virtual files) or destinations requiring UAC elevation fall back to the shell.
pub(crate) fn paste(h: HWND, dir: &PathBuf) {
    if zipx::split_zip(dir).is_some() { return; } // an archive is read-only here
    let Some((paths, cut)) = sh::clip_get() else {
        // no file paths: shell items (copied in Explorer from a .zip or a phone) are copied by the shell, anything else is ignored
        if let Err(e) = sh::paste_items(h, dir)
            && e.code() != windows::Win32::Foundation::E_ABORT
        {
            warn(h, &e.message());
        }
        return;
    };
    transfer(h, paths, dir.clone(), cut, true, None);
}

/// Transfers `paths` into `dir` (`cut` = move, `from_clip` = clear clipboard on completion when cut) using our native Rust engine.
/// If `conflict` is `None` and a name clash exists, prompts natively (never `IFileOperation` / `OperationStatusWindow`).
pub(crate) fn transfer(h: HWND, paths: Vec<PathBuf>, dir: PathBuf, cut: bool, from_clip: bool, conflict: Option<jobs::Conflict>) {
    if zipx::split_zip(&dir).is_some() || paths.is_empty() { return; }
    // the clipboard keeps a cut until it has arrived: pasting it again meanwhile must not move the same files a second time
    if cut && from_clip && on_its_way(&paths) { return; }
    if jobs::can_fast_copy(&paths, &dir) && jobs::writable(&dir) {
        if cut && paths.iter().all(|p| p.file_name().is_some_and(|n| jobs::is_itself(p, &dir.join(n)))) {
            return;
        }
        let chosen = match conflict {
            Some(c) => c,
            None if jobs::clashes(&paths, &dir) => {
                let Some(c) = ask_conflict_win32(h, &paths, &dir) else { return };
                c
            }
            None => jobs::Conflict::Rename,
        };
        if jobs::busy() {
            enqueue(Queued {
                id: 0,
                h: h as isize,
                label: jobs::named(&paths, cut).0,
                paths,
                dir,
                cut,
                from_clip,
                conflict: chosen,
                again: None,
            });
            return;
        }
        start_transfer(h as isize, paths, dir, cut, from_clip, chosen);
        return;
    }
    if undo::shell_paste(h, cut, &paths, &dir).is_ok() && cut && from_clip {
        sh::clip_clear();
    }
}

/// Native Win32 conflict prompt for callers without a custom `winrust-ui` dialog (desktop / folder shell-menu paste).
/// Yes = Replace/Merge, No = Keep both (rename), Cancel = Abort.
fn ask_conflict_win32(h: HWND, paths: &[PathBuf], dir: &Path) -> Option<jobs::Conflict> {
    let clashes: Vec<String> = paths
        .iter()
        .filter_map(|p| {
            let n = p.file_name()?;
            let dst = dir.join(n);
            (fs::symlink_metadata(&dst).is_ok() && !jobs::is_itself(p, &dst)).then(|| n.to_string_lossy().into_owned())
        })
        .collect();
    let msg = match clashes.as_slice() {
        [one] => tf!(
            "В папке назначения уже есть «{}».\n\nДа — заменить/объединить\nНет — сохранить оба\nОтмена — отменить",
            "\u{201C}{}\u{201D} already exists in this folder.\n\nYes — Replace / merge\nNo — Keep both\nCancel — Cancel",
            one
        ),
        many => tf!(
            "В папке назначения уже есть совпадающих объектов: {}.\n\nДа — заменить/объединить\nНет — сохранить оба\nОтмена — отменить",
            "{} items already exist in this folder.\n\nYes — Replace / merge\nNo — Keep both\nCancel — Cancel",
            many.len()
        ),
    };
    // SAFETY: NUL-terminated UTF-16 strings outliving MessageBoxW.
    let ans = unsafe { MessageBoxW(h, w(&msg).as_ptr(), w("WinRust Explorer").as_ptr(), MB_YESNOCANCEL | MB_ICONQUESTION | MB_DEFBUTTON3) };
    match ans {
        IDYES => Some(jobs::Conflict::Replace),
        IDNO => Some(jobs::Conflict::Rename),
        _ => None,
    }
}

/// Native confirmation for permanent deletion on desktop (`Shift+Del`) or drives without a Recycle Bin.
pub(crate) fn confirm_purge(h: HWND, paths: &[PathBuf]) -> bool {
    let msg = match paths {
        [one] => {
            let name = one.file_name().map_or_else(|| one.display().to_string(), |n| n.to_string_lossy().into_owned());
            tf!("Удалить «{}» навсегда?\nВосстановить его потом не получится.", "Delete \u{201C}{}\u{201D} permanently?\nThis can\u{2019}t be undone.", name)
        }
        many => tf!("Удалить навсегда объектов: {}?\nВосстановить их потом не получится.", "Delete {} items permanently?\nThis can\u{2019}t be undone.", many.len()),
    };
    // SAFETY: NUL-terminated UTF-16 strings outliving MessageBoxW.
    unsafe { MessageBoxW(h, w(&msg).as_ptr(), w("WinRust Explorer").as_ptr(), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES }
}

/// Moves `paths` to the Recycle Bin using our pure-Rust engine (`$Recycle.Bin\<SID>` `$I` + `$R`), never invoking `IFileOperation` or `explorer.exe`.
/// For drives without a Recycle Bin (e.g. network shares), asks before permanently deleting in pure Rust.
pub(crate) fn delete_to_bin(h: HWND, paths: Vec<PathBuf>) {
    let files: Vec<PathBuf> = paths.into_iter().filter(|p| !recycle::is_bin(p)).collect();
    if files.is_empty() {
        return;
    }
    if files.iter().all(|p| recycle::bin_folder_of(p).is_some()) {
        if !jobs::recycle(h as isize, files.clone()) {
            // A transfer job is already running: recycle on a lightweight background thread so Delete stays responsive and never calls IFileOperation.
            let owner = h as isize;
            std::thread::spawn(move || {
                let mut binned = Vec::with_capacity(files.len());
                let mut failed = false;
                for p in &files {
                    match recycle::send_one(p, &|| false) {
                        Ok(it) => binned.push(it),
                        Err(_) => failed = true,
                    }
                }
                if !failed && !binned.is_empty() {
                    undo::record_binned(binned);
                } else if !binned.is_empty() {
                    undo::record_unsupported();
                }
                recycle::ask_state(|| {});
                let msg = if crate::desk() { WM_APP } else { fm::live::MSG_RELOAD };
                unsafe { PostMessageW(owner as HWND, msg, 0, 0) };
            });
        }
        return;
    }
    if confirm_purge(h, &files) {
        purge_files(h, files);
    }
}

/// Permanently deletes `paths` using our pure-Rust engine (`jobs::purge` / `recycle::remove_all`), never invoking `IFileOperation` or `explorer.exe`.
pub(crate) fn purge_files(h: HWND, paths: Vec<PathBuf>) {
    let files: Vec<PathBuf> = paths.into_iter().filter(|p| !recycle::is_bin(p)).collect();
    if files.is_empty() {
        return;
    }
    if !jobs::purge(h as isize, files.clone()) {
        let owner = h as isize;
        std::thread::spawn(move || {
            undo::record_unsupported();
            for p in &files {
                let _ = recycle::remove_all(p);
            }
            let msg = if crate::desk() { WM_APP } else { fm::live::MSG_RELOAD };
            unsafe { PostMessageW(owner as HWND, msg, 0, 0) };
        });
    }
}

/// The clipboard is emptied when a move has arrived (cut_finished, from WM_JOB), not before: a failed or cancelled move keeps its cut.
fn start_transfer(h: isize, paths: Vec<PathBuf>, dir: PathBuf, cut: bool, from_clip: bool, conflict: jobs::Conflict) -> bool {
    if cut && from_clip { *PENDING_CUT.lock().unwrap() = paths.clone(); }
    let started = jobs::transfer(h, paths, dir, cut, conflict);
    if !started && cut && from_clip { PENDING_CUT.lock().unwrap().clear(); }
    started
}

/// A paste that came while a job was running, or the rest of a failed one that is to be tried again (`again`).
struct Queued { id: u64, h: isize, label: String, paths: Vec<PathBuf>, dir: PathBuf, cut: bool, from_clip: bool, conflict: jobs::Conflict, again: Option<Box<dyn FnOnce(isize) -> bool + Send>> }

impl Queued {
    #[cfg(test)]
    fn new(h: isize, paths: Vec<PathBuf>, dir: PathBuf, cut: bool) -> Self {
        Queued { id: 0, h, label: jobs::named(&paths, cut).0, paths, dir, cut, from_clip: true, conflict: jobs::Conflict::Rename, again: None }
    }
}

static QUEUE: std::sync::Mutex<Vec<Queued>> = std::sync::Mutex::new(Vec::new());

/// A row of the queue as the window lists it: its number, "Moving Screenshots", and the folder it goes into (empty for an archive).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Wait { pub id: u64, pub label: String, pub to: PathBuf }

fn enqueue(q: Queued) {
    static ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    QUEUE.lock().unwrap().push(Queued { id: ID.fetch_add(1, Relaxed), ..q });
}

/// How many pastes wait for the running job.
pub(crate) fn waiting() -> usize {
    QUEUE.lock().unwrap().len()
}

/// What waits for the running job, in its order.
pub(crate) fn queue() -> Vec<Wait> {
    QUEUE.lock().unwrap().iter().map(|q| Wait { id: q.id, label: q.label.clone(), to: q.dir.clone() }).collect()
}

/// Takes one of them out of the queue. Nothing of its was touched yet, and a cut stays on the clipboard.
pub(crate) fn drop_queued(id: u64) {
    QUEUE.lock().unwrap().retain(|q| q.id != id);
}

/// Forgets the pastes that wait (Cancel, the window closing). Nothing of theirs was touched yet.
pub(crate) fn drop_waiting() {
    QUEUE.lock().unwrap().clear();
}

/// Retry: goes on with what the job `id` could not do, now or when the job that runs has ended.
pub(crate) fn retry(h: isize, id: u64) {
    let Some(r) = jobs::take_retry(id) else { return };
    let q = Queued { id: 0, h, label: r.label, paths: r.from, dir: r.to, cut: r.cut, from_clip: true, conflict: jobs::Conflict::Rename, again: Some(r.go) };
    if jobs::busy() { enqueue(q) } else { start(q); }
}

/// A cut of exactly these is being moved, or waits for its turn.
fn on_its_way(paths: &[PathBuf]) -> bool {
    *PENDING_CUT.lock().unwrap() == paths || QUEUE.lock().unwrap().iter().any(|q| q.cut && q.from_clip && q.paths == paths)
}

/// Starts what waited. The disk may have changed meanwhile, so a paste is judged again; what is the shell's goes to a worker too: this
/// runs inside the window's WM_JOB, where no box may come up. A retry knows its files and where they go.
fn start(q: Queued) -> bool {
    if let Some(go) = q.again {
        if q.cut && q.from_clip { *PENDING_CUT.lock().unwrap() = q.paths; }
        return go(q.h);
    }
    if jobs::can_fast_copy(&q.paths, &q.dir) && jobs::writable(&q.dir) {
        return start_transfer(q.h, q.paths, q.dir, q.cut, q.from_clip, q.conflict);
    }
    if q.cut && q.from_clip { *PENDING_CUT.lock().unwrap() = q.paths.clone(); }
    jobs::shell_transfer(q.h, q.paths, q.dir, q.cut)
}

fn run_queued() {
    while !jobs::busy() {
        let q = {
            let mut list = QUEUE.lock().unwrap();
            if list.is_empty() { return; }
            list.remove(0)
        };
        if start(q) { return; }
    }
}

/// A move into `dir` that merges: every source is on the drive of `dir` and one of them has the name of a folder already there.
#[cfg(test)]
pub(crate) fn folder_merge(paths: &[PathBuf], dir: &Path) -> bool {
    dir.has_root() && !paths.is_empty() && paths.iter().all(|p| p.has_root() && jobs::same_volume(p, dir))
        && paths.iter().any(|p| p.file_name().is_some_and(|n| dir.join(n).is_dir() && !jobs::is_itself(p, &dir.join(n))))
}

/// What a cut handed to our own copier: the clipboard is emptied only when that job ended well and still holds the same cut.
pub(crate) static PENDING_CUT: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Whether a finished move empties the clipboard: it did not fail, and the clipboard still holds the cut that was moved (a new Ctrl+C
/// or Ctrl+X made while the job ran is not to be wiped).
pub(crate) fn clears_cut(pending: &[PathBuf], ok: bool, clip: Option<(Vec<PathBuf>, bool)>) -> bool {
    ok && !pending.is_empty() && clip.is_some_and(|(paths, cut)| cut && paths == pending)
}

/// The copier's job ended (WM_JOB), `ok` = with no error: empties the clipboard of a cut that arrived, and starts what waited.
pub(crate) fn cut_finished(ok: bool) {
    let pending = std::mem::take(&mut *PENDING_CUT.lock().unwrap());
    if clears_cut(&pending, ok, if pending.is_empty() { None } else { sh::clip_get() }) { sh::clip_clear(); }
    run_queued();
}

pub(crate) fn warn(h: HWND, text: &str) {
    unsafe { MessageBoxW(h, w(text).as_ptr(), w("WinRust Explorer").as_ptr(), MB_ICONWARNING) };
}

/// (archive, archive paths) when every one of `paths` is something inside one and the same .zip.
pub(crate) fn zip_names(paths: &[PathBuf]) -> Option<(PathBuf, Vec<String>)> {
    let mut arc = None;
    let mut names = vec![];
    for p in paths {
        let (a, inner) = zipx::split_zip(p).filter(|(_, i)| !i.is_empty())?;
        if arc.get_or_insert_with(|| a.clone()) != &a { return None; }
        names.push(inner);
    }
    Some((arc?, names))
}

/// Things from an archive as real files in a temp folder: the clipboard, drag and "open with" need files on disk. One path per name.
/// Folders of earlier days are cleaned up here.
pub(crate) fn materialize(arc: &Path, names: &[String]) -> Result<Vec<PathBuf>, String> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root = env::temp_dir().join("WinRust-zip");
    sweep_taken_out(&root, std::time::Duration::from_secs(86_400));
    // never into a folder an earlier run left behind under the same process id
    let out = loop {
        let out = root.join(format!("{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
        if !out.exists() { break out; }
    };
    zipx::extract_some(arc, names, &out)?;
    let _ = fs::write(out.with_extension("done"), ""); // newer than anything just taken out
    Ok(names.iter().map(|n| out.join(n.rsplit('/').next().unwrap_or(n))).collect())
}

/// Removes the folders under `root` that are older than `older`, except those somebody has worked in since: a file opened out of an
/// archive and edited exists nowhere else.
fn sweep_taken_out(root: &Path, older: std::time::Duration) {
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        if !m.is_dir() || !m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > older) { continue; }
        let marker = e.path().with_extension("done");
        // a folder of an older version has no marker: what was written a minute after it was made is the user's
        let since = fs::metadata(&marker).and_then(|m| m.modified()).or_else(|_| m.created().map(|t| t + std::time::Duration::from_secs(60)));
        if since.is_ok_and(|since| !changed_after(&e.path(), since)) {
            let _ = fs::remove_dir_all(e.path());
            let _ = fs::remove_file(marker);
        }
    }
}

/// Some file under `dir` was written after `since` (or cannot be looked at).
fn changed_after(dir: &Path, since: std::time::SystemTime) -> bool {
    fs::read_dir(dir).map_or(true, |mut it| it.any(|e| match e.and_then(|e| Ok((e.metadata()?, e.path()))) {
        Ok((m, p)) if m.is_dir() => changed_after(&p, since),
        Ok((m, _)) => m.modified().map_or(true, |t| t > since),
        Err(_) => true,
    }))
}

/// `paths` as files on disk: unchanged, or taken out of the archive they are in first.
pub(crate) fn real_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    match zip_names(paths) {
        Some((arc, names)) => materialize(&arc, &names),
        None => Ok(paths.to_vec()),
    }
}

/// A `.zip` by its name.
pub(crate) fn look_zip(p: &Path) -> bool { p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) }

/// A file: in the photo viewer when it is a picture, in the video player when it is a video, in its own app otherwise. A file inside a zip is taken out into the temp folder first.
/// `done` is the message the window gets (wp = `Box<(PathBuf, isize)>`: the file as asked for and the shell's answer, 33 and up is
/// success) once the start returned; 0 for none.
pub(crate) fn open_file(h: HWND, p: PathBuf, done: u32) {
    let asked = p.clone();
    let p = match zip_names(std::slice::from_ref(&p)) {
        Some((arc, names)) => match materialize(&arc, &names) {
            Ok(mut v) => v.remove(0),
            Err(e) => {
                told(h as isize, done, asked, 0);
                return warn(h, &e);
            }
        },
        None => p,
    };
    // not installed: the shell's own default, as for any other file
    if let Some(exe) = viewer_for(&p).and_then(tool) {
        let _ = std::process::Command::new(exe).arg(&p).spawn();
        told(h as isize, done, asked, 33);
    } else {
        let owner = h as isize;
        shell_call(h, None, &p, None, move |code| told(owner, done, asked, code));
    }
}

/// Tells the window (message `msg`, none when 0) that the start of `file` returned with the shell's answer `code`.
fn told(owner: isize, msg: u32, file: PathBuf, code: isize) {
    if msg != 0 {
        fm::live::post_boxed(owner, msg, (file, code));
    }
}

/// "Run as administrator".
pub(crate) fn run_as(h: HWND, p: &Path) { shell_call(h, Some("runas"), p, None, |_| {}) }

/// What was typed in the address box as a command: the program's name (in quotes when it has spaces) and the rest.
pub(crate) fn command_line(text: &str) -> (&str, &str) {
    let text = text.trim();
    let (name, rest) = match text.strip_prefix('"') {
        Some(q) => q.split_once('"').unwrap_or((q, "")),
        None => text.split_once(char::is_whitespace).unwrap_or((text, "")),
    };
    (name, rest.trim())
}

/// The program a bare name stands for, looked for in `dirs` only: never a path, never a file of the folder shown (a download called
/// `cmd.bat` must not run because someone typed "cmd"). Without an extension: `.exe`, `.com`, `.bat`, `.cmd`, in that order.
pub(crate) fn program_in(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    const RUNS: [&str; 4] = ["exe", "com", "bat", "cmd"];
    if name.is_empty() || name.contains(['\\', '/', ':']) {
        return None;
    }
    let own = name.rsplit_once('.').is_some_and(|(_, e)| RUNS.iter().any(|r| e.eq_ignore_ascii_case(r)));
    dirs.iter().filter(|d| d.is_absolute()).find_map(|d| {
        if own {
            Some(d.join(name)).filter(|p| p.is_file())
        } else {
            RUNS.iter().map(|e| d.join(format!("{name}.{e}"))).find(|p| p.is_file())
        }
    })
}

/// [`program_in`] Windows' own folders and then the PATH, leaving out the folders on shares (asking one that is away would stall).
pub(crate) fn program_on_path(name: &str) -> Option<PathBuf> {
    let win = winrust_common::system::windows_dir();
    let mut dirs = vec![win.join("System32"), win.clone()];
    dirs.extend(env::var_os("PATH").iter().flat_map(env::split_paths).filter(|d| !d.to_string_lossy().starts_with(r"\\")));
    program_in(name, &dirs)
}

/// Starts `exe` with `args` in the folder `dir` (a command of the address box), on a thread of its own like any start.
pub(crate) fn run_in(h: HWND, exe: &Path, args: &str, dir: &Path, done: impl FnOnce(isize) + Send + 'static) {
    let (file, args, dir, owner) = (w(&exe.to_string_lossy()), w(args), w(&dir.to_string_lossy()), h as isize);
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
        // SAFETY: as in `shell_call`: the shell's own apartment, and strings that live until the call returns.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
            let code = ShellExecuteW(owner as HWND, ptr::null(), file.as_ptr(), args.as_ptr(), dir.as_ptr(), SW_SHOWNORMAL) as isize;
            if com { CoUninitialize() }
            done(code);
        }
    });
}

/// Starts a file through the shell on a thread of its own, the way Explorer does. Before an exe that came from the internet
/// runs, the shell checks its signature, which reads the whole file (seconds for a 1.5 GB installer), and then asks in its
/// security warning; on the window's thread the window froze until the warning came up. The warning and the UAC prompt are
/// still owned by the window. Like Explorer, the exe starts in its own folder (games look for files next to it).
/// It has to be ShellExecuteW: ShellExecuteExW, with or without SEE_MASK_NOASYNC and on any thread, cancels a file that came
/// from the internet (ERROR_CANCELLED) without showing the warning at all (measured on 10.0.28000), so nothing started.
/// `done` gets the shell's answer (`ShellExecuteW`'s: 33 and up started it, the rest is an `SE_ERR_*` or a Windows error) on that thread.
pub(crate) fn shell_call(h: HWND, verb: Option<&str>, p: &Path, args: Option<&str>, done: impl FnOnce(isize) + Send + 'static) {
    let (verb, file, dir, args) = (verb.map(w), w(&p.to_string_lossy()), p.parent().map(|d| w(&d.to_string_lossy())), args.map(w));
    let owner = h as isize;
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
        // SAFETY: the shell wants a single-threaded apartment for its verbs and handlers; the strings live until the call returns,
        // which is after the warning has been answered.
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
            let verb = verb.as_ref().map_or(ptr::null(), |v| v.as_ptr());
            let dir = dir.as_ref().map_or(ptr::null(), |d| d.as_ptr());
            let args = args.as_ref().map_or(ptr::null(), |a| a.as_ptr());
            let code = ShellExecuteW(owner as HWND, verb, file.as_ptr(), args, dir, SW_SHOWNORMAL) as isize;
            if com { CoUninitialize() }
            done(code);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_of_the_address_box_is_a_name_of_the_path_and_never_a_path_or_a_file_of_the_folder() {
        assert_eq!(command_line("  cmd /k dir "), ("cmd", "/k dir"));
        assert_eq!(command_line(r#""my tool" -x"#), ("my tool", "-x"));
        assert_eq!(command_line("code ."), ("code", "."));
        let d = std::env::temp_dir().join(format!("rx-command-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["tool.cmd", "tool.exe", "other.bat", "doc.txt"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        let dirs = [PathBuf::from("."), d.clone()];
        assert_eq!(program_in("tool", &dirs), Some(d.join("tool.exe")), "exe first");
        assert_eq!(program_in("other", &dirs), Some(d.join("other.bat")));
        assert_eq!(program_in("tool.cmd", &dirs), Some(d.join("tool.cmd")));
        assert_eq!(program_in("doc.txt", &dirs), None, "a document is no command");
        assert_eq!(program_in("doc", &dirs), None);
        assert_eq!(program_in(&d.join("tool").to_string_lossy(), &dirs), None, "a path is no name");
        assert_eq!(program_in("tool", &[PathBuf::from(".")]), None, "a relative folder of the PATH is not looked in");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_shortcut_is_made_beside_others_and_points_at_its_target() {
        use windows::{
            Win32::{System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ}, UI::Shell::{IShellLinkW, ShellLink}},
            core::{Interface, PCWSTR},
        };
        crate::sh::init();
        let d = std::env::temp_dir().join(format!("rx-shortcut-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("to")).unwrap();
        std::fs::write(d.join("a.txt"), "x").unwrap();
        make_shortcuts(&d.join("to"), &[d.join("a.txt")]).unwrap();
        make_shortcuts(&d.join("to"), &[d.join("a.txt")]).unwrap();
        let mut made: Vec<PathBuf> = std::fs::read_dir(d.join("to")).unwrap().flatten().map(|e| e.path()).collect();
        made.sort();
        assert_eq!(made.len(), 2, "the second takes no other's name: {made:?}");
        let target = unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let f = w(&made[0].to_string_lossy());
            l.cast::<IPersistFile>().unwrap().Load(PCWSTR(f.as_ptr()), STGM_READ).unwrap();
            let mut buf = [0u16; 520];
            l.GetPath(&mut buf, std::ptr::null_mut(), 0).unwrap();
            PathBuf::from(wstr(buf.as_ptr()))
        };
        assert_eq!(std::fs::canonicalize(target).unwrap(), std::fs::canonicalize(d.join("a.txt")).unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_cut_empties_the_clipboard_only_when_the_move_arrived_and_the_clipboard_is_still_that_cut() {
        let p = |s: &str| PathBuf::from(s);
        let cut = Some((vec![p(r"C:\a"), p(r"C:\b")], true));
        let pending = [p(r"C:\a"), p(r"C:\b")];
        assert!(super::clears_cut(&pending, true, cut.clone()));
        assert!(!super::clears_cut(&pending, false, cut.clone()), "a failed or cancelled move keeps the cut");
        assert!(!super::clears_cut(&[], true, cut), "not a cut of ours");
        assert!(!super::clears_cut(&pending, true, Some((vec![p(r"C:\a"), p(r"C:\b")], false))), "it was copied again meanwhile");
        assert!(!super::clears_cut(&pending, true, Some((vec![p(r"C:\z")], true))), "something else was cut meanwhile");
        assert!(!super::clears_cut(&pending, true, None));
    }

    #[test]
    fn cancel_drops_the_pastes_that_wait_and_nothing_starts_after_it() {
        let _turn = jobs::TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let d = env::temp_dir().join(format!("rx-cancelq-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("dst")).unwrap();
        fs::write(d.join("a.txt"), "a").unwrap();
        let held = jobs::hold(false);
        enqueue(Queued::new(0, vec![d.join("a.txt")], d.join("dst"), true));
        assert_eq!(waiting(), 1);
        assert!(jobs::cancel(), "our own job stops by itself");
        assert_eq!(waiting(), 0);
        let t = std::time::Instant::now();
        while jobs::busy() && t.elapsed().as_secs() < 10 { std::thread::sleep(std::time::Duration::from_millis(20)); }
        cut_finished(false);
        assert!(!jobs::busy() && d.join("a.txt").is_file() && !d.join("dst/a.txt").exists(), "nothing of the dropped paste happened");
        drop(held);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_end_of_the_session_stops_our_job_and_never_waits_long_for_the_shells() {
        let _turn = jobs::TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let held = jobs::hold(false);
        let t = std::time::Instant::now();
        jobs::stop_and_wait(std::time::Duration::from_secs(10));
        assert!(!jobs::busy() && t.elapsed().as_secs() < 5, "stopped, and not waited for longer than it took");
        drop(held);
        // the shell's copy cannot be stopped from here: it is not waited for at all
        let held = jobs::hold(true);
        let t = std::time::Instant::now();
        jobs::stop_and_wait(std::time::Duration::from_secs(10));
        assert!(t.elapsed().as_secs() < 5 && jobs::busy());
        drop(held);
        while jobs::busy() { std::thread::sleep(std::time::Duration::from_millis(20)); }
    }

    /// Copies only: the clipboard is not touched.
    #[test]
    fn a_paste_made_while_a_job_runs_waits_and_starts_when_it_ends() {
        let d = env::temp_dir().join(format!("rx-queue-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("dst")).unwrap();
        fs::write(d.join("a.txt"), "a").unwrap();
        let cut = vec![d.join("never-moved")];
        let _turn = jobs::TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        enqueue(Queued::new(0, cut.clone(), d.join("dst"), true));
        assert!(on_its_way(&cut) && !on_its_way(&[d.join("a.txt")]), "the queued cut is not pasted twice");
        QUEUE.lock().unwrap().clear();
        enqueue(Queued::new(0, vec![d.join("a.txt")], d.join("dst"), false));
        cut_finished(true);
        let t = std::time::Instant::now();
        while jobs::busy() && t.elapsed().as_secs() < 10 { std::thread::sleep(std::time::Duration::from_millis(20)); }
        assert_eq!(fs::read_to_string(d.join("dst/a.txt")).unwrap(), "a");
        assert!(QUEUE.lock().unwrap().is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn only_a_move_onto_a_taken_folder_name_is_a_merge_for_the_worker() {
        let d = env::temp_dir().join(format!("rx-merge-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (src, dst) = (d.join("src"), d.join("dst"));
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(src.join("fresh")).unwrap();
        fs::create_dir_all(dst.join("sub")).unwrap();
        fs::write(src.join("a.txt"), "").unwrap();
        fs::write(dst.join("b.txt"), "").unwrap();
        assert!(!folder_merge(&[src.join("a.txt"), src.join("fresh")], &dst), "no name is taken: a plain rename");
        assert!(folder_merge(&[src.join("a.txt"), src.join("sub")], &dst), "the folder name is taken");
        assert!(!folder_merge(&[dst.join("b.txt")], &dst) && !folder_merge(&[dst.join("sub")], &dst), "a move into its own folder is nothing");
        assert!(!folder_merge(&[], &dst) && !folder_merge(&[src.join("sub")], Path::new(r"Portable devices\phone")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_picture_opens_in_the_photo_viewer_a_video_in_the_player_and_the_rest_in_their_own_app() {
        let v = |s: &str| viewer_for(Path::new(s));
        assert_eq!(v(r"C:\p\a.JPG"), Some("photoview"));
        assert_eq!(v(r"C:\p\a.heic"), Some("photoview"));
        for ext in ["mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "MP4", "Mkv"] {
            assert_eq!(v(&format!(r"C:\v\clip.{ext}")), Some("videoview"), "{ext}");
        }
        for other in [r"C:\v\clip", r"C:\v\clip.mp3", r"C:\v\clip.mp4.txt", r"C:\v\mp4", r"C:\v\notes.txt", r"C:\v\a.exe", r"C:\v\a.zip", ""] {
            assert_eq!(v(other), None, "{other}");
        }
    }

    /// The player's list (`videoview/src/main.rs`) is the one the file manager opens by: a format added there opens in it from here too.
    #[test]
    fn the_players_extensions_are_the_ones_the_file_manager_sends_to_it() {
        let main = include_str!("../../videoview/src/main.rs");
        let list = main.lines().find(|l| l.contains("pub const EXTS")).and_then(|l| l.split_once('=')).expect("videoview's EXTS");
        let exts: Vec<&str> = list.1.trim().trim_start_matches('[').trim_end_matches(';').trim_end_matches(']').split(',').map(|e| e.trim().trim_matches('"')).collect();
        assert!(exts.len() >= 7 && exts.contains(&"mp4"), "{exts:?}");
        for e in &exts {
            assert!(is_vid(Path::new(&format!("x.{e}"))), "the player opens .{e} and the file manager does not send it");
        }
        // and nothing else is sent: every extension the file manager calls a video is one of the player's
        for e in ["mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "3gp", "ts", "mpg", "flv", "mp3"] {
            assert_eq!(is_vid(Path::new(&format!("x.{e}"))), exts.contains(&e), ".{e}");
        }
    }

    #[test]
    fn a_bare_server_lists_its_shares_and_a_share_root_goes_up_to_the_server() {
        assert_eq!(unc_server(Path::new(r"\\nas")), Some("nas".into()));
        assert_eq!(unc_server(Path::new(r"\\192.168.31.248\")), Some("192.168.31.248".into()));
        for other in [r"\\nas\media", r"\\nas\media\films", r"C:\Users", r"\\?\UNC\nas\media", r"\\.\pipe\x", r"\\", "", r"/nas"] {
            assert_eq!(unc_server(Path::new(other)), None, "{other}");
        }
        assert_eq!(unc_root_server(Path::new(r"\\nas\media")), Some("nas".into()));
        assert_eq!(unc_root_server(Path::new(r"\\nas\media\")), Some("nas".into()));
        for other in [r"\\nas", r"\\nas\media\films", r"C:\Users", r"\\?\UNC\nas\media", ""] {
            assert_eq!(unc_root_server(Path::new(other)), None, "{other}");
        }
    }

    /// Asks this machine about itself, which is a server that answers at once. Names that are listed are disk shares only.
    #[test]
    fn the_shares_of_this_machine_are_listed_without_the_admin_ones() {
        let host = env::var("COMPUTERNAME").unwrap_or_default();
        if host.is_empty() { return; }
        if let Some(v) = shares_of(&host) { assert!(v.iter().all(|n| !n.is_empty() && !n.ends_with('$')), "{v:?}"); }
    }

    #[test]
    fn the_share_to_log_in_to_is_the_server_and_share_of_a_unc_path_and_nothing_else() {
        let p = |s: &str| unc_share(Path::new(s));
        assert_eq!(p(r"\\nas\media"), Some(PathBuf::from(r"\\nas\media")));
        assert_eq!(p(r"\\nas\media\films\2020"), Some(PathBuf::from(r"\\nas\media")), "a folder in it: the share is what is connected");
        assert_eq!(p(r"\\NAS\Media\"), Some(PathBuf::from(r"\\NAS\Media")));
        for other in [r"C:\Users", r"D:", r"\\?\C:\Users", r"\\.\COM1", r"\\nas", "", "media", r"/nas/media"] {
            assert_eq!(p(other), None, "{other}");
        }
    }

    #[test]
    fn a_new_file_never_truncates_a_name_that_is_taken() {
        let d = std::env::temp_dir().join(format!("rx-newentry-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("New.txt"), "theirs").unwrap();
        // the name was free when it was looked at, and another program made the file before ours: create_new does not truncate it
        let (_, got) = jobs::create_free_file(&d.join("New.txt")).unwrap();
        assert_eq!(got, d.join("New (2).txt"));
        assert_eq!(fs::read_to_string(d.join("New.txt")).unwrap(), "theirs");
        assert_eq!(new_entry_named(&d, "New.txt", false).as_deref(), Some("New (3).txt"));
        assert_eq!(new_entry_named(&d, "Dir", true).as_deref(), Some("Dir"));
        assert_eq!(new_entry_named(&d, "Dir", true).as_deref(), Some("Dir (2)"));
        assert_eq!(fs::read_to_string(d.join("New.txt")).unwrap(), "theirs");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn what_was_taken_out_of_an_archive_and_edited_is_not_swept_away() {
        let d = std::env::temp_dir().join(format!("rx-sweep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (edited, untouched) = (d.join("1-0"), d.join("1-1"));
        for out in [&edited, &untouched] {
            fs::create_dir_all(out.join("sub")).unwrap();
            fs::write(out.join("sub/a.txt"), "as unpacked").unwrap();
            // the marker is written after the unpacking, and everything unpacked is older than it
            fs::write(out.with_extension("done"), "").unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        fs::write(edited.join("sub/a.txt"), "the user's own words").unwrap();
        sweep_taken_out(&d, std::time::Duration::ZERO);
        assert_eq!(fs::read_to_string(edited.join("sub/a.txt")).unwrap(), "the user's own words");
        assert!(!untouched.exists() && !untouched.with_extension("done").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_zip_opens_like_a_folder_and_gives_real_files() {
        let d = std::env::temp_dir().join(format!("rx-zipview-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("f.txt"), "hello").unwrap();
        let z = d.join("a.zip");
        let mut w = zipx::Writer::new(fs::File::create(&z).unwrap());
        w.add_prepared(zipx::prepare("inner/f.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.add_prepared(zipx::prepare("top.txt".into(), &d.join("f.txt")).unwrap()).unwrap();
        w.finish().unwrap();
        let names = |dir: &PathBuf| rows_of(dir).unwrap().into_iter().map(|r| format!("{}{}", r.name, if r.dir { "/" } else { "" })).collect::<Vec<_>>();
        assert_eq!(names(&z), ["inner/", "top.txt"]); // folders first
        assert_eq!(names(&z.join("inner")), ["f.txt"]);
        assert!(rows_of(&d.join("nothing.zip")).is_none());
        let paths = [z.join("inner").join("f.txt"), z.join("top.txt")];
        let real = real_paths(&paths).unwrap();
        assert!(real.iter().all(|p| p.is_file() && fs::read_to_string(p).unwrap() == "hello"), "{real:?}");
        assert_eq!(real_paths(&[d.join("f.txt")]).unwrap(), [d.join("f.txt")], "ordinary files stay as they are");
        assert!(zip_names(&[z.join("top.txt"), d.join("f.txt")]).is_none(), "mixed selections are not archive selections");
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(real[0].parent().unwrap());
    }
}
