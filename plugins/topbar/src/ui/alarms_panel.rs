//! topbar: the alarms panel (the design's `Alarms.dc.html` flyout): the tabs Alarms, Timers and Stopwatch with their counts,
//! the settings page, an alarm's and a timer's editor in place, and a note at the bottom with Undo after a delete. It opens from
//! the alarms pill on the bar and from the button in the notification centre's header, at the screen's end like the calendar.
//!
//! The panel holds only what the screen shows (the tab, what is open, what is typed); the alarms themselves are the bar's
//! (`alarms_live`), changed in place and kept on every click. Each frame lays the page out into a list of shapes and the
//! items the pointer can hit; `draw` paints that list.
use super::anim::{EASE, SNAP, SPRING};
use super::gfx::{Align, Canvas, Font, Gfx, Rect, Rgba};
use super::panel::{Along, Button, Content, Cx, Entry, Frame, Id, Look, Mods, Origin, Place, Pose, Shadow};
use crate::alarms::{self as al, Sound, Store};
use crate::alarms_live as live;
use winrust_common::style::Side;
use winrust_ui::widgets::look;

pub(crate) const W: f32 = 416.0;
const PAD: f32 = 12.0;
const IW: f32 = W - 2.0 * PAD;
const HEAD: f32 = 52.0;
const SET_HEAD: f32 = 54.0;

const T1: Rgba = Rgba::hex(0xeceef4);
const T2: Rgba = Rgba::hex(0xa3a9b8);
const T3: Rgba = Rgba::hex(0x8a90a2);
const T4: Rgba = Rgba::hex(0x6f7486);
const DANGER: Rgba = Rgba::pair(0xff8a8f, 0xc8333a);
const ORANGE: Rgba = Rgba::pair(0xffa348, 0xffa348);
const GREEN: Rgba = Rgba::pair(0x5fd68a, 0x5fd68a);

const F_BODY: Font = Font::new(13.0, 400);
const F_MED: Font = Font::new(13.0, 500);
const F_SM: Font = Font::new(12.0, 400);
const F_LB: Font = Font::new(12.0, 500);
const F_TIME: Font = Font::new(30.0, 600).tracking(-0.01).tabular();
const F_AP: Font = Font::new(12.0, 600);
const F_SN: Font = Font::new(36.0, 600).tracking(-0.01).tabular();
const F_DAY: Font = Font::new(12.5, 600);
const F_CHIP: Font = Font::new(12.5, 500);
const F_CHIP_NUM: Font = Font::new(12.5, 500).tabular();
const F_TM: Font = Font::new(24.0, 600).tracking(-0.01).tabular();
const F_SW: Font = Font::new(56.0, 600).tracking(-0.02).tabular();
const F_SW_CS: Font = Font::new(30.0, 600).tabular();
const F_TITLE: Font = Font::new(15.0, 600);
const F_TBN: Font = Font::new(11.0, 600).tabular();
const F_NUM: Font = Font::new(13.0, 400).tabular();
const F_NUM_MED: Font = Font::new(13.0, 500).tabular();
const F_SM_NUM: Font = Font::new(12.0, 400).tabular();

const I_BELL: &str = super::icons::ALARM;
const I_GLASS: &str = super::icons::TIMER;
const I_SLIDERS: &str = "M4 7h10M18 7h2M4 17h2M10 17h10M14 5v4M6 15v4";
const I_BACK: &str = "M15 6l-6 6 6 6";
const I_CHEV: &str = "M6 9l6 6 6-6";
const I_UP: &str = "M6 15l6-6 6 6";
const I_PLUS: &str = "M12 5v14M5 12h14";
const I_TRASH: &str = "M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3";
const I_SPEAKER: &str = "M4 9v6h4l5 4V5L8 9zM16 9a4 4 0 0 1 0 6";
const I_RESTART: &str = "M4 12a8 8 0 1 0 3-6.2M4 4v4h4";
const I_FLAG: &str = "M5 21V4h11l-2 4 2 4H5";
const I_PLAY: &str = "M8 5v14l11-7z";
const I_PAUSE: &str = "M9 5v14M15 5v14";
const I_CHECK: &str = "M5 12l5 5 9-10";
const I_INFO: &str = "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 8h.01M11 12h1v5h1";

// what the pointer can hit
const TAB: i32 = 1; // ..3
const SET: i32 = 4;
const BACK: i32 = 5;
const ADD: i32 = 6;
const QUICK: i32 = 7;
const QUICK_GO: i32 = 8;
const SW_LAP: i32 = 9;
const SW_GO: i32 = 10;
const SW_RESET: i32 = 11;
const UNDO: i32 = 12;
const S_FMT: i32 = 20; // ..21
const S_TF: i32 = 22; // ..23
const S_WK: i32 = 24; // ..25
const S_SND: i32 = 30; // ..35
const S_VOL: i32 = 36;
const S_FADE: i32 = 37;
const S_SNZ: i32 = 40; // ..43
const S_BAR: i32 = 44;
const S_DND: i32 = 45;
const PRESET: i32 = 50; // ..59
/// An alarm's items: `ALARM + index * 100 + one of the `A_` offsets.
const ALARM: i32 = 1000;
const A_OPEN: i32 = 0;
const A_SWITCH: i32 = 1;
const A_H_UP: i32 = 2;
const A_H_DN: i32 = 3;
const A_M_UP: i32 = 4;
const A_M_DN: i32 = 5;
const A_H: i32 = 6;
const A_M: i32 = 7;
const A_AMPM: i32 = 8; // ..9
const A_DAY: i32 = 10; // ..16
const A_PRESET: i32 = 17; // ..20
const A_LABEL: i32 = 21;
const A_SND: i32 = 22; // ..27
const A_VOL: i32 = 28;
const A_FADE: i32 = 29;
const A_SNZ: i32 = 30; // ..33
const A_DEL: i32 = 34;
const A_DONE: i32 = 35;
/// A timer's items: `TIMER + index * 100 + one of the `T_` offsets.
const TIMER: i32 = 50_000;
const T_OPEN: i32 = 0;
const T_PLUS: i32 = 1;
const T_TOGGLE: i32 = 2;
const T_LABEL: i32 = 3;
const T_SND: i32 = 4; // ..9
const T_VOL: i32 = 10;
const T_RESTART: i32 = 11;
const T_DEL: i32 = 12;

const SNOOZES: [u8; 4] = [0, 5, 10, 15];
const PRESETS: [i64; 10] = [30, 60, 180, 300, 600, 900, 1500, 1800, 2700, 3600];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    Alarms,
    Timers,
    Stopwatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Quick,
    Alarm(u32),
    Timer(u32),
}

/// One shape of the page.
enum N {
    Fill(Rect, f32, Rgba),
    Ring(Rect, f32, f32, Rgba),
    Line(Rect, Rgba),
    Text(Rect, String, Font, Rgba, Align),
    Fit(Rect, String, Font, Rgba, Align),
    Wrap(Rect, String, Font, Rgba, f32),
    Icon(&'static str, (f32, f32), f32, f32, Rgba, f32),
    /// The chevron of an alarm's row, turned over while its editor is open.
    Chev(i32, (f32, f32), bool),
    Glyph(&'static str, (f32, f32), f32, Rgba),
    /// A plate that lights under the pointer (`bg` → `hot`), pressed a little.
    Plate(i32, Rect, f32, Rgba, Rgba),
    /// Text that turns `hot` under the pointer.
    HotText(i32, Rect, String, Font, Rgba, Rgba, Align),
    /// A switch (`.tsw`) at its top left corner.
    Switch(i32, (f32, f32), bool),
    /// A segmented control (`.sg`): its key, box, labels with counts, the chosen one, the items' height, upright.
    Seg(i32, Rect, Vec<(String, String)>, usize, f32, bool),
    Slider(Rect, u8),
    /// A progress ring: its centre, how much is left, its colour.
    Progress((f32, f32), f32, Rgba),
    /// The equaliser bars of a sound that plays (`.eq`): box, colour, bars, bar width.
    Eq(Rect, Rgba, usize, f32),
    Caret(f32, f32, f32),
}

/// The page laid out: what to paint in the head and in the scrolled body, and what can be hit where.
#[derive(Default)]
struct Page {
    head: Vec<N>,
    body: Vec<N>,
    over: Vec<N>,
    hits: Vec<(i32, Rect, u8)>,
    /// The body's box on the panel, and how tall its content is.
    view: Rect,
    content: f32,
}

const L_HEAD: u8 = 0;
const L_BODY: u8 = 1;
const L_OVER: u8 = 2;

struct B<'g> {
    g: &'g mut Gfx,
    n: Vec<N>,
    hits: Vec<(i32, Rect)>,
}

impl B<'_> {
    fn w(&mut self, s: &str, f: Font) -> f32 {
        self.g.measure(s, f).ceil()
    }
    fn push(&mut self, n: N) {
        self.n.push(n);
    }
    fn hit(&mut self, id: i32, r: Rect) {
        self.hits.push((id, r));
    }
    fn fill(&mut self, r: Rect, rad: f32, c: Rgba) {
        self.push(N::Fill(r, rad, c));
    }
    fn text(&mut self, s: impl Into<String>, r: Rect, f: Font, c: Rgba, a: Align) {
        self.push(N::Text(r, s.into(), f, c, a));
    }
    fn fit(&mut self, s: impl Into<String>, r: Rect, f: Font, c: Rgba) {
        self.push(N::Fit(r, s.into(), f, c, Align::Start));
    }
    fn icon(&mut self, d: &'static str, at: (f32, f32), size: f32, sw: f32, c: Rgba) {
        self.push(N::Icon(d, at, size, sw, c, 0.0));
    }
    fn plate(&mut self, id: i32, r: Rect, rad: f32, bg: Rgba, hot: Rgba) {
        self.push(N::Plate(id, r, rad, bg, hot));
        self.hit(id, r);
    }

    /// `.sg` with `labels`, `cur` chosen, `item_h` high (34 with its padding for the small ones): its height.
    fn seg(&mut self, base: i32, r: Rect, labels: Vec<(String, String)>, cur: usize, item_h: f32, upright: bool) -> f32 {
        let n = labels.len().max(1) as f32;
        let h = if upright { 6.0 + item_h * n + 2.0 * (n - 1.0) } else { item_h + 6.0 };
        let r = Rect::new(r.x, r.y, r.w, h);
        for i in 0..labels.len() {
            let ir = seg_item(r, labels.len(), i, item_h, upright);
            self.hit(base + i as i32, ir);
        }
        self.push(N::Seg(base, r, labels, cur, item_h, upright));
        h
    }

    fn switch(&mut self, id: i32, x: f32, y: f32, on: bool) {
        self.push(N::Switch(id, (x, y), on));
    }

