//! The Start launcher, as in the "WinRust launcher overview" design: the whole screen above the bar under a blurred veil, with
//! the desktops in a row at the top, a search field, "All apps" and the user's own tabs of apps as chips, the apps in a grid of
//! eight columns on pages (folders among them), the files opened last, and a foot with the account, the keys and the settings
//! and power buttons. Typing lists what the query finds in place of the tabs and the grid, as in the "Search" design: filter
//! chips, the top hit, apps, settings, files and actions (see `results.rs`).
//!
//! The tabs are the user's: "+" makes one and opens the picker ("Choose apps for ..."), an app dragged from the grid onto a chip
//! joins that tab, onto "+" starts a tab with it, onto another app makes a folder. A right click on a chip, an app or a folder
//! opens a menu of the launcher's own (drawn here, so it can stay open while tabs are ticked). A card with three things to try
//! stands in for the recent files until "Got it".
//!
//! It has two sizes: this one, and the compact one of the settings, the same launcher in a card of 640 by 714 over the bar,
//! without a veil and without the desktops (`Lay::compact` and `compact.rs`; what differs in a place both share asks
//! `is_compact`).
//!
//! The data is the machine's own (`crate::apps`, `crate::tabs`), or made up whole for the previews and the tests ([`Data::apps`]):
//! then nothing of the machine is read, shown or started.

use std::collections::HashMap;
use std::rc::Rc;

use windows::Win32::UI::WindowsAndMessaging::HICON;
use winrust_common::style::{self, Side, pal};

use super::anim::{self, CubicBezier, EASE, EXIT, POP, SNAP, SPRING};
use super::bar::Glass;
use super::gfx::{Align, Canvas, Font, Gfx, Picture, Rect, Rgba};
use super::icons;
use super::menu::{DANGER, Item as BarItem};
use super::panel::{Along, Button, Content, Cx, Dir, Entry, Exit, Frame, Id, Look, Mods, Origin, Place, Pose, Rise, Shadow};
use super::search_panel as find;
use super::taskview::{self, Desk};
use crate::apps::{self, App, Recent};
use crate::tabs::{self, Item, NAME_MAX, Onto, Tabs};
use crate::uninstall::Removal;

mod compact;
mod content;
mod draw;
mod edit;
mod layout;
mod query;
mod results;
mod states;
mod views;
use layout::Lay;

// the design's measures
const CELL: f32 = 112.0;
const TILE: f32 = 56.0;
/// The width of the recent files, the picker's head and the foot.
const WIDE: f32 = 840.0;
const FIELD_W: f32 = 640.0;
const FIELD_H: f32 = 56.0;
/// The desktops: tiles of 160 × 90 with a name under them, 28 above the field.
const DESK: (f32, f32) = (160.0, 90.0);
const DESKS_H: f32 = 114.0;
const CHIP_H: f32 = 36.0;
const MENU_W: f32 = 236.0;

const INK: Rgba = Rgba::css(236, 238, 244, 1.0);
const SOFT: Rgba = Rgba::css(201, 205, 216, 1.0); // --t1b
const MUTED: Rgba = Rgba::css(163, 169, 184, 1.0); // --t2
const DIM: Rgba = Rgba::css(138, 144, 162, 1.0); // --t3
/// Text on an accent fill (`onA`): near black on the dark style, white on the light one.
const ON_ACCENT: Rgba = Rgba::pair(0x0b1220, 0xffffff);

// item ids: the cells of the grid are 0.., the rest by kind
const FIELD: i32 = 10_000;
const CLEAR: i32 = 10_001;
const CLEAR_PICK: i32 = 10_002; // "Clear search" of the picker that found nothing (the compact view)
const TAB: i32 = 11_000; // 0 = All apps, 1.. = the user's tabs
const TAB_ADD: i32 = 11_900;
const EDIT: i32 = 11_901; // the chip being typed in
const DOT: i32 = 12_000; // + page
const PICK_DONE: i32 = 12_500;
const CHOOSE: i32 = 12_501;
const GOT_IT: i32 = 12_502;
const SHOW_ALL: i32 = 12_600;
const RECENT: i32 = 12_700; // + n
const USER: i32 = 13_000;
const SETTINGS: i32 = 13_001;
const POWER: i32 = 13_002;
const DESK_ID: i32 = 13_100; // + n
const NEW_DESK: i32 = 13_190;
const RESULT: i32 = 14_000; // + row; the row after the last one runs what was typed
const BACK: i32 = 15_000;
const FILTER: i32 = 15_100; // + k
const SCOPE: i32 = 15_200; // + k: the filter chips of the search, "All" first
const MORE: i32 = 15_300; // + section: its "Show all"
const QUICK: i32 = 15_400; // + n: the quick buttons of the top hit
const R_OPEN: i32 = 20_000; // + file, in the list of all recent files
const R_FOLDER: i32 = 30_000;
const R_REMOVE: i32 = 40_000;
const R_TERM: i32 = 45_000;
const KID: i32 = 50_000; // + n, the apps of the open folder
const F_CLOSE: i32 = 50_900;
const F_TITLE: i32 = 50_901;
const F_DIM: i32 = 50_902;
const F_BOX: i32 = 50_903;
const MENU: i32 = 60_000; // + row
const MENU_SUB: i32 = 60_450; // + row of the submenu; the rows of the menu itself are MENU + row below it
const MENU_DIM: i32 = 60_900;
const UNDO: i32 = 61_000;
const ASK_NO: i32 = 61_100;
const ASK_YES: i32 = 61_101;
const ASK_BOX: i32 = 61_102; // the question's own box
/// The veil itself: a click on it closes the launcher.
const VEIL: i32 = 62_000;
// tween keys that are not item ids
const K_PAGE: i32 = 70_000;
const K_FOLDER: i32 = 70_001;
const K_MENU: i32 = 70_002;
const K_VIEW: i32 = 70_003;
const K_LIST: i32 = 70_004;
const K_EDGE: i32 = 70_005; // and the one after it: the page edges a dragged app can be held over
const K_ASK: i32 = 70_007;
const K_KIDS: i32 = 70_008;

