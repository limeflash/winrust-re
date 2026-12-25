use super::*;
use winrust_common::filemenu::Act;

fn item(l: &str, act: Do) -> Row {
    Row::line(l, "M0 0", act)
}

fn menu_with(rows: Vec<Row>, full: Vec<Row>, quick: usize) -> Menu {
    Menu {
        head: Head { name: "New text document.txt".into(), meta: "Text document · 2 KB".into(), icon: HeadIcon::Plate("M0 0", 0, 0, 0) },
        quick: (0..quick).map(|i| Quick { d: "M0 0", tip: format!("tip {i}"), danger: i == quick - 1, act: Do::Shell(i as u32 + 1) }).collect(),
        rows,
        full,
    }
}

fn env() -> Env {
    Env { scale: 1.0, at: (96, 600), room: (0, 0, 1440, 852), monitor_h: 900.0 }
}

/// The text file of the mockup's state 1: Open, Edit, Open with ›, rule, Copy as path, Compress to ZIP, Send to ›, rule, Show
/// more options, Properties.
fn text_rows() -> Vec<Row> {
    vec![
        item("Open", Do::Shell(1)).bold().keys(&["Enter"]),
        item("Edit", Do::Shell(2)),
        item("Open with", Do::Nothing).under(Under::Items(vec![item("Notepad", Do::Shell(10)).badge("Default"), item("Visual Studio Code", Do::Shell(11)), Row::sep(), item("Choose another app…", Do::Shell(12))])),
        Row::sep(),
        item("Copy as path", Do::Ours(Act::CopyPath)).keys(&["Ctrl", "Shift", "C"]),
        item("Compress to ZIP", Do::Ours(Act::Zip)),
        item("Send to", Do::Nothing).under(Under::Lazy(7)),
        Row::sep(),
        item("Show more options", Do::More).keys(&["Shift", "F10"]),
        item("Properties", Do::Shell(3)).keys(&["Alt", "Enter"]),
    ]
}

fn full_rows() -> Vec<Row> {
    let mut v = vec![item("Fewer options", Do::Less), Row::caption("All options from Windows and other apps")];
    v.extend((0..30).map(|i| item(&format!("Item {i}"), Do::Shell(100 + i))));
    v
}

type Rig = (FileMenu, Rc<RefCell<Vec<Do>>>, Rc<RefCell<Vec<u32>>>, Inbox);

fn panel() -> Rig {
    let (picked, asked, inbox) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let (p, a) = (Rc::clone(&picked), Rc::clone(&asked));
    let hooks = Hooks { pick: Box::new(move |d| p.borrow_mut().push(d.clone())), fill: Box::new(move |h| a.borrow_mut().push(h)) };
    (FileMenu::new(menu_with(text_rows(), full_rows(), 5), env(), hooks, Rc::clone(&inbox)), picked, asked, inbox)
}

#[test]
fn the_list_is_stacked_as_the_mockups_dom_is() {
    // measured in the mockup (state 1): rows at 102 139 176 | 223 260 297 | 344 381 from the top of the card, 423 tall, 263 wide
    let rows = text_rows();
    let (placed, h) = stack(&rows);
    let tops: Vec<f32> = rows.iter().zip(&placed).filter(|(r, _)| r.is_item()).map(|(_, p)| 102.0 + p.0).collect();
    assert_eq!(tops, vec![102.0, 139.0, 176.0, 223.0, 260.0, 297.0, 344.0, 381.0]);
    assert_eq!(h, 8.0 * 36.0 + 2.0 * 9.0 + 9.0, "eight rows, two rules and nine pixels between ten children");
    let m = menu_with(rows.clone(), vec![], 5);
    let g = Geo::of(&m, &rows, 900.0);
    assert_eq!((g.w, g.h), (263.0, 423.0));
    assert!(!g.scrolls());
    assert_eq!(g.list_y, 102.0);
}

