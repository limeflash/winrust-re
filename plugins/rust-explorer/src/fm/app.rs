//! The window's side of the file manager: the events of `winrust-ui` (pointer, wheel, keys, text, messages from workers, drops) become
//! what the model does. Nothing here knows of an `HWND`; the keys that are listed at the top of `main.rs` are all here.
use std::path::PathBuf;

use winrust_common::{t, tf};
use winrust_ui::{
    anim::now_ms,
    core::{App, DropFx},
    frame::{Button, Cx, Id, Mods},
    gfx::{Canvas, Rect},
    widgets::{
        field,
        overlay::Dialog,
        field_model::Ev,
        list::{ColItem, col_of, grid_key_grouped, list_key, row_of},
        overlay::TOAST_UNDO,
        scroll::{bar_down, bar_drag, bar_id, bar_up, wheel},
    },
};

use super::{
    backend::{BinDone, BinItem, Do, Found, How, JobEnd, NewType},
    jobview::Bar,
    live::{MSG_BIN_DONE, MSG_BIN_ITEMS, MSG_CONFLICT, MSG_DONE, MSG_FOUND, MSG_NEWTYPES, MSG_TAKETAB, MSG_DRAG_DONE, MSG_MENU_OWN, MSG_BACK, MSG_FORWARD, MSG_NET, MSG_NEWTAB, MSG_TAB_HOP,MSG_OPEN,MSG_OPENED, MSG_REGISTER, MSG_PLACES, MSG_CLIPCUE, MSG_SAY, MSG_RELOAD, MSG_RENAME, MSG_THUMB, MSG_TICK, MSG_WATCH, ThumbMsg},
    model::*,
};

const VK_BACK: u32 = 0x08;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_SPACE: u32 = 0x20;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_INSERT: u32 = 0x2D;
const VK_DELETE: u32 = 0x2E;
const VK_D: u32 = 0x44;
const VK_Y: u32 = 0x59;
const VK_Z: u32 = 0x5A;
const VK_F2: u32 = 0x71;
const VK_F3: u32 = 0x72;
const VK_F4: u32 = 0x73;
const VK_F5: u32 = 0x74;
const VK_F10: u32 = 0x79;
const VK_F11: u32 = 0x7A;
const VK_APPS: u32 = 0x5D;
/// How long files dragged over a tab wait there before the tab is shown.
const TAB_DWELL_MS: u64 = 700;

impl Fm {
    fn rows_in_view(&self) -> usize {
        self.geo.rows_per_page.max(1)
    }

    /// A key for the list (and the window's own keys); true when it was used.
    fn list_keys(&mut self, vk: u32, m: Mods, cx: &mut Cx) -> bool {
        let ctrl = m.ctrl && !cx.alt;
        let (shift, alt) = (m.shift, cx.alt);
        let n = self.rows.len();
        // Alt: the history and Properties (the old window took them before the list could)
        if alt {
            match vk {
                VK_LEFT => self.back(cx),
                VK_RIGHT => self.forward(cx),
                VK_UP => self.up(cx),
                VK_RETURN => self.props(),
                VK_D => self.addr_begin(cx), // Alt+D: the address box, as in Explorer (#781)
                _ => return false,
            }
            return true;
        }
        // the keys of the list only: a box that has the focus keeps Ctrl+D (and the clipboard's Insert pairs) to itself
        let in_box = matches!(cx.focus, Some(ID_ADDR | ID_SEARCH | ID_REN));
        match vk {
            VK_F3 => self.search_focus(cx), // F3: the search box, as in Explorer (#781)
            VK_F11 => self.toggle_full(cx),
            // Ctrl+Insert copies and Shift+Insert pastes (#670); Ctrl+D deletes to the Recycle Bin (#678)
            VK_INSERT if ctrl && !in_box => self.copy(false, cx),
            VK_INSERT if shift && !ctrl && !in_box => self.paste(),
            VK_D if ctrl && !shift && !in_box => self.delete_or_purge(false, cx),
            // Ctrl+Z / Ctrl+Y: undo and redo the file operations of this program (it refuses rather than overwrite, #728, #923)
            VK_Z if ctrl && !shift && !in_box => self.be.run(self.hwnd, Do::Undo),
            VK_Y if ctrl && !shift && !in_box => self.be.run(self.hwnd, Do::Redo),
            // Ctrl+Shift+1..4: extra large, large, medium and small icons, 6: the details (the numbers of Explorer's views, #780)
            0x31..=0x34 | 0x36 if ctrl && shift && !in_box => self.set_size(if vk == 0x36 { None } else { Some(0x34 - vk as usize) }, cx),
            VK_RETURN => {
                if let Some(i) = self.current() {
                    self.open_row(i, false, cx);
                }
            }
            VK_BACK => self.up(cx),
            VK_F2 => {
                if let Some(i) = self.current() {
                    self.rename_begin(i, cx);
                }
            }
            VK_DELETE => self.delete_or_purge(shift, cx),
            VK_F5 => self.reload(cx),
            VK_F4 => self.addr_begin(cx),
            VK_ESCAPE => {
                if self.be.busy() {
                    self.be.run(self.hwnd, Do::JobCancel);
                } else if !self.fails.is_empty() {
                    self.fail_close();
                } else if self.searching() || self.bin_filtering() {
                    self.clear_search(cx);
                } else {
                    self.list.sel.clear();
                }
            }
            VK_SPACE if !ctrl => {
                // a quick look at the picked file; with nothing to open the preview pane is shown or hidden
                self.skip_space = true;
                match self.one().filter(|&i| !self.rows[i].dir && !self.virtual_dir()) {
                    Some(i) => {
                        let p = self.row_path(i);
                        self.start_file(p, cx);
                    }
                    None => self.toggle_pv(cx),
                }
            }
            VK_APPS => self.item_or_folder_menu_from_key(cx),
            VK_F10 if shift => self.item_or_folder_menu_from_key(cx),
            // Ctrl+Shift+C: Copy as path, as Explorer has it (after upstream v0.8.4)
            0x43 if ctrl && shift => {
                if !self.sel_paths().is_empty() {
                    self.item_command(super::ops::I_COPY_PATH, cx);
                }
            }
            0x43 if ctrl => self.copy(false, cx),
            0x58 if ctrl => self.copy(true, cx),
            0x56 if ctrl => self.paste(),
            // Ctrl+N: another tab, like the + button; Ctrl+Shift+N: a new folder, as Explorer has it (after upstream v0.8.2)
            0x4E if ctrl && !shift => self.tab_new(cx),
            0x4E if ctrl => self.new_entry(true, cx),
            0x54 if ctrl => self.tab_new(cx),
            0x57 if ctrl && !shift => self.close_tab_or_window(cx),
            VK_TAB if ctrl => self.tab_next(shift, cx),
            0x4D if ctrl => self.toggle_view(cx),
            0x4C if ctrl => self.addr_begin(cx),
            0x46 if ctrl => self.search_focus(cx),
            0x48 if ctrl => {
                self.hidden = !self.hidden;
                self.reload(cx);
            }
            _ => {
                let used = if self.view == View::Icons {
                    let lines = self.geo.lines_per_page;
                    let heads = self.headings();
                    grid_key_grouped(&mut self.list, vk, shift, ctrl, n, lines, &heads)
                } else {
                    let per = self.rows_in_view();
                    list_key(&mut self.list, vk, shift, ctrl, n, per)
                };
                return used;
            }
        }
        true
    }

