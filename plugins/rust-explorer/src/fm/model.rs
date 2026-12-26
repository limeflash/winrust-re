//! The file manager's state, with no window and no drawing: tabs, the folder shown and its rows, the selection, the fields, the sidebar,
//! the preview, and what a click or a key does to them. [`super::draw`] paints it, [`super::app`] feeds it the window's events, and a
//! [`Backend`] does what touches the machine.
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use winrust_common::{t, tf};
use winrust_ui::{
    frame::{Cx, Id},
    gfx::{Picture, Rect},
    widgets::{
        field_model::TextField,
        list::Heading,
        list_model::{Col, Columns, ListState},
        scroll_model::Scroll,
    },
};

use super::{
    backend::{Backend, BinItem, Clock, Do, Facts, Flag, Found, JobEnd, JobView, NewType, Opts, Place, Places, Scope},
    look::{self, IconKind},
    text,
    thumbcache::Lru,
};
use crate::Row;

/// The order of the drive kinds in the This PC list's Type column: the disks of the machine first, then what is plugged in or shared.
fn kind_rank(k: look::DriveKind) -> u8 {
    match k {
        look::DriveKind::Ssd => 0,
        look::DriveKind::Hdd => 1,
        look::DriveKind::Usb => 2,
        look::DriveKind::Net => 3,
    }
}

/// How many bytes of pixels the window keeps of the pictures it was given (about 1,800 thumbnails of 96 pixels, or 190 of 256); the
/// pictures used longest ago go first.
const THUMB_BUDGET: usize = 48 << 20;

// ---------------------------------------------------------------------------------------------------------------------
// the items of the window (all of the app's own ids are 0 and up)

pub const ID_BACK: Id = 1;
pub const ID_FWD: Id = 2;
pub const ID_UP: Id = 3;
pub const ID_ADDR_PILL: Id = 4;
pub const ID_ADDR: Id = 5;
pub const ID_SEARCH: Id = 6; // and 7: its clear button
pub const ID_VIEW: Id = 8; // 8 list, 9 icons
pub const ID_PV: Id = 10;
pub const ID_MORE: Id = 11;
pub const ID_NEWTAB: Id = 12;
pub const ID_REFRESH: Id = 13;
pub const ID_TAB: Id = 20; // 20..60
pub const ID_TAB_X: Id = 60; // 60..100
pub const ID_CRUMB: Id = 100; // 100..140
pub const ID_SIDE: Id = 200; // the sidebar's scroll area; 201 its bar
pub const ID_SIDE_GRIP: Id = 202; // the grip on its right edge
pub const ID_PLACE: Id = 210; // 210..300
/// How many rows Quick access can have: the ids of ID_PLACE up to ID_PC.
pub const MAX_PLACES: usize = (ID_PC - ID_PLACE) as usize;
pub const ID_PC: Id = 300;
pub const ID_DRIVE: Id = 310; // 310..350
pub const ID_EJECT: Id = 350; // 350..390
/// The sidebar's "Map network drive…" row, under the drives: no place, it opens Windows' own dialog.
pub const ID_MAPDRIVE: Id = 394;
/// The Recycle Bin of the sidebar.
pub const ID_BIN: Id = 395;
/// The heading of the group "Pinned" of the sidebar: it folds the group.
pub const ID_PINS: Id = 396;
pub const ID_COLS: Id = 400; // 400..528: the header's titles and grips
pub const ID_JOB_CANCEL: Id = 530;
pub const ID_JOB_PAUSE: Id = 545;
/// More details and Fewer details: the panel of the job.
pub const ID_JOB_MORE: Id = 546;
pub const ID_JOB_RETRY: Id = 547;
pub const ID_JOB_CLOSE: Id = 548;
pub const ID_JOB_PANEL: Id = 549;
pub const ID_JOB_ERRS: Id = 550; // the files that did not go through; 551 its bar
pub const ID_JOB_QUEUE: Id = 552; // what waits; 553 its bar
pub const ID_JOB_DROP: Id = 560; // 560..900: the crosses of the queue's rows
/// "Unpin" at the right end of a pinned folder, one for each row of ID_PLACE.
pub const ID_UNPIN: Id = 900; // 900..990
pub const ID_PV_OPEN: Id = 531;
pub const ID_PV_MORE: Id = 532;
pub const ID_EMPTY_BTN: Id = 533;
pub const ID_REN: Id = 534;
pub const ID_CONTENT: Id = 536;
pub const ID_PV_BODY: Id = 537;
pub const ID_DEMO: Id = 540;
pub const ID_SCOPE: Id = 541; // 541..544: the chips over the results of a search
pub const ID_LIST: Id = 1000;

pub const MAX_TABS: usize = 40;

/// The window's menus (`Cx::menu` tags).
pub const TAG_FOLDER: u32 = 1;
pub const TAG_ITEM: u32 = 2;
pub const TAG_PLACE: u32 = 3;
/// The dialogs of the Recycle Bin: "Delete permanently?" and "Empty the Recycle Bin?" (the button 1 does it).
pub const TAG_BIN_PURGE: u32 = 4;
pub const TAG_BIN_EMPTY: u32 = 5;
/// The same "Delete permanently?" for files of a folder (Shift+Del).
pub const TAG_PURGE: u32 = 6;
/// "Stop and close?" while a job runs or pastes wait (the button 1 does it).
pub const TAG_CLOSE: u32 = 7;
/// Native conflict resolution dialog for Paste / Drop onto existing names.
pub const TAG_CONFLICT: u32 = 8;

/// A Paste or Drop paused on a name conflict, waiting for the user's choice in [`TAG_CONFLICT`].
#[derive(Clone, Debug)]
pub struct PendingTransfer {
    pub paths: Vec<PathBuf>,
    pub to: PathBuf,
    pub cut: bool,
    pub from_clip: bool,
    pub clashes: Vec<String>,
}

/// "This PC": the folder that lists the drives. It is no path on disk.
#[must_use]
pub fn pc_dir() -> PathBuf {
    PathBuf::from("::pc")
}

/// Whether `s` (an argument of the command line, or what was typed in the address box) is the address of This PC that Windows uses:
/// `shell:MyComputerFolder` or the class id of My Computer, with or without `shell:`.
#[must_use]
pub fn is_pc_address(s: &str) -> bool {
    let s = s.trim().trim_matches('"');
    ["shell:MyComputerFolder", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"].iter().any(|a| s.eq_ignore_ascii_case(a))
}

/// The Recycle Bin: a place of the window like This PC, no folder on disk. Its rows are the deleted items.
#[must_use]
pub fn bin_dir() -> PathBuf {
    PathBuf::from("::bin")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    List,
    Icons,
}

/// A date heading of "Group by date": it stands before row `before`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub before: usize,
    pub label: String,
    pub count: usize,
}

/// The rename box of a row.
pub struct Ren {
    pub name: String,
    pub field: TextField,
    /// How many times a bad name was refused (the box shakes).
    pub bad: u32,
}

/// A picture a worker made: pixels (premultiplied BGRA) and, once the window has drawn it, the Direct2D bitmap.
pub struct Thumb {
    /// A program's own icon: drawn as it is, without the frame of a photograph.
    pub icon: bool,
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    pub pic: Option<Picture>,
}

/// Where a tab was when it was left: the folder, how far down, what was picked.
#[derive(Clone)]
pub struct TabMem {
    pub dir: PathBuf,
    pub scroll: Scroll,
    pub sel: Vec<String>,
    pub cursor: Option<String>,
}

