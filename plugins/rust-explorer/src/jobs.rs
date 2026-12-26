//! Background file jobs, faster than the shell's: copying (several files at once on SSDs, unbuffered I/O for big files),
//! ZIP packing (files compressed on all cores, by our own deflate) and unpacking ZIP / 7z. Progress shows in the status line (`status_text`),
//! the end comes to the window as WM_JOB.
use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed},
    },
    time::{Instant, SystemTime},
};
use winrust_common::{t, tf};

/// What a job is, for what can be asked of it.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Our own copier: it pauses, and a cancel leaves what has arrived.
    Copy,
    /// Packing and unpacking: it pauses, and a cancel removes what it was making.
    Archive,
    /// Ours too, but nobody asks it anything on the way: it runs to its end.
    Whole,
    /// The shell's own copy: our pause and cancel do not reach it (it has its own box and Cancel button).
    Shell,
}

pub struct Progress {
    label: String, // "Copying Temp", "Packing x.zip"...
    noun: String,  // what it is about, for the line that says how it ended: "Temp", "3 items", "x.zip"
    kind: Kind,
    pub files: AtomicU64,
    pub total_files: AtomicU64,
    pub bytes: AtomicU64,
    pub total_bytes: AtomicU64,
    lost: AtomicU64,     // the bytes of files that did not go through: no time is left for them
    at: Mutex<PathBuf>,  // the file being copied, from the destination folder on
    meter: Mutex<Meter>,
    cancel: AtomicBool,  // Esc: the job stops at the next step
    paused: AtomicBool,
    done: AtomicBool,    // this job's own end: its ticker stops on it, not on RUNNING (a job that starts next sets that again)
}

impl Progress {
    fn of(label: String, noun: String, kind: Kind) -> Arc<Progress> {
        Arc::new(Progress { label, noun, kind, files: 0.into(), total_files: 0.into(), bytes: 0.into(), total_bytes: 0.into(), lost: 0.into(), at: Mutex::default(), meter: Mutex::default(), cancel: false.into(), paused: false.into(), done: false.into() })
    }

    #[cfg(test)]
    fn new(what: String, shell: bool) -> Arc<Progress> {
        Progress::of(what.clone(), what, if shell { Kind::Shell } else { Kind::Copy })
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }

    /// Asked between two steps of the work: waits for as long as the job is paused, then says whether it is to stop. A cancel ends the
    /// wait, so a paused job is stopped (and the session's end does not wait for it) like one that runs.
    fn halted(&self) -> bool {
        while self.paused.load(Relaxed) && !self.cancelled() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        self.cancelled()
    }

    /// How far it is, 0 to 1; None while its size is not known (one 7z is one step: nothing to tell before its end).
    fn frac(&self) -> Option<f32> {
        let (b, tb, f, tf) = (self.bytes.load(Relaxed), self.total_bytes.load(Relaxed), self.files.load(Relaxed), self.total_files.load(Relaxed));
        let part = |n: u64, of: u64| (n as f64 / of as f64).clamp(0.0, 1.0) as f32;
        if tb > 0 { Some(part(b, tb)) } else if tf > 1 { Some(part(f, tf)) } else { None }
    }

    fn view(&self) -> View {
        let (b, tb) = (self.bytes.load(Relaxed), self.total_bytes.load(Relaxed));
        let rate = self.meter.lock().unwrap().rate();
        let at = self.at.lock().unwrap().clone();
        // the label says which folder is copied: the path goes on from there
        let inside: PathBuf = at.components().skip(1).collect();
        View {
            label: self.label.clone(),
            frac: self.frac(),
            paused: self.paused.load(Relaxed),
            can_pause: matches!(self.kind, Kind::Copy | Kind::Archive),
            keeps: matches!(self.kind, Kind::Copy | Kind::Shell),
            rate,
            left: time_left(tb.saturating_sub(b + self.lost.load(Relaxed)), rate),
            files: (self.files.load(Relaxed), self.total_files.load(Relaxed)),
            bytes: (b, tb),
            file: (if inside.as_os_str().is_empty() { at } else { inside }).to_string_lossy().into_owned(),
        }
    }
}

/// What the window draws of the job that runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub label: String,
    /// 0 to 1; None while its size is not known yet.
    pub frac: Option<f32>,
    pub paused: bool,
    pub can_pause: bool,
    /// A cancel leaves what has arrived (a copy); a pack or an unpack takes its half away.
    pub keeps: bool,
    /// Bytes a second, 0 while that cannot be told.
    pub rate: u64,
    /// The seconds that are left, None while that cannot be told.
    pub left: Option<u64>,
    /// Done and in all.
    pub files: (u64, u64),
    pub bytes: (u64, u64),
    /// The file being copied ("" when the job names none).
    pub file: String,
}

/// How fast a job goes now: from how much it had done at the looks of the last few seconds. Its clock stands while the job is paused.
#[derive(Default)]
struct Meter {
    ms: u64,
    seen: Option<u64>,
    looks: VecDeque<(u64, u64)>,
}

/// How far back the speed looks, and how often it takes a look, ms of the job's own running time.
const LOOK_BACK: u64 = 6000;
const LOOK_EVERY: u64 = 500;

impl Meter {
    /// A look at the job at `now` (ms, any clock) when it had done `bytes`.
    fn look(&mut self, now: u64, bytes: u64, paused: bool) {
        // a gap of seconds between two looks is the computer asleep, not the job at work
        let step = now.saturating_sub(self.seen.replace(now).unwrap_or(now)).min(1000);
        if paused {
            return;
        }
        self.ms += step;
        if self.looks.back().is_some_and(|l| self.ms - l.0 < LOOK_EVERY) {
            return;
        }
        self.looks.push_back((self.ms, bytes));
        while self.looks.len() > 2 && self.ms - self.looks[0].0 > LOOK_BACK {
            self.looks.pop_front();
        }
    }

    /// Bytes a second, 0 until a second has been seen.
    fn rate(&self) -> u64 {
        let (Some(a), Some(b)) = (self.looks.front(), self.looks.back()) else { return 0 };
        let ms = b.0 - a.0;
        if ms < 1000 { 0 } else { (u128::from(b.1.saturating_sub(a.1)) * 1000 / u128::from(ms)) as u64 }
    }
}

/// The seconds `bytes` take at `rate` bytes a second, rounded up; None when nothing moves, or so slowly that a number says nothing.
fn time_left(bytes: u64, rate: u64) -> Option<u64> {
    if rate == 0 { return None; }
    Some(bytes.div_ceil(rate)).filter(|s| *s < 100 * 3600)
}

static JOB: Mutex<Option<Arc<Progress>>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);

/// The job that runs, as the window's status line and its panel draw it.
pub fn progress() -> Option<View> {
    JOB.lock().unwrap().as_ref().map(|p| p.view())
}

/// Holds the job, or lets it go on. A file being copied is held where it is (under a name that says it is not whole), a small one is
/// copied to its end first; a move has deleted nothing before every file has arrived.
pub fn pause(on: bool) {
    if let Some(p) = JOB.lock().unwrap().as_ref().filter(|p| matches!(p.kind, Kind::Copy | Kind::Archive)) {
        p.paused.store(on, Relaxed);
    }
}

// ---------- how it ended ----------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum How {
    #[default]
    Done,
    Cancelled,
    Failed,
}

/// How a job ended: what the window gets with WM_JOB.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct End {
    /// The job's number, for [`take_retry`].
    pub id: u64,
    pub noun: String,
    pub how: How,
    /// How far it got.
    pub frac: f32,
    /// What there is to say besides the files.
    pub note: String,
    /// The files that did not go through, and why.
    pub files: Vec<(String, String)>,
    /// What is left can be tried again.
    pub retry: bool,
}

impl End {
    /// "Completed · Temp".
    pub fn title(&self) -> String {
        let how = match self.how {
            How::Done => t!("Готово", "Completed", ja: "完了", pt: "Concluído", zh: "已完成"),
            How::Cancelled => cancelled(),
            How::Failed => t!("Не удалось", "Failed", ja: "失敗", pt: "Falha", zh: "失败"),
        };
        format!("{how} \u{00B7} {}", self.noun)
    }

    /// All of it as one text, for a message box (the desktop has no panel).
    pub fn text(&self) -> String {
        let more = if self.files.len() > 5 { tf!("\n… и ещё {}", "\n… and {} more", ja: "\n… ほか {} 件", pt: "\n… e mais {}", zh: "\n… 还有 {} 个", self.files.len() - 5) } else { String::new() };
        let files: String = self.files.iter().take(5).map(|(n, w)| format!("\n{n}: {w}")).collect();
        let note = if self.note.is_empty() { String::new() } else { format!("\n{}", self.note) };
        format!("{}{note}{files}{more}", self.title())
    }
}

fn cancelled() -> &'static str {
    t!("Отменено", "Cancelled", ja: "キャンセルされました", pt: "Cancelado", zh: "已取消")
}

/// Why a job did not do all of it. A cancel is one too, with [`cancelled`] as its note, so that a cut stays on the clipboard.
struct Failed {
    note: String,
    files: Vec<(String, String)>,
    again: Option<Retry>,
}

impl From<String> for Failed {
    fn from(note: String) -> Self {
        Failed { note, files: vec![], again: None }
    }
}

/// What is left of a job that failed, ready to be tried again.
pub struct Retry {
    pub label: String,
    pub from: Vec<PathBuf>,
    pub to: PathBuf,
    pub cut: bool,
    pub go: Box<dyn FnOnce(isize) -> bool + Send>,
}

static RETRIES: Mutex<Vec<(u64, Retry)>> = Mutex::new(Vec::new());

/// What Retry of the job `id` does; it is given out once (and dropped, when the failure is closed).
pub fn take_retry(id: u64) -> Option<Retry> {
    let mut v = RETRIES.lock().unwrap();
    let i = v.iter().position(|r| r.0 == id)?;
    Some(v.remove(i).1)
}

fn ended(p: &Progress, r: Result<(), Failed>) -> End {
    static ID: AtomicU64 = AtomicU64::new(1);
    let mut end = End { id: ID.fetch_add(1, Relaxed), noun: p.noun.clone(), frac: p.frac().unwrap_or(0.0), ..End::default() };
    if let Err(f) = r {
        end.how = if f.note == cancelled() { How::Cancelled } else { How::Failed };
        (end.note, end.files, end.retry) = (f.note, f.files, f.again.is_some());
        RETRIES.lock().unwrap().extend(f.again.map(|r| (end.id, r)));
    }
    end
}

pub fn busy() -> bool {
    RUNNING.load(Relaxed)
}

/// Asks the running job to stop: a copy stops inside the file it is on (what was copied before stays, a move deletes nothing), a pack
/// or unpack removes its half-made archive or folder. The pastes that wait their turn are dropped (their files stay as they are, a cut
/// stays on the clipboard). True when the job that runs ends by itself now (the shell's own copy does not).
pub fn cancel() -> bool {
    crate::files::drop_waiting();
    JOB.lock().unwrap().as_ref().is_some_and(|p| {
        p.cancel.store(true, Relaxed);
        p.kind != Kind::Shell
    })
}

/// The session ends: the job is asked to stop and given `wait` to do it, never longer. Nothing is lost whichever way it ends: a move
/// deletes a source only after every file has arrived.
pub fn stop_and_wait(wait: std::time::Duration) {
    if cancel() {
        let t = Instant::now();
        while busy() && t.elapsed() < wait {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// Tests that use the process's one job (and the pastes that wait for it) take turns.
#[cfg(test)]
pub(crate) static TURN: Mutex<()> = Mutex::new(());

/// A job that runs until it is cancelled or the sender is dropped.
#[cfg(test)]
pub(crate) fn hold(shell: bool) -> std::sync::mpsc::Sender<()> {
    use std::sync::mpsc::RecvTimeoutError::Timeout;
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    assert!(spawn(0, "held".into(), "held".into(), if shell { Kind::Shell } else { Kind::Copy }, move |p| {
        while !p.cancelled() && rx.recv_timeout(std::time::Duration::from_millis(10)) == Err(Timeout) {}
        Ok(())
    }));
    tx
}

/// Puts a job's thread into background mode: lowest disk priority, lower CPU and memory priority, so that a long copy does not starve
/// the window, the taskbar and other programs (upstream #1280). A thread's own mode: each copy thread takes it too.
fn background_io() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
    // SAFETY: the calling thread's own pseudo handle.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

/// Runs `f` on a worker thread; how it ended is posted to `h` as WM_JOB (wp = Box<End>).
fn spawn(h: isize, label: String, noun: String, kind: Kind, f: impl FnOnce(&Progress) -> Result<(), Failed> + Send + 'static) -> bool {
    if RUNNING.swap(true, Relaxed) {
        return false;
    }
    let p = Progress::of(label, noun, kind);
    *JOB.lock().unwrap() = Some(p.clone());
    let ticker = std::thread::spawn({
        let p = p.clone();
        move || {
            // tell the window a few times a second while the job runs: it draws the progress. A paused job stands still: told once
            let (start, mut stood) = (Instant::now(), false);
            while !p.done.load(Relaxed) {
                let paused = p.paused.load(Relaxed);
                p.meter.lock().unwrap().look(start.elapsed().as_millis() as u64, p.bytes.load(Relaxed), paused);
                if !(paused && stood) {
                    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as _, super::fm::live::MSG_TICK, 0, 0) };
                }
                stood = paused;
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            drop(p);
        }
    });
    std::thread::spawn(move || {
        background_io(); // the walk, the delete of a moved source, the packing: all of it behind the window and other programs
        let end = ended(&p, f(&p));
        *JOB.lock().unwrap() = None;
        p.done.store(true, Relaxed);
        RUNNING.store(false, Relaxed);
        let _ = ticker.join();
        let msg = Box::new(end);
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as _, super::WM_JOB, Box::into_raw(msg) as usize, 0) };
    });
    true
}

// ---------- walking ----------

/// A file or folder to create: (source, path relative to the destination, size; None = folder, the file's time when it was found).
type Entry = (PathBuf, PathBuf, Option<u64>, Option<SystemTime>);

/// Everything under `src`, folders before their contents. Links and junctions to folders are not followed (no loops).
fn walk(src: &Path, rel: PathBuf, out: &mut Vec<Entry>) -> std::io::Result<()> {
    walk_links(src, rel, out, &mut vec![], &|| false)
}

/// [`walk`] that also says which folder links it left out, and that ends (with an error) when `stop` says so.
fn walk_links(src: &Path, rel: PathBuf, out: &mut Vec<Entry>, links: &mut Vec<PathBuf>, stop: &dyn Fn() -> bool) -> std::io::Result<()> {
    if stop() {
        return Err(std::io::ErrorKind::Interrupted.into());
    }
    let md = fs::symlink_metadata(src)?;
    if md.is_dir() {
        out.push((src.to_path_buf(), rel.clone(), None, None));
        for e in fs::read_dir(src)? {
            let e = e?;
            walk_links(&e.path(), rel.join(e.file_name()), out, links, stop)?;
        }
    } else if md.file_type().is_symlink() && fs::metadata(src).is_ok_and(|m| m.is_dir()) {
        // a directory link: skipped on purpose
        links.push(src.to_path_buf());
    } else {
        let md = fs::metadata(src).unwrap_or(md);
        out.push((src.to_path_buf(), rel, Some(md.len()), md.modified().ok()));
    }
    Ok(())
}

