use super::*;
use crate::start_demo as demo;

fn panel() -> StartPanel {
    let mut p = StartPanel::with_data(demo::data("default", 3), Side::Bottom, 56.0);
    p.fit((1440.0, 900.0));
    p
}

fn cell_named(p: &StartPanel, name: &str) -> usize {
    p.cells
        .iter()
        .position(|c| match c {
            Cell::App(a) => a.name == name,
            Cell::Folder { name: n, .. } => n == name,
        })
        .unwrap_or_else(|| panic!("no cell called {name}"))
}

fn middle(r: Rect) -> (f32, f32) {
    (r.cx(), r.cy())
}

/// Presses the left button at a point the way the frame does: the click, then the first `drag` at the same point.
fn press(p: &mut StartPanel, (x, y): (f32, f32)) -> Cx {
    let mut cx = Cx { pointer: Some((x, y)), ..Cx::default() };
    let id = p.hit(x, y).expect("something is there");
    p.click(id, Button::Left, &mut cx);
    p.drag(id, x, y);
    cx
}

fn click(p: &mut StartPanel, at: (f32, f32)) -> Cx {
    let mut cx = press(p, at);
    p.released(0, &mut cx);
    cx
}

fn right_click(p: &mut StartPanel, (x, y): (f32, f32)) {
    let mut cx = Cx { pointer: Some((x, y)), ..Cx::default() };
    let id = p.hit(x, y).expect("something is there");
    p.click(id, Button::Right, &mut cx);
}

fn type_in(p: &mut StartPanel, text: &str) {
    let mut cx = Cx::default();
    text.chars().for_each(|ch| p.text(ch, &mut cx));
}

/// Chooses the row of the open menu that carries this icon.
fn choose(p: &mut StartPanel, icon: &str) -> Cx {
    let rows = p.menu_rows();
    let i = p.menu.as_ref().expect("a menu is open").rows.iter().position(|r| matches!(r, MenuRow::Item { icon: d, .. } if *d == icon)).expect("the menu has that row");
    click(p, middle(rows[i].1))
}

#[test]
fn a_file_as_the_top_hit_has_its_folder_and_a_copy_of_its_path_as_quick_buttons() {
    let mut p = panel();
    type_in(&mut p, "invoice-november.pdf");
    assert!(p.found.top && matches!(p.found.flat[0].what.what, results::Do::File { .. }), "the file is the top hit");
    assert_eq!(p.quick().iter().map(|q| (q.0, q.1)).collect::<Vec<_>>(), [(G_FOLDER, results::How::Second), (G_COPY, results::How::Copy)]);
    let v = p.list_view();
    let go = 1080.0 - 16.0 - p.go_w - 6.0;
    assert_eq!(p.hit(go - 16.0, v.y + 46.0), Some(QUICK + 1), "the copy button is the one next to the main button");
}

#[test]
fn everything_stands_where_the_design_has_it_on_its_own_screen() {
    let l = Lay::new((1440.0, 900.0), Side::Bottom, 56.0, true);
    assert_eq!((l.area.w, l.area.h, l.cx), (1440.0, 844.0, 720.0));
    assert_eq!((l.cols, l.rows, l.desks, l.shelf, l.top), (8, 3, true, true, 28.0));
    let f = l.field();
    assert_eq!((f.x, f.y, f.w, f.h), (400.0, 170.0, 640.0, 56.0)); // 28 + the desktops' 114 + 28
    let t = l.tabs_row();
    assert_eq!((t.x, t.y, t.w, t.h), (272.0, 238.0, 896.0, 44.0));
    let g = l.grid();
    assert_eq!((g.x, g.y, g.w, g.h), (272.0, 298.0, 896.0, 336.0));
    assert_eq!(l.under_grid(false), 646.0); // "Recent": its head of 24, then the cards at 680
    let foot = l.foot();
    assert_eq!((foot.x, foot.y, foot.w, foot.h), (300.0, 780.0, 840.0, 48.0)); // `left: 300px; right: 300px; bottom: 16px`
    let (a, b, c) = (l.cell(0, 0.0), l.cell(1, 0.0), l.cell(8, 0.0));
    assert_eq!((a.x, a.y, a.w, a.h), (272.0, 298.0, 112.0, 112.0));
    assert_eq!((b.x - a.x, c.y - a.y), (112.0, 112.0));
    assert_eq!(l.cell(24, 0.0).x - a.x, 896.0); // the next page is one grid to the right
    assert_eq!(l.cell(24, 1.0).x, a.x);
}

#[test]
fn a_lower_or_narrower_screen_gives_up_what_does_not_fit() {
    let l = Lay::new((1366.0, 768.0), Side::Bottom, 56.0, true);
    assert_eq!((l.desks, l.rows, l.shelf), (false, 3, true), "the desktops go first");
    let l = Lay::new((1280.0, 660.0), Side::Bottom, 56.0, true);
    assert_eq!((l.desks, l.rows, l.shelf), (false, 2, true), "then a row of apps");
    let l = Lay::new((1024.0, 520.0), Side::Bottom, 48.0, true);
    assert_eq!((l.desks, l.rows, l.shelf), (false, 2, false), "then the recent files");
    assert_eq!(l.cols, 8);
    let l = Lay::new((800.0, 1280.0), Side::Bottom, 56.0, true);
    assert_eq!(l.cols, 6, "a narrow screen has fewer columns");
    assert!(l.top > 28.0, "and a high one has everything a little lower");
    assert!(l.foot().x >= 0.0 && l.field().w <= 800.0);
    // a bar at the side: the launcher keeps to the rest of the screen
    let l = Lay::new((1440.0, 900.0), Side::Left, 56.0, true);
    assert_eq!((l.area.x, l.area.w, l.cx), (56.0, 1384.0, 748.0));
    assert_eq!(l.area.h, 900.0);
}

#[test]
fn all_apps_lists_every_app_with_its_folders_where_the_design_has_them() {
    let p = panel();
    let names: Vec<&str> = p.cells.iter().map(|c| match c { Cell::App(a) => a.name.as_str(), Cell::Folder { name, .. } => name.as_str() }).collect();
    assert_eq!(&names[..8], ["Claude", "File manager", "Microsoft Edge", "Spotify", "Task Manager", "Outlook", "Discord", "Telegram"]);
    assert_eq!(&names[8..14], ["Settings", "Terminal", "Photos", "Disk map", "Craft", "Developer"]);
    assert_eq!(names.last(), Some(&"Utilities"));
    assert_eq!((names.len(), p.pages()), (22, 1), "an app in a folder is not listed loose");
    assert!(p.dots().is_empty(), "one page needs no dots");
}

#[test]
fn the_pointer_finds_the_field_the_chips_the_apps_and_the_foot_and_the_veil_between_them() {
    let p = panel();
    assert_eq!(p.hit(720.0, 198.0), Some(FIELD));
    assert_eq!(p.hit(p.chip(0).unwrap().cx(), 260.0), Some(TAB));
    assert_eq!(p.hit(p.chip(2).unwrap().cx(), 260.0), Some(TAB + 2));
    assert_eq!(p.hit(p.add_rect().cx(), 260.0), Some(TAB_ADD));
    assert_eq!(p.hit(272.0 + 56.0, 298.0 + 56.0), Some(0));
    assert_eq!(p.hit(272.0 + 112.0 * 5.0 + 56.0, 298.0 + 112.0 * 2.0 + 56.0), Some(21), "the last app, sixth in the third row");
    assert_eq!(p.hit(272.0 + 112.0 * 6.0 + 56.0, 298.0 + 112.0 * 2.0 + 56.0), Some(VEIL), "no app there: the veil");
    assert_eq!(p.hit(100.0, 400.0), Some(VEIL));
    assert_eq!(p.hit(310.0, 804.0), Some(USER));
    let [_, settings, power] = p.foot_rects();
    assert_eq!((p.hit(settings.cx(), settings.cy()), p.hit(power.cx(), power.cy())), (Some(SETTINGS), Some(POWER)));
    assert_eq!(p.hit(p.shelf_card(1).cx(), p.shelf_card(1).cy()), Some(RECENT + 1));
    assert_eq!(p.hit(p.show_all_rect().cx(), p.show_all_rect().cy()), Some(SHOW_ALL));
    let (tiles, add) = p.desk_rects();
    assert_eq!((tiles.len(), tiles[0].w, tiles[0].y), (3, 160.0, 28.0));
    assert_eq!(p.hit(tiles[1].cx(), tiles[1].cy()), Some(DESK_ID + 1));
    assert_eq!(p.hit(add.unwrap().cx(), 70.0), Some(NEW_DESK));
    assert_eq!(p.hit(720.0, 870.0), None, "the bar's strip of the screen is the bar's");
    // a click on the veil closes the launcher
    let mut p = panel();
    assert!(click(&mut p, (100.0, 400.0)).close_asked());
}

#[test]
fn the_arrows_walk_the_grid_eight_to_a_row_and_the_pages_follow() {
    let mut p = StartPanel::with_data(demo::data("notabs", 1), Side::Bottom, 56.0);
    p.fit((1440.0, 900.0));
    assert_eq!((p.cells.len(), p.pages()), (37, 2));
    assert_eq!(p.nav(None, Dir::Down), Some(0), "the keys start at the page's first app");
    assert_eq!(p.nav(None, Dir::Up), Some(23), "or at its last");
    assert!(p.keys.get(), "and the app they are on shows the ring");
    assert_eq!(p.nav(Some(0), Dir::Right), Some(1));
    assert_eq!(p.nav(Some(1), Dir::Down), Some(9));
    assert_eq!(p.nav(Some(0), Dir::Up), Some(0));
    assert_eq!(p.nav(Some(17), Dir::Down), Some(25), "down from the last row is the next page");
    assert_eq!(p.nav(Some(30), Dir::Down), Some(36));
    assert_eq!((p.nav(Some(5), Dir::First), p.nav(Some(5), Dir::Last)), (Some(0), Some(36)));
    assert_eq!(p.nav(Some(VEIL), Dir::Right), Some(0), "the veil under the pointer is nowhere");
    let _ = p.hit(300.0, 320.0);
    assert!(!p.keys.get(), "the pointer takes the hover back");
    // Page Down and the wheel turn the page; the dots say where it is
    let mut cx = Cx::default();
    assert!(p.key(0x22, &mut cx) && p.page == 1);
    assert_eq!(p.dots().len(), 2);
    p.wheel(720.0, 400.0, true);
    assert_eq!(p.page, 0);
    assert_eq!(p.hit(p.dots()[1].1.cx(), p.dots()[1].1.cy()), Some(DOT + 1));
    // Ctrl+2 goes to the second desktop, were there one
    let mut cx = Cx { mods: Mods { ctrl: true, shift: false }, ..Cx::default() };
    assert!(p.key(0x32, &mut cx) && !cx.close_asked(), "one desktop: nowhere to go");
}

#[test]
fn nine_desktops_fit_a_wide_screen_and_scroll_on_a_narrow_one_with_the_current_one_in_view() {
    let mut desks = demo::desks(9);
    desks[0].current = false;
    desks[7].current = true;
    // 2560 wide: all nine in a row, centred, no "new desktop" at nine
    let mut p = StartPanel::with_data(Data { desks: demo::desks(9), can_add_desk: false, ..demo::data("default", 9) }, Side::Bottom, 56.0);
    p.fit((2560.0, 1440.0));
    let (tiles, add) = p.desk_rects();
    assert!(add.is_none());
    assert!(tiles[0].x >= p.desk_row().x && tiles[8].x + tiles[8].w <= p.desk_row().x + p.desk_row().w);
    assert_eq!(p.desk_offset(), 0.0);
    // 1440 wide: the row scrolls, the current (eighth) desktop's tile stands in view
    let mut p = StartPanel::with_data(Data { desks, can_add_desk: false, ..demo::data("default", 9) }, Side::Bottom, 56.0);
    p.fit((1440.0, 900.0));
    let (row, (tiles, _)) = (p.desk_row(), p.desk_rects());
    assert!(p.desks_w() > row.w);
    assert!(tiles[7].x >= row.x && tiles[7].x + tiles[7].w <= row.x + row.w, "the current desktop is in view");
    assert_eq!(p.hit(tiles[7].cx(), tiles[7].cy()), Some(DESK_ID + 7));
    // the wheel over the row scrolls it to its start; a tile cut off by the row's end is not hit
    for _ in 0..20 {
        p.wheel(row.cx(), row.y + 40.0, true);
    }
    let (tiles, _) = p.desk_rects();
    assert_eq!(tiles[0].x, row.x);
    assert_eq!(p.hit(tiles[8].cx(), tiles[8].cy()).filter(|h| *h == DESK_ID + 8), None);
    // Ctrl+8 goes to the eighth desktop (it is the current one here: nothing to do), Ctrl+9 to the ninth
    let mut cx = Cx { mods: Mods { ctrl: true, shift: false }, ..Cx::default() };
    assert!(p.key(0x39, &mut cx) && cx.close_asked());
}