/// What the last frame knew of where things are: what a drop or a key needs.
#[derive(Default)]
pub struct Geo {
    pub tabs: Vec<Rect>,
    pub crumbs: Vec<(Id, Rect, PathBuf)>,
    pub places: Vec<(Rect, PathBuf)>,
    /// The place whose "Unpin" was in sight (it comes with the pointer or the focus): only that one can be pressed. A finger that taps
    /// the end of a row where no button shows opens the folder.
    pub unpin: Option<usize>,
    /// The rows in view: their rectangle and row number.
    pub rows: Vec<(Rect, usize)>,
    pub rows_per_page: usize,
    pub lines_per_page: usize,
    pub content: Rect,
    pub list: Rect,
    pub more: Rect,
    pub size: (f32, f32),
    /// The numbers of the pastes whose crosses are `ID_JOB_DROP` and up.
    pub queue: Vec<u64>,
}

impl Geo {
    /// Where row `i` was drawn (None when it is out of view).
    #[must_use]
    pub fn row_rect(&self, i: usize) -> Option<Rect> {
        self.rows.iter().find(|(_, k)| *k == i).map(|(r, _)| *r)
    }
}

/// The name of a file as the window shows it: a shortcut without its `.lnk`, as Explorer has it.
#[must_use]
pub fn display_name(name: &str, dir: bool) -> &str {
    match name.len().checked_sub(4).filter(|&cut| !dir && cut > 0 && name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".lnk")) {
        Some(cut) => &name[..cut],
        None => name,
    }
}

/// Where a drop would land.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropAt {
    /// A crumb, a place of the sidebar, a drive.
    Place(PathBuf),
    /// A folder row.
    Row(usize, PathBuf),
    /// A program's row (or a shortcut's): it is started with what is dropped.
    Program(usize, PathBuf),
    /// A tab: the folder it holds.
    Tab(usize, PathBuf),
    /// The folder shown.
    Here,
}

/// What a state of the design needs by hand after the window is up (`--render`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Hook {
    #[default]
    None,
    /// The menu of the picked row where the design puts it.
    ItemMenu,
    /// The folder's menu from "More".
    FolderMenu,
    /// Its "New" and "View" submenus by themselves (a render cannot hover).
    NewMenu,
    ViewMenu,
    /// The question "Empty the Recycle Bin?".
    EmptyAsk,
    /// The question of Shift+Del about the picked row.
    PurgeAsk,
    /// The menu of a standard folder of the sidebar (Documents).
    PlaceMenu,
    /// The toast of an app that "Choose an app" could not start.
    StartFailed,
    /// The question of closing the window while a copy runs.
    CloseAsk,
}

pub struct Fm {
    pub be: Arc<dyn Backend>,
    pub hwnd: isize,
    // where we are
    pub dir: PathBuf,
    pub tabs: Vec<PathBuf>,
    pub active: usize,
    /// What each tab looked like when it was left, one to a tab (short when nothing was left yet).
    pub tab_mem: Vec<Option<TabMem>>,
    /// A tab of the Recycle Bin shown before the bin was read: its place, put back when the items come.
    pub restore: Option<TabMem>,
    pub hist: Hist,
    // the listing
    pub rows: Vec<Row>,
    pub heads: Vec<Head>,
    /// "This PC": the drives, one per row of `rows`.
    pub drives: Vec<super::backend::DriveInfo>,
    /// The Recycle Bin: everything in it, and (one per row of `rows`) what the filter of the search box leaves, in the order of the
    /// header. Empty away from the bin.
    pub bin_all: Vec<BinItem>,
    pub bin: Vec<BinItem>,
    /// The number of the last reading of the bin asked for, and whether it is still awaited.
    pub bin_seq: u32,
    pub bin_wait: bool,
    /// What the search box asks of the bin (it filters, as typed): empty for all.
    pub bin_filter: String,
    /// The items a question of the bin is about (their `$I` files), or the files the question of Shift+Del is about.
    pub bin_ask: Vec<PathBuf>,
    /// A pending Paste/Drop awaiting the user's answer in `TAG_CONFLICT`.
    pub conflict_ask: Option<PendingTransfer>,
    pub list: ListState,
    pub cols: Columns,
    pub sort: (usize, bool),
    pub group: bool,
    pub folders_first: bool,
    pub hidden: bool,
    pub view: View,
    pub pv: bool,
    /// The results of this query are listed (None: a folder is).
    pub query: Option<String>,
    pub search_info: String,
    /// The number of the last search asked for, and whether its answer is still awaited.
    pub search_seq: u32,
    pub search_wait: bool,
    /// The chip the user picked over the results (None: none yet), and the one the results on screen are of.
    pub scope: Option<Scope>,
    pub looked: Option<Scope>,
    /// The registered file types of "New" (read by a worker when the window came up).
    pub new_types: Vec<NewType>,
    pub clock: Clock,
    pub era: u32,
    // fields
    pub addr: TextField,
    pub addr_edit: bool,
    pub addr_bad: bool,
    pub srch: TextField,
    pub ren: Option<Ren>,
    // the sidebar
    pub places: Places,
    pub side: Scroll,
    /// The group "Pinned" is folded to its heading (and the folder shown, when it is a pin).
    pub pins_folded: bool,
    /// The folder that was pinned last slides in: since when (0: no frame has shown it yet).
    pub pin_new: Option<(PathBuf, u64)>,
    // pictures
    pub thumbs: Lru<Thumb>,
    pub asked: HashSet<PathBuf>,
    // the preview
    pub facts: Option<(PathBuf, Facts)>,
    pub job: Option<JobView>,
    /// The panel with the job's details is open, and since when a panel is there (it slides in; 0: none is).
    pub job_open: bool,
    pub job_since: u64,
    /// The job that ended a moment ago, and until when the line says so.
    pub ended: Option<(JobEnd, u64)>,
    /// The jobs that failed and were not answered yet; the last one is on the screen.
    pub fails: Vec<JobEnd>,
    pub job_errs: Scroll,
    pub job_queue: Scroll,
    /// "Stop and close" was chosen: the window goes once the job has stopped.
    pub closing: bool,
    pub geo: Geo,
    pub title: String,
    pub title_sent: String,
    /// The pointer went down on this row and has not moved far enough to drag yet: (row, x, y).
    pub press: Option<(usize, f32, f32)>,
    pub dragging: bool,
    pub drop_hl: Option<DropAt>,
    pub fx_ctrl: std::cell::Cell<bool>,
    /// Shift was held over the last drag: it moves, whatever drive the files are going to (Ctrl wins).
    pub fx_shift: std::cell::Cell<bool>,
    pub fx_move: std::cell::Cell<bool>,
    /// The last drag is over a program: it takes a copy, whatever the keys say (nothing is moved by starting it).
    pub fx_run: std::cell::Cell<bool>,
    /// The last drag makes shortcuts (Alt).
    pub fx_link: std::cell::Cell<bool>,
    /// Alt, or Ctrl and Shift together, are held over the drag (`App::drag_keys`).
    pub link_keys: bool,
    /// F11: the window is full screen.
    pub full: bool,
    /// The step of the icons view's size (`zoom::TILES`), and the wheel notches Ctrl+wheel has not made a step of yet.
    pub tile: usize,
    pub zoom_rest: f32,
    /// The width the sidebar was dragged to (#777), and the grip is held.
    pub side_w: f32,
    pub side_grab: bool,
    /// A pin of Quick access that is held for dragging (#692): its place in the sidebar's list and where the pointer went down; the
    /// gap (the place before which it would land) while it is over the sidebar; and that it moved, so that the click is none.
    pub pin_press: Option<(usize, f32, f32)>,
    pub pin_gap: Option<usize>,
    pub pin_moved: bool,
    /// The files that are cut or copied (on the clipboard), to mark them in the rows (#681).
    pub clip: super::clipcue::ClipCue,
    /// A tab being dragged by the pointer: its index.
    pub tab_drag: Option<usize>,
    /// The tab in the hand is off the strip: let go there, it becomes a window of its own (or goes to the window under it).
    pub tab_out: bool,
    /// Where the pointer has it.
    pub tab_at: (f32, f32),
    /// Files are dragged over this tab (not the shown one) since this time (ms); `u64::MAX` once it was asked to open.
    pub tab_dwell: Option<(usize, u64)>,
    /// When the folder last changed (the rows come in over 260 ms), and whether the first frame of that has been seen.
    pub nav_at: u64,
    pub nav_fresh: bool,
    pub hook: Hook,
    /// The menu that is open names these (a row's menu while the bar is asked; the folder's).
    pub menu_paths: Vec<PathBuf>,
    /// Space was a key of the window (a quick look): the space the keyboard types after it is not a letter to jump to.
    pub skip_space: bool,
    /// A menu of the window is open (the last frame knew).
    pub menu_open: bool,
    /// The watcher said the folder changed while something was going on that a new listing would break (a rename, a drag, a menu).
    pub watch_pending: bool,
    /// The listing now being taken is the watcher's: what is known of the folders' sizes and of the pictures stays.
    pub quiet: bool,
    /// How the columns were set up last (0 folder, 1 This PC, 2 search hits): their widths are reset only when that changes.
    pub col_mode: u8,
    /// The file being started (a program, a document): a repeat of the click does not start it again, and the window says it is starting.
    pub launch: crate::gate::Gate,
    /// What it is called, for the status line.
    pub launch_name: String,
    /// The last frame showed "starting": one more is drawn when it stops.
    pub launch_shown: bool,
    /// The paths of the last two clicks of the left button on a row, the older first: a double click is two clicks on one file, which
    /// a listing taken between them may have changed under the same row number.
    pub click_paths: [Option<PathBuf>; 2],
}