    /// The chips of the sounds (`.chips` of `.chp`), wrapping in `w`: the height they take.
    fn sounds(&mut self, base: i32, x: f32, y: f32, w: f32, cur: Sound, playing: Option<Sound>) -> f32 {
        let items: Vec<(String, bool, bool)> = Sound::ALL.iter().map(|&s| (s.name().to_string(), s == cur, playing == Some(s))).collect();
        self.chips(base, x, y, w, &items, F_CHIP)
    }

    fn chips(&mut self, base: i32, x: f32, y: f32, w: f32, items: &[(String, bool, bool)], font: Font) -> f32 {
        let (mut cx, mut cy) = (x, y);
        for (i, (label, on, eq)) in items.iter().enumerate() {
            let tw = self.w(label, font);
            let cw = 24.0 + tw + if *eq { 18.0 } else { 0.0 };
            if cx > x && cx + cw > x + w {
                cx = x;
                cy += 36.0;
            }
            let r = Rect::new(cx, cy, cw, 30.0);
            let id = base + i as i32;
            let a = look::accent();
            if *on {
                self.plate(id, r, 15.0, a.alpha(0.26), a.alpha(0.32));
                self.push(N::Ring(r.inset(0.5), 14.5, 1.0, a.alpha(0.5)));
            } else {
                self.plate(id, r, 15.0, Rgba::white(0.07), Rgba::white(0.13));
            }
            let ink = if *on { a.accent_text() } else { T1 };
            let mut tx = r.x + 12.0;
            if *eq {
                self.push(N::Eq(Rect::new(tx, r.cy() - 6.0, 12.0, 12.0), ink, 3, 2.0));
                tx += 18.0;
            }
            self.text(label.clone(), Rect::new(tx, r.y, tw + 4.0, r.h), font, ink, Align::Start);
            cx += cw + 6.0;
        }
        cy + 30.0 - y
    }

    /// The volume row: the speaker, the track, the percent. 17 high.
    fn volume(&mut self, id: i32, x: f32, y: f32, w: f32, v: u8) {
        self.icon(I_SPEAKER, (x + 8.5, y + 8.5), 17.0, 1.9, T3);
        let track = Rect::new(x + 17.0 + 10.0, y + 8.5 - 2.0, w - 17.0 - 10.0 - 10.0 - 34.0, 4.0);
        self.push(N::Slider(track, v));
        self.hit(id, Rect::new(track.x - 8.0, track.y - 10.0, track.w + 16.0, 24.0));
        self.text(format!("{v}%"), Rect::new(x + w - 34.0, y, 34.0, 17.0), F_SM_NUM, T3, Align::End);
    }

    /// `.tb2`: a 34 high button with an optional icon; its width.
    fn tb2(&mut self, id: i32, x: f32, y: f32, h: f32, icon: Option<&'static str>, label: &str, ink: Rgba, primary: bool, w: Option<f32>) -> f32 {
        let tw = self.w(label, F_MED);
        let inner = tw + icon.map_or(0.0, |_| 15.0 + 7.0);
        let bw = w.unwrap_or(inner + 24.0);
        let r = Rect::new(x, y, bw, h);
        let a = look::accent();
        if primary {
            self.plate(id, r, 12.0, a.accent_fill(), a.accent_fill().mix(Rgba::pure_white(1.0), 0.08));
        } else {
            self.plate(id, r, 12.0, Rgba::white(0.07), Rgba::white(0.13));
        }
        let mut tx = r.cx() - inner / 2.0;
        if let Some(d) = icon {
            self.icon(d, (tx + 7.5, r.cy()), 15.0, 2.0, ink);
            tx += 22.0;
        }
        self.text(label.to_string(), Rect::new(tx, r.y, tw + 4.0, r.h), F_MED, ink, Align::Start);
        bw
    }

    /// `.fld`: a 40 high text field (its text or the placeholder, the caret when it has the keys).
    fn field(&mut self, id: i32, r: Rect, icon: Option<&'static str>, text: &str, ph: &str, focus: bool) {
        self.plate(id, r, 12.0, Rgba::white(0.06), Rgba::white(0.06));
        if focus {
            self.push(N::Ring(r.inset(0.75), 11.25, 1.5, look::accent()));
        } else {
            self.push(N::Ring(r.inset(0.5), 11.5, 1.0, Rgba::white(0.06)));
        }
        let mut x = r.x + 12.0;
        if let Some(d) = icon {
            self.icon(d, (x + 8.0, r.cy()), 16.0, 1.9, T3);
            x += 16.0 + 8.0;
        }
        let tr = Rect::new(x, r.y, r.x + r.w - 12.0 - x, r.h);
        if text.is_empty() {
            self.fit(ph.to_string(), tr, F_BODY, T4);
        } else {
            self.fit(text.to_string(), tr, F_BODY, T1);
        }
        if focus {
            let cx = (x + self.w(text, F_BODY)).min(tr.x + tr.w);
            self.push(N::Caret(cx + 0.5, r.cy() - 8.0, 16.0));
        }
    }

    /// `.lb`: a small grey title, 16 above and 8 below; the new top.
    fn lb(&mut self, s: &str, x: f32, y: f32) -> f32 {
        self.text(s.to_string(), Rect::new(x + 2.0, y + 16.0, IW - 30.0, 15.0), F_LB, T3, Align::Start);
        y + 16.0 + 15.0 + 8.0
    }
}

fn seg_item(r: Rect, n: usize, i: usize, item_h: f32, upright: bool) -> Rect {
    let nf = n.max(1) as f32;
    if upright {
        Rect::new(r.x + 3.0, r.y + 3.0 + i as f32 * (item_h + 2.0), r.w - 6.0, item_h)
    } else {
        let w = (r.w - 6.0 - 2.0 * (nf - 1.0)) / nf;
        Rect::new(r.x + 3.0 + i as f32 * (w + 2.0), r.y + 3.0, w, item_h)
    }
}

/// An alarm's time as the panel writes it: «07:30» or «7:30» with «AM»/«PM» beside it.
pub(crate) fn clock_text(h: u8, m: u8, h12: bool) -> (String, &'static str) {
    if h12 {
        (format!("{}:{m:02}", if h % 12 == 0 { 12 } else { h % 12 }), if h < 12 { "AM" } else { "PM" })
    } else {
        (format!("{h:02}:{m:02}"), "")
    }
}

/// The same on one line («7:30 AM»).
pub(crate) fn clock_line(h: u8, m: u8, h12: bool) -> String {
    match clock_text(h, m, h12) {
        (t, "") => t,
        (t, ap) => format!("{t} {ap}"),
    }
}

/// The hour stepper: a 12-hour clock keeps to its half of the day.
pub(crate) fn step_hour(h: u8, d: i32, h12: bool) -> u8 {
    let h = i32::from(h);
    (if h12 { (h % 12 + d).rem_euclid(12) + if h >= 12 { 12 } else { 0 } } else { (h + d).rem_euclid(24) }) as u8
}

/// The weekdays in the order the week starts, Monday = 0.
fn week(sun_first: bool) -> [usize; 7] {
    if sun_first { [6, 0, 1, 2, 3, 4, 5] } else { [0, 1, 2, 3, 4, 5, 6] }
}

fn day_letter(i: usize) -> &'static str {
    t!(["П", "В", "С", "Ч", "П", "С", "В"], ["M", "T", "W", "T", "F", "S", "S"], ja: ["月", "火", "水", "木", "金", "土", "日"], pt: ["S", "T", "Q", "Q", "S", "S", "D"], zh: ["一", "二", "三", "四", "五", "六", "日"])[i]
}

fn day_short(i: usize) -> &'static str {
    t!(
        ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"],
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
        ja: ["月", "火", "水", "木", "金", "土", "日"],
        pt: ["Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom"],
        zh: ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
    )[i]
}

fn min_word() -> &'static str {
    t!("мин", "min", ja: "分", pt: "min", zh: "分钟")
}

fn alarm_word() -> &'static str {
    t!("Будильник", "Alarm", ja: "アラーム", pt: "Alarme", zh: "闹钟")
}

fn timer_word() -> &'static str {
    t!("Таймер", "Timer", ja: "タイマー", pt: "Timer", zh: "计时器")
}

fn done_word() -> &'static str {
    t!("Готово", "Done", ja: "完了", pt: "Pronto", zh: "完成")
}

/// What repeats: «Every day», «Weekdays», «Mon, Wed», «Once · today».
fn repeat_text(a: &al::Alarm, now: i64, sun_first: bool) -> String {
    match a.days {
        al::DAILY => t!("Каждый день", "Every day", ja: "毎日", pt: "Todos os dias", zh: "每天").into(),
        al::WEEKDAYS => t!("По будням", "Weekdays", ja: "平日", pt: "Dias úteis", zh: "工作日").into(),
        al::WEEKEND => t!("По выходным", "Weekends", ja: "週末", pt: "Fins de semana", zh: "周末").into(),
        al::ONCE => {
            let l = live::tz().to_local(now).rem_euclid(86_400);
            let today = i64::from(a.h) * 3600 + i64::from(a.m) * 60 > l;
            let when = if today { t!("сегодня", "today", ja: "今日", pt: "hoje", zh: "今天") } else { t!("завтра", "tomorrow", ja: "明日", pt: "amanhã", zh: "明天") };
            format!("{} · {when}", t!("Один раз", "Once", ja: "1 回", pt: "Uma vez", zh: "一次"))
        }
        d => week(sun_first).iter().filter(|&&i| d & (1 << i) != 0).map(|&i| day_short(i)).collect::<Vec<_>>().join(", "),
    }
}

/// The stopwatch's time: «03:05» and «.30» (hundredths), hours in front once there are some.
fn sw_text(ms: i64) -> (String, String) {
    let ms = ms.max(0);
    let (cs, sec) = ((ms / 10) % 100, ms / 1000);
    let (m, h) = (sec / 60, sec / 3600);
    let main = if h > 0 { format!("{h}:{:02}:{:02}", m % 60, sec % 60) } else { format!("{:02}:{:02}", m, sec % 60) };
    (main, format!(".{cs:02}"))
}

pub struct AlarmsPanel {
    side: Side,
    room: f32,
    tab: Tab,
    settings: bool,
    /// The alarm and the timer whose editor is open.
    exp: Option<u32>,
    texp: Option<u32>,
    field: Option<Field>,
    quick: String,
    scroll: f32,
    /// A note at the bottom (`snack`): its text, whether it offers Undo, until when (UTC ms).
    snack: Option<(String, bool, i64)>,
    /// A sound being tried, until when.
    prev: Option<(Sound, i64)>,
    /// The slider held: its item and the box of its track.
    held: Option<(i32, Rect)>,
    page: Page,
    size: (f32, f32),
}

impl AlarmsPanel {
    #[must_use]
    pub fn new(side: Side, room: f32) -> Self {
        Self { side, room, tab: Tab::Alarms, settings: false, exp: None, texp: None, field: None, quick: String::new(), scroll: 0.0, snack: None, prev: None, held: None, page: Page::default(), size: (W, 200.0) }
    }

