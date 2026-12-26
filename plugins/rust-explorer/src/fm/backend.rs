//! What the file manager asks of the machine: listing a folder, the places in the left pane, the shell's context menu, the clipboard, file
//! operations, thumbnails. The window talks to a [`Backend`], so a render, a benchmark, a self-test and a test run it on a fake that
//! touches nothing (`demo::Fake`, which records what it was asked); only [`Real`] reads the disk and changes it.
//!
//! Everything that can run a modal loop (the shell's file operation, a drag, a message box, the bar's menu while it waits) is not done
//! inside the window's own call: [`Real`] queues it (`live::defer`) and the window runs it once its message is handled, with nothing
//! of the window borrowed, then tells the window to list the folder again.
use std::path::{Path, PathBuf};

use super::look::{DriveKind, IconKind};
use crate::Row;

pub use crate::jobs::{End as JobEnd, How, View as JobView};
pub use crate::recycle::{BinDone, BinOp, Item as BinItem};
pub use super::newtypes::NewType;
pub use crate::search::Scope;
pub(crate) use crate::files::Wait;

/// How a listing is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opts {
    /// 0 name, 1 date modified, 2 type, 3 size (the columns of the window).
    pub col: usize,
    pub asc: bool,
    pub hidden: bool,
    pub group: bool,
    pub folders_first: bool,
    /// The icons view (its tiles are asked for thumbnails; the date headings stand over them as over the rows of the list).
    pub icons: bool,
}

/// "Now" for the dates of a listing: FILETIME ticks (UTC) and the offset of the local time in ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub now: i64,
    pub off: i64,
}

/// A place of the left pane.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub title: String,
    pub path: PathBuf,
    pub icon: IconKind,
    pub pinned: bool,
}