/// True when `name` cannot be a file name: one of \ / : * ? " < > | or a control character (a rename to it is refused, #683).
pub fn has_invalid_name_chars(name: &str) -> bool {
    name.chars().any(|c| c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

/// `name`, or "name (2).ext", "name (3).ext"... the first that does not exist in `dir`.
pub fn free_name(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    dir.join(numbered_name(name, is_dir, |c| absent(&dir.join(c))))
}

/// Only "not found" means a name is free: access denied or a network glitch on a name that is there must not hand it out (the copy
/// would merge into that folder).
fn absent(p: &Path) -> bool {
    fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// `name` or its first numbered form that `free` accepts. After 10,000 tries (a name Windows refuses outright, which no number helps)
/// the last candidate is returned and the operation reports the real error.
fn numbered_name(name: &str, is_dir: bool, free: impl Fn(&str) -> bool) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !is_dir && !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    let cand = |n: u32| if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") };
    (1..10_000).map(cand).find(|c| free(c)).unwrap_or_else(|| cand(10_000))
}

/// The name a source of a batch gets: `name` or a numbered form of it, not given to another source yet (`taken`, lower case: NTFS
/// compares names without case) and `free` at the destination.
fn apart(name: &str, is_dir: bool, taken: &mut HashSet<String>, free: impl Fn(&str) -> bool) -> String {
    let got = numbered_name(name, is_dir, |c| !taken.contains(&c.to_lowercase()) && free(c));
    taken.insert(got.to_lowercase());
    got
}

/// The name each of `from` gets when the shell puts them into `to`: its own, so that the shell asks about what is there already, except
/// for a later source of a name the batch holds already (two `a.txt` of different folders in search results): that one is numbered, so
/// that neither replaces nor joins the other.
pub fn batch_names(from: &[PathBuf], to: &Path) -> Vec<(PathBuf, String)> {
    let mut taken = HashSet::new();
    from.iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            let got = if taken.insert(name.to_lowercase()) { name } else { apart(&name, p.is_dir(), &mut taken, |c| absent(&to.join(c))) };
            Some((p.clone(), got))
        })
        .collect()
}

/// Creates the file `path` for writing, or "name (2).ext"... when that name is taken. The name is claimed by the creation itself
/// (`create_new`), not by a look beforehand: a file that appeared after the name was picked is never truncated. Gives the file and
/// the path it got.
pub fn create_free_file(path: &Path) -> std::io::Result<(fs::File, PathBuf)> {
    reserve(path, false, |p| fs::OpenOptions::new().write(true).create_new(true).open(p))
}

/// [`create_free_file`] for a folder (`create_dir`: the parent must exist).
pub fn create_free_dir(path: &Path) -> std::io::Result<PathBuf> {
    reserve(path, true, |p| fs::create_dir(p)).map(|(_, p)| p)
}

fn reserve<T>(path: &Path, is_dir: bool, make: impl Fn(&Path) -> std::io::Result<T>) -> std::io::Result<(T, PathBuf)> {
    let dir = path.parent().unwrap_or(Path::new(""));
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut p = path.to_path_buf();
    for _ in 0..100 {
        match make(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => p = free_name(dir, &name, is_dir),
            r => return r.map(|t| (t, p)),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// Plain paths on a drive (not shell items like a phone or a library), and the destination not inside a source.
pub fn can_fast_copy(from: &[PathBuf], to: &Path) -> bool {
    to.is_dir() && to.has_root() && !from.is_empty() && from.iter().all(|p| p.has_root() && fs::symlink_metadata(p).is_ok()) && into_itself(from, to).is_none()
}

/// Why nothing may be copied or moved: `to` is one of `from` or lies in it, however either is spelled (another case, a junction,
/// `\\?\`, a mapped or substituted drive).
pub fn into_itself(from: &[PathBuf], to: &Path) -> Option<String> {
    let parts = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (plain, target) = (parts(to), parts(&real(to)));
    let src = from.iter().find(|s| !s.as_os_str().is_empty() && (plain.starts_with(&parts(s)) || target.starts_with(&parts(&real(s)))))?;
    Some(tf!("Папку нельзя скопировать или переместить в неё саму: {}", "A folder cannot be copied or moved into itself: {}", ja: "フォルダーを自身の中にコピーまたは移動することはできません: {}", pt: "Uma pasta não pode ser copiada ou movida para dentro dela mesma: {}", zh: "无法将文件夹复制或移动到其自身内部：{}", src.display()))
}

/// `p` is the very item sitting at `dst` (the same folder, maybe spelled differently: the clipboard and the address bar can differ).
pub fn is_itself(p: &Path, dst: &Path) -> bool {
    fs::canonicalize(p).ok().zip(fs::canonicalize(dst).ok()).is_some_and(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
}

/// Some source's name is already taken in `to` by another item. Only "not found" means free, as in `free_name`. A paste into the folder
/// the item sits in is no clash: our copier gives the new one " (2)", while the shell refuses with "source and destination names are the
/// same" (#831). A file from elsewhere with a taken name still goes to the shell, which asks what to do (#433).
pub fn clashes(from: &[PathBuf], to: &Path) -> bool {
    from.iter().any(|p| {
        let Some(name) = p.file_name() else { return false };
        let dst = to.join(name);
        !fs::symlink_metadata(&dst).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) && !is_itself(p, &dst)
    })
}

/// The destination accepts new files without elevation (otherwise the shell copy asks for it).
pub fn writable(dir: &Path) -> bool {
    // `create_new`: a file that is already there (the user's own, or a probe left by a crash) is never truncated, and only a probe made
    // here is removed. A taken name tries the next one.
    for n in 0..8 {
        let t = dir.join(format!(".winrust-{}-{n}.tmp", std::process::id()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&t) {
            Ok(_) => {
                let _ = fs::remove_file(&t);
                return true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return false,
        }
    }
    false
}

/// Same volume: a move is a rename there, the shell does that instantly.
pub fn same_volume(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
    root(a).is_some() && root(a) == root(b)
}

// ---------- copying ----------

/// What was found out about each drive letter: 0 not asked yet, 1 solid state, 2 spinning disk. Asking opens the volume, which is not
/// free on a disk that is asleep or resetting, so it is asked once for each letter (until `clear_seek_cache`).
static SEEK_CACHE: [AtomicU8; 26] = [const { AtomicU8::new(0) }; 26];

/// The slot of `p`'s drive letter in `SEEK_CACHE` (`C:\...` and `\\?\C:\...`); none for a network path or a relative one.
fn drive_slot(p: &Path) -> Option<usize> {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(pre)) = p.components().next() else { return None };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = pre.kind() else { return None };
    let upper = letter.to_ascii_uppercase();
    upper.is_ascii_uppercase().then(|| (upper - b'A') as usize)
}

/// Forgets what was found about the drives: one came or went, and a letter may be another disk now.
pub(crate) fn clear_seek_cache() {
    for c in &SEEK_CACHE {
        c.store(0, Relaxed);
    }
}

/// Whether the volume of `p` is a spinning disk (seeking costs time: copy and pack one file at a time there, no walks of whole trees).
pub fn seek_penalty(p: &Path) -> bool {
    seek_probe(p) == Some(true)
}

/// [`seek_penalty`], or None when that cannot be told (no drive letter, the volume would not answer).
fn seek_probe(p: &Path) -> Option<bool> {
    use windows_sys::Win32::System::Ioctl::*;
    let slot = drive_slot(p)?;
    match SEEK_CACHE[slot].load(Relaxed) {
        1 => return Some(false),
        2 => return Some(true),
        _ => {}
    }
    let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let d: DEVICE_SEEK_PENALTY_DESCRIPTOR = volume_query(slot, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q))?;
    // an answer is kept, a failure is asked again next time
    SEEK_CACHE[slot].store(if d.IncursSeekPenalty { 2 } else { 1 }, Relaxed);
    Some(d.IncursSeekPenalty)
}

/// The physical disk the drive letter of `p` is on (two partitions of one share it).
fn physical_disk(p: &Path) -> Option<u32> {
    use windows_sys::Win32::System::Ioctl::{IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER};
    volume_query::<(), STORAGE_DEVICE_NUMBER>(drive_slot(p)?, IOCTL_STORAGE_GET_DEVICE_NUMBER, None).map(|d| d.DeviceNumber)
}

/// One DeviceIoControl on the volume of drive letter `slot`, with no access rights needed.
fn volume_query<I, O: Copy>(slot: usize, code: u32, input: Option<&I>) -> Option<O> {
    use windows_sys::Win32::{Foundation::*, Storage::FileSystem::*, System::IO::DeviceIoControl};
    let letter = (b'A' + slot as u8) as char;
    let dev: Vec<u16> = format!(r"\\.\{letter}:").encode_utf16().chain([0]).collect();
    // SAFETY: the buffers are given with their sizes; `O` is a plain C struct, for which zeroes are a value.
    unsafe {
        let h = CreateFileW(dev.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut out: O = std::mem::zeroed();
        let mut n = 0u32;
        let (in_ptr, in_len) = input.map_or((std::ptr::null(), 0), |i| (std::ptr::from_ref(i).cast(), size_of::<I>() as u32));
        let ok = DeviceIoControl(h, code, in_ptr, in_len, std::ptr::from_mut(&mut out).cast(), size_of::<O>() as u32, &mut n, std::ptr::null_mut()) != 0;
        CloseHandle(h);
        ok.then_some(out)
    }
}

/// How many files are copied at once, from what is known about both ends (Some(true) = spinning, and the physical disk): one on a
/// spinning disk or between two places of one disk, two when something cannot be told, up to eight between two solid-state disks.
fn io_threads(from: (Option<bool>, Option<u32>), to: (Option<bool>, Option<u32>)) -> usize {
    match (from, to) {
        ((Some(true), _), _) | (_, (Some(true), _)) => 1,
        ((Some(false), Some(a)), (Some(false), Some(b))) if a == b => 1,
        ((Some(false), Some(_)), (Some(false), Some(_))) => std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(3, 8),
        _ => 2,
    }
}

const BIG: u64 = 256 << 20;

/// A file up to this size is copied to its end before a pause holds the job. A bigger one may be held (or cut off by a power failure)
/// half-way, and Windows gives the copy its full size at once: until it is whole it has a name that says it is not.
const WHOLE: u64 = 1 << 20;

/// Where a big file is written until it is whole: a name of its own beside `dst` (cut, so that it is not too long for the disk).
fn partial_name(dst: &Path) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let (mut short, mut len) = (String::new(), 0);
    // in bytes: a NAS share may allow no more than 143 for a name, and the ending below takes some 30 of them
    for ch in dst.file_name().unwrap_or_default().to_string_lossy().chars() {
        len += ch.len_utf8();
        if len > 60 { break; }
        short.push(ch);
    }
    dst.with_file_name(format!("{short}.{:x}-{:x}.partial", std::process::id(), N.fetch_add(1, Relaxed)))
}

/// How a native transfer handles an item whose name already exists at the destination.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Conflict {
    /// Keep both: rename the incoming item to `name (2)`.
    #[default]
    Rename,
    /// Overwrite existing files (atomically via `.partial`) and merge existing directories.
    Replace,
    /// Leave existing destination files untouched and merge only missing files into existing directories.
    Skip,
}

/// Copies one file to `dst`, over nothing. What stands at `dst` afterwards is the whole file or nothing, whatever stopped the copy.
#[cfg(test)]
fn copy_file(src: &Path, dst: &Path, size: u64, unbuffered: bool, p: &Progress) -> std::io::Result<()> {
    copy_file_with(src, dst, size, unbuffered, false, p)
}

/// Copies one file to `dst`. When `replace` is true, writes to a `.partial` sibling first and swaps atomically so a failed or
/// cancelled copy never corrupts the existing file at `dst`.
fn copy_file_with(src: &Path, dst: &Path, size: u64, unbuffered: bool, replace: bool, p: &Progress) -> std::io::Result<()> {
    if !replace && size <= WHOLE {
        return copy_bytes(src, dst, size, false, p);
    }
    if !replace && !absent(dst) {
        p.lost.fetch_add(size, Relaxed);
        return Err(std::io::Error::from_raw_os_error(80)); // the file exists: not found out after all of it was copied
    }
    let part = partial_name(dst);
    if let Err(e) = copy_bytes(src, &part, size, unbuffered, p) {
        // Windows has deleted it already; 80, 183: the name was something else's, which is left alone
        if !matches!(e.raw_os_error(), Some(80 | 183)) { let _ = fs::remove_file(&part); }
        return Err(e);
    }
    settle_with(&part, dst, replace, p).inspect_err(|_| {
        let _ = fs::remove_file(&part);
        p.bytes.fetch_sub(size, Relaxed);
        p.lost.fetch_add(size, Relaxed);
    })
}

#[cfg(test)]
fn settle(part: &Path, dst: &Path, p: &Progress) -> std::io::Result<()> {
    settle_with(part, dst, false, p)
}

/// Gives the whole file its name. An antivirus that is reading what was just written may hold a big file for many seconds: it is
/// waited for half a minute (or until the job is stopped), for without the name all that was copied is thrown away.
fn settle_with(part: &Path, dst: &Path, replace: bool, p: &Progress) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        if replace && let Ok(m) = fs::symlink_metadata(dst) && m.permissions().readonly() {
            let mut perm = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)] // Windows only: clearing read-only so explicit Replace can overwrite
            perm.set_readonly(false);
            let _ = fs::set_permissions(dst, perm);
        }
        let r = if replace { crate::recycle::move_replace(part, dst) } else { crate::recycle::move_new(part, dst) };
        match r {
            Err(e) if tries < 300 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) && !p.halted() => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            r => return r,
        }
    }
}

/// CopyFileExW; with `unbuffered` (two different solid-state disks) big files go past the cache (faster there, and they do not push
/// everything else out of memory). On one disk, or a spinning one, that makes the head go back and forth between small reads and writes.
fn copy_bytes(src: &Path, dst: &Path, size: u64, unbuffered: bool, p: &Progress) -> std::io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, COPY_FILE_NO_BUFFERING, CopyFileExW};
    unsafe extern "system" fn cb(_total: i64, done: i64, _st: i64, _sd: i64, _id: u32, _r: u32, _s: *mut core::ffi::c_void, _d: *mut core::ffi::c_void, data: *const core::ffi::c_void) -> u32 {
        let (prog, last, hold) = unsafe { &mut *(data as *mut (&Progress, u64, bool)) };
        prog.bytes.fetch_add(done as u64 - *last, Relaxed);
        *last = done as u64;
        let stop = if *hold { prog.halted() } else { prog.cancelled() };
        if stop { 1 } else { 0 } // PROGRESS_CANCEL: the copy of this file stops and its half-written target is deleted by Windows
    }
    // a path past MAX_PATH goes to CopyFileExW in its \\?\ form (it would not find the file otherwise)
    let w = |p: &Path| -> Vec<u16> { crate::longpath::wide(p) };
    let hold = size > WHOLE;
    let mut state: (&Progress, u64, bool) = (p, 0, hold);
    let copied = with_cache_if_refused(dst, unbuffered && size >= BIG, p, |raw| {
        p.bytes.fetch_sub(state.1, Relaxed); // what a refused first attempt reported is counted again
        state = (p, 0, hold);
        let flags = COPY_FILE_FAIL_IF_EXISTS | if raw { COPY_FILE_NO_BUFFERING } else { 0 };
        let ok = unsafe { CopyFileExW(w(src).as_ptr(), w(dst).as_ptr(), Some(cb), &mut state as *mut _ as _, std::ptr::null_mut(), flags) } != 0;
        if ok { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    });
    if copied.is_ok() {
        p.bytes.fetch_add(size.saturating_sub(state.1), Relaxed); // empty files and anything the callback did not report
    } else {
        p.bytes.fetch_sub(state.1, Relaxed); // it did not arrive: the bar does not count it
        p.lost.fetch_add(size, Relaxed);
    }
    copied
}

