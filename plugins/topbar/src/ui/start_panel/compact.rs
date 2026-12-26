//! The compact size of the launcher: the same tabs, folders, search and recent files in a card of 640 by 714 over the bar. Here is
//! what only the card has: its material, its way in and out, the look of its cells, an open folder in the grid's place, the edges
//! that turn the page under a dragged app, the one-line tip and the question before an app is removed. What stands where is in
//! `layout.rs` (`Lay::compact`), what a click does in `content.rs` and `edit.rs`, the same for both sizes.
use super::*;

/// An app's tile and the rounding of a cell in the card.
pub(super) const TILE_C: f32 = 48.0;
const CELL_R: f32 = 14.0;
/// The widest a name under a tile may be before it takes a second line.
const NAME_W: f32 = 94.0;
/// How long a dragged app is held over the edge before the page turns.
const EDGE_MS: u64 = 600;
const G_TIP: &str = "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM16.5 13.5v6M13.5 16.5h6";
const G_BIN: &str = "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13";
const RED: u32 = 0xe5484d;

/// How a cell of the grid stands in this frame (see `StartPanel::draw_cell`).
pub(super) struct CellNow {
    pub(super) by_keys: bool,
    pub(super) merge: f32,
    pub(super) hot: f32,
    pub(super) dragged: bool,
    /// In the picker: whether the app is chosen.
    pub(super) ticked: Option<bool>,
}

impl StartPanel {
    // ---- the card ----

    /// The card: `rgba(27,28,34,.94)` over a blur of 30; of the bar's glass when the bar is of glass: lighter, over a wider blur.
    pub(super) fn card_look(&self) -> Look {
        let light = self.light().unwrap_or_else(style::light);
        let (tint, blur) = match self.glass {
            None => (Rgba::css(27, 28, 34, 0.94), 30.0),
            Some(g) => {
                let (a, blur) = match g.density {
                    style::GlassDensity::Clear => (0.6, 32.0),
                    style::GlassDensity::Regular => (0.7, 48.0),
                    style::GlassDensity::Frosted => (0.82, 48.0),
                };
                (if light { raw(0xf8f9fc).alpha(a + 0.12) } else { raw(0x16171f).alpha(a) }, blur)
            }
        };
        Look {
            radius: 22.0,
            tint,
            blur,
            saturate: 1.5,
            ring_out: if light { raw(0x14161e).alpha(0.14) } else { Rgba::new(0.0, 0.0, 0.0, 0.55) },
            ring_in: Rgba::white(0.09),
            top_light: Rgba::TRANSPARENT,
            shadow: Shadow { dy: 30.0, blur: 80.0, color: raw(0x040614).alpha(0.5) },
            scrim: None,
        }
    }

    /// `d` px towards the bar: where the card comes from.
    pub(super) fn bar_shift(&self, d: f32) -> (f32, f32) {
        match self.side {
            Side::Bottom => (0.0, d),
            Side::Left => (-d, 0.0),
            Side::Right => (d, 0.0),
        }
    }

    /// The light on a card of glass: a sheen from its top and a lit edge.
    fn draw_glass(&self, c: &mut Canvas<'_>, k: Rect) {
        let Some(g) = self.glass else { return };
        let (sheen, lit) = if g.light() { (0.3, 0.9) } else { (0.06, 0.42) };
        c.gradient_angle(k, 22.0, 180.0, &[(0.0, Rgba::pure_white(sheen)), (0.4, Rgba::pure_white(0.0)), (1.0, Rgba::pure_white(0.0))]);
        if g.rim {
            c.ring_gradient(k, 22.0, 1.0, &[(0.0, Rgba::pure_white(lit)), (0.3, Rgba::pure_white(0.06)), (0.6, Rgba::pure_white(0.0)), (1.0, Rgba::pure_white(0.14))]);
        }
    }