    /// A state of the design (`--render-panel alarms state=<name>`).
    #[must_use]
    pub fn in_state(mut self, state: &str) -> Self {
        match state {
            "editing" => self.exp = Some(1),
            "light-sleeper" => self.exp = Some(2),
            "timers" | "timers-last10" | "timers-none" => self.tab = Tab::Timers,
            "timers-editing" => {
                self.tab = Tab::Timers;
                self.texp = Some(4);
            }
            "stopwatch" | "stopwatch-laps" => self.tab = Tab::Stopwatch,
            "settings" => self.settings = true,
            "deleted" => self.snack = Some((t!("Будильник удалён", "Alarm deleted", ja: "アラームを削除しました", pt: "Alarme excluído", zh: "闹钟已删除").into(), true, i64::MAX)),
            "typing" => {
                self.tab = Tab::Timers;
                self.field = Some(Field::Quick);
                self.quick = "7 min".into();
            }
            _ => {}
        }
        self
    }

    fn say(&mut self, text: String, undo: bool) {
        self.snack = Some((text, undo, live::now() + if undo { 5000 } else { 2400 }));
    }

    fn lay_out(&mut self, g: &mut Gfx) -> (f32, f32) {
        let now = live::now();
        if self.snack.as_ref().is_some_and(|s| s.2 <= now) {
            self.snack = None;
        }
        if self.prev.is_some_and(|p| p.1 <= now) {
            self.prev = None;
        }
        let st = live::with(|s| s.clone());
        let mut head = B { g, n: Vec::new(), hits: Vec::new() };
        let (head_h, max_body) = if self.settings { (self.head_settings(&mut head), 560.0) } else { (self.head_main(&mut head, &st, now), 540.0) };
        let (hn, hh) = (head.n, head.hits);
        let g = head.g;
        let mut body = B { g, n: Vec::new(), hits: Vec::new() };
        let top = if self.settings { 4.0 } else { 8.0 };
        let content = if self.settings {
            self.body_settings(&mut body, &st, top)
        } else {
            match self.tab {
                Tab::Alarms => self.body_alarms(&mut body, &st, now, top),
                Tab::Timers => self.body_timers(&mut body, &st, now, top),
                Tab::Stopwatch => self.body_stopwatch(&mut body, &st, now, top),
            }
        } + 12.0 + if self.snack.is_some() { 50.0 } else { 0.0 }; // room under the list for the note, which stands over it
        let view_h = content.min(max_body).min((self.room - head_h).max(120.0));
        self.scroll = self.scroll.clamp(0.0, (content - view_h).max(0.0));
        let (bn, bh) = (body.n, body.hits);
        let g = body.g;
        let h = head_h + view_h;
        let mut over = B { g, n: Vec::new(), hits: Vec::new() };
        self.snack_lay(&mut over, h);
        let mut hits: Vec<(i32, Rect, u8)> = hh.into_iter().map(|(i, r)| (i, r, L_HEAD)).collect();
        hits.extend(bh.into_iter().map(|(i, r)| (i, r, L_BODY)));
        hits.extend(over.hits.into_iter().map(|(i, r)| (i, r, L_OVER)));
        self.page = Page { head: hn, body: bn, over: over.n, hits, view: Rect::new(0.0, head_h, W, view_h), content };
        (W, h.round())
    }

    fn head_main(&self, b: &mut B<'_>, st: &Store, _now: i64) -> f32 {
        let counts = [st.alarms.iter().filter(|a| a.on).count(), st.timers.iter().filter(|t| t.run).count(), usize::from(st.sw.run)];
        let names = [
            t!("Будильники", "Alarms", ja: "アラーム", pt: "Alarmes", zh: "闹钟"),
            t!("Таймеры", "Timers", ja: "タイマー", pt: "Timers", zh: "计时器"),
            t!("Секундомер", "Stopwatch", ja: "ストップウォッチ", pt: "Cronômetro", zh: "秒表"),
        ];
        let labels = names.iter().zip(counts).map(|(n, c)| (n.to_string(), if c > 0 { c.to_string() } else { String::new() })).collect();
        let cur = match self.tab {
            Tab::Alarms => 0,
            Tab::Timers => 1,
            Tab::Stopwatch => 2,
        };
        b.seg(TAB, Rect::new(PAD, PAD, IW - 36.0 - 8.0, 36.0), labels, cur, 30.0, false);
        let r = Rect::new(W - PAD - 36.0, PAD, 36.0, 36.0);
        b.plate(SET, r, 11.0, Rgba::white(0.06), Rgba::white(0.12));
        b.icon(I_SLIDERS, (r.cx(), r.cy()), 17.0, 1.9, T2);
        HEAD
    }

    fn head_settings(&self, b: &mut B<'_>) -> f32 {
        let r = Rect::new(PAD, PAD, 36.0, 36.0);
        b.plate(BACK, r, 11.0, Rgba::white(0.06), Rgba::white(0.12));
        b.icon(I_BACK, (r.cx(), r.cy()), 17.0, 2.0, T2);
        b.text(t!("Формат и звук", "Format and sound", ja: "表示とサウンド", pt: "Formato e som", zh: "格式和声音"), Rect::new(PAD + 36.0 + 8.0, PAD, 300.0, 36.0), F_TITLE, T1, Align::Start);
        SET_HEAD
    }

    fn body_alarms(&self, b: &mut B<'_>, st: &Store, now: i64, mut y: f32) -> f32 {
        let tz = live::tz();
        let a = look::accent();
        // the next alarm
        let next = st.alarms.iter().filter(|x| x.on).map(|x| (al::next_utc(x, now, tz), x)).min_by_key(|x| x.0);
        let r = Rect::new(PAD, y, IW, 44.0);
        let (bg, ink, d, text) = match next {
            Some((at, x)) => (a.alpha(0.14), a.accent_text(), I_BELL, format!("{} · {}", if x.label.is_empty() { alarm_word() } else { &x.label }, al::until(at - now))),
            None => (
                Rgba::white(0.05),
                T3,
                I_BELL,
                if st.alarms.is_empty() { t!("Будильников пока нет", "No alarms yet", ja: "アラームはまだありません", pt: "Nenhum alarme ainda", zh: "还没有闹钟") } else { t!("Все будильники выключены", "All alarms are off", ja: "すべてのアラームがオフです", pt: "Todos os alarmes estão desligados", zh: "所有闹钟均已关闭") }.to_string(),
            ),
        };
        b.fill(r, 14.0, bg);
        b.icon(d, (r.x + 12.0 + 8.5, r.cy()), 17.0, 1.9, ink);
        b.fit(text, Rect::new(r.x + 12.0 + 17.0 + 10.0, r.y, r.w - 51.0, r.h), F_MED, ink);
        y += 44.0 + 8.0;
        for (i, x) in st.alarms.iter().enumerate() {
            y = self.alarm_card(b, st, x, i, now, y) + 8.0;
        }
        let r = Rect::new(PAD, y, IW, 46.0);
        b.plate(ADD, r, 16.0, Rgba::TRANSPARENT, Rgba::white(0.06));
        b.push(N::Ring(r.inset(0.75), 15.25, 1.5, Rgba::white(0.12)));
        let label = t!("Новый будильник", "New alarm", ja: "新しいアラーム", pt: "Novo alarme", zh: "新建闹钟");
        let tw = b.w(label, F_MED);
        let x0 = r.cx() - (16.0 + 8.0 + tw) / 2.0;
        b.icon(I_PLUS, (x0 + 8.0, r.cy()), 16.0, 2.2, T2);
        b.push(N::HotText(ADD, Rect::new(x0 + 24.0, r.y, tw + 4.0, r.h), label.into(), F_MED, T2, T1, Align::Start));
        y + 46.0
    }

