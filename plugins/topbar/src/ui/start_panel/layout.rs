//! Where everything of the launcher stands: the measures for a screen and a bar (`Lay`), and the boxes of the desktops,
//! chips, pages, shelf, foot, lists, folders and menus the drawing and the pointer share.
use super::*;

/// The most a submenu of the compact view is high.
const SUB_MAX: f32 = 336.0;

/// Where everything stands for a screen, a bar and a number of pages.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lay {
    /// The screen without the bar, in the box's own DIPs.
    pub(super) area: Rect,
    pub(super) cx: f32,
    pub(super) cols: usize,
    pub(super) rows: usize,
    pub(super) desks: bool,
    pub(super) shelf: bool,
    pub(super) top: f32,
    /// The width and height of a cell of the grid.
    pub(super) cell: (f32, f32),
    /// The card of the compact size; `None`: the launcher has the whole screen.
    pub(super) card: Option<Rect>,
}

impl Lay {
    /// The design is drawn for 1440 × 844 above a bar of 56. A lower screen gives up, in this order, the desktops, a row of the
    /// grid and the recent files; a narrower one columns; a higher one moves everything down a little.
    pub(super) fn new(screen: (f32, f32), side: Side, bar: f32, want_desks: bool) -> Self {
        let area = Self::area_of(screen, side, bar);
        let cols = (((area.w - 48.0) / CELL).floor() as usize).clamp(4, 8);
        let need = |desks: bool, rows: usize, shelf: bool| {
            28.0 + if desks { DESKS_H + 28.0 } else { 0.0 } + FIELD_H + 12.0 + 44.0 + 16.0 + rows as f32 * CELL + 26.0 + if shelf { 12.0 + 94.0 } else { 0.0 } + 12.0 + 48.0 + 16.0
        };
        let (mut desks, mut rows, mut shelf) = (want_desks, 3, true);
        if need(desks, rows, shelf) > area.h {
            desks = false;
        }
        if need(desks, rows, shelf) > area.h {
            rows = 2;
        }
        if need(desks, rows, shelf) > area.h {
            shelf = false;
        }
        let spare = (area.h - need(desks, rows, shelf)).max(0.0);
        Self { area, cx: (area.x + area.w / 2.0).round(), cols, rows, desks, shelf, top: area.y + 28.0 + (spare * 0.3).floor(), cell: (CELL, CELL), card: None }
    }

    fn area_of(screen: (f32, f32), side: Side, bar: f32) -> Rect {
        match side {
            Side::Bottom => Rect::new(0.0, 0.0, screen.0, screen.1 - bar),
            Side::Left => Rect::new(bar, 0.0, screen.0 - bar, screen.1),
            Side::Right => Rect::new(0.0, 0.0, screen.0 - bar, screen.1),
        }
    }

    /// The compact size: a card of 640 by 714 with 12 px of air to the bar, over the middle of a bottom bar (`left`: over its left
    /// end, where the Start button is) and in the middle of a side one. In it a field, the tabs, a grid of 6 by 4 in cells of
    /// 100 by 104, the dots, two recent files and the foot. Without the recent files (`shelf`) the grid has a fifth row instead. A
    /// lower screen gives up the recent files, then rows of apps; a narrower one columns. The card stays as high whatever it shows.
    pub(super) fn compact(screen: (f32, f32), side: Side, bar: f32, left: bool, shelf: bool, px: f32) -> Self {
        const AIR: f32 = 12.0;
        const ROW: f32 = 104.0;
        const REST: f32 = 208.0; // the field, the tabs, the dots and the foot with the air between them
        const FULL: f32 = REST + 4.0 * ROW + 90.0;
        let area = Self::area_of(screen, side, bar);
        let room = area.h - 2.0 * AIR;
        let low = FULL > room;
        let cols = (((area.w - 2.0 * AIR - 2.0 * PAD) / 100.0).floor() as usize).clamp(3, 6);
        let mut rows = if low || shelf { 4 } else { 5 };
        while rows > 2 && REST + ROW * rows.min(4) as f32 > room {
            rows -= 1;
        }
        let (w, h) = (cols as f32 * 100.0 + 2.0 * PAD, if low { REST + ROW * rows as f32 } else { FULL });
        let x = match side {
            Side::Left => area.x + AIR,
            Side::Right => area.x + area.w - AIR - w,
            Side::Bottom if left => area.x + AIR,
            Side::Bottom => area.x + ((area.w - w) / 2.0).round(),
        };
        let y = match side {
            Side::Bottom => area.y + area.h - AIR - h,
            _ => area.y + ((area.h - h) / 2.0).round().max(AIR),
        };
        let snap = |v: f32| (v * px).round() / px;
        let card = Rect::new(snap(x.max(area.x)), snap(y.max(area.y)), snap(w), snap(h));
        Self { area, cx: card.x + w / 2.0, cols, rows, desks: false, shelf: shelf && !low, top: card.y + 16.0, cell: (100.0, if rows == 5 { 101.0 } else { ROW }), card: Some(card) }
    }