#[test]
fn the_width_follows_the_longest_label_keys_and_badge_within_248_and_320() {
    let one = |l: &str| vec![item(l, Do::Nothing)];
    assert_eq!(menu_width(&one("Open")), 248.0);
    assert_eq!(menu_width(&one(&"w".repeat(100))), 320.0);
    // 17 characters + 8 key letters * .9 + 2 = 26.2 -> 262.8 -> 263
    assert_eq!(menu_width(&text_rows()), 263.0);
    let long = vec![item("Scan with Microsoft Defender…", Do::Nothing)]; // 29 chars -> 282.1
    assert_eq!(menu_width(&long), 282.0);
    // a badge counts its text and one
    assert_eq!(menu_width(&[item("Empty Recycle Bin", Do::Nothing).badge("14 items")]), (26.0f32 * 6.9 + 82.0).round());
    assert_eq!(sub_width(&[item("Notepad", Do::Nothing)]), 220.0);
    assert_eq!(sub_width(&[item(&"x".repeat(60), Do::Nothing)]), 300.0);
    assert_eq!(sub_width(&[item("Visual Studio Code", Do::Nothing).badge("Default")]), ((18.0f32 + 8.0) * 6.9 + 70.0).round());
}

#[test]
fn a_row_the_keyboard_lights_is_scrolled_into_view() {
    // rows of 32 in a view of 160 standing at 100
    assert_eq!(reveal(100.0, 120.0, 32.0, 160.0), 100.0, "in view: stays");
    assert_eq!(reveal(100.0, 64.0, 32.0, 160.0), 64.0, "above the view: its top is the view's");
    assert_eq!(reveal(100.0, 256.0, 32.0, 160.0), 128.0, "under the view: its foot is the view's");
    assert_eq!(reveal(100.0, 100.0, 32.0, 160.0), 100.0);
}

#[test]
fn a_long_list_scrolls_above_80_percent_of_the_monitor() {
    let m = menu_with(full_rows(), full_rows(), 5);
    let g = Geo::of(&m, &m.full, 900.0);
    // 720 less the header, the tiles and the padding
    assert_eq!(g.view_h, 720.0 - 48.0 - 48.0 - 12.0);
    assert!(g.scrolls() && g.max_scroll() > 0.0);
    assert_eq!(g.h, 6.0 + 48.0 + 48.0 + g.view_h + 6.0);
    let no_tiles = menu_with(full_rows(), full_rows(), 0);
    assert_eq!(Geo::of(&no_tiles, &no_tiles.full, 900.0).list_y, 54.0, "no tiles: no 48 under the header");
}

#[test]
fn the_card_flips_left_and_up_by_the_mockups_rules() {
    let room = (0, 0, 1440, 852);
    let size = (263, 423);
    assert_eq!(place((400, 300), size, room, 8), ((400, 300), (false, false)));
    // the right edge: 8 of margin; the bottom: 8 above the bar
    assert!(!place((1169, 300), size, room, 8).1.0);
    assert_eq!(place((1170, 300), size, room, 8), ((907, 300), (true, false)));
    assert_eq!(place((96, 600), size, room, 8), ((96, 177), (false, true)), "state 1: the card ends at the pointer");
    assert_eq!(place((1392, 812), size, room, 8), ((1129, 389), (true, true)), "state 8: the corner");
    // taller than the room above the pointer: kept 8 from the top and then from the bottom
    let ((_, y), (_, up)) = place((50, 100), (200, 900), room, 8);
    assert!(up && y == 852 - 8 - 900, "{y}");
    // a monitor that is not at (0, 0)
    assert_eq!(place((-1000, 100), size, (-1920, 0, 0, 1080), 8).0, (-1000, 100));
    assert_eq!(place((-200, 100), size, (-1920, 0, 0, 1080), 8).0, (-463, 100));
}

#[test]
fn a_submenu_stands_beside_the_menu_flips_and_stays_in_the_room() {
    let card = Rect::new(100.0, 100.0, 263.0, 423.0);
    let room = (0.0, 0.0, 1440.0, 852.0);
    let (r, flip) = sub_place(card, 200.0, (220.0, 200.0), room);
    assert_eq!((r.x, r.y, flip), (359.0, 194.0, false), "4 under the menu's edge, 6 over its row");
    let (r, flip) = sub_place(Rect::new(1100.0, 100.0, 263.0, 423.0), 200.0, (220.0, 200.0), room);
    assert!(flip && r.x == 1100.0 - 220.0 + 4.0);
    let (r, _) = sub_place(card, 700.0, (220.0, 300.0), room);
    assert_eq!(r.y + r.h, 852.0 - 8.0, "kept 8 above the bottom");
    let (r, _) = sub_place(card, 10.0, (220.0, 300.0), room);
    assert_eq!(r.y, 8.0);
}