    fn alarm_card(&self, b: &mut B<'_>, st: &Store, x: &al::Alarm, i: usize, now: i64, y0: f32) -> f32 {
        let base = ALARM + i as i32 * 100;
        let open = self.exp == Some(x.id);
        let h12 = st.prefs.h12;
        let tz = live::tz();
        let card_top = y0;
        let nodes_at = b.n.len();
        let k = if x.on { 1.0 } else { 0.5 };
        // the row
        let cy = y0 + 34.0;
        let (t, ap) = clock_text(x.h, x.m, h12);
        let tw = b.w(&t, F_TIME);
        let left = PAD + 14.0;
        b.text(t, Rect::new(left, cy - 20.0, tw + 6.0, 40.0), F_TIME, T1.fade(k), Align::Start);
        let mut col = left + tw;
        if !ap.is_empty() {
            let aw = b.w(ap, F_AP);
            b.text(ap, Rect::new(col + 4.0, cy - 2.0, aw + 4.0, 16.0), F_AP, T3.fade(k), Align::Start);
            col += 4.0 + aw;
        }
        col += 12.0;
        let sw_x = PAD + IW - 8.0 - 36.0;
        let chev_x = sw_x - 8.0 - 16.0;
        let lw = (chev_x - 12.0 - col).max(10.0);
        let nx = al::next_utc(x, now, tz);
        let mut sub = repeat_text(x, now, st.prefs.sun_first);
        if x.on && nx - now < 86_400_000 {
            sub = format!("{sub} · {}", al::until(nx - now));
        }
        b.fit(if x.label.is_empty() { alarm_word().to_string() } else { x.label.clone() }, Rect::new(col, cy - 16.5, lw, 16.0), F_MED, T1.fade(k));
        b.fit(sub, Rect::new(col, cy + 1.5, lw, 15.0), F_SM, T3.fade(k));
        b.push(N::Chev(base + A_OPEN, (chev_x + 8.0, cy), open));
        b.hit(base + A_OPEN, Rect::new(PAD, y0, sw_x - 4.0 - PAD, 68.0));
        b.switch(base + A_SWITCH, sw_x, cy - 10.0, x.on);
        b.hit(base + A_SWITCH, Rect::new(sw_x - 4.0, cy - 14.0, 44.0, 28.0));
        let mut y = y0 + 68.0;
        if open {
            b.push(N::Line(Rect::new(PAD, y, IW, 1.0), Rgba::white(0.08)));
            let (ex, ew) = (PAD + 14.0, IW - 28.0);
            y += 14.0;
            // the steppers
            let colon = b.w(":", F_TIME);
            let row_w = 72.0 + 10.0 + colon + 10.0 + 72.0 + if h12 { 10.0 + 4.0 + 56.0 } else { 0.0 };
            let mut sx = PAD + IW / 2.0 - row_w / 2.0;
            let (hh, mm) = (if h12 { (if x.h % 12 == 0 { 12 } else { x.h % 12 }).to_string() } else { format!("{:02}", x.h) }, format!("{:02}", x.m));
            for (num, up, dn, id) in [(hh, A_H_UP, A_H_DN, A_H), (mm, A_M_UP, A_M_DN, A_M)] {
                let ub = Rect::new(sx + 8.0, y, 56.0, 28.0);
                b.plate(base + up, ub, 9.0, Rgba::TRANSPARENT, Rgba::white(0.09));
                b.icon(I_UP, (ub.cx(), ub.cy()), 16.0, 2.2, T3);
                let nb = Rect::new(sx, y + 32.0, 72.0, 60.0);
                b.fill(nb, 14.0, Rgba::white(0.08));
                b.hit(base + id, nb);
                b.text(num, nb, F_SN, T1, Align::Center);
                let db = Rect::new(sx + 8.0, y + 96.0, 56.0, 28.0);
                b.plate(base + dn, db, 9.0, Rgba::TRANSPARENT, Rgba::white(0.09));
                b.icon(I_CHEV, (db.cx(), db.cy()), 16.0, 2.2, T3);
                sx += 72.0;
                if id == A_H {
                    b.text(":", Rect::new(sx + 10.0, y + 62.0 - 21.0, colon + 2.0, 40.0), F_TIME, T3, Align::Start);
                    sx += 10.0 + colon + 10.0;
                }
            }
            if h12 {
                let r = Rect::new(sx + 14.0, y + 62.0 - 38.0, 56.0, 76.0);
                b.seg(base + A_AMPM, r, vec![("AM".into(), String::new()), ("PM".into(), String::new())], usize::from(x.h >= 12), 34.0, true);
            }
            y += 124.0 + 2.0;
            let in_txt = if x.on {
                tf!("Сработает {}", "Rings {}", ja: "{}に鳴ります", pt: "Toca {}", zh: "{}响铃", al::until(nx - now))
            } else {
                tf!("Если включить, сработает {}", "Would ring {}", ja: "オンにすると{}に鳴ります", pt: "Tocaria {}", zh: "若开启，将在{}响铃", al::until(nx - now))
            };
            b.text(in_txt, Rect::new(ex, y, ew, 16.0), F_SM, T3, Align::Center);
            y += 16.0;
            // repeat
            y = b.lb(t!("Повтор", "Repeat", ja: "繰り返し", pt: "Repetir", zh: "重复"), ex, y);
            let dw = (ew - 6.0 * 4.0) / 7.0;
            let a = look::accent();
            for (k, &d) in week(st.prefs.sun_first).iter().enumerate() {
                let r = Rect::new(ex + k as f32 * (dw + 4.0), y, dw, 36.0);
                let on = x.days & (1 << d) != 0;
                let id = base + A_DAY + d as i32;
                if on {
                    b.plate(id, r, 18.0, a.accent_fill(), a.accent_fill());
                } else {
                    b.plate(id, r, 18.0, Rgba::white(0.07), Rgba::white(0.12));
                }
                b.text(day_letter(d), r, F_DAY, if on { Rgba::pure_white(1.0) } else { T2 }, Align::Center);
            }
            y += 36.0 + 8.0;
            let presets = [al::ONCE, al::WEEKDAYS, al::WEEKEND, al::DAILY];
            let names = [
                t!("Один раз", "Once", ja: "1 回", pt: "Uma vez", zh: "一次"),
                t!("Будни", "Weekdays", ja: "平日", pt: "Dias úteis", zh: "工作日"),
                t!("Выходные", "Weekend", ja: "週末", pt: "Fim de semana", zh: "周末"),
                t!("Каждый день", "Daily", ja: "毎日", pt: "Diário", zh: "每天"),
            ];
            let cur = presets.iter().position(|&p| p == x.days).unwrap_or(usize::MAX);
            y += b.seg(base + A_PRESET, Rect::new(ex, y, ew, 34.0), names.iter().map(|n| (n.to_string(), String::new())).collect(), cur, 28.0, false);
            // label
            y = b.lb(t!("Название", "Label", ja: "ラベル", pt: "Rótulo", zh: "标签"), ex, y);
            b.field(base + A_LABEL, Rect::new(ex, y, ew, 40.0), None, &x.label, t!("Например: Работа", "e.g. Work", ja: "例: 仕事", pt: "ex.: Trabalho", zh: "例如：工作"), self.field == Some(Field::Alarm(x.id)));
            y += 40.0;
            // sound
            y = b.lb(t!("Звук", "Sound", ja: "サウンド", pt: "Som", zh: "声音"), ex, y);
            y += b.sounds(base + A_SND, ex, y, ew, x.snd, self.prev.map(|p| p.0).filter(|_| self.playing_here(x.snd)));
            y += 10.0;
            b.volume(base + A_VOL, ex, y, ew, x.vol);
            y += 17.0 + 2.0;
            y = self.fade_row(b, base + A_FADE, ex - 6.0, y, ew + 12.0, x.fade);
            // snooze
            y = b.lb(t!("Отложить на", "Snooze for", ja: "スヌーズ", pt: "Adiar por", zh: "稍后提醒"), ex, y);
            let labels = SNOOZES.iter().map(|&s| (if s == 0 { t!("Выкл", "Off", ja: "オフ", pt: "Desl.", zh: "关").to_string() } else { format!("{s} {}", min_word()) }, String::new())).collect();
            let cur = SNOOZES.iter().position(|&s| s == x.snz).unwrap_or(usize::MAX);
            y += b.seg(base + A_SNZ, Rect::new(ex, y, ew, 34.0), labels, cur, 28.0, false);
            y += 14.0;
            b.tb2(base + A_DEL, ex, y, 34.0, Some(I_TRASH), t!("Удалить", "Delete", ja: "削除", pt: "Excluir", zh: "删除"), DANGER, false, None);
            let dw = b.w(done_word(), F_MED) + 24.0;
            b.tb2(base + A_DONE, ex + ew - dw, y, 34.0, None, done_word(), Rgba::pure_white(1.0), true, Some(dw));
            y += 34.0 + 14.0;
        }
        // the card goes under what was laid out for it
        let r = Rect::new(PAD, card_top, IW, y - card_top);
        let mut card = vec![N::Fill(r, 16.0, Rgba::white(if open { 0.075 } else { 0.05 }))];
        if open {
            card.push(N::Ring(r.inset(0.5), 15.5, 1.0, Rgba::white(0.08)));
        }
        for (k, n) in card.into_iter().enumerate() {
            b.n.insert(nodes_at + k, n);
        }
        y
    }

    /// Whether a sound being tried shows its bars on the chip `snd` (the one picked last).
    fn playing_here(&self, snd: Sound) -> bool {
        self.prev.is_some_and(|p| p.0 == snd)
    }

    /// `.rw` with «Gradual volume» and its switch: the new top.
    fn fade_row(&self, b: &mut B<'_>, id: i32, x: f32, y: f32, w: f32, on: bool) -> f32 {
        let r = Rect::new(x, y, w, 44.0);
        b.plate(id, r, 12.0, Rgba::TRANSPARENT, Rgba::white(0.05));
        b.text(t!("Нарастающая громкость", "Gradual volume", ja: "徐々に大きく", pt: "Volume gradual", zh: "音量渐强"), Rect::new(x + 6.0, y, w - 60.0, 44.0), F_BODY, T1, Align::Start);
        b.switch(id, x + w - 6.0 - 36.0, r.cy() - 10.0, on);
        y + 44.0
    }

    fn body_timers(&self, b: &mut B<'_>, st: &Store, now: i64, mut y: f32) -> f32 {
        let go = t!("Старт", "Start", ja: "開始", pt: "Iniciar", zh: "开始");
        let gw = b.w(go, F_MED) + 32.0;
        b.field(
            QUICK,
            Rect::new(PAD, y, IW - 8.0 - gw, 40.0),
            Some(I_GLASS),
            &self.quick,
            t!("25 мин · 1ч 30 · 90с · 1:30", "25 min · 1h 30 · 90s · 1:30", ja: "25分 · 1時間30 · 90秒 · 1:30", pt: "25 min · 1h 30 · 90s · 1:30", zh: "25分钟 · 1小时30 · 90秒 · 1:30"),
            self.field == Some(Field::Quick),
        );
        b.tb2(QUICK_GO, PAD + IW - gw, y, 40.0, None, go, Rgba::pure_white(1.0), true, Some(gw));
        y += 40.0 + 10.0;
        let labels: Vec<(String, bool, bool)> = PRESETS.iter().map(|&s| (preset_label(s), false, false)).collect();
        y += b.chips(PRESET, PAD, y, IW, &labels, F_CHIP_NUM);
        y += 12.0;
        for (i, t) in st.timers.iter().enumerate() {
            y = self.timer_card(b, st, t, i, now, y) + 8.0;
        }
        if st.timers.is_empty() {
            y += 26.0;
            b.push(N::Icon(I_GLASS, (W / 2.0, y + 15.0), 30.0, 1.6, T3, 0.0));
            y += 30.0 + 8.0;
            b.text(t!("Таймеров нет", "No timers", ja: "タイマーはありません", pt: "Nenhum timer", zh: "没有计时器"), Rect::new(PAD, y, IW, 16.0), F_MED, T2, Align::Center);
            y += 16.0 + 8.0;
            let s = t!(
                "Выберите пресет выше или введите время, например «7 мин».",
                "Pick a preset above or type a time, like “7 min”.",
                ja: "上のプリセットを選ぶか、「7分」のように時間を入力します。",
                pt: "Escolha um atalho acima ou digite um tempo, como “7 min”.",
                zh: "选择上方的预设，或输入时间，如“7分钟”。"
            );
            let lines = b.g.lines(s, F_SM, IW - 40.0) as f32;
            b.push(N::Wrap(Rect::new(PAD + 20.0, y, IW - 40.0, lines * 17.4), s.into(), F_SM, T3, 17.4));
            y += lines * 17.4 + 14.0;
        } else {
            y -= 8.0;
        }
        y
    }