#[test]
fn a_click_opens_an_app_and_a_drag_onto_a_chip_adds_it_to_that_tab() {
    let mut p = panel();
    let paint = cell_named(&p, "Paint");
    let from = middle(p.lay.cell(paint, 0.0));
    // a press and a release in place: the app is opened, the launcher closes
    assert!(click(&mut p, from).close_asked());
    // a press, a move of a few pixels: still a click; further: a drag
    let mut cx = press(&mut p, from);
    p.drag(paint as i32, from.0 + 3.0, from.1 + 2.0);
    assert!(!p.drag.as_ref().unwrap().live);
    let work = middle(p.chip(1).unwrap());
    p.drag(paint as i32, work.0, work.1);
    assert_eq!(p.drag.as_ref().map(|d| (d.live, d.over)), Some((true, Some(Drop::Tab(0)))));
    assert_eq!(p.drop_at(p.chip(0).unwrap().cx(), work.1), None, "All apps takes no drop");
    assert_eq!(p.drop_at(p.add_rect().cx(), work.1), Some(Drop::NewTab));
    assert_eq!(p.drop_at(from.0, from.1), None, "nor does the app's own place");
    assert_eq!(p.drop_at(from.0 + 112.0, from.1), Some(Drop::Cell(paint + 1)));
    p.released(paint as i32, &mut cx);
    assert!(!cx.close_asked() && p.drag.is_none());
    assert!(p.tabs.has(0, "demo:paint"), "Paint is in Work now");
    assert!(p.toast.as_ref().is_some_and(|t| t.text.contains("Paint") && t.text.contains("Work")));
    assert_eq!(p.pulse.map(|x| x.0), Some(0), "and the chip says so");
    // the same drop again: it is there already, and stays there once
    let n = p.tabs.count(0);
    press(&mut p, from);
    p.drag(paint as i32, work.0, work.1);
    p.released(paint as i32, &mut Cx::default());
    assert_eq!(p.tabs.count(0), n);
    assert!(p.toast.as_ref().is_some_and(|t| t.text.contains("уже")));
}

#[test]
fn an_app_dropped_on_another_makes_a_folder_that_opens_to_be_named() {
    let mut p = panel();
    let (paint, photos) = (cell_named(&p, "Paint"), cell_named(&p, "Photos"));
    let (from, to) = (middle(p.lay.cell(paint, 0.0)), middle(p.lay.cell(photos, 0.0)));
    let mut cx = press(&mut p, from);
    p.drag(paint as i32, to.0, to.1);
    assert_eq!(p.drag.as_ref().and_then(|d| d.over), Some(Drop::Cell(photos)));
    p.released(paint as i32, &mut cx);
    let slot = p.folder.expect("the new folder is open");
    assert!(matches!(&p.edit, Edit::Folder { name } if name == StartPanel::new_folder_name()) && p.all, "its name is selected, to be typed over");
    assert_eq!(p.folder_cell(slot).map(|f| f.2.len()), Some(2));
    assert_eq!(cell_named(&p, StartPanel::new_folder_name()), photos, "it stands where Photos stood");
    assert!(!p.cells.iter().any(|c| matches!(c, Cell::App(a) if a.name == "Paint")), "Paint is not loose any more");
    type_in(&mut p, "Pictures");
    p.enter(None, Mods::default(), &mut cx);
    assert_eq!(p.folder_cell(slot).map(|f| f.1.to_string()), Some("Pictures".into()));
    // inside the open folder: its apps answer the pointer, the rest of the launcher is dimmed
    let (b, cols, _) = p.folder_box(slot).unwrap();
    let kid = middle(StartPanel::kid_rect(b, cols, 1));
    assert_eq!(p.hit(kid.0, kid.1), Some(KID + 1));
    assert_eq!(p.hit(100.0, 400.0), Some(F_DIM));
    assert_eq!(p.nav(None, Dir::Down), Some(KID), "the arrows walk the folder's apps");
    // its menu takes an app out again, and the last one takes the folder with it
    right_click(&mut p, kid);
    choose(&mut p, G_OUT);
    assert_eq!(p.folder_cell(slot).map(|f| f.2.len()), Some(1));
    assert!(p.escape() && p.folder.is_none(), "Esc closes the folder");
    // a drop on a folder joins it
    let (maps, craft) = (cell_named(&p, "Maps"), cell_named(&p, "Craft"));
    let (from, to) = (middle(p.lay.cell(maps, 0.0)), middle(p.lay.cell(craft, 0.0)));
    press(&mut p, from);
    p.drag(maps as i32, to.0, to.1);
    p.released(maps as i32, &mut Cx::default());
    let Cell::Folder { apps, .. } = &p.cells[cell_named(&p, "Craft")] else { panic!("Craft is a folder") };
    assert!(apps.iter().any(|a| a.name == "Maps") && p.folder.is_none(), "it joined, and the folder did not open");
}

fn open_kids(p: &StartPanel) -> Vec<String> {
    p.folder_cell(p.folder.expect("a folder is open")).unwrap().2.iter().map(|a| a.name.clone()).collect()
}

/// Presses app `from` of the open folder and carries it to the middle of place `to`.
fn carry(p: &mut StartPanel, from: usize, to: usize) -> (f32, f32) {
    let (b, cols, _) = p.folder_box(p.folder.unwrap()).unwrap();
    let place = |p: &StartPanel, k| middle(if p.is_compact() { p.kid_cell(b, k, p.folder_scroll) } else { StartPanel::kid_rect(b, cols, k) });
    let (a, z) = (place(p, from), place(p, to));
    press(p, a);
    p.drag(KID + from as i32, z.0, z.1);
    z
}

#[test]
fn an_app_dragged_inside_its_folder_takes_another_place_there() {
    let compact = compact_on("fo9", (1440.0, 900.0), Side::Bottom, false);
    let everyday = compact.cells.iter().position(|c| matches!(c, Cell::Folder { apps, .. } if apps.len() == 9)).unwrap();
    let full = panel();
    let craft = cell_named(&full, "Craft");
    for (mut p, cell) in [(full, craft), (compact, everyday)] {
        p.activate(cell, &mut Cx::default());
        let was = open_kids(&p);
        // a press and a release in place starts the app; so does Enter on it
        let (b, cols, _) = p.folder_box(p.folder.unwrap()).unwrap();
        let first = middle(if p.is_compact() { p.kid_cell(b, 0, 0.0) } else { StartPanel::kid_rect(b, cols, 0) });
        assert!(!press(&mut p, first).close_asked(), "not before the button comes up");
        let mut cx = Cx::default();
        p.released(KID, &mut cx);
        assert!(cx.close_asked() && p.kid.is_none());
        let mut cx = Cx::default();
        p.enter(Some(KID + 1), Mods::default(), &mut cx);
        assert!(cx.close_asked() && p.kid.is_none());
        // carried over the fourth place: the apps between make room, nothing is written down yet
        carry(&mut p, 0, 3);
        assert_eq!((0..5).map(|k| p.kid_now(k)).collect::<Vec<_>>(), [3, 0, 1, 2, 4]);
        assert_eq!(open_kids(&p), was);
        let mut cx = Cx::default();
        p.released(KID, &mut cx);
        assert!(!cx.close_asked() && p.folder.is_some(), "a drag starts nothing and the folder stays open");
        assert_eq!(open_kids(&p)[..5], [&was[1], &was[2], &was[3], &was[0], &was[4]].map(Clone::clone));
        // and back
        carry(&mut p, 3, 0);
        p.released(KID + 3, &mut Cx::default());
        assert_eq!(open_kids(&p), was);
        // let go outside the folder, or Esc on the way: it stays where it was
        carry(&mut p, 0, 3);
        p.drag(KID, 2.0, 2.0);
        assert_eq!(p.kid_now(1), 1);
        p.released(KID, &mut Cx::default());
        carry(&mut p, 0, 3);
        assert!(p.escape() && p.folder.is_some() && p.kid.is_none());
        p.released(KID, &mut Cx::default());
        assert_eq!(open_kids(&p), was);
    }
}

#[test]
fn plus_names_a_tab_and_opens_the_picker_for_it() {
    let mut p = panel();
    let n = p.tabs.tabs.len();
    let add = middle(p.add_rect());
    click(&mut p, add);
    assert!(matches!(&p.edit, Edit::NewTab { name, with: None } if name.is_empty()));
    assert_eq!(p.hit(p.add_rect().cx(), p.add_rect().cy()), Some(EDIT), "the field stands in the chip's place");
    assert_eq!(p.nav(None, Dir::Down), None, "the arrows are the field's while it is typed in");
    type_in(&mut p, "Games");
    let mut cx = Cx::default();
    p.enter(None, Mods::default(), &mut cx);
    assert_eq!((p.tabs.tabs.len(), p.tabs.tabs[n].name.as_str()), (n + 1, "Games"));
    assert_eq!((p.tab, p.picking), (Some(n), Some(n)), "the new tab is shown, in the picker");
    assert_eq!(p.cells.len(), 37, "the picker lists every app, the ones in folders too");
    assert_eq!(p.chip_at(p.lay.tabs_row().cx(), 260.0), None, "the chips make room for the picker's head");
    // a click ticks an app, another unticks it; Done shows the tab
    let spotify = middle(p.lay.cell(cell_named(&p, "Spotify"), 0.0));
    assert!(!click(&mut p, spotify).close_asked(), "a click in the picker does not start the app");
    let discord = middle(p.lay.cell(cell_named(&p, "Discord"), 0.0));
    click(&mut p, discord);
    click(&mut p, discord);
    assert_eq!(p.tabs.count(n), 1);
    let done = middle(p.pick_done_rect());
    assert_eq!(p.hit(done.0, done.1), Some(PICK_DONE));
    click(&mut p, done);
    assert_eq!((p.picking, p.tab, p.cells.len()), (None, Some(n), 1));
    // an empty name makes nothing; Esc leaves the field
    let add = middle(p.add_rect());
    click(&mut p, add);
    p.enter(None, Mods::default(), &mut cx);
    assert_eq!(p.tabs.tabs.len(), n + 1);
    click(&mut p, add);
    type_in(&mut p, "x");
    assert!(p.escape() && matches!(p.edit, Edit::None) && p.tabs.tabs.len() == n + 1);
    // an app dropped on "+" starts a tab with it
    p.show_tab(None);
    let paint = cell_named(&p, "Paint");
    let (from, add) = (middle(p.lay.cell(paint, 0.0)), middle(p.add_rect()));
    press(&mut p, from);
    p.drag(paint as i32, add.0, add.1);
    p.released(paint as i32, &mut cx);
    assert!(matches!(&p.edit, Edit::NewTab { with: Some(a), .. } if a.name == "Paint"));
    type_in(&mut p, "Art");
    p.enter(None, Mods::default(), &mut cx);
    assert_eq!((p.tab, p.picking, p.cells.len()), (Some(n + 1), None, 1), "the tab opens with Paint in it, no picker");
}

#[test]
fn typing_in_the_picker_narrows_its_apps_and_runs_no_search() {
    let mut p = panel();
    let craft = p.tabs.tabs.iter().position(|t| t.name == "Craft").unwrap();
    p.picking = Some(craft);
    p.show_tab(Some(craft));
    let all = p.cells.len();
    type_in(&mut p, "pho");
    assert!(!p.searching() && p.found.flat.is_empty(), "no search results over the picker");
    assert!(!p.cells.is_empty() && p.cells.len() < all, "the grid narrowed");
    assert!(p.cells.iter().all(|c| matches!(c, Cell::App(a) if a.name.to_lowercase().contains("pho"))));
    let before = p.tabs.tabs[craft].clone();
    p.enter(None, Mods::default(), &mut Cx::default());
    assert_ne!(p.tabs.tabs[craft], before, "Enter ticked the first app that matches");
    type_in(&mut p, "zzz");
    assert!(p.cells.is_empty(), "nothing matches: the grid is empty (the panel says so)");
    assert!(p.escape() && p.picking == Some(craft), "Esc clears the field first");
    assert!(p.query.is_empty() && p.cells.len() == all);
    type_in(&mut p, "pho");
    assert!(p.escape() && p.escape() && p.picking.is_none(), "then it leaves the picker");
    assert!(p.query.is_empty() && !p.searching(), "the narrowing did not turn into a search");
}

#[test]
fn one_movement_of_the_wheel_turns_one_page_however_hard_it_is_spun() {
    // events of (time, notch up); a page turned is counted
    let pages = |events: &[(u64, bool)]| {
        let mut g = super::WheelGate::default();
        events.iter().filter(|&&(t, up)| { g.seen(t); g.turn(up) }).count()
    };
    let every = |n: u64, ms: u64| (0..n).map(|i| (10_000 + i * ms, false)).collect::<Vec<_>>();
    assert_eq!(pages(&every(3, 60)), 1, "a flick of three notches is one page");
    assert_eq!(pages(&every(5, 250)), 5, "notch by notch: every notch is a page");
    assert_eq!(pages(&every(40, 50)), 1, "a hard spin that coasts for two seconds is still one page");
    assert_eq!(pages(&every(60, 16)), 1, "a swipe on a touchpad with its coasting is one page");
    let mut two = every(60, 16);
    two.push((10_000 + 59 * 16 + 250, false));
    assert_eq!(pages(&two), 2, "the next swipe turns the next page");
    assert_eq!(pages(&[(10_000, false), (10_050, true)]), 2, "back at once");
}

/// The names of the cells as they stand.
fn names(p: &StartPanel) -> Vec<String> {
    p.cells.iter().map(|c| match c { Cell::App(a) => a.name.clone(), Cell::Folder { name, .. } => name.clone() }).collect()
}