const PLUS: &str = "M12 5v14M5 12h14";
const CROSS: &str = "M7 7l10 10M17 7L7 17";
const CHECK: &str = "M5 12.5l4.5 4.5L19 7.5";
const CLOCK: &str = "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7v5l3 2";
const TERMINAL: &str = "M4 5h16v14H4zM7.5 10l3 2.5-3 2.5M13 15h4";
const G_OPEN: &str = "M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5";
const G_PEN: &str = "M4 20h4L19 9l-4-4L4 16zM13.5 6.5l4 4";
const G_GRID: &str = "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z";
const G_LEFT: &str = "M15 6l-6 6 6 6";
const G_RIGHT: &str = "M9 6l6 6-6 6";
const G_TRASH: &str = "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6";
const G_TAG: &str = "M3.5 12.5V4.5a1 1 0 0 1 1-1h8l8 8-9 9zM8 8h.01";
const G_FOLDER: &str = "M3.5 7.5A1.5 1.5 0 0 1 5 6h4l2 2h8a1.5 1.5 0 0 1 1.5 1.5v8A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z";
const G_NEW_FOLDER: &str = "M3.5 7.5A1.5 1.5 0 0 1 5 6h4l2 2h8a1.5 1.5 0 0 1 1.5 1.5v8A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5zM12 11v5M9.5 13.5h5";
const G_OUT: &str = "M10 4H5a1 1 0 0 0-1 1v14a1 1 0 0 0 1 1h5M15 8l4 4-4 4M19 12H9";
const G_UNPACK: &str = "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6zM10 7h4M7 10v4M17 10v4M10 17h4";
const G_SHIELD: &str = "M12 3l7 3v5c0 5-3 8.5-7 10-4-1.5-7-5-7-10V6z";
const G_COPY: &str = "M8 8h12v12H8zM4 16V4h12";
const G_REVEAL: &str = "M3.5 7.5V18h17V9h-9l-2-2h-6z";
const G_PIN: &str = "M9 4h6l-1 6 3 3H7l3-3zM12 13v7";
// "Pin to the bar" and "Unpin from the bar": the glyphs of the bar's own menu for its buttons
const G_BAR_PIN: &str = crate::pins::G_PIN_BAR;
const G_BAR_UNPIN: &str = crate::pins::G_UNPIN_BAR;
const G_PICTURE: &str = super::taskview::PICTURE;
const G_MAIN_PICTURE: &str = super::taskview::MAIN_PICTURE;
// the two-tone file pictures of the design: a back and a front shape each
const DIR_ART: (&str, &str) = ("M2.5 6.5a2 2 0 0 1 2-2h4.2l2 2h8.8a2 2 0 0 1 2 2V10h-19z", "M2.5 9.5h19v8a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2z");
const DOC_ART: (&str, &str) = ("M14 3v4.5h4.5z", "M6 3h8l4.5 4.5V21H6z");
const IMG_ART: (&str, &str) = ("M3 5h18v14H3z", "M3 17l5-5 4 4 3-3 6 6v.5H3zM16.5 9.5a1.5 1.5 0 1 0 0-.01z");

/// What an app is drawn as in the grid.
#[derive(Clone, Copy)]
pub enum Art {
    /// The design's line glyph on a tile that runs from the first colour down to the second (a built-in app).
    Tile(&'static str, u32, u32),
    /// The app's own icon.
    Icon(HICON),
    /// Its icon is still being loaded.
    Wait,
}

/// A recent file's picture where the shell has none: its kind (1 a document, 2 an image, 3 a folder), two colours, a tag.
#[derive(Clone, Copy)]
pub struct FileArt {
    pub kind: usize,
    pub back: u32,
    pub front: u32,
    pub tag: &'static str,
}

/// What a click on the row of desktops asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeskPick {
    Go(usize),
    New,
    /// "Choose background…" on a desktop's tile (the bar's own desktops).
    Wallpaper(usize),
    /// "Use the main background" on it.
    MainWallpaper(usize),
}

/// What the launcher shows.
pub struct Data {
    pub tabs: Tabs,
    /// A fixed app list (the previews, the tests): the launcher then reads nothing of the machine and starts nothing. `None`: the
    /// machine's apps and pins.
    pub apps: Option<Vec<App>>,
    pub recent: Vec<Recent>,
    pub user: (String, String),
    pub desks: Vec<Desk>,
    pub can_add_desk: bool,
    pub on_desk: Rc<dyn Fn(DeskPick)>,
}

