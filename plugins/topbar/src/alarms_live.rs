//! topbar: the alarms running on the bar (see `alarms`): the one store and its file (`%APPDATA%\WinRust\alarms.txt`), one
//! timer of the main bar's window that wakes it for the next thing due (and nothing while nothing runs), the ring (its card,
//! its sound through `PlaySound` with one of Windows' own alarm sounds, gradual volume), the pill on the bar and the panel.
use super::*;
use crate::alarms::{self as al, Kind, Sound, Store, Tz};

/// The main bar's timer for the next thing due.
pub(crate) const ALARM_TIMER: usize = 30;

thread_local! {
    static STORE: RefCell<Option<Store>> = const { RefCell::new(None) };
    /// A picture of the design (`--render`, tests): the time stands still here, on a clock with no time zone, and nothing is
    /// read from or written to the user's file.
    static DEMO: Cell<Option<i64>> = const { Cell::new(None) };
    /// The sound playing now (looping), so that each tick does not start it again.
    static PLAYING: Cell<Option<Sound>> = const { Cell::new(None) };
}

/// Windows' clock and time zone.
struct SysTz;

const EPOCH_FT_MS: i64 = 11_644_473_600_000;

fn local_of(t: &SYSTEMTIME) -> i64 {
    al::days_from_civil(i64::from(t.wYear), i64::from(t.wMonth), i64::from(t.wDay)) * 86_400 + i64::from(t.wHour) * 3600 + i64::from(t.wMinute) * 60 + i64::from(t.wSecond)
}

impl Tz for SysTz {
    fn to_local(&self, utc: i64) -> i64 {
        let ft = ((utc + EPOCH_FT_MS) * 10_000) as u64;
        let ft = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        // SAFETY: plain conversions between locals; a null zone is the active one.
        unsafe {
            let (mut st, mut lt): (SYSTEMTIME, SYSTEMTIME) = (zeroed(), zeroed());
            windows_sys::Win32::System::Time::FileTimeToSystemTime(&ft, &mut st);
            windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime(null(), &st, &mut lt);
            local_of(&lt)
        }
    }

    fn to_utc(&self, local: i64) -> i64 {
        let (y, m, d) = al::civil_from_days(local.div_euclid(86_400));
        let s = local.rem_euclid(86_400);
        let lt = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDayOfWeek: 0, wDay: d as u16, wHour: (s / 3600) as u16, wMinute: (s % 3600 / 60) as u16, wSecond: (s % 60) as u16, wMilliseconds: 0 };
        // SAFETY: plain conversions between locals; a null zone is the active one.
        unsafe {
            let mut st: SYSTEMTIME = zeroed();
            let mut ft: FILETIME = zeroed();
            windows_sys::Win32::System::Time::TzSpecificLocalTimeToSystemTime(null(), &lt, &mut st);
            windows_sys::Win32::System::Time::SystemTimeToFileTime(&st, &mut ft);
            ((u64::from(ft.dwHighDateTime) << 32 | u64::from(ft.dwLowDateTime)) / 10_000) as i64 - EPOCH_FT_MS
        }
    }
}

/// The demo's clock: local time is UTC.
struct Still;

impl Tz for Still {
    fn to_local(&self, utc: i64) -> i64 {
        utc.div_euclid(1000)
    }
    fn to_utc(&self, local: i64) -> i64 {
        local * 1000
    }
}

pub(crate) fn tz() -> &'static dyn Tz {
    if DEMO.get().is_some() { &Still } else { &SysTz }
}

/// Now, UTC ms.
pub(crate) fn now() -> i64 {
    DEMO.get().unwrap_or_else(|| {
        let mut ft: FILETIME = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        // SAFETY: fills a local.
        unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut ft) };
        ((u64::from(ft.dwHighDateTime) << 32 | u64::from(ft.dwLowDateTime)) / 10_000) as i64 - EPOCH_FT_MS
    })
}

fn path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|p| std::path::PathBuf::from(p).join("WinRust").join("alarms.txt"))
}

/// The store; read from the file the first time.
pub(crate) fn with<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    STORE.with_borrow_mut(|s| {
        let s = s.get_or_insert_with(|| {
            let now = now();
            if DEMO.get().is_some() {
                return Store::new(now);
            }
            // a new store keeps the user's clock: 12 hours when Windows writes the time with `h`, the week from Sunday when it does
            let mut s = path().and_then(|p| std::fs::read_to_string(p).ok()).map_or_else(
                || {
                    let mut s = Store::new(now);
                    let (h12, sun) = locale_clock();
                    s.prefs.h12 = h12;
                    s.prefs.sun_first = sun;
                    s
                },
                |t| Store::load(&t, now),
            );
            s.checked = now; // what fell due while the bar was not running is not rung now
            s
        });
        f(s)
    })
}

