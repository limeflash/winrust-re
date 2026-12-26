//! Ctrl+Z / Ctrl+Y for the file operations this program does (file manager and desktop): rename, move, copy, a new folder or file,
//! delete to the Recycle Bin. The history is in memory, one for the process.
//!
//! The rule is that an undo never loses data. Before it touches anything it looks at every item: what can never be undone any more
//! (gone, or changed since: size or time of the item the operation made) is told once and dropped from the history, so that it does
//! not stand before the older ones for ever; what only stands in the way (a taken name, a file in use) is refused with a message and
//! stays. A move is never made over something, a copy is sent to the Recycle Bin (the shell's delete, never past it), so is a made
//! file that has something in it and is as it was made (a shortcut, a file from a template); an empty made folder or file is
//! removed; a deleted item is restored only to a free place.
//!
//! Every action has its inverse (a move's is the move back, a copy's is the copy made again), so a redo is the undo of what an undo
//! left, and the same code does both. What cannot be reversed (a merge of folders, a delete for good, an unpack) clears the history and
//! the next Ctrl+Z says so, so that Ctrl+Z never skips over it to something older.
use std::{
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, SystemTime},
};
use winrust_common::{t, tf};

use crate::{jobs, recycle, sh};

const MAX: usize = 64;

/// What an item looked like when the operation that made it ended: an undo that finds something else refuses (the user went on
/// working with it). A folder is known by its time only (it changes when something is added to or removed from it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    len: u64,
    modified: Option<SystemTime>,
    dir: bool,
}

impl Seen {
    fn of(p: &Path) -> Option<Seen> {
        let m = fs::symlink_metadata(p).ok()?;
        Some(Seen { len: if m.is_dir() { 0 } else { m.len() }, modified: m.modified().ok(), dir: m.is_dir() })
    }
}

/// `from` became `to` (a move, a rename, a copy's source and its copy); `seen` is `to` as the operation left it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pair {
    from: PathBuf,
    to: PathBuf,
    seen: Option<Seen>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Undo: `to` goes back to `from`. Its inverse is the same with the two swapped.
    Move(Vec<Pair>),
    /// A new folder or file. Undo removes an empty one (the inverse makes it again); a file with something in it goes to the Recycle
    /// Bin, when it is still as `seen` (the inverse restores it).
    Made { path: PathBuf, dir: bool, seen: Option<Seen> },
    Gone { path: PathBuf, dir: bool },
    /// Undo: the copies go to the Recycle Bin. The inverse copies them again.
    Copied(Vec<Pair>),
    Uncopied(Vec<Pair>),
    /// Items in the Recycle Bin. Undo puts them back; the inverse deletes them to the bin again.
    Binned(Vec<recycle::Item>),
    Unbinned(Vec<PathBuf>),
}

#[derive(Default)]
struct History {
    undo: Vec<Action>,
    redo: Vec<Action>,
    /// Something that cannot be undone happened: the next Ctrl+Z on an empty history says so.
    blocked: bool,
}