/// One place of the grid.
#[derive(Clone)]
enum Cell {
    App(App),
    /// A folder: its slot in the list it lives in (see `tabs::Place`), its name and the apps of it that are installed.
    Folder { slot: usize, name: String, apps: Vec<App> },
}

/// The text field the keys go to besides the search field.
#[derive(Clone)]
enum Edit {
    None,
    /// The chip of a tab that is being made, and the app it starts with (one dropped on "+").
    NewTab { name: String, with: Option<App> },
    Rename { tab: usize, name: String },
    Folder { name: String },
}

/// What a dragged app would be dropped on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drop {
    Tab(usize),
    NewTab,
    Cell(usize),
    /// Between two apps of the grid: before cell `.0`, or after it (`.1`).
    Gap(usize, bool),
    /// Held over the grid's left (-1) or right (1) edge: the page turns (the compact view).
    Edge(isize),
}

struct Drag {
    cell: usize,
    app: App,
    from: Option<(f32, f32)>,
    at: (f32, f32),
    /// The pointer has moved far enough: this is a drag, not a click.
    live: bool,
    over: Option<Drop>,
}

/// A chip of the row of tabs in the pointer's hand.
struct ChipDrag {
    /// 0 = "All apps", 1.. = the user's tabs, as in the ids.
    chip: usize,
    from: Option<(f32, f32)>,
    at: (f32, f32),
    /// How far from the chip's left end it is held.
    grab: f32,
    live: bool,
    /// The place in the row it would take.
    to: usize,
}

/// A choice of the launcher's own menu.
#[derive(Clone)]
enum Act {
    Open(App),
    Admin(App),
    Reveal(App),
    Pin(App),
    /// "Pin to the bar" / "Unpin from the bar": the bar's own list of pinned apps.
    BarPin(App),
    /// "Uninstall": the app and what removing it means (see `crate::uninstall`).
    Uninstall(App, Removal),
    ToggleTab(usize, App),
    MoveToFolder(usize, App),
    NewFolderWith(App),
    NewTabWith(App),
    RemoveFromFolder(usize, App),
    OpenFolder(usize),
    RenameFolder(usize),
    Unpack(usize),
    RenameTab(usize),
    ChooseApps(usize),
    MoveTab(usize, isize),
    DeleteTab(usize),
    NewTab,
    DeskWall(usize),
    DeskMainWall(usize),
    /// The power menu of the compact view: lock, sleep, restart, shut down.
    Power(i32),
}

enum MenuRow {
    /// `hint`: the key that does it from the keyboard, drawn as a cap at the row's end ("" = none).
    Item { icon: &'static str, label: String, act: Act, danger: bool, on: bool, hint: &'static str },
    /// A row that opens a submenu beside the menu (a chevron at its end, `note` before it: how many tabs the app is in).
    Sub { icon: &'static str, label: String, note: String, of: SubOf },
    Rule,
    Head(String),
}

/// The submenus of an app's menu in the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubOf {
    /// "Show in tabs": the tabs with a tick each, and "New tab with this app".
    Tabs,
    /// "Move to folder": the folders, and "New folder with this app".
    Folders,
}

impl MenuRow {
    fn height(&self) -> f32 {
        match self {
            Self::Item { .. } | Self::Sub { .. } => 36.0,
            Self::Rule => 11.0,
            Self::Head(_) => 27.0,
        }
    }
}

/// What the menu was opened on: it is built again from this after a tick, with the new ticks in it.
#[derive(Clone)]
enum MenuOf {
    App(App, Option<usize>),
    /// An app found by the search box: the flat menu of the search (as administrator, the file's place, the pin, the tabs).
    Hit(App),
    Folder(usize),
    Tab(usize),
    Tabs,
    /// A desktop's tile (the bar's own desktops): its picture.
    Desk(usize),
    /// The power button of the compact view (the full one opens the bar's own menu).
    Power,
}

struct Menu {
    of: MenuOf,
    /// Where the pointer was.
    at: (f32, f32),
    rows: Vec<MenuRow>,
    /// The submenu that is open beside it, and its rows.
    sub: Option<(SubOf, Vec<MenuRow>)>,
    /// How far the submenu is scrolled (the compact view keeps it to 336 px).
    scroll: f32,
}

struct Toast {
    text: String,
    /// "Undo" puts this tab back at this place.
    /// The deleted tab and the place in the row it had.
    undo: Option<(usize, tabs::Tab)>,
    /// When it appeared: stamped by the first frame that draws it.
    t0: Option<u64>,
    /// A preview's toast: it stands as it does once it has come in, and does not go.
    still: bool,
}