impl Fm {
    #[must_use]
    pub fn new(be: Arc<dyn Backend>, dir: PathBuf) -> Self {
        let mut cols = Columns::new(vec![
            Col { title: String::new(), w: 0.0, min: 120.0, align_right: false },
            Col { title: String::new(), w: 152.0, min: 90.0, align_right: false },
            Col { title: String::new(), w: 128.0, min: 80.0, align_right: false },
            Col { title: String::new(), w: 84.0, min: 60.0, align_right: true },
        ]);
        cols.sort = Some((0, true));
        cols.flex = 0;
        let mut fm = Self {
            be,
            hwnd: 0,
            dir: dir.clone(),
            tabs: vec![dir],
            active: 0,
            tab_mem: Vec::new(),
            restore: None,
            hist: Hist::default(),
            rows: Vec::new(),
            heads: Vec::new(),
            drives: Vec::new(),
            bin_all: Vec::new(),
            bin: Vec::new(),
            bin_seq: 0,
            bin_wait: false,
            bin_filter: String::new(),
            bin_ask: Vec::new(),
            conflict_ask: None,
            list: ListState::default(),
            cols,
            sort: (0, true),
            group: false,
            folders_first: true,
            hidden: false,
            view: View::List,
            pv: true,
            query: None,
            search_info: String::new(),
            search_seq: 0,
            search_wait: false,
            scope: None,
            looked: None,
            new_types: Vec::new(),
            clock: Clock { now: 0, off: 0 },
            era: 0,
            addr: TextField::new(),
            addr_edit: false,
            addr_bad: false,
            srch: TextField::new(),
            ren: None,
            places: Places::default(),
            side: Scroll::default(),
            pins_folded: false,
            pin_new: None,
            thumbs: Lru::new(THUMB_BUDGET),
            asked: HashSet::new(),
            facts: None,
            job: None,
            job_open: false,
            job_since: 0,
            ended: None,
            fails: Vec::new(),
            job_errs: Scroll::default(),
            job_queue: Scroll::default(),
            closing: false,
            geo: Geo::default(),
            title: String::new(),
            title_sent: String::new(),
            press: None,
            dragging: false,
            drop_hl: None,
            fx_ctrl: std::cell::Cell::new(false),
            fx_shift: std::cell::Cell::new(false),
            fx_move: std::cell::Cell::new(false),
            fx_run: std::cell::Cell::new(false),
            fx_link: std::cell::Cell::new(false),
            link_keys: false,
            full: false,
            tile: super::zoom::DEFAULT,
            zoom_rest: 0.0,
            side_w: super::draw::SIDE_W,
            side_grab: false,
            pin_press: None,
            pin_gap: None,
            pin_moved: false,
            clip: super::clipcue::ClipCue::default(),
            tab_drag: None,
            tab_out: false,
            tab_at: (0.0, 0.0),
            tab_dwell: None,
            nav_at: 0,
            nav_fresh: false,
            hook: Hook::None,
            menu_paths: Vec::new(),
            skip_space: false,
            menu_open: false,
            watch_pending: false,
            quiet: false,
            col_mode: 9,
            launch: crate::gate::Gate::default(),
            launch_name: String::new(),
            launch_shown: false,
            click_paths: [None, None],
        };
        fm.set_titles();
        fm
    }

    // -----------------------------------------------------------------------------------------------------------------
    // what the window shows now

    #[must_use]
    pub fn at_pc(&self) -> bool {
        self.dir == pc_dir()
    }

    /// The Recycle Bin is shown.
    #[must_use]
    pub fn at_bin(&self) -> bool {
        self.dir == bin_dir()
    }

    /// Somewhere that is no folder on disk: no paths to open, copy, rename or ask the shell about.
    #[must_use]
    pub fn virtual_dir(&self) -> bool {
        self.at_pc() || self.at_bin()
    }

    #[must_use]
    pub fn searching(&self) -> bool {
        self.query.is_some()
    }

    /// Inside a `.zip`: read-only here.
    #[must_use]
    pub fn in_zip(&self) -> bool {
        !self.at_pc() && crate::zipx::split_zip(&self.dir).is_some()
    }

    #[must_use]
    pub fn opts(&self) -> Opts {
        Opts { col: self.sort.0, asc: self.sort.1, hidden: self.hidden, group: self.group && !self.searching(), folders_first: self.folders_first, icons: self.view == View::Icons }
    }

    #[must_use]
    pub fn row_path(&self, i: usize) -> PathBuf {
        self.rows.get(i).map_or_else(PathBuf::new, |r| self.dir.join(&r.name))
    }

    /// The paths of the selected rows, in order.
    #[must_use]
    pub fn sel_paths(&self) -> Vec<PathBuf> {
        self.list.sel.iter().filter(|&&i| i < self.rows.len()).map(|&i| self.row_path(i)).collect()
    }

    #[must_use]
    pub fn sel_names(&self) -> Vec<String> {
        self.list.sel.iter().filter_map(|&i| self.rows.get(i)).map(|r| r.name.clone()).collect()
    }

    /// The one selected row, if exactly one is.
    #[must_use]
    pub fn one(&self) -> Option<usize> {
        (self.list.sel.len() == 1).then(|| *self.list.sel.iter().next().unwrap_or(&0)).filter(|&i| i < self.rows.len())
    }

    /// The row the keys act on: the cursor's, or the only selected one.
    #[must_use]
    pub fn current(&self) -> Option<usize> {
        self.list.cursor.filter(|&i| i < self.rows.len()).or_else(|| self.one())
    }

    #[must_use]
    pub fn headings(&self) -> Vec<Heading> {
        self.heads.iter().map(|h| Heading { before: h.before }).collect()
    }