    fn timer_card(&self, b: &mut B<'_>, st: &Store, t: &al::Timer, i: usize, now: i64, y0: f32) -> f32 {
        let base = TIMER + i as i32 * 100;
        let open = self.texp == Some(t.id);
        let a = look::accent();
        let at = b.n.len();
        let left = t.remaining(now);
        let frac = if t.total > 0 { (left as f32 / t.total as f32).clamp(0.0, 1.0) } else { 0.0 };
        let hot = t.run && left <= 10_000;
        let col = if t.done || (t.run && !hot) { a.accent_text() } else if hot { ORANGE } else { T3 };
        let cy = y0 + 36.0;
        let ring = (PAD + 12.0 + 26.0, cy);
        b.push(N::Progress(ring, frac, col));
        b.icon(if t.done { I_CHECK } else { I_GLASS }, ring, 17.0, 2.0, col);
        let x = PAD + 12.0 + 52.0 + 12.0;
        let play = Rect::new(PAD + IW - 10.0 - 34.0, cy - 17.0, 34.0, 34.0);
        let pw = b.w("+1:00", F_CHIP_NUM) + 20.0;
        let plus = Rect::new(play.x - 12.0 - pw, cy - 16.0, pw, 32.0);
        let tw = plus.x - 12.0 - x;
        let time = if t.done { done_word().to_string() } else { al::dur(left, st.prefs.words) };
        let tc = if t.done { a.accent_text() } else if t.run { T1 } else { T2 };
        b.fit(time, Rect::new(x, cy - 22.0, tw, 28.0), F_TM, tc);
        let name = if t.label.is_empty() { timer_word() } else { &t.label };
        let mut sub = format!("{name} · {}", al::dur(t.total, true));
        if !t.run && !t.done {
            sub = format!("{sub} · {}", t!("пауза", "paused", ja: "一時停止中", pt: "pausado", zh: "已暂停"));
        }
        b.fit(sub, Rect::new(x, cy + 7.0, tw, 15.0), F_SM, T3);
        b.hit(base + T_OPEN, Rect::new(PAD, y0, plus.x - 6.0 - PAD, 72.0));
        b.plate(base + T_PLUS, plus, 16.0, Rgba::white(0.07), Rgba::white(0.13));
        b.text("+1:00", plus, F_CHIP_NUM, T1, Align::Center);
        if t.run {
            b.plate(base + T_TOGGLE, play, 17.0, Rgba::white(0.09), Rgba::white(0.15));
            b.icon(I_PAUSE, (play.cx(), play.cy()), 16.0, 2.0, T1);
        } else {
            b.plate(base + T_TOGGLE, play, 17.0, a.accent_fill(), a.accent_fill().mix(Rgba::pure_white(1.0), 0.08));
            b.push(N::Glyph(I_PLAY, (play.cx(), play.cy()), 16.0, Rgba::pure_white(1.0)));
        }
        let mut y = y0 + 72.0;
        if open {
            b.push(N::Line(Rect::new(PAD, y, IW, 1.0), Rgba::white(0.08)));
            let (ex, ew) = (PAD + 14.0, IW - 28.0);
            y += 14.0;
            b.text(t!("Название", "Label", ja: "ラベル", pt: "Rótulo", zh: "标签"), Rect::new(ex + 2.0, y, ew, 15.0), F_LB, T3, Align::Start);
            y += 15.0 + 8.0;
            b.field(base + T_LABEL, Rect::new(ex, y, ew, 40.0), None, &t.label, t!("Например: Чай", "e.g. Tea", ja: "例: お茶", pt: "ex.: Chá", zh: "例如：泡茶"), self.field == Some(Field::Timer(t.id)));
            y += 40.0;
            y = b.lb(t!("Звук", "Sound", ja: "サウンド", pt: "Som", zh: "声音"), ex, y);
            y += b.sounds(base + T_SND, ex, y, ew, t.snd, self.prev.map(|p| p.0).filter(|_| self.playing_here(t.snd)));
            y += 10.0;
            b.volume(base + T_VOL, ex, y, ew, t.vol);
            y += 17.0 + 14.0;
            b.tb2(base + T_RESTART, ex, y, 34.0, Some(I_RESTART), t!("Заново", "Restart", ja: "やり直す", pt: "Reiniciar", zh: "重新开始"), T1, false, None);
            let del = t!("Удалить", "Delete", ja: "削除", pt: "Excluir", zh: "删除");
            let dw = b.w(del, F_MED) + 24.0 + 22.0;
            b.tb2(base + T_DEL, ex + ew - dw, y, 34.0, Some(I_TRASH), del, DANGER, false, Some(dw));
            y += 34.0 + 14.0;
        }
        let r = Rect::new(PAD, y0, IW, y - y0);
        let mut card = Vec::new();
        if t.done {
            card.push(N::Fill(r, 16.0, a.alpha(0.14)));
            card.push(N::Ring(r.inset(0.5), 15.5, 1.0, a.alpha(0.4)));
        } else {
            card.push(N::Fill(r, 16.0, Rgba::white(if open { 0.075 } else { 0.05 })));
            if open {
                card.push(N::Ring(r.inset(0.5), 15.5, 1.0, Rgba::white(0.08)));
            }
        }
        for (k, n) in card.into_iter().enumerate() {
            b.n.insert(at + k, n);
        }
        y
    }

    fn body_stopwatch(&self, b: &mut B<'_>, st: &Store, now: i64, mut y: f32) -> f32 {
        let sw = &st.sw;
        let ms = sw.elapsed(now);
        y += 18.0;
        let (main, cs) = sw_text(ms);
        let (mw, cw) = (b.w(&main, F_SW), b.w(&cs, F_SW_CS));
        let x0 = W / 2.0 - (mw + cw) / 2.0;
        b.text(main, Rect::new(x0, y, mw + 4.0, 62.0), F_SW, T1, Align::Start);
        b.text(cs, Rect::new(x0 + mw, y + 9.0, cw + 4.0, 62.0), F_SW_CS, T3, Align::Start);
        y += 62.0 + 6.0;
        let sub = match sw.laps.last() {
            Some(&last) => {
                let (m, c) = sw_text(ms - last);
                tf!("Круг {} · {}{}", "Lap {} · {}{}", ja: "ラップ {} · {}{}", pt: "Volta {} · {}{}", zh: "第 {} 圈 · {}{}", sw.laps.len() + 1, m, c)
            }
            None if !sw.run && ms == 0 => t!("Готов", "Ready", ja: "準備完了", pt: "Pronto", zh: "就绪").into(),
            None => String::new(),
        };
        b.text(sub, Rect::new(PAD, y, IW, 16.0), F_SM_NUM, T3, Align::Center);
        y += 16.0 + 6.0 + 8.0;
        let bw = (IW - 42.0 - 16.0) / 2.0;
        let lap = t!("Круг", "Lap", ja: "ラップ", pt: "Volta", zh: "计圈");
        let op = if sw.run { 1.0 } else { 0.4 };
        b.tb2(SW_LAP, PAD, y, 42.0, Some(I_FLAG), lap, T1.fade(op), false, Some(bw));
        let go = if sw.run {
            t!("Пауза", "Pause", ja: "一時停止", pt: "Pausar", zh: "暂停")
        } else if ms > 0 {
            t!("Продолжить", "Resume", ja: "再開", pt: "Retomar", zh: "继续")
        } else {
            t!("Старт", "Start", ja: "開始", pt: "Iniciar", zh: "开始")
        };
        b.tb2(SW_GO, PAD + bw + 8.0, y, 42.0, None, go, Rgba::pure_white(1.0), true, Some(bw));
        let r = Rect::new(PAD + IW - 42.0, y, 42.0, 42.0);
        let op = if ms > 0 { 1.0 } else { 0.4 };
        b.plate(SW_RESET, r, 11.0, Rgba::white(0.06 * op), Rgba::white(0.12 * op));
        b.icon(I_RESTART, (r.cx(), r.cy()), 17.0, 2.0, T2.fade(op));
        y += 42.0 + 4.0;
        if !sw.laps.is_empty() {
            y += 8.0;
            let times = sw.lap_times();
            let ext = sw.extremes();
            let rows = times.len();
            let list_h = (rows as f32 * 38.0).min(210.0);
            let r = Rect::new(PAD, y, IW, list_h + 8.0);
            b.fill(r, 14.0, Rgba::white(0.04));
            let mut ry = y + 4.0;
            for i in (0..rows).rev() {
                if ry + 38.0 > y + 4.0 + list_h + 0.5 {
                    break;
                }
                let (best, worst) = (ext.is_some_and(|e| e.0 == i), ext.is_some_and(|e| e.1 == i));
                let c = if best { GREEN } else if worst { ORANGE } else { T1 };
                let x = PAD + 4.0 + 10.0;
                b.text(tf!("Круг {}", "Lap {}", ja: "ラップ {}", pt: "Volta {}", zh: "第 {} 圈", i + 1), Rect::new(x, ry, 56.0, 38.0), F_NUM, T3, Align::Start);
                let (m, cs) = sw_text(times[i]);
                b.text(format!("{m}{cs}"), Rect::new(x + 66.0, ry, 150.0, 38.0), F_NUM_MED, c, Align::Start);
                let tag = if best { t!("лучш", "best", ja: "最速", pt: "melhor", zh: "最快") } else if worst { t!("худш", "worst", ja: "最遅", pt: "pior", zh: "最慢") } else { "" };
                let right = PAD + IW - 4.0 - 10.0;
                b.text(tag, Rect::new(right - 84.0 - 10.0 - 40.0, ry, 40.0, 38.0), F_SM, c, Align::Center);
                let (m, cs) = sw_text(sw.laps[i]);
                b.text(format!("{m}{cs}"), Rect::new(right - 84.0, ry, 84.0, 38.0), F_NUM, T3, Align::End);
                ry += 38.0;
            }
            y += list_h + 8.0;
        }
        y
    }

