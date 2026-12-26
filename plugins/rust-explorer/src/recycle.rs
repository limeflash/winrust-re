//! The Recycle Bin, read and changed without Explorer: `$Recycle.Bin\<user SID>` on every local drive holds a `$I<id>` file (what was
//! deleted, from where, when, how big) and the `$R<id>` file or folder itself. Restoring renames the `$R` back, deleting for good
//! removes it, emptying does that to everything. The file manager shows this as a place of its own (`fm`), the desktop's bin icon
//! opens it, and the bar's menu for the bin shells out to the same verbs.
//!
//! Nothing here is the window's: the functions take the bin's folder (`list_in`, `apply`) so the tests run them on a made-up one.
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
    sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed},
};

/// What the file manager's bin is called on the command line: Explorer's address and the shell's "known folder" name.
pub const CLSID: &str = "645ff040-5081-101b-9f08-00aa002f954e";

/// Whether `s` (an argument of the command line) is the bin's address: `::{645FF040-...}`, `shell:::{...}`, `shell:RecycleBinFolder`,
/// `/e,::{...}`. The class id is matched by its first four groups, so a mistyped last one still reaches the bin.
#[must_use]
pub fn is_address(s: &str) -> bool {
    let l = s.trim().trim_matches('"').to_lowercase();
    (l.starts_with("::{") || l.starts_with("shell:")) && (l.contains(&CLSID[..28]) || l.trim_end_matches(['\\', '/']).ends_with("recyclebinfolder"))
}

/// The desktop's row of the bin is called by its shell address, which no file can be called.
pub const NAME: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

/// Whether a path is the desktop's Recycle Bin (its row, or its address).
#[must_use]
pub fn is_bin(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n == NAME)
}

/// Whether the bin holds anything, as the desktop's icon shows it: 0 not asked yet, 1 empty, 2 full. Asked off the UI thread (a big
/// bin is slow to count).
static FULL: AtomicU8 = AtomicU8::new(0);
static ASKING: AtomicBool = AtomicBool::new(false);

/// What the last [`ask_state`] found: 0 not known, 1 empty, 2 full.
#[must_use]
pub fn state() -> u8 {
    FULL.load(Relaxed)
}

/// Asks the shell how many items the bin holds, on a thread of its own (one question at a time), and calls `then` when it has the
/// answer (on that thread: post a message).
pub fn ask_state(then: impl FnOnce() + Send + 'static) {
    if ASKING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        use windows_sys::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
        let mut q = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
        // SAFETY: a plain query into a struct of ours; no root asks for every drive.
        if unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut q) } >= 0 {
            FULL.store(if q.i64NumItems > 0 { 2 } else { 1 }, Relaxed);
        }
        ASKING.store(false, Relaxed);
        then();
    });
}

/// "Empty Recycle Bin" of the desktop's own menu (the bar's menu runs the shell's verb): the shell asks, shows its progress and empties.
pub fn empty_with_ui(owner: *mut std::ffi::c_void) {
    // SAFETY: the shell's own call on our window; no root empties every drive.
    unsafe { windows_sys::Win32::UI::Shell::SHEmptyRecycleBinW(owner, std::ptr::null(), 0) };
}

/// One deleted item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The `$I` file: what the item is known by.
    pub info: PathBuf,
    /// The `$R` file or folder.
    pub data: PathBuf,
    /// Where it was deleted from, with its name.
    pub orig: PathBuf,
    pub size: u64,
    /// FILETIME ticks (UTC).
    pub deleted: u64,
    pub dir: bool,
}

impl Item {
    /// The name it had.
    #[must_use]
    pub fn name(&self) -> String {
        self.orig.file_name().map_or_else(|| self.orig.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
    }

    /// The folder it was deleted from.
    #[must_use]
    pub fn from(&self) -> String {
        self.orig.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// A `$I` file: u64 version (1 up to Windows 8, 2 since Windows 10), u64 size, u64 FILETIME of the deletion, then the original path:
/// version 1 a fixed 260 chars, version 2 a u32 length (chars with the nul) and the chars.
#[must_use]
pub fn parse_info(b: &[u8]) -> Option<(u64, u64, OsString)> {
    let u = |o: usize| b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap_or_default()));
    let (ver, size, time) = (u(0)?, u(8)?, u(16)?);
    let (start, n): (usize, usize) = match ver {
        1 => (24, 260),
        2 => (28, u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize),
        _ => return None,
    };
    let raw = b.get(start..start.checked_add(n.checked_mul(2)?)?)?;
    let chars: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|&c| c != 0).collect();
    // the units stay as they are (a name with a lone surrogate is a valid Windows name): lossy only where it is shown
    (!chars.is_empty()).then(|| (size, time, OsString::from_wide(&chars)))
}

/// The SID of the user this runs as: each user's bin is a folder named after it (an elevated window must not show the others').
fn user_sid() -> Option<String> {
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree},
        Security::{Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    // SAFETY: the process's own token, read into a buffer of the size given (a SID is at most 68 bytes); the string Windows allocates
    // is copied out and freed.
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut buf = [0u64; 64];
        let mut need = 0;
        let ok = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr().cast()), size_of_val(&buf) as u32, &mut need).is_ok();
        let _ = CloseHandle(tok);
        if !ok {
            return None;
        }
        let mut s = windows::core::PWSTR::null();
        ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        out
    }
}

/// Fixed and removable drives: those have a bin (network and optical drives have none).
fn drives() -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    // SAFETY: plain queries with NUL-terminated names.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:\\", (b'A' + i) as char)).filter(|d| matches!(unsafe { GetDriveTypeW(crate::w(d).as_ptr()) }, 2 | 3)).collect()
}

/// Everything in the user's bin, on every drive.
#[must_use]
pub fn list() -> Vec<Item> {
    let Some(sid) = user_sid() else { return Vec::new() };
    drives().into_iter().flat_map(|root| list_in(&PathBuf::from(format!(r"{root}$Recycle.Bin\{sid}")))).collect()
}