#[test]
fn the_box_covers_both_cards_and_each_card_stands_where_its_own_rules_put_it() {
    let (p, ..) = panel();
    let s = &p.stage;
    // the compact card ends at the pointer (up); the full one is taller than the room above it, so it stands 8 from the top
    let (a, b) = (s.cards[0], s.cards[1]);
    assert_eq!((s.at.0 as f32 + a.x, s.at.1 as f32 + a.y + a.h), (96.0, 600.0));
    assert_eq!(s.at.1 as f32 + b.y, 8.0);
    assert!(b.h > a.h && s.size.1 >= b.h && s.size.0 >= b.w);
    assert!(s.corner[0] == (false, true));
    // every card is inside the box
    for c in [a, b] {
        assert!(c.x >= 0.0 && c.y >= 0.0 && c.x + c.w <= s.size.0 + 0.01 && c.y + c.h <= s.size.1 + 0.01);
    }
}

#[test]
fn a_pointer_finds_tiles_rows_the_submenu_and_a_click_beside_the_menu_is_a_close() {
    let (p, ..) = panel();
    let (c, g) = (p.card(false), p.geo(false));
    let q = p.quick_rects(g, 5);
    assert_eq!(p.hit(c.x + q[2].cx(), c.y + q[2].cy()), Some(QUICK + 2));
    let (y, h) = g.rows[2];
    assert_eq!(p.hit(c.x + 50.0, c.y + g.list_y + y + h / 2.0), Some(ROW + 2));
    assert_eq!(p.hit(c.x + 50.0, c.y + g.list_y + g.rows[3].0 + 4.0), None, "a rule is nothing");
    assert_eq!(p.hit(c.x + 50.0, c.y + 20.0), None, "the header is nothing");
    assert_eq!(p.hit(c.x - 3.0, c.y + 100.0), Some(BLANK), "beside the card, inside the box");
    // open Open with: its items are found and win over what is under them
    p.open_sub(2, false);
    let (sc, _, list, _) = p.sub_card().expect("the submenu");
    let (placed, _) = stack(&list);
    assert_eq!(p.hit(sc.x + 30.0, sc.y + SUB_PAD + placed[1].0 + 10.0), Some(SUB + 1));
    assert_eq!(p.hit(sc.x + 30.0, sc.y + SUB_PAD + placed[2].0 + 4.0), None, "a rule in the submenu");
}

#[test]
fn a_click_on_a_tile_or_a_row_closes_the_menu_and_then_hands_the_choice_over() {
    let (mut p, picked, ..) = panel();
    let mut cx = Cx::default();
    p.click(QUICK + 4, Button::Left, &mut cx);
    assert!(cx.close && picked.borrow().is_empty(), "closes first");
    cx.run_for_test();
    assert_eq!(*picked.borrow(), vec![Do::Shell(5)]);
    for (id, want) in [(ROW, Do::Shell(1)), (ROW + 4, Do::Ours(Act::CopyPath)), (ROW + 9, Do::Shell(3))] {
        let (mut p, picked, ..) = panel();
        let mut cx = Cx::default();
        p.click(id, Button::Left, &mut cx);
        cx.run_for_test();
        assert_eq!(*picked.borrow(), vec![want], "{id}");
    }
    // the right button chooses nothing; a click beside the menu closes without a choice
    let (mut p, picked, ..) = panel();
    let mut cx = Cx::default();
    p.click(ROW, Button::Right, &mut cx);
    assert!(!cx.close && picked.borrow().is_empty());
    p.click(BLANK, Button::Right, &mut cx);
    assert!(cx.close);
    cx.run_for_test();
    assert!(picked.borrow().is_empty());
}

#[test]
fn dropping_the_menu_tells_the_host_it_is_gone() {
    let (p, picked, ..) = panel();
    drop(p);
    assert_eq!(*picked.borrow(), vec![Do::Nothing]);
}

#[test]
fn show_more_options_swaps_the_list_and_fewer_options_comes_back() {
    let (mut p, picked, ..) = panel();
    let mut cx = Cx::default();
    p.click(ROW + 8, Button::Left, &mut cx);
    assert!(!cx.close, "the menu stays open");
    assert!(p.st.borrow().more && p.st.borrow().foc.is_none());
    assert_eq!(p.cards(), vec![p.card(true)]);
    p.click(ROW, Button::Left, &mut cx); // "Fewer options"
    assert!(!p.st.borrow().more);
    assert!(picked.borrow().is_empty());
    // the whole list scrolls with the wheel and closes a submenu
    p.click(ROW + 8, Button::Left, &mut cx);
    let c = p.card(true);
    p.wheel(c.x + 40.0, c.y + 200.0, false);
    assert_eq!(p.st.borrow().scroll, 48.0);
    p.wheel(c.x + 40.0, c.y + 200.0, true);
    p.wheel(c.x + 40.0, c.y + 200.0, true);
    assert_eq!(p.st.borrow().scroll, 0.0, "not above the top");
    for _ in 0..40 {
        p.wheel(c.x + 40.0, c.y + 200.0, false);
    }
    assert_eq!(p.st.borrow().scroll, p.geo(true).max_scroll());
}