#[test]
fn an_app_dropped_between_two_of_its_tab_stands_there() {
    for mut p in [panel(), compact()] {
        let work = p.tabs.tabs.iter().position(|t| t.name == "Work").unwrap();
        p.show_tab(Some(work));
        let was = names(&p);
        let first = p.cells.iter().position(|c| matches!(c, Cell::App(_))).unwrap();
        assert!(was.len() > first + 2, "{was:?}");
        // carries the app of cell `from` to the point `side` (0..1) of cell `to`
        let carry = |p: &mut StartPanel, from: usize, to: usize, side: f32| {
            let (a, b) = (p.lay.cell(from, 0.0), p.lay.cell(to, 0.0));
            let mut cx = press(p, middle(a));
            p.drag(from as i32, b.x + b.w * side, b.cy());
            let over = p.drag.as_ref().and_then(|d| d.over);
            p.released(from as i32, &mut cx);
            over
        };
        // its own two sides leave it where it is
        assert_eq!(carry(&mut p, first, first + 1, 0.1), None);
        assert_eq!(names(&p), was);
        assert_eq!(carry(&mut p, first, first + 2, 0.9), Some(Drop::Gap(first + 2, true)));
        let mut want = was.clone();
        let it = want.remove(first);
        want.insert(first + 2, it);
        assert_eq!(names(&p), want, "forward: after the app it was held beside");
        assert!(p.folder.is_none(), "no folder is made");
        assert_eq!(carry(&mut p, first + 2, first, 0.1), Some(Drop::Gap(first, false)));
        assert_eq!(names(&p), was, "and back before the first");
        // the middle of an app is still a drop on it
        assert_eq!(carry(&mut p, first, first + 2, 0.5), Some(Drop::Cell(first + 2)));
    }
}

#[test]
fn an_app_dropped_between_two_of_all_apps_stands_there_beside_a_folder_too() {
    for mut p in [panel(), compact()] {
        let carry = |p: &mut StartPanel, name: &str, onto: &str, side: f32| {
            let (from, to) = (cell_named(p, name), cell_named(p, onto));
            let (a, b) = (p.lay.cell(from, 0.0), p.lay.cell(to, 0.0));
            let mut cx = press(p, middle(a));
            p.drag(from as i32, b.x + b.w * side, b.cy());
            p.released(from as i32, &mut cx);
        };
        let n = p.cells.len();
        carry(&mut p, "Spotify", "Claude", 0.1);
        assert_eq!(names(&p)[..3], ["Spotify", "Claude", "File manager"]);
        carry(&mut p, "Claude", "Craft", 0.9);
        assert_eq!(cell_named(&p, "Claude"), cell_named(&p, "Craft") + 1, "after a folder");
        carry(&mut p, "Spotify", "Craft", 0.1);
        assert_eq!(cell_named(&p, "Spotify") + 1, cell_named(&p, "Craft"), "before a folder");
        let now = names(&p);
        assert_eq!(now.len(), n, "nothing is lost or merged");
        // the list is read again (an app was installed): the order holds
        p.update();
        assert_eq!(names(&p), now);
    }
}

#[test]
fn the_picker_matches_every_word_typed() {
    assert!(super::picks("Visual Studio Code", "code vis"));
    assert!(super::picks("Paint", ""));
    assert!(!super::picks("Paint", "pain x"));
}

#[test]
fn an_empty_tab_offers_to_choose_its_apps() {
    let mut p = StartPanel::with_data(demo::data("empty", 3), Side::Bottom, 56.0);
    p.fit((1440.0, 900.0));
    let games = p.tabs.tabs.iter().position(|t| t.name == "Games").unwrap();
    let chip = middle(p.chip(games + 1).unwrap());
    click(&mut p, chip);
    assert!(p.tab == Some(games) && p.empty_tab());
    let b = p.choose_rect();
    assert_eq!(p.hit(b.cx(), b.cy()), Some(CHOOSE));
    click(&mut p, middle(b));
    assert_eq!(p.picking, Some(games));
    assert!(p.escape() && p.picking.is_none() && p.tab == Some(games), "Esc leaves the picker for the tab");
}

/// The names in the row as they stand, "*" for "All apps", read from where the chips are.
fn row(p: &StartPanel) -> Vec<String> {
    let mut v: Vec<(f32, String)> = (0..p.chips.len()).map(|i| (p.chip(i).unwrap().x, i.checked_sub(1).map_or("*".to_string(), |t| p.tabs.tabs[t].name.clone()))).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.into_iter().map(|c| c.1).collect()
}

/// Presses chip `i` and carries it until its left end is at `x`.
fn carry_chip(p: &mut StartPanel, i: usize, x: f32) {
    let r = p.chip(i).unwrap();
    press(p, middle(r));
    p.drag(TAB + i as i32, x + r.w / 2.0, r.cy() + 3.0);
}

#[test]
fn a_tab_dragged_before_all_apps_is_the_one_start_opens_on() {
    for mut p in [panel(), compact()] {
        let n = p.tabs.tabs.len();
        let was = row(&p);
        assert_eq!((was[0].as_str(), p.tab), ("*", None), "as it has always been");
        // a press alone shows the tab and moves nothing, however little the hand shakes
        let third = p.chip(3).unwrap();
        press(&mut p, middle(third));
        p.drag(TAB + 3, third.cx() + 4.0, third.cy());
        p.released(TAB + 3, &mut Cx::default());
        assert_eq!((row(&p), p.tab), (was.clone(), Some(2)));
        p.last_tab_click = None;
        // to the front: the others make room, and nothing is written down before it is let go
        let front = p.chip(0).unwrap().x;
        carry_chip(&mut p, 3, front);
        let (gap, shifts) = (if p.is_compact() { 4.0 } else { 6.0 }, p.chip_shifts());
        assert_eq!((shifts[0], shifts[1], shifts[2], shifts[4]), (third.w + gap, third.w + gap, third.w + gap, 0.0));
        assert_eq!(row(&p), was);
        p.released(TAB + 3, &mut Cx::default());
        assert_eq!(row(&p)[..4], [&was[3], &was[0], &was[1], &was[2]].map(Clone::clone));
        assert_eq!((p.tab, p.tabs.before), (Some(0), 1), "it is still the one shown");
        // the next opening
        let text = p.tabs.text();
        let mut data = demo::data("default", 1);
        data.tabs = Tabs::parse(&text);
        let next = StartPanel::with_data(data, Side::Bottom, 56.0);
        assert_eq!(next.tab, Some(0));
        // Esc on the way leaves the row alone; past the last chip it is the last one
        let now = row(&p);
        carry_chip(&mut p, 1, 5000.0);
        assert!(p.escape() && p.chip_drag.is_none());
        p.released(TAB + 1, &mut Cx::default());
        assert_eq!(row(&p), now);
        p.last_tab_click = None;
        let end = p.add_rect().x;
        carry_chip(&mut p, 1, end);
        p.released(TAB + 1, &mut Cx::default());
        assert_eq!((row(&p)[0].as_str(), row(&p)[n].clone(), p.tabs.before), ("*", was[3].clone(), 0));
        assert_eq!(p.tab, Some(n - 1));
        // its menu steps over "All apps" as well
        let first = middle(p.chip(1).unwrap());
        right_click(&mut p, first);
        choose(&mut p, G_LEFT);
        assert_eq!((row(&p)[1].as_str(), p.tabs.before), ("*", 1));
    }
}

#[test]
fn a_tabs_menu_renames_moves_and_deletes_it_and_undo_brings_it_back() {
    let mut p = panel();
    let names = |p: &StartPanel| p.tabs.tabs.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&p), ["Work", "Developer", "Craft", "Internet", "System"]);
    let dev = middle(p.chip(2).unwrap());
    right_click(&mut p, dev);
    assert!(p.menu.is_some() && p.hit(100.0, 400.0) == Some(MENU_DIM), "with a menu open the rest only closes it");
    assert_eq!(p.nav(None, Dir::Down), Some(MENU), "the arrows walk its rows");
    choose(&mut p, G_LEFT);
    assert_eq!(names(&p)[..2], ["Developer", "Work"]);
    // rename: the chip becomes a field with the name selected
    let dev = middle(p.chip(1).unwrap());
    right_click(&mut p, dev);
    choose(&mut p, G_PEN);
    assert!(matches!(&p.edit, Edit::Rename { tab: 0, .. }) && p.all);
    type_in(&mut p, "Code");
    // a click elsewhere takes the name as it is
    let field = middle(p.lay.field());
    click(&mut p, field);
    assert_eq!(names(&p)[0], "Code");
    // a second click on a chip renames too
    let work = middle(p.chip(2).unwrap());
    click(&mut p, work);
    assert_eq!(p.tab, Some(1));
    click(&mut p, work);
    assert!(matches!(&p.edit, Edit::Rename { tab: 1, .. }));
    assert!(p.escape());
    assert_eq!(names(&p)[1], "Work", "Esc leaves the name as it was");
    // delete the tab that is shown: All apps is shown, a toast offers Undo
    right_click(&mut p, work);
    choose(&mut p, G_TRASH);
    assert_eq!((names(&p).len(), p.tab), (4, None));
    assert!(p.toast.as_ref().is_some_and(|t| t.undo.is_some()));
    p.undo();
    assert_eq!((names(&p)[1].as_str(), p.tab, p.tabs.count(1)), ("Work", Some(1), 8));
    // "Choose apps" opens the picker; the menu of All apps offers a new tab
    right_click(&mut p, work);
    choose(&mut p, G_GRID);
    assert_eq!(p.picking, Some(1));
    assert!(p.escape());
    let all = middle(p.chip(0).unwrap());
    right_click(&mut p, all);
    choose(&mut p, PLUS);
    assert!(matches!(p.edit, Edit::NewTab { .. }));
}

/// Opens the submenu of the open menu whose row carries this icon (a click on the row, as the pointer's would).
fn open_sub_of(p: &mut StartPanel, icon: &str) {
    let rows = p.menu_rows();
    let i = p.menu.as_ref().expect("a menu is open").rows.iter().position(|r| matches!(r, MenuRow::Sub { icon: d, .. } if *d == icon)).expect("the menu has that submenu");
    click(p, middle(rows[i].1));
    assert!(p.menu.as_ref().is_some_and(|m| m.sub.is_some()), "the submenu opened and the menu stays");
}

/// Chooses the row of the open submenu that carries this icon.
fn choose_in_sub(p: &mut StartPanel, icon: &str) -> Cx {
    let rows = p.sub_rows();
    let i = p.menu.as_ref().and_then(|m| m.sub.as_ref()).expect("a submenu is open").1.iter().position(|r| matches!(r, MenuRow::Item { icon: d, .. } if *d == icon)).expect("the submenu has that row");
    click(p, middle(rows[i].1))
}

#[test]
fn an_apps_menu_has_its_tabs_and_folders_in_submenus_and_the_tabs_tick_without_closing_it() {
    let mut p = panel();
    let paint = middle(p.lay.cell(cell_named(&p, "Paint"), 0.0));
    right_click(&mut p, paint);
    // the design's menu: Open, "Show in tabs" with the count, "Move to folder"; nothing of the tabs is in the menu itself
    let rows = &p.menu.as_ref().unwrap().rows;
    assert!(matches!(rows[0], MenuRow::Item { act: Act::Open(_), .. }));
    assert!(matches!(&rows[1], MenuRow::Sub { of: SubOf::Tabs, note, .. } if note == "1"), "Paint is in one tab");
    assert!(matches!(rows[2], MenuRow::Sub { of: SubOf::Folders, .. }));
    // and the bar's own pin, after them (the one pin of the grid's menu: no Admin, location or Start pin)
    assert!(matches!(rows[3], MenuRow::Item { act: Act::BarPin(_), .. }));
    assert!(!rows.iter().any(|r| matches!(r, MenuRow::Head(_))) && rows.len() == 4, "no Admin, location or Start pin in the grid's menu");
    assert!(p.menu.as_ref().unwrap().sub.is_none());

    open_sub_of(&mut p, G_TAG);
    let ticked = |p: &StartPanel| p.menu.as_ref().and_then(|m| m.sub.as_ref()).map(|s| s.1.iter().filter(|r| matches!(r, MenuRow::Item { on: true, .. })).count());
    assert_eq!(ticked(&p), Some(1), "Paint is in Craft");
    let rows = p.sub_rows();
    let sub = &p.menu.as_ref().unwrap().sub.as_ref().unwrap().1;
    assert!(matches!(sub.last(), Some(MenuRow::Item { act: Act::NewTabWith(_), .. })) && matches!(sub[sub.len() - 2], MenuRow::Rule), "tabs, a rule, a new tab with the app");
    let internet = sub.iter().position(|r| matches!(r, MenuRow::Item { label, .. } if label == "Internet")).unwrap();
    click(&mut p, middle(rows[internet].1));
    assert_eq!(ticked(&p), Some(2), "the menu and its submenu stay, with the new tick");
    assert!(p.tabs.has(3, "demo:paint"));
    assert!(matches!(&p.menu.as_ref().unwrap().rows[1], MenuRow::Sub { note, .. } if note == "2"), "the count follows");
    assert!(p.escape() && p.menu.as_ref().is_some_and(|m| m.sub.is_none()), "the first Esc closes the submenu");
    assert!(p.escape() && p.menu.is_none());

    // "New folder with this app" is in the folders' submenu, "New tab with this app" in the tabs'
    right_click(&mut p, paint);
    open_sub_of(&mut p, G_TAG);
    choose_in_sub(&mut p, PLUS);
    assert!(matches!(p.edit, Edit::NewTab { with: Some(_), .. }));
    assert!(p.escape());
    right_click(&mut p, paint);
    open_sub_of(&mut p, G_FOLDER);
    choose_in_sub(&mut p, G_NEW_FOLDER);
    assert!(p.folder.is_some() && matches!(p.edit, Edit::Folder { .. }));
    assert!(p.escape() && p.escape() && p.folder.is_none());
    let folder = middle(p.lay.cell(cell_named(&p, StartPanel::new_folder_name()), 0.0));
    right_click(&mut p, folder);
    choose(&mut p, G_UNPACK);
    assert!(p.cells.iter().any(|c| matches!(c, Cell::App(a) if a.name == "Paint")), "unpacked: Paint is loose again");
}