/// `copy(true)` = past the cache. Not every file system or card reader can (exFAT cards answer with an error, #1015): the file is then
/// copied once more through it. A file that was at `dst` before, or appeared there, is never removed.
fn with_cache_if_refused(dst: &Path, raw: bool, p: &Progress, mut copy: impl FnMut(bool) -> std::io::Result<()>) -> std::io::Result<()> {
    let existed = fs::symlink_metadata(dst).is_ok();
    let first = copy(raw);
    // 80, 183: the file exists
    if !raw || existed || first.as_ref().err().is_none_or(|e| matches!(e.raw_os_error(), Some(80 | 183))) || p.cancelled() {
        return first;
    }
    let _ = fs::remove_file(dst); // no half file of the refused attempt
    copy(false)
}

/// The label of a copy or a move of `from`, and its noun: "Copying Temp" and "Temp", "Moving 3 items" and "3 items".
pub fn named(from: &[PathBuf], cut: bool) -> (String, String) {
    let n = from.len();
    let noun = if let [one] = from { super::label(one) } else { super::fm::text::items(n) };
    // Russian wants the noun after "Копирование" in another case
    let after = if n != 1 && winrust_common::lang!() == winrust_common::Lang::Ru { format!("{n} {}", if n % 10 == 1 && n % 100 != 11 { "объекта" } else { "объектов" }) } else { noun.clone() };
    let label = if cut { tf!("Перемещение {}", "Moving {}", ja: "{} を移動中", pt: "Movendo {}", zh: "正在移动 {}", after) } else { tf!("Копирование {}", "Copying {}", ja: "{} をコピー中", pt: "Copiando {}", zh: "正在复制 {}", after) };
    (label, noun)
}

/// Moves (`cut`) or copies `from` into `to` with the shell on a worker thread (a merge of folders is done file by file, and its own
/// boxes ask about every clash): the window keeps answering, and the end comes as WM_JOB like the copier's. A cancelled one is an
/// error, so a cut stays.
pub fn shell_transfer(h: isize, from: Vec<PathBuf>, to: PathBuf, cut: bool) -> bool {
    use windows::Win32::{Foundation::E_ABORT, System::Ole::{OleInitialize, OleUninitialize}};
    let (label, noun) = named(&from, cut);
    spawn(h, label, noun, Kind::Shell, move |_| {
        unsafe { OleInitialize(None) }.map_err(|e| e.message())?; // the shell's boxes want a COM apartment of their own
        let r = crate::sh::fileop(h as _, if cut { crate::sh::Op::Move } else { crate::sh::Op::Copy }, &from, &to);
        crate::undo::record_unsupported(); // it merges folders: file by file, with the shell's own answers; no way back from here
        unsafe { OleUninitialize() };
        r.map_err(|e| if e.code() == E_ABORT { cancelled().to_string() } else { e.message() }.into())
    })
}

/// Copies `from` into `to` (names that exist there get " (2)"); `cut` = a move across drives: the sources go away only when every
/// file arrived.
#[cfg(test)]
pub fn copy(h: isize, from: Vec<PathBuf>, to: PathBuf, cut: bool) -> bool {
    copy_with(h, from, to, cut, Conflict::Rename)
}

/// Copies or moves `from` into `to` using the native Rust copier with explicit conflict handling (`Rename`, `Replace`, `Skip`).
pub fn copy_with(h: isize, from: Vec<PathBuf>, to: PathBuf, cut: bool, conflict: Conflict) -> bool {
    let (label, noun) = named(&from, cut);
    spawn(h, label, noun, Kind::Copy, move |p| carry(Plan::scan_with(from, to, cut, conflict, p)?, p))
}

/// Native Rust file transfer for both copies and moves (same-volume atomic renames, folder merges, cross-volume multi-threaded copies).
/// Never invokes `IFileOperation` or `explorer.exe`.
pub fn transfer(h: isize, from: Vec<PathBuf>, to: PathBuf, cut: bool, conflict: Conflict) -> bool {
    if cut && !from.is_empty() && from.iter().all(|p| same_volume(p, &to)) {
        let (label, noun) = named(&from, true);
        return spawn(h, label, noun, Kind::Copy, move |p| move_same_volume(&from, &to, conflict, p));
    }
    copy_with(h, from, to, cut, conflict)
}

/// Moves `from` into `to` on the same volume via `MoveFileExW` (instant atomic rename, recursive merge for clashing directories,
/// and automatic fallback to native `Plan` copy+delete if a mount point returns `ERROR_NOT_SAME_DEVICE`).
fn move_same_volume(from: &[PathBuf], to: &Path, conflict: Conflict, p: &Progress) -> Result<(), Failed> {
    if let Some(why) = into_itself(from, to) {
        return Err(why.into());
    }
    p.total_files.store(from.len() as u64, Relaxed);
    let mut placed: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut taken = HashSet::new();
    let mut touched_existing = false;
    let mut errs: Vec<(String, String)> = Vec::new();
    let mut asks = HOLDERS;
    for src in from {
        if p.halted() {
            if !placed.is_empty() || touched_existing {
                crate::undo::record_unsupported();
            }
            return Err(cancelled().to_string().into());
        }
        let Some(name) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        p.at.lock().unwrap().clone_from(src);
        let direct = to.join(&name);
        if is_itself(src, &direct) {
            p.files.fetch_add(1, Relaxed);
            continue;
        }
        let src_md = match fs::symlink_metadata(src) {
            Ok(m) => m,
            Err(e) => {
                errs.push((name, why(&e, src, &mut asks)));
                continue;
            }
        };
        let src_dir = src_md.is_dir() && !src_md.file_type().is_symlink();
        let target = if conflict == Conflict::Rename || taken.contains(&name.to_lowercase()) {
            to.join(apart(&name, src_dir, &mut taken, |c| absent(&to.join(c))))
        } else {
            taken.insert(name.to_lowercase());
            direct
        };
        let r = if absent(&target) {
            match crate::recycle::move_new(src, &target) {
                Ok(()) => {
                    placed.push((src.clone(), target));
                    Ok(())
                }
                Err(e) if e.raw_os_error() == Some(17) => {
                    // Mount point on a different underlying volume under the same drive letter: fall back to native copier.
                    touched_existing = true;
                    match Plan::scan_with(vec![src.clone()], to.to_path_buf(), true, conflict, p).and_then(|mut plan| plan.run(p)) {
                        Ok(()) => Ok(()),
                        Err(f) => {
                            if f.note == cancelled() {
                                return Err(f);
                            }
                            errs.extend(f.files);
                            Ok(())
                        }
                    }
                }
                Err(e) => Err(e),
            }
        } else {
            touched_existing = true;
            match fs::symlink_metadata(&target) {
                Ok(dst_md) if src_dir && dst_md.is_dir() && !dst_md.file_type().is_symlink() => {
                    merge_dir_move(src, &target, conflict, p, &mut errs, &mut asks)
                }
                Ok(_) if conflict == Conflict::Skip => Ok(()),
                Ok(dst_md) if conflict == Conflict::Replace && !src_dir && !dst_md.is_dir() => {
                    if dst_md.permissions().readonly() {
                        let mut perm = dst_md.permissions();
                        #[allow(clippy::permissions_set_readonly_false)]
                        perm.set_readonly(false);
                        let _ = fs::set_permissions(&target, perm);
                    }
                    match crate::recycle::move_replace(src, &target) {
                        Ok(()) => Ok(()),
                        Err(e) if e.raw_os_error() == Some(17) => {
                            match Plan::scan_with(vec![src.clone()], to.to_path_buf(), true, conflict, p).and_then(|mut plan| plan.run(p)) {
                                Ok(()) => Ok(()),
                                Err(f) => {
                                    errs.extend(f.files);
                                    Ok(())
                                }
                            }
                        }
                        Err(e) => Err(e),
                    }
                }
                Ok(_) => Err(std::io::Error::from_raw_os_error(183)),
                Err(e) => Err(e),
            }
        };
        match r {
            Ok(()) => _ = p.files.fetch_add(1, Relaxed),
            Err(e) => errs.push((name, why(&e, src, &mut asks))),
        }
    }
    if errs.is_empty() {
        if !touched_existing && !placed.is_empty() {
            crate::undo::record_moved(placed);
        } else if touched_existing {
            crate::undo::record_unsupported();
        }
        Ok(())
    } else {
        if !placed.is_empty() || touched_existing {
            crate::undo::record_unsupported();
        }
        Err(Failed { note: String::new(), files: errs, again: None })
    }
}

/// Recursively merges `src_dir` into an existing `dst_dir` on the same volume using native `MoveFileExW`.
fn merge_dir_move(src_dir: &Path, dst_dir: &Path, conflict: Conflict, p: &Progress, errs: &mut Vec<(String, String)>, asks: &mut u32) -> std::io::Result<()> {
    for entry in fs::read_dir(src_dir)? {
        if p.halted() {
            return Err(std::io::Error::from(std::io::ErrorKind::Interrupted));
        }
        let entry = entry?;
        let src = entry.path();
        let name = entry.file_name();
        let dst = dst_dir.join(&name);
        p.at.lock().unwrap().clone_from(&src);
        let src_md = fs::symlink_metadata(&src)?;
        let is_dir = src_md.is_dir() && !src_md.file_type().is_symlink();
        if absent(&dst) {
            if let Err(e) = crate::recycle::move_new(&src, &dst) {
                errs.push((src.display().to_string(), why(&e, &src, asks)));
            }
        } else if let Ok(dst_md) = fs::symlink_metadata(&dst) {
            if is_dir && dst_md.is_dir() && !dst_md.file_type().is_symlink() {
                if let Err(e) = merge_dir_move(&src, &dst, conflict, p, errs, asks) {
                    errs.push((src.display().to_string(), why(&e, &src, asks)));
                }
            } else if conflict == Conflict::Skip {
                continue;
            } else if conflict == Conflict::Replace && !is_dir && !dst_md.is_dir() {
                if dst_md.permissions().readonly() {
                    let mut perm = dst_md.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    perm.set_readonly(false);
                    let _ = fs::set_permissions(&dst, perm);
                }
                if let Err(e) = crate::recycle::move_replace(&src, &dst) {
                    errs.push((src.display().to_string(), why(&e, &src, asks)));
                }
            } else {
                errs.push((src.display().to_string(), why(&std::io::Error::from_raw_os_error(183), &src, asks)));
            }
        }
    }
    // Remove source folder only if every child moved out (ignore ERROR_DIR_NOT_EMPTY when items were skipped or failed).
    match remove_folder(src_dir) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(145) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Sends `from` to the Recycle Bin in pure Rust (`$Recycle.Bin\<SID>` `$I` + `$R`), with native progress and direct `Ctrl+Z` undo.
pub fn recycle(h: isize, from: Vec<PathBuf>) -> bool {
    let n = from.len();
    let noun = if let [one] = from.as_slice() { super::label(one) } else { super::fm::text::items(n) };
    let label = tf!("Удаление {}", "Deleting {}", ja: "{} を削除中", pt: "Excluindo {}", zh: "正在删除 {}", noun);
    spawn(h, label, noun, Kind::Copy, move |p| {
        p.total_files.store(from.len() as u64, Relaxed);
        let mut binned = Vec::with_capacity(from.len());
        let mut errs: Vec<(String, String)> = Vec::new();
        let mut asks = HOLDERS;
        for src in &from {
            if p.halted() {
                if !binned.is_empty() {
                    crate::undo::record_binned(binned);
                }
                crate::recycle::ask_state(|| {});
                return Err(cancelled().to_string().into());
            }
            p.at.lock().unwrap().clone_from(src);
            match crate::recycle::send_one(src, &|| p.halted()) {
                Ok(it) => {
                    binned.push(it);
                    p.files.fetch_add(1, Relaxed);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                    if !binned.is_empty() {
                        crate::undo::record_binned(binned);
                    }
                    crate::recycle::ask_state(|| {});
                    return Err(cancelled().to_string().into());
                }
                Err(e) => {
                    let name = src.file_name().map_or_else(|| src.display().to_string(), |n| n.to_string_lossy().into_owned());
                    errs.push((name, why(&e, src, &mut asks)));
                }
            }
        }
        if !binned.is_empty() {
            crate::undo::record_binned(binned);
        }
        crate::recycle::ask_state(|| {});
        if errs.is_empty() {
            Ok(())
        } else {
            Err(Failed { note: String::new(), files: errs, again: None })
        }
    })
}

/// Permanently deletes `from` in pure Rust with live progress, Pause/Cancel, and Restart Manager lock diagnostics.
pub fn purge(h: isize, from: Vec<PathBuf>) -> bool {
    let n = from.len();
    let noun = if let [one] = from.as_slice() { super::label(one) } else { super::fm::text::items(n) };
    let label = tf!("Удаление {}", "Deleting {}", ja: "{} を削除中", pt: "Excluindo {}", zh: "正在删除 {}", noun);
    spawn(h, label, noun, Kind::Copy, move |p| {
        crate::undo::record_unsupported();
        let mut entries = Vec::new();
        let mut links = Vec::new();
        let mut errs: Vec<(String, String)> = Vec::new();
        let mut asks = HOLDERS;
        for src in &from {
            if let Err(e) = walk_links(src, PathBuf::new(), &mut entries, &mut links, &|| p.halted()) {
                if e.kind() == std::io::ErrorKind::Interrupted {
                    return Err(cancelled().to_string().into());
                }
                errs.push((src.display().to_string(), why(&e, src, &mut asks)));
            }
        }
        let total_files = entries.iter().filter(|e| e.2.is_some()).count() as u64 + links.len() as u64;
        let total_bytes: u64 = entries.iter().filter_map(|e| e.2).sum();
        p.total_files.store(total_files.max(from.len() as u64), Relaxed);
        p.total_bytes.store(total_bytes, Relaxed);
        // Remove directory links/junctions themselves first (never touching their targets).
        for lnk in &links {
            if p.halted() {
                return Err(cancelled().to_string().into());
            }
            p.at.lock().unwrap().clone_from(lnk);
            if let Err(e) = remove_folder(lnk) && e.kind() != std::io::ErrorKind::NotFound {
                errs.push((lnk.display().to_string(), why(&e, lnk, &mut asks)));
            }
            p.files.fetch_add(1, Relaxed);
        }
        for (src, _, size, _) in entries.iter().rev() {
            if p.halted() {
                return Err(cancelled().to_string().into());
            }
            p.at.lock().unwrap().clone_from(src);
            let r = match size {
                Some(_) => {
                    if let Ok(m) = fs::symlink_metadata(src) && m.permissions().readonly() {
                        let mut perm = m.permissions();
                        #[allow(clippy::permissions_set_readonly_false)]
                        perm.set_readonly(false);
                        let _ = fs::set_permissions(src, perm);
                    }
                    fs::remove_file(src)
                }
                None => remove_folder(src),
            };
            match r {
                Ok(()) => {
                    if let Some(sz) = size {
                        p.bytes.fetch_add(*sz, Relaxed);
                        p.files.fetch_add(1, Relaxed);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => errs.push((src.display().to_string(), why(&e, src, &mut asks))),
            }
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(Failed { note: String::new(), files: errs, again: None })
        }
    })
}

/// Synchronously copies (or moves across volumes) a single `src` to exact path `dst` in pure Rust, failing if `dst` exists.
/// Used by `undo.rs` so cross-volume undo/redo never invokes `IFileOperation` or `explorer.exe`.
pub fn copy_one_sync(src: &Path, dst: &Path, move_src: bool) -> std::io::Result<()> {
    if !absent(dst) {
        return Err(std::io::Error::from_raw_os_error(80));
    }
    let Some(parent) = dst.parent() else {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "no destination parent"));
    };
    let Some(dst_name) = dst.file_name() else {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "no destination name"));
    };
    let p = Progress::of(String::new(), String::new(), Kind::Whole);
    let mut entries = Vec::new();
    let mut links = Vec::new();
    walk_links(src, PathBuf::from(dst_name), &mut entries, &mut links, &|| false)?;
    if move_src && !links.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "cannot move folder link across volumes"));
    }
    let left = (0..entries.len()).filter(|&i| entries[i].2.is_some()).collect();
    let mut plan = Plan {
        from: vec![src.to_path_buf()],
        to: parent.to_path_buf(),
        cut: move_src,
        conflict: Conflict::Rename,
        touched_existing: false,
        placed: vec![(src.to_path_buf(), dst.to_path_buf())],
        entries,
        left,
    };
    plan.run(&p).map_err(|f| {
        let msg = f.files.into_iter().map(|(n, w)| format!("{n}: {w}")).collect::<Vec<_>>().join("; ");
        std::io::Error::other(if msg.is_empty() { f.note } else { msg })
    })
}