    /// Ctrl+W: closes the shown tab, and the window when it was the last one (#371). Once per press: a held key repeats, and would run
    /// through every tab and then close the window. (The tab's cross and a middle click keep the last tab: they call `tab_close`.)
    fn close_tab_or_window(&mut self, cx: &mut Cx) {
        if cx.repeat {
            return;
        }
        if self.tabs.len() > 1 {
            self.tab_close(self.active, cx);
        } else {
            cx.close_window();
        }
    }

    fn item_or_folder_menu_from_key(&mut self, cx: &mut Cx) {
        if self.list.sel.is_empty() {
            let at = Rect::new(self.geo.content.x + 40.0, self.geo.content.y + 60.0, 0.0, 0.0);
            self.folder_menu(at, cx);
            return;
        }
        // from the keyboard the menu opens at the lower middle of the picked row
        let at = self
            .list
            .cursor
            .and_then(|i| self.geo.row_rect(i))
            .map(|r| (r.cx(), r.y + r.h - 10.0));
        self.item_menu(at, cx);
    }

    /// Typed text: the focused box takes it, otherwise it is a name being typed to jump to.
    fn typed(&mut self, s: &str, cx: &mut Cx) {
        let now = now_ms();
        match cx.focus {
            Some(ID_ADDR) => {
                field::text(&mut self.addr, s, now);
                self.addr_bad = false;
            }
            Some(ID_SEARCH) => {
                field::text(&mut self.srch, s, now);
                self.bin_follow_box(cx);
            }
            Some(ID_REN) => {
                if let Some(r) = self.ren.as_mut() {
                    field::text(&mut r.field, s, now);
                }
            }
            // ` opens a terminal in the folder shown (the character, so it is this key in any layout that has it)
            _ if s == "`" => {
                if !cx.repeat && !self.virtual_dir() && !self.in_zip() {
                    self.be.run(self.hwnd, Do::Terminal(self.dir.clone()));
                }
            }
            _ => {
                if self.skip_space && s == " " {
                    self.skip_space = false;
                    return;
                }
                self.skip_space = false;
                let n = self.rows.len();
                for ch in s.chars() {
                    let names: Vec<String> = (0..n).map(|i| self.shown_name(i)).collect();
                    if self.list.typeahead(ch, now, n, |i| names.get(i).cloned()).is_some() {
                        self.list.shown = None;
                    }
                }
            }
        }
    }

    fn row_at_id(&self, id: Id) -> Option<usize> {
        row_of(ID_LIST, id).filter(|&i| i < self.rows.len() && id < ID_LIST + 2 + self.rows.len() as Id)
    }

    /// A tab dragged over its neighbours takes their place.
    fn drag_tab(&mut self, x: f32) {
        let Some(i) = self.tab_drag else { return };
        let target = self.geo.tabs.iter().position(|r| x >= r.x && x < r.x + r.w);
        if let Some(j) = target.filter(|&j| j != i) {
            self.tabs.swap(i, j);
            self.tab_mem.resize_with(self.tabs.len(), || None);
            self.tab_mem.swap(i, j);
            if self.active == i {
                self.active = j;
            } else if self.active == j {
                self.active = i;
            }
            self.tab_drag = Some(j);
        }
    }

    /// The folder that files with no place on disk (a mail attachment) dropped at `(x, y)` would be written into.
    pub(super) fn virtual_target(&self, x: f32, y: f32) -> Option<PathBuf> {
        self.drop_at(x, y).filter(|d| !matches!(d, DropAt::Program(..))).map(|d| self.drop_path(&d)).filter(|p| *p != pc_dir() && *p != bin_dir())
    }

    /// The pointer moved with a tab in its hand: along the strip the tab changes places, far from it the tab is on its way out.
    fn move_tab(&mut self, x: f32, y: f32) {
        self.tab_at = (x, y);
        self.tab_out = self.tabs.len() > 1 && (y > super::draw::CAPTION_H + 48.0 || y < -48.0 || x < -48.0 || x > self.geo.size.0 + 48.0);
        if !self.tab_out {
            self.drag_tab(x);
        }
    }

    /// Where a drop at `(x, y)` would land, if anywhere: a crumb or place, a folder row, or the folder shown.
    fn drop_at(&self, x: f32, y: f32) -> Option<DropAt> {
        // a tab takes files into its own folder (the shown one is the folder shown: a drop there is a drop "here")
        if let Some(i) = self.geo.tabs.iter().position(|r| r.contains(x, y)) {
            return self.tab_dir(i).map(|p| DropAt::Tab(i, p));
        }
        if let Some((_, _, p)) = self.geo.crumbs.iter().find(|(_, r, _)| r.contains(x, y)) {
            // the last crumb is the folder shown
            if *p != self.dir && *p != pc_dir() {
                return Some(DropAt::Place(p.clone()));
            }
            return None;
        }
        if let Some((_, p)) = self.geo.places.iter().find(|(r, _)| r.contains(x, y)) {
            return Some(DropAt::Place(p.clone()));
        }
        // (a folder of the bin's list is a deleted one: nothing goes into it)
        if let Some((_, i)) = self.geo.rows.iter().find(|(r, i)| r.contains(x, y) && !self.at_bin() && self.rows.get(*i).is_some_and(|r| r.dir)) {
            return Some(DropAt::Row(*i, self.row_path(*i)));
        }
        if !self.virtual_dir()
            && !self.in_zip()
            && let Some((_, i)) = self.geo.rows.iter().find(|(r, i)| r.contains(x, y) && self.rows.get(*i).is_some_and(|r| is_program(&r.name)))
        {
            return Some(DropAt::Program(*i, self.row_path(*i)));
        }
        if self.geo.content.contains(x, y) && !self.virtual_dir() && !self.in_zip() && !self.searching() {
            return Some(DropAt::Here);
        }
        None
    }

    fn drop_path(&self, d: &DropAt) -> PathBuf {
        match d {
            DropAt::Place(p) | DropAt::Row(_, p) | DropAt::Program(_, p) | DropAt::Tab(_, p) => p.clone(),
            DropAt::Here => self.dir.clone(),
        }
    }

    /// The folder files dropped on tab `i` go into: the one it holds (the shown tab holds the folder shown). None for This PC, the
    /// Recycle Bin and what is inside an archive: nothing goes into those.
    fn tab_dir(&self, i: usize) -> Option<PathBuf> {
        let p = if i == self.active { self.dir.clone() } else { self.tabs.get(i)?.clone() };
        (p != pc_dir() && p != bin_dir() && crate::zipx::split_zip(&p).is_none()).then_some(p)
    }