#[test]
fn a_submenu_windows_fills_later_shows_a_spinner_asks_once_and_opens_when_it_comes() {
    let (p, _, asked, inbox) = panel();
    p.open_sub(6, false); // Send to: a handle, nothing yet
    assert_eq!(*asked.borrow(), vec![7]);
    assert_eq!(p.st.borrow().loading, Some((7, 6, false)));
    assert!(p.st.borrow().sub.is_none() && p.animating(0), "the spinner needs frames");
    p.open_sub(6, false);
    assert_eq!(*asked.borrow(), vec![7], "asked once");
    inbox.borrow_mut().push((7, vec![item("Bluetooth device", Do::Shell(30)), item("Documents", Do::Shell(32))]));
    p.take_inbox(100);
    assert!(p.st.borrow().loading.is_none());
    assert_eq!(p.st.borrow().sub, Some(Open { parent: 6, f: None }));
    assert!(!p.animating(0));
    // a later, longer answer replaces the list under an open submenu
    inbox.borrow_mut().push((7, vec![item("A", Do::Shell(1)), item("B", Do::Shell(2)), item("C", Do::Shell(3))]));
    p.take_inbox(200);
    assert_eq!(p.list(false, 6).unwrap().len(), 3);
    // an answer with nothing in it ends the wait and opens nothing
    let (p, _, _, inbox) = panel();
    p.open_sub(6, true);
    inbox.borrow_mut().push((7, vec![]));
    p.take_inbox(10);
    assert!(p.st.borrow().sub.is_none() && p.st.borrow().loading.is_none());
}

#[test]
fn the_keyboard_walks_the_rows_opens_and_closes_submenus_and_runs_with_enter() {
    let (mut p, picked, ..) = panel();
    let mut cx = Cx::default();
    assert!(p.key(0x28, &mut cx)); // Down from nothing: the first
    assert_eq!(p.st.borrow().foc, Some(0));
    p.key(0x28, &mut cx);
    p.key(0x28, &mut cx);
    assert_eq!(p.st.borrow().foc, Some(2));
    p.key(0x27, &mut cx); // Right: Open with, its first item lit
    assert_eq!(p.st.borrow().sub, Some(Open { parent: 2, f: Some(0) }));
    p.key(0x28, &mut cx);
    p.key(0x28, &mut cx); // the rule is skipped: Choose another app
    assert_eq!(p.st.borrow().sub.unwrap().f, Some(3));
    p.key(0x28, &mut cx);
    assert_eq!(p.st.borrow().sub.unwrap().f, Some(0), "round");
    p.key(0x26, &mut cx);
    p.key(0x0D, &mut cx); // Enter on the last item
    assert!(cx.close);
    cx.run_for_test();
    assert_eq!(*picked.borrow(), vec![Do::Shell(12)]);
    // Left comes back to the row; Esc closes the submenu first and the menu second
    let (mut p, ..) = panel();
    let mut cx = Cx::default();
    p.focus(Some(2));
    p.key(0x27, &mut cx);
    p.key(0x25, &mut cx);
    assert!(p.st.borrow().sub.is_none() && p.st.borrow().foc == Some(2));
    p.key(0x27, &mut cx);
    assert!(p.escape(), "the submenu used Esc");
    assert!(!p.escape(), "the menu closes");
    // Up from nothing is the last item; Home and End
    let (mut p, ..) = panel();
    p.key(0x26, &mut cx);
    assert_eq!(p.st.borrow().foc, Some(9));
    p.key(0x24, &mut cx);
    assert_eq!(p.st.borrow().foc, Some(0));
    p.key(0x23, &mut cx);
    assert_eq!(p.st.borrow().foc, Some(9));
    // Enter on a row with a submenu opens it; Enter on a disabled one does nothing
    let (mut p, picked, ..) = panel();
    let mut cx = Cx::default();
    p.focus(Some(2));
    p.key(0x0D, &mut cx);
    assert!(p.st.borrow().sub.is_some() && !cx.close);
    let mut rows = text_rows();
    rows[1] = item("Edit", Do::Shell(2)).off();
    let hooks = Hooks { pick: Box::new(|_| {}), fill: Box::new(|_| {}) };
    let mut q = FileMenu::new(menu_with(rows, full_rows(), 5), env(), hooks, Rc::new(RefCell::new(Vec::new())));
    q.focus(Some(1));
    q.key(0x0D, &mut cx);
    assert!(!cx.close && picked.borrow().is_empty());
}