    pub(super) fn draw_card(&mut self, c: &mut Canvas<'_>, f: &mut Frame<'_>, accent: Rgba, k: Rect) {
        self.draw_glass(c, k);
        let up = f.tween(K_ASK, 1, f32::from(self.ask.is_some()), 260, SNAP);
        let asked = f.tween(K_ASK, 0, f32::from(self.ask.is_some()), 180, EASE);
        if self.ask.is_some() {
            // `blur(6px)` over the card and the dim of the question
            c.softened(k, 6.0 * asked, |c| self.draw_page(c, f, accent, k));
            c.fill(k, 22.0, raw(0x04060c).alpha(0.42 * asked));
            // `fadeUp`
            c.faded(up, |c| c.transformed(0.0, 0.0, 1.0, 0.0, 8.0 * (1.0 - up), |c| self.draw_ask(c, f, accent)));
        } else {
            self.draw_page(c, f, accent, k);
        }
        self.draw_ghost(c);
        self.draw_menu(c, f, accent);
        self.draw_toast(c, f, accent);
    }

    /// Everything of the card but what stands over it.
    fn draw_page(&mut self, c: &mut Canvas<'_>, f: &mut Frame<'_>, accent: Rgba, k: Rect) {
        // the foot's own shade, in the card's rounding
        let foot = self.lay.foot();
        c.clipped(foot, |c| c.fill(k, 22.0, Rgba::white(0.025)));
        c.fill(Rect::new(foot.x, foot.y, foot.w, 1.0), 0.0, Rgba::white(0.07));
        self.draw_field(c, f, accent);
        if self.searching() {
            self.draw_list(c, f, accent);
        } else {
            let view = f.tween(K_VIEW, 0, f32::from(self.recent_view), 300, SNAP);
            if view > 0.0 {
                c.faded(view, |c| c.transformed(0.0, 0.0, 1.0, 0.0, 8.0 * (1.0 - view), |c| self.draw_recent_view(c, f, accent)));
            }
            if view < 1.0 {
                c.faded(1.0 - view, |c| {
                    // an open folder takes the place of the tabs, the apps and the dots; the recent files stay
                    let open = f.tween(K_FOLDER, 0, f32::from(self.folder.is_some()), if self.folder.is_some() { 240 } else { 160 }, if self.folder.is_some() { SNAP } else { EXIT });
                    c.faded(1.0 - open, |c| self.draw_apps(c, f, accent));
                    self.draw_folder_card(c, f, accent, open);
                    if self.lay.shelf && self.welcome() {
                        self.draw_tip_line(c, f);
                    } else if self.shelf_shown() {
                        self.draw_shelf(c, f);
                    }
                });
            }
        }
        self.draw_foot(c, f, accent);
    }

    // ---- the cells ----

    /// Measures the names of the cells that show: a name takes one line, or two of about the same length (`text-wrap: balance`).
    pub(super) fn wrap_names(&mut self, c: &mut Canvas<'_>, names: &[String]) {
        for name in names {
            if self.wraps.contains_key(name) {
                continue;
            }
            let w = Self::balanced(c, name, Font::new(12.0, 500), NAME_W);
            self.wraps.insert(name.clone(), w);
        }
    }

    /// The narrowest box in which a text takes no more lines than in one `max` wide (`text-wrap: balance`).
    fn balanced(c: &mut Canvas<'_>, s: &str, font: Font, max: f32) -> f32 {
        let n = c.lines(s, font, max);
        if n < 2 {
            return max;
        }
        let (mut low, mut w) = (c.measure(s, font) / n as f32, max);
        while w - low > 1.0 {
            let mid = (low + w) / 2.0;
            if c.lines(s, font, mid) > n { low = mid } else { w = mid }
        }
        w.ceil().min(max)
    }

    /// An app's name under its tile, in a cell at `r`; `fresh`: with the dot of an app that has just been added.
    fn draw_name_c(&self, c: &mut Canvas<'_>, name: &str, r: Rect, fresh: Option<Rgba>) {
        let w = self.wraps.get(name).copied().unwrap_or(NAME_W);
        let mut x = r.cx() - w / 2.0;
        if let Some(accent) = fresh {
            // the dot and its 5 px of air stand before the name, and the two are centred together
            let first = c.measure(name, Font::new(12.0, 500)).min(w);
            x += 5.5;
            c.circle(r.cx() + 5.5 - first / 2.0 - 5.0 - 3.0, r.y + 68.0 + 8.0, 3.0, accent.accent_text());
        }
        c.text_wrapped_centred(name, Rect::new(x, r.y + 68.0, w, 30.0), Font::new(12.0, 500), INK, 15.0, 2);
    }