    /// Files are dragged over `(x, y)` at `now` (ms): the tab they have stayed over, that is not the shown one, for as long as it takes to
    /// open it; once for a stay.
    pub fn tab_dwell_due(&mut self, x: f32, y: f32, now: u64) -> Option<usize> {
        let over = self.geo.tabs.iter().position(|r| r.contains(x, y)).filter(|&i| i != self.active);
        let Some(i) = over else {
            self.tab_dwell = None;
            return None;
        };
        match self.tab_dwell {
            Some((j, t)) if j == i && t != u64::MAX => {
                if now.saturating_sub(t) < TAB_DWELL_MS {
                    return None;
                }
                self.tab_dwell = Some((i, u64::MAX));
                Some(i)
            }
            Some((j, _)) if j == i => None,
            _ => {
                self.tab_dwell = Some((i, now));
                None
            }
        }
    }

    /// The first message after a drag that started here finished.
    fn drag_over_done(&mut self) {
        self.dragging = false;
        self.press = None;
    }

    fn open_folder_menu_at_pointer(&mut self, x: f32, y: f32, cx: &mut Cx) {
        self.folder_menu(Rect::new(x, y, 0.0, 0.0), cx);
    }
}

impl App for Fm {
    fn title(&self) -> String {
        self.title.clone()
    }

    fn min_size(&self) -> (f32, f32) {
        (680.0, 420.0)
    }

    fn caption_height(&self) -> f32 {
        super::draw::CAPTION_H
    }

    fn start(&mut self, hwnd: isize) {
        self.hwnd = hwnd;
        self.be.run(hwnd, Do::Start);
        // the window was opened on the Recycle Bin: it is read now that there is a window to hand it to
        if self.bin_wait {
            let _ = self.be.bin_items(hwnd, self.bin_seq);
        }
        // the folder was listed before the window was there: it is watched for the window now
        if !self.virtual_dir() && !self.searching() {
            self.be.run(hwnd, Do::Navigated(self.dir.clone()));
        }
    }

    fn demo_clicks(&self) -> Vec<Id> {
        match self.hook {
            Hook::None => Vec::new(),
            _ => vec![ID_DEMO],
        }
    }

    fn draw(&mut self, c: &mut Canvas<'_>, f: &mut winrust_ui::frame::Frame<'_>) {
        self.paint(c, f);
    }

    fn down(&mut self, id: Id, b: Button, x: f32, y: f32, cx: &mut Cx) {
        let now = now_ms();
        self.pointer_down_on(id, cx);
        // a click leaves the keys with the list: Enter and Space open the selected file, they do not press the chip or button once more
        // (one that Tab went to still is pressed by them; a text box keeps what is typed)
        if b == Button::Left && id < ID_LIST && !matches!(id, ID_ADDR | ID_SEARCH | ID_REN) {
            cx.focus(ID_LIST);
        }
        if let Some(i) = self.row_at_id(id) {
            match b {
                Button::Left => {
                    self.list.press(i, cx.mods.ctrl, cx.mods.shift);
                    // a press with the mouse never scrolls its own row into view: the row would slide from under the pointer before the
                    // second click of a double click, which would land on its neighbour (the keys still bring the cursor into view)
                    self.list.shown = self.list.cursor;
                    self.press = Some((i, x, y));
                }
                Button::Right => {
                    if !self.list.sel.contains(&i) {
                        self.list.click(i, false, false);
                    }
                }
                Button::Middle => {}
            }
        } else if id == bar_id(ID_LIST) {
            bar_down(&mut self.list.scroll, y, now);
        } else if id == bar_id(ID_SIDE) {
            bar_down(&mut self.side, y, now);
        } else if self.job_bar(id, Bar::Down(y)) {
        } else if id == ID_SIDE_GRIP {
            self.side_grab = true;
        } else if (ID_PLACE..ID_PLACE + MAX_PLACES as Id).contains(&id) {
            // a pin of Quick access may be dragged to another place of the list (#692); the click is the release's, as any
            self.pin_moved = false;
            let k = (id - ID_PLACE) as usize;
            if b == Button::Left && self.pin_moves(k) {
                self.pin_press = Some((k, x, y));
            }
        } else if let Some(ColItem::Grip(k)) = col_of(ID_COLS, id) {
            self.cols.grip_down(k, x);
        } else if id == ID_ADDR {
            self.addr.mouse_down(x, cx.mods.shift, now);
        } else if id == ID_SEARCH {
            self.srch.mouse_down(x, cx.mods.shift, now);
        } else if id == ID_REN {
            if let Some(r) = self.ren.as_mut() {
                r.field.mouse_down(x, cx.mods.shift, now);
            }
        } else if (ID_TAB..ID_TAB + MAX_TABS as Id).contains(&id) && b == Button::Left {
            self.tab_drag = Some((id - ID_TAB) as usize);
        } else if id == ID_LIST && b == Button::Left && !cx.mods.ctrl && !cx.mods.shift {
            // a press on empty space of the list lets go of the selection
            self.list.sel.clear();
        }
        cx.invalidate();
    }

    fn drag(&mut self, id: Id, x: f32, y: f32, cx: &mut Cx) {
        let now = now_ms();
        if id == bar_id(ID_LIST) {
            bar_drag(&mut self.list.scroll, y, now);
        } else if id == bar_id(ID_SIDE) {
            bar_drag(&mut self.side, y, now);
        } else if self.job_bar(id, Bar::Drag(y)) {
        } else if id == ID_SIDE_GRIP {
            self.side_w = super::draw::clamp_side(x, self.geo.size.0).round();
        } else if matches!(col_of(ID_COLS, id), Some(ColItem::Grip(_))) {
            self.cols.grip_drag(x);
        } else if id == ID_ADDR {
            self.addr.mouse_drag(x, now);
        } else if id == ID_SEARCH {
            self.srch.mouse_drag(x, now);
        } else if id == ID_REN {
            if let Some(r) = self.ren.as_mut() {
                r.field.mouse_drag(x, now);
            }
        } else if self.tab_drag.is_some() {
            self.move_tab(x, y);
        } else if let Some((k, px, py)) = self.pin_press
            && id == ID_PLACE + k as Id
            && (self.pin_moved || winrust_ui::widgets::list_model::drag_threshold(x - px, y - py))
        {
            self.pin_moved = true;
            // over the sidebar the gap shows; off it the drop is cancelled
            self.pin_gap = if (0.0..super::draw::clamp_side(self.side_w, self.geo.size.0)).contains(&x) { Some(self.pin_gap_at(k, y)) } else { None };
        } else if let (Some((i, px, py)), false) = (self.press, self.dragging)
            && row_of(ID_LIST, id) == Some(i)
            && winrust_ui::widgets::list_model::drag_threshold(x - px, y - py)
        {
            // the rows are dragged out: the press was no click
            self.list.drop_held();
            self.dragging = true;
            if !self.list.sel.contains(&i) {
                self.list.click(i, false, false);
            }
            // the bin's rows are dragged as their `$R` files: dropped on a folder of ours they are put back there (not elsewhere: `sh::drag`)
            let paths = if self.at_bin() { self.bin_drag_paths(i) } else { self.sel_paths() };
            if !paths.is_empty() {
                self.be.run(self.hwnd, Do::Drag(paths));
            }
        }
        cx.invalidate();
    }