pub struct StartPanel {
    tabs: Tabs,
    /// The data is made up: nothing of the machine is read, shown or started.
    fixed: bool,
    /// Every app in the order of "All apps" (the pinned ones first, unless the user arranged them): what it and the picker list.
    base: Vec<App>,
    /// Those pinned to Start, as the tabs file names them, lower case: they stand loose, whatever folder Windows has them in.
    pinned: std::collections::HashSet<String>,
    /// "All apps" shows the folders of Windows' own Start menu.
    win: bool,
    /// The folder Windows has an app in (the machine's answer, or the made-up machine's).
    win_dir: fn(&App) -> Option<String>,
    /// The folders of Windows that "All apps" shows now: the name and the places in `base` of the apps in it.
    win_dirs: Vec<(String, Vec<usize>)>,
    /// By the app's name in the tabs file, lower case: its place in `base`.
    index: HashMap<String, usize>,
    cells: Vec<Cell>,
    recent: Vec<Recent>,
    user: (String, String),
    desks: Vec<Desk>,
    can_add_desk: bool,
    on_desk: Rc<dyn Fn(DeskPick)>,
    /// WinRust's terminal, when it is installed: a recent folder can be opened in it.
    term: Option<std::path::PathBuf>,
    /// Whether an app's menu offers "Uninstall", and for what kind of app: the machine's answer, or none (the made-up data).
    removal: fn(&App) -> Option<Removal>,
    /// Whether an app is pinned to the bar, and pinning it or taking it off: the bar's own list (the made-up data has none).
    bar_pinned: fn(&App) -> bool,
    bar_pin: fn(&App),

    query: String,
    /// The field has been used: it shows its focus ring and caret.
    focus: bool,
    /// Ctrl+A in the field that has the keys: the next character replaces the text.
    all: bool,
    /// The user's tab that is shown; `None` is "All apps".
    tab: Option<usize>,
    page: usize,
    /// When the wheel turns a page (see `WheelGate`).
    wheel_gate: WheelGate,
    /// The tab whose apps are being chosen: the grid lists every app with a tick.
    picking: Option<usize>,
    edit: Edit,
    menu: Option<Menu>,
    /// "Uninstall" of a desktop app is being looked up on a worker: the app's name and where the answer comes. Any other choice, or
    /// another menu, drops it; so does closing the launcher.
    pending: Option<(String, std::sync::mpsc::Receiver<crate::uninstall::Outcome>)>,
    /// "Uninstall ..?" is asked over the card (the compact view), and how many lines its words take.
    ask: Option<(App, Removal)>,
    ask_lines: usize,
    /// The open folder's slot, and the one that is still fading away.
    folder: Option<usize>,
    folder_was: Option<usize>,
    /// How far the open folder's apps are scrolled, and the width of its title (the compact view).
    folder_scroll: f32,
    title_w: f32,
    recent_view: bool,
    recent_filter: usize,
    recent_scroll: usize,
    /// The kind the search is kept to (the chips under the field); `None`: everything.
    scope: Option<query::Kind>,
    /// What the query found (see `query.rs`), where its items stand in the list and its sections' captions (before the scroll),
    /// how tall the list is, how far it is scrolled, and which item Enter opens.
    found: query::Found<results::Thing>,
    spots: Vec<Rect>,
    heads: Vec<f32>,
    list_h: f32,
    list_scroll: f32,
    files_seen: String,
    /// The count of answers about typed commands the list was made at (see `results::ask_command`).
    cmd_seen: u32,
    sel: usize,
    /// The query as the other keyboard layout has it, when that is what was found ("еуд": "tel").
    alt: Option<String>,
    /// Claude is installed: a chip asks it about the query.
    claude: bool,
    /// The switches of the made-up machine that are on (a bit each, see `results::Switch`).
    demo_on: u8,
    reread_at: u64,
    drag: Option<Drag>,
    /// An app of the open folder in the pointer's hand: `cell` is its place in the folder, `over` the place it would take.
    kid: Option<Drag>,
    chip_drag: Option<ChipDrag>,
    /// The last frame that scrolled the row of chips under a chip held at its end.
    row_t0: Option<u64>,
    /// Since when the dragged app is held over a page edge.
    edge_t0: Option<u64>,
    toast: Option<Toast>,
    /// The chip that pulses (an app has just joined its tab), and since when.
    pulse: Option<(usize, Option<u64>)>,
    tabs_scroll: f32,
    /// The hover was moved by the keys, not the pointer: the cell under it shows the selection ring.
    keys: std::cell::Cell<bool>,
    last_tab_click: Option<(usize, std::time::Instant)>,

    // geometry
    screen: (f32, f32),
    side: Side,
    bar: f32,
    /// The compact size, whether the Start button stands at the left end of the bar (the card stands over it then), and the
    /// glass of the bar, when the card is of glass too.
    compact: bool,
    left: bool,
    glass: Option<Glass>,
    /// Device pixels per DIP: the card stands on whole pixels.
    px: f32,
    lay: Lay,
    /// The chips of "All apps" and the tabs in the row's own coordinates (before the scroll), and the "+" chip.
    chips: Vec<Rect>,
    add_chip: Rect,
    chips_w: f32,
    /// Widths measured when drawn, for the hit tests.
    widths: HashMap<String, f32>,
    /// By an app's name: how wide its label wraps under the tile, balanced (the compact view, whose labels take two lines).
    wraps: HashMap<String, f32>,
    user_w: f32,
    show_w: f32,
    done_w: f32,
    choose_w: f32,
    got_w: f32,
    back_w: f32,
    undo_rect: Option<Rect>,
    filter_rects: [Rect; 4],
    /// The filter chips of the search as they were drawn, and the widths of the top hit's button and of "Show all".
    pills: Vec<Rect>,
    go_w: f32,
    more_w: f32,