/// The items of one bin folder (`$Recycle.Bin\<SID>` of a drive).
#[must_use]
pub fn list_in(dir: &Path) -> Vec<Item> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let found: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    // every item costs a few calls to the disk: eight at a time, so that a bin of thousands is there in a fraction of the time
    let part = found.len().div_ceil(8).max(1);
    std::thread::scope(|s| {
        let parts: Vec<_> = found.chunks(part).map(|c| s.spawn(move || c.iter().filter_map(|p| item_at(p)).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

/// The bin folder of the drive `p` is on (`X:\$Recycle.Bin\<SID>`); None for a path with no drive letter or a drive with no bin
/// (network, optical): what the undo asks before it sends anything to the bin.
#[must_use]
pub fn bin_folder_of(p: &Path) -> Option<PathBuf> {
    let Some(Component::Prefix(pre)) = p.components().next() else { return None };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = pre.kind() else { return None };
    let root = format!("{}:\\", (letter as char).to_ascii_uppercase());
    let sid = user_sid()?;
    drives().contains(&root).then(|| PathBuf::from(format!(r"{root}$Recycle.Bin\{sid}")))
}

/// The items that went into `bin` (one `$Recycle.Bin\<SID>` folder) at or after `since` with exactly these original paths, the newest
/// for each path. The shell's delete hands nobody the items it made, so the undo finds them here: only `$I` files younger than `since`
/// are read, not the thousands an old bin holds.
#[must_use]
pub fn fresh_in(bin: &Path, paths: &[PathBuf], since: std::time::SystemTime) -> Vec<Item> {
    let Ok(rd) = fs::read_dir(bin) else { return Vec::new() };
    let mut found: Vec<Item> = Vec::new();
    for e in rd.flatten() {
        if !e.file_name().to_string_lossy().starts_with("$I") {
            continue;
        }
        let young = e.metadata().is_ok_and(|m| m.modified().into_iter().chain(m.created()).any(|t| t >= since));
        let Some(it) = young.then(|| item_at(&e.path())).flatten() else { continue };
        let same = |a: &Path, b: &Path| a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy());
        if !paths.iter().any(|p| same(p, &it.orig)) {
            continue;
        }
        match found.iter_mut().find(|f| same(&f.orig, &it.orig)) {
            Some(old) if old.deleted < it.deleted => *old = it,
            Some(_) => {}
            None => found.push(it),
        }
    }
    found
}

/// [`fresh_in`] over the bins of every drive the paths are on.
#[must_use]
pub fn fresh_for(paths: &[PathBuf], since: std::time::SystemTime) -> Vec<Item> {
    let mut bins: Vec<PathBuf> = Vec::new();
    for p in paths {
        if let Some(b) = bin_folder_of(p).filter(|b| !bins.contains(b)) {
            bins.push(b);
        }
    }
    bins.iter().flat_map(|b| fresh_in(b, paths, since)).collect()
}

/// The item whose `$I` file is `info` (None: not a `$I` file, one left without its `$R`, or one that cannot be read).
#[must_use]
pub fn item_at(info: &Path) -> Option<Item> {
    let rest = info.file_name()?.to_str()?.strip_prefix("$I")?;
    let data = info.with_file_name(format!("$R{rest}"));
    let m = fs::symlink_metadata(&data).ok()?;
    let (size, deleted, orig) = fs::read(info).ok().as_deref().and_then(parse_info)?;
    Some(Item { info: info.to_path_buf(), data, orig: PathBuf::from(orig), size, deleted, dir: m.is_dir() })
}

/// What `$I` says an item was called is taken for a place only when it is a plain path on the drive of the bin it is in: a drive, a
/// root and names, no `.` or `..`, no device or UNC prefix, no `:` in a name (a stream). Anything else is an error and `$R` stays.
fn check_orig(orig: &Path, info: &Path) -> io::Result<()> {
    let bad = || Err(io::Error::new(io::ErrorKind::InvalidData, winrust_common::t!("исходный путь не обычный путь на этом диске", "the original path is not a plain path on this drive", ja: "元のパスがこのドライブの通常のパスではありません", pt: "o caminho original não é um caminho simples nesta unidade", zh: "原路径不是此驱动器上的普通路径")));
    let mut c = orig.components();
    let Some(Component::Prefix(p)) = c.next() else { return bad() };
    let Prefix::Disk(disk) = p.kind() else { return bad() };
    if !matches!(c.next(), Some(Component::RootDir)) {
        return bad();
    }
    let mut names = 0;
    for x in c {
        match x {
            Component::Normal(n) if !n.to_string_lossy().contains(':') => names += 1,
            _ => return bad(),
        }
    }
    // `Path` drops a `.` between names and keeps a `..`: the text is looked at too. Windows ignores trailing dots and spaces of a
    // name, so ".", "..", "... " and the like are all "go up or stay" to it.
    if orig.to_string_lossy().split(['\\', '/']).skip(1).any(|s| !s.is_empty() && s.trim_end_matches(['.', ' ']).is_empty()) {
        return bad();
    }
    let same = matches!(info.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(d) if d.eq_ignore_ascii_case(&disk)));
    if names == 0 || !same { bad() } else { Ok(()) }
}

/// Moves `from` to `to` and fails when something is there (`MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`, which `fs::rename` has).
pub(crate) fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let (a, b) = (crate::longpath::wide(from), crate::longpath::wide(to));
    // SAFETY: two NUL-terminated paths that outlive the call.
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Moves `from` to `to`, replacing an existing file at `to` atomically (`MOVEFILE_REPLACE_EXISTING`).
pub(crate) fn move_replace(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};
    let (a, b) = (crate::longpath::wide(from), crate::longpath::wide(to));
    // SAFETY: two NUL-terminated paths that outlive the call.
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), MOVEFILE_REPLACE_EXISTING) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Strips a `\\?\` verbatim prefix from a standard drive path (`\\?\C:\a` -> `C:\a`) so `$I` stores the standard Windows path.
fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\")
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(rest);
    }
    p.to_path_buf()
}

/// Encodes a Windows 10/11 version-2 `$I` metadata record matching [`parse_info`].
#[must_use]
pub(crate) fn encode_info(orig: &Path, size: u64, deleted: u64) -> Vec<u8> {
    let wide: Vec<u16> = orig.as_os_str().encode_wide().chain([0]).collect();
    let mut b = Vec::with_capacity(28 + wide.len() * 2);
    for n in [2u64, size, deleted] {
        b.extend(n.to_le_bytes());
    }
    b.extend((wide.len() as u32).to_le_bytes());
    b.extend(wide.iter().flat_map(|c| c.to_le_bytes()));
    b
}

/// Current UTC timestamp in Windows FILETIME ticks (100 ns intervals since 1601-01-01).
fn current_filetime() -> u64 {
    const EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    d.as_secs().saturating_add(EPOCH_DIFF_SECS).saturating_mul(10_000_000).saturating_add(u64::from(d.subsec_nanos() / 100))
}

/// Total logical byte size of `p` for the `$I` record; symlinks and junctions are not followed.
fn tree_size(p: &Path, stop: &dyn Fn() -> bool) -> io::Result<u64> {
    if stop() {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    let m = fs::symlink_metadata(p)?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Ok(m.len());
    }
    let mut total = 0u64;
    for e in fs::read_dir(p)? {
        if stop() {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        let e = e?;
        total = total.saturating_add(tree_size(&e.path(), stop)?);
    }
    Ok(total)
}

fn random_bin_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    const ALPH: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(SEQ.fetch_add(1, Relaxed));
    h.write_u32(std::process::id());
    let mut x = h.finish();
    let mut out = String::with_capacity(6);
    for _ in 0..6 {
        out.push(ALPH[(x % 36) as usize] as char);
        x /= 36;
    }
    out
}

/// Moves `src` into the given `$Recycle.Bin\<SID>` folder in pure Rust (writes a version-2 `$I` record and atomically renames `src` to `$R`).
/// Never invokes `IFileOperation` or `explorer.exe`.
pub(crate) fn send_to_bin(bin: &Path, src: &Path, stop: &dyn Fn() -> bool) -> io::Result<Item> {
    use std::io::Write;
    let orig = strip_verbatim(src);
    if orig.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin")) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "already in Recycle Bin"));
    }
    let m = fs::symlink_metadata(&orig)?;
    let dir = m.is_dir() && !m.file_type().is_symlink();
    let size = tree_size(&orig, stop)?;
    let deleted = current_filetime();
    let ext = if dir {
        String::new()
    } else {
        orig.extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty() && e.len() <= 32 && !crate::jobs::has_invalid_name_chars(e))
            .map_or_else(String::new, |e| format!(".{e}"))
    };
    let meta = encode_info(&orig, size, deleted);
    for _ in 0..64 {
        let id = random_bin_id();
        let info = bin.join(format!("$I{id}{ext}"));
        let data = bin.join(format!("$R{id}{ext}"));
        if fs::symlink_metadata(&data).is_ok() {
            continue;
        }
        let mut f = match fs::OpenOptions::new().write(true).create_new(true).open(&info) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        if let Err(e) = f.write_all(&meta) {
            drop(f);
            let _ = fs::remove_file(&info);
            return Err(e);
        }
        drop(f);
        if let Err(e) = move_new(&orig, &data) {
            let _ = fs::remove_file(&info);
            return Err(e);
        }
        return Ok(Item { info, data, orig, size, deleted, dir });
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free Recycle Bin id"))
}

/// Sends `src` to its drive's `$Recycle.Bin\<SID>` in pure Rust without `IFileOperation` or `explorer.exe`.
pub(crate) fn send_one(src: &Path, stop: &dyn Fn() -> bool) -> io::Result<Item> {
    let orig = strip_verbatim(src);
    let bin = bin_folder_of(&orig).ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "no recycle bin on this drive"))?;
    if !bin.is_dir() {
        fs::create_dir_all(&bin)?;
        if let Some(root) = bin.parent() {
            use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, SetFileAttributesW};
            // SAFETY: NUL-terminated path outliving the call.
            unsafe { SetFileAttributesW(crate::longpath::wide(root).as_ptr(), FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) };
        }
    }
    if volume_of(&orig) != volume_of(&bin) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "path is on a mounted volume without a direct Recycle Bin"));
    }
    send_to_bin(&bin, &orig, stop)
}

/// The `n`th name to try for `p`: `p` itself, then "name (2).ext", "name (3).ext"...
fn numbered(p: &Path, n: u32) -> PathBuf {
    if n < 2 {
        return p.to_path_buf();
    }
    let stem = p.file_stem().map(|s| s.to_os_string()).unwrap_or_default();
    let mut name = stem;
    name.push(format!(" ({n})"));
    if let Some(e) = p.extension() {
        name.push(".");
        name.push(e);
    }
    p.with_file_name(name)
}

/// Moves an item's `$R` to `want`, or to the next "(n)" name when that is taken (when it is looked at, or by the time the move is
/// made: the move never replaces), and drops its `$I` once it is there. Returns the name it got.
fn put_back(it: &Item, want: &Path) -> io::Result<PathBuf> {
    for n in 1..=10_000 {
        let to = numbered(want, n);
        if fs::symlink_metadata(&to).is_ok() {
            continue;
        }
        match move_new(&it.data, &to) {
            Ok(()) => {
                let _ = fs::remove_file(&it.info);
                return Ok(to);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free name"))
}

/// Puts an item back where it was deleted from (the `$R` file is on the same drive: a move that never replaces). A place that is taken
/// when it is looked at, or by the time the move is made, gives the next "(n)" name.
///
/// # Errors
/// That the original path is no plain path on this drive, or what the creation of the old folder or the move said.
pub fn restore(it: &Item) -> io::Result<PathBuf> {
    check_orig(&it.orig, &it.info)?;
    if let Some(d) = it.orig.parent() {
        fs::create_dir_all(d)?;
    }
    put_back(it, &it.orig)
}

/// Whether `p` is where a drag out of the bin carries an item: a `$R` file or folder straight in a `$Recycle.Bin\<SID>` folder. Only
/// the names are looked at (a drag asks this at every step over a window).
#[must_use]
pub fn is_bin_data(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("$R"))
        && p.parent().and_then(Path::parent).and_then(Path::file_name).is_some_and(|n| n.eq_ignore_ascii_case("$Recycle.Bin"))
}

/// The item whose `$R` is `data` (as a drag out of the bin carries it), if it is one that is still in the bin.
#[must_use]
pub fn item_of_data(data: &Path) -> Option<Item> {
    if !is_bin_data(data) {
        return None;
    }
    let rest = data.file_name()?.to_str()?.strip_prefix("$R")?;
    item_at(&data.with_file_name(format!("$I{rest}")))
}

/// A name the bin remembers is taken for a name only when it is a plain one: not "." or "..", nor dots and spaces alone, no `:` (a stream).
fn plain_name(n: &std::ffi::OsStr) -> bool {
    let s = n.to_string_lossy();
    !s.contains(':') && !s.trim_end_matches(['.', ' ']).is_empty()
}

/// The root of the volume `p` is on (`C:\`, or the folder a volume is mounted in), in lower case; None when Windows cannot say.
fn volume_of(p: &Path) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumePathNameW;
    let mut buf = [0u16; 1024];
    // SAFETY: a NUL-terminated path that outlives the call, and a buffer of the length given.
    if unsafe { GetVolumePathNameW(crate::longpath::wide(p).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]).to_lowercase())
}

/// Whether two paths start on the same drive letter (a look at the names only, for a drag on its way over a window: the drop checks
/// the real place, [`restore_into`]).
#[must_use]
pub fn same_drive(a: &Path, b: &Path) -> bool {
    let letter = |p: &Path| match p.components().next() {
        Some(Component::Prefix(x)) => match x.kind() {
            Prefix::Disk(c) | Prefix::VerbatimDisk(c) => Some(c.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    };
    letter(a).is_some() && letter(a) == letter(b)
}

/// The folder `dir` as it really is (links, junctions and short names followed, no `\\?\`), when an item whose `$R` is `data` may go
/// into it: it is a folder, in no bin, on the volume of `data` (a rename never leaves its volume: the other volume is Restore's).
fn target_dir(data: &Path, dir: &Path, vol: &dyn Fn(&Path) -> Option<String>) -> io::Result<PathBuf> {
    let bad = |m| io::Error::new(io::ErrorKind::InvalidInput, m);
    let real = fs::canonicalize(dir)?;
    let real = match real.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(r) if r.as_bytes().get(1) == Some(&b':') => PathBuf::from(r),
        _ => real,
    };
    let in_bin = |p: &Path| p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"));
    if !real.is_dir() || in_bin(dir) || in_bin(&real) {
        return Err(bad(winrust_common::t!("сюда восстановить нельзя", "it cannot be put back here", ja: "ここには戻せません", pt: "não pode ser restaurado aqui", zh: "无法还原到此处")));
    }
    match (vol(&real), vol(data)) {
        (Some(a), Some(b)) if a == b => Ok(real),
        _ => Err(bad(winrust_common::t!("это другой диск: используйте «Восстановить»", "that is another drive: use Restore", ja: "別のドライブです。「元に戻す」を使ってください", pt: "essa é outra unidade: use Restaurar", zh: "这是另一个驱动器：请使用“还原”"))),
    }
}

/// Puts an item into the folder `dir` under the name it had (the next "(n)" name when that is taken): a rename on the volume of its
/// `$R`, which the bin drag-out does.
///
/// # Errors
/// That the folder is no folder, is in a bin or on another volume, the name is no plain name, or what the move said; the item stays in
/// the bin then.
pub fn restore_into(it: &Item, dir: &Path) -> io::Result<PathBuf> {
    restore_into_with(it, dir, &volume_of)
}

fn restore_into_with(it: &Item, dir: &Path, vol: &dyn Fn(&Path) -> Option<String>) -> io::Result<PathBuf> {
    let name = it.orig.file_name().filter(|n| plain_name(n)).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, winrust_common::t!("у элемента нет обычного имени", "the item has no plain name", ja: "項目に通常の名前がありません", pt: "o item não tem um nome simples", zh: "该项目没有普通名称")))?;
    put_back(it, &target_dir(&it.data, dir, vol)?.join(name))
}

/// Deletes an item for good.
///
/// # Errors
/// What removing the `$R` file or folder said; the `$I` stays then, so the item is still in the list.
pub fn purge(it: &Item) -> io::Result<()> {
    remove_all(&it.data)?;
    let _ = fs::remove_file(&it.info);
    Ok(())
}

/// Removes a file or a folder tree, read-only files too. Links and junctions are removed, never followed.
pub(crate) fn remove_all(p: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(p)?;
    if m.permissions().readonly() {
        let mut pm = m.permissions();
        #[allow(clippy::permissions_set_readonly_false)] // Windows only: this clears the read-only attribute, nothing more
        pm.set_readonly(false);
        let _ = fs::set_permissions(p, pm);
    }
    if m.is_dir() && !m.file_type().is_symlink() {
        for e in fs::read_dir(p)? {
            remove_all(&e?.path())?;
        }
        fs::remove_dir(p)
    } else if std::os::windows::fs::FileTypeExt::is_symlink_dir(&m.file_type()) {
        fs::remove_dir(p) // a junction or folder link: only the link goes (is_dir() is false for it)
    } else {
        fs::remove_file(p)
    }
}

/// What a batch does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BinOp {
    #[default]
    Restore,
    /// Some items removed for good.
    Purge,
    /// Everything removed for good.
    Empty,
}

/// How a batch went: what the toast says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BinDone {
    pub op: BinOp,
    /// Items restored or removed.
    pub done: usize,
    /// Their size (what emptying frees).
    pub bytes: u64,
    /// The name of the first one that was done.
    pub first: String,
    /// (name, why) of the ones that were not.
    pub failed: Vec<(String, String)>,
}

/// An item that is gone already (another window, Explorer emptied it): its `$R` is not there. A `NotFound` with `$R` in place is
/// something else (the folder or the drive it should go to) and is reported, with the item left in the bin.
fn gone(it: &Item, e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(&it.data).is_err()
}

/// Does `op` to `items` one by one. An item that is gone already counts as neither done nor failed.
#[must_use]
pub fn apply(op: BinOp, items: &[Item]) -> BinDone {
    apply_with(op, items, |it| match op {
        BinOp::Restore => restore(it).map(|_| ()),
        BinOp::Purge | BinOp::Empty => purge(it),
    })
}

fn apply_with(op: BinOp, items: &[Item], f: impl Fn(&Item) -> io::Result<()>) -> BinDone {
    let mut r = BinDone { op, ..BinDone::default() };
    for it in items {
        match f(it) {
            Ok(()) => {
                if r.done == 0 {
                    r.first = it.name();
                }
                r.done += 1;
                r.bytes += it.size;
            }
            Err(e) if gone(it, &e) => {}
            Err(e) => r.failed.push((it.name(), e.to_string())),
        }
    }
    r
}

/// [`apply`] to the items called `ids` (their `$I` files), and to no others: emptying is the ids the question was asked about, not
/// whatever the bin holds by the time the worker looks. Runs on a worker.
#[must_use]
pub fn run(op: BinOp, ids: &[PathBuf]) -> BinDone {
    let items: Vec<Item> = ids.iter().filter_map(|i| item_at(i)).collect();
    apply(op, &items)
}

/// What a drag out of the bin does on its drop: the items called `ids` go into the folder `dir` under their old names, each on its own
/// (a folder on the volume of the bin they are in). Runs on a worker.
#[must_use]
pub fn run_into(ids: &[PathBuf], dir: &Path) -> BinDone {
    let items: Vec<Item> = ids.iter().filter_map(|i| item_at(i)).collect();
    apply_with(BinOp::Restore, &items, |it| restore_into(it, dir).map(|_| ()))
}

/// The search of the bin: every word of `q` somewhere in the item's original path, case ignored.
#[must_use]
pub fn matches(it: &Item, q: &str) -> bool {
    let p = it.orig.to_string_lossy().to_lowercase();
    q.split_whitespace().all(|w| p.contains(&w.to_lowercase()))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::os::windows::ffi::OsStrExt;

    use super::*;

    /// A version 2 `$I` file.
    fn v2(path: &str, size: u64, time: u64) -> Vec<u8> {
        let w: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let mut b = Vec::new();
        for n in [2u64, size, time] {
            b.extend(n.to_le_bytes());
        }
        b.extend((w.len() as u32).to_le_bytes());
        b.extend(w.iter().flat_map(|c| c.to_le_bytes()));
        b
    }

    /// A bin folder in the temp folder with `$I` and `$R` pairs: (id, original path, bytes, is a folder).
    pub(crate) fn bin(tag: &str, items: &[(&str, &str, u64, bool)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wr-bin-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        for (id, orig, size, dir) in items {
            fs::write(d.join(format!("$I{id}")), v2(orig, *size, 132_000_000_000_000_000)).unwrap();
            if *dir {
                fs::create_dir_all(d.join(format!("$R{id}")).join("inner")).unwrap();
                fs::write(d.join(format!("$R{id}")).join("inner").join("x.txt"), b"x").unwrap();
            } else {
                fs::write(d.join(format!("$R{id}")), vec![b'a'; *size as usize]).unwrap();
            }
        }
        d
    }

    #[test]
    fn a_name_with_a_lone_surrogate_keeps_its_units_for_the_restore() {
        let units: Vec<u16> = r"C:\a\x".encode_utf16().chain([0xD800]).chain(".txt".encode_utf16()).collect();
        let mut b = Vec::new();
        for n in [2u64, 1, 2] {
            b.extend(n.to_le_bytes());
        }
        b.extend(((units.len() + 1) as u32).to_le_bytes());
        b.extend(units.iter().chain([&0u16]).flat_map(|c| c.to_le_bytes()));
        let (_, _, p) = parse_info(&b).unwrap();
        assert_eq!(p.encode_wide().collect::<Vec<u16>>(), units, "not turned into U+FFFD");
        let it = Item { info: PathBuf::new(), data: PathBuf::new(), orig: PathBuf::from(p), size: 0, deleted: 0, dir: false };
        assert!(it.name().contains('\u{FFFD}'), "lossy only for display");
    }

    #[test]
    fn a_folder_with_a_junction_is_deleted_and_the_target_stays() {
        let d = std::env::temp_dir().join(format!("rx-bin-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("item")).unwrap();
        std::fs::create_dir_all(d.join("target")).unwrap();
        std::fs::write(d.join("target/keep.txt"), "x").unwrap();
        let ok = winrust_common::system::tool("cmd").args(["/c", "mklink", "/J"]).arg(d.join("item").join("link")).arg(d.join("target")).output().unwrap().status.success();
        assert!(ok, "mklink /J");
        super::remove_all(&d.join("item")).unwrap();
        assert!(!d.join("item").exists());
        assert!(d.join("target/keep.txt").is_file(), "the junction's target is not the bin's to delete");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn reads_info_files() {
        let (size, time, path) = parse_info(&v2(r"C:\a\b.txt", 1234, 99)).unwrap();
        assert_eq!((size, time, path), (1234, 99, OsString::from(r"C:\a\b.txt")));
        // version 1: a fixed 260 characters
        let mut v1 = Vec::new();
        for n in [1u64, 7, 8] {
            v1.extend(n.to_le_bytes());
        }
        let mut chars: Vec<u16> = r"D:\old.txt".encode_utf16().collect();
        chars.resize(260, 0);
        v1.extend(chars.iter().flat_map(|c| c.to_le_bytes()));
        assert_eq!(parse_info(&v1), Some((7, 8, OsString::from(r"D:\old.txt"))));
        assert!(parse_info(&v2("", 1, 1)).is_none(), "no path");
        assert!(parse_info(&v2(r"C:\a", 1, 1)[..30]).is_none(), "cut short");
        assert!(parse_info(&[3u8; 40]).is_none(), "unknown version");
        let mut huge = v2(r"C:\a", 1, 1);
        huge[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_info(&huge).is_none(), "a length past the end of the file");
    }

    #[test]
    fn the_desktops_row_is_told_by_its_name_alone_or_after_a_folder() {
        assert!(is_bin(Path::new(NAME)));
        assert!(is_bin(Path::new(&format!(r"C:\Users\x\Desktop\{NAME}"))));
        assert!(!is_bin(Path::new(r"C:\Users\x\Desktop\Recycle Bin.lnk")));
        assert!(!is_bin(Path::new("")));
    }

    #[test]
    fn the_address_of_the_bin_is_known_in_every_form() {
        for a in ["::{645FF040-5081-101B-9F08-00AA002F954E}", "shell:::{645ff040-5081-101b-9f08-00aa002f954e}", "shell:RecycleBinFolder", "shell:recyclebinfolder\\", "::{645FF040-5081-101B-9F08-00AA002E3085}", "\"::{645FF040-5081-101B-9F08-00AA002F954E}\""] {
            assert!(is_address(a), "{a}");
        }
        for a in ["::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "shell:Downloads", r"C:\Recycle", "shell:Personal", r"C:\x\RecycleBinFolder", r"D:\::{645FF040-5081-101B-9F08-00AA002F954E}"] {
            assert!(!is_address(a), "{a}");
        }
    }

    #[test]
    fn lists_a_bin_folder_and_skips_what_is_left_without_its_file() {
        let d = bin("list", &[("AAA.txt", r"C:\Users\x\Desktop\a.txt", 5, false), ("BBB", r"C:\Users\x\Docs\folder", 7, true)]);
        fs::write(d.join("$IORPHAN.txt"), v2(r"C:\gone.txt", 1, 1)).unwrap(); // no $RORPHAN.txt
        fs::write(d.join("desktop.ini"), b"[x]").unwrap();
        let mut v = list_in(&d);
        v.sort_by(|a, b| a.info.cmp(&b.info));
        let _ = fs::remove_dir_all(&d);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].name().as_str(), v[0].from().as_str(), v[0].size, v[0].dir), ("a.txt", r"C:\Users\x\Desktop", 5, false));
        assert_eq!((v[1].name().as_str(), v[1].dir), ("folder", true));
        assert!(list_in(Path::new(r"C:\no\such\bin")).is_empty());
    }

    #[test]
    fn the_names_a_restore_tries_are_the_old_one_then_numbered() {
        let p = |n, s: &str| numbered(Path::new(s), n);
        assert_eq!(p(1, r"C:\a\b.txt"), PathBuf::from(r"C:\a\b.txt"));
        assert_eq!(p(2, r"C:\a\b.txt"), PathBuf::from(r"C:\a\b (2).txt"));
        assert_eq!(p(3, r"C:\a\b.tar.gz"), PathBuf::from(r"C:\a\b.tar (3).gz"));
        assert_eq!(p(2, r"C:\a\dir"), PathBuf::from(r"C:\a\dir (2)"));
        assert_eq!(p(2, r"C:\a\.gitignore"), PathBuf::from(r"C:\a\.gitignore (2)"));
    }

    #[test]
    fn restoring_puts_the_item_back_makes_the_old_folder_and_never_overwrites() {
        let out = std::env::temp_dir().join(format!("wr-bin-test-{}-out", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        let (a, b) = (out.join("deep").join("a.txt"), out.join("deep").join("fold"));
        let d = bin("restore", &[("AAA.txt", a.to_str().unwrap(), 5, false), ("BBB", b.to_str().unwrap(), 7, true)]);
        let items = list_in(&d);
        let r = apply(BinOp::Restore, &items);
        assert_eq!((r.done, r.failed.len()), (2, 0), "{r:?}");
        assert_eq!(fs::read(&a).unwrap(), b"aaaaa", "the folder was made again");
        assert!(b.join("inner").join("x.txt").exists());
        assert!(list_in(&d).is_empty(), "the pair of files is gone from the bin");
        // a second item with the same place does not overwrite the first
        let d2 = bin("restore2", &[("CCC.txt", a.to_str().unwrap(), 3, false)]);
        let r = apply(BinOp::Restore, &list_in(&d2));
        assert_eq!(r.done, 1);
        assert_eq!(fs::read(out.join("deep").join("a (2).txt")).unwrap(), b"aaa");
        assert_eq!(fs::read(&a).unwrap(), b"aaaaa");
        // one that is gone already is no failure and no restore
        assert_eq!(apply(BinOp::Restore, &items), BinDone { op: BinOp::Restore, ..BinDone::default() });
        let _ = fs::remove_dir_all(&out);
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(&d2);
    }

    #[test]
    fn deleting_for_good_removes_files_and_trees_read_only_ones_too_and_counts_the_bytes() {
        let d = bin("purge", &[("AAA.txt", r"C:\x\a.txt", 5, false), ("BBB", r"C:\x\fold", 7, true), ("CCC.txt", r"C:\x\ro.txt", 3, false)]);
        let mut perm = fs::metadata(d.join("$RCCC.txt")).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(d.join("$RCCC.txt"), perm).unwrap();
        let items = list_in(&d);
        assert_eq!(items.len(), 3);
        let r = apply(BinOp::Purge, &items);
        assert_eq!((r.done, r.bytes, r.failed.len()), (3, 15, 0), "{r:?}");
        assert!(r.first.ends_with(".txt") || r.first == "fold");
        let left: Vec<String> = fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(left.is_empty(), "{left:?}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn restore_refuses_a_path_that_is_not_a_plain_path_on_the_bins_drive_and_leaves_the_item() {
        let info = Path::new(r"C:\$Recycle.Bin\S-1\$IAAA.txt");
        for ok in [r"C:\a\b.txt", r"c:\a", r"C:\a b\c (2).d"] {
            assert!(check_orig(Path::new(ok), info).is_ok(), "{ok}");
        }
        for bad in [r"C:\a\..\..\Windows\x.dll", r"C:\a\.\b", r"C:\a\.. \b", r"D:\a\b.txt", r"\\?\C:\a\b", r"\\server\share\b", r"\\.\PhysicalDrive0", r"C:b.txt", r"\a\b", r"C:\", r"C:\a\b:stream", "a.txt", ""] {
            assert!(check_orig(Path::new(bad), info).is_err(), "{bad}");
        }
        // through restore: nothing moves, the item stays and is reported
        let d = bin("evil", &[("AAA.txt", r"C:\Windows\..\evil\a.txt", 5, false), ("BBB.txt", r"\\?\C:\x\b.txt", 5, false)]);
        let items = list_in(&d);
        let r = apply(BinOp::Restore, &items);
        assert_eq!((r.done, r.failed.len()), (0, 2), "{r:?}");
        assert_eq!(list_in(&d).len(), 2, "both are still in the bin");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn restore_never_replaces_what_another_process_put_there_and_takes_the_next_name() {
        let out = std::env::temp_dir().join(format!("wr-bin-test-{}-race-out", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        fs::create_dir_all(&out).unwrap();
        let (a, b) = (out.join("a.txt"), out.join("b.txt"));
        fs::write(&b, b"theirs").unwrap();
        // the move itself fails on a taken name (what a file made between the look and the move meets)
        let d = bin("race", &[("AAA.txt", a.to_str().unwrap(), 3, false)]);
        let src = d.join("$RAAA.txt");
        let e = move_new(&src, &b).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
        assert_eq!(fs::read(&b).unwrap(), b"theirs");
        assert!(src.exists());
        // and the loop goes on to "(2)" when the first name is taken
        fs::write(&a, b"theirs too").unwrap();
        let r = apply(BinOp::Restore, &list_in(&d));
        assert_eq!(r.done, 1, "{r:?}");
        assert_eq!(fs::read(&a).unwrap(), b"theirs too");
        assert_eq!(fs::read(out.join("a (2).txt")).unwrap(), b"aaa");
        let _ = fs::remove_dir_all(&out);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn only_a_missing_r_file_counts_as_gone_any_other_not_found_is_reported() {
        let d = bin("gone", &[("AAA.txt", r"C:\x\a.txt", 5, false)]);
        let it = list_in(&d).remove(0);
        let nf = io::Error::from(io::ErrorKind::NotFound);
        assert!(!gone(&it, &nf), "$R is there: the destination is what is missing");
        assert!(!gone(&it, &io::Error::from(io::ErrorKind::PermissionDenied)));
        fs::remove_file(&it.data).unwrap();
        assert!(gone(&it, &nf), "$R is not there: someone else did it");
        // through apply: gone is no failure, no done
        assert_eq!(apply(BinOp::Purge, std::slice::from_ref(&it)), BinDone { op: BinOp::Purge, ..BinDone::default() });
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_search_wants_every_word_somewhere_in_the_original_path() {
        let it = Item { info: PathBuf::new(), data: PathBuf::new(), orig: PathBuf::from(r"C:\Users\x\Desktop\frame_001.png"), size: 0, deleted: 0, dir: false };
        assert!(matches(&it, ""));
        assert!(matches(&it, "FRAME desktop"));
        assert!(matches(&it, "  desktop  "));
        assert!(!matches(&it, "frame jpg"));
    }

    /// A bin made like the real one (`<temp>\$Recycle.Bin\<SID>`, so that its `$R` files are told as the bin's), and the folder it is in.
    pub(crate) fn sid_bin(tag: &str, items: &[(&str, &str, u64, bool)]) -> (PathBuf, PathBuf) {
        let d = bin(&format!(r"{tag}\$Recycle.Bin\S-1-5-21-1-2-3-1001"), items);
        let root = d.parent().unwrap().parent().unwrap().to_path_buf();
        (root, d)
    }

    #[test]
    fn a_drag_out_of_the_bin_carries_r_files_straight_in_a_bin_folder_and_nothing_else() {
        for yes in [r"C:\$Recycle.Bin\S-1-5-21-1\$RAB12.txt", r"d:\$recycle.bin\S-1\$Rab", r"C:\$Recycle.Bin\S-1\$R3F9A2B"] {
            assert!(is_bin_data(Path::new(yes)), "{yes}");
        }
        for no in [r"C:\x\$RAB12.txt", r"C:\$Recycle.Bin\S-1\$IAB12.txt", r"C:\$Recycle.Bin\S-1\sub\$RAB", r"C:\$Recycle.Bin\$RAB", r"C:\$Recycle.Bin\S-1\RAB", r"C:\a.txt", ""] {
            assert!(!is_bin_data(Path::new(no)), "{no}");
        }
        // an item is found by its `$R` only when its `$I` is there to read
        let (root, d) = sid_bin("find", &[("AAA.txt", r"C:\Users\x\note.txt", 5, false)]);
        let it = item_of_data(&d.join("$RAAA.txt")).unwrap();
        assert_eq!((it.name().as_str(), it.info.clone()), ("note.txt", d.join("$IAAA.txt")));
        fs::remove_file(d.join("$IAAA.txt")).unwrap();
        assert!(item_of_data(&d.join("$RAAA.txt")).is_none(), "no record: not an item");
        assert!(item_of_data(&root.join("$RAAA.txt")).is_none(), "outside a bin folder");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn dropping_items_into_a_folder_puts_them_there_under_their_old_names_and_never_over_anything() {
        let (root, d) = sid_bin("into", &[("AAA.txt", r"C:\old\note.txt", 5, false), ("BBB", r"C:\old\fold", 7, true), ("CCC.txt", r"D:\else\note.txt", 3, false)]);
        let to = root.join("target");
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("fold"), b"a file called like the folder").unwrap();
        let ids: Vec<PathBuf> = ["AAA.txt", "BBB", "CCC.txt"].iter().map(|i| d.join(format!("$I{i}"))).collect();
        let r = run_into(&ids, &to);
        assert_eq!((r.done, r.failed.len()), (3, 0), "{r:?}");
        assert_eq!(fs::read(to.join("note.txt")).unwrap(), b"aaaaa", "the old name");
        assert_eq!(fs::read(to.join("note (2).txt")).unwrap(), b"aaa", "the name was taken by the first: the next one");
        assert!(to.join("fold (2)").join("inner").join("x.txt").is_file(), "a folder item, whole, under the next free name");
        assert_eq!(fs::read(to.join("fold")).unwrap(), b"a file called like the folder", "what was there is untouched");
        assert!(list_in(&d).is_empty(), "every `$R` and `$I` is gone from the bin");
        assert_eq!(fs::read_dir(&to).unwrap().count(), 4, "nothing else is left in the folder");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn putting_items_into_a_place_that_is_no_folder_or_is_a_bin_fails_and_leaves_them_in_the_bin() {
        let (root, d) = sid_bin("into-bad", &[("AAA.txt", r"C:\old\a.txt", 5, false), ("BBB.txt", r"C:\old\a:b", 5, false), ("CCC.txt", r"C:\old\...", 5, false)]);
        let all: Vec<PathBuf> = ["AAA.txt", "BBB.txt", "CCC.txt"].iter().map(|i| d.join(format!("$I{i}"))).collect();
        let r = run_into(&all[..1], &root.join("no-such-folder"));
        assert_eq!((r.done, r.failed.len()), (0, 1), "a folder that is not there: {r:?}");
        fs::write(root.join("file"), b"x").unwrap();
        assert_eq!(run_into(&all[..1], &root.join("file")).failed.len(), 1, "a file is no folder");
        assert_eq!(run_into(&all[..1], &d).failed.len(), 1, "not into a bin (the bin is the place it is taken from)");
        assert_eq!(run_into(&all[..1], &root.join("$Recycle.Bin")).failed.len(), 1);
        // a name from the record that is not a plain name is not made
        let r = run_into(&all[1..], &root);
        assert_eq!((r.done, r.failed.len()), (0, 2), "{r:?}");
        assert_eq!(list_in(&d).len(), 3, "all three are still in the bin");
        assert_eq!(fs::read_dir(&root).unwrap().flatten().filter(|e| e.file_name() != "$Recycle.Bin" && e.file_name() != "file").count(), 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn another_volume_is_refused_and_the_item_stays_in_the_bin() {
        let (root, d) = sid_bin("volume", &[("AAA.txt", r"C:\old\a.txt", 5, false), ("BBB", r"C:\old\fold", 7, true)]);
        let to = root.join("target");
        fs::create_dir_all(&to).unwrap();
        // the volume of the folder is not the volume of the bin
        let elsewhere = |p: &Path| Some(if p.to_string_lossy().contains("$Recycle.Bin") { r"c:\" } else { r"e:\" }.to_string());
        let items = list_in(&d);
        let r = apply_with(BinOp::Restore, &items, |it| restore_into_with(it, &to, &elsewhere).map(|_| ()));
        assert_eq!((r.done, r.failed.len()), (0, 2), "{r:?}");
        assert!(r.failed[0].1.contains("Восстановить"), "it says what to do: {r:?}");
        assert_eq!(fs::read_dir(&to).unwrap().count(), 0, "nothing is made there");
        assert_eq!(list_in(&d).len(), 2, "both are still in the bin, whole");
        assert!(d.join("$RBBB").join("inner").join("x.txt").is_file() && d.join("$RAAA.txt").is_file());
        // a volume Windows cannot name is no guess either
        assert!(restore_into_with(&items[0], &to, &|_| None).is_err());
        // and the real volumes of one temp folder are the same one
        assert_eq!(volume_of(&to), volume_of(&d));
        assert!(volume_of(&to).is_some());
        let r = apply_with(BinOp::Restore, &items, |it| restore_into_with(it, &to, &volume_of).map(|_| ()));
        assert_eq!((r.done, r.failed.len()), (2, 0), "{r:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_junction_into_a_bin_is_a_bin_whatever_it_is_called() {
        let (root, d) = sid_bin("junction", &[("AAA.txt", r"C:\old\a.txt", 5, false)]);
        let jn = root.join("innocent");
        let made = winrust_common::system::tool("cmd").args(["/c", "mklink", "/J"]).arg(&jn).arg(&d).output().map(|o| o.status.success()).unwrap_or(false);
        if made {
            assert!(target_dir(&d.join("$RAAA.txt"), &jn, &volume_of).is_err(), "the real place is in a bin");
            assert_eq!(run_into(&[d.join("$IAAA.txt")], &jn).failed.len(), 1);
            assert_eq!(list_in(&d).len(), 1);
            let _ = fs::remove_dir(&jn);
        }
        // a plain folder is given by its real name, without the `\\?\`
        let real = target_dir(&d.join("$RAAA.txt"), &root, &volume_of).unwrap();
        assert!(!real.to_string_lossy().starts_with(r"\\?\"), "{real:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_look_at_the_names_tells_the_same_drive_for_a_drag_on_its_way() {
        let p = Path::new;
        assert!(same_drive(p(r"C:\$Recycle.Bin\S-1\$RAB"), p(r"c:\Users\x")));
        assert!(!same_drive(p(r"C:\$Recycle.Bin\S-1\$RAB"), p(r"D:\x")));
        assert!(!same_drive(p(r"C:\a"), p(r"\\server\share\x")) && !same_drive(p(r"\\a\b\c"), p(r"\\a\b\c")) && !same_drive(p(r"C:\a"), p("::bin")));
    }

    #[test]
    fn native_recycle_round_trips_files_folders_readonly_and_junctions() {
        let (root, bin) = sid_bin("native-send", &[]);
        let f = root.join("archive.zip");
        fs::write(&f, b"0123456789").unwrap();
        let ro = root.join("ro.txt");
        fs::write(&ro, b"ro").unwrap();
        let mut perm = fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&ro, perm).unwrap();
        let dir = root.join("folder");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/a.bin"), b"hello").unwrap();

        let it_f = send_to_bin(&bin, &f, &|| false).unwrap();
        let it_ro = send_to_bin(&bin, &ro, &|| false).unwrap();
        let it_d = send_to_bin(&bin, &dir, &|| false).unwrap();
        assert!(!f.exists() && !ro.exists() && !dir.exists());
        assert!(it_f.info.file_name().unwrap().to_string_lossy().ends_with(".zip"));
        assert_eq!((it_f.size, it_ro.size, it_d.size), (10, 2, 5));
        assert!(!it_f.dir && !it_ro.dir && it_d.dir);

        let listed = list_in(&bin);
        assert_eq!(listed.len(), 3);
        let r = apply(BinOp::Restore, &listed);
        assert_eq!((r.done, r.failed.len()), (3, 0), "{r:?}");
        assert_eq!(fs::read(&f).unwrap(), b"0123456789");
        assert_eq!(fs::read(&ro).unwrap(), b"ro");
        assert_eq!(fs::read(dir.join("sub/a.bin")).unwrap(), b"hello");
        assert!(list_in(&bin).is_empty());

        let mut p2 = fs::metadata(&ro).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p2.set_readonly(false);
        let _ = fs::set_permissions(&ro, p2);
        let _ = fs::remove_dir_all(&root);
    }

    /// Only lists: the real bin of whoever runs this is read and never changed (`cargo test -- --ignored`).
    #[test]
    #[ignore = "reads the real Recycle Bin of this machine"]
    fn the_real_bin_lists() {
        let v = list();
        println!("{} items in the real Recycle Bin", v.len());
        assert!(v.iter().all(|i| i.info.file_name().is_some_and(|n| n.to_string_lossy().starts_with("$I")) && !i.orig.as_os_str().is_empty()));
    }
}