    /// An app's picture in the card: its tile of 48, or its icon with the shadow of its shape.
    pub(super) fn draw_art_c(c: &mut Canvas<'_>, art: Art, at: (f32, f32)) {
        let r = Rect::new(at.0 - TILE_C / 2.0, at.1 - TILE_C / 2.0, TILE_C, TILE_C);
        match art {
            Art::Tile(d, a, b) => {
                c.shadow(r, CELL_R, 3.0, 7.0, Rgba::new(0.0, 0.0, 0.0, 0.2));
                Self::draw_tile(c, (d, a, b), r, CELL_R, 23.0, 0.26);
            }
            Art::Icon(ic) => {
                c.icon_shadow(ic, r, 3.0, 5.0, Rgba::new(0.0, 0.0, 0.0, 0.22));
                c.hicon(ic, r, 1.0);
            }
            Art::Wait => {}
        }
    }

    /// A folder's tile: one app shows big, up to four in two columns (a lone last one in the middle), more in three.
    fn draw_folder_c(&self, c: &mut Canvas<'_>, apps: &[App], (cx, cy): (f32, f32)) {
        let r = Rect::new(cx - TILE_C / 2.0, cy - TILE_C / 2.0, TILE_C, TILE_C);
        c.fill(r, CELL_R, Rgba::white(0.1));
        c.ring(r, CELL_R, 1.0, Rgba::white(0.1));
        let (cols, size, gap) = match apps.len() {
            0 | 1 => (1, 26.0, 0.0),
            2..=4 => (2, 17.0, 3.0),
            _ => (3, 10.5, 2.5),
        };
        let n = apps.len().min(cols * cols);
        let span = |k: usize| k as f32 * size + k.saturating_sub(1) as f32 * gap;
        let top = cy - span(n.div_ceil(cols)) / 2.0;
        for (k, a) in apps.iter().take(n).enumerate() {
            let row = k / cols;
            let in_row = (n - row * cols).min(cols);
            let at = Rect::new(cx - span(in_row) / 2.0 + (k % cols) as f32 * (size + gap), top + row as f32 * (size + gap), size, size);
            match self.art(a) {
                Art::Tile(d, top, bottom) => {
                    c.gradient_angle(at, size * 0.29, 160.0, &[(0.0, raw(top)), (1.0, raw(bottom))]);
                    if size >= 18.0 {
                        c.icon(d, (at.cx(), at.cy()), 16.0, 2.3, Rgba::pure_white(1.0), 0.0);
                    }
                }
                Art::Icon(ic) => c.hicon(ic, at, 1.0),
                Art::Wait => c.fill(at, size * 0.29, Rgba::white(0.3)),
            }
        }
    }

    pub(super) fn draw_cell_c(&self, c: &mut Canvas<'_>, f: &mut Frame<'_>, i: usize, r: Rect, accent: Rgba, now: &CellNow) {
        c.fill(r, CELL_R, Rgba::white(if now.by_keys { 0.08 } else { 0.06 * now.hot }));
        if now.by_keys {
            c.ring(r, CELL_R, 1.5, accent.alpha(0.55));
        }
        if now.merge > 0.0 {
            c.fill(r, CELL_R, accent.alpha(0.2 * now.merge));
            c.ring(r, CELL_R, 1.5, accent.alpha(now.merge));
        }
        let at = (r.cx(), r.y + 36.0);
        let opacity = if now.dragged { 0.35 } else if now.ticked == Some(false) { 0.5 + 0.35 * now.hot } else { 1.0 };
        c.faded(opacity, |c| {
            c.transformed(at.0, at.1, if now.dragged { 0.9 } else { 1.0 + 0.08 * now.merge }, 0.0, 0.0, |c| match &self.cells[i] {
                Cell::App(a) => Self::draw_art_c(c, self.art(a), at),
                Cell::Folder { apps, .. } => self.draw_folder_c(c, apps, at),
            });
            // the tick is a part of the picture: it is as faint as an app that is not chosen
            if let Some(on) = now.ticked {
                let k = f.tween(i as i32, 4, f32::from(on), 250, SPRING);
                Self::draw_tick(c, (r.cx() + 22.0, r.y + 16.0), 10.0, k, accent);
            }
        });
        let (name, fresh) = match &self.cells[i] {
            Cell::App(a) => (a.name.as_str(), self.just_added(a)),
            Cell::Folder { name, .. } => (name.as_str(), false),
        };
        self.draw_name_c(c, name, r, fresh.then_some(accent));
    }