    walls: Option<Vec<Option<Picture>>>,
    /// How far the row of desktops is scrolled sideways (a screen too narrow for all of them); None: as it opened, with the
    /// current desktop's tile in the middle of the row.
    desk_scroll: Option<f32>,
    /// A right click on a desktop's tile offers its picture (the bar's own desktops).
    desk_walls: bool,
    pictures: HashMap<String, Option<Picture>>,
    gen_seen: u32,
    last_hover: Option<i32>,
    /// When the grid last changed what it shows (its apps rise in again); `None`: stamped by the next frame.
    grid_t0: Option<u64>,
    /// No frame has been drawn yet: what is on the launcher then was there when it opened, however late that frame comes.
    fresh: bool,
    busy_until: u64,
}

/// The wheel over the grid: one movement is one page, however hard the wheel is spun or the touchpad swiped, and however long
/// either coasts. The next movement turns the next page; the other way answers at once.
#[derive(Clone, Copy, Debug, Default)]
struct WheelGate {
    /// The last event.
    last: u64,
    /// Whether the movement going on has turned a page, and which way.
    up: bool,
    done: bool,
}

impl WheelGate {
    /// Events closer together than this are one movement.
    const GAP_MS: u64 = 200;

    /// A wheel event came at `now` (ms), whether it completes a notch or not.
    fn seen(&mut self, now: u64) {
        if now.saturating_sub(self.last) >= Self::GAP_MS {
            self.done = false;
        }
        self.last = now;
    }

    /// A notch: whether it turns a page.
    fn turn(&mut self, up: bool) -> bool {
        let ok = !self.done || up != self.up;
        (self.up, self.done) = (up, true);
        ok
    }
}

/// Does an app's name match what was typed in the picker? Every word typed has to be in the name, in any order and case
/// ("code vis" finds "Visual Studio Code"); nothing typed matches every app.
fn picks(name: &str, q: &str) -> bool {
    let name = name.to_lowercase();
    q.split_whitespace().all(|w| name.contains(w))
}

/// From this slot on a folder of "All apps" is one of Windows' own Start menu, by its place in `StartPanel::win_dirs`.
const WIN_SLOT: usize = 1_000_000;

/// The name an app goes by in the tabs file.
fn key_of(app: &App) -> String {
    crate::wstr_of(&app.path)
}

/// A colour of the design that is the same on both styles (an app's tile).
fn raw(rgb: u32) -> Rgba {
    Rgba::new(((rgb >> 16) & 255) as f32 / 255.0, ((rgb >> 8) & 255) as f32 / 255.0, (rgb & 255) as f32 / 255.0, 1.0)
}

/// What a key does to the text of a field: a letter joins it (replacing all of it after Ctrl+A), backspace takes one off,
/// Ctrl+Backspace a word; no more than `max` characters.
pub(super) fn edit_text(text: &mut String, all: &mut bool, ch: char, max: usize) {
    let was_all = std::mem::replace(all, false);
    match ch {
        '\u{1}' => *all = !text.is_empty(),
        '\u{7f}' => {
            if was_all {
                text.clear();
            } else {
                let end = text.trim_end().len();
                text.truncate(text[..end].rfind(' ').map_or(0, |i| i + 1));
            }
        }
        '\u{8}' => {
            if was_all {
                text.clear();
            } else {
                text.pop();
            }
        }
        ch => {
            if was_all {
                text.clear();
            }
            if text.chars().count() < max {
                text.push(ch);
            }
        }
    }
}

/// `animation: .. backwards` of something that came in at `t0`, not at the opening (see `Frame::rise`).
fn rise_since(now: u64, t0: u64, delay: u32, dur: u32, ease: CubicBezier, dy: f32, k: f32) -> Rise {
    let (dur, delay) = anim::timing(style::anim(), dur, delay);
    if dur == 0 {
        return Rise { opacity: 1.0, dy: 0.0, k: 1.0 };
    }
    let t = (now.saturating_sub(t0) as f32 - delay as f32) / dur as f32;
    let e = ease.ease(t.clamp(0.0, 1.0));
    Rise { opacity: e, dy: anim::lerp(dy, 0.0, e), k: anim::lerp(k, 1.0, e) }
}

fn recent_kind(it: &Recent) -> usize {
    if it.dir {
        return 3;
    }
    let ext = std::path::Path::new(&it.path).extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    if ["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff"].contains(&ext.as_str()) { 2 } else { 1 }
}

/// The kinds the filters of the recent files stand for, in the design's order: all, folders, images, documents.
const FILTER_KIND: [usize; 4] = [0, 3, 2, 1];