impl Place {
    /// A folder the user pinned: it stands in the group "Pinned". (The standard folders are pins too, with an icon of their own, and
    /// stay under "Quick access" with Home.)
    #[must_use]
    pub fn own(&self) -> bool {
        self.pinned && !matches!(self.icon, IconKind::Folder(Some(_)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DriveInfo {
    pub root: PathBuf,
    /// "Local Disk (C:)".
    pub label: String,
    pub kind: DriveKind,
    pub fs: String,
    pub total: u64,
    pub free: u64,
    pub removable: bool,
}

impl DriveInfo {
    /// How full the drive is, 0 to 100.
    #[must_use]
    pub fn used_pct(&self) -> u32 {
        if self.total == 0 { 0 } else { ((1.0 - self.free as f64 / self.total as f64) * 100.0).round() as u32 }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    /// The rows over the drives as the sidebar shows them: Home, the standard folders that are pinned, then the user's own pins. The two
    /// groups are one list on disk (`crate::pins`), and each keeps the order it has there.
    pub quick: Vec<Place>,
    pub drives: Vec<DriveInfo>,
}

impl Places {
    /// `quick` in the order of the list of pins (Home first): the user's own pins go under the rest.
    #[must_use]
    pub fn new(mut quick: Vec<Place>, drives: Vec<DriveInfo>) -> Self {
        quick.sort_by_key(Place::own);
        // the rows have ids 210 and up, and 300 is This PC: the 91st would open This PC and the next ones the drives
        quick.truncate(super::model::MAX_PLACES);
        Self { quick, drives }
    }
}

/// What a search found.
pub struct Found {
    pub rows: Vec<Row>,
    /// What the line over the results adds ("stopped early", the other layout's query).
    pub more: String,
    /// Where it looked.
    pub scope: Scope,
}

/// What the preview pane shows of an item beyond its row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// A folder's folders and files, `+` when it has more than is counted.
    pub contains: Option<(usize, usize, bool)>,
    /// A folder's size when the backend knows it (the window otherwise shows what the Size column was filled with).
    pub size: Option<u64>,
    pub dims: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    /// "Group by date" (a file in the settings folder, as before).
    Group,
    /// "Folders first" (on unless the old marker file is there).
    FoldersFirst,
}

/// What the window asks to have done.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// A file: its default app, or the photo viewer for a picture and the video player for a video.
    Open(PathBuf),
    /// Files were dragged over this tab long enough: the window shows it (`MSG_TAB_HOP`; a drag has no `Cx` to do it with).
    TabHop(usize),
    /// A `\\server\share` typed in the address box that is not open: Windows asks for the login, on a worker (it waits for the server
    /// and the box). The window gets `MSG_NET` with a `Box<(PathBuf, bool)>`: the path and whether it is a folder now.
    NetConnect(PathBuf),
    /// Windows' own "Map Network Drive" dialog, on a worker (it stays open as long as the user likes); the sidebar lists the drives
    /// again when it closes (`MSG_PLACES`).
    MapDrive,
    /// "Run as administrator".
    RunAs(PathBuf),
    /// A command typed in the address box: the program, started in the folder shown.
    Command { exe: PathBuf, args: String, dir: PathBuf },
    /// Files were dropped on a program: it is started with them on its command line.
    OpenFiles { exe: PathBuf, files: Vec<PathBuf> },
    Clip { paths: Vec<PathBuf>, cut: bool },
    Paste(PathBuf),
    /// Shortcuts in `dir`: to what is on the clipboard (`of` empty), or to `of` (dragged with Alt).
    Shortcuts { dir: PathBuf, of: Vec<PathBuf> },
    Delete { paths: Vec<PathBuf>, dir: PathBuf },
    /// Shift+Del, after the window's question was answered: deleted for good, past the Recycle Bin.
    Purge { paths: Vec<PathBuf>, dir: PathBuf },
    Props(PathBuf),
    /// A tab holding `dir` was pulled off the window: the file manager window under the pointer takes it, else a new one opens.
    TearTab(PathBuf),
    /// Windows' one Properties window for several items.
    PropsOf(Vec<PathBuf>),
    /// Ctrl+Z / Ctrl+Y: the last file operation of this program is undone, or done again (`crate::undo`). The window is told what came
    /// of it (`MSG_SAY`) and lists the folder again.
    Undo,
    Redo,
    /// The bar's menu for these (the shell's items drawn by the bar); the window shows its own when there is none.
    ItemMenu { dir: PathBuf, paths: Vec<PathBuf>, at: Option<(f32, f32)> },
    /// Starts an OLE drag of the paths (the window sees the drop on itself as a drop).
    Drag(Vec<PathBuf>),
    DropOn { paths: Vec<PathBuf>, to: PathBuf, copy: bool },
    /// Native Rust file transfer with an explicit conflict decision from the window's dialog.
    Transfer { paths: Vec<PathBuf>, to: PathBuf, cut: bool, from_clip: bool, conflict: crate::jobs::Conflict },
    Zip { dir: PathBuf, paths: Vec<PathBuf> },
    Extract { dir: PathBuf, paths: Vec<PathBuf> },
    CopyPaths(Vec<PathBuf>),
    /// The picture becomes the desktop background.
    Wallpaper(PathBuf),
    Pin(PathBuf),
    /// A pin dragged into the gap before another pin of Quick access (the end of the list when `before` is None).
    MovePin { path: PathBuf, before: Option<PathBuf> },
    Terminal(PathBuf),
    DiskUsage(PathBuf),
    /// Folder sizes for the Size column, one at a time in the background.
    Sizes { dir: PathBuf, names: Vec<String> },
    /// A picture of the file (its thumbnail, or its icon) from a worker.
    Thumb { path: PathBuf, icon: bool, size: i32 },
    Eject(PathBuf),
    JobCancel,
    /// Holds the running job, or lets it go on.
    JobPause(bool),
    /// Goes on with what the failed job of this number could not do; the second lets it go.
    JobRetry(u64),
    JobForget(u64),
    /// Takes one paste out of the queue.
    JobDrop(u64),
    /// The "Choose an app" window (`crate::openwith`): what can open the file. A worker gathers it and the window gets `MSG_APPS`
    /// twice (the apps of the file's type, then all the others) and a `MSG_APP_ICON` for each app.
    Apps(PathBuf),
    /// The file in this app, this once (no association is written). The window that asked is told when it does not start.
    OpenWith { app: crate::openwith::AppEntry, file: PathBuf },
    /// Windows' file dialog for a program, which then gets the file.
    BrowseApp(PathBuf),
    /// The folder shown changed: other programs that ask the shell what this window shows are told, and the folder is watched.
    Navigated(PathBuf),
    /// Nothing is watched (This PC, search results).
    Unwatch,
    /// The search the window waited for is left: its walk may stop.
    SearchStop,
    /// The window exists: it takes the messages the host does not know.
    Start,
    /// Registers the window as a shell window (after the first frame: Windows' shell is asked, which takes a moment).
    Register,
    /// The Recycle Bin: puts these items (their `$I` files) back where they were deleted from. A worker does it and the window gets
    /// `MSG_BIN_DONE` with a [`BinDone`].
    BinRestore(Vec<PathBuf>),
    /// The Recycle Bin: deletes these items for good (the same way).
    BinPurge(Vec<PathBuf>),
    /// The Recycle Bin: deletes these for good: everything it held when the question "Empty the Recycle Bin?" was put up, and nothing
    /// that came into it since.
    BinEmpty(Vec<PathBuf>),
    /// The Recycle Bin: its items (their `$I` files) were dropped on the folder `to`: they go in under their old names, from this drive
    /// or another (a copy, then the original goes). The same worker and answer as `BinRestore`.
    BinTake { ids: Vec<PathBuf>, to: PathBuf },
}

pub trait Backend: Send + Sync {
    fn clock(&self) -> Clock;
    /// The rows of `dir` (date headings included when `o.group`), None when it cannot be read.
    fn list(&self, dir: &Path, o: &Opts) -> Option<Vec<Row>>;
    /// [`Backend::list`] to look at only (the watcher asks whether anything changed): it does not make what workers were asked for stale.
    fn peek(&self, dir: &Path, o: &Opts) -> Option<Vec<Row>> {
        self.list(dir, o)
    }
    /// Puts `rows` (a listing without date headings) in the order of `o`, with the date headings when `o.group`.
    fn sort(&self, rows: &mut Vec<Row>, o: &Opts);
    /// A folder (or something inside an archive) the address bar may open.
    fn is_target(&self, p: &Path) -> bool;
    /// The bar is there to draw the shell's menu of an item.
    fn bar(&self) -> bool;
    fn places(&self) -> Places;
    /// Search number `seq` for `q` from `dir`. None: a worker looks and the window gets `MSG_FOUND` with a `Box<(u32, Found)>`; the
    /// made-up machine answers at once.
    fn search(&self, owner: isize, seq: u32, dir: &Path, q: &str, scope: Option<Scope>) -> Option<Found>;
    fn flag(&self, f: Flag) -> bool;
    fn set_flag(&self, f: Flag, on: bool);
    /// A small setting the window keeps for next time (the size of the icons, the width of the sidebar): its text, if it was ever set.
    fn setting(&self, _name: &str) -> Option<String> {
        None
    }
    fn set_setting(&self, _name: &str, _value: &str) {}
    /// Makes "New folder" / "New text document.txt" in `dir`; the name it got.
    fn new_entry(&self, dir: &Path, folder: bool) -> Option<String>;
    /// Makes a new file of a registered type in `dir`; the name it got.
    fn new_typed(&self, dir: &Path, t: &NewType) -> Result<String, String> {
        super::newtypes::make(dir, t)
    }
    fn rename(&self, dir: &Path, old: &str, new: &str) -> Result<(), String>;
    /// `paths` as files on disk: things inside an archive are taken out of it first.
    fn real_paths(&self, paths: &[PathBuf]) -> Result<Vec<PathBuf>, String>;
    fn facts(&self, path: &Path) -> Facts;
    fn job(&self) -> Option<JobView>;
    /// A copy, packing or unpacking runs (only one at a time).
    fn busy(&self) -> bool;
    /// The pastes that wait for the running job.
    fn queue(&self) -> Vec<Wait> {
        Vec::new()
    }
    /// The running job is asked to stop and the waiting pastes are dropped; true when the job now ends by itself (`WM_JOB` follows).
    fn stop_jobs(&self) -> bool {
        false
    }
    /// An app of ours is installed ("photoview", "winrust-disk").
    fn tool(&self, name: &str) -> bool;
    /// The listing counter: a new listing makes what workers were asked for before stale.
    fn era(&self) -> u32;
    /// Windows' "single-click to open an item" folder option (#139): a click opens, a click on empty space goes up.
    fn single_click(&self) -> bool {
        false
    }
    /// The clipboard holds something Paste can take (files, or shell items such as a phone's), else Paste is greyed out (#438).
    fn can_paste(&self) -> bool {
        true
    }
    /// The files on the clipboard (paths, and whether they were cut), for the marks on the rows (#681).
    fn clip_files(&self) -> Option<(Vec<PathBuf>, bool)> {
        None
    }
    /// What the Recycle Bin holds (the bin is a place of the window like This PC: it is no folder). None: a worker reads it and the
    /// window gets `MSG_BIN_ITEMS` with a `Box<(u32, Vec<BinItem>)>`, `seq` and the items (nothing is started while there is no
    /// window yet: `owner` 0); the made-up machine answers at once.
    fn bin_items(&self, _owner: isize, _seq: u32) -> Option<Vec<BinItem>> {
        Some(Vec::new())
    }
    /// The program a command of the address box stands for (Windows' folders and the PATH), if there is one.
    fn program(&self, _name: &str) -> Option<PathBuf> {
        None
    }
    fn run(&self, owner: isize, d: Do);
}

// ---------------------------------------------------------------------------------------------------------------------
// the machine

pub struct Real;

/// `%APPDATA%\rust-explorer\<name>.txt`, where [`Backend::set_setting`] keeps a setting.
fn setting_file(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("rust-explorer").join(format!("{name}.txt"))
}

impl Backend for Real {
    fn clock(&self) -> Clock {
        use windows_sys::Win32::{Foundation::FILETIME, Storage::FileSystem::FileTimeToLocalFileTime};
        let now = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() / 100) as i64) + 116_444_736_000_000_000;
        let (utc, mut local) = (FILETIME { dwLowDateTime: now as u32, dwHighDateTime: (now >> 32) as u32 }, FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 });
        // SAFETY: two locals.
        let off = if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } != 0 { ((local.dwHighDateTime as i64) << 32 | local.dwLowDateTime as i64) - now } else { 0 };
        Clock { now, off }
    }

    fn list(&self, dir: &Path, o: &Opts) -> Option<Vec<Row>> {
        let rows = self.peek(dir, o);
        if rows.is_some() {
            crate::GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        rows
    }

    fn peek(&self, dir: &Path, o: &Opts) -> Option<Vec<Row>> {
        use std::sync::atomic::Ordering::Relaxed;
        crate::SORT_COL.store(o.col, Relaxed);
        crate::SORT_ASC.store(o.asc, Relaxed);
        crate::SHOW_HIDDEN.store(o.hidden, Relaxed);
        crate::rows_of(dir)
    }

    fn sort(&self, rows: &mut Vec<Row>, o: &Opts) {
        if o.group {
            crate::bucket_refresh();
        }
        crate::sort_rows_with(rows, o.col, o.asc, !o.folders_first, o.group);
        crate::add_headers_with(rows, o.group);
    }

    fn is_target(&self, p: &Path) -> bool {
        p.is_dir() || crate::zipx::split_zip(p).is_some()
    }

    fn bar(&self) -> bool {
        super::live::bar()
    }

    fn can_paste(&self) -> bool {
        crate::sh::can_paste()
    }

    fn clip_files(&self) -> Option<(Vec<PathBuf>, bool)> {
        crate::sh::clip_files()
    }

    fn places(&self) -> Places {
        super::live::places()
    }

    fn search(&self, owner: isize, seq: u32, dir: &Path, q: &str, scope: Option<Scope>) -> Option<Found> {
        super::live::search(owner, seq, dir.to_path_buf(), q.to_string(), scope);
        None
    }

    fn flag(&self, f: Flag) -> bool {
        match f {
            Flag::Group => crate::group_marker().exists(),
            Flag::FoldersFirst => !crate::mixed_marker().exists(),
        }
    }

    fn set_flag(&self, f: Flag, on: bool) {
        let (k, present) = match f {
            Flag::Group => (crate::group_marker(), on),
            Flag::FoldersFirst => (crate::mixed_marker(), !on),
        };
        if present {
            if let Some(d) = k.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(&k, "1");
        } else {
            let _ = std::fs::remove_file(&k);
        }
    }

    fn setting(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(setting_file(name)).ok()
    }

    fn set_setting(&self, name: &str, value: &str) {
        let f = setting_file(name);
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, value);
    }

    fn new_entry(&self, dir: &Path, folder: bool) -> Option<String> {
        use winrust_common::t;
        let base = if folder {
            t!("Новая папка", "New folder", ja: "新しいフォルダー", pt: "Nova pasta", zh: "新建文件夹")
        } else {
            t!("Новый текстовый документ.txt", "New text document.txt", ja: "新しいテキスト ドキュメント.txt", pt: "Novo documento de texto.txt", zh: "新建文本文档.txt")
        };
        crate::new_entry_named(dir, base, folder)
    }

    fn rename(&self, dir: &Path, old: &str, new: &str) -> Result<(), String> {
        let (from, to) = (dir.join(old), dir.join(new));
        crate::rename_keep(&from, &to).map_err(|e| crate::rename_failed(new, &e))?;
        crate::undo::record_rename(&from, &to);
        Ok(())
    }

    fn real_paths(&self, paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
        crate::real_paths(paths)
    }

    fn facts(&self, path: &Path) -> Facts {
        let mut f = Facts::default();
        if path.is_dir() && crate::zipx::split_zip(path).is_none() {
            // enough to say "3 folders, 12 files"; a folder of a million entries is not read to its end
            const CAP: usize = 5000;
            let (mut d, mut n, mut cut) = (0, 0, false);
            for (i, e) in std::fs::read_dir(path).into_iter().flatten().flatten().enumerate() {
                if i >= CAP {
                    cut = true;
                    break;
                }
                if e.file_type().is_ok_and(|t| t.is_dir()) { d += 1 } else { n += 1 }
            }
            f.contains = Some((d, n, cut));
        }
        f
    }

    fn job(&self) -> Option<JobView> {
        crate::jobs::progress()
    }

    fn busy(&self) -> bool {
        crate::jobs::busy()
    }

    fn queue(&self) -> Vec<Wait> {
        crate::queue()
    }

    fn stop_jobs(&self) -> bool {
        crate::jobs::cancel()
    }

    fn tool(&self, name: &str) -> bool {
        crate::tool(name).is_some()
    }

    fn era(&self) -> u32 {
        crate::GEN.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn single_click(&self) -> bool {
        use windows_sys::Win32::UI::Shell::{SHELLFLAGSTATE, SHGetSettings, SSF_DOUBLECLICKINWEBVIEW};
        // SAFETY: a plain query into a zeroed struct of ours.
        let mut f: SHELLFLAGSTATE = unsafe { std::mem::zeroed() };
        unsafe { SHGetSettings(&mut f, SSF_DOUBLECLICKINWEBVIEW) };
        f._bitfield & 0x20 == 0 // fDoubleClickInWebView, the 6th flag
    }

    fn bin_items(&self, owner: isize, seq: u32) -> Option<Vec<BinItem>> {
        if owner != 0 {
            super::live::read_bin(owner, seq);
        }
        None
    }

    fn program(&self, name: &str) -> Option<PathBuf> {
        crate::program_on_path(name)
    }

    fn run(&self, owner: isize, d: Do) {
        super::live::run(owner, d);
    }
}

#[cfg(test)]
mod real_tests {
    use super::*;

    #[test]
    fn a_rename_in_a_folder_never_replaces_another_file() {
        let d = std::env::temp_dir().join(format!("rx-fmrename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("Отчёт.txt"), "theirs").unwrap();
        std::fs::write(d.join("new.txt"), "mine").unwrap();
        let hidden = winrust_common::system::tool("attrib").arg("+h").arg(d.join("Отчёт.txt")).status().unwrap();
        assert!(hidden.success());
        // the same file to NTFS as the hidden one, though the letters differ
        assert!(Real.rename(&d, "new.txt", "отчёт.txt").is_err());
        assert_eq!(std::fs::read_to_string(d.join("Отчёт.txt")).unwrap(), "theirs");
        assert_eq!(std::fs::read_to_string(d.join("new.txt")).unwrap(), "mine");
        // a change of case of its own name is still a rename
        Real.rename(&d, "new.txt", "New.txt").unwrap();
        assert!(std::fs::read_dir(&d).unwrap().flatten().any(|e| e.file_name() == "New.txt"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