    fn release(&mut self, id: Id, cx: &mut Cx) {
        if id == bar_id(ID_LIST) {
            bar_up(&mut self.list.scroll);
        } else if id == bar_id(ID_SIDE) {
            bar_up(&mut self.side);
        } else if self.job_bar(id, Bar::Up) {
        } else if id == ID_SIDE_GRIP {
            self.side_grab = false;
            self.be.set_setting("nav", &format!("{}", self.side_w.round() as i32));
        } else if let Some((k, ..)) = self.pin_press
            && id == ID_PLACE + k as Id
        {
            self.pin_drop(k);
        } else if matches!(col_of(ID_COLS, id), Some(ColItem::Grip(_))) {
            self.cols.grip_up();
        } else if id == ID_ADDR {
            self.addr.mouse_up();
        } else if id == ID_SEARCH {
            self.srch.mouse_up();
        } else if id == ID_REN
            && let Some(r) = self.ren.as_mut()
        {
            r.field.mouse_up();
        }
        if let Some(i) = self.tab_drag.take()
            && std::mem::take(&mut self.tab_out)
        {
            self.tab_tear(i, cx);
        }
        if !self.dragging {
            self.press = None;
        }
        cx.invalidate();
    }

    fn cancel(&mut self, id: Id, cx: &mut Cx) {
        // the carried pin and tab go back to their places; the rest lets go as on a release
        (self.pin_press, self.pin_gap, self.pin_moved, self.tab_drag, self.tab_out) = (None, None, false, None, false);
        self.release(id, cx);
    }

    fn click(&mut self, id: Id, b: Button, x: f32, y: f32, cx: &mut Cx) {
        if let Some(i) = self.row_at_id(id) {
            match b {
                Button::Left => {
                    self.list.lift(i);
                    self.list.shown = self.list.cursor;
                    self.click_paths[0] = self.click_paths[1].take();
                    self.click_paths[1] = Some(self.row_path(i));
                    // single-click mode: the press that was no drag and no Ctrl / Shift selection opens the row (#139)
                    if self.be.single_click() && !cx.mods.ctrl && !cx.mods.shift && !self.dragging && self.ren.is_none() {
                        self.open_row(i, false, cx);
                        self.settle(cx);
                    }
                }
                Button::Middle => {
                    if self.rows.get(i).is_some_and(|r| r.dir) {
                        self.open_row(i, true, cx);
                    }
                }
                Button::Right => self.item_menu(None, cx),
            }
            cx.invalidate();
            return;
        }
        match id {
            ID_DEMO => match self.hook {
                Hook::ItemMenu => {
                    // the menu of the picked row, where the design puts it (420, 300)
                    self.item_menu_own(Some((420.0, 300.0)), cx);
                }
                Hook::FolderMenu => self.open_folder_menu_at_pointer(640.0, 520.0, cx),
                Hook::NewMenu => cx.menu(TAG_FOLDER, self.new_items(), Rect::new(640.0, 300.0, 0.0, 0.0)),
                Hook::ViewMenu => cx.menu(TAG_FOLDER, self.view_items(), Rect::new(640.0, 300.0, 0.0, 0.0)),
                Hook::EmptyAsk => self.bin_empty_ask(cx),
                Hook::PurgeAsk => self.delete_or_purge(true, cx),
                Hook::PlaceMenu => self.place_menu(3, (150.0, 300.0), cx),
                Hook::StartFailed => cx.toast(crate::openwith::could_not_start("Sublime Text"), None),
                Hook::CloseAsk => _ = self.close(cx),
                Hook::None => {}
            },
            ID_BACK => self.back(cx),
            ID_FWD => self.forward(cx),
            ID_UP => self.up(cx),
            ID_ADDR_PILL => {
                if b == Button::Left && !self.addr_edit {
                    self.addr_begin(cx);
                }
            }
            i if i == ID_SEARCH + 1 => {
                self.clear_search(cx);
                cx.focus(ID_SEARCH);
            }
            ID_VIEW => self.set_view(View::List, cx),
            i if i == ID_VIEW + 1 => self.set_view(View::Icons, cx),
            ID_PV => self.toggle_pv(cx),
            ID_MORE => {
                let r = self.geo.more;
                self.folder_menu(r, cx);
            }
            ID_NEWTAB => self.tab_new(cx),
            ID_REFRESH => self.reload(cx),
            i if (ID_TAB..ID_TAB + MAX_TABS as Id).contains(&i) => {
                let k = (i - ID_TAB) as usize;
                if b == Button::Middle { self.tab_close(k, cx) } else { self.tab_select(k, cx) }
            }
            i if (ID_TAB_X..ID_TAB_X + MAX_TABS as Id).contains(&i) => self.tab_close((i - ID_TAB_X) as usize, cx),
            i if (ID_CRUMB..ID_CRUMB + 40).contains(&i) => {
                if let Some(p) = self.geo.crumbs.iter().find(|(id, ..)| *id == i).map(|(.., p)| p.clone()) {
                    if b == Button::Middle { self.tab_open(p, cx) } else if p != self.dir {
                        self.go(p, cx);
                    }
                }
            }
            ID_PC => {
                if b == Button::Middle { self.tab_open(pc_dir(), cx) } else { self.go(pc_dir(), cx) }
            }
            ID_MAPDRIVE => {
                if b == Button::Left {
                    self.be.run(self.hwnd, Do::MapDrive);
                }
            }
            ID_BIN => {
                if b == Button::Middle { self.tab_open(bin_dir(), cx) } else { self.go(bin_dir(), cx) }
            }
            ID_PINS => {
                if b == Button::Left {
                    self.pins_fold();
                }
            }
            i if b == Button::Left && self.geo.unpin.is_some_and(|k| i == ID_UNPIN + k as Id) => {
                if let Some(p) = self.place((i - ID_UNPIN) as usize).map(|p| p.path.clone()) {
                    self.pin_toggle(p);
                }
            }
            // (the end of a row whose "Unpin" is not pressed is the row)
            i if (ID_PLACE..ID_PLACE + MAX_PLACES as Id).contains(&i) || (ID_UNPIN..ID_UNPIN + MAX_PLACES as Id).contains(&i) => {
                let k = (i - if i < ID_UNPIN { ID_PLACE } else { ID_UNPIN }) as usize;
                // a pin that was dragged is no click
                if let Some(p) = self.place(k).map(|p| p.path.clone()).filter(|_| !std::mem::take(&mut self.pin_moved)) {
                    match b {
                        Button::Left => self.go(p, cx),
                        Button::Middle => self.tab_open(p, cx),
                        Button::Right => self.place_menu(k, (x, y), cx),
                    }
                }
            }
            i if (ID_DRIVE..ID_DRIVE + 40).contains(&i) => {
                let k = (i - ID_DRIVE) as usize;
                if let Some(p) = self.places.drives.get(k).map(|d| d.root.clone()) {
                    if b == Button::Middle { self.tab_open(p, cx) } else { self.go(p, cx) }
                }
            }
            i if (ID_EJECT..ID_EJECT + 40).contains(&i) => {
                if let Some(d) = self.places.drives.get((i - ID_EJECT) as usize).map(|d| d.root.clone()) {
                    self.be.run(self.hwnd, Do::Eject(d));
                    // ejecting itself comes in the next part of the redesign; until then the notification area's "Safely remove" does it
                    cx.toast(winrust_common::t!("Извлечение скоро появится: пока используйте значок в области уведомлений", "Eject is coming soon: use the tray icon for now", ja: "取り出しは近日対応: 今は通知領域のアイコンを使ってください", pt: "Ejetar em breve: use o ícone da bandeja por enquanto", zh: "弹出功能即将推出：请先使用托盘图标"), None);
                }
            }
            _ if self.job_click(id) => {}
            i if (ID_SCOPE..ID_SCOPE + 3).contains(&i) => {
                if let Some((s, _)) = self.scopes().get((i - ID_SCOPE) as usize) {
                    self.set_scope(*s, cx);
                }
            }
            ID_PV_OPEN => {
                if self.at_bin() {
                    // the preview's button of an item in the bin puts it back
                    self.bin_restore(false);
                } else if let Some(i) = self.one() {
                    self.open_row(i, false, cx);
                }
            }
            ID_PV_MORE => {
                if self.one().is_some() {
                    self.item_menu(Some((x, y)), cx);
                }
            }
            ID_EMPTY_BTN => {
                if self.searching() || self.bin_filtering() { self.clear_search(cx) } else { self.new_entry(true, cx) }
            }
            ID_LIST | ID_CONTENT | ID_PV_BODY => {
                if b == Button::Right {
                    self.list.sel.clear();
                    self.open_folder_menu_at_pointer(x, y, cx);
                } else if let Some(ColItem::Title(k)) = col_of(ID_COLS, id) {
                    self.sort_by(k, cx);
                } else if b == Button::Left && id != ID_PV_BODY && !cx.mods.ctrl && !cx.mods.shift && self.be.single_click() {
                    // single-click mode: a click on empty space goes up one folder, as a double click does otherwise (#139)
                    self.up(cx);
                }
            }
            _ => {
                if let (Some(ColItem::Title(k)), Button::Left) = (col_of(ID_COLS, id), b) {
                    self.sort_by(k, cx);
                }
            }
        }
        self.settle(cx);
        cx.invalidate();
    }