impl StartPanel {
    /// The launcher over the machine's own apps, tabs and recent files. `side` and `bar`: where the bar is and how much of the
    /// screen it takes (DIPs); the launcher keeps clear of it.
    #[must_use]
    pub fn new(side: Side, bar: f32, desks: Vec<Desk>, can_add_desk: bool, on_desk: impl Fn(DeskPick) + 'static) -> Self {
        let data = Data { tabs: Tabs::load(), apps: None, recent: apps::recent(60), user: apps::user(), desks, can_add_desk, on_desk: Rc::new(on_desk) };
        let mut p = Self::with_data(data, side, bar);
        p.term = winrust_common::terminal::exe();
        p.claude = results::has_claude(|key| winrust_common::reg::exists(key, None), &p.base);
        (p.win, p.win_dir) = (style::START_FOLDERS.get(), apps::win_folder);
        // the Start button is at the left end of the bar by itself, or with all the buttons
        let left = style::style() != style::Style::Dock && (style::start_left() || style::align_left());
        // SAFETY: on the bar's thread, which opens its panels.
        p = p.compact_on(style::START_COMPACT.get(), left, unsafe { crate::glass::sheet() });
        p.removal = crate::uninstall::removal;
        (p.bar_pinned, p.bar_pin) = (crate::pins::launcher_pinned, crate::pins::launcher_toggle);
        p
    }

    /// The launcher over the data given (see [`Data::apps`]).
    #[must_use]
    pub fn with_data(data: Data, side: Side, bar: f32) -> Self {
        let screen = (1440.0, 900.0);
        let mut p = Self {
            tabs: data.tabs,
            fixed: data.apps.is_some(),
            base: data.apps.unwrap_or_default(),
            pinned: std::collections::HashSet::new(),
            win: false,
            win_dir: crate::start_demo::win_folder,
            win_dirs: Vec::new(),
            index: HashMap::new(),
            cells: Vec::new(),
            recent: data.recent,
            user: data.user,
            desks: data.desks,
            can_add_desk: data.can_add_desk,
            on_desk: data.on_desk,
            term: None,
            removal: |_| None,
            bar_pinned: |_| false,
            bar_pin: |_| {},
            query: String::new(),
            focus: false,
            all: false,
            tab: None,
            page: 0,
            wheel_gate: WheelGate::default(),
            picking: None,
            edit: Edit::None,
            menu: None,
            pending: None,
            ask: None,
            ask_lines: 2,
            folder: None,
            folder_was: None,
            folder_scroll: 0.0,
            title_w: 60.0,
            recent_view: false,
            recent_filter: 0,
            recent_scroll: 0,
            scope: None,
            found: query::Found::default(),
            spots: Vec::new(),
            heads: Vec::new(),
            list_h: 0.0,
            list_scroll: 0.0,
            files_seen: String::new(),
            cmd_seen: 0,
            sel: 0,
            alt: None,
            claude: false,
            demo_on: 0b11, // Bluetooth and Wi-Fi, as the design has them
            reread_at: 0,
            drag: None,
            kid: None,
            chip_drag: None,
            row_t0: None,
            edge_t0: None,
            toast: None,
            pulse: None,
            tabs_scroll: 0.0,
            keys: std::cell::Cell::new(false),
            last_tab_click: None,
            screen,
            side,
            bar,
            compact: false,
            left: false,
            glass: None,
            px: 1.0,
            lay: Lay::new(screen, side, bar, true),
            chips: Vec::new(),
            add_chip: Rect::new(0.0, 0.0, 0.0, 0.0),
            chips_w: 0.0,
            widths: HashMap::new(),
            wraps: HashMap::new(),
            user_w: 150.0,
            show_w: 76.0,
            done_w: 72.0,
            choose_w: 124.0,
            got_w: 62.0,
            back_w: 96.0,
            undo_rect: None,
            filter_rects: [Rect::new(0.0, 0.0, 0.0, 0.0); 4],
            pills: Vec::new(),
            go_w: 92.0,
            more_w: 64.0,
            walls: None,
            desk_scroll: None,
            desk_walls: false,
            pictures: HashMap::new(),
            gen_seen: 0,
            last_hover: None,
            grid_t0: None,
            fresh: true,
            busy_until: 0,
        };
        // Start opens on what stands first in the row
        p.tab = p.tabs.row()[0];
        p.relay();
        p.update();
        p.claude = p.fixed && p.base.iter().any(|a| a.name == "Claude"); // the made-up machine has it among its apps
        p
    }

    /// How much of the screen the bar takes on its side, in DIPs: the launcher covers the rest.
    #[must_use]
    pub fn bar_room(a: &super::panel::Anchor, scale: f32) -> f32 {
        let (bar, (ox, oy), (sw, sh)) = (a.bar, a.origin, a.screen);
        let px = match a.side {
            Side::Bottom => oy + sh - bar.1,
            Side::Left => bar.2 - ox,
            Side::Right => ox + sw - bar.0,
        };
        (px.max(0) as f32 / scale).min(sh as f32 / scale / 2.0)
    }

    // ---- what is shown ----

    /// The field searches for something to start; in the picker it only narrows the apps to choose from (see `fill`).
    fn searching(&self) -> bool {
        self.picking.is_none() && !self.query.trim().is_empty()
    }

    fn place(&self) -> tabs::Place {
        self.tab.map_or(tabs::Place::All, tabs::Place::Tab)
    }

    /// The onboarding card stands in for the recent files until it is dismissed.
    fn welcome(&self) -> bool {
        !self.tabs.seen && self.picking.is_none()
    }