/// Does what is left of `plan`. What it made is remembered for Ctrl+Z when all of it is there; one that failed or was cancelled left a
/// part of it: no undo past that.
fn carry(mut plan: Plan, p: &Progress) -> Result<(), Failed> {
    match plan.run(p) {
        Ok(()) => {
            if plan.touched_existing || plan.conflict != Conflict::Rename {
                crate::undo::record_unsupported();
            } else if plan.cut {
                crate::undo::record_moved(plan.placed);
            } else {
                crate::undo::record_copied(plan.placed);
            }
            Ok(())
        }
        Err(mut f) => {
            crate::undo::record_unsupported();
            if f.note != cancelled() { f.again = Some(plan.again()); }
            Err(f)
        }
    }
}

/// A copy or a move across drives: what was found at the start, and which files have not arrived yet. A retry goes on with those and
/// nothing else, and a move takes its sources away only once there are none.
struct Plan {
    from: Vec<PathBuf>,
    to: PathBuf,
    cut: bool,
    conflict: Conflict,
    touched_existing: bool,
    /// Where each of `from` goes (source, the path it gets in `to`).
    placed: Vec<(PathBuf, PathBuf)>,
    entries: Vec<Entry>,
    /// The files of `entries` that are not there yet.
    left: Vec<usize>,
}

impl Plan {
    #[cfg(test)]
    fn scan(from: Vec<PathBuf>, to: PathBuf, cut: bool, p: &Progress) -> Result<Plan, Failed> {
        Self::scan_with(from, to, cut, Conflict::Rename, p)
    }

    fn scan_with(from: Vec<PathBuf>, to: PathBuf, cut: bool, conflict: Conflict, p: &Progress) -> Result<Plan, Failed> {
        if let Some(why) = into_itself(&from, &to) {
            return Err(why.into());
        }
        let mut entries = vec![];
        let mut links = vec![];
        let mut placed = vec![];
        let mut taken = HashSet::new();
        let mut unread = None;
        let mut touched_existing = false;
        for src in &from {
            let name = src.file_name().ok_or_else(|| format!("{}: no name", src.display()))?.to_string_lossy().into_owned();
            let direct = to.join(&name);
            if cut && is_itself(src, &direct) {
                continue;
            }
            let src_dir = fs::symlink_metadata(src).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
            let top = if conflict == Conflict::Rename || (!cut && is_itself(src, &direct)) || taken.contains(&name.to_lowercase()) {
                to.join(apart(&name, src_dir, &mut taken, |c| absent(&to.join(c))))
            } else if absent(&direct) {
                taken.insert(name.to_lowercase());
                direct
            } else {
                touched_existing = true;
                let dst_dir = fs::symlink_metadata(&direct).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink());
                if src_dir && dst_dir {
                    taken.insert(name.to_lowercase());
                    direct
                } else if conflict == Conflict::Skip {
                    continue;
                } else if conflict == Conflict::Replace && !src_dir && !dst_dir {
                    taken.insert(name.to_lowercase());
                    direct
                } else {
                    unread = Some((src.display().to_string(), why(&std::io::Error::from_raw_os_error(183), src, &mut 1)));
                    break;
                }
            };
            placed.push((src.clone(), top.clone()));
            if let Err(e) = walk_links(src, PathBuf::from(top.file_name().unwrap()), &mut entries, &mut links, &|| p.halted()) {
                unread = Some((src.display().to_string(), why(&e, src, &mut 1)));
                break;
            }
        }
        if p.cancelled() {
            return Err(cancelled().to_string().into());
        }
        if let Some(one) = unread {
            // nothing was touched: trying again is doing it from the start
            let label = named(&from, cut).0;
            let again = Retry { label, from: from.clone(), to: to.clone(), cut, go: Box::new(move |h| copy_with(h, from, to, cut, conflict)) };
            return Err(Failed { note: String::new(), files: vec![one], again: Some(again) });
        }
        // A move deletes the source tree, and the folder links in it are not copied (a link may point anywhere): refuse before anything is touched.
        if cut && !links.is_empty() {
            return Err(tf!("Ссылку на папку ({}) нельзя перенести на другой диск. Ничего не перенесено.", "A folder link ({}) cannot be moved to another drive. Nothing was moved.", ja: "フォルダー リンク ({}) は別のドライブに移動できません。何も移動されていません。", pt: "Um link de pasta ({}) não pode ser movido para outra unidade. Nada foi movido.", zh: "文件夹链接（{}）无法移动到其他驱动器。未移动任何内容。", links[0].display()).into());
        }
        if conflict == Conflict::Skip {
            // Drop skipped files from `entries` so `remove_moved` never deletes a source file that was not copied.
            let before = entries.len();
            entries.retain(|e| e.2.is_none() || absent(&to.join(&e.1)));
            if entries.len() != before {
                touched_existing = true;
            }
        }
        let left = (0..entries.len()).filter(|&i| entries[i].2.is_some()).collect();
        Ok(Plan { from, to, cut, conflict, touched_existing, placed, entries, left })
    }

    /// The rest of this plan, to be tried again.
    fn again(mut self) -> Retry {
        Retry {
            label: named(&self.from, self.cut).0,
            from: self.from.clone(),
            to: self.to.clone(),
            cut: self.cut,
            go: Box::new(move |h| {
                let (label, noun) = named(&self.from, self.cut);
                spawn(h, label, noun, Kind::Copy, move |p| {
                    self.look_again();
                    carry(self, p)
                })
            }),
        }
    }

    /// The files that have not arrived are taken as they are now (a log goes on growing while it is locked); the ones that have stay as
    /// they were found, so that a move keeps a source that was changed after it was copied.
    fn look_again(&mut self) {
        for &i in &self.left {
            if let Ok(m) = fs::metadata(&self.entries[i].0) {
                (self.entries[i].2, self.entries[i].3) = (Some(m.len()), m.modified().ok());
            }
        }
    }

    /// The name of an entry as the user knows it: from the folder that is copied on.
    fn shown(&self, e: &Entry) -> String {
        let of = self.from.iter().find_map(|f| e.0.strip_prefix(f.parent()?).ok()).unwrap_or(&e.0);
        of.display().to_string()
    }

    /// Copies what is left, then (a move) deletes the sources. A cancel stops it at the next file, or inside a big one.
    fn run(&mut self, p: &Progress) -> Result<(), Failed> {
        let (entries, to) = (&self.entries, &self.to);
        let size = |i: &usize| entries[*i].2.unwrap_or(0);
        let (files, all): (usize, u64) = entries.iter().filter_map(|e| e.2).fold((0, 0), |a, n| (a.0 + 1, a.1 + n));
        p.total_files.store(files as u64, Relaxed);
        p.total_bytes.store(all, Relaxed);
        p.files.store((files - self.left.len()) as u64, Relaxed);
        p.bytes.store(all - self.left.iter().map(size).sum::<u64>(), Relaxed);
        if self.left.len() == files {
            for (src, rel, size, _) in entries {
                if size.is_none() && let Err(e) = fs::create_dir_all(to.join(rel)) {
                    return Err(Failed { note: String::new(), files: vec![(to.join(rel).display().to_string(), why(&e, src, &mut 1))], again: None });
                }
            }
        }
        let mut order = self.left.clone();
        order.sort_by_key(|i| std::cmp::Reverse(size(i))); // big ones first: the small ones fill the gaps at the end
        let end = |p: &Path| (seek_probe(p), physical_disk(p));
        // ponytail: the first source stands for all of them; sources of several disks in one batch are rare (search results)
        let threads = io_threads(end(&self.from[0]), end(to));
        let unbuffered = threads > 2;
        let next = AtomicU64::new(0);
        let lost: Mutex<Vec<(usize, std::io::Error)>> = Mutex::new(vec![]);
        let cut = self.cut;
        let replace = self.conflict == Conflict::Replace;
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    background_io();
                    while let Some(&i) = order.get(next.fetch_add(1, Relaxed) as usize) {
                        if p.halted() {
                            break;
                        }
                        let e = &entries[i];
                        p.at.lock().unwrap().clone_from(&e.1);
                        match copy_file_with(&e.0, &to.join(&e.1), size(&i), unbuffered, replace, p) {
                            Ok(()) => _ = p.files.fetch_add(1, Relaxed),
                            // a move takes the source away anyway: one that somebody else took since the scan (a temporary file, a
                            // download's part) is nothing to wait for, or the move could never be finished
                            Err(err) if cut && err.raw_os_error() == Some(2) && vanished(&e.0) => {
                                p.files.fetch_add(1, Relaxed);
                                p.lost.fetch_sub(size(&i), Relaxed);
                                p.bytes.fetch_add(size(&i), Relaxed);
                            }
                            Err(err) => lost.lock().unwrap().push((i, err)),
                        }
                    }
                });
            }
        });
        if p.cancelled() {
            // stopped on request: the files that were stopped are not listed as errors, a move deletes nothing, and the window is told
            // (an error, so that a cut stays on the clipboard)
            return Err(cancelled().to_string().into());
        }
        let mut lost = lost.into_inner().unwrap();
        lost.sort_by_key(|l| l.0);
        let mut asks = HOLDERS;
        let files = lost.iter().map(|(i, e)| {
            if p.cancelled() { asks = 0 }
            (self.shown(&entries[*i]), why(e, &entries[*i].0, &mut asks))
        }).collect::<Vec<_>>();
        self.left = lost.into_iter().map(|l| l.0).collect();
        if !files.is_empty() {
            let note = if self.cut { t!("Из источника ничего не удалено.", "Nothing was deleted from the source.", ja: "コピー元からは何も削除されていません。", pt: "Nada foi excluído da origem.", zh: "源位置未删除任何内容。") } else { "" };
            return Err(Failed { note: note.into(), files, again: None });
        }
        // the hidden / system / read-only marks of the folders (files keep theirs through CopyFileExW)
        for (src, rel, ..) in self.entries.iter().filter(|e| e.2.is_none()) {
            keep_marks(src, &self.to.join(rel));
        }
        if self.cut {
            let Some(stayed) = remove_moved(&self.entries, &self.to, p) else { return Err(cancelled().to_string().into()) };
            if !stayed.is_empty() {
                let note = tf!("Всё скопировано, но в источнике осталось объектов: {}", "Everything was copied, but {} item(s) stayed in the source", ja: "すべてコピーしましたが、{} 個の項目がコピー元に残りました", pt: "Tudo foi copiado, mas {} item(ns) ficaram na origem", zh: "已全部复制，但有 {} 个项目留在源位置", stayed.len());
                return Err(Failed { note, files: stayed.into_iter().map(|(i, why)| (self.shown(&self.entries[i]), why)).collect(), again: None });
            }
        }
        Ok(())
    }
}

/// A file that is not there any more while its folder still is: not a drive or a share that went away.
fn vanished(src: &Path) -> bool {
    fs::symlink_metadata(src).is_err_and(|e| e.raw_os_error() == Some(2)) && src.parent().is_some_and(Path::is_dir)
}

/// How many of a job's locked files are told with the program that holds them: each is a session of Restart Manager, which is slow.
const HOLDERS: u32 = 8;

/// Why a file did not go through, in a few words: who has it open (asked while `asks` is not used up), or what Windows said.
fn why(e: &std::io::Error, path: &Path, asks: &mut u32) -> String {
    match e.raw_os_error() {
        Some(32 | 33) => match (*asks > 0).then(|| { *asks -= 1; holder(path) }).flatten() {
            Some(who) => tf!("занят: {}", "in use by {}", ja: "{} が使用中", pt: "em uso por {}", zh: "正被 {} 使用", who),
            None => t!("занят другой программой", "in use by another program", ja: "別のプログラムが使用中", pt: "em uso por outro programa", zh: "正被其他程序使用").into(),
        },
        Some(5) => t!("нет доступа", "access denied", ja: "アクセスが拒否されました", pt: "acesso negado", zh: "拒绝访问").into(),
        Some(2 | 3) => t!("уже нет на месте", "no longer there", ja: "見つかりません", pt: "não está mais lá", zh: "已不存在").into(),
        Some(80 | 183) => t!("такое имя уже есть", "the name is taken", ja: "同じ名前があります", pt: "o nome já existe", zh: "名称已存在").into(),
        Some(39 | 112) => t!("нет места на диске", "the disk is full", ja: "ディスクの空き領域がありません", pt: "o disco está cheio", zh: "磁盘已满").into(),
        _ => e.to_string(),
    }
}

/// The program that has the file open, by the name Windows' Restart Manager knows it by.
fn holder(path: &Path) -> Option<String> {
    use windows_sys::Win32::System::RestartManager::{CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession};
    let file = crate::w(&path.to_string_lossy());
    // SAFETY: buffers of the sizes the calls are given; the session is ended on every way out.
    unsafe {
        let (mut session, mut key) = (0u32, [0u16; CCH_RM_SESSION_KEY as usize + 1]);
        if RmStartSession(&mut session, 0, key.as_mut_ptr()) != 0 {
            return None;
        }
        let (mut need, mut n, mut reasons) = (0u32, 1u32, 0u32);
        let mut one: RM_PROCESS_INFO = std::mem::zeroed();
        // 234: more programs than the one there is room for, which is filled in all the same
        let ok = RmRegisterResources(session, 1, &file.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null()) == 0
            && matches!(RmGetList(session, &mut need, &mut n, &mut one, &mut reasons), 0 | 234) && n > 0;
        RmEndSession(session);
        ok.then(|| crate::wstr(one.strAppName.as_ptr())).filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
fn copy_now(from: &[PathBuf], to: &Path, then_delete: bool, p: &Progress) -> Result<(), String> {
    copy_placed(from, to, then_delete, p).map(drop)
}

/// [`copy_now`] that says where each of `from` went (source, the path it got in `to`).
#[cfg(test)]
fn copy_placed(from: &[PathBuf], to: &Path, then_delete: bool, p: &Progress) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let told = |f: Failed| f.files.iter().fold(f.note, |s, (n, w)| format!("{s}\n{n}: {w}"));
    let mut plan = Plan::scan(from.to_vec(), to.to_path_buf(), then_delete, p).map_err(told)?;
    plan.run(p).map_err(told)?;
    Ok(plan.placed)
}

/// The source is not what was scanned any more (another size, or written to since), or its copy is not there: it must not be deleted.
/// The source is compared with itself, so no file system's rounding of times gets in the way.
fn changed_since_copy(e: &Entry, copy: &Path) -> bool {
    let Ok(now) = fs::metadata(&e.0) else { return false }; // gone already: nothing to keep
    Some(now.len()) != e.2 || now.modified().ok() != e.3 || !fs::metadata(copy).is_ok_and(|c| Some(c.len()) == e.2)
}

/// After a move across drives: deletes from the source only what was scanned and copied into `to` (a file changed since the scan stays),
/// and a folder only when it is empty by then. Gives what stayed, with why; None when it was cancelled on the way (every copy is there
/// by now, so what is not deleted yet is in both places).
fn remove_moved(entries: &[Entry], to: &Path, p: &Progress) -> Option<Vec<(usize, String)>> {
    let mut stayed = vec![];
    let mut asks = HOLDERS;
    for (i, e) in entries.iter().enumerate().rev() { // contents before their folder
        if p.halted() {
            return None;
        }
        let (src, size) = (&e.0, e.2);
        let r = match size {
            Some(_) if changed_since_copy(e, &to.join(&e.1)) => Err(std::io::Error::other(t!("изменён после начала переноса", "changed after the move began", ja: "移動開始後に変更されました", pt: "alterado após o início da movimentação", zh: "移动开始后已更改"))),
            Some(_) => fs::remove_file(src),
            None => remove_folder(src), // not empty = something new is in it
        };
        if let Err(e) = r.or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) {
            stayed.push((i, if size.is_none() && e.raw_os_error() == Some(145) { t!("в папке есть новое", "something new is in it", ja: "新しい項目があります", pt: "há algo novo nela", zh: "其中有新内容").to_string() } else { why(&e, src, &mut asks) }));
        }
    }
    Some(stayed)
}