impl History {
    const fn new() -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), blocked: false }
    }

    fn record(&mut self, a: Action) {
        self.undo.push(a);
        if self.undo.len() > MAX {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn unsupported(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.blocked = true;
    }

    fn keep_redo(&mut self, a: Action) {
        self.redo.push(a);
        if self.redo.len() > MAX {
            self.redo.remove(0);
        }
    }

    fn keep_undo(&mut self, a: Action) {
        self.undo.push(a);
        if self.undo.len() > MAX {
            self.undo.remove(0);
        }
    }
}

static HISTORY: Mutex<History> = Mutex::new(History::new());
/// An undo or redo is running (the shell pumps messages while it works): a second key press is not let in.
static BUSY: AtomicBool = AtomicBool::new(false);

fn locked(m: &Mutex<History>) -> std::sync::MutexGuard<'_, History> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn history() -> std::sync::MutexGuard<'static, History> {
    locked(&HISTORY)
}

// ---------------------------------------------------------------------------------------------------------------------
// recording

fn pairs_of(moves: Vec<(PathBuf, PathBuf)>) -> Vec<Pair> {
    moves.into_iter().map(|(from, to)| Pair { seen: Seen::of(&to), from, to }).collect()
}

/// `from` was moved or renamed to `to` (the item is at `to` now).
pub fn record_moved(moves: Vec<(PathBuf, PathBuf)>) {
    if !moves.is_empty() {
        history().record(Action::Move(pairs_of(moves)));
    }
}

/// `from` was copied to `to`.
pub fn record_copied(copies: Vec<(PathBuf, PathBuf)>) {
    if !copies.is_empty() {
        history().record(Action::Copied(pairs_of(copies)));
    }
}

pub fn record_rename(from: &Path, to: &Path) {
    if from != to {
        record_moved(vec![(from.to_path_buf(), to.to_path_buf())]);
    }
}

/// A new folder or file: empty, or a shortcut or a file from a template (recorded once it is written and closed).
pub fn record_made(path: &Path, dir: bool) {
    history().record(Action::Made { path: path.to_path_buf(), dir, seen: Seen::of(path) });
}

/// Something that cannot be undone was done: the history before it is dropped.
pub fn record_unsupported() {
    history().unsupported();
}

/// Items moved to the Recycle Bin by our native engine, ready for Ctrl+Z restore.
pub fn record_binned(items: Vec<recycle::Item>) {
    if !items.is_empty() {
        history().record(Action::Binned(items));
    }
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

fn lower(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// `paths` pasted or dropped into `dir` as (source, where the shell puts it: `sh::fileop` names them the same way).
fn by_name(paths: &[PathBuf], dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    jobs::batch_names(paths, dir).into_iter().map(|(p, n)| (p, dir.join(n))).collect()
}

/// A move or a copy of `paths` into `dir` through the shell (a paste, a drop): what is recorded depends on how it came out. A name that
/// was taken is answered in the shell's own box, so where the item landed is not known then and nothing is recorded; what the shell may
/// have done is no longer undoable, so the history is dropped.
///
/// # Errors
/// What the shell said (the cancel of its box included).
pub fn shell_paste(h: *mut c_void, cut: bool, paths: &[PathBuf], dir: &PathBuf) -> windows::core::Result<()> {
    let plan = by_name(paths, dir);
    let clear = plan.len() != paths.len() || jobs::clashes(paths, dir) || plan.iter().any(|(a, b)| lower(a) == lower(b));
    let r = sh::fileop(h, if cut { sh::Op::Move } else { sh::Op::Copy }, paths, dir);
    // said here: the callers (a drop, a paste) drop the error, and the shell has no box of its own for a folder into itself or a
    // source that is not there any more (a cancel says nothing)
    if let Err(e) = &r
        && let Some(text) = cancelled_or(e, dir)
    {
        crate::warn(h, &text);
    }
    let landed = plan.iter().all(|(_, to)| exists(to));
    let sources_gone = plan.iter().all(|(from, _)| !exists(from));
    if r.is_ok() {
        if !clear && landed && (!cut || sources_gone) {
            if cut { record_moved(plan) } else { record_copied(plan) }
        } else {
            record_unsupported();
        }
    } else if !clear && !plan.is_empty() && (plan.iter().any(|(_, to)| exists(to)) || (cut && plan.iter().any(|(from, _)| !exists(from)))) {
        record_unsupported(); // the shell stopped half-way: some of it is done
    } else if clear && cut && paths.iter().any(|p| !exists(p)) {
        record_unsupported();
    }
    r
}

/// The Recycle Bin items the delete made, or that there are none to find.
struct Deleted {
    result: windows::core::Result<()>,
    /// The paths that are gone after it.
    gone: Vec<PathBuf>,
    /// Their items in the bin: one for each of `gone`, or fewer when something went somewhere we cannot put it back from (a drive
    /// with no bin, a delete the shell made for good after its own question).
    items: Vec<recycle::Item>,
}

impl Deleted {
    fn found_all(&self) -> bool {
        !self.gone.is_empty() && self.items.len() == self.gone.len()
    }
}

fn delete_capture(h: *mut c_void, paths: &[PathBuf]) -> Deleted {
    // the file times of the bin's `$I` come from a coarser clock than `SystemTime::now()`: a little slack, and the newest item of a
    // path is the one taken
    let since = SystemTime::now().checked_sub(Duration::from_secs(2)).unwrap_or(SystemTime::UNIX_EPOCH);
    let result = sh::fileop(h, sh::Op::Delete, paths, &PathBuf::new());
    let gone: Vec<PathBuf> = paths.iter().filter(|p| !exists(p)).cloned().collect();
    let items = if gone.is_empty() { Vec::new() } else { recycle::fresh_for(&gone, since) };
    Deleted { result, gone, items }
}

/// Delete to the Recycle Bin using native Rust `$Recycle.Bin` handling on local drives (no `IFileOperation` / `explorer.exe`),
/// falling back to the shell only for paths on drives without a local Recycle Bin (e.g. network shares).
///
/// # Errors
/// What the filesystem or shell reported.
pub fn recycle(h: *mut c_void, paths: &[PathBuf]) -> windows::core::Result<()> {
    if !paths.is_empty() && paths.iter().all(|p| recycle::bin_folder_of(p).is_some()) {
        let mut items = Vec::with_capacity(paths.len());
        let mut first_err: Option<std::io::Error> = None;
        for p in paths {
            match recycle::send_one(p, &|| false) {
                Ok(it) => items.push(it),
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        recycle::ask_state(|| {});
        if first_err.is_none() && !items.is_empty() {
            history().record(Action::Binned(items));
            return Ok(());
        }
        if !items.is_empty() {
            record_unsupported();
        }
        return first_err.map_or(Ok(()), |e| Err(windows::core::Error::from(e)));
    }
    let d = delete_capture(h, paths);
    if d.found_all() {
        history().record(Action::Binned(d.items));
    } else if !d.gone.is_empty() {
        record_unsupported();
    }
    d.result
}

// ---------------------------------------------------------------------------------------------------------------------
// the texts

fn missing_text(p: &Path) -> String {
    tf!("Уже нет: {}", "No longer there: {}", p.display())
}

fn taken_text(p: &Path) -> String {
    tf!("Уже существует, ничего не заменено: {}", "Already exists, nothing replaced: {}", p.display())
}

fn changed_text(p: &Path) -> String {
    tf!("Изменено после операции, оставлено как есть: {}", "Changed since, left as it is: {}", p.display())
}

fn folder_missing_text(p: &Path) -> String {
    tf!("Нет папки: {}", "The folder is gone: {}", p.display())
}

fn failed_text(p: &Path, e: &dyn std::fmt::Display) -> String {
    format!("{}: {e}", p.display())
}

fn no_bin_text(p: &Path) -> String {
    tf!("У этого диска нет Корзины, удалять не стали: {}", "That drive has no Recycle Bin, so it was not deleted: {}", p.display())
}

fn what(a: &Action) -> &'static str {
    match a {
        Action::Move(p) if p.len() == 1 && p[0].from.parent() == p[0].to.parent() => t!("переименование", "rename"),
        Action::Move(_) => t!("перемещение", "move"),
        Action::Made { .. } => t!("создание", "create"),
        Action::Gone { .. } => t!("удаление нового", "remove"),
        Action::Copied(_) | Action::Uncopied(_) => t!("копирование", "copy"),
        Action::Binned(_) | Action::Unbinned(_) => t!("удаление", "delete"),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// doing it

enum Step<T> {
    Done(T),
    /// The item is gone for good (nothing to do with it, nothing to keep): dropped with a note.
    Stale(String),
    /// Something stands in the way or changed: nothing is done to it, it stays in the history.
    Refused(String),
}

struct Reversed {
    /// The inverse, for the other stack.
    done: Option<Action>,
    /// What is still to do, for this stack again.
    left: Option<Action>,
    notes: Vec<String>,
    unsupported: bool,
}

/// `f` for each item: what was done, what stays, what to tell.
fn each<I: Clone, O>(items: &[I], mut f: impl FnMut(&I) -> Step<O>) -> (Vec<O>, Vec<I>, Vec<String>) {
    let (mut done, mut left, mut notes) = (Vec::new(), Vec::new(), Vec::new());
    for it in items {
        match f(it) {
            Step::Done(o) => done.push(o),
            Step::Stale(n) => notes.push(n),
            Step::Refused(n) => {
                left.push(it.clone());
                notes.push(n);
            }
        }
    }
    (done, left, notes)
}

fn some<T>(v: Vec<T>) -> Option<Vec<T>> {
    (!v.is_empty()).then_some(v)
}

fn cancelled_or(e: &windows::core::Error, p: &Path) -> Option<String> {
    use windows::Win32::Foundation::E_ABORT;
    (e.code() != E_ABORT).then(|| failed_text(p, &e.message()))
}

/// Moves `to` back to `from`. Never over anything: a name that is taken, or an item that changed, is refused.
fn move_back(h: *mut c_void, p: &Pair) -> Step<Pair> {
    let (cur, want) = (&p.to, &p.from);
    let Some(now) = Seen::of(cur) else { return Step::Stale(missing_text(cur)) };
    if p.seen.as_ref().is_some_and(|s| *s != now) {
        return Step::Stale(changed_text(cur));
    }
    let case_only = lower(cur) == lower(want); // Foo -> foo may be the same file under another spelling: NTFS decides (move_new)
    if !case_only && exists(want) {
        return Step::Refused(taken_text(want));
    }
    if let Some(dir) = want.parent().filter(|d| !d.as_os_str().is_empty() && !exists(d)) {
        return Step::Refused(folder_missing_text(dir));
    }
    let r = if case_only || jobs::same_volume(cur, want) {
        recycle::move_new(cur, want).map_err(|e| failed_text(want, &e))
    } else {
        jobs::copy_one_sync(cur, want, true).map_err(|e| failed_text(want, &e))
    };
    let _ = h;
    match r {
        Ok(()) => Step::Done(Pair { from: cur.clone(), to: want.clone(), seen: Seen::of(want) }),
        Err(text) => Step::Refused(text),
    }
}

/// The copy goes to the Recycle Bin, and only when it is as the copy left it.
fn uncopy(_h: *mut c_void, p: &Pair) -> Step<Pair> {
    let dst = &p.to;
    let Some(now) = Seen::of(dst) else { return Step::Stale(missing_text(dst)) };
    if p.seen.as_ref().is_some_and(|s| *s != now) {
        return Step::Stale(changed_text(dst));
    }
    if recycle::bin_folder_of(dst).is_none() {
        return Step::Stale(no_bin_text(dst));
    }
    match recycle::send_one(dst, &|| false) {
        Ok(_) if !exists(dst) => {
            recycle::ask_state(|| {});
            Step::Done(p.clone())
        }
        Ok(_) => Step::Refused(failed_text(dst, &t!("не удалено", "not deleted"))),
        Err(e) => Step::Refused(failed_text(dst, &e)),
    }
}

fn copy_again(_h: *mut c_void, p: &Pair) -> Step<Pair> {
    let (src, dst) = (&p.from, &p.to);
    if !exists(src) {
        return Step::Stale(missing_text(src));
    }
    if exists(dst) {
        return Step::Refused(taken_text(dst));
    }
    if let Some(dir) = dst.parent().filter(|d| !d.as_os_str().is_empty() && !exists(d)) {
        return Step::Refused(folder_missing_text(dir));
    }
    match jobs::copy_one_sync(src, dst, false) {
        Ok(()) => Step::Done(Pair { seen: Seen::of(dst), ..p.clone() }),
        Err(e) => Step::Refused(failed_text(dst, &e)),
    }
}

/// Removes an empty folder or file that was made here: never one that has been filled in or turned into a link since, and one that is
/// gone already needs nothing. `Done(true)`: a file with something in it that is still as it was made, to be sent to the Recycle Bin
/// (nothing has been done to it).
fn remove_made(path: &Path, seen: Option<&Seen>) -> Step<bool> {
    let md = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Step::Stale(missing_text(path)),
        Err(e) => return Step::Refused(failed_text(path, &e)),
    };
    let kind = md.file_type();
    let keep = |why: String| Step::Stale(format!("{}: {why}", path.display()));
    if kind.is_symlink() {
        return keep(t!("теперь это ссылка", "it is a link now").into());
    }
    let r = if kind.is_dir() {
        match fs::read_dir(path).map(|mut d| d.next().is_none()) {
            Ok(true) => fs::remove_dir(path),
            Ok(false) => return keep(t!("папка не пуста", "the folder is not empty").into()),
            Err(e) => Err(e),
        }
    } else if kind.is_file() && md.len() == 0 {
        fs::remove_file(path)
    } else if kind.is_file() && seen.is_some_and(|s| Seen::of(path).as_ref() == Some(s)) {
        return if recycle::bin_folder_of(path).is_some() { Step::Done(true) } else { Step::Stale(no_bin_text(path)) };
    } else {
        return keep(t!("файл уже изменён", "the file has been changed").into());
    };
    r.map_or_else(|e| Step::Refused(failed_text(path, &e)), |()| Step::Done(false))
}

fn make_again(path: &Path, dir: bool) -> Step<()> {
    if exists(path) {
        return Step::Refused(taken_text(path));
    }
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty() && !exists(d)) {
        return Step::Refused(folder_missing_text(d));
    }
    let r = if dir { fs::create_dir(path) } else { fs::OpenOptions::new().write(true).create_new(true).open(path).map(drop) };
    r.map_or_else(|e| Step::Refused(failed_text(path, &e)), Step::Done)
}

/// An item back from the bin, to the place it was deleted from and only when that is free (`recycle::restore` would take a numbered
/// name instead; an undo that put "name (2)" there would be a surprise).
fn restore_one(it: &recycle::Item) -> Step<PathBuf> {
    match recycle::item_at(&it.info) {
        Some(cur) if cur.orig == it.orig && cur.deleted == it.deleted => {}
        _ => return Step::Stale(tf!("Уже не в Корзине: {}", "No longer in the Recycle Bin: {}", it.orig.display())),
    }
    if exists(&it.orig) {
        return Step::Refused(taken_text(&it.orig));
    }
    recycle::restore(it).map_or_else(|e| Step::Refused(failed_text(&it.orig, &e)), Step::Done)
}

fn reverse(h: *mut c_void, a: Action) -> Reversed {
    let mut r = Reversed { done: None, left: None, notes: Vec::new(), unsupported: false };
    match a {
        Action::Move(pairs) => {
            let (d, l, n) = each(&pairs, |p| move_back(h, p));
            (r.done, r.left, r.notes) = (some(d).map(Action::Move), some(l).map(Action::Move), n);
        }
        Action::Copied(pairs) => {
            let (d, l, n) = each(&pairs, |p| uncopy(h, p));
            (r.done, r.left, r.notes) = (some(d).map(Action::Uncopied), some(l).map(Action::Copied), n);
        }
        Action::Uncopied(pairs) => {
            let (d, l, n) = each(&pairs, |p| copy_again(h, p));
            (r.done, r.left, r.notes) = (some(d).map(Action::Copied), some(l).map(Action::Uncopied), n);
        }
        Action::Made { path, dir, seen } => match remove_made(&path, seen.as_ref()) {
            Step::Done(false) => r.done = Some(Action::Gone { path, dir }),
            Step::Done(true) => {
                // the same as deleting again what an undone delete brought back: the redo restores it from the bin
                r = reverse(h, Action::Unbinned(vec![path.clone()]));
                if r.left.is_some() {
                    r.left = Some(Action::Made { path, dir, seen });
                }
            }
            Step::Stale(n) => r.notes.push(n),
            Step::Refused(n) => (r.left, r.notes) = (Some(Action::Made { path, dir, seen }), vec![n]),
        },
        Action::Gone { path, dir } => match make_again(&path, dir) {
            Step::Done(()) => r.done = Some(Action::Made { seen: Seen::of(&path), path, dir }),
            Step::Stale(n) => r.notes.push(n),
            Step::Refused(n) => (r.left, r.notes) = (Some(Action::Gone { path, dir }), vec![n]),
        },
        Action::Binned(items) => {
            let (d, l, n) = each(&items, restore_one);
            (r.done, r.left, r.notes) = (some(d).map(Action::Unbinned), some(l).map(Action::Binned), n);
        }
        Action::Unbinned(paths) => {
            let mut notes = Vec::new();
            let mut binned = Vec::new();
            let mut stay = Vec::new();
            for p in paths {
                if !exists(&p) {
                    notes.push(missing_text(&p));
                } else if recycle::bin_folder_of(&p).is_none() {
                    notes.push(no_bin_text(&p));
                } else {
                    match recycle::send_one(&p, &|| false) {
                        Ok(it) => binned.push(it),
                        Err(e) => {
                            notes.push(failed_text(&p, &e));
                            if exists(&p) {
                                stay.push(p);
                            }
                        }
                    }
                }
            }
            if !binned.is_empty() {
                recycle::ask_state(|| {});
                r.done = Some(Action::Binned(binned));
            }
            (r.left, r.notes) = (some(stay).map(Action::Unbinned), notes);
        }
    }
    r
}

fn step(h: *mut c_void, undo: bool) -> Result<String, String> {
    // a copy is in the history only when it has ended: Ctrl+Z now would undo something older than what runs
    if jobs::busy() || crate::waiting() > 0 {
        return Err(t!("Дождитесь конца операции с файлами", "Wait for the file operation to finish", ja: "ファイル操作が終わるまでお待ちください", pt: "Aguarde a operação de arquivos terminar", zh: "请等待文件操作完成").into());
    }
    if BUSY.swap(true, Relaxed) {
        return Err(t!("Подождите: предыдущая отмена ещё идёт", "Wait: the last undo is still running").into());
    }
    let out = step_in(&HISTORY, h, undo);
    BUSY.store(false, Relaxed);
    out
}

fn step_in(m: &Mutex<History>, h: *mut c_void, undo: bool) -> Result<String, String> {
    let a = {
        let mut g = locked(m);
        match if undo { g.undo.pop() } else { g.redo.pop() } {
            Some(a) => a,
            None if undo && std::mem::take(&mut g.blocked) => {
                return Err(t!("Последнюю операцию отменить нельзя", "The last operation can\u{2019}t be undone").into());
            }
            None => return Ok(if undo { t!("Нечего отменять", "Nothing to undo") } else { t!("Нечего повторять", "Nothing to redo") }.into()),
        }
    };
    let w = what(&a);
    let r = reverse(h, a);
    let mut g = locked(m);
    if let Some(l) = r.left {
        if undo { g.keep_undo(l) } else { g.keep_redo(l) }
    }
    if let Some(d) = r.done {
        if undo { g.keep_redo(d) } else { g.keep_undo(d) }
    }
    if r.unsupported {
        g.unsupported();
    }
    drop(g);
    if r.notes.is_empty() {
        Ok(if undo { tf!("Отменено: {}", "Undone: {}", w) } else { tf!("Повторено: {}", "Redone: {}", w) })
    } else {
        let more = r.notes.len().saturating_sub(5);
        let mut text = r.notes.into_iter().take(5).collect::<Vec<_>>().join("\n");
        if more > 0 {
            text += &tf!("\n… и ещё {}", "\n… and {} more", more);
        }
        Err(text)
    }
}

/// Ctrl+Z: undoes the last operation; the text to show either way (Err: nothing, or not all of it, was done and why).
///
/// # Errors
/// What was refused, or that there is nothing to undo.
pub fn undo(h: *mut c_void) -> Result<String, String> {
    step(h, true)
}

/// Ctrl+Y: does again what Ctrl+Z undid.
///
/// # Errors
/// What was refused, or that there is nothing to redo.
pub fn redo(h: *mut c_void) -> Result<String, String> {
    step(h, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wr-undo-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    const NO_WINDOW: *mut c_void = std::ptr::null_mut();

    fn moved(from: &Path, to: &Path) -> Action {
        fs::rename(from, to).unwrap();
        Action::Move(pairs_of(vec![(from.to_path_buf(), to.to_path_buf())]))
    }

    #[test]
    fn a_new_operation_ends_the_redo_and_the_history_is_capped() {
        let mut h = History::new();
        let a = || Action::Made { path: PathBuf::from("x"), dir: true, seen: None };
        h.record(a());
        h.keep_redo(a());
        assert_eq!(h.redo.len(), 1);
        h.record(a());
        assert!(h.redo.is_empty(), "a new operation ends the redo");
        for _ in 0..MAX + 10 {
            h.record(a());
        }
        assert_eq!(h.undo.len(), MAX);
    }

    #[test]
    fn what_cannot_be_undone_drops_the_history_and_is_told_once() {
        let mut h = History::new();
        h.record(Action::Made { path: PathBuf::from("x"), dir: false, seen: None });
        h.unsupported();
        assert!(h.undo.is_empty() && h.redo.is_empty() && h.blocked);
        // a new one after it is undone, and then the way back stops: the next Ctrl+Z says why instead of undoing something older
        h.record(Action::Made { path: PathBuf::from("y"), dir: false, seen: None });
        assert_eq!(h.undo.len(), 1);
        assert!(h.blocked);
    }

    #[test]
    fn ctrl_z_and_ctrl_y_walk_the_history_and_say_what_they_did() {
        let d = tmp("walk");
        fs::write(d.join("a.txt"), "x").unwrap();
        let h = Mutex::new(History::new());
        assert!(step_in(&h, NO_WINDOW, true).is_ok(), "nothing to undo is not an error");
        let act = moved(&d.join("a.txt"), &d.join("b.txt"));
        locked(&h).record(act);
        locked(&h).unsupported();
        let act = moved(&d.join("b.txt"), &d.join("c.txt"));
        locked(&h).record(act);
        assert!(step_in(&h, NO_WINDOW, true).is_ok());
        assert!(d.join("b.txt").is_file());
        assert!(step_in(&h, NO_WINDOW, false).is_ok(), "redo");
        assert!(d.join("c.txt").is_file());
        assert!(step_in(&h, NO_WINDOW, true).is_ok());
        assert!(step_in(&h, NO_WINDOW, true).is_err(), "the unsupported one: told, and nothing older is touched");
        assert!(d.join("b.txt").is_file());
        assert!(step_in(&h, NO_WINDOW, true).is_ok(), "told once");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn ctrl_z_and_ctrl_y_refuse_while_a_job_runs_and_touch_nothing() {
        let _turn = jobs::TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let d = tmp("busy");
        let p = d.join("New folder");
        fs::create_dir(&p).unwrap();
        record_made(&p, true);
        let held = jobs::hold(false);
        assert!(undo(NO_WINDOW).is_err(), "Ctrl+Z must not undo an older operation while this one runs");
        assert!(redo(NO_WINDOW).is_err());
        assert!(p.is_dir(), "nothing was touched");
        drop(held);
        while jobs::busy() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn what_cannot_be_undone_any_more_is_told_once_and_the_older_ones_are_reached() {
        let d = tmp("unblock");
        fs::write(d.join("a.txt"), "x").unwrap();
        let h = Mutex::new(History::new());
        let older = moved(&d.join("a.txt"), &d.join("b.txt"));
        locked(&h).record(older);
        fs::write(d.join("New thing.txt"), "typed since").unwrap();
        locked(&h).record(Action::Made { path: d.join("New thing.txt"), dir: false, seen: None });
        assert!(step_in(&h, NO_WINDOW, true).is_err(), "told");
        assert!(step_in(&h, NO_WINDOW, true).is_ok() && d.join("a.txt").is_file(), "the older one is not blocked for ever");
        assert!(d.join("New thing.txt").is_file());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_shortcut_or_a_templates_file_that_is_as_made_goes_to_the_bin_and_a_changed_one_stays() {
        let d = tmp("madefull");
        let p = d.join("a - Shortcut.lnk");
        fs::write(&p, "made with something in it").unwrap();
        let seen = Seen::of(&p);
        assert!(matches!(remove_made(&p, seen.as_ref()), Step::Done(true)), "not refused: it is the file that was made");
        assert!(p.is_file(), "nothing is deleted past the Recycle Bin");
        fs::write(&p, "worked on since").unwrap();
        assert!(matches!(remove_made(&p, seen.as_ref()), Step::Stale(_)));
        assert!(p.is_file());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_rename_is_undone_and_redone_and_the_inverse_is_the_other_way() {
        let d = tmp("rename");
        fs::write(d.join("a.txt"), "hello").unwrap();
        let act = moved(&d.join("a.txt"), &d.join("b.txt"));
        assert_eq!(what(&act), t!("переименование", "rename"));
        let r = reverse(NO_WINDOW, act);
        assert!(r.notes.is_empty() && r.left.is_none());
        assert!(d.join("a.txt").is_file() && !d.join("b.txt").exists());
        // the inverse of the undo is the redo
        let r = reverse(NO_WINDOW, r.done.unwrap());
        assert!(r.notes.is_empty());
        assert!(d.join("b.txt").is_file() && !d.join("a.txt").exists());
        assert_eq!(fs::read_to_string(d.join("b.txt")).unwrap(), "hello");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_rename_that_changed_case_only_is_undone() {
        let d = tmp("case");
        fs::write(d.join("a.txt"), "x").unwrap();
        let act = moved(&d.join("a.txt"), &d.join("A.txt"));
        let r = reverse(NO_WINDOW, act);
        assert!(r.notes.is_empty(), "{:?}", r.notes);
        let names: Vec<String> = fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["a.txt"]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_undo_never_replaces_a_file_that_took_the_old_name() {
        let d = tmp("taken");
        fs::write(d.join("a.txt"), "mine").unwrap();
        let act = moved(&d.join("a.txt"), &d.join("b.txt"));
        fs::write(d.join("a.txt"), "someone else's").unwrap();
        let r = reverse(NO_WINDOW, act.clone());
        assert_eq!(r.notes.len(), 1);
        assert!(r.done.is_none());
        assert_eq!(r.left, Some(act), "it stays in the history");
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "someone else's");
        assert_eq!(fs::read_to_string(d.join("b.txt")).unwrap(), "mine");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_undo_does_not_take_a_lookalike_name_for_a_change_of_case() {
        let d = tmp("kelvin");
        fs::write(d.join("k.txt"), "mine").unwrap();
        let act = moved(&d.join("k.txt"), &d.join("\u{212A}.txt")); // two files to NTFS, one to to_lowercase
        fs::write(d.join("k.txt"), "someone else's").unwrap();
        let r = reverse(NO_WINDOW, act);
        assert!(r.done.is_none() && r.notes.len() == 1, "{:?}", r.notes);
        assert_eq!(fs::read_to_string(d.join("k.txt")).unwrap(), "someone else's");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_journal_of_a_shell_paste_gives_same_named_sources_a_place_each() {
        let plan = by_name(&[PathBuf::from(r"C:\x\a.txt"), PathBuf::from(r"C:\y\A.txt")], Path::new(r"C:\wr-no-such-folder"));
        assert_ne!(lower(&plan[0].1), lower(&plan[1].1), "{plan:?}");
    }

    #[test]
    fn an_item_that_changed_after_the_move_is_left_where_it_is() {
        let d = tmp("changed");
        fs::create_dir_all(d.join("to")).unwrap();
        fs::write(d.join("a.txt"), "12345").unwrap();
        let act = moved(&d.join("a.txt"), &d.join("to").join("a.txt"));
        fs::write(d.join("to").join("a.txt"), "12345678 edited since").unwrap();
        let r = reverse(NO_WINDOW, act);
        assert!(r.done.is_none() && r.left.is_none() && r.notes.len() == 1, "it can never be undone: told once, dropped");
        assert!(d.join("to").join("a.txt").is_file() && !d.join("a.txt").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_item_that_is_gone_is_dropped_with_a_note_and_a_missing_folder_refuses() {
        let d = tmp("gone");
        fs::create_dir_all(d.join("to")).unwrap();
        fs::write(d.join("a.txt"), "x").unwrap();
        let act = moved(&d.join("a.txt"), &d.join("to").join("a.txt"));
        fs::remove_file(d.join("to").join("a.txt")).unwrap();
        let r = reverse(NO_WINDOW, act);
        assert!(r.done.is_none() && r.left.is_none() && r.notes.len() == 1, "nothing to keep: it is gone");
        // the folder it came from was removed: refused, the item stays where it is
        fs::create_dir_all(d.join("from")).unwrap();
        fs::write(d.join("from").join("b.txt"), "x").unwrap();
        let act = moved(&d.join("from").join("b.txt"), &d.join("b.txt"));
        fs::remove_dir(d.join("from")).unwrap();
        let r = reverse(NO_WINDOW, act.clone());
        assert!(r.left == Some(act) && d.join("b.txt").is_file());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn some_of_the_items_are_undone_and_the_rest_stay() {
        let d = tmp("some");
        fs::write(d.join("a.txt"), "a").unwrap();
        fs::write(d.join("b.txt"), "b").unwrap();
        fs::create_dir_all(d.join("to")).unwrap();
        let (a, b) = (moved(&d.join("a.txt"), &d.join("to").join("a.txt")), moved(&d.join("b.txt"), &d.join("to").join("b.txt")));
        let (Action::Move(mut pa), Action::Move(pb)) = (a, b) else { unreachable!() };
        pa.extend(pb);
        fs::write(d.join("a.txt"), "taken").unwrap(); // a's place is taken, b's is free
        let r = reverse(NO_WINDOW, Action::Move(pa));
        assert!(d.join("b.txt").is_file() && d.join("to").join("a.txt").is_file());
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "taken");
        let (Some(Action::Move(done)), Some(Action::Move(left))) = (r.done, r.left) else { panic!("both") };
        assert_eq!((done.len(), left.len()), (1, 1));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_folder_is_removed_only_while_empty_and_made_again_on_redo() {
        let d = tmp("made");
        let p = d.join("New folder");
        fs::create_dir(&p).unwrap();
        let r = reverse(NO_WINDOW, Action::Made { path: p.clone(), dir: true, seen: None });
        assert!(r.notes.is_empty() && !p.exists());
        let r = reverse(NO_WINDOW, r.done.unwrap());
        assert!(r.notes.is_empty() && p.is_dir(), "the redo makes it again");
        fs::write(p.join("x.txt"), "x").unwrap();
        let r = reverse(NO_WINDOW, r.done.unwrap());
        assert!(r.left.is_none() && r.notes.len() == 1 && p.join("x.txt").is_file(), "a folder with something in it is not removed");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_file_is_removed_only_while_empty() {
        let d = tmp("madefile");
        let p = d.join("New text document.txt");
        fs::write(&p, "").unwrap();
        let made = || Action::Made { path: p.clone(), dir: false, seen: Seen::of(&p) };
        let empty = made();
        let r = reverse(NO_WINDOW, empty.clone());
        assert!(r.notes.is_empty() && !p.exists());
        fs::write(&p, "typed since").unwrap();
        let r = reverse(NO_WINDOW, empty);
        assert!(r.left.is_none() && r.notes.len() == 1 && p.is_file(), "a file that has text in it stays");
        // redo of a removal never replaces a file that took the place
        let r = reverse(NO_WINDOW, Action::Gone { path: p.clone(), dir: false });
        assert!(r.left.is_some());
        assert_eq!(fs::read_to_string(&p).unwrap(), "typed since");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_copy_that_was_edited_is_not_sent_to_the_bin_and_a_missing_source_stops_the_redo() {
        let d = tmp("copy");
        fs::write(d.join("a.txt"), "orig").unwrap();
        fs::write(d.join("a (2).txt"), "orig").unwrap();
        let act = Action::Copied(pairs_of(vec![(d.join("a.txt"), d.join("a (2).txt"))]));
        fs::write(d.join("a (2).txt"), "orig and more").unwrap();
        let r = reverse(NO_WINDOW, act);
        assert!(r.done.is_none() && r.left.is_none() && r.notes.len() == 1);
        assert_eq!(fs::read_to_string(d.join("a (2).txt")).unwrap(), "orig and more");
        // the redo of an undone copy: the copy is there again (taken) or the source is gone: no shell is asked
        let again = Action::Uncopied(pairs_of(vec![(d.join("a.txt"), d.join("a (2).txt"))]));
        let r = reverse(NO_WINDOW, again.clone());
        assert!(r.left == Some(again) && r.done.is_none(), "taken: nothing is replaced");
        let again = Action::Uncopied(pairs_of(vec![(d.join("gone.txt"), d.join("c.txt"))]));
        let r = reverse(NO_WINDOW, again);
        assert!(r.left.is_none() && r.notes.len() == 1, "the source is gone: dropped with a note");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_item_is_restored_from_a_made_up_bin_only_to_a_free_place() {
        let d = tmp("bin");
        let orig = d.join("kept.txt");
        let bin = recycle::tests::bin("undo", &[("AAA", &orig.to_string_lossy(), 3, false)]);
        let it = recycle::list_in(&bin).pop().expect("one item");
        fs::write(&orig, "someone made this").unwrap();
        let r = reverse(NO_WINDOW, Action::Binned(vec![it.clone()]));
        assert!(r.done.is_none() && r.left.is_some() && r.notes.len() == 1, "taken: no numbered name, no replace");
        assert_eq!(fs::read_to_string(&orig).unwrap(), "someone made this");
        assert!(it.data.exists(), "it stays in the bin");
        fs::remove_file(&orig).unwrap();
        let r = reverse(NO_WINDOW, Action::Binned(vec![it.clone()]));
        assert!(r.notes.is_empty(), "{:?}", r.notes);
        assert_eq!(fs::read(&orig).unwrap(), b"aaa");
        assert!(matches!(r.done, Some(Action::Unbinned(ref p)) if p == &[orig.clone()]));
        // the same item again: it is not in the bin any more
        let r = reverse(NO_WINDOW, Action::Binned(vec![it]));
        assert!(r.left.is_none() && r.done.is_none() && r.notes.len() == 1);
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(&bin);
    }

    #[test]
    #[ignore = "runs the shell's file operation (COM) on temp folders; run it by hand with --ignored"]
    fn the_shell_keeps_same_named_sources_apart_and_undo_takes_each_back() {
        sh::init();
        let d = tmp("shellsame");
        for s in ["x", "y", "dst"] { fs::create_dir_all(d.join(s)).unwrap(); }
        fs::write(d.join("x/a.txt"), "first").unwrap();
        fs::write(d.join("y/a.txt"), "second").unwrap();
        shell_paste(NO_WINDOW, true, &[d.join("x").join("a.txt"), d.join("y").join("a.txt")], &d.join("dst")).unwrap();
        assert_eq!(fs::read_to_string(d.join("dst/a.txt")).unwrap(), "first");
        assert_eq!(fs::read_to_string(d.join("dst/a (2).txt")).unwrap(), "second");
        undo(NO_WINDOW).unwrap();
        assert_eq!(fs::read_to_string(d.join("x/a.txt")).unwrap(), "first");
        assert_eq!(fs::read_to_string(d.join("y/a.txt")).unwrap(), "second");
        let _ = fs::remove_dir_all(&d);
    }

    /// The shell does the placing (a COM apartment, its own copy engine) in a temp folder; nothing goes near the Recycle Bin.
    #[test]
    #[ignore = "runs the shell's file operation (COM) on temp folders; run it by hand with --ignored"]
    fn the_shell_places_an_item_under_the_exact_name_and_the_redo_of_a_copy_makes_it_again() {
        sh::init();
        let d = tmp("shell");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("a.txt"), "data").unwrap();
        sh::place_as(NO_WINDOW, true, &d.join("a.txt"), &d.join("sub").join("renamed.txt")).unwrap();
        assert_eq!(fs::read_to_string(d.join("sub").join("renamed.txt")).unwrap(), "data");
        assert!(d.join("a.txt").is_file(), "a copy keeps the source");
        sh::place_as(NO_WINDOW, false, &d.join("sub").join("renamed.txt"), &d.join("moved.txt")).unwrap();
        assert!(d.join("moved.txt").is_file() && !d.join("sub").join("renamed.txt").exists());
        // the redo of a copy that was undone: the copy comes again under its own name, and is "as it was left" for the next undo
        let again = Action::Uncopied(vec![Pair { from: d.join("a.txt"), to: d.join("sub").join("again.txt"), seen: None }]);
        let r = reverse(NO_WINDOW, again);
        assert!(r.notes.is_empty(), "{:?}", r.notes);
        assert!(matches!(r.done, Some(Action::Copied(ref p)) if p[0].seen.is_some()));
        assert_eq!(fs::read_to_string(d.join("sub").join("again.txt")).unwrap(), "data");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_items_a_delete_made_are_found_by_path_and_age_in_the_bin() {
        let d = tmp("fresh");
        let (a, b) = (d.join("a.txt"), d.join("b.txt"));
        let bin = recycle::tests::bin("fresh", &[("1", &a.to_string_lossy(), 1, false), ("2", &b.to_string_lossy(), 1, false), ("3", r"C:\other\c.txt", 1, false)]);
        let an_hour_ago = SystemTime::now() - Duration::from_secs(3600);
        let found = recycle::fresh_in(&bin, &[a.clone(), b.clone()], an_hour_ago);
        let mut names: Vec<String> = found.iter().map(recycle::Item::name).collect();
        names.sort();
        assert_eq!(names, ["a.txt", "b.txt"], "only the paths asked for");
        let in_a_while = SystemTime::now() + Duration::from_secs(3600);
        assert!(recycle::fresh_in(&bin, &[a], in_a_while).is_empty(), "older than the delete: not its item");
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(&bin);
    }
}