    fn double(&mut self, id: Id, cx: &mut Cx) {
        // in single-click mode the first click of a double click has done it all; the second must not open what is now under it
        if self.be.single_click() {
            return;
        }
        if let Some(i) = self.row_at_id(id) {
            // a listing taken between the clicks (the folder's watcher) may have put another file at this row's number: the file that
            // was clicked twice is the one opened, and when it is gone nothing is
            if self.ren.is_none() && self.click_paths[0].is_some() && self.click_paths[0] == self.click_paths[1] {
                self.open_row(i, false, cx);
            }
        } else if id == ID_LIST || id == ID_CONTENT {
            // a double click on empty space goes up one folder
            self.up(cx);
        }
        self.settle(cx);
    }

    fn wheel(&mut self, _id: Option<Id>, _dx: f32, dy: f32, m: Mods, cx: &mut Cx) {
        // Ctrl+wheel makes the things of the folder bigger or smaller, as in Explorer (#780)
        if m.ctrl && !m.shift {
            self.zoom_wheel(dy, cx);
            return;
        }
        let now = now_ms();
        if !self.job_wheel(cx.pointer, dy) && !wheel(&mut self.list.scroll, cx.pointer, dy, ROW_STEP, now) {
            wheel(&mut self.side, cx.pointer, dy, 32.0, now);
        }
        cx.invalidate();
    }

    fn key(&mut self, vk: u32, m: Mods, cx: &mut Cx) -> bool {
        let now = now_ms();
        // Alt and a key is the history whatever has the focus (the old window took them before any box could)
        if cx.alt && matches!(vk, VK_LEFT | VK_RIGHT | VK_UP | VK_RETURN | VK_D) {
            let used = self.list_keys(vk, m, cx);
            self.settle(cx);
            return used;
        }
        match cx.focus {
            Some(ID_ADDR) => {
                let ev = field::key(&mut self.addr, cx, vk, m, now);
                match ev {
                    Ev::Enter => self.addr_enter(cx),
                    Ev::Esc => self.addr_cancel(cx),
                    Ev::Edited => self.addr_bad = false,
                    _ => {}
                }
                if ev.used() || vk == VK_TAB {
                    self.settle(cx);
                    return ev.used();
                }
            }
            Some(ID_SEARCH) => {
                let ev = field::key(&mut self.srch, cx, vk, m, now);
                match ev {
                    Ev::Enter => {
                        let q = self.srch.text.clone();
                        if q.trim().is_empty() { self.clear_search(cx) } else { self.run_search(&q, cx) }
                        cx.focus(ID_LIST);
                    }
                    Ev::Edited => self.bin_follow_box(cx),
                    Ev::Esc => {
                        if self.srch.text.is_empty() && !self.searching() && !self.bin_filtering() {
                            cx.focus(ID_LIST);
                        } else {
                            self.clear_search(cx);
                            cx.focus(ID_LIST);
                        }
                    }
                    _ => {}
                }
                if ev.used() {
                    self.settle(cx);
                    return true;
                }
                // Ctrl+F in the box selects it again; Down goes to the results
                if vk == 0x28 {
                    cx.focus(ID_LIST);
                    if self.list.cursor.is_none() && !self.rows.is_empty() {
                        self.list.click(0, false, false);
                    }
                    return true;
                }
            }
            Some(ID_REN) => {
                let ev = match self.ren.as_mut() {
                    Some(r) => field::key(&mut r.field, cx, vk, m, now),
                    None => Ev::Ignored,
                };
                match ev {
                    Ev::Enter => self.rename_commit(cx),
                    Ev::Esc => self.rename_cancel(cx),
                    _ => {}
                }
                if ev.used() {
                    self.settle(cx);
                    return true;
                }
            }
            // a button that Tab went to is pressed with Enter and Space: the host clicks it (and the space it types is no name)
            Some(id) if matches!(vk, VK_RETURN | VK_SPACE) && !m.ctrl && id < ID_LIST => {
                self.skip_space = vk == VK_SPACE;
                return false;
            }
            _ => {}
        }
        let used = self.list_keys(vk, m, cx);
        self.settle(cx);
        cx.invalidate();
        used
    }