fn keep_marks(src: &Path, dst: &Path) {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_SYSTEM, SetFileAttributesW};
    let Ok(m) = fs::metadata(src) else { return };
    let marks = m.file_attributes() & (FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM);
    if marks != 0 {
        // SAFETY: a NUL-terminated path that outlives the call.
        unsafe { SetFileAttributesW(crate::longpath::wide(dst).as_ptr(), marks) };
    }
}

/// `remove_dir` that takes a read-only folder too (`remove_file` does that for files by itself); one that stays keeps its mark.
fn remove_folder(p: &Path) -> std::io::Result<()> {
    fs::remove_dir(p).or_else(|e| {
        let Ok(mut perm) = fs::symlink_metadata(p).map(|m| m.permissions()) else { return Err(e) };
        if !perm.readonly() {
            return Err(e);
        }
        #[allow(clippy::permissions_set_readonly_false)] // Windows only: this clears the read-only attribute, nothing more
        perm.set_readonly(false);
        fs::set_permissions(p, perm.clone())?;
        fs::remove_dir(p).inspect_err(|_| {
            perm.set_readonly(true);
            let _ = fs::set_permissions(p, perm);
        })
    })
}

// ---------- ZIP / 7z ----------

/// Files at most this big are compressed on worker threads in memory; bigger ones are streamed by the writer itself.
const PAR_MAX: u64 = 64 << 20;

pub fn zip(h: isize, from: Vec<PathBuf>, dest: PathBuf) -> bool {
    let what = tf!("Упаковка {}", "Packing {}", ja: "{} を圧縮中", pt: "Compactando {}", zh: "正在压缩 {}", dest.file_name().unwrap_or_default().to_string_lossy());
    let noun = super::label(&dest);
    spawn(h, what.clone(), noun, Kind::Archive, move |p| {
        crate::undo::record_unsupported();
        zip_now(&from, &dest, p).map_err(|e| if p.cancelled() { cancelled().to_string().into() } else {
            // the half-made archive is gone: trying again is packing it from the start
            Failed { note: e, files: vec![], again: Some(Retry { label: what, from: vec![], to: PathBuf::new(), cut: false, go: Box::new(move |h| zip(h, from, dest)) }) }
        })
    })
}

/// Archive name of an entry: forward slashes, as ZIP wants.
fn zip_name(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Packs `from` into the archive `dest`. The archive is created first, with `create_new` (a name that got taken meanwhile moves on to
/// "name (2).zip", nothing is truncated), and a failed or cancelled pack removes that file and only that one.
fn zip_now(from: &[PathBuf], dest: &Path, p: &Progress) -> Result<(), String> {
    let (file, dest) = create_free_file(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    zip_into(from, &dest, file, p).inspect_err(|_| _ = fs::remove_file(&dest))
}

fn zip_into(from: &[PathBuf], dest: &Path, file: fs::File, p: &Progress) -> Result<(), String> {
    use crate::zipx::{self, Prepared, Writer};
    let mut entries = vec![];
    let mut taken = HashSet::new();
    for src in from {
        let name = src.file_name().ok_or_else(|| format!("{}: no name", src.display()))?.to_string_lossy().into_owned();
        let name = apart(&name, src.is_dir(), &mut taken, |_| true);
        walk(src, PathBuf::from(name), &mut entries).map_err(|e| format!("{}: {e}", src.display()))?;
    }
    entries.retain(|e| e.0 != dest); // packing the folder the archive is written into
    p.total_files.store(entries.iter().filter(|e| e.2.is_some()).count() as u64, Relaxed);
    p.total_bytes.store(entries.iter().filter_map(|e| e.2).sum(), Relaxed);
    let mut w = Writer::new(std::io::BufWriter::with_capacity(1 << 20, file));
    let err = |e: &dyn std::fmt::Display, path: &Path| format!("{}: {e}", path.display());
    for (src, rel, size, _) in &entries {
        if size.is_none() {
            w.add_dir(&zip_name(rel), zipx::dos_time(src)).map_err(|e| err(&e, src))?;
        }
    }
    let small: Vec<&Entry> = entries.iter().filter(|e| e.2.is_some_and(|s| s <= PAR_MAX)).collect();
    // one file at a time when a spinning disk is read from or written to: the threads would only make the heads travel
    let hdd = from.iter().any(|p| seek_penalty(p)) || seek_penalty(dest);
    let threads = if hdd { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()) };
    let next = AtomicU64::new(0);
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Prepared, String>>(threads * 2); // bounded: memory stays small
    let written: Result<(), String> = std::thread::scope(|s| {
        for _ in 0..threads {
            let tx = tx.clone();
            let (small, next) = (&small, &next);
            s.spawn(move || {
                while let Some(e) = small.get(next.fetch_add(1, Relaxed) as usize) {
                    let r = zipx::prepare(zip_name(&e.1), &e.0).map_err(|x| format!("{}: {x}", e.0.display()));
                    if tx.send(r).is_err() {
                        break; // the writer gave up
                    }
                }
            });
        }
        drop(tx);
        for r in rx {
            if p.halted() {
                return Err(cancelled().to_string());
            }
            let f = r?;
            let n = f.uncompressed_size();
            w.add_prepared(f).map_err(|e| e.to_string())?;
            p.bytes.fetch_add(n, Relaxed);
            p.files.fetch_add(1, Relaxed);
        }
        Ok(())
    });
    written?;
    for (src, rel, ..) in entries.iter().filter(|e| e.2.is_some_and(|s| s > PAR_MAX)) {
        w.add_stream(zip_name(rel), src, |n| { p.bytes.fetch_add(n, Relaxed); !p.halted() }).map_err(|e| err(&e, src))?;
        p.files.fetch_add(1, Relaxed);
    }
    w.finish().map_err(|e| err(&e, dest))?;
    Ok(())
}

pub fn is_archive(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("7z"))
}

/// Unpacks each archive into a new folder named after it, next to it.
pub fn extract(h: isize, archives: Vec<PathBuf>, dir: PathBuf) -> bool {
    let noun = archives.iter().map(|a| super::label(a)).collect::<Vec<_>>().join(", ");
    let what = tf!("Распаковка {}", "Extracting {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", noun);
    spawn(h, what, noun, Kind::Archive, move |p| {
        crate::undo::record_unsupported();
        extract_now(&archives, &dir, p)?;
        if p.cancelled() { Err(cancelled().to_string().into()) } else { Ok(()) }
    })
}

fn extract_now(archives: &[PathBuf], dir: &Path, p: &Progress) -> Result<(), String> {
    p.total_files.store(archives.len() as u64, Relaxed);
    for a in archives {
        let stem = a.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        // the folder is made here, with create_dir (a name that got taken meanwhile moves on to "name (2)"), so a cancel below removes a folder this job made
        let out = create_free_dir(&dir.join(&stem)).map_err(|e| format!("{}: {e}", a.display()))?;
        let r = extract_with(a, &out, p);
        if r.is_err() && p.cancelled() {
            let _ = fs::remove_dir_all(&out);
            return Ok(());
        }
        r.map_err(|e| format!("{}: {e}", a.display()))?;
        p.files.fetch_add(1, Relaxed);
    }
    Ok(())
}

/// Takes the given things out of an archive that is browsed like a folder into a new folder `want` ("name (2)" if taken), as a job:
/// its end, with any error, reaches the window like any other job's.
pub fn extract_selected(h: isize, archive: PathBuf, names: Vec<String>, want: PathBuf) -> bool {
    let noun = super::label(&archive);
    let what = tf!("Распаковка {}", "Extracting {}", ja: "{} を展開中", pt: "Extraindo {}", zh: "正在解压 {}", noun);
    spawn(h, what, noun, Kind::Whole, move |_| { crate::undo::record_unsupported(); Ok(extract_selected_now(&archive, &names, &want)?) })
}

fn extract_selected_now(archive: &Path, names: &[String], want: &Path) -> Result<(), String> {
    let out = create_free_dir(want).map_err(|e| format!("{}: {e}", want.display()))?;
    crate::zipx::extract_some(archive, names, &out).map_err(|e| {
        // an empty folder is of no use to anybody; one with something in it is the partial result, and the message says where it is
        let kept = if fs::remove_dir(&out).is_ok() { String::new() } else { format!("\nWhat was unpacked before the error is in {}", out.display()) };
        format!("{}: {e}{kept}", archive.display())
    })
}

/// An entry's data that stops when the job is cancelled.
struct Stoppable<'a>(&'a mut dyn std::io::Read, &'a Progress);

impl std::io::Read for Stoppable<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // not `Interrupted`: io::copy would just try again
        if self.1.halted() { return Err(std::io::Error::other("cancelled")); }
        self.0.read(buf)
    }
}

/// Entry names that would land outside `out` are refused (zip-slip).
#[cfg(test)]
fn extract_one(archive: &Path, out: &Path) -> Result<(), String> {
    extract_with(archive, out, &Progress::new(String::new(), false))
}