#[test]
fn the_pointer_or_the_keys_on_a_row_open_its_submenu_and_another_row_closes_it() {
    let mut p = panel();
    let paint = middle(p.lay.cell(cell_named(&p, "Paint"), 0.0));
    right_click(&mut p, paint);
    // what the frame does when the hover moves
    p.hover_menu(MENU + 1);
    assert!(matches!(p.menu.as_ref().unwrap().sub, Some((SubOf::Tabs, _))));
    p.hover_menu(MENU + 2);
    assert!(matches!(p.menu.as_ref().unwrap().sub, Some((SubOf::Folders, _))), "the other submenu takes its place");
    p.hover_menu(MENU);
    assert!(p.menu.as_ref().unwrap().sub.is_none(), "Open has none");
    // the submenu is hit before the menu under it, and keys go in and out of it
    p.hover_menu(MENU + 1);
    let first = p.sub_rows()[0].1;
    assert_eq!(p.hit(first.cx(), first.cy()), Some(MENU_SUB));
    assert_eq!(p.nav(Some(MENU + 1), Dir::Right), Some(MENU_SUB));
    assert_eq!(p.nav(Some(MENU_SUB), Dir::Left), Some(MENU + 1));
    assert_eq!(p.nav(Some(MENU_SUB), Dir::Down), Some(MENU_SUB + 1));
    assert_eq!(p.nav(Some(MENU + 1), Dir::Down), Some(MENU + 2), "Down goes on down the menu");
}

#[test]
fn a_hit_of_the_search_has_the_flat_menu_with_administrator_location_pin_and_the_tabs_as_rows() {
    let mut p = panel();
    p.removal = pretend_removal;
    let app = p.base.iter().find(|a| a.name == "Paint").cloned().unwrap();
    p.open_menu(MenuOf::Hit(app), (300.0, 300.0));
    let rows = &p.menu.as_ref().unwrap().rows;
    let acts: Vec<&str> = rows
        .iter()
        .map(|r| match r {
            MenuRow::Item { act: Act::Open(_), hint, .. } => if *hint == "\u{21b5}" { "open+enter" } else { "open" },
            MenuRow::Item { act: Act::Admin(_), .. } => "admin",
            MenuRow::Item { act: Act::Reveal(_), .. } => "reveal",
            MenuRow::Item { act: Act::Pin(_), .. } => "pin",
            MenuRow::Item { act: Act::BarPin(_), .. } => "bar",
            MenuRow::Item { act: Act::ToggleTab(..), .. } => "tab",
            MenuRow::Item { act: Act::Uninstall(..), danger: true, .. } => "uninstall",
            MenuRow::Rule => "|",
            MenuRow::Head(_) => "head",
            _ => "?",
        })
        .collect();
    let tabs = p.tabs.tabs.len();
    let mut want = vec!["open+enter", "admin", "reveal", "pin", "bar", "|", "head"];
    want.extend(std::iter::repeat_n("tab", tabs));
    want.extend(["|", "uninstall"]);
    assert_eq!(acts, want);
    // a tick leaves it open
    let first_tab = rows.iter().position(|r| matches!(r, MenuRow::Item { act: Act::ToggleTab(..), .. })).unwrap();
    let at = p.menu_rows()[first_tab].1;
    click(&mut p, middle(at));
    assert!(p.menu.is_some(), "the menu stays for the next tick");
    // and the made-up machine starts and changes nothing of its own from it
    let cx = choose(&mut p, G_SHIELD);
    assert!(cx.close_asked() && cx.then.is_none());
}

#[test]
fn a_right_click_on_an_app_the_search_found_opens_its_menu_and_one_on_a_file_does_not() {
    let mut p = panel();
    type_in(&mut p, "p");
    // the top hit is an app, tiles of apps follow, then the cards of the files
    let file = p.found.flat.iter().position(|h| matches!(h.what.what, results::Do::File { .. })).expect("a file among what was found");
    assert!(matches!(p.found.flat[0].what.what, results::Do::App(_)) && matches!(p.found.flat[1].what.what, results::Do::App(_)));
    let v = p.list_view();
    let at = |p: &StartPanel, i: usize| (p.spots[i].x + 30.0, v.y + p.spots[i].cy());
    // on a file's card: nothing opens, and nothing runs
    let (x, y) = at(&p, file);
    assert_eq!(p.hit(x, y), Some(RESULT + file as i32));
    let mut cx = Cx { pointer: Some((x, y)), ..Cx::default() };
    p.click(RESULT + file as i32, Button::Right, &mut cx);
    assert!(p.menu.is_none() && !cx.close_asked() && p.sel == file);
    // on an app's tile, and on the top hit's card
    for i in [1, 0] {
        let (name, here) = (p.found.flat[i].name.clone(), at(&p, i));
        right_click(&mut p, here);
        assert!(matches!(p.menu.as_ref().map(|m| &m.of), Some(MenuOf::Hit(a)) if a.name == name), "{name}");
        assert_eq!(p.menu.as_ref().map(|m| m.at), Some(here), "it opens at the pointer");
        assert!(p.escape() && p.menu.is_none() && p.searching(), "Esc closes the menu and the query stays");
    }
    // the menu's first row opens the app (here: only closes, the machine is made up)
    let here = at(&p, 0);
    right_click(&mut p, here);
    let cx = choose(&mut p, G_OPEN);
    assert!(cx.close_asked());
}

#[test]
fn the_card_stands_in_for_the_recent_files_until_got_it() {
    let mut p = StartPanel::with_data(demo::data("welcome", 1), Side::Bottom, 56.0);
    p.fit((1440.0, 900.0));
    assert!(p.welcome() && !p.shelf_shown() && !p.tabs.seen);
    assert!(p.add_label().is_some(), "with no tab yet the plus says what it is for");
    let got = p.got_it_rect();
    assert_eq!(p.hit(got.cx(), got.cy()), Some(GOT_IT));
    assert_eq!(p.hit(p.shelf_card(0).cx(), p.shelf_card(0).cy() + 20.0), Some(VEIL), "there are no recent files under the card");
    click(&mut p, middle(got));
    assert!(p.tabs.seen && !p.welcome() && p.shelf_shown());
    assert_ne!(p.hit(got.cx(), got.cy()), Some(GOT_IT), "the card has gone, and stays gone");
}

#[test]
fn typing_searches_and_escape_steps_back_one_thing_at_a_time() {
    let mut p = panel();
    let mut cx = Cx::default();
    type_in(&mut p, "calc");
    assert_eq!(p.query, "calc");
    p.text('\u{8}', &mut cx);
    assert_eq!(p.query, "cal");
    p.text('\u{1}', &mut cx); // Ctrl+A, then a letter replaces everything
    p.text('x', &mut cx);
    assert_eq!(p.query, "x");
    type_in(&mut p, " y");
    p.text('\u{7f}', &mut cx); // Ctrl+Backspace drops the last word
    assert_eq!(p.query, "x ");
    // what was found stands under the field: the top hit (the one file with a word that begins with x), then the chips of
    // the query itself
    assert!(p.searching() && p.found.top && !p.nothing());
    assert_eq!(p.found.flat[0].name, "Budget 2027.xlsx");
    let (v, last) = (p.list_view(), p.found.flat.len() - 1);
    assert_eq!(p.hit(p.spots[last].x + 20.0, v.y + p.spots[last].cy()), Some(RESULT + last as i32));
    assert_eq!((p.field().x, p.spots[0].x, p.spots[0].w), (360.0, 360.0, 720.0), "the field and the list are 720 wide while searching");
    assert!(v.y + v.h <= p.lay.foot().y, "the list ends above the foot");
    assert_eq!(p.nav(None, Dir::Down), Some(RESULT + 1));
    assert_eq!(p.hit(p.chip(1).map_or(0.0, |r| r.cx()), 248.0), Some(VEIL), "the tabs are not there while searching");
    assert!(p.escape(), "the first Esc clears the field");
    assert!(p.query.is_empty() && p.found.flat.is_empty() && p.field().w == 640.0);
    // the list of recent files, then the search over it, then back out
    let show = middle(p.show_all_rect());
    click(&mut p, show);
    assert!(p.recent_view);
    let rows = p.recent_rows();
    assert_eq!(p.hit(rows[0].1.x + 100.0, rows[0].1.cy()), Some(R_OPEN + rows[0].0 as i32));
    assert_eq!(p.row_buttons(0, rows[0].1).len(), 2, "no terminal installed here: no button for it");
    assert!(rows[0].2.is_some(), "the first row begins a day");
    let images = p.filter_rects;
    let _ = images;
    p.click(FILTER + 2, Button::Left, &mut cx);
    assert!(p.recent_indices().iter().all(|&i| recent_kind(&p.recent[i]) == 2) && !p.recent_indices().is_empty());
    type_in(&mut p, "a");
    assert!(p.escape() && p.recent_view, "Esc clears the search first");
    assert!(p.escape() && !p.recent_view, "then leaves the list");
    assert!(!p.escape(), "the next one closes the launcher");
}

#[test]
fn a_long_row_of_tabs_scrolls_and_a_removed_recent_file_goes() {
    let mut p = StartPanel::with_data(demo::data("many", 3), Side::Bottom, 56.0);
    p.fit((1440.0, 900.0));
    let room = p.lay.tabs_row().w - 16.0;
    assert!(p.chips_w > room, "eleven tabs do not fit the row");
    assert_eq!(p.chip(0).unwrap().x, 280.0, "the row starts at its left end");
    assert!(!p.lay.tabs_row().contains(p.add_rect().cx(), 260.0), "the plus is off the row's end");
    assert_eq!(p.chip_at(p.add_rect().cx(), 260.0), None, "and takes no click there");
    for _ in 0..12 {
        p.wheel(720.0, 260.0, false);
    }
    assert_eq!(p.tabs_scroll, p.chips_w - room);
    assert_eq!(p.hit(p.add_rect().cx(), 260.0), Some(TAB_ADD), "scrolled to its end, the plus is there");
    // the cross on a row of the recent list takes the file off the list
    let mut cx = Cx::default();
    p.click(SHOW_ALL, Button::Left, &mut cx);
    let n = p.recent.len();
    let first = p.recent[0].name.clone();
    p.click(R_REMOVE, Button::Left, &mut cx);
    assert_eq!(p.recent.len(), n - 1);
    assert!(p.recent[0].name != first && p.toast.is_some());
}

#[test]
fn a_popup_of_the_launcher_covers_the_screen_and_draws_every_state() {
    // SAFETY: COM for WIC on this test thread.
    unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED).ok().ok() };
    use crate::ui::panel::{Anchor, Popup};
    let mut g = Gfx::new(1.0).unwrap();
    let anchor = Anchor { side: Side::Bottom, button: (552, 852, 594, 894), bar: (0, 844, 1440, 900), screen: (1440, 900), origin: (0, 0) };
    assert_eq!(StartPanel::bar_room(&anchor, 1.0), 56.0);
    let mut grab = |_x, _y, w: i32, h: i32| Some(vec![0xff10_1010u32; (w * h) as usize]);
    for state in ["default", "tab", "picker", "newtab", "rename", "drag-tab", "drag-chip", "drag-gap", "drag-gap-all", "drag-app", "welcome", "empty", "folder", "fodrag", "folder-new", "menu-app", "menu-folder", "menu-tab", "recent", "recent-img", "norecent", "kb", "many", "notabs", "toast"] {
        let panel = StartPanel::with_data(demo::data(state, 3), Side::Bottom, 56.0).in_state(state);
        let mut p = Popup::new(&mut g, Box::new(panel), anchor, 0, &mut grab);
        assert_eq!(p.rect(), (0, 0, 1440, 900), "{state}");
        let shown = p.frame(&mut g, 0);
        assert!(shown.busy && !shown.done, "{state}");
        let shown = p.frame(&mut g, 9000);
        assert!(shown.scrim.is_none() && !shown.busy, "{state}: nothing moves once it has settled");
    }
    // and the search: every section, a switch as the top hit, each filter, nothing found, the other keyboard layout
    for (q, scope) in [("s", ""), ("s", "apps"), ("s", "files"), ("blue", ""), ("blue", "settings"), ("сон", "actions"), ("zzqx", ""), ("zzqx", "files"), ("зфште", ""), ("> ping 1.1.1.1", "")] {
        let panel = StartPanel::with_data(demo::data("default", 3), Side::Bottom, 56.0).typed(q).scoped(scope, 1);
        let mut p = Popup::new(&mut g, Box::new(panel), anchor, 0, &mut grab);
        let shown = p.frame(&mut g, 0);
        assert!(shown.busy && !shown.done, "{q} {scope}");
        let shown = p.frame(&mut g, 9000);
        assert!(shown.scrim.is_none() && !shown.busy, "{q} {scope}: nothing moves once it has settled");
    }
}

/// The names of what the search shows, in the order the keys walk it.
fn shown(p: &StartPanel) -> Vec<&str> {
    p.found.flat.iter().map(|h| h.name.as_str()).collect()
}