    /// What the tab or the window calls the folder.
    #[must_use]
    pub fn label_of(&self, dir: &Path) -> String {
        if *dir == pc_dir() {
            return t!("Этот компьютер", "This PC", ja: "PC", pt: "Este Computador", zh: "此电脑").into();
        }
        if *dir == bin_dir() {
            return t!("Корзина", "Recycle Bin", ja: "ごみ箱", pt: "Lixeira", zh: "回收站").into();
        }
        if let Some(d) = self.places.drives.iter().find(|d| d.root == dir) {
            return d.label.clone();
        }
        crate::label(dir)
    }

    #[must_use]
    pub fn icon_of_dir(&self, dir: &Path) -> IconKind {
        if *dir == pc_dir() {
            IconKind::Pc
        } else if *dir == bin_dir() {
            IconKind::Bin
        } else if let Some(d) = self.places.drives.iter().find(|d| d.root == dir) {
            IconKind::Drive(d.kind)
        } else if let Some(p) = self.places.quick.iter().find(|p| p.path == dir) {
            p.icon
        } else {
            IconKind::Folder(None)
        }
    }

    /// The name a row shows (a search hit has its whole path as its name: the file name is shown, the folder is the Location column).
    #[must_use]
    pub fn shown_name(&self, i: usize) -> String {
        let Some(r) = self.rows.get(i) else { return String::new() };
        if self.at_pc() {
            return self.drives.get(i).map_or_else(String::new, |d| d.label.clone());
        }
        if self.at_bin() {
            return self.bin.get(i).map_or_else(|| r.name.clone(), BinItem::name);
        }
        let name = if self.searching() { Path::new(&r.name).file_name().map_or_else(|| r.name.clone(), |n| n.to_string_lossy().into_owned()) } else { r.name.clone() };
        display_name(&name, r.dir).to_string()
    }

    // -----------------------------------------------------------------------------------------------------------------
    // the status line

    /// "7 folders, 3 files · 1 selected (26 KB)".
    #[must_use]
    pub fn status(&self) -> String {
        let n = self.rows.len();
        let mut s = if self.at_pc() {
            text::drives(n)
        } else if self.at_bin() {
            self.bin_status()
        } else if self.search_wait && n == 0 {
            t!("Поиск…", "Searching\u{2026}", ja: "検索しています…", pt: "Procurando\u{2026}", zh: "正在搜索…").into()
        } else if self.searching() {
            text::results(n)
        } else {
            let d = self.rows.iter().filter(|r| r.dir).count();
            match (d, n - d) {
                (0, 0) => t!("Пусто", "Empty", ja: "空", pt: "Vazio", zh: "空").into(),
                (d, 0) => text::folders(d),
                (0, f) => text::files(f),
                (d, f) => format!("{}, {}", text::folders(d), text::files(f)),
            }
        };
        let k = self.list.sel.len();
        if k > 0 && !self.at_pc() {
            // a folder in the bin has the size it was deleted with
            let bytes: u64 = self.list.sel.iter().filter_map(|&i| self.rows.get(i)).filter(|r| !r.dir || self.at_bin()).map(|r| r.size).sum();
            s += &format!("  \u{00B7}  {}", tf!("выбрано: {}", "{} selected", ja: "{} 個選択", pt: "{} selecionado(s)", zh: "已选择 {} 项", k));
            if bytes > 0 {
                s += &format!(" ({})", crate::size_text(bytes));
            }
        }
        s
    }

    fn set_titles(&mut self) {
        self.title = if let Some(q) = &self.query {
            tf!("поиск: {}", "search: {}", ja: "検索: {}", pt: "pesquisa: {}", zh: "搜索：{}", q)
        } else if self.virtual_dir() {
            self.label_of(&self.dir)
        } else {
            self.dir.to_string_lossy().into_owned()
        };
    }