    fn text(&mut self, s: &str, cx: &mut Cx) {
        self.typed(s, cx);
        cx.invalidate();
    }

    fn command(&mut self, tag: u32, choice: usize, cx: &mut Cx) {
        match tag {
            TAG_FOLDER => self.folder_command(choice, cx),
            TAG_ITEM => self.item_command(choice, cx),
            TAG_PLACE => self.place_command(choice, cx),
            TAG_BIN_PURGE | TAG_BIN_EMPTY | TAG_PURGE => self.bin_dialog(tag, choice),
            TAG_CLOSE if choice == 0 => {
                self.closing = true;
                // what stops by itself is waited for (WM_JOB), so that no half-written file stays; else the window goes at once
                if !self.be.stop_jobs() {
                    cx.close_window();
                }
            }
            TAG_CONFLICT => {
                if let Some(p) = self.conflict_ask.take() {
                    let conflict = match choice {
                        1 => Some(crate::jobs::Conflict::Rename),
                        2 => Some(crate::jobs::Conflict::Replace),
                        _ => None,
                    };
                    if let Some(conflict) = conflict {
                        self.be.run(self.hwnd, Do::Transfer { paths: p.paths, to: p.to, cut: p.cut, from_clip: p.from_clip, conflict });
                    }
                }
            }
            _ => {}
        }
        if choice == TOAST_UNDO as usize {
            // no Undo is offered yet
        }
        self.settle(cx);
    }

    fn message(&mut self, msg: u32, wp: usize, lp: isize, cx: &mut Cx) {
        match msg {
            MSG_WATCH => self.watch_event(wp == 1, cx),
            MSG_REGISTER => self.be.run(self.hwnd, Do::Register),
            MSG_BACK => self.back(cx),
            MSG_FORWARD => self.forward(cx),
            MSG_RENAME => {
                let target = if lp != 0 {
                    // SAFETY: `lp` is the `Box<PathBuf>` posted by `WinHost::rename_path`, taken back exactly once.
                    let p = unsafe { *Box::from_raw(lp as *mut PathBuf) };
                    p.file_name()
                        .and_then(|n| {
                            let name = n.to_string_lossy();
                            self.rows.iter().position(|r| r.name.eq_ignore_ascii_case(&name))
                        })
                        .or_else(|| self.current())
                } else {
                    self.current()
                };
                if let Some(i) = target {
                    self.rename_begin(i, cx);
                }
            }
            MSG_OPEN => {
                // SAFETY: `lp` is the `Box<PathBuf>` the bar's menu posted for this message, taken back exactly once.
                let p = unsafe { *Box::from_raw(lp as *mut PathBuf) };
                let dir = p.is_dir();
                if dir || (crate::look_zip(&p) && self.be.is_target(&p)) { self.go(p, cx) } else { self.start_file(p, cx) }
            }
            MSG_TAB_HOP => {
                if wp < self.tabs.len() && wp != self.active {
                    self.tab_select(wp, cx);
                }
            }
            MSG_NET => {
                // SAFETY: `wp` is the `Box<(PathBuf, bool)>` the login's worker posted for this window, taken back exactly once.
                let (p, ok) = unsafe { *Box::from_raw(wp as *mut (PathBuf, bool)) };
                self.net_done(p, ok, cx);
            }
            MSG_TAKETAB => {
                // SAFETY: `lp` is the `Box<PathBuf>` the subclass posted for this window, taken back exactly once.
                let p = unsafe { *Box::from_raw(lp as *mut PathBuf) };
                self.tab_take(p, cx);
                super::live::raise(self.hwnd);
            }
            MSG_CONFLICT => {
                // SAFETY: `wp` is the `Box<PendingTransfer>` posted by `live::run`, taken back exactly once.
                let p = unsafe { *Box::from_raw(wp as *mut PendingTransfer) };
                let title = t!("Такое имя уже есть", "Name conflict", ja: "名前が重複しています", pt: "Conflito de nome", zh: "名称冲突");
                let body = match p.clashes.as_slice() {
                    [one] => tf!("В папке назначения уже есть «{}».", "\u{201C}{}\u{201D} already exists in this folder.", ja: "「{}」はこのフォルダーに既に存在します。", pt: "\u{201C}{}\u{201D} já existe nesta pasta.", zh: "此文件夹中已存在「{}」。", one),
                    many => tf!("В папке назначения уже есть совпадающих объектов: {}.", "{} items already exist in this folder.", ja: "このフォルダーには {} 個の同名項目が既に存在します。", pt: "{} itens já existem nesta pasta.", zh: "此文件夹中已存在 {} 个同名项目。", many.len()),
                };
                self.conflict_ask = Some(p);
                let mut dlg = Dialog::new(
                    title,
                    body,
                    &[
                        t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消"),
                        t!("Сохранить оба", "Keep both", ja: "両方残す", pt: "Manter ambos", zh: "保留两者"),
                        t!("Заменить", "Replace", ja: "置き換える", pt: "Substituir", zh: "替换"),
                    ],
                );
                dlg.width = 440.0;
                cx.dialog(TAG_CONFLICT, dlg);
            }
            MSG_NEWTAB => {
                // SAFETY: `lp` is the `Box<PathBuf>` the bar's menu posted for this message, taken back exactly once.
                let p = unsafe { *Box::from_raw(lp as *mut PathBuf) };
                self.tab_open(p, cx);
            }
            MSG_THUMB => {
                // SAFETY: `wp` is a `Box<ThumbMsg>` leaked by the picture worker for this window, taken back exactly once.
                let m = unsafe { *Box::from_raw(wp as *mut ThumbMsg) };
                super::live::count_picture();
                self.got_picture(m.era, m.path, m.icon, (m.w, m.h), m.px);
                cx.invalidate();
            }
            m if m == crate::WM_JOB => {
                // SAFETY: `wp` is the `Box<End>` the job's worker posted, taken back exactly once.
                let end = unsafe { *Box::from_raw(wp as *mut JobEnd) };
                crate::cut_finished(end.how == How::Done); // starts what waited
                self.job = self.be.job();
                self.job_ended(end);
                if self.closing {
                    cx.close_window();
                }
                self.reload(cx);
            }
            m if m == crate::shellwin::WM_SHELL_SELECT => {
                // SAFETY: `lp` is the `Box<PathBuf>` the shell's thread posted, taken back exactly once.
                let p = unsafe { *Box::from_raw(lp as *mut PathBuf) };
                if let (Some(dir), Some(name)) = (p.parent(), p.file_name()) {
                    if !self.dir.as_os_str().eq_ignore_ascii_case(dir.as_os_str()) || self.searching() {
                        self.load(dir.to_path_buf(), true, false, cx);
                    }
                    let name = name.to_string_lossy().into_owned();
                    self.reveal_names(std::slice::from_ref(&name));
                    if self.list.sel.is_empty() {
                        // a file that has just been written (a download that finished) is not in the listing yet
                        self.reload(cx);
                        self.reveal_names(&[name]);
                    }
                }
                super::live::raise(self.hwnd);
            }
            m if m == crate::WM_DIRSIZE => {
                // SAFETY: `wp` is the `Box<(u32, String, u64)>` the size worker posted, taken back exactly once.
                let (era, name, n) = unsafe { *Box::from_raw(wp as *mut (u32, String, u64)) };
                if era == self.era
                    && !self.searching()
                    && let Some(r) = self.rows.iter_mut().find(|r| r.dir && r.name == name)
                {
                    r.size = n;
                }
            }
            MSG_OPENED => {
                // SAFETY: `wp` is the `Box<(PathBuf, isize)>` the starting thread posted for this window, taken back exactly once.
                let (p, code) = unsafe { *Box::from_raw(wp as *mut (PathBuf, isize)) };
                self.launch.done(&p, winrust_ui::anim::now_ms());
                // 33 and up started it; 5 is also what "No" to the security warning or the UAC prompt answers: the user said so
                if code <= 32 && code != 5 {
                    let name = p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
                    cx.toast(tf!("Не удаётся открыть «{}»", "Can\u{2019}t open \u{201C}{}\u{201D}", ja: "「{}」を開けません", pt: "Não foi possível abrir \u{201C}{}\u{201D}", zh: "无法打开「{}」", name), None);
                }
            }
            MSG_BIN_DONE => {
                // SAFETY: `wp` is the `Box<BinDone>` the bin's worker posted for this window, taken back exactly once.
                let d = unsafe { *Box::from_raw(wp as *mut BinDone) };
                self.bin_done(&d, cx);
            }
            MSG_FOUND => {
                // SAFETY: `wp` is the `Box<(u32, Found)>` the search's worker posted for this window, taken back exactly once.
                let (seq, found) = unsafe { *Box::from_raw(wp as *mut (u32, Found)) };
                self.found(seq, found, cx);
            }
            MSG_BIN_ITEMS => {
                // SAFETY: `wp` is the `Box<(u32, Vec<BinItem>)>` the reading's worker posted for this window, taken back exactly once.
                let (seq, items) = unsafe { *Box::from_raw(wp as *mut (u32, Vec<BinItem>)) };
                self.bin_loaded(seq, items, cx);
            }
            // SAFETY: `wp` is the `Box<Vec<NewType>>` the reading's worker posted for this window, taken back exactly once.
            MSG_NEWTYPES => self.new_types = unsafe { *Box::from_raw(wp as *mut Vec<NewType>) },
            MSG_TICK => self.job = self.be.job(),
            MSG_RELOAD | MSG_DONE => {
                self.job = self.be.job();
                self.places_again(); // what was copied or deleted changed the free space of a drive
                self.reload(cx);
            }
            MSG_PLACES => self.places_again(),
            // the clipboard changed: what was cut or copied is marked in the rows (#681)
            MSG_CLIPCUE => self.clip_refresh(),
            MSG_SAY => {
                // SAFETY: `wp` is the `Box<String>` `live::toggle_pin` posted for this window, taken back exactly once.
                cx.toast(unsafe { *Box::from_raw(wp as *mut String) }, None);
            }
            MSG_MENU_OWN => self.item_menu_own(None, cx),
            MSG_DRAG_DONE => self.drag_over_done(),
            _ => {}
        }
        let _ = lp;
        self.settle(cx);
        cx.invalidate();
    }