    fn relay(&mut self) {
        self.lay = if self.compact {
            // the row of recent files gives its room to the apps while there is nothing to show in it
            let shelf = self.picking.is_none() && (self.welcome() || !self.recent.is_empty());
            Lay::compact(self.screen, self.side, self.bar, self.left, shelf, self.px)
        } else {
            Lay::new(self.screen, self.side, self.bar, !self.desks.is_empty())
        };
        self.lay_chips();
    }

    /// The compact size: what the card shows under the grid has changed, and with it how many rows the grid has.
    fn refit(&mut self) {
        if self.compact {
            self.relay();
            self.page = self.page.min(self.pages() - 1);
        }
    }

    fn is_compact(&self) -> bool {
        self.lay.card.is_some()
    }

    /// Takes the app list from the machine (unless the data is fixed) and lays the grid out again.
    fn update(&mut self) {
        self.gen_seen = apps::GEN.load(std::sync::atomic::Ordering::Relaxed);
        if !self.fixed {
            // what the user pinned to Start stands first, then ours, the default browser and the built-ins with a glyph, then every other app A to Z
            let mut base = apps::pinned();
            self.pinned = base.iter().map(|a| key_of(a).to_lowercase()).collect();
            let pinned: std::collections::HashSet<Vec<u16>> = base.iter().map(|a| a.path.clone()).collect();
            base.extend(apps::launcher_all().into_iter().filter(|a| !pinned.contains(&a.path)));
            self.base = base;
        }
        let order = self.tabs.arranged(&self.base_order());
        self.base = order.into_iter().map(|i| self.base[i].clone()).collect();
        self.reindex();
        self.fill();
        if self.searching() {
            self.refound();
        }
    }

    fn reindex(&mut self) {
        self.index = self.base.iter().enumerate().map(|(i, a)| (key_of(a).to_lowercase(), i)).collect();
    }

    /// The apps of "All apps" as they stand, as the tabs file has them: each and whether it is pinned to Start.
    fn base_order(&self) -> Vec<(String, bool)> {
        self.base.iter().map(key_of).map(|id| { let pin = self.pinned.contains(&id.to_lowercase()); (id, pin) }).collect()
    }

    /// The folders of Windows' Start menu for "All apps": every one with two free apps or more. An app is free when no folder of the
    /// user's has it, the user has not taken it out, and it is not pinned to Start.
    fn windows_folders(&self) -> Vec<(String, Vec<usize>)> {
        let mut out: Vec<(String, Vec<usize>)> = Vec::new();
        if !self.win {
            return out;
        }
        let own: std::collections::HashSet<String> = self.tabs.all.iter().filter_map(|it| if let Item::Folder(f) = it { Some(&f.apps) } else { None }).flatten().map(|a| a.to_lowercase()).collect();
        for (i, a) in self.base.iter().enumerate() {
            let id = key_of(a);
            if self.pinned.contains(&id.to_lowercase()) {
                continue;
            }
            let Some(name) = (self.win_dir)(a).filter(|_| !own.contains(&id.to_lowercase()) && !self.tabs.is_loose(&id)) else { continue };
            match out.iter_mut().find(|f| f.0.eq_ignore_ascii_case(&name)) {
                Some(f) => f.1.push(i),
                None => out.push((name, vec![i])),
            }
        }
        out.retain(|f| f.1.len() > 1);
        out
    }

    /// The names of the apps of the Windows folder in `slot`, as the tabs file has them; `None` for a folder of the user's.
    fn win_apps(&self, slot: usize) -> Option<(String, Vec<String>)> {
        let (name, apps) = self.win_dirs.get(slot.checked_sub(WIN_SLOT)?)?;
        Some((name.clone(), apps.iter().map(|&i| key_of(&self.base[i])).collect()))
    }

    /// The slot of a folder to change: a folder of Windows becomes the user's own first.
    fn own_slot(&mut self, slot: usize) -> usize {
        match self.win_apps(slot) {
            Some((name, apps)) => self.tabs.adopt(&name, apps),
            None => slot,
        }
    }