#[test]
fn a_query_lists_the_top_hit_the_sections_and_the_chips_of_the_query() {
    let mut p = panel();
    type_in(&mut p, "s");
    // the apps whose name (or a word of it) begins with s, the best of them on top; the one such file; the query's own chips
    assert_eq!(shown(&p)[..7], ["Store", "Spotify", "Settings", "Snipping", "Inno Setup", "Android Studio", "Screenshot 2026-11-26 194.png"]);
    assert_eq!((p.found.counts, p.found.top, p.found.flat.len()), ([6, 1, 0, 0], true, 9));
    assert_eq!(p.found.secs.iter().map(|s| (s.kind, s.items.clone())).collect::<Vec<_>>(), [(Some(query::Kind::App), 1..6), (Some(query::Kind::File), 6..7), (None, 7..9)]);
    assert!(matches!(p.found.flat[7].what.what, results::Do::Web(_)) && matches!(p.found.flat[8].what.what, results::Do::Claude(_)), "the made-up machine has Claude");
    // where they stand: the card, a row of tiles under its caption, a card of three to a row, the chips
    let s = &p.spots;
    assert_eq!((s[0].x, s[0].y, s[0].w, s[0].h), (360.0, 6.0, 720.0, 80.0));
    assert_eq!((s[1].x, s[1].y, s[1].w, s[1].h), (356.0, 134.0, 91.0, 104.0)); // 6 + 80, the caption's 18 + 22 + 8
    assert_eq!((s[5].y, s[5].x - s[1].x), (134.0, 364.0), "five tiles in one row");
    assert_eq!((s[6].x, s[6].y, s[6].h), (360.0, 286.0, 56.0));
    assert!((s[6].w - 234.67).abs() < 0.01 && s[7].y == 390.0 && s[8].y == 390.0 && s[8].x == s[7].x + s[7].w + 8.0);
    // a click on the card's quick buttons, on a tile, beside everything
    let v = p.list_view();
    assert_eq!((v.x, v.y, v.w, v.h), (352.0, 270.0, 736.0, 500.0)); // the field's 166 + 56, the chips' 10 + 30, 8
    assert_eq!(p.hit(400.0, v.y + 40.0), Some(RESULT));
    assert_eq!(p.quick().len(), 2, "an app: as administrator, and its folder");
    assert_eq!(p.hit(1080.0 - 16.0 - p.go_w - 6.0 - 16.0, v.y + 46.0), Some(QUICK + 1));
    assert_eq!(p.hit(s[3].cx(), v.y + s[3].cy()), Some(RESULT + 3));
    assert_eq!(p.hit(200.0, v.y + 40.0), Some(VEIL));
    // the arrows walk it as it stands
    let go = |p: &mut StartPanel, dir| {
        let id = p.nav(None, dir).expect("somewhere to go");
        p.sel = (id - RESULT) as usize;
        p.sel
    };
    assert_eq!(go(&mut p, Dir::Down), 4, "from the card down to the tile under its middle");
    assert_eq!(go(&mut p, Dir::Left), 3);
    assert_eq!(go(&mut p, Dir::Down), 6, "down to the files' card");
    assert_eq!(go(&mut p, Dir::Down), 7, "down to the chips");
    assert_eq!(go(&mut p, Dir::Right), 8);
    assert_eq!(go(&mut p, Dir::Right), 8, "the end of the list");
    assert_eq!(go(&mut p, Dir::First), 0);
    assert_eq!(go(&mut p, Dir::Last), 8);
    // the made-up machine starts nothing: Enter only closes
    let mut cx = Cx::default();
    p.enter(None, Mods::default(), &mut cx);
    assert!(cx.close);
}

#[test]
fn a_list_taller_than_its_window_scrolls_with_the_wheel_and_follows_the_keys() {
    let mut p = StartPanel::with_data(demo::data("default", 3), Side::Bottom, 56.0);
    p.fit((1366.0, 640.0));
    type_in(&mut p, "s");
    let v = p.list_view();
    assert!(v.y + v.h <= p.lay.foot().y - 8.0 && p.list_h > v.h, "the window ends over the foot, and the list is taller");
    assert_eq!(p.hit(p.spots[0].x + 100.0, v.y + 40.0), Some(RESULT));
    p.wheel(683.0, v.y + 40.0, false);
    assert_eq!(p.list_scroll, 96.0);
    assert_eq!(p.hit(p.spots[1].cx(), v.y + p.spots[1].cy() - 96.0), Some(RESULT + 1), "what is under the pointer moved with the list");
    for _ in 0..20 {
        p.wheel(683.0, v.y + 40.0, false);
    }
    assert_eq!(p.list_scroll, p.list_h - v.h, "it stops at the list's end");
    p.wheel(683.0, 20.0, true);
    assert_eq!(p.list_scroll, p.list_h - v.h, "the wheel beside the list leaves it alone");
    // the keys on the first item again: the list comes back to it
    p.sel = 0;
    p.reveal_sel();
    assert_eq!(p.list_scroll, 0.0);
    p.sel = p.found.flat.len() - 1;
    p.reveal_sel();
    let last = p.spots[p.sel];
    assert!(last.y - p.list_scroll >= 0.0 && last.y + last.h - p.list_scroll <= v.h, "and goes to the last one when the keys do");
    // a new query starts at the top
    type_in(&mut p, "t");
    assert_eq!((p.list_scroll, p.sel), (0.0, 0));
}

#[test]
fn the_keys_stay_on_the_thing_they_were_on_when_the_list_is_made_again() {
    let mut p = panel();
    type_in(&mut p, "s");
    p.sel = 1;
    assert_eq!(shown(&p)[..2], ["Store", "Spotify"]);
    // the file service answers (here: a file called just "s" turns up) and everything moves down a place
    let file = |name: &str| apps::Recent { name: name.to_string(), path: format!(r"C:\{name}"), when: String::new(), day: 0, dir: false };
    p.recent.insert(0, file("s"));
    p.refound();
    assert_eq!(shown(&p)[..3], ["s", "Store", "Spotify"]);
    assert_eq!((p.sel, p.found.flat[p.sel].name.as_str()), (2, "Spotify"), "Enter still opens Spotify, not what stands in its old place");
    // a switch is found again too, and turning it turns that one
    let mut p = panel();
    type_in(&mut p, "b");
    let bt = p.found.flat.iter().position(|h| h.name == "Bluetooth").expect("Bluetooth among what b finds");
    p.sel = bt;
    p.recent.insert(0, file("b"));
    p.refound();
    assert!(p.sel != bt && p.found.flat[p.sel].name == "Bluetooth");
    let mut cx = Cx::default();
    p.enter(None, Mods::default(), &mut cx);
    assert!(matches!(p.found.flat[p.sel].what.what, results::Do::Switch(results::Switch::Bluetooth, Some(false), _)) && !cx.close);
    // what the keys were on is gone: they are on the first thing, not on whatever took its place
    p.sel = 0;
    assert_eq!(p.found.flat[0].name, "b");
    p.recent.remove(0);
    p.refound();
    assert_eq!(p.sel, 0);
    p.sel = p.found.flat.len() - 1;
    let last = p.found.flat[p.sel].what.what.id();
    p.refound();
    assert_eq!(p.found.flat[p.sel].what.what.id(), last, "the query's own chips are found again as well");
}