/// The user's time format and first day of the week, from Windows.
fn locale_clock() -> (bool, bool) {
    let mut b = [0u16; 80];
    // SAFETY: the buffer is the one given; a null locale name is the user's.
    let n = unsafe { windows_sys::Win32::Globalization::GetLocaleInfoEx(null(), 0x1003 /* LOCALE_STIMEFORMAT */, b.as_mut_ptr(), 80) };
    let fmt = String::from_utf16_lossy(&b[..(n.max(1) as usize - 1)]);
    // SAFETY: the same.
    let n = unsafe { windows_sys::Win32::Globalization::GetLocaleInfoEx(null(), 0x100C /* LOCALE_IFIRSTDAYOFWEEK */, b.as_mut_ptr(), 80) };
    let first = String::from_utf16_lossy(&b[..(n.max(1) as usize - 1)]);
    (fmt.contains('h') && !fmt.contains('H'), first.trim() == "6")
}

/// The design's own state for pictures: Friday, 11 December 2026, 7:24:10; three alarms, two timers. `f` changes it.
pub(crate) fn demo(f: impl FnOnce(&mut Store)) {
    let now = (al::days_from_civil(2026, 12, 11) * 86_400 + 7 * 3600 + 24 * 60 + 10) * 1000;
    DEMO.set(Some(now));
    let mut s = Store::new(now);
    let a = |id, h, m, on, days, label: &str, snd, vol, fade, snz| al::Alarm { id, h, m, on, days, label: label.into(), snd, vol, fade, snz, snoozed: None };
    s.alarms = vec![
        a(1, 7, 30, true, al::WEEKDAYS, "Work", Sound::Rise, 70, true, 10),
        a(2, 9, 0, false, al::WEEKEND, "Morning run", Sound::Bell, 60, false, 5),
        a(3, 23, 0, true, al::DAILY, "Wind down", Sound::Soft, 35, true, 0),
    ];
    let t = |id, label: &str, total: i64, run, left: i64, snd| al::Timer { id, label: label.into(), total: total * 1000, left: left * 1000, end: now + left * 1000, run, done: false, snd, vol: 70 };
    s.timers = vec![t(4, "Tea", 300, true, 192, Sound::Chime), t(5, "", 600, false, 410, Sound::Pulse)];
    s.next_id = 10;
    f(&mut s);
    STORE.set(Some(s));
}

fn save() {
    if DEMO.get().is_some() {
        return;
    }
    if let Some(p) = path() {
        let text = with(|s| s.save());
        al::write_atomic(&p, &text);
    }
}

/// Something was changed in the panel: it is kept, the wake-up is set for what is due now, and the pill shows it.
pub(crate) fn changed() {
    save();
    // SAFETY: our own bar windows and their timer.
    unsafe {
        arm();
        bars::invalidate_all();
    }
}

/// The bar starts: the store is read and the first wake-up set.
pub(crate) unsafe fn init() {
    with(|_| ());
    tick();
}

/// Sets the main bar's timer for the next thing due: an alarm, a snooze, a timer's end; the next second of the pill's
/// countdown while a timer runs; a quarter of a second while something rings (the gradual volume and the card). No timer at
/// all while nothing runs.
pub(crate) unsafe fn arm() {
    let bar = BAR.load(Relaxed) as HWND;
    if bar.is_null() {
        return;
    }
    let now = now();
    let wake = with(|s| {
        let mut wake = s.next_due(now, tz());
        let mut soon = |w: i64| wake = Some(wake.map_or(w, |x| x.min(w)));
        if s.prefs.bar && let Some(rem) = s.timers.iter().filter(|t| t.run).map(|t| t.remaining(now)).min() {
            // the countdown shows whole seconds rounded up: it changes when what is left crosses a whole second
            soon(now + if rem % 1000 == 0 { 1000 } else { rem % 1000 });
        }
        if !s.rings.is_empty() {
            soon(now + 250);
        }
        wake
    });
    match wake {
        Some(w) => _ = SetTimer(bar, ALARM_TIMER, (w - now).clamp(1, 0x7fff_ffff) as u32, None),
        None => _ = KillTimer(bar, ALARM_TIMER),
    }
}

/// The timer went off (or the PC woke, or the clock changed): what is due rings, the sound follows the ring, the bar shows it.
pub(crate) unsafe fn tick() {
    let bar = BAR.load(Relaxed) as HWND;
    if !bar.is_null() {
        KillTimer(bar, ALARM_TIMER);
    }
    let now = now();
    let changed = with(|s| {
        let mut changed = s.check(now, tz());
        // a ring nobody answers stops by itself
        while s.rings.first().is_some_and(|r| now - r.since > al::RING_LIMIT_MS) {
            s.stop(now);
            changed = true;
        }
        changed
    });
    if changed {
        save();
    }
    ring_follow(now);
    bars::invalidate_all();
    arm();
}