    /// The app was pinned to Start a moment ago (the made-up machine has one).
    fn just_added(&self, a: &App) -> bool {
        if self.fixed { a.name == "Blender" } else { apps::just_pinned().is_some_and(|j| j.0 == a.path) }
    }

    // ---- the open folder ----

    /// What of the open folder at `b` is under a point.
    pub(super) fn hit_folder_card(&self, b: Rect, x: f32, y: f32) -> i32 {
        let (back, title) = self.folder_head(b);
        if back.contains(x, y) {
            return F_CLOSE;
        }
        if title.contains(x, y) {
            return F_TITLE;
        }
        let n = self.folder.and_then(|s| self.folder_cell(s)).map_or(0, |f| f.2.len());
        let kid = self.kids_view(b).contains(x, y).then(|| (0..n).find(|&k| self.kid_cell(b, k, self.folder_scroll).contains(x, y))).flatten();
        kid.map_or(F_BOX, |k| KID + k as i32)
    }

    /// The keys came to app `k` of the open folder: it scrolls into view.
    pub(super) fn reveal_kid(&mut self, k: usize) {
        let Some(slot) = self.folder else { return };
        let Some((b, ..)) = self.folder_box(slot) else { return };
        let (v, r) = (self.kids_view(b), self.kid_cell(b, k, 0.0));
        let (top, bottom) = (r.y - v.y, r.y + r.h - v.y);
        self.folder_scroll = self.folder_scroll.max(bottom - v.h).min(top).clamp(0.0, self.kids_scroll_max(slot));
    }

    /// The keys came to row `i` of the open submenu: it scrolls into view.
    pub(super) fn reveal_sub(&mut self, i: usize) {
        let (Some(b), Some(r)) = (self.sub_rect(), self.sub_rows().get(i).map(|r| r.1)) else { return };
        let max = self.sub_scroll_max();
        if let Some(m) = &mut self.menu {
            m.scroll = (m.scroll + (r.y + r.h - (b.y + b.h - 6.0)).max(0.0) - (b.y + 6.0 - r.y).max(0.0)).clamp(0.0, max);
        }
    }

    /// The wheel over what scrolls only in the card: a long submenu, an open folder. True: it was taken.
    pub(super) fn wheel_over(&mut self, x: f32, y: f32, up: bool) -> bool {
        let by = |d: f32| if up { -d } else { d };
        if self.ask.is_some() {
            return true;
        }
        if self.menu.is_some() {
            if self.sub_rect().is_some_and(|b| b.contains(x, y)) {
                let max = self.sub_scroll_max();
                if let Some(m) = &mut self.menu {
                    m.scroll = (m.scroll + by(72.0)).clamp(0.0, max);
                }
            }
            return true;
        }
        if let Some(slot) = self.folder {
            self.folder_scroll = (self.folder_scroll + by(self.lay.cell.1)).clamp(0.0, self.kids_scroll_max(slot));
            self.kid_over();
            return true;
        }
        false
    }