    fn body_settings(&self, b: &mut B<'_>, st: &Store, mut y: f32) -> f32 {
        let p = &st.prefs;
        let gt = |b: &mut B<'_>, s: &str, y: f32| {
            b.text(s.to_string(), Rect::new(PAD + 6.0, y + 14.0, IW, 15.0), F_LB, T3, Align::Start);
            y + 14.0 + 15.0 + 6.0
        };
        let row = |b: &mut B<'_>, title: &str, sub: Option<String>, y: f32, right: f32| {
            let x = PAD + 6.0 + 6.0;
            let w = IW - 24.0 - right - 12.0;
            match sub {
                Some(s) => {
                    b.fit(title.to_string(), Rect::new(x, y + 28.0 - 16.5, w, 16.0), F_MED, T1);
                    b.fit(s, Rect::new(x, y + 28.0 + 1.5, w, 15.0), F_SM, T3);
                }
                None => b.fit(title.to_string(), Rect::new(x, y, w, 56.0), F_MED, T1),
            }
        };
        // time
        y = gt(b, t!("Время", "Time", ja: "時刻", pt: "Hora", zh: "时间"), y);
        let g0 = y;
        y += 3.0;
        let fx = PAD + IW - 6.0 - 6.0;
        let prev = format!("{} · {}", if p.h12 { "7:30 AM" } else { "07:30" }, t!("так показываются будильники и часы", "alarms and the clock", ja: "アラームと時計の表示", pt: "alarmes e o relógio", zh: "闹钟和时钟的显示方式"));
        row(b, t!("Формат времени", "Time format", ja: "時刻の形式", pt: "Formato da hora", zh: "时间格式"), Some(prev), y, 150.0);
        let h24 = t!("24 ч", "24 h", ja: "24 時間", pt: "24 h", zh: "24 小时");
        let h12 = t!("12 ч", "12 h", ja: "12 時間", pt: "12 h", zh: "12 小时");
        b.seg(S_FMT, Rect::new(fx - 150.0, y + 11.0, 150.0, 34.0), vec![(h24.into(), String::new()), (h12.into(), String::new())], usize::from(p.h12), 28.0, false);
        y += 56.0;
        b.push(N::Line(Rect::new(PAD + 6.0, y, IW - 12.0, 1.0), Rgba::white(0.07)));
        let words = al::dur(252_000, true);
        let tf_prev = tf!("Так выглядит таймер: {}", "Running timers read {}", ja: "タイマーの表示: {}", pt: "Timers em andamento: {}", zh: "计时器显示为：{}", if p.words { words.clone() } else { al::dur(252_000, false) });
        row(b, t!("Вид таймера", "Timer display", ja: "タイマーの表示", pt: "Exibição do timer", zh: "计时器显示"), Some(tf_prev), y, 200.0);
        b.seg(S_TF, Rect::new(fx - 200.0, y + 11.0, 200.0, 34.0), vec![("04:12".into(), String::new()), (words, String::new())], usize::from(p.words), 28.0, false);
        y += 56.0;
        b.push(N::Line(Rect::new(PAD + 6.0, y, IW - 12.0, 1.0), Rgba::white(0.07)));
        row(b, t!("Неделя начинается", "Week starts on", ja: "週の始まり", pt: "A semana começa", zh: "每周开始于"), None, y, 150.0);
        b.seg(S_WK, Rect::new(fx - 150.0, y + 11.0, 150.0, 34.0), vec![(day_short(0).into(), String::new()), (day_short(6).into(), String::new())], usize::from(p.sun_first), 28.0, false);
        y += 56.0 + 3.0;
        b.n.insert(0, N::Fill(Rect::new(PAD, g0, IW, y - g0), 16.0, Rgba::white(0.045)));
        // the default sound
        y = gt(b, t!("Звук по умолчанию", "Default sound", ja: "既定のサウンド", pt: "Som padrão", zh: "默认声音"), y);
        let g1 = y;
        let at = b.n.len();
        let (gx, gw) = (PAD + 12.0, IW - 24.0);
        y += 12.0;
        b.text(t!("Для новых будильников и таймеров", "For new alarms and timers", ja: "新しいアラームとタイマー用", pt: "Para novos alarmes e timers", zh: "用于新的闹钟和计时器"), Rect::new(gx, y, gw, 16.0), F_MED, T1, Align::Start);
        y += 16.0 + 8.0;
        y += b.sounds(S_SND, gx, y, gw, p.snd, self.prev.map(|x| x.0).filter(|_| self.playing_here(p.snd)));
        y += 12.0;
        b.volume(S_VOL, gx, y, gw, p.vol);
        y += 17.0 + 6.0;
        y = self.fade_row(b, S_FADE, gx - 6.0, y, gw + 12.0, p.fade);
        let snooze = t!("Отложить на", "Snooze for", ja: "スヌーズ", pt: "Adiar por", zh: "稍后提醒");
        b.text(snooze, Rect::new(gx, y, gw - 236.0, 44.0), F_BODY, T1, Align::Start);
        let labels = SNOOZES.iter().map(|&s| (if s == 0 { t!("Выкл", "Off", ja: "オフ", pt: "Desl.", zh: "关").to_string() } else { format!("{s} {}", min_word()) }, String::new())).collect();
        b.seg(S_SNZ, Rect::new(gx + gw - 236.0, y + 5.0, 236.0, 34.0), labels, SNOOZES.iter().position(|&s| s == p.snz).unwrap_or(usize::MAX), 28.0, false);
        y += 44.0 + 6.0 + 6.0;
        b.n.insert(at, N::Fill(Rect::new(PAD, g1, IW, y - g1), 16.0, Rgba::white(0.045)));
        // ringing
        y = gt(b, t!("Звонок", "Ringing", ja: "着信音", pt: "Toque", zh: "响铃"), y);
        let g2 = y;
        let at = b.n.len();
        y += 3.0;
        for (id, on, title, sub) in [
            (
                S_BAR,
                p.bar,
                t!("Показывать на панели", "Show on the bar", ja: "バーに表示", pt: "Mostrar na barra", zh: "在任务栏上显示"),
                t!("Ближайший будильник или таймер рядом с часами", "Next alarm or running timer next to the clock", ja: "次のアラームや動作中のタイマーを時計の横に表示", pt: "Próximo alarme ou timer ao lado do relógio", zh: "在时钟旁显示下一个闹钟或正在运行的计时器"),
            ),
            (
                S_DND,
                p.dnd_ring,
                t!("Звонить в режиме «Не беспокоить»", "Ring in Do Not Disturb", ja: "応答不可モードでも鳴らす", pt: "Tocar em Não perturbe", zh: "在“勿扰”模式下响铃"),
                t!("Иначе звонок придёт тихо, без звука", "Otherwise the alert shows quietly, with no sound", ja: "オフのときは音を鳴らさずに表示します", pt: "Caso contrário, o alerta aparece em silêncio", zh: "否则提醒将静默显示，不发出声音"),
            ),
        ] {
            if id == S_DND {
                b.push(N::Line(Rect::new(PAD + 6.0, y, IW - 12.0, 1.0), Rgba::white(0.07)));
            }
            let r = Rect::new(PAD + 6.0, y, IW - 12.0, 56.0);
            b.hit(id, r);
            row(b, title, Some(sub.into()), y, 36.0);
            b.switch(id, r.x + r.w - 6.0 - 36.0, r.cy() - 10.0, on);
            y += 56.0;
        }
        y += 3.0;
        b.n.insert(at, N::Fill(Rect::new(PAD, g2, IW, y - g2), 16.0, Rgba::white(0.045)));
        // the note
        y += 12.0;
        let note = t!(
            "Изменения применяются сразу, ничего подтверждать не нужно. Звонок — небольшая карточка сверху, а не окно на весь экран.",
            "Changes apply right away, nothing to confirm. A ring is a small card at the top, never a full-screen window.",
            ja: "変更はすぐに反映され、確認は不要です。アラームは全画面ではなく、上部の小さなカードで知らせます。",
            pt: "As mudanças valem na hora, sem confirmar nada. Um toque é um pequeno cartão no topo, nunca uma janela de tela cheia.",
            zh: "更改会立即生效，无需确认。响铃时会在顶部显示一张小卡片，而不是全屏窗口。"
        );
        let nw = IW - 12.0 - 24.0;
        let lines = b.g.lines(note, F_SM, nw) as f32;
        b.icon(I_INFO, (PAD + 6.0 + 7.0, y + 2.0 + 7.0), 14.0, 2.0, T3);
        b.push(N::Wrap(Rect::new(PAD + 6.0 + 24.0, y, nw, lines * 17.4), note.into(), F_SM, T3, 17.4));
        y + lines * 17.4
    }

    fn snack_lay(&self, b: &mut B<'_>, h: f32) {
        let Some((text, undo, _)) = &self.snack else { return };
        let tw = b.w(text, F_BODY);
        let act = t!("Вернуть", "Undo", ja: "元に戻す", pt: "Desfazer", zh: "撤销");
        let aw = if *undo { b.w(act, Font::new(13.0, 600)) + 20.0 } else { 0.0 };
        let w = 16.0 + tw + if *undo { 10.0 + aw + 8.0 } else { 16.0 };
        let r = Rect::new((W - w) / 2.0, h - 12.0 - 38.0, w, 38.0);
        b.push(N::Fill(r.inset(-1.0), 20.0, Rgba::white(0.14)));
        b.fill(r, 19.0, Rgba::css(12, 13, 18, 0.97));
        b.hit(0, r);
        b.text(text.clone(), Rect::new(r.x + 16.0, r.y, tw + 4.0, r.h), F_BODY, T1, Align::Start);
        if *undo {
            let u = Rect::new(r.x + r.w - 8.0 - aw, r.y + 6.0, aw, 26.0);
            b.plate(UNDO, u, 13.0, Rgba::white(0.1), Rgba::white(0.16));
            b.text(act, u, Font::new(13.0, 600), look::accent().accent_text(), Align::Center);
        }
    }

    // -- acting

    fn edit_alarm(&mut self, i: usize, f: impl FnOnce(&mut al::Alarm)) {
        live::with(|s| {
            if let Some(a) = s.alarms.get_mut(i) {
                f(a);
            }
        });
        live::changed();
    }

    fn edit_timer(&mut self, i: usize, f: impl FnOnce(&mut al::Timer, i64)) {
        let now = live::now();
        live::with(|s| {
            if let Some(t) = s.timers.get_mut(i) {
                f(t, now);
            }
        });
        live::changed();
    }

    fn try_sound(&mut self, snd: Sound, vol: u8) {
        self.prev = Some((snd, live::now() + 1100));
        live::preview(snd, vol);
    }

    fn start_quick(&mut self) {
        let ms = al::parse_dur(&self.quick);
        if ms <= 0 {
            self.say(t!("Не понял время. Например: 25 мин, 1ч 30, 90с", "Could not read that. Try 25 min, 1h 30, 90s", ja: "時間を読み取れません。例: 25分、1時間30、90秒", pt: "Não entendi. Tente 25 min, 1h 30, 90s", zh: "无法识别。例如：25分钟、1小时30、90秒").into(), false);
            return;
        }
        self.quick.clear();
        self.field = None;
        self.add_timer(ms);
    }

    fn add_timer(&mut self, ms: i64) {
        let now = live::now();
        live::with(|s| s.add_timer(ms, now));
        self.texp = None;
        self.scroll = 0.0;
        live::changed();
    }

    fn set_vol(&mut self, id: i32, track: Rect, x: f32) {
        let v = (((x - track.x) / track.w).clamp(0.0, 1.0) * 100.0).round() as u8;
        live::with(|s| match id {
            S_VOL => s.prefs.vol = v,
            id if id >= TIMER => {
                if let Some(t) = s.timers.get_mut(((id - TIMER) / 100) as usize) {
                    t.vol = v;
                }
            }
            id if id >= ALARM => {
                if let Some(a) = s.alarms.get_mut(((id - ALARM) / 100) as usize) {
                    a.vol = v;
                }
            }
            _ => {}
        });
    }

    fn leave_field(&mut self) {
        if matches!(self.field, Some(Field::Alarm(_) | Field::Timer(_))) {
            live::changed();
        }
        self.field = None;
    }

    fn hit_rect(&self, id: i32) -> Option<Rect> {
        self.page.hits.iter().find(|h| h.0 == id).map(|h| self.on_panel(h.1, h.2))
    }

    fn on_panel(&self, r: Rect, layer: u8) -> Rect {
        if layer == L_BODY { Rect::new(r.x, r.y + self.page.view.y - self.scroll, r.w, r.h) } else { r }
    }

    fn click_alarm(&mut self, i: usize, sub: i32) {
        let Some(a) = live::with(|s| s.alarms.get(i).cloned()) else { return };
        let h12 = live::with(|s| s.prefs.h12);
        match sub {
            A_OPEN | A_DONE => {
                self.leave_field();
                self.exp = if self.exp == Some(a.id) { None } else { Some(a.id) };
            }
            A_SWITCH => {
                let now = live::now();
                self.edit_alarm(i, |x| {
                    x.on = !x.on;
                    x.snoozed = None;
                });
                if !a.on {
                    let n = al::next_utc(&a, now, live::tz());
                    self.say(tf!("Сработает {}", "Rings {}", ja: "{}に鳴ります", pt: "Toca {}", zh: "{}响铃", al::until(n - now)), false);
                }
            }
            A_H_UP | A_H_DN => self.edit_alarm(i, |x| x.h = step_hour(x.h, if sub == A_H_UP { 1 } else { -1 }, h12)),
            A_M_UP => self.edit_alarm(i, |x| x.m = (x.m + 1) % 60),
            A_M_DN => self.edit_alarm(i, |x| x.m = (x.m + 59) % 60),
            s if s == A_AMPM || s == A_AMPM + 1 => self.edit_alarm(i, |x| x.h = x.h % 12 + if s == A_AMPM { 0 } else { 12 }),
            s if (A_DAY..A_DAY + 7).contains(&s) => self.edit_alarm(i, |x| x.days ^= 1 << (s - A_DAY)),
            s if (A_PRESET..A_PRESET + 4).contains(&s) => self.edit_alarm(i, |x| x.days = [al::ONCE, al::WEEKDAYS, al::WEEKEND, al::DAILY][(s - A_PRESET) as usize]),
            A_LABEL => self.field = Some(Field::Alarm(a.id)),
            s if (A_SND..A_SND + 6).contains(&s) => {
                let snd = Sound::ALL[(s - A_SND) as usize];
                self.edit_alarm(i, |x| x.snd = snd);
                self.try_sound(snd, a.vol);
            }
            A_FADE => self.edit_alarm(i, |x| x.fade = !x.fade),
            s if (A_SNZ..A_SNZ + 4).contains(&s) => self.edit_alarm(i, |x| x.snz = SNOOZES[(s - A_SNZ) as usize]),
            A_DEL => {
                self.field = None;
                self.exp = None;
                live::with(|s| s.delete_alarm(a.id));
                live::changed();
                self.say(t!("Будильник удалён", "Alarm deleted", ja: "アラームを削除しました", pt: "Alarme excluído", zh: "闹钟已删除").into(), true);
            }
            _ => {}
        }
    }

    fn click_timer(&mut self, i: usize, sub: i32) {
        let Some(t) = live::with(|s| s.timers.get(i).cloned()) else { return };
        match sub {
            T_OPEN => {
                self.leave_field();
                self.texp = if self.texp == Some(t.id) { None } else { Some(t.id) };
            }
            T_PLUS => self.edit_timer(i, |x, now| x.plus_minute(now)),
            T_TOGGLE => self.edit_timer(i, |x, now| x.toggle(now)),
            T_RESTART => self.edit_timer(i, |x, now| x.restart(now)),
            T_LABEL => self.field = Some(Field::Timer(t.id)),
            s if (T_SND..T_SND + 6).contains(&s) => {
                let snd = Sound::ALL[(s - T_SND) as usize];
                self.edit_timer(i, |x, _| x.snd = snd);
                self.try_sound(snd, t.vol);
            }
            T_DEL => {
                self.field = None;
                self.texp = None;
                live::with(|s| s.delete_timer(t.id));
                live::changed();
                self.say(t!("Таймер удалён", "Timer deleted", ja: "タイマーを削除しました", pt: "Timer excluído", zh: "计时器已删除").into(), true);
            }
            _ => {}
        }
    }

    fn click_settings(&mut self, id: i32) {
        let mut tried = None;
        live::with(|s| {
            let p = &mut s.prefs;
            match id {
                S_FMT | 21 => p.h12 = id == 21,
                S_TF | 23 => p.words = id == 23,
                S_WK | 25 => p.sun_first = id == 25,
                id if (S_SND..S_SND + 6).contains(&id) => {
                    p.snd = Sound::ALL[(id - S_SND) as usize];
                    tried = Some((p.snd, p.vol));
                }
                S_FADE => p.fade = !p.fade,
                id if (S_SNZ..S_SNZ + 4).contains(&id) => p.snz = SNOOZES[(id - S_SNZ) as usize],
                S_BAR => p.bar = !p.bar,
                S_DND => p.dnd_ring = !p.dnd_ring,
                _ => {}
            }
        });
        if let Some((snd, vol)) = tried {
            self.try_sound(snd, vol);
        }
        live::changed();
    }
}