    fn wake(&mut self, cx: &mut Cx) {
        if self.watch_pending {
            self.watch_event(false, cx);
            self.settle(cx);
        }
        // a start the shell never answered stops being shown as starting
        if self.launch_shown && !self.launch.starting(now_ms()) {
            self.launch_shown = false;
            cx.invalidate();
        }
    }

    fn drag_keys(&mut self, ctrl: bool, shift: bool, alt: bool) {
        self.link_keys = alt || (ctrl && shift);
    }

    fn drag_over(&mut self, paths: &[String], x: f32, y: f32) -> bool {
        // a stay over another tab shows it, so that what is dragged can go into one of its folders
        if let Some(i) = self.tab_dwell_due(x, y, now_ms()) {
            self.be.run(self.hwnd, Do::TabHop(i));
        }
        let at = self.drop_at(x, y);
        if from_bin(paths) {
            // items out of the bin go into a folder on disk, always as a move; onto the bin itself (or its list) nothing happens
            let ok = at.as_ref().is_some_and(|d| !matches!(d, DropAt::Program(..)) && bin_target(paths, &self.drop_path(d)));
            self.fx_move.set(true);
            self.drop_hl = if ok { at.filter(|d| !matches!(d, DropAt::Here)) } else { None };
            return ok;
        }
        let virt = is_virtual(paths);
        self.fx_run.set(virt || matches!(at, Some(DropAt::Program(..))));
        if virt {
            let ok = self.virtual_target(x, y).is_some();
            self.drop_hl = at.filter(|d| ok && !matches!(d, DropAt::Here));
            return ok;
        }
        if let Some(DropAt::Program(_, exe)) = &at {
            let ok = !paths.iter().any(|p| std::path::Path::new(p) == exe);
            self.drop_hl = at.filter(|_| ok);
            return ok;
        }
        // with Alt a shortcut is made, also of what lies there already
        let link = self.link_keys && at.is_some();
        self.fx_link.set(link);
        if link {
            let ok = at.as_ref().map(|d| self.drop_path(d)).is_some_and(|to| to != pc_dir() && to != bin_dir());
            self.drop_hl = at.filter(|d| ok && !matches!(d, DropAt::Here));
            return ok;
        }
        // what is in the folder under the pointer already stays where it is; a drag of nothing but such things is no drop
        let to = at.as_ref().map(|d| self.drop_path(d));
        let goes = to.as_deref().and_then(|to| paths.iter().find(|p| !is_in(std::path::Path::new(p), to)));
        // a folder cannot go into itself
        let ok = goes.is_some() && to.as_deref().is_some_and(|to| !paths.iter().any(|p| std::path::Path::new(p) == to || to.starts_with(p)));
        let cross = goes.zip(to.as_deref()).is_some_and(|(p, to)| std::path::Path::new(p).components().next() != to.components().next());
        self.fx_move.set(!cross);
        self.drop_hl = if ok { at.filter(|d| !matches!(d, DropAt::Here)) } else { None };
        ok
    }

    fn drag_leave(&mut self, _cx: &mut Cx) {
        self.drop_hl = None;
        self.tab_dwell = None;
    }