    /// The open folder where the tabs and the grid were: the way back, its name, how many apps it has, and the apps in the grid's
    /// own cells. It grows out of its tile (`foC`) and shrinks a little as it goes (`foCo`).
    fn draw_folder_card(&mut self, c: &mut Canvas<'_>, f: &mut Frame<'_>, accent: Rgba, open: f32) {
        if open <= 0.005 {
            self.folder_was = self.folder;
            return;
        }
        let Some(slot) = self.folder.or(self.folder_was) else { return };
        let Some((b, _, origin)) = self.folder_box(slot) else { return };
        let Some((_, name, apps)) = self.folder_cell(slot).map(|(i, n, a)| (i, n.to_string(), a.to_vec())) else { return };
        self.wrap_names(c, &apps.iter().map(|a| a.name.clone()).collect::<Vec<_>>());
        let font = Font::new(15.0, 600);
        self.title_w = match &self.edit {
            Edit::Folder { name } => (c.measure(name, font) + 24.0).max(130.0),
            _ => c.measure(&name, font) + 16.0,
        }
        .min(b.w - 160.0)
        .ceil();
        let (back, title) = self.folder_head(b);
        let max = self.kids_scroll_max(slot);
        let scroll = f.tween(K_KIDS, 0, self.folder_scroll, 180, EASE);
        let from = if self.folder.is_some() { 0.7 } else { 0.8 };
        c.faded(open, |c| {
            c.transformed(origin.0, origin.1, from + (1.0 - from) * open, 0.0, 0.0, |c| {
                let hot = f.hover(F_CLOSE, 200, EASE);
                c.fill(back, 9.0, Rgba::white(0.1 * hot));
                c.icon(G_LEFT, (back.cx(), back.cy()), 18.0, 2.2, SOFT.mix(INK, hot), 0.0);
                if let Edit::Folder { name } = &self.edit {
                    Self::draw_input(c, f, title, (9.0, font, false), Some(8.0), (name, self.all, ""), accent);
                } else {
                    c.fill(title, 9.0, Rgba::white(0.08 * f.hover(F_TITLE, 200, EASE)));
                    c.text_fit(&name, Rect::new(title.x + 8.0, title.y, title.w - 14.0, title.h), font, INK, Align::Start);
                }
                let count = match apps.len() {
                    1 => t!("1 приложение", "1 app", ja: "1 個のアプリ", pt: "1 app", zh: "1 个应用").to_string(),
                    n => tf!("Приложений: {}", "{} apps", ja: "{} 個のアプリ", pt: "{} apps", zh: "{} 个应用", n),
                };
                c.text(&count, Rect::new(b.x + b.w - 160.0, b.y, 160.0, 40.0), Font::new(12.0, 400), DIM, Align::End);
                let v = self.kids_view(b);
                let fade = |more: f32| more.clamp(0.0, 18.0);
                c.faded_edges(v, fade(scroll), fade(max - scroll), |c| {
                    for (k, app) in apps.iter().enumerate() {
                        let (r, held) = self.kid_box(f, k, |k| self.kid_cell(b, k, scroll));
                        if r.y + r.h < v.y || r.y > v.y + v.h {
                            continue;
                        }
                        if held {
                            c.faded(0.35, |c| Self::draw_art_c(c, self.art(app), (r.cx(), r.y + 36.0)));
                            continue;
                        }
                        let id = KID + k as i32;
                        let hot = if self.kid.as_ref().is_some_and(|d| d.live) { 0.0 } else { f.hover(id, 200, EASE) };
                        let (hot, by_keys) = (hot, self.keys.get() && f.hover == Some(id));
                        c.fill(r, CELL_R, Rgba::white(if by_keys { 0.08 } else { 0.06 * hot }));
                        if by_keys {
                            c.ring(r, CELL_R, 1.5, accent.alpha(0.55));
                        }
                        Self::draw_art_c(c, self.art(app), (r.cx(), r.y + 36.0));
                        self.draw_name_c(c, &app.name, r, None);
                    }
                });
            });
        });
    }

    // ---- the edges of the page ----

    /// A dragged app rests on an edge of the grid: after .6 s the page turns, and again while there is a page to turn to.
    pub(super) fn hold_edge(&mut self, now: u64) {
        let Some((at, Drop::Edge(way))) = self.drag.as_ref().filter(|d| d.live).and_then(|d| Some((d.at, d.over?))) else {
            self.edge_t0 = None;
            return;
        };
        let t0 = *self.edge_t0.get_or_insert(now);
        if now >= t0.saturating_add(EDGE_MS) {
            self.page = self.page.saturating_add_signed(way).min(self.pages() - 1);
            self.edge_t0 = None;
            let over = self.drop_at(at.0, at.1);
            if let Some(d) = &mut self.drag {
                d.over = over;
            }
        }
        self.busy_until = self.busy_until.max(now + EDGE_MS);
    }