fn preset_label(sec: i64) -> String {
    if sec < 60 {
        tf!("{} с", "{} s", ja: "{}秒", pt: "{} s", zh: "{}秒", sec)
    } else if sec < 3600 {
        format!("{} {}", sec / 60, min_word())
    } else {
        tf!("{} ч", "{} h", ja: "{}時間", pt: "{} h", zh: "{}小时", sec / 3600)
    }
}

impl Drop for AlarmsPanel {
    fn drop(&mut self) {
        if matches!(self.field, Some(Field::Alarm(_) | Field::Timer(_))) {
            live::changed(); // what was typed into a label is kept
        }
    }
}

impl Content for AlarmsPanel {
    fn id(&self) -> Id {
        Id::Alarms
    }

    fn look(&self) -> Look {
        Look::glass(22.0, 0.88, Shadow { dy: 30.0, blur: 80.0, color: Rgba::css(0, 0, 0, 0.6) })
    }

    fn entry(&self) -> Entry {
        // `al_popIn`: up 8 px and from .97, .26 s
        Entry { from: Pose { opacity: 0.0, dx: 0.0, dy: 8.0, k: 0.97, clip: None }, dur: 260, ease: SNAP, origin: if self.side == Side::Bottom { Origin::Frac(1.0, 1.0) } else { Origin::Button } }
    }

    fn place(&self) -> Place {
        Place { along: Along::ScreenEnd, ..Place::default() }
    }

    fn size(&mut self, g: &mut Gfx) -> (f32, f32) {
        self.size = self.lay_out(g);
        self.size
    }

    fn max_size(&mut self, _g: &mut Gfx) -> Option<(f32, f32)> {
        Some((W, (HEAD + 540.0 + 12.0).max(SET_HEAD + 560.0).min(self.room.max(300.0))))
    }

    fn resized(&mut self, g: &mut Gfx, _now: u64) -> Option<(f32, f32)> {
        let s = self.lay_out(g);
        (s != self.size).then(|| {
            self.size = s;
            s
        })
    }

    fn typing(&self) -> bool {
        self.field.is_some()
    }

    fn text(&mut self, ch: char, _cx: &mut Cx) {
        let Some(field) = self.field else { return };
        let edit = |s: &mut String| match ch {
            '\u{8}' => {
                s.pop();
            }
            '\u{7f}' => s.clear(),
            c if c.is_control() => {}
            c if s.chars().count() < 40 => s.push(c),
            _ => {}
        };
        match field {
            Field::Quick => edit(&mut self.quick),
            Field::Alarm(id) => live::with(|s| {
                if let Some(a) = s.alarm(id) {
                    edit(&mut a.label);
                }
            }),
            Field::Timer(id) => live::with(|s| {
                if let Some(t) = s.timer(id) {
                    edit(&mut t.label);
                }
            }),
        }
    }

    fn escape(&mut self) -> bool {
        if self.field.is_some() {
            self.leave_field();
            return true;
        }
        if self.settings {
            self.settings = false;
            self.scroll = 0.0;
            return true;
        }
        false
    }

    fn enter(&mut self, hover: Option<i32>, _mods: Mods, cx: &mut Cx) {
        match self.field {
            Some(Field::Quick) => self.start_quick(),
            Some(_) => self.leave_field(),
            None => {
                if let Some(id) = hover {
                    self.click(id, Button::Left, cx);
                }
            }
        }
    }

    fn wheel(&mut self, x: f32, y: f32, up: bool) {
        if let Some(id) = self.hit(x, y).filter(|&id| (ALARM..TIMER).contains(&id) && matches!((id - ALARM) % 100, A_H | A_M)) {
            let (i, sub) = (((id - ALARM) / 100) as usize, (id - ALARM) % 100);
            let h12 = live::with(|s| s.prefs.h12);
            let d = if up { 1 } else { -1 };
            if sub == A_H {
                self.edit_alarm(i, |a| a.h = step_hour(a.h, d, h12));
            } else {
                self.edit_alarm(i, |a| a.m = (i32::from(a.m) + d).rem_euclid(60) as u8);
            }
            return;
        }
        self.scroll += if up { -48.0 } else { 48.0 };
    }

    fn pulse(&self) -> u32 {
        let (sw, run) = live::with(|s| (s.sw.run, s.timers.iter().any(|t| t.run)));
        if self.tab == Tab::Stopwatch && sw && !self.settings {
            33
        } else if self.prev.is_some() {
            33
        } else if self.field.is_some() || self.snack.is_some() || run {
            250
        } else {
            1000
        }
    }

    fn draw(&mut self, c: &mut Canvas<'_>, f: &mut Frame<'_>) {
        let page = std::mem::take(&mut self.page);
        paint(c, f, &page.head, 0.0);
        let view = page.view;
        let scroll = self.scroll;
        c.clipped(view, |c| paint(c, f, &page.body, view.y - scroll));
        if page.content > view.h + 0.5 {
            // a thin scroll thumb (`scrollbar-width: thin`)
            let k = view.h / page.content;
            let th = (view.h * k).max(24.0);
            let ty = view.y + (view.h - th) * (scroll / (page.content - view.h));
            c.fill(Rect::new(W - 6.0, ty, 3.0, th), 1.5, Rgba::white(0.2));
        }
        paint(c, f, &page.over, 0.0);
        self.page = page;
    }

    fn hit(&self, x: f32, y: f32) -> Option<i32> {
        let p = &self.page;
        // the note over the body first, then the head, then the body inside its box
        for layer in [L_OVER, L_HEAD] {
            if let Some(h) = p.hits.iter().rev().find(|h| h.2 == layer && h.1.contains(x, y)) {
                return (h.0 != 0).then_some(h.0);
            }
        }
        if !p.view.contains(x, y) {
            return None;
        }
        let by = y - p.view.y + self.scroll;
        p.hits.iter().rev().find(|h| h.2 == L_BODY && h.1.contains(x, by)).map(|h| h.0)
    }