    fn drag_effect(&self, paths: &[String], ctrl: bool, shift: bool) -> DropFx {
        if from_bin(paths) {
            return DropFx::Move; // Ctrl does not copy out of the bin
        }
        self.fx_ctrl.set(ctrl);
        self.fx_shift.set(shift);
        if self.fx_run.get() {
            return DropFx::Copy;
        }
        if self.fx_link.get() {
            return DropFx::Link;
        }
        // like Explorer: the same drive moves, another one copies, Ctrl forces a copy and Shift a move (Ctrl wins)
        if ctrl || !(self.fx_move.get() || shift) { DropFx::Copy } else { DropFx::Move }
    }

    fn drop_effect(&self, paths: &[String], ctrl: bool, shift: bool) -> DropFx {
        // the restore is done later by a worker: the source is told nothing was moved, and takes nothing away
        if from_bin(paths) { DropFx::Handled } else { self.drag_effect(paths, ctrl, shift) }
    }

    fn takes_virtual(&self) -> bool {
        true
    }

    fn virtual_drop(&mut self, x: f32, y: f32, cx: &mut Cx) -> Option<winrust_ui::dnd::VirtualWrite> {
        let to = self.virtual_target(x, y);
        self.drop_hl = None;
        cx.invalidate();
        let (to, hwnd) = (to?, self.hwnd);
        Some(Box::new(move |data| {
            if let Err(e) = crate::sh::drop_virtual(hwnd as *mut std::ffi::c_void, data, &to)
                && e.code() != windows::Win32::Foundation::E_ABORT
            {
                super::live::post_boxed(hwnd, super::live::MSG_SAY, e.message());
            }
            winrust_ui::window::post(hwnd, MSG_RELOAD, 0, 0);
        }))
    }

    fn drop(&mut self, paths: Vec<String>, x: f32, y: f32, cx: &mut Cx) {
        let at = self.drop_at(x, y);
        self.drop_hl = None;
        let Some(at) = at else { return };
        let to = self.drop_path(&at);
        if from_bin(&paths) {
            let ids: Vec<PathBuf> = paths.iter().filter_map(|p| crate::recycle::item_of_data(std::path::Path::new(p))).map(|i| i.info).collect();
            if bin_target(&paths, &to) && !ids.is_empty() {
                self.be.run(self.hwnd, Do::BinTake { ids, to });
            }
            return;
        }
        let mut paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        if self.fx_link.get() && !matches!(at, DropAt::Program(..)) {
            if !paths.is_empty() && to != pc_dir() && to != bin_dir() {
                self.be.run(self.hwnd, Do::Shortcuts { dir: to, of: paths });
            }
            return;
        }
        if let DropAt::Program(_, exe) = at {
            if !paths.is_empty() && !paths.contains(&exe) {
                self.be.run(self.hwnd, Do::OpenFiles { exe, files: paths });
            }
            return;
        }
        if paths.iter().any(|p| *p == to || to.starts_with(p)) {
            return;
        }
        // the ones that lie there already are left alone; the others still go
        paths.retain(|p| !is_in(p, &to));
        if paths.is_empty() {
            return;
        }
        // like Explorer: the same drive moves, another one copies, Ctrl forces a copy and Shift a move
        let copy = self.fx_ctrl.get() || (!self.fx_shift.get() && paths[0].components().next() != to.components().next());
        self.be.run(self.hwnd, Do::DropOn { paths, to, copy });
        cx.invalidate();
    }

    fn close(&mut self, cx: &mut Cx) -> bool {
        let waiting = self.be.queue().len();
        // asked once: a second press of the close button while a stopped job still hangs on closes anyway
        if self.closing || (!self.be.busy() && waiting == 0) {
            return true;
        }
        let job = self.be.job();
        let keeps = job.as_ref().is_none_or(|j| j.keeps);
        let mut text = job.map_or_else(String::new, |j| j.frac.map_or_else(|| j.label.clone(), |x| format!("{} \u{00B7} {}%", j.label, (x * 100.0).round())));
        let second = if waiting > 0 {
            tf!("Ждут в очереди: {}", "Waiting in the queue: {}", ja: "待機中: {}", pt: "Na fila: {}", zh: "排队等待: {}", waiting)
        } else if keeps {
            t!("Уже скопированные файлы останутся на месте", "Files that are already copied stay where they are", ja: "コピー済みのファイルはそのまま残ります", pt: "Os arquivos já copiados permanecem onde estão", zh: "已复制的文件会保留在原位").into()
        } else {
            t!("Недоделанное будет убрано", "What is only half made will be removed", ja: "作成途中のものは削除されます", pt: "O que ficou pela metade será removido", zh: "未完成的内容将被移除").into()
        };
        if !text.is_empty() {
            text += "\n";
        }
        text += &second;
        let title = t!("Операция ещё не закончена", "The operation is not finished", ja: "処理が終わっていません", pt: "A operação ainda não terminou", zh: "操作尚未完成");
        let keep = if keeps { t!("Продолжить копирование", "Keep copying", ja: "コピーを続ける", pt: "Continuar copiando", zh: "继续复制") } else { t!("Продолжить", "Keep going", ja: "続ける", pt: "Continuar", zh: "继续") };
        let buttons = [t!("Остановить и закрыть", "Stop and close", ja: "中止して閉じる", pt: "Parar e fechar", zh: "停止并关闭"), keep];
        // the main button goes on with the copy, and so do Enter and Esc: stopping it is the red one beside it
        let mut ask = Dialog::new(title, text, &buttons);
        (ask.cancel, ask.red, ask.width) = (1, Some(0), 440.0);
        cx.dialog(TAG_CLOSE, ask);
        false
    }
}

/// A drag of files with no place on disk (the host's one "path" for it).
fn is_virtual(paths: &[String]) -> bool {
    paths.first().is_some_and(|p| p == winrust_ui::dnd::VIRTUAL_DRAG)
}

/// Files dropped on a row of this name start it with them, as in Explorer (a document takes no drop).
fn is_program(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| ["exe", "com", "bat", "cmd", "lnk"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Whether `p` lies in the folder `dir` itself.
fn is_in(p: &std::path::Path, dir: &std::path::Path) -> bool {
    p.parent().is_some_and(|d| d.as_os_str().eq_ignore_ascii_case(dir.as_os_str()))
}

/// What a drag carries is items of the Recycle Bin (their `$R` files, see `sh::drag`).
fn from_bin(paths: &[String]) -> bool {
    !paths.is_empty() && paths.iter().all(|p| crate::recycle::is_bin_data(std::path::Path::new(p)))
}

/// Whether items of the bin may be dropped on `to`: a folder on disk (not the bin, This PC or what is inside an archive) on the drive of
/// the bin they are in. Another drive is Restore's: a rename does not go there.
fn bin_target(paths: &[String], to: &std::path::Path) -> bool {
    to != bin_dir() && to != pc_dir() && crate::zipx::split_zip(to).is_none() && paths.iter().all(|p| crate::recycle::same_drive(std::path::Path::new(p), to))
}

/// How far a notch of the wheel moves the list (3 rows).
const ROW_STEP: f32 = ROW_H_STEP;
const ROW_H_STEP: f32 = 37.0;