#[test]
fn a_letter_jumps_to_the_next_label_that_starts_with_it_round_the_list() {
    let rows = text_rows();
    assert_eq!(jump(&rows, None, 'c'), Some(4), "Copy as path is the first with C");
    assert_eq!(jump(&rows, Some(4), 'c'), Some(5), "then Compress to ZIP");
    assert_eq!(jump(&rows, Some(5), 'c'), Some(4), "and round");
    assert_eq!(jump(&rows, Some(9), 'o'), Some(0));
    assert_eq!(jump(&rows, None, 'z'), None);
    assert_eq!(jump(&rows, Some(0), 'P'), Some(9), "either case");
    assert_eq!(step(&rows, Some(2), true), Some(4), "the rule is skipped");
    assert_eq!(step(&rows, Some(4), false), Some(2));
    assert_eq!(step(&[], None, true), None);
}

#[test]
fn the_keys_a_row_names_are_chords_and_do_what_they_say_while_the_menu_is_open() {
    let k = |s: &[&str]| s.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
    assert_eq!(chord(&k(&["Ctrl", "Shift", "C"])), Some(((true, true, false), 0x43)));
    assert_eq!(chord(&k(&["Alt", "Enter"])), Some(((false, false, true), 0x0D)));
    assert_eq!(chord(&k(&["Shift", "F10"])), Some(((false, true, false), 0x79)));
    assert_eq!(chord(&k(&["Ctrl", "Enter"])), Some(((true, false, false), 0x0D)));
    assert_eq!(chord(&k(&["Enter"])), None, "a plain Enter is the lit row's");
    assert_eq!(chord(&k(&["Ctrl", "Ctrl", "X"])), None);
    assert_eq!(chord(&k(&["Ctrl", "PgUp"])), None);
    assert_eq!(chord(&[]), None);
    let (mut p, picked, ..) = panel();
    let mut cx = Cx::default();
    assert!(p.key_with(0x43, (true, true, false), &mut cx), "Ctrl+Shift+C");
    cx.run_for_test();
    assert_eq!(*picked.borrow(), vec![Do::Ours(Act::CopyPath)]);
    let mut cx = Cx::default();
    assert!(p.key_with(0x0D, (false, false, true), &mut cx), "Alt+Enter");
    cx.run_for_test();
    assert_eq!(picked.borrow().last(), Some(&Do::Shell(3)), "Properties");
    // Shift+F10 opens the whole list; a chord nobody has is not taken
    let (mut p, ..) = panel();
    let mut cx = Cx::default();
    assert!(p.key_with(0x79, (false, true, false), &mut cx) && p.st.borrow().more && !cx.close);
    assert!(!p.key_with(0x5A, (true, false, false), &mut cx));
}

#[test]
fn f2_renames_and_delete_deletes_from_the_tiles_when_the_menu_has_them() {
    let mut m = menu_with(text_rows(), full_rows(), 5);
    m.quick[0].d = crate::filemenu::CUT;
    m.quick[1].d = crate::filemenu::COPY;
    m.quick[2].act = Do::Ours(Act::Rename);
    let got = Rc::new(RefCell::new(Vec::new()));
    let g = Rc::clone(&got);
    let hooks = Hooks { pick: Box::new(move |d| g.borrow_mut().push(d.clone())), fill: Box::new(|_| {}) };
    let mut p = FileMenu::new(m, env(), hooks, Rc::new(RefCell::new(Vec::new())));
    let mut cx = Cx::default();
    assert!(p.key_with(0x58, (true, false, false), &mut cx)); // Ctrl+X -> Cut tile
    cx.run_for_test();
    let mut cx = Cx::default();
    assert!(p.key_with(0x43, (true, false, false), &mut cx)); // Ctrl+C -> Copy tile
    cx.run_for_test();
    let mut cx = Cx::default();
    assert!(p.key(0x71, &mut cx));
    cx.run_for_test();
    let mut cx = Cx::default();
    p.key(0x2E, &mut cx); // Delete: the danger tile
    cx.run_for_test();
    assert_eq!(*got.borrow(), vec![Do::Shell(1), Do::Shell(2), Do::Ours(Act::Rename), Do::Shell(5)]);
}