#[test]
fn whether_a_typed_word_is_a_command_is_never_looked_up_while_typing() {
    // the word that would be the program: the first, or a quoted part whole, with the quotes off
    assert_eq!(results::command_word("ping 1.1.1.1 -n 3").as_deref(), Some("ping"));
    assert_eq!(results::command_word(r#"  "C:\My Tools\x.exe" -f"#).as_deref(), Some(r"C:\My Tools\x.exe"));
    assert_eq!(results::command_word(r#""\\server\share\tool.exe" a"#).as_deref(), Some(r"\\server\share\tool.exe"), "a quoted share is seen as the share it is");
    assert_eq!(results::command_word(r#""unclosed path"#).as_deref(), Some("unclosed path"));
    assert_eq!((results::command_word("   "), results::command_word(r#""""#)), (None, None));
    // nothing is known until the worker has answered, and then only about that very word
    assert_eq!(results::command_known("zzlstool --help"), None);
    results::set_command("zzlstool", true);
    assert_eq!(results::command_known("zzlstool --help"), Some(true));
    assert_eq!(results::command_known(r#""zzlstool" x"#), Some(true));
    assert_eq!(results::command_known("zzlstool2"), None);
    results::set_command("zzlstool", false);
    assert_eq!(results::command_known("zzlstool"), Some(false));
}

#[test]
fn a_list_that_does_not_fit_fades_at_its_edges_and_the_keys_bring_a_whole_item_into_view() {
    // everything fits: no fade, nothing to scroll, the wheel does nothing
    let mut p = panel();
    type_in(&mut p, "paint");
    let v = p.list_view();
    assert!(p.list_h <= v.h);
    assert_eq!(p.list_fades(0.0), (0.0, 0.0));
    p.wheel(720.0, v.y + 40.0, false);
    assert_eq!(p.list_scroll, 0.0);
    // the user's case: one letter, every section, more than the window holds (here on a lower screen)
    let mut p = StartPanel::with_data(demo::data("default", 3), Side::Bottom, 56.0);
    p.fit((1440.0, 640.0));
    type_in(&mut p, "s");
    let v = p.list_view();
    let last = p.found.flat.len() - 1;
    assert!(p.list_h > v.h, "the list is taller than its window");
    // at rest: the lower edge fades (there is more), the upper one does not
    assert_eq!(p.list_fades(0.0), (0.0, 26.0));
    assert_eq!(p.list_fades(10.0), (10.0, 26.0), "the upper edge fades in as the list leaves it");
    assert_eq!(p.list_fades(300.0), (26.0, 26.0));
    // the range: from the top to where the last row stands clear of the fading edge, its 30 of room under it
    let end = p.list_h - v.h;
    for _ in 0..40 {
        p.wheel(720.0, v.y + 40.0, false);
    }
    assert_eq!(p.list_scroll, end);
    let chip = p.spots[last];
    assert_eq!(chip.y + chip.h - end, v.h - 30.0, "scrolled to the end, the last row is whole above the fade");
    assert!(v.h - (chip.y + chip.h - end) >= 26.0);
    for _ in 0..40 {
        p.wheel(720.0, v.y + 40.0, true);
    }
    assert_eq!(p.list_scroll, 0.0);
    // the keys go down the list: each item they reach is whole between the fading edges
    let whole = |p: &StartPanel| {
        let (r, top) = (p.spots[p.sel], if p.list_scroll > 0.0 { 26.0 } else { 0.0 });
        r.y - p.list_scroll >= top && r.y + r.h - p.list_scroll <= v.h - 26.0
    };
    for i in 0..=last {
        p.sel = i;
        p.reveal_sel();
        assert!(whole(&p), "going down, item {i} at scroll {}", p.list_scroll);
    }
    assert_eq!(p.list_scroll, end, "the last item is at the list's end");
    // and back up: each is whole again, and the first of a section comes with its caption
    for i in (0..=last).rev() {
        p.sel = i;
        p.reveal_sel();
        assert!(whole(&p), "going up, item {i} at scroll {}", p.list_scroll);
        if let Some(s) = p.found.secs.iter().position(|s| s.items.start == i) {
            assert!(p.heads[s] - p.list_scroll >= if p.list_scroll > 0.0 { 26.0 } else { 0.0 }, "the caption of section {s} is in view over its first item");
        }
    }
    assert_eq!(p.list_scroll, 0.0);
}

#[test]
fn the_web_and_claude_links_carry_the_query_whole_and_harmless() {
    use results::{CLAUDE, WEB, link};
    assert_eq!(link(WEB, "duet"), "https://www.bing.com/search?q=duet");
    assert_eq!(link(WEB, "  rock & roll  "), "https://www.bing.com/search?q=rock%20%26%20roll");
    assert_eq!(link(WEB, r#"say "hi" 100% #1 a=b,c"#), "https://www.bing.com/search?q=say%20%22hi%22%20100%25%20%231%20a%3Db%2Cc");
    assert_eq!(link(WEB, "дуэт"), "https://www.bing.com/search?q=%D0%B4%D1%83%D1%8D%D1%82");
    assert_eq!(link(CLAUDE, "what is a duet?"), "claude://claude.ai/new?q=what%20is%20a%20duet%3F");
    // nothing of the query is left that a command line or explorer.exe could read as its own: only letters, digits and %XX
    for q in ["a b", r#"" /select,C:\ ""#, "x&calc", "%TEMP%", "я ё", "tab\there"] {
        let url = link(WEB, q);
        assert!(url[WEB.len()..].chars().all(|c| c.is_ascii_alphanumeric() || c == '%'), "{url}");
    }
    // a very long one is cut to what an address may be, at a whole letter (two bytes, six characters each)
    let long = link(WEB, &"я".repeat(5000));
    assert!(long.len() <= 2000 && long.len() > 1990 && (long.len() - WEB.len()).is_multiple_of(6));
    assert!(link(CLAUDE, &"a".repeat(5000)).len() == 2000);
}

#[test]
fn claude_is_found_by_its_address_for_the_user_or_the_machine_or_by_its_package_among_the_apps() {
    let app = |key: &str| App { name: "Claude".to_string(), path: key.encode_utf16().collect() };
    let only = |want: &'static str| move |key: &str| key == want;
    assert!(!results::has_claude(|_| false, &[]));
    // the user's own registration, which is where the Store app puts it
    assert!(results::has_claude(only(r"HKCU\Software\Classes\claude\shell\open\command"), &[]));
    assert!(results::has_claude(only(r"HKLM\SOFTWARE\Classes\claude\shell\open\command"), &[]));
    assert!(results::has_claude(only(r"HKCR\claude\shell\open\command"), &[]));
    assert!(!results::has_claude(only(r"HKCR\claude"), &[]), "the address must have a program to open it");
    // no registry view shows it (a bar started before the user's classes were there): the package in the app list does
    assert!(results::has_claude(|_| false, &[app(r"shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude")]));
    assert!(!results::has_claude(|_| false, &[app(r"C:\Tools\Claude notes.lnk")]), "an app that is only called Claude is not it");
}

#[test]
fn tab_goes_round_the_filters_and_escape_clears_the_query_and_the_filter() {
    const VK_TAB: u32 = 0x09;
    let mut p = panel();
    type_in(&mut p, "s");
    let mut cx = Cx::default();
    assert!(p.key(VK_TAB, &mut cx) && p.scope == Some(query::Kind::App));
    assert_eq!((shown(&p), p.found.top), (vec!["Store", "Spotify", "Settings", "Snipping", "Inno Setup", "Android Studio"], false), "the apps alone, and no top hit");
    assert_eq!((p.spots[0].y, p.spots[5].y), (54.0, 54.0)); // 6, the caption: 18 + 22 + 8
    assert!(p.key(VK_TAB, &mut cx) && p.scope == Some(query::Kind::File));
    assert_eq!(shown(&p), ["Screenshot 2026-11-26 194.png"]);
    assert!(p.key(VK_TAB, &mut cx) && p.scope.is_none(), "there is nothing of the settings or the actions: round to All");
    let mut back = Cx { mods: Mods { shift: true, ..Mods::default() }, ..Cx::default() };
    assert!(p.key(VK_TAB, &mut back) && p.scope == Some(query::Kind::File), "Shift+Tab goes the other way");
    // typing on keeps the filter; a filter with nothing left says so and lists nothing
    type_in(&mut p, "to");
    assert!(p.scope == Some(query::Kind::File) && p.nothing() && p.found.flat.is_empty());
    p.enter(None, Mods::default(), &mut cx);
    assert!(!cx.close, "Enter has nothing to open");
    // the chips are clicked by their place in the row: All is the first
    p.click(SCOPE, Button::Left, &mut cx);
    assert!(p.scope.is_none() && shown(&p)[0] == "Store");
    // "Show all" of a section keeps the list to its kind ("sto" also finds the Storage page of Settings, by its English name)
    assert_eq!(p.found.secs[0].kind, Some(query::Kind::Setting));
    p.click(MORE, Button::Left, &mut cx);
    assert_eq!((p.scope, p.found.flat.len(), p.found.top), (Some(query::Kind::Setting), 1, false));
    assert!(p.escape() && p.query.is_empty() && p.scope.is_none(), "Esc clears the query and the filter with it");
    assert!(!p.key(VK_TAB, &mut cx), "with nothing typed Tab is the frame's again");
    assert!(!p.escape());
}

#[test]
fn a_switch_turns_where_it_stands_and_the_other_layout_is_understood() {
    let mut p = panel();
    type_in(&mut p, "blue");
    let state = |p: &StartPanel| match p.found.flat[0].what.what {
        results::Do::Switch(results::Switch::Bluetooth, on, _) => on,
        _ => panic!("the top hit is the Bluetooth switch"),
    };
    assert_eq!((shown(&p)[0], state(&p), p.quick().len()), ("Bluetooth", Some(true), 1));
    let mut cx = Cx::default();
    p.enter(None, Mods::default(), &mut cx);
    assert!(!cx.close && state(&p) == Some(false) && p.toast.is_some(), "Enter turns it off and the launcher stays");
    let v = p.list_view();
    click(&mut p, (700.0, v.y + 40.0));
    assert_eq!(state(&p), Some(true), "a click turns it on again");
    type_in(&mut p, "\u{8}");
    assert_eq!(state(&p), Some(true), "and it is still on when the list is made again");
    p.enter(None, Mods { ctrl: true, ..Mods::default() }, &mut cx);
    assert!(cx.close, "Ctrl+Enter opens its page of Settings instead");
    // a page of Settings is found by its name in another language too, and is not a switch
    let mut p = panel();
    type_in(&mut p, "sound");
    assert!(matches!(p.found.flat[0].what.what, results::Do::Page("ms-settings:sound")) && p.quick().is_empty());
    // "paint" typed with the Russian layout on
    let mut p = panel();
    type_in(&mut p, "зфште");
    assert_eq!((shown(&p)[0], p.alt.as_deref()), ("Paint", Some("paint")));
    assert_eq!(p.list_view().y, 310.0, "the line that says so stands between the chips and the list");
    // nothing on the machine: only the chips of the query; after `>` what follows is a command, whatever it is
    let mut p = panel();
    type_in(&mut p, "zzqx");
    assert!(p.nothing() && !p.found.top && p.found.flat.len() == 2 && p.spots[0].y == 6.0 + 159.0 + 48.0);
    let mut p = panel();
    type_in(&mut p, "> zzqx -a");
    assert!(!p.nothing() && matches!(&p.found.flat[0].what.what, results::Do::Run(cmd) if cmd == "zzqx -a"));
}

/// What the machine would say of the made-up apps: Paint is a desktop app, Photos a Store app, the rest are Windows' own or not apps.
fn pretend_removal(app: &App) -> Option<Removal> {
    match app.name.as_str() {
        "Paint" => Some(Removal::Desktop(r"c:\apps\paint\paint.exe".into())),
        "Photos" => Some(Removal::Store("Demo.Photos_8wekyb3d8bbwe".into())),
        _ => None,
    }
}

fn uninstall_row(p: &StartPanel) -> Option<(usize, bool, Removal)> {
    let rows = &p.menu.as_ref()?.rows;
    rows.iter().enumerate().find_map(|(i, r)| match r {
        MenuRow::Item { act: Act::Uninstall(_, what), danger, .. } => Some((i, *danger, what.clone())),
        _ => None,
    })
}

fn has_trash(p: &StartPanel) -> bool {
    p.menu.as_ref().unwrap().rows.iter().any(|r| matches!(r, MenuRow::Item { icon, .. } if *icon == G_TRASH))
}

#[test]
fn an_apps_menu_offers_uninstall_for_a_desktop_app_and_a_store_app_and_not_for_a_folder_or_a_system_app() {
    let mut p = panel();
    // the made-up machine knows of nothing to remove
    let paint = middle(p.lay.cell(cell_named(&p, "Paint"), 0.0));
    right_click(&mut p, paint);
    assert!(uninstall_row(&p).is_none());
    assert!(p.escape());

    p.removal = pretend_removal;
    // a desktop app: the last row, in the danger colour, under a rule, as the design has it
    right_click(&mut p, paint);
    let (at, danger, what) = uninstall_row(&p).expect("Paint can be removed");
    assert!(danger && matches!(what, Removal::Desktop(_)));
    let rows = &p.menu.as_ref().unwrap().rows;
    assert!(matches!(rows[0], MenuRow::Item { act: Act::Open(_), .. }) && matches!(rows[at - 1], MenuRow::Rule) && at == rows.len() - 1);
    assert!(matches!(&rows[at], MenuRow::Item { icon, .. } if *icon == G_TRASH));
    assert!(p.escape());

    // a Store app
    let photos = middle(p.lay.cell(cell_named(&p, "Photos"), 0.0));
    right_click(&mut p, photos);
    assert!(matches!(uninstall_row(&p), Some((_, true, Removal::Store(f))) if f.starts_with("Demo.Photos")));
    assert!(p.escape());

    // Windows' own app: no row at all, and the rows around stay as they were
    let settings = middle(p.lay.cell(cell_named(&p, "Settings"), 0.0));
    right_click(&mut p, settings);
    assert!(uninstall_row(&p).is_none() && !has_trash(&p));
    assert_eq!(p.menu.as_ref().unwrap().rows.len(), 4);
    assert!(p.escape());

    // a folder never has it
    let folder = middle(p.lay.cell(cell_named(&p, "Craft"), 0.0));
    right_click(&mut p, folder);
    assert!(p.menu.is_some() && uninstall_row(&p).is_none() && !has_trash(&p));
}

thread_local! {
    static BAR_LOG: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The made-up bar: only Paint is on it, and pinning writes down whose turn it was.
fn pretend_bar(p: &mut StartPanel) {
    BAR_LOG.with_borrow_mut(Vec::clear);
    p.bar_pinned = |a| a.name == "Paint";
    p.bar_pin = |a| BAR_LOG.with_borrow_mut(|l| l.push(a.name.clone()));
}

#[test]
fn both_menus_pin_to_the_bar_in_their_place_with_the_state_of_the_bars_own_pin_list() {
    let mut p = panel();
    p.removal = pretend_removal;
    pretend_bar(&mut p);
    let (pin, unpin) = (crate::pins::pin_bar_label(false), crate::pins::pin_bar_label(true));
    let bar = |p: &StartPanel| {
        let rows = &p.menu.as_ref().unwrap().rows;
        let at = rows.iter().position(|r| matches!(r, MenuRow::Item { act: Act::BarPin(_), .. })).expect("the menu has the row");
        let MenuRow::Item { icon, label, .. } = &rows[at] else { unreachable!() };
        (at, rows.len(), icon.to_string(), label.clone())
    };
    // the grid's menu: after Open, the tabs and the folders, before the rule over Uninstall; the app that is on the bar offers to leave it
    let paint = middle(p.lay.cell(cell_named(&p, "Paint"), 0.0));
    right_click(&mut p, paint);
    assert_eq!(bar(&p), (3, 6, G_BAR_UNPIN.to_string(), unpin.to_string()));
    assert!(matches!(p.menu.as_ref().unwrap().rows[4], MenuRow::Rule) && matches!(p.menu.as_ref().unwrap().rows[5], MenuRow::Item { act: Act::Uninstall(..), .. }));
    // the same words and glyph as the bar's own menu of a button
    assert_eq!((G_BAR_UNPIN, G_BAR_PIN), (crate::pins::G_UNPIN_BAR, crate::pins::G_PIN_BAR));
    // choosing it hands the app to the bar's list and closes the menu
    choose(&mut p, G_BAR_UNPIN);
    assert!(p.menu.is_none());
    assert_eq!(BAR_LOG.with_borrow(Clone::clone), ["Paint"]);
    // an app that is not on it offers to join
    let photos = middle(p.lay.cell(cell_named(&p, "Photos"), 0.0));
    right_click(&mut p, photos);
    assert_eq!(bar(&p).2, G_BAR_PIN);
    assert_eq!(bar(&p).3, pin);
    choose(&mut p, G_BAR_PIN);
    assert_eq!(BAR_LOG.with_borrow(Clone::clone), ["Paint", "Photos"]);

    // the search's menu: the row stands next to Add to Start
    let app = p.base.iter().find(|a| a.name == "Paint").cloned().unwrap();
    p.open_menu(MenuOf::Hit(app), (300.0, 300.0));
    let at = bar(&p).0;
    let rows = &p.menu.as_ref().unwrap().rows;
    assert!(matches!(rows[at - 1], MenuRow::Item { act: Act::Pin(_), .. }), "right after the Start pin");
    assert_eq!((bar(&p).2, bar(&p).3), (G_BAR_UNPIN.to_string(), unpin.to_string()));
    let app = p.base.iter().find(|a| a.name == "Photos").cloned().unwrap();
    p.open_menu(MenuOf::Hit(app), (300.0, 300.0));
    assert_eq!((bar(&p).2, bar(&p).3), (G_BAR_PIN.to_string(), pin.to_string()));
    choose(&mut p, G_BAR_PIN);
    assert_eq!(BAR_LOG.with_borrow(Clone::clone), ["Paint", "Photos", "Photos"]);

    // the made-up machine has no bar: nothing is pinned, nothing is asked
    let mut p = panel();
    right_click(&mut p, paint);
    assert_eq!(bar(&p).2, G_BAR_PIN);
    choose(&mut p, G_BAR_PIN);
}

#[test]
fn choosing_uninstall_on_the_made_up_machine_removes_and_starts_nothing() {
    let mut p = panel();
    p.removal = pretend_removal;
    let paint = middle(p.lay.cell(cell_named(&p, "Paint"), 0.0));
    right_click(&mut p, paint);
    let cx = choose(&mut p, G_TRASH);
    assert!(cx.close_asked() && cx.then.is_none() && p.menu.is_none(), "the menu is gone, and with the made-up data that is all that happens");
}

#[test]
fn the_launcher_waits_for_the_lookup_of_uninstall_and_acts_on_its_answer_only_if_nothing_else_was_chosen() {
    use crate::uninstall::Outcome;
    let pending = |p: &mut StartPanel| {
        let (tx, rx) = std::sync::mpsc::channel();
        p.pending = Some(("Paint".to_string(), rx));
        tx
    };
    // the answer comes while the launcher is open: it closes and does what the answer says (the closure is not run here)
    let mut p = panel();
    let tx = pending(&mut p);
    assert_eq!(p.pulse(), 20, "frames come while it is waited for");
    let mut cx = Cx::default();
    p.tick(0, &mut cx);
    assert!(!cx.close_asked() && p.pending.is_some(), "no answer yet: nothing happens");
    tx.send(Outcome::Settings).unwrap();
    p.tick(0, &mut cx);
    assert!(cx.close_asked() && cx.then.is_some() && p.pending.is_none());

    // another choice meanwhile drops the lookup: its answer is not acted on
    let mut p = panel();
    let tx = pending(&mut p);
    p.act(Act::NewTab, &mut Cx::default());
    assert!(p.pending.is_none());
    let _ = tx.send(Outcome::Settings);
    let mut cx = Cx::default();
    p.tick(0, &mut cx);
    assert!(!cx.close_asked() && cx.then.is_none());

    // so does another menu
    let mut p = panel();
    let _tx = pending(&mut p);
    let paint = middle(p.lay.cell(cell_named(&p, "Paint"), 0.0));
    right_click(&mut p, paint);
    assert!(p.pending.is_none());

    // a worker that is gone without an answer leaves nothing waiting
    let mut p = panel();
    drop(pending(&mut p));
    let mut cx = Cx::default();
    p.tick(0, &mut cx);
    assert!(p.pending.is_none() && !cx.close_asked());
}

// ---- the compact size ----

/// The compact launcher on a screen, with the bar at a side; `left`: the Start button stands at the bar's left end.
fn compact_on(state: &str, screen: (f32, f32), side: Side, left: bool) -> StartPanel {
    StartPanel::with_data(demo::board(state, 1), side, 56.0).compact_on(true, left, None).on_screen(screen)
}

fn compact() -> StartPanel {
    compact_on("default", (1440.0, 900.0), Side::Bottom, false)
}

fn card(p: &StartPanel) -> Rect {
    p.lay.card.expect("the launcher is a card")
}

fn within(a: Rect, b: Rect) -> bool {
    a.x >= b.x - 0.5 && a.y >= b.y - 0.5 && a.x + a.w <= b.x + b.w + 0.5 && a.y + a.h <= b.y + b.h + 0.5
}

#[test]
fn the_card_stands_over_the_bar_as_high_as_the_screen_allows() {
    let at = |screen, side, left| {
        let p = compact_on("default", screen, side, left);
        let k = card(&p);
        ((k.x, k.y, k.w, k.h), p.lay.rows, p.lay.shelf)
    };
    assert_eq!(at((1440.0, 900.0), Side::Bottom, false), ((400.0, 118.0, 640.0, 714.0), 4, true));
    assert_eq!(at((1440.0, 900.0), Side::Bottom, true).0.0, 12.0, "over a Start button at the left it stands at the left");
    assert_eq!(at((1440.0, 900.0), Side::Left, false).0, (68.0, 93.0, 640.0, 714.0));
    assert_eq!(at((1440.0, 900.0), Side::Right, false).0, (732.0, 93.0, 640.0, 714.0));
    assert_eq!(at((1280.0, 720.0), Side::Bottom, false), ((320.0, 28.0, 640.0, 624.0), 4, false), "a low screen has no recent files");
    assert_eq!(at((1280.0, 600.0), Side::Bottom, false), ((320.0, 12.0, 640.0, 520.0), 3, false), "a lower one a row less");
}

#[test]
fn everything_of_the_card_is_in_it_on_any_screen_and_beside_any_bar() {
    for screen in [(1440.0, 900.0), (2560.0, 1440.0), (1280.0, 720.0), (1024.0, 600.0), (800.0, 480.0), (560.0, 900.0)] {
        for (side, left) in [(Side::Bottom, false), (Side::Bottom, true), (Side::Left, false), (Side::Right, false)] {
            let p = compact_on("default", screen, side, left);
            let (k, at) = (card(&p), format!("{screen:?} {side:?} {left}"));
            assert!(within(k, p.lay.area), "{at}: the card is on the screen, off the bar");
            let foot = p.lay.foot();
            let mut parts = vec![p.lay.field(), p.lay.tabs_row(), p.lay.grid(), p.list_rect(), foot];
            parts.extend(p.foot_rects());
            if p.lay.shelf {
                parts.extend((0..p.shelf_n()).map(|n| p.shelf_card(n)));
            }
            for r in parts {
                assert!(within(r, k), "{at}: {r:?} in {k:?}");
            }
            let grid = p.lay.grid();
            assert!(p.lay.rows >= 2 && p.lay.cols >= 3 && grid.y + grid.h <= foot.y, "{at}: the apps end over the foot");
        }
    }
}

#[test]
fn a_click_beside_the_card_closes_it_and_one_between_its_things_does_not() {
    let mut p = compact();
    assert_eq!((p.hit(100.0, 400.0), p.hit(720.0, 60.0)), (Some(VEIL), Some(VEIL)));
    assert!(click(&mut p, (100.0, 400.0)).close_asked());
    let mut p = compact();
    let k = card(&p);
    assert!(!click(&mut p, (k.x + 6.0, k.y + 300.0)).close_asked(), "the card's own margin is not a way out");
    let paint = middle(p.lay.cell(cell_named(&p, "Paint"), 0.0));
    assert!(click(&mut p, paint).close_asked(), "an app opens and the card goes");
    // a click on the card's own ground takes a name that is being typed
    let mut p = compact();
    let n = p.tabs.tabs.len();
    let add = middle(p.add_rect());
    click(&mut p, add);
    type_in(&mut p, "Games");
    click(&mut p, (k.x + 6.0, k.y + 300.0));
    assert_eq!(p.tabs.tabs.len(), n + 1);
}

#[test]
fn the_card_has_no_desktops_and_two_recent_files_and_its_apps_turn_in_pages_of_six_columns() {
    let mut p = compact_on("default", (1440.0, 900.0), Side::Bottom, false);
    assert!(p.desk_rects().0.is_empty() && p.shelf_n() == 2);
    assert_eq!((p.lay.cols, p.pages()), (6, 2));
    assert_eq!(p.nav(Some(0), Dir::Down), Some(6), "the arrows go six to a row");
    p.wheel(720.0, 400.0, false);
    assert_eq!(p.page, 1);
    let all = middle(p.show_all_rect());
    click(&mut p, all);
    assert!(p.recent_view && p.recent_rows().iter().all(|r| r.1.x >= card(&p).x), "\"Show all\" lists the files in the card");
    assert!(p.escape() && !p.recent_view);
}

#[test]
fn the_picker_takes_the_place_of_the_recent_files_and_a_field_without_a_match_offers_to_clear_it() {
    let mut p = compact();
    let k = card(&p);
    p.show_tab(Some(0));
    let work = middle(p.chip(1).unwrap());
    right_click(&mut p, work);
    choose(&mut p, G_GRID);
    assert_eq!((p.picking, p.lay.rows, p.lay.shelf), (Some(0), 5, false));
    assert_eq!(card(&p).h, k.h, "the card stays as it is");
    type_in(&mut p, "zzz");
    let clear = middle(p.clear_pick_rect().expect("no app matches"));
    click(&mut p, clear);
    assert!(p.query.is_empty() && !p.cells.is_empty() && p.clear_pick_rect().is_none());
    let done = middle(p.pick_done_rect());
    click(&mut p, done);
    assert_eq!((p.picking, p.lay.rows, p.lay.shelf), (None, 4, true), "and the recent files are back");
}

#[test]
fn a_folder_of_the_card_opens_in_the_grids_place_and_scrolls() {
    let mut p = compact_on("fo16", (1280.0, 600.0), Side::Bottom, false);
    let at = middle(p.lay.cell(cell_named(&p, "Everything else"), 0.0));
    click(&mut p, at);
    let slot = p.folder.expect("the folder is open");
    let b = p.folder_box(slot).unwrap().0;
    assert!(within(b, card(&p)));
    assert_eq!(p.hit_folder_card(b, b.x + 40.0, p.kids_view(b).y + 30.0), KID);
    // sixteen apps are three rows; on the lowest screens there is room for fewer
    let mut p = compact_on("fo16", (1280.0, 480.0), Side::Bottom, false);
    p.open_folder(slot, false);
    let b = p.folder_box(slot).unwrap().0;
    assert!(p.kids_scroll_max(slot) > 0.0);
    let v = p.kids_view(b);
    p.wheel(v.cx(), v.cy(), false);
    assert!(p.folder_scroll > 0.0, "the wheel scrolls it");
    p.reveal_kid(0);
    assert_eq!(p.folder_scroll, 0.0, "and the keys bring the app they are on into view");
    p.reveal_kid(15);
    assert!(within(p.kid_cell(b, 15, p.folder_scroll), v));
    // the way back
    let back = middle(p.folder_head(b).0);
    click(&mut p, back);
    assert!(p.folder.is_none());
}

#[test]
fn an_app_held_at_the_edge_of_the_page_turns_it() {
    let mut p = compact();
    let paint = cell_named(&p, "Paint");
    let from = middle(p.lay.cell(paint, 0.0));
    let mut cx = press(&mut p, from);
    assert!(p.edge_rect(1).is_some() && p.edge_rect(-1).is_none(), "the first page has only the next one");
    let edge = middle(p.edge_rect(1).unwrap());
    p.drag(paint as i32, edge.0, edge.1);
    assert_eq!(p.drag.as_ref().and_then(|d| d.over), Some(Drop::Edge(1)));
    p.hold_edge(1000);
    p.hold_edge(1500);
    assert_eq!(p.page, 0, "not yet");
    p.hold_edge(1600);
    assert_eq!(p.page, 1);
    p.hold_edge(1700);
    p.hold_edge(9000);
    assert_eq!(p.page, 1, "there is no page after the last");
    // a drop on another app of that page makes a folder of the two
    let last = p.cells.len() - 1;
    let to = middle(p.lay.cell(last, 1.0));
    p.drag(paint as i32, to.0, to.1);
    assert_eq!(p.drag.as_ref().and_then(|d| d.over), Some(Drop::Cell(last)));
    p.released(paint as i32, &mut cx);
    assert!(p.folder.is_some());
    // let go on the edge itself: nothing happens
    let mut p = compact();
    let n = p.cells.len();
    press(&mut p, from);
    p.drag(paint as i32, edge.0, edge.1);
    p.released(paint as i32, &mut Cx::default());
    assert!(p.drag.is_none() && p.folder.is_none() && p.cells.len() == n);
}

#[test]
fn the_power_button_of_the_card_opens_a_menu_of_its_own_over_it() {
    let mut p = compact();
    let power = middle(p.foot_rects()[2]);
    assert!(!click(&mut p, power).close_asked());
    let rows = p.menu_rows();
    assert_eq!(p.menu.as_ref().unwrap().rows.iter().filter(|r| matches!(r, MenuRow::Item { act: Act::Power(_), .. })).count(), 4);
    assert!(rows.iter().all(|r| within(r.1, card(&p)) && r.1.y + r.1.h <= p.lay.foot().y));
    assert!(p.escape() && p.menu.is_none());
    // on the made-up machine nothing is locked or shut down
    click(&mut p, power);
    let cx = click(&mut p, middle(rows[0].1));
    assert!(cx.close_asked() && cx.then.is_none());
}

#[test]
fn uninstall_asks_in_the_card_and_only_its_red_button_goes_on() {
    let ask = || {
        let mut p = compact();
        p.removal = pretend_removal;
        let paint = middle(p.lay.cell(cell_named(&p, "Paint"), 0.0));
        right_click(&mut p, paint);
        assert!(!choose(&mut p, G_TRASH).close_asked());
        assert!(p.ask.is_some() && p.menu.is_none());
        p
    };
    let mut p = ask();
    let (b, no, yes) = p.ask_rects().unwrap();
    assert!(within(b, card(&p)) && within(no, b) && within(yes, b));
    click(&mut p, (b.cx(), b.y + 60.0));
    assert!(p.ask.is_some(), "a click on the question itself answers nothing");
    type_in(&mut p, "x");
    assert!(p.query.is_empty(), "nor does typing go to the field under it");
    assert!(!click(&mut p, middle(no)).close_asked() && p.ask.is_none());
    // Esc and Enter are the safe answer; the keys have to be moved to the other one
    let mut p = ask();
    assert!(p.escape() && p.ask.is_none());
    let mut p = ask();
    let mut cx = Cx::default();
    p.enter(None, Mods::default(), &mut cx);
    assert!(p.ask.is_none() && !cx.close_asked());
    let mut p = ask();
    assert_eq!((p.nav(None, Dir::Right), p.nav(Some(ASK_YES), Dir::Left)), (Some(ASK_YES), Some(ASK_NO)));
    p.keys.set(true);
    p.enter(Some(ASK_YES), Mods::default(), &mut cx);
    assert!(cx.close_asked() && cx.then.is_none(), "on the made-up machine nothing is removed");
}

#[test]
fn the_search_of_the_card_has_six_apps_to_a_row_two_cards_and_ends_over_the_foot() {
    let mut p = compact();
    type_in(&mut p, "c");
    let (v, k) = (p.list_view(), card(&p));
    assert!(within(v, k) && v.y + v.h <= p.lay.foot().y);
    assert!(p.found.top && p.spots.iter().filter(|r| r.y == p.spots[1].y).count() == 6, "the apps stand under the top hit");
    assert!(p.spots.iter().all(|r| r.x >= k.x && r.x + r.w <= k.x + k.w));
    let first = p.spots[0];
    assert_eq!(p.hit(first.x + 60.0, v.y + first.y + 30.0), Some(RESULT), "the top hit answers the pointer where it is drawn");
    assert!(p.escape() && p.query.is_empty());
    type_in(&mut p, "pho");
    let cards: Vec<Rect> = p.spots.iter().copied().filter(|r| r.w == 296.0).collect();
    assert!(cards.len() >= 2 && cards.iter().any(|r| r.x > k.cx()), "files and settings are cards, two to a row");
}

#[test]
fn the_tip_of_the_first_run_goes_and_the_recent_files_take_its_place() {
    let mut p = compact_on("first", (1440.0, 900.0), Side::Bottom, false);
    assert!(p.welcome() && p.lay.shelf);
    let got = p.got_it_rect();
    assert!(within(got, p.tip_line()) && within(p.tip_line(), card(&p)));
    click(&mut p, middle(got));
    assert!(!p.welcome());
}

#[test]
fn a_popup_of_the_card_draws_every_state_dims_nothing_and_leaves_the_rest_of_the_screen_free() {
    // SAFETY: COM for WIC on this test thread.
    unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED).ok().ok() };
    use crate::ui::panel::{Anchor, Popup};
    for scale in [1.0f32, 1.5] {
        let mut g = Gfx::new(scale).unwrap();
        let px = |v: f32| (v * scale).round() as i32;
        // a second monitor to the right of a 1440 wide one
        let anchor = Anchor { side: Side::Bottom, button: (px(552.0), px(852.0), px(594.0), px(894.0)), bar: (0, px(844.0), px(1440.0), px(900.0)), screen: (px(1440.0), px(900.0)), origin: (1440, 0) };
        let mut grab = |_x, _y, w: i32, h: i32| Some(vec![0xff10_1010u32; (w * h) as usize]);
        for state in ["default", "page2", "work", "many", "picker", "addtab", "rename", "empty", "fo2", "fo9", "fo16", "foren", "fodrag", "drag-tab", "drag-chip", "drag-gap", "drag-gap-all", "drag-plus", "drag-app", "menu-edge", "menu-edge-folders", "menu-left", "power", "ask", "first", "recent", "norec", "kb", "toast"] {
            let panel = StartPanel::with_data(demo::board(match state { "foren" => "fo4", "fodrag" => "fo9", s => s }, 1), Side::Bottom, 56.0).compact_on(true, false, None).on_screen((1440.0, 900.0)).in_state(state);
            let mut p = Popup::new(&mut g, Box::new(panel), anchor, 0, &mut grab);
            let shown = p.frame(&mut g, 0);
            assert!(shown.busy && !shown.done && shown.scrim.is_none(), "{state}: it comes in, over a screen that is not dimmed");
            let shown = p.frame(&mut g, 9000);
            assert!(shown.scrim.is_none() && !shown.busy, "{state}: nothing moves once it has settled");
        }
        for q in ["s", "blue", "zzqx", "> ping 1.1.1.1"] {
            let panel = compact().typed(q);
            let mut p = Popup::new(&mut g, Box::new(panel), anchor, 0, &mut grab);
            p.frame(&mut g, 0);
            assert!(!p.frame(&mut g, 9000).busy, "{q}");
        }
    }
}

// ---- Steam games ----

/// The launcher over the made-up machine with its three made-up games; the machine's own answer to "can it be removed" is a game's.
/// "All apps" with the folders of Windows' own Start menu.
fn win_panel() -> StartPanel {
    let mut p = StartPanel::with_data(demo::board("win", 3), Side::Bottom, 56.0).windows_folders_on(true);
    p.fit((1440.0, 900.0));
    p
}

fn kids(p: &StartPanel, folder: &str) -> Vec<String> {
    match &p.cells[cell_named(p, folder)] {
        Cell::Folder { apps, .. } => apps.iter().map(|a| a.name.clone()).collect(),
        Cell::App(_) => panic!("{folder} is an app"),
    }
}

fn has_cell(p: &StartPanel, name: &str) -> bool {
    p.cells.iter().any(|c| match c {
        Cell::App(a) => a.name == name,
        Cell::Folder { name: n, .. } => n == name,
    })
}

#[test]
fn the_folders_of_windows_stand_in_all_apps_with_the_apps_the_users_own_folders_leave() {
    let p = win_panel();
    // where the first of its apps would stand; the Control Panel is in the user's Utilities and stays there
    assert_eq!(kids(&p, "Windows Tools"), ["Registry Editor", "Event Viewer", "Disk Management", "Device Manager", "Services"]);
    assert_eq!((cell_named(&p, "Windows Tools"), cell_named(&p, "7-Zip"), cell_named(&p, "Notepad")), (15, 16, 17));
    assert!(kids(&p, "Utilities").contains(&"Control Panel".to_string()));
    assert!(!has_cell(&p, "Git"), "both its apps are in the user's Developer");
    assert!(matches!(&p.cells[cell_named(&p, "Blender")], Cell::App(_)), "a folder of one app is no folder");
    assert_eq!(p.tabs.all.len(), 3, "none of them is the user's");
    // a tab of the user's has none of them, and neither has a launcher with the switch off
    let mut tab = win_panel();
    tab.show_tab(Some(0));
    assert!(!has_cell(&tab, "Windows Tools"));
    let off = StartPanel::with_data(demo::board("win", 3), Side::Bottom, 56.0);
    assert!(!has_cell(&off, "Windows Tools") && has_cell(&off, "Services"));
}

#[test]
fn unpacking_a_folder_of_windows_or_taking_an_app_out_of_it_is_remembered() {
    let mut p = win_panel();
    let at = middle(p.lay.cell(cell_named(&p, "Windows Tools"), 0.0));
    right_click(&mut p, at);
    choose(&mut p, G_UNPACK);
    assert!(!has_cell(&p, "Windows Tools") && has_cell(&p, "Services") && has_cell(&p, "7-Zip"));
    p.fill();
    assert!(!has_cell(&p, "Windows Tools"), "it does not come back");
    // of two apps one leaves: the other stands loose as well, a folder of one is none
    let mut p = win_panel();
    let slot = match &p.cells[cell_named(&p, "7-Zip")] { Cell::Folder { slot, .. } => *slot, Cell::App(_) => unreachable!() };
    p.open_folder(slot, false);
    let app = p.folder_cell(slot).unwrap().2[1].clone();
    p.act(Act::RemoveFromFolder(slot, app), &mut Cx::default());
    assert!(!has_cell(&p, "7-Zip") && has_cell(&p, "7-Zip Help") && has_cell(&p, "7-Zip File Manager"));
    assert_eq!((p.folder, p.tabs.loose.len()), (None, 1));
}

#[test]
fn a_folder_of_windows_that_is_renamed_or_given_an_app_becomes_the_users() {
    let mut p = win_panel();
    let slot = match &p.cells[cell_named(&p, "Windows Tools")] { Cell::Folder { slot, .. } => *slot, Cell::App(_) => unreachable!() };
    // looked at and left as it is: still Windows'
    p.open_folder(slot, true);
    p.enter(None, Mods::default(), &mut Cx::default());
    assert_eq!(p.tabs.all.len(), 3);
    p.open_folder(slot, true);
    type_in(&mut p, "Admin");
    p.enter(None, Mods::default(), &mut Cx::default());
    assert_eq!((kids(&p, "Admin").len(), has_cell(&p, "Windows Tools"), p.tabs.all.len()), (5, false, 4));
    assert!(p.folder.is_some_and(|s| p.folder_cell(s).is_some_and(|f| f.1 == "Admin")), "it stays open under its new name");
    p.close_folder();
    // an app dropped on the other one
    let paint = p.base.iter().find(|a| a.name == "Paint").cloned().unwrap();
    let onto = cell_named(&p, "7-Zip");
    p.drop_on(paint, Drop::Cell(onto));
    assert_eq!(kids(&p, "7-Zip"), ["7-Zip File Manager", "7-Zip Help", "Paint"]);
    assert_eq!(p.tabs.all.len(), 5);
}

#[test]
fn a_folder_of_windows_whose_apps_are_put_in_another_order_becomes_the_users() {
    let mut p = win_panel();
    let slot = match &p.cells[cell_named(&p, "Windows Tools")] { Cell::Folder { slot, .. } => *slot, Cell::App(_) => unreachable!() };
    p.open_folder(slot, false);
    // put back on its own place: still Windows'
    carry(&mut p, 1, 1);
    p.released(KID + 1, &mut Cx::default());
    assert_eq!(p.tabs.all.len(), 3);
    carry(&mut p, 4, 0);
    p.released(KID + 4, &mut Cx::default());
    assert_eq!(open_kids(&p), ["Services", "Registry Editor", "Event Viewer", "Disk Management", "Device Manager"]);
    assert_eq!((kids(&p, "Windows Tools").len(), p.tabs.all.len()), (5, 4), "one folder, the user's, and it stays open");
}

#[test]
fn an_app_pinned_to_start_stands_loose_whatever_folder_windows_has_it_in() {
    let mut p = win_panel();
    let i = p.base.iter().position(|a| a.name == "Services").unwrap();
    let app = p.base.remove(i);
    p.base.insert(0, app);
    p.pinned.insert(key_of(&p.base[0]).to_lowercase());
    p.update();
    assert_eq!((cell_named(&p, "Services"), kids(&p, "Windows Tools").len()), (0, 4));
}

fn games_panel() -> StartPanel {
    let mut p = StartPanel::with_data(demo::data("games", 3), Side::Bottom, 56.0);
    p.removal = |a| apps::steam_id(&a.path).map(Removal::Steam);
    p.fit((1440.0, 900.0));
    p
}

fn menu_icons(p: &StartPanel) -> Vec<&'static str> {
    p.menu.as_ref().unwrap().rows.iter().filter_map(|r| match r {
        MenuRow::Item { icon, .. } | MenuRow::Sub { icon, .. } => Some(*icon),
        _ => None,
    }).collect()
}

#[test]
fn games_stand_in_all_apps_among_the_others_and_not_in_a_state_that_has_none() {
    let p = games_panel();
    let games: Vec<usize> = ["Ember Grove", "Quiet Orchard", "Tidal Arcade"].iter().map(|n| cell_named(&p, n)).collect();
    // after the built-in apps, in the list's order, before the folders of the design
    assert_eq!(games, [12, 13, 14]);
    assert!(matches!(&p.cells[games[0]], Cell::App(a) if apps::steam_id(&a.path) == Some(990_001) && crate::wstr_of(&a.path) == "steam://rungameid/990001"));
    assert!(!panel().cells.iter().any(|c| matches!(c, Cell::App(a) if apps::steam_id(&a.path).is_some())));
}

#[test]
fn the_search_finds_a_game_by_name_initials_and_a_typo_and_calls_it_a_steam_game() {
    for q in ["ember", "EMBER GR", "eg", "embr"] {
        let mut p = games_panel();
        type_in(&mut p, q);
        let first = p.found.flat.first().unwrap_or_else(|| panic!("{q}: nothing found"));
        assert!(matches!(&first.what.what, results::Do::App(a) if a.name == "Ember Grove"), "{q}: the game is the top hit");
        assert_eq!(first.what.sub, apps::steam_game_label());
    }
    assert!(["Steam game", "Игра Steam", "Steam ゲーム", "Jogo da Steam", "Steam 游戏"].contains(&apps::steam_game_label()));
    // an ordinary app keeps saying "App" (the word of the language that is set)
    let mut p = games_panel();
    type_in(&mut p, "paint");
    assert_ne!(p.found.flat[0].what.sub, apps::steam_game_label());
    assert!(["App", "Приложение", "アプリ", "应用"].contains(&p.found.flat[0].what.sub.as_str()));
    // a game in a folder says the folder, as any app does
    let mut p = games_panel();
    p.tabs.new_folder_with(tabs::Place::All, "steam://rungameid/990001", "Fun");
    p.update();
    type_in(&mut p, "ember");
    assert!(p.found.flat[0].what.sub.contains("Fun") && p.found.flat[0].what.sub != apps::steam_game_label());
}

#[test]
fn a_games_menus_have_open_tabs_folder_bar_and_steams_uninstall_and_no_run_as_administrator() {
    let mut p = games_panel();
    p.fit((1440.0, 900.0));
    // the grid's menu
    let at = middle(p.lay.cell(cell_named(&p, "Ember Grove"), 0.0));
    right_click(&mut p, at);
    assert_eq!(menu_icons(&p), [G_OPEN, G_TAG, G_FOLDER, G_BAR_PIN, G_TRASH]);
    let (_, danger, what) = uninstall_row(&p).expect("a game always has the row");
    assert!(danger && what == Removal::Steam(990_001));
    assert!(p.escape());
    // the search card's menu: its folder shown, no shield
    let mut p = games_panel();
    type_in(&mut p, "ember");
    let r = p.spots[0];
    p.hit_menu(0, (r.x + 150.0, p.list_view().y + r.cy() + 10.0));
    let icons = menu_icons(&p);
    assert!(icons.contains(&G_REVEAL) && !icons.contains(&G_SHIELD), "{icons:?}");
    assert!(icons.contains(&G_PIN) && icons.contains(&G_BAR_PIN) && icons.contains(&G_TRASH) && icons.contains(&G_OPEN));
    assert!(matches!(uninstall_row(&p), Some((_, true, Removal::Steam(990_001)))));
    // the top hit's quick buttons: the folder only
    assert_eq!(p.quick().iter().map(|q| q.0).collect::<Vec<_>>(), [G_FOLDER]);
    // an ordinary app keeps the shield and the folder
    let mut p = games_panel();
    type_in(&mut p, "paint");
    assert_eq!(p.quick().iter().map(|q| q.0).collect::<Vec<_>>(), [G_SHIELD, G_FOLDER]);
    let r = p.spots[0];
    p.hit_menu(0, (r.x + 150.0, p.list_view().y + r.cy() + 10.0));
    assert!(menu_icons(&p).contains(&G_SHIELD));
}

#[test]
fn a_game_goes_into_a_tab_and_a_folder_by_its_address() {
    let mut p = games_panel();
    let key = "steam://rungameid/990001";
    // "Show in tabs": the tick turns, and the game shows in that tab
    let at = middle(p.lay.cell(cell_named(&p, "Ember Grove"), 0.0));
    right_click(&mut p, at);
    open_sub_of(&mut p, G_TAG);
    choose_in_sub(&mut p, G_TAG);
    assert!(p.tabs.has(0, key));
    assert!(p.escape());
    p.show_tab(Some(0));
    assert!(p.cells.iter().any(|c| matches!(c, Cell::App(a) if a.name == "Ember Grove")));
    // "Move to folder": a new one with the game in it
    let mut p = games_panel();
    let at = middle(p.lay.cell(cell_named(&p, "Tidal Arcade"), 0.0));
    right_click(&mut p, at);
    open_sub_of(&mut p, G_FOLDER);
    choose_in_sub(&mut p, G_NEW_FOLDER);
    assert!(p.tabs.all.iter().any(|it| matches!(it, tabs::Item::Folder(f) if f.apps == ["steam://rungameid/990003"])));
}