    fn click(&mut self, id: i32, b: Button, _cx: &mut Cx) {
        if b != Button::Left {
            return;
        }
        let in_field = matches!(id, QUICK) || ((ALARM..TIMER).contains(&id) && (id - ALARM) % 100 == A_LABEL) || (id >= TIMER && (id - TIMER) % 100 == T_LABEL);
        if !in_field && self.field.is_some() {
            self.leave_field();
        }
        let now = live::now();
        match id {
            TAB..=3 => {
                self.tab = [Tab::Alarms, Tab::Timers, Tab::Stopwatch][(id - TAB) as usize];
                self.scroll = 0.0;
            }
            SET => {
                self.settings = true;
                self.scroll = 0.0;
            }
            BACK => {
                self.settings = false;
                self.scroll = 0.0;
            }
            ADD => {
                let new = live::with(|s| s.add_alarm(now, live::tz()));
                self.exp = Some(new);
                self.scroll = f32::MAX / 4.0;
                live::changed();
            }
            QUICK => self.field = Some(Field::Quick),
            QUICK_GO => self.start_quick(),
            SW_LAP => {
                live::with(|s| s.sw.lap(now));
                live::changed();
            }
            SW_GO => {
                live::with(|s| s.sw.toggle(now));
                live::changed();
            }
            SW_RESET => {
                live::with(|s| s.sw.reset());
                live::changed();
            }
            UNDO => {
                live::with(Store::undo);
                self.snack = None;
                live::changed();
            }
            S_FMT..=S_DND => self.click_settings(id),
            id if (PRESET..PRESET + 10).contains(&id) => self.add_timer(PRESETS[(id - PRESET) as usize] * 1000),
            id if id >= TIMER => self.click_timer(((id - TIMER) / 100) as usize, (id - TIMER) % 100),
            id if id >= ALARM => self.click_alarm(((id - ALARM) / 100) as usize, (id - ALARM) % 100),
            _ => {}
        }
    }

    fn grab(&mut self, id: i32, x: f32, _y: f32) -> bool {
        let slider = id == S_VOL || ((ALARM..TIMER).contains(&id) && (id - ALARM) % 100 == A_VOL) || (id >= TIMER && (id - TIMER) % 100 == T_VOL);
        if !slider {
            return false;
        }
        let Some(r) = self.hit_rect(id) else { return false };
        let track = Rect::new(r.x + 8.0, r.y, r.w - 16.0, r.h);
        self.held = Some((id, track));
        self.set_vol(id, track, x);
        true
    }

    fn drag(&mut self, id: i32, x: f32, _y: f32) {
        if let Some((held, track)) = self.held.filter(|h| h.0 == id) {
            self.set_vol(held, track, x);
        }
    }

    fn release(&mut self, id: i32) {
        if self.held.take().is_some() {
            live::changed();
            let (snd, vol) = live::with(|s| match id {
                S_VOL => (s.prefs.snd, s.prefs.vol),
                id if id >= TIMER => s.timers.get(((id - TIMER) / 100) as usize).map_or((s.prefs.snd, 0), |t| (t.snd, t.vol)),
                id => s.alarms.get(((id - ALARM) / 100) as usize).map_or((s.prefs.snd, 0), |a| (a.snd, a.vol)),
            });
            self.try_sound(snd, vol);
        }
    }

    fn tip(&self, id: i32) -> Option<(String, Rect)> {
        let text = match id {
            SET => t!("Формат и звук", "Format and sound", ja: "表示とサウンド", pt: "Formato e som", zh: "格式和声音"),
            SW_RESET => t!("Сбросить", "Reset", ja: "リセット", pt: "Zerar", zh: "重置"),
            id if id >= TIMER && (id - TIMER) % 100 == T_PLUS => t!("Добавить минуту", "Add one minute", ja: "1 分追加", pt: "Adicionar um minuto", zh: "加一分钟"),
            _ => return None,
        };
        Some((text.to_string(), self.hit_rect(id)?))
    }
}

/// Paints shapes laid out at `dy` below their own coordinates.
fn paint(c: &mut Canvas<'_>, f: &mut Frame<'_>, nodes: &[N], dy: f32) {
    let sh = |r: &Rect| Rect::new(r.x, r.y + dy, r.w, r.h);
    let a = look::accent();
    for n in nodes {
        match n {
            N::Fill(r, rad, col) => c.fill(sh(r), *rad, *col),
            N::Ring(r, rad, w, col) => c.ring(sh(r), *rad, *w, *col),
            N::Line(r, col) => c.fill(sh(r), 0.0, *col),
            N::Text(r, s, font, col, al) => c.text(s, sh(r), *font, *col, *al),
            N::Fit(r, s, font, col, al) => c.text_fit(s, sh(r), *font, *col, *al),
            N::Wrap(r, s, font, col, lh) => c.text_wrapped(s, sh(r), *font, *col, *lh, 0),
            N::Icon(d, (x, y), size, w, col, turn) => c.icon(d, (*x, *y + dy), *size, *w, *col, *turn),
            N::Chev(id, (x, y), open) => {
                let t = f.tween(*id, 5, if *open { 180.0 } else { 0.0 }, 220, SPRING);
                c.icon(I_CHEV, (*x, *y + dy), 16.0, 2.0, T3, t);
            }
            N::Glyph(d, (x, y), size, col) => c.glyph(d, (*x, *y + dy), *size, *col),
            N::Plate(id, r, rad, bg, hot) => {
                let h = f.hover(*id, 160, EASE);
                if bg.a > 0.0 || h > 0.0 {
                    c.fill(sh(r), *rad, if h > 0.0 { bg.mix(*hot, h) } else { *bg });
                }
            }
            N::HotText(id, r, s, font, col, hot, al) => {
                let h = f.hover(*id, 160, EASE);
                c.text(s, sh(r), *font, col.mix(*hot, h), *al);
            }
            N::Switch(id, (x, y), on) => {
                let k = f.tween(*id, 1, f32::from(*on), 160, EASE);
                let slide = f.tween(*id, 2, f32::from(*on), 180, SPRING);
                c.fill(Rect::new(*x, *y + dy, 36.0, 20.0), 10.0, Rgba::white(0.16).mix(a, k));
                c.circle(*x + 2.0 + 8.0 + 16.0 * slide, *y + dy + 10.0, 8.0, Rgba::pure_white(1.0));
            }
            N::Seg(base, r, labels, cur, item_h, upright) => {
                let r = sh(r);
                look::seg_track(c, r, 12.0);
                let n = labels.len();
                if *cur < n {
                    let pos = f.tween(*base, 7, *cur as f32, 300, SNAP);
                    let a0 = seg_item(r, n, 0, *item_h, *upright);
                    let a1 = seg_item(r, n, 1.min(n - 1), *item_h, *upright);
                    let (sx, sy) = (a1.x - a0.x, a1.y - a0.y);
                    look::seg_thumb(c, Rect::new(a0.x + sx * pos, a0.y + sy * pos, a0.w, a0.h), 9.0);
                }
                let font = if *item_h < 30.0 { F_LB } else { F_MED };
                for (k, (label, count)) in labels.iter().enumerate() {
                    let ir = seg_item(r, n, k, *item_h, *upright);
                    let id = *base + k as i32;
                    let sel = f.tween(id, 8, f32::from(k == *cur), 180, EASE);
                    let hot = f.hover(id, 180, EASE);
                    let col = T2.mix(T1, sel.max(hot));
                    if count.is_empty() {
                        c.text_fit(label, ir, font, col, Align::Center);
                    } else {
                        let lw = c.measure(label, font).ceil();
                        let cw = (c.measure(count, F_TBN).ceil() + 10.0).max(16.0);
                        let x0 = ir.cx() - (lw + 6.0 + cw) / 2.0;
                        c.text(label, Rect::new(x0, ir.y, lw + 4.0, ir.h), font, col, Align::Start);
                        let br = Rect::new(x0 + lw + 6.0, ir.cy() - 8.0, cw, 16.0);
                        c.fill(br, 8.0, a.alpha(0.26));
                        c.text(count, br, F_TBN, a.accent_text(), Align::Center);
                    }
                }
            }
            N::Slider(r, v) => {
                let r = sh(r);
                let k = f32::from(*v) / 100.0;
                c.fill(r, 2.0, Rgba::white(0.14));
                c.fill(Rect::new(r.x, r.y, r.w * k, r.h), 2.0, a);
                let knob = Rect::new(r.x + r.w * k - 8.0, r.cy() - 8.0, 16.0, 16.0);
                c.outside(knob, 8.0, |c| c.shadow(knob, 8.0, 1.0, 3.0, Rgba::css(0, 0, 0, 0.4)));
                c.circle(knob.cx(), knob.cy(), 8.0, Rgba::pure_white(1.0));
            }
            N::Progress((x, y), frac, col) => {
                c.arc((*x, *y + dy), 22.0, -90.0, 360.0, 4.0, Rgba::white(0.1));
                c.arc((*x, *y + dy), 22.0, -90.0, 360.0 * frac, 4.0, *col);
            }
            N::Eq(r, col, bars, bw) => eq(c, sh(r), *col, *bars, *bw, f.now),
            N::Caret(x, y, h) => {
                if (f.now / 530) % 2 == 0 {
                    c.fill(Rect::new(*x, *y + dy, 1.5, *h), 0.0, a);
                }
            }
        }
    }
}

/// The bars of a sound that plays (`.eq i`): each grows from a quarter of the box to all of it and back in .8 s, out of step.
pub(crate) fn eq(c: &mut Canvas<'_>, r: Rect, col: Rgba, bars: usize, bw: f32, now: u64) {
    const DELAY: [u64; 4] = [0, 250, 500, 120];
    let gap = if bars > 3 { 3.0 } else { 2.0 };
    for i in 0..bars {
        let ph = ((now + DELAY[i % 4]) % 800) as f32 / 800.0;
        let k = 0.25 + 0.75 * (0.5 - 0.5 * (ph * std::f32::consts::TAU).cos());
        let h = r.h * k;
        c.fill(Rect::new(r.x + i as f32 * (bw + gap), r.y + r.h - h, bw, h), bw / 2.0, col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_presets() {
        assert_eq!(preset_label(30), "30 с");
        assert_eq!(preset_label(300), "5 мин");
        assert_eq!(preset_label(3600), "1 ч");
        assert_eq!(sw_text(185_300), ("03:05".into(), ".30".into()));
        assert_eq!(sw_text(3_725_010), ("1:02:05".into(), ".01".into()));
        assert_eq!(week(true)[0], 6);
        let a = al::Alarm { id: 1, h: 7, m: 30, on: true, days: (1 << 0) | (1 << 2), label: String::new(), snd: Sound::Chime, vol: 70, fade: true, snz: 10, snoozed: None };
        assert_eq!(repeat_text(&a, 0, false), "Пн, Ср");
        assert_eq!(repeat_text(&al::Alarm { days: al::WEEKDAYS, ..a.clone() }, 0, false), "По будням");
    }
}