fn extract_with(archive: &Path, out: &Path, p: &Progress) -> Result<(), String> {
    let is7z = archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("7z"));
    if is7z {
        // the library's own writing truncates what is there, so a name an earlier entry took gets "(2)" first
        let mut files = HashSet::new();
        let r = sevenz_rust2::decompress_file_with_extract_fn(archive, out, |entry, data, path| {
            if p.halted() {
                return Ok(false);
            }
            let path = if entry.is_directory() { path.clone() } else { crate::zipx::beside_earlier(path.clone(), &mut files) };
            sevenz_rust2::default_entry_extract_fn(entry, &mut Stoppable(data, p), &path)
        });
        if p.cancelled() {
            return Err("cancelled".into());
        }
        return r.map_err(|e| e.to_string());
    }
    crate::zipx::extract(archive, out, |t| _ = p.total_bytes.fetch_add(t, Relaxed), |n| { p.bytes.fetch_add(n, Relaxed); !p.halted() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rx-jobs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// [`remove_moved`] of a job nobody stops: the sources that stayed.
    fn gone(entries: &[Entry], to: &Path) -> Vec<String> {
        let stayed = remove_moved(entries, to, &Progress::new(String::new(), false)).expect("nobody stopped it");
        stayed.into_iter().map(|(i, _)| entries[i].0.display().to_string()).collect()
    }

    fn tree(root: &Path) {
        fs::create_dir_all(root.join("src/a/b")).unwrap();
        fs::write(root.join("src/one.txt"), "hello").unwrap();
        fs::write(root.join("src/a/two.bin"), vec![7u8; 300_000]).unwrap();
        fs::write(root.join("src/a/b/empty"), "").unwrap();
    }

    #[test]
    fn names_with_reserved_characters_are_refused() {
        for bad in ["a\\b", "a/b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b", "a\tb", "a\u{1f}b"] {
            assert!(has_invalid_name_chars(bad), "{bad:?}");
        }
        assert!(!has_invalid_name_chars("a file (copy) [1].txt") && !has_invalid_name_chars("新建文档.txt") && !has_invalid_name_chars(""));
    }

    #[test]
    fn free_names() {
        let d = tmp("names");
        fs::write(d.join("x.txt"), "").unwrap();
        fs::create_dir(d.join("dir.v2")).unwrap();
        assert_eq!(free_name(&d, "x.txt", false), d.join("x (2).txt"));
        assert_eq!(free_name(&d, "y.txt", false), d.join("y.txt"));
        assert_eq!(free_name(&d, "dir.v2", true), d.join("dir.v2 (2)"));
        assert_eq!(free_name(&d, ".gitignore", false), d.join(".gitignore"));
        // a name Windows refuses (every stat fails with something other than "not found") ends after a bounded search, not never
        let t = std::time::Instant::now();
        let bad = free_name(&d, "a<b.txt", false);
        assert!(bad.starts_with(&d) && t.elapsed().as_secs() < 20, "{bad:?}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_taken_name_is_a_clash() {
        let (src, dst) = (tmp("clash-src"), tmp("clash-dst"));
        fs::write(src.join("a.txt"), "src").unwrap();
        fs::write(src.join("b.txt"), "b").unwrap();
        fs::create_dir(src.join("sub")).unwrap();
        assert!(!clashes(&[src.join("a.txt"), src.join("b.txt"), src.join("sub")], &dst), "an empty destination");
        fs::write(dst.join("A.TXT"), "dst").unwrap(); // names are compared the way NTFS does: case aside
        assert!(clashes(&[src.join("b.txt"), src.join("a.txt")], &dst));
        assert!(!clashes(&[src.join("b.txt")], &dst));
        fs::create_dir(dst.join("sub")).unwrap();
        assert!(clashes(&[src.join("sub")], &dst), "a folder of the same name");
        assert!(!clashes(&[src.join("b.txt"), src.join("sub")], &src), "a paste into the folder it came from is not a clash");
        assert!(clashes(&[dst.join("A.TXT")], &src), "another folder's file of a taken name is");
        let _ = (fs::remove_dir_all(&src), fs::remove_dir_all(&dst));
    }

    #[test]
    fn a_copy_in_its_own_folder_gets_a_free_name() {
        let d = tmp("in-place");
        fs::write(d.join("a.txt"), "x").unwrap();
        fs::create_dir(d.join("sub")).unwrap();
        let from = vec![d.join("a.txt"), d.join("sub")];
        assert!(!clashes(&from, &d));
        copy_now(&from, &d, false, &Progress::new(String::new(), false)).unwrap();
        assert_eq!(fs::read_to_string(d.join("a (2).txt")).unwrap(), "x");
        assert!(d.join("sub (2)").is_dir());
        let _ = fs::remove_dir_all(&d);
    }

    /// A selection from search results holds the same name twice: each source gets its own place (case aside, as NTFS compares).
    #[test]
    fn same_named_sources_stay_apart() {
        let d = tmp("samename");
        for s in ["x/sub", "y/sub", "dst", "back"] { fs::create_dir_all(d.join(s)).unwrap(); }
        fs::write(d.join("x/a.txt"), "first").unwrap();
        fs::write(d.join("y/a.txt"), "second").unwrap();
        fs::write(d.join("x/Photo.jpg"), "big").unwrap();
        fs::write(d.join("y/photo.jpg"), "small").unwrap();
        fs::write(d.join("x/sub/one.txt"), "one").unwrap();
        fs::write(d.join("y/sub/two.txt"), "two").unwrap();
        let from: Vec<PathBuf> = ["x/a.txt", "y/a.txt", "x/Photo.jpg", "y/photo.jpg", "x/sub", "y/sub"].iter().map(|p| d.join(p)).collect();
        let placed = copy_placed(&from, &d.join("dst"), false, &Progress::new(String::new(), false)).unwrap();
        let read = |p: &str| fs::read_to_string(d.join("dst").join(p)).unwrap();
        assert_eq!((read("a.txt"), read("a (2).txt")), ("first".into(), "second".into()));
        assert_eq!((read("Photo.jpg"), read("photo (2).jpg")), ("big".into(), "small".into()));
        assert!(d.join("dst/sub/one.txt").is_file() && d.join("dst/sub (2)/two.txt").is_file() && !d.join("dst/sub/two.txt").exists());
        let targets: std::collections::HashSet<String> = placed.iter().map(|p| p.1.to_string_lossy().to_lowercase()).collect();
        assert_eq!(targets.len(), from.len(), "the undo journal gets one place for each source");
        // and in an archive they are two entries, not one name twice
        zip_now(&from, &d.join("out.zip"), &Progress::new(String::new(), false)).unwrap();
        extract_one(&d.join("out.zip"), &d.join("back")).unwrap();
        assert_eq!(fs::read_to_string(d.join("back/a (2).txt")).unwrap(), "second");
        assert!(d.join("back/sub (2)/two.txt").is_file());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_folder_is_never_put_into_itself_however_it_is_spelled() {
        let d = tmp("intoself");
        let (src, sub, alias) = (d.join("src"), d.join("src").join("sub"), d.join("alias"));
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir(d.join("other")).unwrap();
        fs::write(src.join("keep.txt"), "safe").unwrap();
        assert!(winrust_common::system::tool("cmd").args(["/c", "mklink", "/J"]).arg(&alias).arg(&src).output().unwrap().status.success());
        let from = std::slice::from_ref(&src);
        assert!(!can_fast_copy(from, &d.join("SRC").join("Sub")), "another case");
        assert!(!can_fast_copy(from, &alias.join("sub")), "through a junction");
        assert!(!can_fast_copy(from, &fs::canonicalize(&sub).unwrap()), r"a \\?\ spelling");
        assert!(!can_fast_copy(std::slice::from_ref(&alias), &sub), "the source is the junction");
        assert!(can_fast_copy(from, &d.join("other")) && can_fast_copy(&[src.join("keep.txt")], &sub), "no folder into itself here");
        // the copier and the shell's operation refuse on their own, before anything is touched
        assert!(copy_now(from, &alias.join("sub"), true, &Progress::new(String::new(), false)).is_err());
        assert!(crate::sh::fileop(std::ptr::null_mut(), crate::sh::Op::Move, from, &alias.join("sub")).is_err());
        assert_eq!(fs::read_to_string(src.join("keep.txt")).unwrap(), "safe");
        assert_eq!(fs::read_dir(&sub).unwrap().count(), 0);
        let _ = fs::remove_dir(&alias);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_across_drives_keeps_read_only_and_hidden_marks_and_takes_read_only_items_away() {
        use std::os::windows::fs::MetadataExt;
        let d = tmp("marks");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let attrib = |f: &str, p: PathBuf| assert!(winrust_common::system::tool("attrib").arg(f).arg(p).status().unwrap().success());
        attrib("+r", d.join("src/one.txt"));
        attrib("+h", d.join("src/a"));
        attrib("+r", d.join("src/a/b"));
        attrib("+s", d.join("src/a/b"));
        copy_now(&[d.join("src")], &d.join("dst"), true, &Progress::new(String::new(), false)).unwrap();
        assert!(!d.join("src").exists(), "nothing is left behind");
        let marks = |p: &str| fs::metadata(d.join("dst").join(p)).unwrap().file_attributes() & 0x7;
        assert_eq!((marks("src/one.txt"), marks("src/a"), marks("src/a/b"), marks("src")), (0x1, 0x2, 0x5, 0));
        for p in ["dst/src/one.txt", "dst/src/a/b"] {
            attrib("-r", d.join(p));
        }
        attrib("-s", d.join("dst/src/a/b"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn copies_a_tree_and_moves_it() {
        let d = tmp("copy");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let p = Progress::new(String::new(), false);
        copy_now(&[d.join("src")], &d.join("dst"), false, &p).unwrap();
        assert_eq!(fs::read_to_string(d.join("dst/src/one.txt")).unwrap(), "hello");
        assert_eq!(fs::read(d.join("dst/src/a/two.bin")).unwrap().len(), 300_000);
        assert!(d.join("dst/src/a/b/empty").is_file());
        assert_eq!((p.files.load(Relaxed), p.total_files.load(Relaxed)), (3, 3));
        assert_eq!(p.bytes.load(Relaxed), p.total_bytes.load(Relaxed));
        // again: the existing name gets " (2)", and as a move the source goes away
        copy_now(&[d.join("src")], &d.join("dst"), true, &Progress::new(String::new(), false)).unwrap();
        assert!(d.join("dst/src (2)/a/two.bin").is_file() && !d.join("src").exists());
        assert!(!can_fast_copy(&[d.join("dst")], &d.join("dst/src")), "into itself");
        let _ = fs::remove_dir_all(&d);
    }

    fn files_in(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed().as_secs() < 20, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Opened so that nobody else may read it: a copy of it fails as one of a program's locked file does.
    fn lock(p: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).write(true).share_mode(0).open(p).unwrap()
    }

    #[test]
    fn a_pause_inside_a_big_file_leaves_nothing_under_its_name_until_it_is_whole() {
        let d = tmp("pause");
        let (src, dst) = (d.join("big.bin"), d.join("out"));
        fs::create_dir(&dst).unwrap();
        fs::write(&src, vec![3u8; 8 << 20]).unwrap();
        for cancel in [false, true] {
            let p = Progress::new(String::new(), false);
            p.paused.store(true, Relaxed);
            std::thread::scope(|s| {
                let copy = s.spawn(|| copy_file(&src, &dst.join("big.bin"), 8 << 20, false, &p));
                until("the copy began", || !files_in(&dst).is_empty());
                std::thread::sleep(std::time::Duration::from_millis(200));
                assert!(!copy.is_finished(), "it is held");
                let there = files_in(&dst);
                assert!(there.len() == 1 && there[0].starts_with("big.bin.") && there[0].ends_with(".partial"), "the half says that it is one: {there:?}");
                if cancel { p.cancel.store(true, Relaxed) } else { p.paused.store(false, Relaxed) }
                assert_eq!(copy.join().unwrap().is_ok(), !cancel);
            });
            if cancel {
                assert!(files_in(&dst).is_empty(), "a cancel takes the half away, and ends the pause by itself");
                assert_eq!(p.bytes.load(Relaxed), 0, "what did not arrive is not counted");
            } else {
                assert_eq!(files_in(&dst), ["big.bin"]);
                assert_eq!(fs::read(dst.join("big.bin")).unwrap(), vec![3u8; 8 << 20]);
                fs::remove_file(dst.join("big.bin")).unwrap();
            }
        }
        // a small file is copied to its end: a pause waits for it, not in it
        let p = Progress::new(String::new(), false);
        p.paused.store(true, Relaxed);
        fs::write(d.join("small.txt"), "small").unwrap();
        copy_file(&d.join("small.txt"), &dst.join("small.txt"), 5, false, &p).unwrap();
        assert_eq!(fs::read_to_string(dst.join("small.txt")).unwrap(), "small");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_big_file_never_takes_the_place_of_another_and_its_other_name_fits_the_disk() {
        let d = tmp("bigtaken");
        let (src, dst) = (d.join("big.bin"), d.join("there.bin"));
        fs::write(&src, vec![3u8; 2 << 20]).unwrap();
        fs::write(&dst, "theirs").unwrap();
        assert!(copy_file(&src, &dst, 2 << 20, false, &Progress::new(String::new(), false)).is_err());
        assert_eq!((files_in(&d), fs::read_to_string(&dst).unwrap()), (vec!["big.bin".to_string(), "there.bin".to_string()], "theirs".to_string()));
        // a name that took the place while the file was being copied
        let part = d.join("x.partial");
        fs::write(&part, "whole").unwrap();
        assert!(settle(&part, &dst, &Progress::new(String::new(), false)).is_err() && fs::read_to_string(&dst).unwrap() == "theirs");
        // the longest name there is, in letters of one and of two units
        for long in ["n".repeat(255), "\u{1F600}".repeat(127), "\u{8A9E}".repeat(200)] {
            let part = partial_name(&d.join(&long));
            assert!(part.file_name().unwrap().len() <= 100, "a share that takes 143 bytes takes it too");
            assert_ne!(part, partial_name(&d.join(&long)), "one of its own each time");
            fs::copy(&src, d.join(&long)).unwrap();
            copy_file(&d.join(&long), &d.join("to").with_file_name(format!("m{}", long.chars().skip(1).collect::<String>())), 2 << 20, false, &Progress::new(String::new(), false)).unwrap();
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_whole_file_that_is_held_for_seconds_still_gets_its_name_and_a_stopped_job_does_not_wait() {
        let d = tmp("held");
        let (part, dst) = (d.join("x.partial"), d.join("x.bin"));
        fs::write(&part, "whole").unwrap();
        let held = lock(&part);
        let p = Progress::new(String::new(), false);
        p.cancel.store(true, Relaxed);
        let t = Instant::now();
        assert!(settle(&part, &dst, &p).is_err() && t.elapsed().as_secs() < 2);
        std::thread::scope(|s| {
            s.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(2500));
                drop(held);
            });
            assert!(settle(&part, &dst, &Progress::new(String::new(), false)).is_ok());
        });
        assert_eq!(fs::read_to_string(&dst).unwrap(), "whole");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_counts_a_source_that_vanished_as_done_and_a_copy_says_it_is_gone() {
        let d = tmp("vanished");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        fs::create_dir(d.join("copies")).unwrap();
        let p = Progress::new(String::new(), false);
        let mut copy = Plan::scan(vec![d.join("src")], d.join("copies"), false, &p).ok().unwrap();
        let mut moved = Plan::scan(vec![d.join("src")], d.join("dst"), true, &p).ok().unwrap();
        fs::remove_file(d.join("src/a/two.bin")).unwrap(); // somebody else's doing, after the scan
        assert_eq!(copy.run(&p).err().map(|f| f.files.len()), Some(1));
        let p = Progress::new(String::new(), false);
        assert!(moved.run(&p).is_ok());
        assert!(!d.join("src").exists());
        assert_eq!((p.files.load(Relaxed), p.bytes.load(Relaxed)), (3, p.total_bytes.load(Relaxed)));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn only_the_first_locked_files_are_told_with_who_holds_them() {
        let d = tmp("holders");
        fs::create_dir_all(d.join("src")).unwrap();
        fs::create_dir(d.join("dst")).unwrap();
        let held: Vec<_> = (0..12).map(|i| {
            let f = d.join(format!("src/{i}.txt"));
            fs::write(&f, "x").unwrap();
            lock(&f)
        }).collect();
        let p = Progress::new(String::new(), false);
        let mut plan = Plan::scan(vec![d.join("src")], d.join("dst"), false, &p).ok().unwrap();
        let files = plan.run(&p).err().expect("all are locked").files;
        // "занят: X" names the program, "занят другой программой" does not (tests run in Russian)
        let named = files.iter().filter(|f| f.1.starts_with("занят:")).count();
        assert_eq!((files.len(), named), (12, HOLDERS as usize), "{files:?}");
        drop(held);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_paused_move_has_deleted_nothing_and_a_cancel_while_it_takes_the_sources_away_loses_nothing() {
        let d = tmp("pausemove");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let p = Progress::new(String::new(), false);
        let mut plan = Plan::scan(vec![d.join("src")], d.join("dst"), true, &p).ok().unwrap();
        p.paused.store(true, Relaxed);
        std::thread::scope(|s| {
            let job = s.spawn(|| plan.run(&p).err().map(|f| f.note));
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert!(!job.is_finished() && d.join("src/one.txt").is_file() && d.join("src/a/two.bin").is_file(), "held, and the source is whole");
            p.cancel.store(true, Relaxed);
            assert_eq!(job.join().unwrap().as_deref(), Some(cancelled()));
        });
        assert!(d.join("src/one.txt").is_file() && d.join("src/a/two.bin").is_file() && d.join("src/a/b/empty").is_file());
        // every copy is there and the sources are being deleted when the cancel comes: what is not deleted yet stays, all of it is somewhere
        copy_now(&[d.join("src")], &d.join("dst"), false, &Progress::new(String::new(), false)).unwrap();
        let mut entries = vec![];
        let top = files_in(&d.join("dst")).pop().unwrap();
        walk(&d.join("src"), PathBuf::from(&top), &mut entries).unwrap();
        assert!(remove_moved(&entries, &d.join("dst"), &p).is_none() && d.join("src/one.txt").is_file());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_retry_of_a_move_copies_only_what_failed_and_deletes_the_source_only_then() {
        let d = tmp("retry");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let p = Progress::new(String::new(), false);
        let mut plan = Plan::scan(vec![d.join("src")], d.join("dst"), true, &p).ok().unwrap();
        let held = lock(&d.join("src/one.txt"));
        let f = plan.run(&p).err().expect("one file is locked");
        assert_eq!(f.files.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), [r"src\one.txt"], "the file, as the user knows it");
        assert!(f.files[0].1.starts_with("занят"), "{}", f.files[0].1);
        assert!(!f.note.is_empty() && plan.left.len() == 1);
        assert_eq!((p.files.load(Relaxed), p.total_files.load(Relaxed), p.bytes.load(Relaxed)), (2, 3, 300_000), "only what arrived is counted");
        assert!(d.join("src/a/two.bin").is_file() && d.join("src/a/b/empty").is_file(), "the source is whole while a file is missing");
        assert!(!d.join("dst/src/one.txt").exists());
        // still locked: the same answer again, nothing else is touched
        fs::write(d.join("dst/src/a/two.bin"), vec![9u8; 300_000]).unwrap(); // a mark: it must not be copied again
        assert!(plan.run(&Progress::new(String::new(), false)).is_err() && d.join("src/a/two.bin").is_file());
        // let go, and longer than it was: the rest arrives as it is now, and the sources go
        drop(held);
        fs::write(d.join("src/one.txt"), "hello again").unwrap();
        plan.look_again();
        let p = Progress::new(String::new(), false);
        assert!(plan.run(&p).is_ok());
        assert_eq!(fs::read_to_string(d.join("dst/src/one.txt")).unwrap(), "hello again");
        assert_eq!(fs::read(d.join("dst/src/a/two.bin")).unwrap()[0], 9, "what had arrived was left alone");
        assert!(!d.join("src").exists() && !d.join("dst/src (2)").exists());
        assert_eq!(p.bytes.load(Relaxed), p.total_bytes.load(Relaxed));
        let _ = fs::remove_dir_all(&d);
    }

    /// What arrived the first time and was changed since: its source is the only copy of the new words, and a retry does not delete it.
    #[test]
    fn a_retry_of_a_move_keeps_a_source_that_was_changed_after_its_copy() {
        let d = tmp("retrykeep");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let p = Progress::new(String::new(), false);
        let mut plan = Plan::scan(vec![d.join("src")], d.join("dst"), true, &p).ok().unwrap();
        let held = lock(&d.join("src/one.txt"));
        assert!(plan.run(&p).is_err());
        drop(held);
        fs::write(d.join("src/a/two.bin"), "new words").unwrap();
        plan.look_again();
        let f = plan.run(&Progress::new(String::new(), false)).err().expect("not all of the source went");
        assert!(f.files.iter().any(|x| x.0.ends_with("two.bin")), "it says what stayed");
        assert_eq!(fs::read_to_string(d.join("src/a/two.bin")).unwrap(), "new words");
        assert!(!d.join("src/one.txt").exists() && d.join("dst/src/one.txt").is_file());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_job_is_tried_again_by_its_number_once() {
        let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let d = tmp("again");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let idle = || until("the job ended", || !busy());
        let held = lock(&d.join("src/one.txt"));
        assert!(copy(0, vec![d.join("src")], d.join("dst"), false));
        idle();
        let id = RETRIES.lock().unwrap().iter().find(|r| r.1.from == [d.join("src")]).expect("it can be tried again").0;
        assert!(d.join("dst/src/a/two.bin").is_file() && !d.join("dst/src/one.txt").exists());
        drop(held);
        crate::retry(0, id);
        idle();
        assert_eq!(fs::read_to_string(d.join("dst/src/one.txt")).unwrap(), "hello");
        assert!(d.join("src/one.txt").is_file() && take_retry(id).is_none());
        // while another job runs it waits for its turn like a paste
        let held = lock(&d.join("src/one.txt"));
        assert!(copy(0, vec![d.join("src")], d.join("dst"), false));
        idle();
        let id = RETRIES.lock().unwrap().iter().find(|r| r.1.from == [d.join("src")]).unwrap().0;
        drop(held);
        let other = hold(false);
        crate::retry(0, id);
        assert_eq!(crate::queue().iter().map(|w| w.to.clone()).collect::<Vec<_>>(), [d.join("dst")]);
        crate::drop_queued(crate::queue()[0].id);
        assert!(crate::queue().is_empty());
        drop(other);
        idle();
        assert!(!d.join("dst/src (2)/one.txt").exists(), "taken out of the queue: nothing of it happens");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_speed_is_of_the_last_seconds_and_stands_while_the_job_is_paused() {
        let mb = 1u64 << 20;
        let mut m = Meter::default();
        assert_eq!(m.rate(), 0, "nothing seen yet");
        let mut bytes = 0;
        let mut run = |m: &mut Meter, from: u64, to: u64, per_s: u64, paused: bool| {
            for t in (from..to).step_by(200) {
                m.look(t, bytes, paused);
                if !paused { bytes += per_s / 5; }
            }
        };
        run(&mut m, 5000, 5800, 100 * mb, false);
        assert_eq!(m.rate(), 0, "under a second says nothing");
        run(&mut m, 5800, 15_000, 100 * mb, false);
        assert!(m.rate().abs_diff(100 * mb) < mb, "{}", m.rate());
        // an hour of pause changes nothing
        run(&mut m, 15_000, 3_615_000, 0, true);
        assert!(m.rate().abs_diff(100 * mb) < mb);
        run(&mut m, 3_615_000, 3_617_000, 100 * mb, false);
        assert!(m.rate().abs_diff(100 * mb) < 12 * mb, "{}", m.rate());
        // the disk got slow: within the seconds it looks back over, not the average since the start
        run(&mut m, 3_617_000, 3_627_000, 10 * mb, false);
        assert!(m.rate().abs_diff(10 * mb) < mb, "{}", m.rate());
        // and stopped answering
        run(&mut m, 3_627_000, 3_637_000, 0, false);
        assert_eq!(m.rate(), 0);
        assert!(m.looks.len() < 20, "only the last looks are kept");
    }

    #[test]
    fn the_time_left_is_rounded_up_and_unknown_when_nothing_moves() {
        assert_eq!(time_left(1000, 0), None);
        assert_eq!((time_left(0, 10), time_left(1, 10), time_left(101, 10)), (Some(0), Some(1), Some(11)));
        assert_eq!(time_left(u64::MAX, 1), None, "a number of years says nothing");
        // a file that did not go through is no work that is left
        let p = Progress::new(String::new(), false);
        (p.total_bytes.store(1000, Relaxed), p.bytes.store(400, Relaxed), p.lost.store(500, Relaxed));
        for (ms, b) in [(0, 0), (1000, 200), (2000, 400)] { p.meter.lock().unwrap().look(ms, b, false); }
        let v = p.view();
        assert_eq!((v.rate, v.left, v.frac), (200, Some(1), Some(0.4)));
    }

    /// Review finding: a file of 256 MiB or more is copied with COPY_FILE_NO_BUFFERING, which older Windows refused for a size that is
    /// not a sector multiple. Measured on this machine (it writes 257 MB, so it is not run by default).
    #[test]
    #[ignore = "writes 257 MB"]
    fn a_big_file_of_an_odd_size_copies_unbuffered() {
        let d = tmp("bigodd");
        let size = BIG + 12_345; // not a multiple of any sector size
        let src = d.join("big.bin");
        let f = fs::File::create(&src).unwrap();
        f.set_len(size).unwrap();
        drop(f);
        let p = Progress::new(String::new(), false);
        copy_file(&src, &d.join("copy.bin"), size, true, &p).unwrap();
        assert_eq!(fs::metadata(d.join("copy.bin")).unwrap().len(), size);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_refused_unbuffered_copy_is_made_through_the_cache_and_never_removes_what_was_there() {
        let d = tmp("refused");
        let dst = d.join("big.bin");
        let p = Progress::new(String::new(), false);
        // the card: no unbuffered I/O, and it leaves a half file behind
        let card = |raw: bool| {
            if raw {
                fs::write(&dst, "half").unwrap();
                return Err(std::io::Error::from_raw_os_error(87));
            }
            assert!(!dst.exists(), "the half file is gone before the second attempt");
            fs::write(&dst, "whole")
        };
        with_cache_if_refused(&dst, true, &p, card).unwrap();
        assert_eq!(fs::read_to_string(&dst).unwrap(), "whole");
        // a file that was there: no second attempt, nothing removed
        let mut tries = 0;
        assert!(with_cache_if_refused(&dst, true, &p, |_| { tries += 1; Err(std::io::Error::from_raw_os_error(87)) }).is_err());
        assert_eq!((tries, fs::read_to_string(&dst).unwrap().as_str()), (1, "whole"));
        // and the real call onto it
        fs::write(d.join("src.bin"), "new").unwrap();
        assert!(copy_file(&d.join("src.bin"), &dst, BIG, true, &p).is_err());
        assert_eq!(fs::read_to_string(&dst).unwrap(), "whole");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_copy_stops_on_cancel_leaves_no_half_file_and_a_move_deletes_nothing() {
        let d = tmp("cancel");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        // cancelled before it starts: nothing is copied, nothing deleted, the answer is an error (so a cut stays on the clipboard)
        let p = Progress::new(String::new(), false);
        p.cancel.store(true, Relaxed);
        let r = copy_now(&[d.join("src")], &d.join("dst"), true, &p);
        assert_eq!(r, Err("Отменено".to_string()), "tests run in Russian");
        assert!(d.join("src/one.txt").is_file() && d.join("src/a/two.bin").is_file(), "the source is whole");
        assert!(!d.join("dst/src/one.txt").exists());
        // cancelled inside a file (the callback of CopyFileExW says stop): an error and no half-written target
        let (src, dst) = (d.join("big.bin"), d.join("big-copy.bin"));
        fs::write(&src, vec![3u8; 8 << 20]).unwrap();
        assert!(copy_file(&src, &dst, 8 << 20, false, &p).is_err());
        assert!(!dst.exists(), "Windows deletes the half-written file");
        // not cancelled: the same call works
        assert!(copy_file(&src, &dst, 8 << 20, false, &Progress::new(String::new(), false)).is_ok());
        let _ = fs::remove_dir_all(&d);
    }

    /// A tree whose paths pass MAX_PATH (260): std's own calls cope, CopyFileExW does not without the \\?\ form.
    #[test]
    fn copies_a_tree_deeper_than_max_path() {
        let d = tmp("long");
        let mut deep = d.join("src");
        for _ in 0..5 {
            deep.push("a-folder-name-that-is-rather-long-so-that-five-of-them-pass-the-limit");
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("file.txt"), "deep hello").unwrap();
        assert!(deep.join("file.txt").as_os_str().len() > 300, "the test needs a path past MAX_PATH");
        fs::create_dir(d.join("dst")).unwrap();
        let p = Progress::new(String::new(), false);
        copy_now(&[d.join("src")], &d.join("dst"), true, &p).unwrap(); // a move across drives: copy, then delete the source
        let back = deep.strip_prefix(&d).unwrap().to_path_buf();
        assert_eq!(fs::read_to_string(d.join("dst").join(back).join("file.txt")).unwrap(), "deep hello");
        assert!(!d.join("src").exists(), "the source went away");
        assert_eq!((p.files.load(Relaxed), p.total_files.load(Relaxed)), (1, 1));
        let _ = fs::remove_dir_all(&d);
    }

    /// Review finding: the archive name chosen before the job ran may be taken by then; packing must not truncate that file, and a failed
    /// pack must not delete it. The same for the folder an unpack makes and a cancelled unpack removes.
    #[test]
    fn a_pack_and_an_unpack_leave_a_name_that_got_taken_alone() {
        let d = tmp("taken");
        tree(&d);
        fs::write(d.join("out.zip"), "theirs").unwrap();
        // a pack that fails (the source is gone): its own half-made archive is removed, theirs stays
        assert!(zip_now(&[d.join("missing")], &d.join("out.zip"), &Progress::new(String::new(), false)).is_err());
        assert_eq!(fs::read_to_string(d.join("out.zip")).unwrap(), "theirs");
        assert!(!d.join("out (2).zip").exists(), "the failed pack's file is gone");
        // a pack that works goes to the next name
        zip_now(&[d.join("src")], &d.join("out.zip"), &Progress::new(String::new(), false)).unwrap();
        assert_eq!(fs::read_to_string(d.join("out.zip")).unwrap(), "theirs");
        assert!(fs::metadata(d.join("out (2).zip")).unwrap().len() > 100);
        // a cancelled unpack removes the folder it made, not the folder that took its name meanwhile
        fs::copy(d.join("out (2).zip"), d.join("pack.zip")).unwrap();
        fs::create_dir_all(d.join("pack")).unwrap();
        fs::write(d.join("pack/keep.txt"), "theirs").unwrap();
        let p = Progress::new(String::new(), false);
        p.cancel.store(true, Relaxed);
        extract_now(&[d.join("pack.zip")], &d, &p).unwrap(); // a cancel is not an error
        assert_eq!(fs::read_to_string(d.join("pack/keep.txt")).unwrap(), "theirs");
        assert!(!d.join("pack (2)").exists(), "the folder it made is gone");
        let _ = fs::remove_dir_all(&d);
    }

    /// Review finding: a move across drives deleted whole source folders, and with them files made there after the scan.
    #[test]
    fn a_move_deletes_only_what_it_scanned_and_copied() {
        let d = tmp("late");
        tree(&d);
        let mut entries = vec![];
        walk(&d.join("src"), PathBuf::from("src"), &mut entries).unwrap();
        fs::create_dir(d.join("dst")).unwrap();
        copy_now(&[d.join("src")], &d.join("dst"), false, &Progress::new(String::new(), false)).unwrap();
        fs::write(d.join("src/a/late.txt"), "made after the scan").unwrap();
        fs::write(d.join("src/one.txt"), "hello, and more than it was").unwrap(); // grew after the scan
        let stayed = gone(&entries, &d.join("dst"));
        assert_eq!(fs::read_to_string(d.join("src/a/late.txt")).unwrap(), "made after the scan");
        assert_eq!(fs::read_to_string(d.join("src/one.txt")).unwrap(), "hello, and more than it was");
        assert!(!d.join("src/a/two.bin").exists() && !d.join("src/a/b").exists(), "what was copied is gone, an emptied folder too");
        assert!(d.join("src/a").is_dir(), "a folder with something left in it stays");
        assert!(stayed.iter().any(|s| s.contains("one.txt")) && stayed.iter().any(|s| s.contains("src")), "it says what stayed: {stayed:?}");
        // nothing new: everything goes, as before
        let d2 = tmp("late2");
        tree(&d2);
        let mut e2 = vec![];
        walk(&d2.join("src"), PathBuf::from("src"), &mut e2).unwrap();
        fs::create_dir(d2.join("dst")).unwrap();
        copy_now(&[d2.join("src")], &d2.join("dst"), false, &Progress::new(String::new(), false)).unwrap();
        assert!(gone(&e2, &d2.join("dst")).is_empty() && !d2.join("src").exists());
        let _ = fs::remove_dir_all(&d);
        let _ = fs::remove_dir_all(&d2);
    }

    #[test]
    fn a_source_rewritten_at_the_same_size_after_it_was_copied_is_kept() {
        let d = tmp("rewritten");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let mut entries = vec![];
        walk(&d.join("src"), PathBuf::from("src"), &mut entries).unwrap();
        copy_now(&[d.join("src")], &d.join("dst"), false, &Progress::new(String::new(), false)).unwrap();
        fs::write(d.join("src/one.txt"), "HELLO").unwrap(); // the same five bytes, new content
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        fs::File::options().write(true).open(d.join("src/one.txt")).unwrap().set_modified(later).unwrap();
        fs::remove_file(d.join("dst/src/a/two.bin")).unwrap(); // and a copy that is gone again
        let stayed = gone(&entries, &d.join("dst"));
        assert_eq!(fs::read_to_string(d.join("src/one.txt")).unwrap(), "HELLO");
        assert!(d.join("src/a/two.bin").is_file(), "no copy, no delete");
        assert!(!d.join("src/a/b/empty").exists(), "what did arrive is moved");
        assert!(stayed.iter().any(|s| s.contains("one.txt")) && stayed.iter().any(|s| s.contains("two.bin")), "{stayed:?}");
        let _ = fs::remove_dir_all(&d);
    }

    /// Review finding: unpacking a few things from a browsed archive ran on a bare thread and its error was dropped.
    #[test]
    fn unpacking_selected_items_reports_its_error_and_names_the_partial_folder() {
        let d = tmp("some");
        tree(&d);
        let z = d.join("t.zip");
        zip_now(&[d.join("src")], &z, &Progress::new(String::new(), false)).unwrap();
        extract_selected_now(&z, &["src/one.txt".to_string()], &d.join("t")).unwrap();
        assert_eq!(fs::read_to_string(d.join("t/one.txt")).unwrap(), "hello");
        // a damaged archive: an error comes back, and the folder that was made is not left empty
        fs::write(d.join("bad.zip"), b"not an archive at all").unwrap();
        let e = extract_selected_now(&d.join("bad.zip"), &["x".to_string()], &d.join("bad")).unwrap_err();
        assert!(e.contains("bad.zip") && !d.join("bad").exists(), "{e}");
        // an entry that fails after something was unpacked: the error says where the partial result is
        let mut bytes = fs::read(&z).unwrap();
        let at = bytes.windows(4).rposition(|w| w == [0x50, 0x4b, 0x01, 0x02]).unwrap(); // the last central directory entry
        bytes[at + 16] ^= 0xff; // its checksum
        fs::write(d.join("half.zip"), &bytes).unwrap();
        let e = extract_selected_now(&d.join("half.zip"), &["src".to_string()], &d.join("half")).unwrap_err();
        assert!(d.join("half").is_dir() && e.contains("is in"), "{e}");
        let _ = fs::remove_dir_all(&d);
    }

    /// By hand, on real disks: `RX_BENCH_SRC` and `RX_BENCH_DST` are scratch folders (made and removed here), then
    /// `cargo test -p rust-explorer --release bench_copy -- --ignored --nocapture`. One 1 GiB file and 1000 of 64 KiB, the source
    /// pushed out of the cache first and the copy flushed to the disk inside the time.
    #[test]
    #[ignore = "writes 1 GiB into the folders named by RX_BENCH_SRC and RX_BENCH_DST"]
    fn bench_copy() {
        use std::{io::Write, os::windows::fs::OpenOptionsExt};
        let (Some(src), Some(dst)) = (std::env::var_os("RX_BENCH_SRC").map(PathBuf::from), std::env::var_os("RX_BENCH_DST").map(PathBuf::from)) else { return };
        assert!(!src.exists() && !dst.exists(), "scratch folders only");
        fs::create_dir_all(src.join("small")).unwrap();
        fs::create_dir_all(&dst).unwrap();
        let block: Vec<u8> = (0..1 << 20).map(|i: u32| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        let mut big = fs::File::create(src.join("big.bin")).unwrap();
        for _ in 0..1024 { big.write_all(&block).unwrap(); }
        big.sync_all().unwrap();
        drop(big);
        for i in 0..1000 { fs::write(src.join(format!("small/{i}")), &block[..64 << 10]).unwrap(); }
        let mut files = vec![];
        walk(&src, PathBuf::from("src"), &mut files).unwrap();
        let mut times = vec![];
        for round in 0..3 {
            for f in files.iter().filter(|e| e.2.is_some()) {
                drop(fs::OpenOptions::new().read(true).custom_flags(0x2000_0000).open(&f.0)); // FILE_FLAG_NO_BUFFERING: drops its cache
            }
            let to = dst.join(round.to_string());
            fs::create_dir(&to).unwrap();
            let t = Instant::now();
            copy_now(std::slice::from_ref(&src), &to, false, &Progress::new(String::new(), false)).unwrap();
            let mut made = vec![];
            walk(&to, PathBuf::new(), &mut made).unwrap();
            for f in made.iter().filter(|e| e.2.is_some()) {
                fs::OpenOptions::new().write(true).open(&f.0).unwrap().sync_all().unwrap();
            }
            times.push(t.elapsed().as_secs_f64());
            fs::remove_dir_all(&to).unwrap();
        }
        let mb = files.iter().filter_map(|e| e.2).sum::<u64>() as f64 / 1e6;
        println!("BENCH {} -> {}: {times:.1?} s, {:.0} MB/s median", src.display(), dst.display(), { let mut s = times.clone(); s.sort_by(f64::total_cmp); mb / s[1] });
        let _ = (fs::remove_dir_all(&src), fs::remove_dir_all(&dst));
    }

    #[test]
    fn zip_round_trip() {
        let d = tmp("zip");
        tree(&d);
        let z = d.join("out.zip");
        zip_now(&[d.join("src")], &z, &Progress::new(String::new(), false)).unwrap();
        extract_one(&z, &d.join("back")).unwrap();
        assert_eq!(fs::read_to_string(d.join("back/src/one.txt")).unwrap(), "hello");
        assert_eq!(fs::read(d.join("back/src/a/two.bin")).unwrap(), vec![7u8; 300_000]);
        assert!(d.join("back/src/a/b/empty").is_file());
        assert!(extract_one(&d.join("src/one.txt"), &d.join("bad")).is_err(), "not an archive");
        let _ = fs::remove_dir_all(&d);
    }

    /// Our ZIP against an independent implementation, both ways, and against Windows' own tar.
    #[test]
    fn zip_agrees_with_other_implementations() {
        use std::io::{Read, Write};
        let d = tmp("xzip");
        tree(&d);
        let z = d.join("ours.zip");
        zip_now(&[d.join("src")], &z, &Progress::new(String::new(), false)).unwrap();
        let mut a = zip::ZipArchive::new(fs::File::open(&z).unwrap()).unwrap();
        let mut two = vec![];
        a.by_name("src/a/two.bin").unwrap().read_to_end(&mut two).unwrap(); // the crate checks the CRC itself
        assert_eq!(two, vec![7u8; 300_000]);
        assert!(a.by_name("src/a/b/").is_ok() && a.by_name("src/one.txt").is_ok());
        let t = winrust_common::system::tool("tar").arg("-xf").arg(&z).arg("-C").arg(&d).current_dir(&d).status();
        if let Ok(t) = t {
            assert!(t.success(), "tar could not read our zip");
            assert_eq!(fs::read(d.join("src/a/two.bin")).unwrap().len(), 300_000);
        }
        // theirs, with deflate and with stored entries
        let theirs = d.join("theirs.zip");
        let mut w = zip::ZipWriter::new(fs::File::create(&theirs).unwrap());
        let (def, sto) = (zip::write::SimpleFileOptions::default(), zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored));
        w.start_file("a/x.txt", def).unwrap();
        w.write_all(&b"hello hello hello ".repeat(5000)).unwrap();
        w.start_file("raw.bin", sto).unwrap();
        w.write_all(&[1, 2, 3]).unwrap();
        w.add_directory("empty/", def).unwrap();
        w.finish().unwrap();
        extract_one(&theirs, &d.join("theirs")).unwrap();
        assert_eq!(fs::read(d.join("theirs/a/x.txt")).unwrap().len(), 90_000);
        assert_eq!(fs::read(d.join("theirs/raw.bin")).unwrap(), [1, 2, 3]);
        assert!(d.join("theirs/empty").is_dir());
        let _ = fs::remove_dir_all(&d);
    }

    /// An archive from a case-sensitive system holds a.txt and A.txt: both arrive, neither on top of the other. And a cancel stops.
    #[test]
    fn archive_entries_that_differ_only_in_case_both_arrive() {
        let d = tmp("casearc");
        let mut z = crate::zipx::Writer::new(fs::File::create(d.join("t.zip")).unwrap());
        fs::write(d.join("one"), "first").unwrap();
        fs::write(d.join("two"), "second").unwrap();
        z.add_prepared(crate::zipx::prepare("dir/a.txt".into(), &d.join("one")).unwrap()).unwrap();
        z.add_prepared(crate::zipx::prepare("DIR/A.txt".into(), &d.join("two")).unwrap()).unwrap();
        z.finish().unwrap();
        let mut z = sevenz_rust2::ArchiveWriter::create(d.join("t.7z")).unwrap();
        for (name, data) in [("dir/a.txt", "first"), ("DIR/A.txt", "second")] {
            z.push_archive_entry(sevenz_rust2::ArchiveEntry::new_file(name), Some(data.as_bytes())).unwrap();
        }
        z.finish().unwrap();
        for a in ["t.zip", "t.7z"] {
            let out = d.join(format!("out-{a}"));
            extract_one(&d.join(a), &out).unwrap();
            let read = |n: &str| fs::read_to_string(out.join("dir").join(n)).unwrap();
            assert_eq!((read("a.txt"), read("A (2).txt")), ("first".into(), "second".into()), "{a}");
            let p = Progress::new(String::new(), false);
            p.cancel.store(true, Relaxed);
            extract_now(&[d.join(a)], &d, &p).unwrap(); // a cancel is not an error
            assert!(!d.join("t").exists(), "{a}: nothing is left of a cancelled unpack");
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unpacks_7z() {
        let d = tmp("7z");
        tree(&d);
        let a = d.join("t.7z");
        sevenz_rust2::compress_to_path(d.join("src"), &a).unwrap();
        extract_one(&a, &d.join("back")).unwrap();
        let found: Vec<PathBuf> = {
            let mut v = vec![];
            walk(&d.join("back"), PathBuf::new(), &mut v).unwrap();
            v.into_iter().filter(|e| e.2.is_some()).map(|e| e.1).collect()
        };
        assert_eq!(found.len(), 3, "{found:?}");
        let two = found.iter().find(|p| p.ends_with("two.bin")).unwrap();
        assert_eq!(fs::read(d.join("back").join(two)).unwrap(), vec![7u8; 300_000]);
        let _ = fs::remove_dir_all(&d);
    }

    /// By hand, on real data: `set RX_LIVE=<folder>` then `cargo test -p rust-explorer --release live_zip -- --ignored --nocapture`.
    /// Packs the folder with our engine, unpacks it with Windows' tar, PowerShell's Expand-Archive and our own, and compares every file.
    #[test]
    #[ignore]
    fn live_zip() {
        let Some(src) = std::env::var_os("RX_LIVE").map(PathBuf::from) else { return };
        let d = tmp("live");
        let z = d.join("live.zip");
        let t = Instant::now();
        zip_now(std::slice::from_ref(&src), &z, &Progress::new(String::new(), false)).unwrap();
        let mut files = vec![];
        walk(&src, PathBuf::new(), &mut files).unwrap();
        let raw: u64 = files.iter().filter_map(|e| e.2).sum();
        println!("LIVE packed {} files, {} -> {} bytes in {:?}", files.iter().filter(|e| e.2.is_some()).count(), raw, fs::metadata(&z).unwrap().len(), t.elapsed());
        let name = src.file_name().unwrap();
        let (a, b, c) = (d.join("tar"), d.join("ps"), d.join("ours"));
        for o in [&a, &b] {
            fs::create_dir_all(o).unwrap();
        }
        let t = Instant::now();
        assert!(winrust_common::system::tool("tar").arg("-xf").arg(&z).arg("-C").arg(&a).status().unwrap().success());
        println!("LIVE tar unpacked in {:?}", t.elapsed());
        let t = Instant::now();
        let ps = winrust_common::system::tool("powershell").args(["-NoProfile", "-Command", &format!("Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force", z.display(), b.display())]).status().unwrap();
        println!("LIVE Expand-Archive {} in {:?}", ps.success(), t.elapsed());
        assert!(ps.success());
        let t = Instant::now();
        extract_one(&z, &c).unwrap();
        println!("LIVE ours unpacked in {:?}", t.elapsed());
        let mut bad = 0;
        for (path, rel, size, _) in &files {
            if size.is_none() {
                continue;
            }
            let want = fs::read(path).unwrap();
            for root in [&a, &b, &c] {
                let got = fs::read(root.join(name).join(rel.strip_prefix(name).unwrap_or(rel)));
                let got = got.or_else(|_| fs::read(root.join(rel)));
                if got.as_deref().ok() != Some(&want[..]) {
                    bad += 1;
                    println!("LIVE MISMATCH {} in {}", rel.display(), root.display());
                }
            }
        }
        println!("LIVE compared {} files x 3 unpackers, {bad} mismatches", files.iter().filter(|e| e.2.is_some()).count());
        let _ = fs::remove_dir_all(&d);
        assert_eq!(bad, 0);
    }

    #[test]
    fn write_probe_keeps_existing_files() {
        let d = tmp("probe");
        let mine = d.join(format!(".winrust-{}-0.tmp", std::process::id()));
        fs::write(&mine, "user data").unwrap();
        assert!(writable(&d));
        assert_eq!(fs::read_to_string(&mine).unwrap(), "user data", "a file with the probe's name is left alone");
        assert!(!writable(&d.join("missing")));
        let _ = fs::remove_dir_all(&d);
    }

    /// A move to another drive must not delete a folder link it did not copy (a junction needs no privilege to make).
    #[test]
    fn move_refuses_folder_links() {
        let d = tmp("links");
        tree(&d);
        fs::create_dir(d.join("dst")).unwrap();
        let made = winrust_common::system::tool("cmd").arg("/c").arg("mklink").arg("/J").arg(d.join("src/jn")).arg(d.join("dst")).output().is_ok_and(|o| o.status.success());
        if made {
            let e = copy_now(&[d.join("src")], &d.join("dst"), true, &Progress::new(String::new(), false)).unwrap_err();
            assert!(e.contains("jn") && d.join("src/one.txt").is_file() && !d.join("dst/src").exists(), "{e}");
            // a plain copy still goes on, without the link
            copy_now(&[d.join("src")], &d.join("dst"), false, &Progress::new(String::new(), false)).unwrap();
            assert!(d.join("dst/src/one.txt").is_file() && !d.join("dst/src/jn").exists());
            let _ = fs::remove_dir(d.join("src/jn")); // the junction itself, not what it points at
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn volumes_and_names() {
        assert!(same_volume(Path::new(r"C:\a"), Path::new(r"c:\b\c")));
        assert!(!same_volume(Path::new(r"C:\a"), Path::new(r"D:\a")));
        assert_eq!(zip_name(Path::new(r"a\b\c.txt")), "a/b/c.txt");
        assert!(is_archive(Path::new("x.ZIP")) && is_archive(Path::new("y.7z")) && !is_archive(Path::new("z.rar")));
    }

    #[test]
    fn one_file_at_a_time_on_a_spinning_or_a_shared_disk_and_many_only_between_two_ssds() {
        let (hdd, ssd0, ssd1, unknown) = ((Some(true), Some(1)), (Some(false), Some(0)), (Some(false), Some(2)), (None, None));
        assert_eq!((io_threads(hdd, ssd0), io_threads(ssd0, hdd), io_threads(unknown, hdd)), (1, 1, 1));
        assert_eq!(io_threads(ssd0, ssd0), 1);
        assert_eq!((io_threads(ssd0, unknown), io_threads(unknown, unknown), io_threads((Some(false), None), ssd0)), (2, 2, 2));
        assert!((3..=8).contains(&io_threads(ssd0, ssd1)));
    }

    #[test]
    fn a_drive_is_asked_about_once_for_its_letter_in_any_form_of_its_path_until_the_cache_is_cleared() {
        assert_eq!(drive_slot(Path::new(r"C:\Windows")), Some(2));
        assert_eq!(drive_slot(Path::new(r"d:\Games")), Some(3));
        assert_eq!(drive_slot(Path::new(r"\\?\E:\data")), Some(4), "the long form names a drive too");
        assert_eq!(drive_slot(Path::new("F:")), Some(5));
        assert_eq!(drive_slot(Path::new(r"\\server\share\file")), None);
        assert_eq!(drive_slot(Path::new(r"relative\path")), None);
        assert_eq!(drive_slot(Path::new("")), None);
        // Z: is a letter nothing else here asks about: a kept answer is given back without opening the volume
        SEEK_CACHE[25].store(2, Relaxed);
        assert!(seek_penalty(Path::new(r"Z:\Games")) && seek_penalty(Path::new(r"\\?\z:\x")));
        SEEK_CACHE[25].store(1, Relaxed);
        assert!(!seek_penalty(Path::new(r"Z:\Games")));
        clear_seek_cache();
        assert_eq!(SEEK_CACHE[25].load(Relaxed), 0);
    }

    #[test]
    fn native_same_volume_move_and_conflict_modes_work_without_shell() {
        let d = tmp("native-move-conflict");
        fs::create_dir_all(d.join("src/fold")).unwrap();
        fs::create_dir_all(d.join("dst/fold")).unwrap();
        fs::write(d.join("src/a.txt"), "new-a").unwrap();
        fs::write(d.join("dst/a.txt"), "old-a").unwrap();
        fs::write(d.join("src/fold/same.txt"), "new-same").unwrap();
        fs::write(d.join("src/fold/extra.txt"), "extra").unwrap();
        fs::write(d.join("dst/fold/same.txt"), "old-same").unwrap();

        // Copy with Skip: keeps existing files and copies only missing ones inside merged folder.
        let p = Progress::new(String::new(), false);
        let mut plan = Plan::scan_with(vec![d.join("src/a.txt"), d.join("src/fold")], d.join("dst"), false, Conflict::Skip, &p).ok().expect("scan skip");
        assert!(plan.run(&p).is_ok());
        assert_eq!(fs::read_to_string(d.join("dst/a.txt")).unwrap(), "old-a");
        assert_eq!(fs::read_to_string(d.join("dst/fold/same.txt")).unwrap(), "old-same");
        assert_eq!(fs::read_to_string(d.join("dst/fold/extra.txt")).unwrap(), "extra");

        // Same-volume move with Replace: atomically replaces clashing files and merges folder.
        let p = Progress::new(String::new(), false);
        assert!(move_same_volume(&[d.join("src/a.txt"), d.join("src/fold")], &d.join("dst"), Conflict::Replace, &p).is_ok());
        assert!(!d.join("src/a.txt").exists() && !d.join("src/fold").exists());
        assert_eq!(fs::read_to_string(d.join("dst/a.txt")).unwrap(), "new-a");
        assert_eq!(fs::read_to_string(d.join("dst/fold/same.txt")).unwrap(), "new-same");
        assert_eq!(fs::read_to_string(d.join("dst/fold/extra.txt")).unwrap(), "extra");

        // copy_one_sync copies to exact target and never overwrites.
        copy_one_sync(&d.join("dst/a.txt"), &d.join("exact.txt"), false).unwrap();
        assert_eq!(fs::read_to_string(d.join("exact.txt")).unwrap(), "new-a");
        assert!(copy_one_sync(&d.join("dst/a.txt"), &d.join("exact.txt"), false).is_err());

        let _ = fs::remove_dir_all(&d);
    }
}