    pub(super) fn draw_edges(&self, c: &mut Canvas<'_>, f: &mut Frame<'_>, accent: Rgba) {
        let drag = self.drag.as_ref().filter(|d| d.live);
        for (n, way, glyph) in [(0, -1, G_LEFT), (1, 1, G_RIGHT)] {
            let r = self.edge_rect(way).filter(|_| drag.is_some());
            let shown = f.tween(K_EDGE + n, 0, f32::from(r.is_some()), 160, EASE);
            let on = f.tween(K_EDGE + n, 1, f32::from(drag.is_some_and(|d| d.over == Some(Drop::Edge(way)))), 160, EASE);
            let Some(r) = r else { continue };
            c.faded(shown, |c| {
                c.fill(r, 9.0, Rgba::white(0.05 * (1.0 - on)));
                c.fill(r, 9.0, accent.accent_fill().fade(on));
                c.ring(r, 9.0, 1.5, Rgba::white(0.12 * (1.0 - on)));
                c.icon(glyph, (r.cx(), r.cy()), 18.0, 2.2, MUTED.mix(ON_ACCENT, on), 0.0);
            });
        }
    }

    // ---- what stands under or instead of the grid ----

    /// The first time: one line in place of the recent files, until "Got it".
    fn draw_tip_line(&mut self, c: &mut Canvas<'_>, f: &mut Frame<'_>) {
        let label = t!("Понятно", "Got it", ja: "OK", pt: "Entendi", zh: "知道了");
        self.got_w = (c.measure(label, Font::new(13.0, 600)) + 28.0).ceil();
        let (r, got) = (self.tip_line(), self.got_it_rect());
        let hot = f.hover(GOT_IT, 200, EASE);
        f.rise(160, 300, SNAP, 8.0, 1.0).draw(c, (r.cx(), r.cy()), |c| {
            c.fill(r, 12.0, Rgba::white(0.05));
            c.icon(G_TIP, (r.x + 16.0 + 9.0, r.cy()), 18.0, 1.8, SOFT, 0.0);
            let text = t!("Перетащите одно приложение на другое, чтобы создать папку", "Drop one app onto another to make a folder", ja: "アプリを別のアプリに重ねるとフォルダーになります", pt: "Solte um app sobre outro para criar uma pasta", zh: "把一个应用拖到另一个上即可创建文件夹");
            c.text_fit(text, Rect::new(r.x + 46.0, r.y, got.x - 12.0 - r.x - 46.0, r.h), Font::new(13.0, 400), SOFT, Align::Start);
            c.fill(got, 9.0, Rgba::white(0.08 + 0.04 * hot));
            c.text(label, got, Font::new(13.0, 600), INK, Align::Center);
        });
    }

    /// The picker's field matches no app: what to do about it, in the middle of the grid.
    pub(super) fn draw_no_match_c(&mut self, c: &mut Canvas<'_>, f: &mut Frame<'_>, text: &str) {
        let g = self.lay.grid();
        let label = t!("Очистить поиск", "Clear search", ja: "検索をクリア", pt: "Limpar pesquisa", zh: "清除搜索");
        self.choose_w = (c.measure(label, Font::new(13.0, 600)) + 28.0).ceil();
        let Some(button) = self.clear_pick_rect() else { return };
        let (cx, top) = (self.lay.cx, button.y - 134.0);
        let b = Rect::new(cx - 28.0, top, 56.0, 56.0);
        c.fill(b, 16.0, Rgba::white(0.08));
        c.ring(b, 16.0, 1.0, Rgba::white(0.1));
        c.icon(icons::SEARCH, (b.cx(), b.cy()), 22.0, 2.0, MUTED, 0.0);
        c.text_fit(text, Rect::new(g.x, top + 70.0, g.w, 18.0), Font::new(15.0, 600), INK, Align::Center);
        let hint = t!("Проверьте, нет ли опечатки, или введите часть названия.", "Check the spelling, or type a part of the name.", ja: "つづりを確認するか、名前の一部を入力してください。", pt: "Verifique a grafia ou digite parte do nome.", zh: "请检查拼写，或输入名称的一部分。");
        c.text_fit(hint, Rect::new(g.x, top + 96.0, g.w, 17.0), Font::new(13.0, 400), MUTED, Align::Center);
        c.fill(button, 10.0, Rgba::white(0.08 + 0.06 * f.hover(CLEAR_PICK, 200, EASE)));
        c.text(label, button, Font::new(13.0, 600), INK, Align::Center);
    }

    // ---- the question ----