    /// The cells of the grid for the tab that is shown.
    fn fill(&mut self) {
        self.win_dirs = self.windows_folders();
        let by_name = |id: &str| self.index.get(&id.to_lowercase()).copied();
        self.tab = self.tab.filter(|&t| t < self.tabs.tabs.len());
        self.picking = self.picking.filter(|&t| t < self.tabs.tabs.len());
        self.cells = if self.picking.is_some() {
            let q = self.query.trim().to_lowercase();
            self.base.iter().filter(|a| picks(&a.name, &q)).cloned().map(Cell::App).collect()
        } else if let Some(t) = self.tab {
            let app = |id: &String| by_name(id).map(|i| self.base[i].clone());
            self.tabs.tabs[t]
                .items
                .iter()
                .enumerate()
                .filter_map(|(slot, it)| match it {
                    Item::App(a) => app(a).map(Cell::App),
                    Item::Folder(f) => {
                        let apps: Vec<App> = f.apps.iter().filter_map(app).collect();
                        (!apps.is_empty()).then(|| Cell::Folder { slot, name: f.name.clone(), apps })
                    }
                })
                .collect()
        } else {
            // "All apps": every app where the app list has it; a folder stands where the first of its apps would, and they
            // are not listed loose
            let mut folders: Vec<(usize, Cell)> = Vec::new();
            let mut inside = std::collections::HashSet::new();
            for (slot, it) in self.tabs.all.iter().enumerate() {
                let Item::Folder(f) = it else { continue };
                let at: Vec<usize> = f.apps.iter().filter_map(|a| by_name(a)).filter(|i| !inside.contains(i)).collect();
                let Some(&first) = at.iter().min() else { continue };
                inside.extend(at.iter().copied());
                folders.push((first, Cell::Folder { slot, name: f.name.clone(), apps: at.iter().map(|&i| self.base[i].clone()).collect() }));
            }
            // and the folders of Windows' Start menu the same way, with the apps no folder of the user's has
            for (k, (name, at)) in self.win_dirs.iter().enumerate() {
                inside.extend(at.iter().copied());
                folders.push((at[0], Cell::Folder { slot: WIN_SLOT + k, name: name.clone(), apps: at.iter().map(|&i| self.base[i].clone()).collect() }));
            }
            let mut out = Vec::with_capacity(self.base.len());
            for (i, a) in self.base.iter().enumerate() {
                out.extend(folders.iter().filter(|(first, _)| *first == i).map(|(_, c)| c.clone()));
                if !inside.contains(&i) {
                    out.push(Cell::App(a.clone()));
                }
            }
            out
        };
        self.refit(); // the picker has more rows
        self.page = self.page.min(self.pages() - 1);
        if let Some(slot) = self.folder
            && self.folder_cell(slot).is_none()
        {
            self.folder = None;
        }
        if !self.fixed {
            // every page's icons start loading now, this page first: paging must never wait for the shell
            let paths: Vec<Vec<u16>> = self.cells.iter().flat_map(|c| match c {
                Cell::App(a) => std::slice::from_ref(a),
                Cell::Folder { apps, .. } => apps.as_slice(),
            }).map(|a| a.path.clone()).collect();
            let from = (self.page * self.lay.per_page()).min(paths.len());
            apps::warm_icons(paths[from..].iter().chain(&paths[..from]).cloned());
        }
        self.lay_chips();
    }

    fn pages(&self) -> usize {
        self.cells.len().div_ceil(self.lay.per_page()).max(1)
    }

    fn folder_cell(&self, slot: usize) -> Option<(usize, &str, &[App])> {
        self.cells.iter().enumerate().find_map(|(i, c)| match c {
            Cell::Folder { slot: s, name, apps } if *s == slot => Some((i, name.as_str(), apps.as_slice())),
            _ => None,
        })
    }

    /// Shows another tab (`None`: "All apps"): its apps rise in from the first page.
    fn show_tab(&mut self, tab: Option<usize>) {
        (self.tab, self.page, self.folder, self.grid_t0, self.scope) = (tab, 0, None, None, None);
        self.keys.set(false);
        // what was typed belonged to what was shown before: the picker's narrowing must not turn into a search when it closes
        self.query.clear();
        self.all = false;
        self.fill();
    }

    fn set_query(&mut self, q: String) {
        let began = self.query.trim().is_empty();
        self.query = q;
        (self.sel, self.list_scroll) = (0, 0.0);
        self.folder = None;
        if self.picking.is_some() {
            self.page = 0;
            self.fill();
            return;
        }
        if !self.fixed {
            if began {
                crate::quick::refresh(); // the switches among the settings say how they stand
            }
            apps::find_loose_exes(&self.query);
            find::ask_files(&self.query);
            results::ask_command(&self.query);
        }
        self.found();
    }

    fn say(&mut self, text: String, undo: Option<(usize, tabs::Tab)>) {
        self.toast = Some(Toast { text, undo, t0: None, still: false });
    }

    /// "All apps" with or without the folders of Windows' own Start menu (the renders and the tests; [`Self::new`] asks the setting).
    #[must_use]
    pub fn windows_folders_on(mut self, on: bool) -> Self {
        self.win = on;
        self.fill();
        self
    }

    /// The compact size, or the full one (the renders and the tests; [`Self::new`] asks the settings). `left`: the Start button
    /// stands at the left end of the bar; `glass`: the card is of the bar's glass.
    #[must_use]
    pub fn compact_on(mut self, on: bool, left: bool, glass: Option<Glass>) -> Self {
        (self.compact, self.left, self.glass) = (on, left, glass);
        self.relay();
        self.fill();
        self
    }

    /// The screen it opens on, before it opens (the renders, whose states are placed by where things stand).
    #[must_use]
    pub fn on_screen(mut self, screen: (f32, f32)) -> Self {
        self.fit(screen);
        self
    }

    /// A picture of desktop `i`'s tile with its menu open (the renders).
    #[must_use]
    pub fn desk_menu(mut self, i: usize) -> Self {
        self.desk_walls = true;
        if let Some(r) = self.desk_rects().0.get(i).copied() {
            self.open_menu(MenuOf::Desk(i), (r.x + 20.0, r.y + r.h - 12.0));
        }
        self
    }

    /// A right click on a desktop's tile offers to choose its picture (the bar's own desktops, which can have one each).
    #[must_use]
    pub fn desk_walls(mut self, on: bool) -> Self {
        self.desk_walls = on;
        self
    }
}

#[cfg(test)]
mod tests;