    pub(super) fn per_page(&self) -> usize {
        self.cols * self.rows
    }

    fn grid_w(&self) -> f32 {
        self.cols as f32 * self.cell.0
    }

    /// The width of the recent files, the picker's head and the foot.
    pub(super) fn wide(&self) -> f32 {
        if self.card.is_some() { self.grid_w() } else { WIDE.min(self.grid_w() - 56.0) }
    }

    pub(super) fn field(&self) -> Rect {
        if self.card.is_some() {
            return Rect::new(self.cx - self.grid_w() / 2.0, self.top, self.grid_w(), 46.0);
        }
        let w = FIELD_W.min(self.area.w - 32.0);
        Rect::new(self.cx - w / 2.0, self.top + if self.desks { DESKS_H + 28.0 } else { 0.0 }, w, FIELD_H)
    }

    /// The row of chips: 12 under the field, 44 high (the compact one: 10 and 40).
    pub(super) fn tabs_row(&self) -> Rect {
        let (gap, h) = if self.card.is_some() { (10.0, 40.0) } else { (12.0, 44.0) };
        let f = self.field();
        Rect::new(self.cx - self.grid_w() / 2.0, f.y + f.h + gap, self.grid_w(), h)
    }

    pub(super) fn grid(&self) -> Rect {
        let t = self.tabs_row();
        Rect::new(t.x, t.y + t.h + if self.card.is_some() { 8.0 } else { 16.0 }, self.grid_w(), self.rows as f32 * self.cell.1)
    }

    /// The box of cell `i` when the pages stand at `page` (a fraction while they slide).
    pub(super) fn cell(&self, i: usize, page: f32) -> Rect {
        let (g, per) = (self.grid(), self.per_page());
        let (p, k) = (i / per, i % per);
        let (w, h) = self.cell;
        Rect::new(g.x + (k % self.cols) as f32 * w + (p as f32 - page) * g.w, g.y + (k / self.cols) as f32 * h, w, h)
    }

    /// The top of what stands under the grid (the recent files, the card): 12 under the grid, or under its page dots.
    pub(super) fn under_grid(&self, paged: bool) -> f32 {
        let g = self.grid();
        if self.card.is_some() {
            return g.y + g.h + 32.0; // the dots keep their place, one page or more
        }
        g.y + g.h + if paged { 26.0 } else { 0.0 } + 12.0
    }

    pub(super) fn foot(&self) -> Rect {
        if let Some(k) = self.card {
            return Rect::new(k.x, k.y + k.h - 52.0, k.w, 52.0);
        }
        Rect::new(self.cx - self.wide() / 2.0, self.area.y + self.area.h - 16.0 - 48.0, self.wide(), 48.0)
    }
}

/// The part of a cell's width at each side where a dragged app goes beside the cell's app, not into a folder with it.
const GAP_SIDE: f32 = 0.24;

/// The room inside the compact card at its sides.
const PAD: f32 = 20.0;

impl StartPanel {
    // ---- geometry ----

    /// The width of the row of desktops with the "new desktop" tile.
    pub(super) fn desks_w(&self) -> f32 {
        let n = self.desks.len() as f32;
        n * DESK.0 + (n - 1.0).max(0.0) * 14.0 + if self.can_add_desk { 14.0 + 90.0 } else { 0.0 }
    }

    /// The part of the screen the row of desktops may take (24 from each side), with their names under the tiles.
    pub(super) fn desk_row(&self) -> Rect {
        Rect::new(self.lay.area.x + 24.0, self.lay.top - 6.0, self.lay.area.w - 48.0, DESK.1 + 34.0)
    }

    /// How far the row is scrolled now: 0 while it fits; when it does not, as the wheel left it, or at first with the current
    /// desktop's tile in the middle (as far as the ends allow).
    pub(super) fn desk_offset(&self) -> f32 {
        let room = self.desk_row().w;
        let over = (self.desks_w() - room).max(0.0);
        if over == 0.0 {
            return 0.0;
        }
        let cur = self.desks.iter().position(|d| d.current).unwrap_or(0) as f32;
        self.desk_scroll.unwrap_or(cur * (DESK.0 + 14.0) + DESK.0 / 2.0 - room / 2.0).clamp(0.0, over).round()
    }

    /// The tiles of the desktops and the "new desktop" one: centred while they fit, scrolled sideways when they do not.
    pub(super) fn desk_rects(&self) -> (Vec<Rect>, Option<Rect>) {
        if !self.lay.desks {
            return (Vec::new(), None);
        }
        let (n, total, row) = (self.desks.len() as f32, self.desks_w(), self.desk_row());
        let x0 = if total <= row.w { (self.lay.cx - total / 2.0).floor() } else { row.x - self.desk_offset() };
        let tiles = (0..self.desks.len()).map(|i| Rect::new(x0 + i as f32 * (DESK.0 + 14.0), self.lay.top, DESK.0, DESK.1)).collect();
        (tiles, self.can_add_desk.then(|| Rect::new(x0 + n * (DESK.0 + 14.0), self.lay.top, 90.0, 90.0)))
    }