/// A frame at `now` with the pointer on `hover`, as the host makes one.
fn frame<'a>(mo: &'a mut super::super::panel::Motion, now: u64, hover: Option<i32>) -> Frame<'a> {
    Frame { now, age: now, leaving: 0, hover, press: None, size: (300.0, 400.0), opacity: 1.0, mo }
}

#[test]
fn hover_opens_a_submenu_after_170_ms_and_another_row_closes_it_after_220() {
    let (p, ..) = panel();
    let mut mo = super::super::panel::Motion::default();
    // the pointer comes to Open with at t = 1000: lit at once, the submenu not yet
    p.sync(&mut frame(&mut mo, 1000, Some(ROW + 2)));
    assert_eq!(p.st.borrow().foc, Some(2));
    assert!(p.st.borrow().sub.is_none());
    assert_eq!(mo.due, Some(1170), "a frame is asked for when it is due");
    p.sync(&mut frame(&mut mo, 1169, Some(ROW + 2)));
    assert!(p.st.borrow().sub.is_none());
    p.sync(&mut frame(&mut mo, 1170, Some(ROW + 2)));
    assert_eq!(p.st.borrow().sub, Some(Open { parent: 2, f: None }));
    // the pointer goes into the submenu: it stays, its item is lit
    p.sync(&mut frame(&mut mo, 1300, Some(SUB + 1)));
    assert_eq!(p.st.borrow().sub, Some(Open { parent: 2, f: Some(1) }));
    // and on to Copy as path: the submenu goes 220 ms later
    p.sync(&mut frame(&mut mo, 2000, Some(ROW + 4)));
    assert!(p.st.borrow().sub.is_some() && p.st.borrow().foc == Some(4));
    p.sync(&mut frame(&mut mo, 2219, Some(ROW + 4)));
    assert!(p.st.borrow().sub.is_some());
    p.sync(&mut frame(&mut mo, 2220, Some(ROW + 4)));
    assert!(p.st.borrow().sub.is_none());
    // a tile shows its hint in the header and lights no row
    p.sync(&mut frame(&mut mo, 3000, Some(QUICK + 1)));
    assert_eq!((p.st.borrow().tile, p.st.borrow().foc), (Some(1), None));
    // the pointer passing over a row and away again before 170 ms opens nothing
    p.sync(&mut frame(&mut mo, 4000, Some(ROW + 2)));
    p.sync(&mut frame(&mut mo, 4100, Some(ROW + 4)));
    p.sync(&mut frame(&mut mo, 4300, Some(ROW + 4)));
    assert!(p.st.borrow().sub.is_none());
}

#[test]
fn the_whole_lists_rows_and_a_third_level_never_reach_the_panel_as_a_submenu_of_a_submenu() {
    // a submenu's own rows are drawn without an arrow of their own: the panel only ever opens one level
    let (p, ..) = panel();
    p.open_sub(2, false);
    let list = p.list(false, 2).unwrap();
    assert!(list.iter().all(|r| r.sub.is_none()));
    let (c, g) = (p.card(false), p.geo(false));
    // a row of the menu answers while the submenu is open
    assert_eq!(p.hit(c.x + 40.0, c.y + g.list_y + g.rows[4].0 + 10.0), Some(ROW + 4));
}

#[test]
fn dropping_after_picking_an_item_does_not_cancel_the_session_before_the_action_runs() {
    // Mirrors `Anim::Off`, where `host::close()` drops `FileMenu` synchronously before `cx.then` runs.
    let (mut p, picked, ..) = panel();
    let mut cx = Cx::default();
    p.click(ROW + 9, Button::Left, &mut cx); // Properties -> Do::Shell(3)
    drop(p);
    assert!(picked.borrow().is_empty(), "Drop after a pick must not send Do::Nothing / Act::Done");
    cx.run_for_test();
    assert_eq!(*picked.borrow(), vec![Do::Shell(3)]);

    // Dismissing without choosing an action still notifies rust-explorer to release the session.
    let (p, picked, ..) = panel();
    drop(p);
    assert_eq!(*picked.borrow(), vec![Do::Nothing]);
}