/// The sound and the card follow the first ring: it plays (unless Do not disturb keeps it quiet), at its volume now; its card
/// is up unless another panel is open (it comes back when that one closes). Nothing rings: quiet, and no card.
unsafe fn ring_follow(now: i64) {
    let (first, vol, quiet) = with(|s| (s.rings.first().cloned(), s.ring_volume(now), !s.prefs.dnd_ring && notify::with(|n| n.dnd())));
    match first {
        Some(r) => {
            if quiet {
                stop_sound();
            } else {
                set_volume(vol);
                if PLAYING.get() != Some(r.snd) {
                    play(r.snd, true);
                }
            }
            if !ui::panel::any_open() {
                open_ring();
            }
        }
        None => {
            stop_sound();
            ui::panel::close_id(ui::panel::Id::Ring, true);
        }
    }
}

/// `%WINDIR%\Media\<file>`.
fn sound_path(s: Sound) -> Vec<u16> {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    format!(r"{dir}\Media\{}", s.file()).encode_utf16().chain(Some(0)).collect()
}

unsafe fn play(s: Sound, looped: bool) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_FLAGS, SND_LOOP, SND_NODEFAULT};
    let p = sound_path(s);
    let flags = SND_FILENAME.0 | SND_ASYNC.0 | SND_NODEFAULT.0 | if looped { SND_LOOP.0 } else { 0 };
    let _ = PlaySoundW(windows::core::PCWSTR(p.as_ptr()), None, SND_FLAGS(flags));
    PLAYING.set(looped.then_some(s));
}

unsafe fn stop_sound() {
    if PLAYING.take().is_some() {
        let _ = windows::Win32::Media::Audio::PlaySoundW(windows::core::PCWSTR::null(), None, windows::Win32::Media::Audio::SND_FLAGS(0));
    }
}

/// The volume of what this program plays (its own session in the volume mixer), 0..1.
unsafe fn set_volume(v: f32) {
    let v = (v.clamp(0.0, 1.0) * 65535.0) as u32;
    windows::Win32::Media::Audio::waveOutSetVolume(None, v | v << 16);
}

/// A sound picked in the panel plays once at the volume beside it (not over a ring, and not in a picture).
pub(crate) fn preview(s: Sound, vol: u8) {
    if DEMO.get().is_some() || with(|st| !st.rings.is_empty()) {
        return;
    }
    // SAFETY: plays a Windows sound file asynchronously.
    unsafe {
        set_volume(f32::from(vol) / 100.0);
        play(s, false);
    }
}

/// The ring card's buttons.
pub(crate) fn answer(snooze: bool) {
    let now = now();
    let (kind, again) = with(|s| {
        let k = s.rings.first().map(|r| r.kind);
        (k, if snooze { s.snooze(now) } else { s.stop(now); None })
    });
    if let (Some(Kind::Alarm), Some(at)) = (kind, again) {
        let l = tz().to_local(at);
        let text = tf!("Отложено до {}", "Snoozed until {}", ja: "{} まで再通知を延期", pt: "Adiado até {}", zh: "已推迟到 {}", ui::alarms_panel::clock_line((l.rem_euclid(86_400) / 3600) as u8, (l.rem_euclid(3600) / 60) as u8, with(|s| s.prefs.h12)));
        // SAFETY: the main bar's toast.
        unsafe {
            if let Some(a) = anchor_main(NONE) {
                ui::toast::show(&text, a.side, a.bar, (a.origin.0, a.origin.1, a.screen.0, a.screen.1));
            }
        }
    }
    save();
    // SAFETY: the bar's own sound, card and timer.
    unsafe {
        ring_follow(now);
        bars::invalidate_all();
        arm();
    }
}

/// The ring card, at the top of the main bar's screen.
unsafe fn open_ring() {
    if DEMO.get().is_some() {
        return;
    }
    if let Some(a) = anchor_main(ALARM_I).or_else(|| anchor_main(CLOCK)) {
        ui::panel::open(Box::new(ui::alarm_ring::RingCard::new()), a);
    }
}

/// A click on the pill (or the notification centre's button): the panel, or the ring card while something rings.
pub(crate) unsafe fn toggle_panel() {
    if with(|s| !s.rings.is_empty()) {
        return open_ring();
    }
    ui::panel::toggle(ui::panel::Id::Alarms, || {
        let a = anchor(ALARM_I).filter(|a| a.button.2 > a.button.0).or_else(|| anchor(CLOCK))?;
        let s = SCALE.get();
        let room = if a.side == Side::Bottom { (a.bar.1 - a.origin.1) as f32 / s - 24.0 } else { a.screen.1 as f32 / s - 24.0 };
        Some((Box::new(ui::alarms_panel::AlarmsPanel::new(a.side, room)), a))
    });
}