    pub(super) fn clear_rect(&self) -> Rect {
        self.clear_in(self.field())
    }

    /// The cross that clears the field, in a field that stands at `f`.
    pub(super) fn clear_in(&self, f: Rect) -> Rect {
        let keys = if self.is_compact() { 0.0 } else { 88.0 + 8.0 + 2.0 }; // the compact field has no keys at its end
        Rect::new(f.x + f.w - 10.0 - keys - 26.0, f.cy() - 13.0, 26.0, 26.0)
    }

    /// The width of a chip's text: as it was measured when drawn, an estimate before that.
    pub(super) fn text_w(&self, s: &str) -> f32 {
        self.widths.get(s).copied().unwrap_or_else(|| s.chars().count() as f32 * 7.4)
    }

    /// The label of the "+" chip while there is no tab yet ("New tab"); just the plus after that.
    pub(super) fn add_label(&self) -> Option<&'static str> {
        self.tabs.tabs.is_empty().then(|| t!("Новая вкладка", "New tab", ja: "新しいタブ", pt: "Nova aba", zh: "新建标签页"))
    }

    pub(super) fn all_label() -> &'static str {
        t!("Все приложения", "All apps", ja: "すべてのアプリ", pt: "Todos os apps", zh: "所有应用")
    }

    /// The text of the chip that is being typed in, or what it shows while it is empty.
    pub(super) fn edit_shown(name: &str) -> &str {
        if name.is_empty() { t!("Название вкладки", "Tab name", ja: "タブ名", pt: "Nome da aba", zh: "标签页名称") } else { name }
    }

    /// Lays the chips out in the row: "All apps", the tabs, "+" (or the field of a tab that is being named), 6 apart (4 and
    /// smaller in the compact view).
    pub(super) fn lay_chips(&mut self) {
        let (pad, gap, h) = if self.is_compact() { (26.0, 4.0, 32.0) } else { (32.0, 6.0, CHIP_H) };
        let mut x = 0.0;
        let mut chips = vec![Rect::default(); self.tabs.tabs.len() + 1];
        for tab in self.tabs.row() {
            // (kept by their ids: "All apps" is 0 wherever it stands)
            let (i, name) = tab.map_or_else(|| (0, Self::all_label().to_string()), |t| (t + 1, self.tabs.tabs[t].name.clone()));
            // an `input` of the compact card is never narrower than its nine letters
            let w = match &self.edit {
                Edit::Rename { tab, name } if tab + 1 == i => self.text_w(Self::edit_shown(name)).max(if self.is_compact() { 60.0 } else { 42.0 }) + pad,
                _ => self.text_w(&name) + pad,
            };
            chips[i] = Rect::new(x, 4.0, w.round(), h);
            x += w.round() + gap;
        }
        let w = match (&self.edit, self.add_label()) {
            (Edit::NewTab { name, .. }, _) => self.text_w(Self::edit_shown(name)).max(if self.is_compact() { 94.0 } else { 60.0 }) + pad,
            (_, Some(label)) => 12.0 + 16.0 + 6.0 + self.text_w(label) + pad / 2.0,
            _ => h,
        };
        self.add_chip = Rect::new(x, 4.0, w.round(), h);
        self.chips = chips;
        self.chips_w = x + w.round();
        self.tabs_scroll = self.tabs_scroll.clamp(0.0, self.tabs_over());
    }

    /// How much wider the chips are than the row has room for (0: they fit).
    pub(super) fn tabs_over(&self) -> f32 {
        (self.chips_w - self.tabs_room()).max(0.0)
    }

    pub(super) fn tabs_room(&self) -> f32 {
        self.lay.tabs_row().w - if self.is_compact() { 0.0 } else { 16.0 }
    }

    /// Where the row's own coordinates start on the screen: the chips are centred while they fit, scrolled when they do not. In the
    /// compact card they start at its left.
    fn chips_origin(&self) -> (f32, f32) {
        let row = self.lay.tabs_row();
        if self.is_compact() {
            return (row.x - self.tabs_scroll.round(), row.y);
        }
        let x = if self.tabs_over() <= 0.0 { row.cx() - self.chips_w / 2.0 } else { row.x + 8.0 - self.tabs_scroll };
        (x.round(), row.y)
    }

    pub(super) fn chip(&self, i: usize) -> Option<Rect> {
        let (x, y) = self.chips_origin();
        self.chips.get(i).map(|r| r.shift(x, y))
    }

    pub(super) fn add_rect(&self) -> Rect {
        let (x, y) = self.chips_origin();
        self.add_chip.shift(x, y)
    }

    // a chip in the pointer's hand

    /// The place of chip `i` in the row (0 = "All apps" among the ids, not in the row).
    pub(super) fn chip_place(&self, i: usize) -> usize {
        self.tabs.row().iter().position(|t| t.map_or(0, |t| t + 1) == i).unwrap_or(0)
    }

    /// The box of the chip in the hand: it follows the pointer along the row and does not leave it.
    pub(super) fn chip_held(&self) -> Option<(usize, Rect)> {
        let d = self.chip_drag.as_ref().filter(|d| d.live)?;
        let (r, row) = (self.chip(d.chip)?, self.lay.tabs_row());
        Some((d.chip, Rect::new((d.at.0 - d.grab).min(row.x + row.w - r.w).max(row.x), r.y, r.w, r.h)))
    }

    /// The pointer moves with the button down on a chip: past six pixels the chip goes with it.
    pub(super) fn drag_chip(&mut self, x: f32, y: f32) {
        let left = self.chip_drag.as_ref().and_then(|d| self.chip(d.chip)).map_or(x, |r| r.x);
        let Some(d) = &mut self.chip_drag else { return };
        if d.from.is_none() {
            (d.from, d.grab) = (Some((x, y)), x - left);
        }
        let from = d.from.unwrap_or((x, y));
        d.at = (x, y);
        d.live |= (x - from.0).hypot(y - from.1) > 6.0;
        self.chip_over();
    }

    /// The chip in the hand, or the row under it, has moved: its place is after the chips whose middles it has passed.
    pub(super) fn chip_over(&mut self) {
        let Some((held, r)) = self.chip_held() else { return };
        let to = (0..self.chips.len()).filter(|&i| i != held && self.chip(i).is_some_and(|o| self.chip_passed(held, r, i, o))).count();
        if let Some(d) = &mut self.chip_drag {
            d.to = to;
        }
    }

    /// Chip `i` at `o` stands before the held one at `r`: the held one's leading end has come over its middle.
    fn chip_passed(&self, held: usize, r: Rect, i: usize, o: Rect) -> bool {
        if self.chip_place(i) < self.chip_place(held) { r.x >= o.cx() } else { r.x + r.w > o.cx() }
    }

    /// How far each chip stands from its own place while one is in the hand: the others make room for it.
    pub(super) fn chip_shifts(&self) -> Vec<f32> {
        let mut out = vec![0.0; self.chips.len()];
        let Some(d) = self.chip_drag.as_ref().filter(|d| d.live) else { return out };
        let mut row: Vec<usize> = self.tabs.row().into_iter().map(|t| t.map_or(0, |t| t + 1)).collect();
        let gap = if self.is_compact() { 4.0 } else { 6.0 };
        row.retain(|&i| i != d.chip);
        row.insert(d.to.min(row.len()), d.chip);
        let mut x = 0.0;
        for i in row {
            out[i] = x - self.chips[i].x;
            x += self.chips[i].w + gap;
        }
        out
    }

    /// A chip held at an end of a row that is longer than its room: the row scrolls under it until its end.
    pub(super) fn hold_row(&mut self, now: u64) {
        const EDGE: f32 = 28.0;
        let row = self.lay.tabs_row();
        let way = match self.chip_drag.as_ref().filter(|d| d.live).map(|d| d.at.0) {
            Some(x) if x < row.x + EDGE => -1.0,
            Some(x) if x > row.x + row.w - EDGE => 1.0,
            _ => 0.0,
        };
        let end = if way < 0.0 { 0.0 } else { self.tabs_over() };
        if way == 0.0 || (self.tabs_scroll - end).abs() < 0.5 {
            self.row_t0 = None;
            return;
        }
        let ms = now.saturating_sub(*self.row_t0.get_or_insert(now)).min(50) as f32;
        self.row_t0 = Some(now);
        self.tabs_scroll = (self.tabs_scroll + way * 0.4 * ms).clamp(0.0, self.tabs_over());
        self.chip_over();
        self.busy_until = self.busy_until.max(now + 50);
    }

    /// The chip under a point: `Some(None)` is "+" (or the field in its place), `Some(Some(i))` chip `i` (0 = "All apps").
    pub(super) fn chip_at(&self, x: f32, y: f32) -> Option<Option<usize>> {
        if self.picking.is_some() || !self.lay.tabs_row().contains(x, y) {
            return None;
        }
        if self.add_rect().contains(x, y) {
            return Some(None);
        }
        (0..self.chips.len()).find(|&i| self.chip(i).is_some_and(|r| r.contains(x, y))).map(Some)
    }

    /// The page dots and the page each stands for: all of them when they fit, else nine around the current page.
    pub(super) fn dots(&self) -> Vec<(usize, Rect)> {
        const MAX: usize = 9;
        let n = self.pages();
        if n < 2 {
            return Vec::new();
        }
        let shown = n.min(MAX);
        let first = self.page.saturating_sub(shown / 2).min(n - shown);
        let g = self.lay.grid();
        let x0 = self.lay.cx - (shown as f32 * 26.0 - 2.0) / 2.0;
        let y = g.y + g.h + if self.is_compact() { 4.0 } else { 6.0 };
        (0..shown).map(|i| (first + i, Rect::new(x0 + i as f32 * 26.0, y, 24.0, 20.0))).collect()
    }

    fn under_grid(&self) -> f32 {
        let (g, paged) = (self.lay.grid(), self.pages() > 1);
        if paged && self.welcome() && !self.is_compact() {
            // the card is higher than the recent files: under the page dots it stands closer to them, to end above the foot
            return g.y + g.h + 22.0;
        }
        self.lay.under_grid(paged)
    }

    /// The row with a title on the left and a small button on the right, over the recent files or the card.
    pub(super) fn shelf_head(&self) -> Rect {
        Rect::new(self.lay.cx - self.lay.wide() / 2.0, self.under_grid(), self.lay.wide(), 24.0)
    }

    pub(super) fn show_all_rect(&self) -> Rect {
        let h = self.shelf_head();
        Rect::new(h.x + h.w + 8.0 - self.show_w, h.y - 2.0, self.show_w, 28.0)
    }

    pub(super) fn got_it_rect(&self) -> Rect {
        if self.is_compact() {
            let r = self.tip_line();
            return Rect::new(r.x + r.w - 8.0 - self.got_w, r.cy() - 16.0, self.got_w, 32.0);
        }
        let h = self.shelf_head();
        Rect::new(h.x + h.w + 2.0 - self.got_w, h.y - 2.0, self.got_w, 28.0)
    }

    /// The one line that stands in the compact card for the three tips, 24 under the dots.
    pub(super) fn tip_line(&self) -> Rect {
        let g = self.lay.grid();
        Rect::new(g.x, g.y + g.h + 48.0, g.w, 52.0)
    }

    /// How many recent files the shelf has room for.
    pub(super) fn shelf_n(&self) -> usize {
        self.recent.len().min(if self.is_compact() { 2 } else { 4 })
    }

    /// The four cards of the files opened last (two in the compact card).
    pub(super) fn shelf_card(&self, n: usize) -> Rect {
        let h = self.shelf_head();
        if self.is_compact() {
            let w = (h.w - 8.0) / 2.0;
            return Rect::new(h.x + n as f32 * (w + 8.0), h.y + 30.0, w, 52.0);
        }
        let w = (h.w - 36.0) / 4.0;
        Rect::new(h.x + n as f32 * (w + 12.0), h.y + 34.0, w, 60.0)
    }

    pub(super) fn shelf_shown(&self) -> bool {
        self.lay.shelf && self.picking.is_none() && !self.welcome()
    }

    pub(super) fn pick_done_rect(&self) -> Rect {
        let row = self.lay.tabs_row();
        Rect::new(self.lay.cx + self.lay.wide() / 2.0 - self.done_w, row.y + 4.0, self.done_w, row.h - 8.0)
    }

    /// The tab that is shown is the user's and has nothing in it yet.
    pub(super) fn empty_tab(&self) -> bool {
        self.picking.is_none() && self.tab.is_some() && self.cells.is_empty()
    }

    /// The top of the "this tab is empty" block (190 high) in the middle of the grid.
    pub(super) fn empty_top(&self) -> f32 {
        let g = self.lay.grid();
        (g.cy() - if self.is_compact() { 93.0 } else { 95.0 }).round()
    }

    pub(super) fn choose_rect(&self) -> Rect {
        Rect::new(self.lay.cx - self.choose_w / 2.0, self.empty_top() + 154.0, self.choose_w, if self.is_compact() { 32.0 } else { 36.0 })
    }

    /// "Clear search" of the picker whose field matches no app (the compact view).
    pub(super) fn clear_pick_rect(&self) -> Option<Rect> {
        (self.is_compact() && self.picking.is_some() && self.cells.is_empty()).then(|| Rect::new(self.lay.cx - self.choose_w / 2.0, self.lay.grid().cy() + 48.0, self.choose_w, 32.0))
    }

    pub(super) fn foot_rects(&self) -> [Rect; 3] {
        let f = self.lay.foot();
        if self.is_compact() {
            let y = f.y + 6.0;
            return [Rect::new(f.x + 10.0, y, self.user_w, 40.0), Rect::new(f.x + f.w - 10.0 - 84.0, y, 40.0, 40.0), Rect::new(f.x + f.w - 10.0 - 40.0, y, 40.0, 40.0)];
        }
        [Rect::new(f.x - 8.0, f.y, self.user_w, 48.0), Rect::new(f.x + f.w + 10.0 - 92.0, f.y + 2.0, 44.0, 44.0), Rect::new(f.x + f.w + 10.0 - 44.0, f.y + 2.0, 44.0, 44.0)]
    }

    // the list of all recent files

    pub(super) fn back_rect(&self) -> Rect {
        let row = self.lay.tabs_row();
        Rect::new(self.lay.cx - self.lay.wide() / 2.0 - 10.0, row.y + if self.is_compact() { 2.0 } else { 4.0 }, self.back_w, 36.0)
    }

    pub(super) fn list_rect(&self) -> Rect {
        let (row, foot) = (self.lay.tabs_row(), self.lay.foot());
        if self.is_compact() {
            // the whole of the card down to its foot, 8 px wider than the grid at each side
            let y = row.y + 46.0;
            return Rect::new(row.x - 8.0, y, row.w + 16.0, foot.y - 12.0 - y);
        }
        let y = row.y + row.h + 10.0;
        Rect::new(self.lay.cx - self.lay.wide() / 2.0, y, self.lay.wide(), (foot.y - 12.0 - y).clamp(120.0, 472.0))
    }

    pub(super) fn recent_indices(&self) -> Vec<usize> {
        let kind = FILTER_KIND[self.recent_filter.min(3)];
        self.recent.iter().enumerate().filter(|(_, r)| kind == 0 || recent_kind(r) == kind).map(|(i, _)| i).collect()
    }

    /// The rows of the list that are in view: the file's number, its box, and the top of the day's caption when the row begins
    /// a day.
    pub(super) fn recent_rows(&self) -> Vec<(usize, Rect, Option<f32>)> {
        let list = self.list_rect();
        // the compact list has no card of its own around it: its rows take all of it but the room of the scroll bar
        let (pad, x, w) = if self.is_compact() { (0.0, list.x, list.w - 10.0) } else { (6.0, list.x + 8.0, list.w - 16.0) };
        let (mut y, mut day) = (list.y + pad, None);
        let mut out = Vec::new();
        for i in self.recent_indices().into_iter().skip(self.recent_scroll) {
            let cap = (day != Some(self.recent[i].day)).then_some(y);
            if cap.is_some() {
                y += 30.0;
                day = Some(self.recent[i].day);
            }
            if y + 52.0 > list.y + list.h - pad {
                break;
            }
            out.push((i, Rect::new(x, y, w, 52.0), cap));
            y += 52.0;
        }
        out
    }

    /// How many rows the list can be scrolled by: until the last file stands at its foot.
    pub(super) fn recent_scroll_max(&self) -> usize {
        let n = self.recent_indices().len();
        let pads = if self.is_compact() { 0.0 } else { 12.0 };
        let fit = (((self.list_rect().h - pads - 30.0) / 52.0).floor() as usize).max(1);
        n.saturating_sub(fit.saturating_sub(1).max(1))
    }

    /// A row's buttons from its right end: remove, show in its folder, and for a folder open it in the terminal.
    pub(super) fn row_buttons(&self, i: usize, r: Rect) -> Vec<(i32, Rect)> {
        let b = |n: f32| Rect::new(r.x + r.w - 8.0 - 32.0 - n * 34.0, r.cy() - 16.0, 32.0, 32.0);
        let mut v = vec![(R_REMOVE + i as i32, b(0.0)), (R_FOLDER + i as i32, b(1.0))];
        if self.term.is_some() && self.recent.get(i).is_some_and(|r| r.dir) {
            v.push((R_TERM + i as i32, b(2.0)));
        }
        v
    }

    // the open folder

    /// The folder's box, how many columns its apps stand in, and the middle of its tile in the grid (the box grows out of it).
    pub(super) fn folder_box(&self, slot: usize) -> Option<(Rect, usize, (f32, f32))> {
        let (i, _, apps) = self.folder_cell(slot)?;
        if self.is_compact() {
            // in place of the tabs, the grid and its dots
            let (row, g) = (self.lay.tabs_row(), self.lay.grid());
            let cell = self.lay.cell(i, self.page as f32);
            return Some((Rect::new(g.x, row.y, g.w, g.y + g.h + 24.0 - row.y), self.lay.cols, (cell.cx(), cell.y + 36.0)));
        }
        let n = apps.len();
        let cols = if n == 3 { 3 } else if n <= 4 { 2 } else if n <= 9 { 3 } else { 4 };
        let rows = n.div_ceil(cols).max(1);
        let (w, h) = (cols as f32 * 128.0 + 48.0, 78.0 + rows as f32 * CELL);
        let (g, a) = (self.lay.grid(), self.lay.area);
        let top = (g.cy() - h / 2.0).min(a.y + a.h - h - 24.0).max(a.y + 24.0);
        let cell = self.lay.cell(i, self.page as f32);
        Some((Rect::new((self.lay.cx - w / 2.0).round(), top.round(), w, h), cols, (cell.cx(), cell.y + 45.0)))
    }

    pub(super) fn kid_rect(b: Rect, cols: usize, k: usize) -> Rect {
        Rect::new(b.x + 24.0 + (k % cols) as f32 * 128.0, b.y + 14.0 + 44.0 + 4.0 + (k / cols) as f32 * CELL, 128.0, CELL)
    }

    // the open folder of the compact view: a head of 40, and under it the apps in the grid's own cells, which scroll

    /// The part of the folder at `b` its apps show in.
    pub(super) fn kids_view(&self, b: Rect) -> Rect {
        Rect::new(b.x, b.y + 48.0, b.w, b.h - 48.0)
    }

    /// App `k` of the folder when the apps are scrolled by `scroll`.
    pub(super) fn kid_cell(&self, b: Rect, k: usize, scroll: f32) -> Rect {
        let (v, (w, h)) = (self.kids_view(b), self.lay.cell);
        Rect::new(v.x + (k % self.lay.cols) as f32 * w, v.y + (k / self.lay.cols) as f32 * h - scroll, w, h)
    }

    pub(super) fn kids_scroll_max(&self, slot: usize) -> f32 {
        let (Some((b, cols, _)), Some((_, _, apps))) = (self.folder_box(slot), self.folder_cell(slot)) else { return 0.0 };
        (apps.len().div_ceil(cols) as f32 * self.lay.cell.1 - self.kids_view(b).h).max(0.0)
    }

    /// The place of the open folder under a point: past the last app it is the last one's; `None` outside the folder.
    pub(super) fn kid_place(&self, x: f32, y: f32) -> Option<usize> {
        let slot = self.folder?;
        let (b, cols, _) = self.folder_box(slot)?;
        let last = self.folder_cell(slot)?.2.len().checked_sub(1)?;
        let (area, first) = if self.is_compact() { (self.kids_view(b), self.kid_cell(b, 0, self.folder_scroll)) } else { (b, Self::kid_rect(b, cols, 0)) };
        let at = |d: f32, size: f32| (d / size).floor().max(0.0) as usize;
        area.contains(x, y).then(|| (at(y - first.y, first.h) * cols + at(x - first.x, first.w).min(cols - 1)).min(last))
    }

    /// The dragged app of the open folder, or the folder under it, has moved: the place it would take now.
    pub(super) fn kid_over(&mut self) {
        let Some((x, y)) = self.kid.as_ref().filter(|d| d.live).map(|d| d.at) else { return };
        let over = self.kid_place(x, y).map(Drop::Cell);
        if let Some(d) = &mut self.kid {
            d.over = over;
        }
    }

    /// Where app `k` of the open folder stands while one of them is dragged: the others make room for it.
    pub(super) fn kid_now(&self, k: usize) -> usize {
        let Some((from, to)) = self.kid.as_ref().filter(|d| d.live).and_then(|d| if let Some(Drop::Cell(to)) = d.over { Some((d.cell, to)) } else { None }) else { return k };
        if k == from {
            to
        } else if from < k && k <= to {
            k - 1
        } else if to <= k && k < from {
            k + 1
        } else {
            k
        }
    }

    /// The box app `k` of the open folder is drawn in (`place` gives the box of a place), and whether it is the one in the hand.
    pub(super) fn kid_box(&self, f: &mut Frame<'_>, k: usize, place: impl Fn(usize) -> Rect) -> (Rect, bool) {
        let live = self.kid.as_ref().filter(|d| d.live);
        let held = live.is_some_and(|d| d.cell == k);
        let (r, to) = (place(k), place(self.kid_now(k)));
        // once it is let go the apps are in their new order: nothing is left to slide
        let dur = if live.is_some() && !held { 180 } else { 0 };
        let (dx, dy) = (f.tween(KID + k as i32, 6, to.x - r.x, dur, EASE), f.tween(KID + k as i32, 7, to.y - r.y, dur, EASE));
        (r.shift(dx, dy), held)
    }

    /// The way back and the title in the head of the folder at `b`.
    pub(super) fn folder_head(&self, b: Rect) -> (Rect, Rect) {
        (Rect::new(b.x - 4.0, b.y + 4.0, 32.0, 32.0), Rect::new(b.x + 32.0, b.y + 4.0, self.title_w, 32.0))
    }

    // the question over the compact card

    /// The box of "Uninstall ..?" and its two buttons: a little over the middle of the card.
    pub(super) fn ask_rects(&self) -> Option<(Rect, Rect, Rect)> {
        let k = self.lay.card.filter(|_| self.ask.is_some())?;
        let (w, h) = (380.0f32.min(k.w - 24.0), 192.0 + 19.5 * self.ask_lines as f32);
        let y = (k.y + k.h * 0.47 - 110.0).min(k.y + k.h - h - 12.0).max(k.y + 12.0);
        let b = Rect::new((self.lay.cx - w / 2.0).round(), y.round(), w, h);
        let bw = (w - 44.0 - 8.0) / 2.0;
        let no = Rect::new(b.x + 22.0, b.y + h - 16.0 - 40.0, bw, 40.0);
        Some((b, no, no.shift(bw + 8.0, 0.0)))
    }

    // the edges of the page

    /// The strip at the grid's left (-1) or right (1) edge that turns the page for an app held over it; only where there is a page.
    pub(super) fn edge_rect(&self, way: isize) -> Option<Rect> {
        let there = self.is_compact() && self.page.checked_add_signed(way).is_some_and(|p| p < self.pages());
        let g = self.lay.grid();
        there.then(|| Rect::new(if way < 0 { g.x } else { g.x + g.w - 22.0 }, g.y, 22.0, g.h))
    }

    // the menu

    pub(super) fn menu_rect(&self, m: &Menu) -> Rect {
        let h = 12.0 + m.rows.iter().map(MenuRow::height).sum::<f32>();
        let a = self.lay.area;
        let x = m.at.0.min(a.x + a.w - MENU_W - 8.0).max(a.x + 8.0);
        let y = m.at.1.min(a.y + a.h - h - 8.0).max(a.y + 8.0);
        Rect::new(x.round(), y.round(), MENU_W, h)
    }

    /// The rows of the open menu, each with its box.
    pub(super) fn menu_rows(&self) -> Vec<(usize, Rect)> {
        let Some(m) = &self.menu else { return Vec::new() };
        Self::rows_in(self.menu_rect(m), &m.rows)
    }

    fn rows_in(b: Rect, rows: &[MenuRow]) -> Vec<(usize, Rect)> {
        let mut y = b.y + 6.0;
        rows.iter()
            .enumerate()
            .map(|(i, r)| {
                let rect = Rect::new(b.x + 6.0, y, b.w - 12.0, r.height());
                y += r.height();
                (i, rect)
            })
            .collect()
    }

    /// The open submenu's box: beside the menu (on its other side when there is no room), its first row level with the row that
    /// opened it.
    pub(super) fn sub_rect(&self) -> Option<Rect> {
        let m = self.menu.as_ref()?;
        let (of, rows) = m.sub.as_ref()?;
        let b = self.menu_rect(m);
        let at = m.rows.iter().position(|r| matches!(r, MenuRow::Sub { of: o, .. } if o == of))?;
        let top = self.menu_rows().get(at)?.1.y - 6.0;
        let h = 12.0 + rows.iter().map(MenuRow::height).sum::<f32>();
        let a = self.lay.area;
        // over the veil the submenu laps over the menu's edge; over other windows it stands 4 px off it, and is never very long
        let (gap, h) = if self.is_compact() { (4.0, h.min(SUB_MAX)) } else { (-4.0, h) };
        let x = if b.x + b.w + gap + MENU_W <= a.x + a.w - 8.0 { b.x + b.w + gap } else { b.x - MENU_W - gap };
        let y = top.min(a.y + a.h - h - 8.0).max(a.y + 8.0);
        Some(Rect::new(x.round(), y.round(), MENU_W, h))
    }

    /// The rows of the open submenu, each with its box.
    pub(super) fn sub_rows(&self) -> Vec<(usize, Rect)> {
        match (self.sub_rect(), self.menu.as_ref().and_then(|m| Some((m.sub.as_ref()?, m.scroll)))) {
            (Some(b), Some(((_, rows), scroll))) => Self::rows_in(b.shift(0.0, -scroll), rows),
            _ => Vec::new(),
        }
    }

    /// How far the open submenu can be scrolled.
    pub(super) fn sub_scroll_max(&self) -> f32 {
        match (self.sub_rect(), self.menu.as_ref().and_then(|m| m.sub.as_ref())) {
            (Some(b), Some((_, rows))) => (12.0 + rows.iter().map(MenuRow::height).sum::<f32>() - b.h).max(0.0),
            _ => 0.0,
        }
    }

    /// What the pointer would drop the dragged app on.
    pub(super) fn drop_at(&self, x: f32, y: f32) -> Option<Drop> {
        let from = self.drag.as_ref().map(|d| d.cell);
        // the edges stand over the apps of the first and the last column
        if let Some(way) = [-1, 1].into_iter().find(|&w| self.edge_rect(w).is_some_and(|r| r.contains(x, y))) {
            return Some(Drop::Edge(way));
        }
        match self.chip_at(x, y) {
            Some(None) => return Some(Drop::NewTab),
            // "All apps" takes no drop: every app is in it already
            Some(Some(i)) => return (i > 0).then(|| Drop::Tab(i - 1)),
            None => {}
        }
        if !self.lay.grid().contains(x, y) {
            return None;
        }
        let per = self.lay.per_page();
        let mut shown = self.page * per..self.cells.len().min((self.page + 1) * per);
        let on = shown.find(|&i| self.lay.cell(i, self.page as f32).contains(x, y));
        // the sides of a cell are the places beside it
        if self.picking.is_none() {
            let gap = match on {
                Some(i) => {
                    let r = self.lay.cell(i, self.page as f32);
                    let side = (x - r.x) / r.w;
                    if side < GAP_SIDE { Some((i, false)) } else if side > 1.0 - GAP_SIDE { Some((i, true)) } else { None }
                }
                // past the last app: the end of the tab
                None => self.cells.len().checked_sub(1).map(|i| (i, true)),
            };
            if let Some((i, after)) = gap {
                // beside its own place it stays where it is
                let to = i + usize::from(after);
                return from.is_none_or(|f| to != f && to != f + 1).then_some(Drop::Gap(i, after));
            }
        }
        on.filter(|&i| Some(i) != from).map(Drop::Cell)
    }

    /// How far cell `i` steps aside for an app held between it and its neighbour (-1..1, to the left or to the right).
    pub(super) fn aside(&self, i: usize) -> f32 {
        let Some(Drop::Gap(g, after)) = self.drag.as_ref().filter(|d| d.live).and_then(|d| d.over) else { return 0.0 };
        let (to, cols) = (g + usize::from(after), self.lay.cols);
        // only the two of the same row: the place at the end of a row has no neighbour on its right
        if i / cols != g / cols {
            0.0
        } else if i + 1 == to {
            -1.0
        } else if i == to {
            1.0
        } else {
            0.0
        }
    }
}