    /// Hands the window its new title when it changed.
    pub fn settle(&mut self, cx: &mut Cx) {
        if self.title != self.title_sent {
            self.title_sent.clone_from(&self.title);
            cx.set_title(self.title.clone());
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // rows

    /// Takes a listing: the date headings are split off into `heads`.
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows.clear();
        self.heads.clear();
        for r in rows {
            if r.hdr {
                self.heads.push(Head { before: self.rows.len(), label: r.name.trim_start_matches('?').to_string(), count: 0 });
            } else {
                self.rows.push(r);
            }
        }
        let n = self.rows.len();
        for k in 0..self.heads.len() {
            let end = self.heads.get(k + 1).map_or(n, |h| h.before);
            self.heads[k].count = end - self.heads[k].before;
        }
        self.list.set_len(n);
        self.cols_for_mode();
    }

    /// The header's titles for what is listed: folders, drives, search hits.
    pub fn cols_for_mode(&mut self) {
        let pc = self.at_pc();
        let hits = self.searching();
        let bin = self.at_bin();
        let titles = [
            t!("Имя", "Name", ja: "名前", pt: "Nome", zh: "名称"),
            if pc {
                t!("Свободно", "Free space", ja: "空き容量", pt: "Espaço livre", zh: "可用空间")
            } else if bin {
                t!("Дата удаления", "Date deleted", ja: "削除日時", pt: "Data de exclusão", zh: "删除日期")
            } else {
                t!("Дата изменения", "Date modified", ja: "更新日時", pt: "Data de modificação", zh: "修改日期")
            },
            if hits {
                t!("Расположение", "Location", ja: "場所", pt: "Local", zh: "位置")
            } else if bin {
                t!("Исходное расположение", "Original location", ja: "元の場所", pt: "Local original", zh: "原位置")
            } else {
                t!("Тип", "Type", ja: "種類", pt: "Tipo", zh: "类型")
            },
            if pc { t!("Объём", "Total size", ja: "合計サイズ", pt: "Tamanho total", zh: "总大小") } else { t!("Размер", "Size", ja: "サイズ", pt: "Tamanho", zh: "大小") },
        ];
        for (c, title) in self.cols.cols.iter_mut().zip(titles) {
            c.title = title.into();
        }
        // the widths the user dragged stay while the listing is of the same kind
        let mode = u8::from(pc) + 2 * u8::from(hits) + 4 * u8::from(bin);
        if mode != self.col_mode {
            self.col_mode = mode;
            self.cols.cols[1].w = if pc { 220.0 } else { 152.0 };
            self.cols.cols[2].w = if pc { 140.0 } else if hits || bin { 200.0 } else { 128.0 };
        }
        self.cols.sort = Some(self.sort);
    }

    fn names_to_rows(&self, names: &[String]) -> Vec<usize> {
        names.iter().filter_map(|n| self.rows.iter().position(|r| r.name.eq_ignore_ascii_case(n))).collect()
    }

    /// Picks the rows called `names` and puts the cursor on the first, in the middle of the list when it is off-screen ("Show in folder").
    pub fn reveal_names(&mut self, names: &[String]) {
        self.select_names(names);
        self.list.center_next = true;
    }

    /// Selects the rows called `names` and puts the cursor on the first.
    pub fn select_names(&mut self, names: &[String]) {
        let idx = self.names_to_rows(names);
        self.list.sel = idx.iter().copied().collect();
        self.list.anchor = idx.first().copied();
        self.list.cursor = idx.first().copied();
        self.list.shown = None; // the first of them is brought into view
    }

    /// Reads `dir` into the window. `keep` keeps the selection (the same folder read again). A folder that cannot be read leaves the
    /// window as it is.
    pub fn load(&mut self, dir: PathBuf, record: bool, keep: bool, cx: &mut Cx) {
        let names = if keep { self.sel_names() } else { Vec::new() };
        // the same folder read again keeps where the list was scrolled to; only another folder starts at the top
        let same = keep && dir == self.dir && !self.searching();
        let old_rows = if same && self.quiet { self.rows.clone() } else { Vec::new() };
        let before = same.then(|| (self.list.scroll.clone(), self.list.cursor.or_else(|| self.list.sel.iter().next().copied())));
        let was_bin = self.at_bin();
        let mut rows;
        if dir == bin_dir() {
            if !was_bin {
                // another visit: the search box starts empty
                self.bin_filter.clear();
                self.srch.set_text("");
            }
            self.bin_seq = self.bin_seq.wrapping_add(1);
            // until a worker has read it, what was on screen stays (the first visit shows nothing yet)
            let got = self.be.bin_items(self.hwnd, self.bin_seq);
            self.bin_wait = got.is_none();
            if let Some(items) = got {
                self.bin_all = items;
            }
            self.drives.clear();
            self.dir = dir;
            self.clock = self.be.clock();
            rows = self.bin_rows();
        } else if dir == pc_dir() {
            self.places_again();
            self.drives = self.places.drives.clone();
            rows = self
                .drives
                .iter()
                .map(|d| Row { name: d.root.to_string_lossy().into_owned(), dir: true, size: d.total, time: d.free, icon: -1, hdr: false })
                .collect::<Vec<_>>();
            self.dir = dir;
            self.clock = self.be.clock();
            rows.shrink_to_fit();
        } else {
            self.clock = self.be.clock();
            let mut o = self.opts();
            o.group = self.group;
            let Some(r) = self.be.list(&dir, &o) else {
                cx.toast(tf!("Не удаётся открыть «{}»", "Can\u{2019}t open \u{201C}{}\u{201D}", ja: "「{}」を開けません", pt: "Não foi possível abrir \u{201C}{}\u{201D}", zh: "无法打开「{}」", self.label_of(&dir)), None);
                return;
            };
            rows = r;
            self.drives.clear();
            self.dir = dir;
        }
        if was_bin && !self.at_bin() {
            self.bin_wait = false;
            self.bin.clear();
            self.bin_all.clear();
            if !self.bin_filter.is_empty() {
                self.bin_filter.clear();
                self.srch.set_text("");
            }
        }
        self.query = None;
        self.restore = None;
        self.search_info.clear();
        if std::mem::take(&mut self.search_wait) {
            self.be.run(self.hwnd, Do::SearchStop);
        }
        self.era = self.be.era();
        if !same || !self.quiet {
            self.thumbs.clear();
        }
        self.asked.clear();
        self.facts = None;
        self.ren = None;
        self.press = None;
        self.drop_hl = None;
        self.list = ListState::default();
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.clone_from(&self.dir);
        }
        if record {
            self.hist.visit(self.dir.clone());
        }
        if same && self.quiet {
            // the sizes the workers found are kept for the folders that are still there and were not written to since (a folder's time
            // changes when something is added to it or removed from it; the others are measured again below)
            let known: std::collections::HashMap<&str, (u64, u64)> = old_rows.iter().filter(|r| r.dir && r.size > 0).map(|r| (r.name.as_str(), (r.size, r.time))).collect();
            for r in rows.iter_mut().filter(|r| r.dir) {
                if let Some(&(s, time)) = known.get(r.name.as_str())
                    && time == r.time
                {
                    r.size = s;
                }
            }
        }
        self.set_rows(rows);
        // This PC is read in drive letter order: the sort the header shows (size, free space, type) is applied, as a folder's is
        if self.at_pc() && self.sort != (0, true) {
            self.resort(cx);
        }
        if !names.is_empty() {
            self.select_names(&names);
            // what was picked is gone (deleted, renamed): the item that took its place is picked, the last one's neighbour before it
            if self.list.sel.is_empty() && !self.rows.is_empty() {
                let at = before.as_ref().and_then(|b| b.1).unwrap_or(0).min(self.rows.len() - 1);
                self.list.click(at, false, false);
                self.list.shown = None;
            }
        }
        if let Some((scroll, _)) = before {
            self.list.scroll = scroll; // brought into view again only if the cursor row is off-screen
        }
        self.addr_edit = false;
        self.addr.set_text(&self.dir_text());
        self.set_titles();
        // the rows slide in, except for the first listing (the window is not there yet) and for what a render or a test draws
        self.nav_fresh = self.hwnd != 0 && !same;
        if self.hwnd == 0 {
            self.nav_at = 0;
        }
        if self.virtual_dir() {
            self.be.run(self.hwnd, Do::Unwatch);
        } else {
            self.be.run(self.hwnd, Do::Navigated(self.dir.clone()));
            let names: Vec<String> = self.rows.iter().filter(|r| r.dir && !(same && self.quiet && r.size > 0)).map(|r| r.name.clone()).collect();
            // a server's shares are not walked for their sizes: that is the whole network
            if !names.is_empty() && self.dir.parent().is_some() && crate::files::unc_server(&self.dir).is_none() {
                self.be.run(self.hwnd, Do::Sizes { dir: self.dir.clone(), names });
            }
        }
        cx.invalidate();
        self.settle(cx);
    }

    /// The path as the address box shows it.
    #[must_use]
    pub fn dir_text(&self) -> String {
        if self.virtual_dir() { self.label_of(&self.dir) } else { self.dir.to_string_lossy().into_owned() }
    }

    pub fn reload(&mut self, cx: &mut Cx) {
        let d = self.dir.clone();
        match self.query.clone() {
            Some(q) => self.run_search(&q, cx),
            None => self.load(d, false, true, cx),
        }
    }

    /// Opens `dir` here (a click on a folder, a crumb, a place; Enter in the address box).
    pub fn go(&mut self, dir: PathBuf, cx: &mut Cx) {
        if dir == self.dir && !self.searching() {
            return;
        }
        self.load(dir, true, false, cx);
    }