/// The panel, if it is not open.
pub(crate) unsafe fn open_panel() {
    if !ui::panel::is_open(ui::panel::Id::Alarms) {
        toggle_panel();
    }
}

/// What the pill on the bar shows: nothing when the settings say so.
pub(crate) fn pill() -> Option<barui::AlarmPill> {
    use barui::{AlarmPill, PillState};
    let now = now();
    with(|s| {
        if !s.prefs.bar {
            return None;
        }
        if let Some(r) = s.rings.first() {
            let text = match r.kind {
                Kind::Timer => t!("Готово", "Done", ja: "完了", pt: "Pronto", zh: "完成").to_string(),
                Kind::Alarm => ui::alarms_panel::clock_line(r.h, r.m, s.prefs.h12),
            };
            return Some(AlarmPill { state: PillState::Ring, timer: r.kind == Kind::Timer, text });
        }
        let mut run: Vec<i64> = s.timers.iter().filter(|t| t.run).map(|t| t.remaining(now)).collect();
        run.sort_unstable();
        if let Some(&first) = run.first() {
            let more = if run.len() > 1 { format!(" +{}", run.len() - 1) } else { String::new() };
            return Some(AlarmPill { state: PillState::Run, timer: true, text: al::dur(first, false) + &more });
        }
        let next = s.alarms.iter().filter(|a| a.on).map(|a| (al::next_utc(a, now, tz()), a)).min_by_key(|x| x.0);
        match next {
            Some((at, a)) if at - now < 86_400_000 => Some(AlarmPill { state: PillState::Next, timer: false, text: ui::alarms_panel::clock_line(a.h, a.m, s.prefs.h12) }),
            Some(_) => Some(AlarmPill { state: PillState::Idle, timer: false, text: String::new() }),
            None => Some(AlarmPill { state: PillState::Off, timer: false, text: String::new() }),
        }
    })
}

/// The pill's hint.
pub(crate) fn pill_tip() -> String {
    let now = now();
    with(|s| {
        if let Some(t) = s.timers.iter().filter(|t| t.run).min_by_key(|t| t.remaining(now)) {
            return tf!("Таймер: осталось {}", "Timer: {} left", ja: "タイマー: 残り {}", pt: "Timer: faltam {}", zh: "计时器：剩余 {}", al::dur(t.remaining(now), true));
        }
        if let Some(a) = s.alarms.iter().filter(|a| a.on).min_by_key(|a| al::next_utc(a, now, tz())) {
            return tf!("Следующий будильник {}", "Next alarm {}", ja: "次のアラーム {}", pt: "Próximo alarme {}", zh: "下一个闹钟 {}", ui::alarms_panel::clock_line(a.h, a.m, s.prefs.h12));
        }
        t!("Будильники и таймеры", "Alarms and timers", ja: "アラームとタイマー", pt: "Alarmes e timers", zh: "闹钟和计时器").to_string()
    })
}

/// The notification centre's button wears a dot while something is set: an alarm on, a timer running, a ring.
pub(crate) fn active() -> bool {
    with(|s| !s.rings.is_empty() || s.alarms.iter().any(|a| a.on) || s.timers.iter().any(|t| t.run))
}

/// The design's preview states on top of its demo (`--render-panel alarms state=<name>`).
pub(crate) fn demo_state(s: &mut Store, state: &str) {
    let now = s.checked;
    match state {
        "light-sleeper" => s.prefs.h12 = true,
        "timers-last10" => {
            s.timers[0].end = now + 8000;
            s.timers[0].left = 8000;
        }
        "timers-none" => s.timers.clear(),
        "stopwatch-laps" => s.sw = al::Stopwatch { run: true, start: now - 185_300, acc: 0, laps: vec![41_200, 83_900, 121_800, 160_500] },
        "words" => s.prefs.words = true,
        "all-off" => s.alarms.iter_mut().for_each(|a| a.on = false),
        "none" => s.alarms.clear(),
        _ => {}
    }
}

/// The ring card's demo: the alarm «Work» at 7:30, or the timer «Tea» that ran out.
pub(crate) fn demo_ring(s: &mut Store, timer: bool) {
    let now = s.checked;
    s.rings = vec![if timer {
        al::Ring { kind: Kind::Timer, id: 4, label: "Tea".into(), h: 0, m: 0, total: 300_000, snd: Sound::Chime, vol: 70, fade: false, snz: 1, since: now }
    } else {
        al::Ring { kind: Kind::Alarm, id: 1, label: "Work".into(), h: 7, m: 30, total: 0, snd: Sound::Rise, vol: 70, fade: true, snz: 10, since: now }
    }];
}