    /// "Uninstall ..?" over the card: the app, what goes and what stays, Cancel (which has the keys) and Uninstall.
    fn draw_ask(&mut self, c: &mut Canvas<'_>, f: &mut Frame<'_>, accent: Rgba) {
        let Some((app, what)) = &self.ask else { return };
        let (name, art) = (app.name.clone(), self.art(app));
        // a Store app takes its data with it; what else a desktop app removes is for its own uninstaller to say
        let sub = match what {
            Removal::Store(_) => super::super::remove_popup::store_words(),
            _ => t!(
                "Дальше удаление ведёт деинсталлятор самого приложения. Что останется на компьютере, зависит от него.",
                "The app\u{2019}s own uninstaller takes it from here. What stays on this PC is up to it.",
                ja: "この後はアプリ自身のアンインストーラーが処理します。この PC に何が残るかはアプリによって異なります。",
                pt: "O desinstalador do próprio app continua a partir daqui. O que fica neste PC depende dele.",
                zh: "接下来由此应用自己的卸载程序处理。电脑上会保留哪些内容由它决定。"
            ),
        };
        let font = Font::new(13.0, 400);
        let room = 336.0f32.min(self.lay.grid().w - 48.0);
        self.ask_lines = c.lines(sub, font, room).clamp(1, 4);
        let sub_w = Self::balanced(c, sub, font, room);
        let Some((b, no, yes)) = self.ask_rects() else { return };
        let yes_on = self.keys.get() && f.hover == Some(ASK_YES);
        c.shadow(b, 22.0, 30.0, 80.0, Rgba::new(0.0, 0.0, 0.0, 0.55));
        c.ring(b.inset(-1.0), 23.0, 1.0, Rgba::new(0.0, 0.0, 0.0, 0.5));
        c.fill(b, 22.0, Rgba::css(16, 17, 24, 0.97));
        c.ring(b, 22.0, 1.0, Rgba::white(0.1));
        let at = (b.cx(), b.y + 22.0 + 28.0);
        let r = Rect::new(at.0 - 26.0, at.1 - 26.0, 52.0, 52.0);
        match art {
            Art::Tile(d, top, bottom) => {
                c.gradient_angle(r, 15.0, 160.0, &[(0.0, raw(top)), (1.0, raw(bottom))]);
                c.icon(d, at, 26.0, 1.9, Rgba::pure_white(1.0), 0.0);
            }
            Art::Icon(ic) => c.hicon(ic, r.inset(-2.0), 1.0),
            Art::Wait => {}
        }
        // the bin at the picture's corner, cut out of it by a ring of the box's own colour
        let bin = (at.0 + 28.0 + 6.0 - 12.0, at.1 + 28.0 + 4.0 - 12.0);
        c.circle(bin.0, bin.1, 15.0, Rgba::css(16, 17, 24, 1.0));
        c.circle(bin.0, bin.1, 12.0, raw(RED));
        c.icon(G_BIN, bin, 13.0, 2.2, Rgba::pure_white(1.0), 0.0);
        let title = tf!("Удалить «{}»?", "Uninstall {}?", ja: "「{}」をアンインストールしますか？", pt: "Desinstalar {}?", zh: "要卸载“{}”吗？", name);
        c.text_fit(&title, Rect::new(b.x + 22.0, b.y + 91.0, b.w - 44.0, 21.0), Font::new(17.0, 600), INK, Align::Center);
        c.text_wrapped_centred(sub, Rect::new(b.cx() - sub_w / 2.0, b.y + 117.0, sub_w, 19.5 * self.ask_lines as f32), font, MUTED, 19.0, self.ask_lines);
        let cancel = t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消");
        let remove = t!("Удалить", "Uninstall", ja: "アンインストール", pt: "Desinstalar", zh: "卸载");
        c.fill(no, 12.0, Rgba::white(0.08 + 0.05 * f.hover(ASK_NO, 200, EASE)));
        c.text(cancel, no, Font::new(13.0, 500), INK, Align::Center);
        c.fill(yes, 12.0, raw(RED));
        c.fill(yes, 12.0, Rgba::pure_white(0.1 * f.hover(ASK_YES, 200, EASE)));
        c.text(remove, yes, Font::new(13.0, 600), Rgba::pure_white(1.0), Align::Center);
        // the button Enter presses
        c.ring(if yes_on { yes } else { no }.inset(-3.0), 15.0, 2.0, accent.accent_text());
    }
}