    pub fn up(&mut self, cx: &mut Cx) {
        if self.virtual_dir() {
            return;
        }
        // \\server\share goes up to the server's shares, and \\server to This PC (#764)
        if crate::files::unc_server(&self.dir).is_some() {
            return self.go(pc_dir(), cx);
        }
        // the folder left stays picked in the one above it (#958): its row's name, or a drive's root as the drives list it
        let left = self.dir.file_name().map_or_else(|| self.dir.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
        if let Some(server) = crate::files::unc_root_server(&self.dir) {
            return self.go(PathBuf::from(format!(r"\\{server}")), cx);
        }
        let from = self.dir.clone();
        match self.dir.parent().map(Path::to_path_buf) {
            Some(p) if crate::zipx::split_zip(&self.dir).is_some() || !p.as_os_str().is_empty() => self.go(p, cx),
            // a drive's root: up from it is the list of drives
            _ => self.go(pc_dir(), cx),
        }
        if self.dir != from {
            self.reveal_names(&[left]);
        }
    }

    pub fn back(&mut self, cx: &mut Cx) {
        if let Some(p) = self.hist.back() {
            self.load(p, false, false, cx);
        }
    }

    pub fn forward(&mut self, cx: &mut Cx) {
        if let Some(p) = self.hist.forward() {
            self.load(p, false, false, cx);
        }
    }

    pub fn can_back(&self) -> bool {
        self.hist.pos > 0
    }

    pub fn can_forward(&self) -> bool {
        self.hist.pos + 1 < self.hist.v.len()
    }

    pub fn can_up(&self) -> bool {
        !self.virtual_dir()
    }

    // -----------------------------------------------------------------------------------------------------------------
    // tabs

    pub fn tab_new(&mut self, cx: &mut Cx) {
        if self.tabs.len() >= MAX_TABS {
            return;
        }
        self.tab_remember();
        let d = self.dir.clone();
        self.tabs.push(d);
        self.active = self.tabs.len() - 1;
        cx.invalidate();
    }

    /// A folder in a new tab, staying on this one (middle click).
    pub fn tab_open(&mut self, dir: PathBuf, cx: &mut Cx) {
        if self.tabs.len() >= MAX_TABS {
            return;
        }
        self.tabs.push(dir);
        cx.invalidate();
    }

    pub fn tab_select(&mut self, i: usize, cx: &mut Cx) {
        if i >= self.tabs.len() || i == self.active {
            return;
        }
        self.tab_remember();
        self.active = i;
        let d = self.tabs[i].clone();
        self.load(d, true, false, cx);
        self.tab_recall();
    }

    /// What the shown tab looks like, for when it is come back to (search results are not its folder: they are left).
    fn tab_remember(&mut self) {
        if self.searching() {
            return;
        }
        let cursor = self.list.cursor.and_then(|i| self.rows.get(i)).map(|r| r.name.clone());
        let mem = TabMem { dir: self.dir.clone(), scroll: self.list.scroll.clone(), sel: self.sel_names(), cursor };
        self.tab_mem.resize_with(self.tabs.len(), || None);
        self.tab_mem[self.active] = Some(mem);
    }

    /// The shown tab is put back as it was left, when it still shows the folder it did.
    fn tab_recall(&mut self) {
        let Some(mem) = self.tab_mem.get(self.active).cloned().flatten().filter(|m| m.dir == self.dir) else { return };
        if self.at_bin() && self.bin_wait {
            self.restore = Some(mem);
        } else {
            self.apply(&mem);
        }
    }

    /// Picks what `mem` had picked and scrolls to where it was (the cursor row is not brought into view on top of that).
    pub(super) fn apply(&mut self, mem: &TabMem) {
        self.select_names(&mem.sel);
        if let Some(c) = mem.cursor.as_ref().and_then(|n| self.rows.iter().position(|r| r.name == *n)) {
            self.list.cursor = Some(c);
        }
        self.list.scroll = mem.scroll.clone();
        self.list.shown = self.list.cursor;
    }

    /// Closes tab `i` (the last one stays). The listing changes only when the tab was the active one.
    pub fn tab_close(&mut self, i: usize, cx: &mut Cx) {
        if self.tabs.len() < 2 || i >= self.tabs.len() {
            return;
        }
        self.tab_mem.resize_with(self.tabs.len(), || None);
        self.tab_mem.remove(i);
        self.tabs.remove(i);
        let before = self.active;
        self.active = if i < before { before - 1 } else { before.min(self.tabs.len() - 1) };
        if i == before {
            let d = self.tabs[self.active].clone();
            self.load(d, true, false, cx);
            self.tab_recall();
        } else {
            cx.invalidate();
        }
    }

    /// Tab `i` was let go far from the strip: it leaves this window. The only tab stays (the window itself is dragged by its caption).
    pub fn tab_tear(&mut self, i: usize, cx: &mut Cx) {
        if self.tabs.len() < 2 || i >= self.tabs.len() {
            return;
        }
        let dir = if i == self.active { self.dir.clone() } else { self.tabs[i].clone() };
        self.be.run(self.hwnd, Do::TearTab(dir));
        self.tab_close(i, cx);
    }

    /// A tab another window let go over this one: it is added and shown.
    pub fn tab_take(&mut self, dir: PathBuf, cx: &mut Cx) {
        let n = self.tabs.len();
        self.tab_open(dir, cx);
        if self.tabs.len() > n {
            self.tab_select(n, cx);
        }
    }

    pub fn tab_next(&mut self, back: bool, cx: &mut Cx) {
        let n = self.tabs.len();
        if n > 1 {
            let i = if back { (self.active + n - 1) % n } else { (self.active + 1) % n };
            self.tab_select(i, cx);
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // search

    pub fn run_search(&mut self, q: &str, cx: &mut Cx) {
        let q = q.trim();
        if q.is_empty() {
            return;
        }
        if self.at_bin() {
            // the bin has no search of its own: the box filters what is in it
            return self.bin_set_filter(q, cx);
        }
        if self.at_pc() {
            cx.toast(t!("Сначала откройте диск", "Open a drive first", ja: "先にドライブを開いてください", pt: "Abra uma unidade primeiro", zh: "请先打开一个驱动器"), None);
            return;
        }
        // the same search again (F5, after a delete) keeps what is on screen until the answer is there
        let again = self.query.as_deref() == Some(q);
        self.query = Some(q.to_string());
        self.search_seq = self.search_seq.wrapping_add(1).max(1);
        self.search_wait = true;
        self.facts = None;
        self.ren = None;
        self.press = None;
        self.drop_hl = None;
        self.be.run(self.hwnd, Do::Unwatch); // the hits are all over the disk
        if !again {
            self.looked = self.scope;
            self.search_info = tf!("Поиск «{}»", "Searching for \u{201C}{}\u{201D}", ja: "「{}」を検索しています", pt: "Procurando \u{201C}{}\u{201D}", zh: "正在搜索「{}」", q);
            self.list = ListState::default();
            self.set_rows(Vec::new());
        }
        self.set_titles();
        cx.invalidate();
        self.settle(cx);
        if let Some(found) = self.be.search(self.hwnd, self.search_seq, &self.dir, q, self.scope) {
            self.found(self.search_seq, found, cx);
        }
    }

    /// The answer of search number `seq`: nothing when another search, or another folder, has been asked for since.
    pub fn found(&mut self, seq: u32, found: Found, cx: &mut Cx) {
        let Some(q) = self.query.clone() else { return };
        if !self.search_wait || seq != self.search_seq {
            return;
        }
        self.search_wait = false;
        self.looked = Some(found.scope);
        self.clock = self.be.clock();
        let n = found.rows.len();
        self.search_info = format!("{}{}", tf!("{} для «{}»", "{} for \u{201C}{}\u{201D}", ja: "「{1}」の検索結果: {0}", pt: "{} para \u{201C}{}\u{201D}", zh: "「{1}」的搜索结果：{0}", text::results(n), q), found.more);
        self.era = self.be.era();
        self.thumbs.clear();
        self.asked.clear();
        self.facts = None;
        let mut rows = found.rows;
        // the hits are sorted by the window's column like a folder's rows (without date headings)
        let o = Opts { group: false, ..self.opts() };
        self.be.sort(&mut rows, &o);
        // what was picked among the old hits stays picked, where the list was
        let (names, scroll) = (self.sel_names(), self.list.scroll.clone());
        let again = !self.rows.is_empty();
        self.list = ListState::default();
        self.set_rows(rows);
        if again {
            self.select_names(&names);
            self.list.scroll = scroll;
        }
        self.set_titles();
        self.nav_fresh = self.hwnd != 0 && !again;
        cx.invalidate();
        self.settle(cx);
    }

    /// The chips over the results, in order: the folder shown, its drive (a path with a letter only), everything.
    #[must_use]
    pub fn scopes(&self) -> Vec<(Scope, String)> {
        let mut v = vec![(Scope::Folder, t!("В этой папке", "This folder", ja: "このフォルダー", pt: "Esta pasta", zh: "此文件夹").to_string())];
        if let Some(d) = crate::search::drive_of(&self.dir) {
            v.push((Scope::Drive, tf!("Диск {}:", "Drive {}:", ja: "{}: ドライブ", pt: "Unidade {}:", zh: "{}: 盘", d)));
        }
        v.push((Scope::Pc, t!("Весь компьютер", "This PC", ja: "PC 全体", pt: "Este Computador", zh: "此电脑").to_string()));
        v
    }

    /// The line under "Searching…": what is looked for and where (nothing of the where before a chip was ever picked: the services of the
    /// drives are asked, and the folder is walked when there are none).
    #[must_use]
    pub fn looking_text(&self) -> String {
        let q = self.query.as_deref().unwrap_or_default();
        match (self.scope, crate::search::drive_of(&self.dir)) {
            (Some(Scope::Pc), _) => tf!("Ищем «{}» на всех дисках", "Looking for \u{201C}{}\u{201D} on every drive", ja: "すべてのドライブで「{}」を探しています", pt: "Procurando \u{201C}{}\u{201D} em todas as unidades", zh: "正在所有驱动器上查找「{}」", q),
            (Some(Scope::Drive), Some(d)) => tf!("Ищем «{}» на диске {}:", "Looking for \u{201C}{}\u{201D} on drive {}:", ja: "「{0}」を {1}: ドライブで探しています", pt: "Procurando \u{201C}{}\u{201D} na unidade {}:", zh: "正在查找「{}」（{}: 盘）", q, d),
            (Some(Scope::Folder), _) => tf!("Ищем «{}» в «{}»", "Looking for \u{201C}{}\u{201D} in {}", ja: "「{0}」を {1} で探しています", pt: "Procurando \u{201C}{}\u{201D} em {}", zh: "正在查找「{}」（{}）", q, self.label_of(&self.dir)),
            _ => tf!("Ищем «{}»", "Looking for \u{201C}{}\u{201D}", ja: "「{}」を探しています", pt: "Procurando por \u{201C}{}\u{201D}", zh: "正在查找「{}」", q),
        }
    }

    /// The line under "Nothing found": where there is no such name.
    #[must_use]
    pub fn nowhere_text(&self) -> String {
        let q = self.query.as_deref().unwrap_or_default();
        match (self.looked, crate::search::drive_of(&self.dir)) {
            (Some(Scope::Pc), _) => tf!("На этом компьютере нет имён с «{}»", "No names in This PC contain \u{201C}{}\u{201D}", ja: "この PC に「{}」を含む名前はありません", pt: "Nenhum nome neste computador contém \u{201C}{}\u{201D}", zh: "此电脑中没有包含「{}」的名称", q),
            (Some(Scope::Drive), Some(d)) => tf!("На диске {}: нет имён с «{}»", "No names in drive {}: contain \u{201C}{}\u{201D}", ja: "{}: ドライブに「{}」を含む名前はありません", pt: "Nenhum nome na unidade {}: contém \u{201C}{}\u{201D}", zh: "{}: 盘中没有包含「{}」的名称", d, q),
            _ => tf!("В «{}» и вложенных папках нет имён с «{}»", "No names in {} and its folders contain \u{201C}{}\u{201D}", ja: "{} とその下に「{}」を含む名前はありません", pt: "Nenhum nome em {} e subpastas contém \u{201C}{}\u{201D}", zh: "{} 及其子文件夹中没有包含「{}」的名称", self.label_of(&self.dir), q),
        }
    }

    /// A chip was picked: the same words are looked for there, and the pick is kept.
    pub fn set_scope(&mut self, scope: Scope, cx: &mut Cx) {
        let Some(q) = self.query.take() else { return };
        self.scope = Some(scope);
        self.be.set_setting("search-scope", scope.name());
        self.run_search(&q, cx);
    }

    pub fn clear_search(&mut self, cx: &mut Cx) {
        self.srch.set_text("");
        if self.at_bin() {
            return self.bin_set_filter("", cx);
        }
        if self.searching() {
            self.query = None;
            let d = self.dir.clone();
            self.load(d, false, false, cx);
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // sorting and the view

    /// Sorts by column `c`: the same column turns the order over.
    pub fn sort_by(&mut self, c: usize, cx: &mut Cx) {
        if c >= 4 || (self.searching() && c == 2) {
            return;
        }
        // the first click is ascending, the next one turns it over (as the old header did)
        let asc = if self.sort.0 == c { !self.sort.1 } else { true };
        self.sort = (c, asc);
        self.resort(cx);
    }

    pub fn set_sort(&mut self, col: usize, asc: bool, cx: &mut Cx) {
        self.sort = (col, asc);
        self.resort(cx);
    }

    /// Orders the rows again (no disk read).
    pub fn resort(&mut self, cx: &mut Cx) {
        let names = self.sel_names();
        let cursor = self.current().and_then(|i| self.rows.get(i)).map(|r| r.name.clone());
        let mut rows = std::mem::take(&mut self.rows);
        if self.at_bin() {
            // the bin keeps its items beside the rows: they are filtered and put in order together
            let rows = self.bin_rows();
            self.heads.clear();
            self.set_rows(rows);
        } else if self.at_pc() {
            let drives = std::mem::take(&mut self.drives);
            let mut pairs: Vec<_> = rows.drain(..).zip(drives).collect();
            let (col, asc) = self.sort;
            pairs.sort_by(|a, b| {
                let o = match col {
                    1 => a.1.free.cmp(&b.1.free),
                    3 => a.1.total.cmp(&b.1.total),
                    // the column shows the kind of the drive ("Local disk · SSD"), so it sorts by that, the label breaking ties
                    2 => kind_rank(a.1.kind).cmp(&kind_rank(b.1.kind)).then_with(|| a.1.label.cmp(&b.1.label)),
                    _ => a.0.name.to_lowercase().cmp(&b.0.name.to_lowercase()),
                };
                if asc { o } else { o.reverse() }
            });
            let (r, d): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
            rows = r;
            self.drives = d;
            self.heads.clear();
            self.set_rows(rows);
        } else {
            let o = Opts { group: self.group && !self.searching(), ..self.opts() };
            self.be.sort(&mut rows, &o);
            self.set_rows(rows);
        }
        self.select_names(&names);
        if let Some(c) = cursor.and_then(|n| self.rows.iter().position(|r| r.name == n)) {
            self.list.cursor = Some(c);
        }
        self.cols.sort = Some(self.sort);
        cx.invalidate();
    }

    pub fn set_view(&mut self, v: View, cx: &mut Cx) {
        if self.view == v {
            return;
        }
        self.view = v;
        self.thumbs.clear();
        self.asked.clear();
        // the thumbnails are asked for in the icons view only: the rows are listed again
        self.reload(cx);
    }

    /// The size of what the folder shows: `None` the details list, else a step of the icons (Ctrl+wheel, Ctrl+Shift+1..4 and 6).
    #[must_use]
    pub fn size(&self) -> Option<usize> {
        (self.view == View::Icons).then_some(self.tile)
    }

    /// Shows the folder at that size, and keeps it for next time.
    pub fn set_size(&mut self, at: Option<usize>, cx: &mut Cx) {
        match at {
            Some(i) => {
                if i != self.tile {
                    // the pictures asked for are of another size
                    self.tile = i;
                    self.thumbs.clear();
                    self.asked.clear();
                }
                self.set_view(View::Icons, cx);
            }
            None => self.set_view(View::List, cx),
        }
        self.be.set_setting(super::zoom::KEY, &super::zoom::encode(at));
        cx.invalidate();
    }

    /// Ctrl+wheel: `notches` of the wheel (positive: up, bigger) as steps of the size.
    pub fn zoom_wheel(&mut self, notches: f32, cx: &mut Cx) {
        let by = super::zoom::wheel_steps(&mut self.zoom_rest, notches);
        let to = super::zoom::step(self.size(), by);
        if by != 0 && to != self.size() {
            self.set_size(to, cx);
        }
    }

    pub fn toggle_view(&mut self, cx: &mut Cx) {
        let v = if self.view == View::List { View::Icons } else { View::List };
        self.set_view(v, cx);
    }

    pub fn set_group(&mut self, on: bool, cx: &mut Cx) {
        self.group = on;
        self.be.set_flag(Flag::Group, on);
        self.reload(cx);
    }

    pub fn set_folders_first(&mut self, on: bool, cx: &mut Cx) {
        self.folders_first = on;
        self.be.set_flag(Flag::FoldersFirst, on);
        self.reload(cx);
    }

    // -----------------------------------------------------------------------------------------------------------------
    // pictures

    /// Asks for the picture of row `i` once: its thumbnail, or its icon for a program.
    pub fn want_picture(&mut self, i: usize, size: i32) {
        let Some(r) = self.rows.get(i) else { return };
        if r.dir || self.virtual_dir() {
            return;
        }
        let p = self.row_path(i);
        if self.thumbs.contains_key(&p) || self.asked.contains(&p) {
            return;
        }
        let ext = look::ext_of(&r.name);
        let own = matches!(ext, "exe" | "lnk" | "ico" | "url" | "scr");
        let pic = crate::is_pic(&p) || look::is_video(ext);
        if !(own || pic || self.view == View::Icons) {
            return;
        }
        self.asked.insert(p.clone());
        self.be.run(self.hwnd, Do::Thumb { path: p, icon: own, size });
    }

    /// A worker's picture arrived.
    pub fn got_picture(&mut self, era: u32, path: PathBuf, icon: bool, (w, h): (i32, i32), px: Vec<u32>) {
        if era != self.era {
            return;
        }
        let bytes = px.len() * 4;
        // what is dropped to stay in the budget may be asked for again when its row comes back into view
        for gone in self.thumbs.insert(path, Thumb { icon, w, h, px, pic: None }, bytes) {
            self.asked.remove(&gone);
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // the preview

    /// The preview's facts of the one selected row (asked for the first time it is drawn).
    pub fn facts_of(&mut self, i: usize) -> Facts {
        let p = self.row_path(i);
        if let Some((fp, f)) = &self.facts
            && *fp == p
        {
            return f.clone();
        }
        let f = if self.virtual_dir() { Facts::default() } else { self.be.facts(&p) };
        self.facts = Some((p, f.clone()));
        f
    }

    /// The drive of a This PC row.
    #[must_use]
    pub fn drive(&self, i: usize) -> Option<&super::backend::DriveInfo> {
        if self.at_pc() { self.drives.get(i) } else { None }
    }

    /// A place of the sidebar (its path).
    #[must_use]
    pub fn place(&self, i: usize) -> Option<&Place> {
        self.places.quick.get(i)
    }

    /// Place `i` is the folder shown.
    #[must_use]
    pub fn place_cur(&self, i: usize) -> bool {
        !self.searching() && self.place(i).is_some_and(|p| p.path == self.dir)
    }

    /// The pins that place `k` is put in order with: the standard folders, or the user's own. (Home is no pin and stays first.)
    #[must_use]
    pub fn pin_group(&self, k: usize) -> std::ops::Range<usize> {
        let q = &self.places.quick;
        let own = q.iter().position(Place::own).unwrap_or(q.len());
        if k >= own { own..q.len() } else { q[..own].iter().position(|p| p.pinned).unwrap_or(own)..own }
    }

    /// The user's own pins, and those of them that are listed: all, or in a folded group only the folder shown.
    #[must_use]
    pub fn own_pins(&self) -> (usize, Vec<usize>) {
        let q = &self.places.quick;
        let own = q.iter().position(Place::own).unwrap_or(q.len())..q.len();
        (own.len(), own.filter(|&i| !self.pins_folded || self.place_cur(i)).collect())
    }

    /// Place `k` can be dragged to another place of its group: there is one, and it is on the screen.
    #[must_use]
    pub fn pin_moves(&self, k: usize) -> bool {
        self.place(k).is_some_and(|p| p.pinned && !(p.own() && self.pins_folded)) && self.pin_group(k).len() > 1
    }

    /// The gap of its group that pin `k` dropped at height `y` would go into: the place before which it lands (the end of the group is
    /// the gap after its last).
    #[must_use]
    pub fn pin_gap_at(&self, k: usize, y: f32) -> usize {
        let g = self.pin_group(k);
        let mid = |i: usize| self.geo.places.iter().find(|(_, p)| *p == self.places.quick[i].path).map(|(r, _)| r.cy());
        g.clone().find(|&i| mid(i).is_some_and(|m| y < m)).unwrap_or(g.end)
    }

    /// Folds the group "Pinned" or opens it, and keeps it so for next time.
    pub fn pins_fold(&mut self) {
        self.pins_folded = !self.pins_folded;
        self.be.set_setting("pins-folded", if self.pins_folded { "1" } else { "0" });
    }

    /// Asks the machine for the places again (a folder was pinned, a drive came or went).
    pub fn places_again(&mut self) {
        let new = self.be.places();
        if new.quick != self.places.quick {
            // a pin in the hand is another one now
            (self.pin_press, self.pin_gap) = (None, None);
            let old = &self.places.quick;
            if let Some(p) = new.quick.iter().rfind(|p| p.own() && !old.iter().any(|q| q.path == p.path)) {
                self.pin_new = Some((p.path.clone(), 0));
            }
        }
        self.places = new;
    }

    /// Unpins (or pins) a folder of Quick access.
    pub fn pin_toggle(&mut self, p: PathBuf) {
        self.be.run(self.hwnd, Do::Pin(p));
        self.places_again();
    }

    /// The clipboard changed: asks the machine what files are on it.
    pub fn clip_refresh(&mut self) {
        self.clip = super::clipcue::ClipCue::new(self.be.clip_files());
    }

    /// The pointer went up after dragging pin `k`: it is moved into the gap it was shown in, if that is another place.
    pub fn pin_drop(&mut self, k: usize) {
        let gap = self.pin_gap.take();
        self.pin_press = None;
        let (Some(gap), Some(p)) = (gap, self.places.quick.get(k)) else { return };
        if gap == k || gap == k + 1 {
            return;
        }
        // after the last of its group: the end of the whole list, which leaves the other group as it is
        let before = self.places.quick.get(gap).filter(|_| gap < self.pin_group(k).end).map(|b| b.path.clone());
        self.be.run(self.hwnd, Do::MovePin { path: p.path.clone(), before });
    }
}

/// Back / forward trail of visited folders (one for the whole window, not per tab).
#[derive(Default)]
pub(crate) struct Hist { v: Vec<PathBuf>, pos: usize }
impl Hist {
    fn visit(&mut self, p: PathBuf) {
        if self.v.get(self.pos) == Some(&p) { return; }
        self.v.truncate(self.pos + usize::from(!self.v.is_empty())); // a new visit drops the forward trail
        self.v.push(p);
        self.pos = self.v.len() - 1;
    }
    fn back(&mut self) -> Option<PathBuf> { if self.pos > 0 { self.pos -= 1; Some(self.v[self.pos].clone()) } else { None } }
    fn forward(&mut self) -> Option<PathBuf> { if self.pos + 1 < self.v.len() { self.pos += 1; Some(self.v[self.pos].clone()) } else { None } }
}

#[cfg(test)]
mod hist_tests {
    use super::*;

    #[test]
    fn history_goes_back_and_forward_and_a_new_visit_drops_the_forward_trail() {
        let mut h = Hist::default();
        for p in ["a", "b", "c"] { h.visit(p.into()); }
        assert_eq!(h.back(), Some("b".into()));
        assert_eq!(h.back(), Some("a".into()));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward(), Some("b".into()));
        h.visit("x".into()); // from b: c is no longer ahead
        assert_eq!(h.forward(), None);
        assert_eq!(h.back(), Some("b".into()));
        h.visit("x".into()); h.visit("x".into()); // same folder twice is one step
        assert_eq!(h.back(), Some("b".into()));
        assert_eq!(h.back(), Some("a".into()));
        assert_eq!(h.back(), None);
    }
}
