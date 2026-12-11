//! Alarms, timers and the stopwatch (the design's «Alarms and timers»): what they are, when they ring, and the file they are
//! kept in. The bar runs them (it is always there): `alarms_live` holds the one store, arms one timer of the bar's window for
//! the next thing that is due and rings; `ui::alarms_panel` shows and edits the store; `ui::alarm_ring` is the card of a ring.
//!
//! Times: an alarm is a time of day in local time (`h:m` on some weekdays, or once). Everything that runs is kept in UTC
//! milliseconds (a timer's end, a snooze, the last look), and an alarm's next ring is found in local time and turned into
//! UTC through [`Tz`], so a change of the clock or of daylight saving time rings each alarm once, at its local time.
//!
//! Missed rings: what fell due while the PC slept (or the bar was busy) rings once when it is seen, if it is at most
//! [`GRACE_MS`] late; older than that it is dropped without a sound (a once-alarm still switches off, a timer still ends).

/// How late a ring may be seen and still ring (after a sleep): five minutes.
pub(crate) const GRACE_MS: i64 = 5 * 60_000;
/// A ring nobody answers stops by itself after this long.
pub(crate) const RING_LIMIT_MS: i64 = 10 * 60_000;
/// Gradual volume: from a quarter of the volume to all of it over this long.
pub(crate) const FADE_MS: i64 = 8000;

/// The weekdays of an alarm: bit 0 is Monday, bit 6 Sunday; none is «once».
pub(crate) const ONCE: u8 = 0;
pub(crate) const WEEKDAYS: u8 = 0b001_1111;
pub(crate) const WEEKEND: u8 = 0b110_0000;
pub(crate) const DAILY: u8 = 0b111_1111;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sound {
    Pulse,
    Chime,
    Rise,
    Bell,
    Radar,
    Soft,
}

impl Sound {
    pub(crate) const ALL: [Sound; 6] = [Sound::Pulse, Sound::Chime, Sound::Rise, Sound::Bell, Sound::Radar, Sound::Soft];

    fn code(self) -> &'static str {
        match self {
            Sound::Pulse => "pulse",
            Sound::Chime => "chime",
            Sound::Rise => "rise",
            Sound::Bell => "bell",
            Sound::Radar => "radar",
            Sound::Soft => "soft",
        }
    }

    fn parse(s: &str) -> Self {
        Self::ALL.into_iter().find(|x| x.code() == s).unwrap_or(Sound::Chime)
    }

    /// The Windows sound it plays (`%WINDIR%\Media`; the Clock app's names in the comments).
    pub(crate) fn file(self) -> &'static str {
        match self {
            Sound::Pulse => "Alarm04.wav", // Tap
            Sound::Chime => "Alarm01.wav", // Chimes
            Sound::Rise => "Alarm10.wav",  // Ascending
            Sound::Bell => "Alarm05.wav",  // Jingle
            Sound::Radar => "Alarm09.wav", // Echo
            Sound::Soft => "Alarm03.wav",  // Chords
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Sound::Pulse => t!("Пульс", "Pulse", ja: "パルス", pt: "Pulso", zh: "脉冲"),
            Sound::Chime => t!("Колокольчик", "Chime", ja: "チャイム", pt: "Sino", zh: "风铃"),
            Sound::Rise => t!("Рассвет", "Sunrise", ja: "日の出", pt: "Amanhecer", zh: "日出"),
            Sound::Bell => t!("Колокол", "Bell", ja: "ベル", pt: "Campainha", zh: "铃声"),
            Sound::Radar => t!("Сонар", "Radar", ja: "レーダー", pt: "Radar", zh: "雷达"),
            Sound::Soft => t!("Мягкий", "Soft", ja: "ソフト", pt: "Suave", zh: "柔和"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Alarm {
    pub id: u32,
    pub h: u8,
    pub m: u8,
    pub on: bool,
    pub days: u8,
    pub label: String,
    pub snd: Sound,
    /// 0..100.
    pub vol: u8,
    pub fade: bool,
    /// Snooze length in minutes, 0 = no snooze.
    pub snz: u8,
    /// Snoozed: rings again then (UTC ms).
    pub snoozed: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Timer {
    pub id: u32,
    pub label: String,
    /// The length, ms.
    pub total: i64,
    /// What is left while paused, ms.
    pub left: i64,
    /// When it ends while it runs (UTC ms).
    pub end: i64,
    pub run: bool,
    /// It has run out (and was not started again).
    pub done: bool,
    pub snd: Sound,
    pub vol: u8,
}

impl Timer {
    /// What is left at `now`, ms.
    pub(crate) fn remaining(&self, now: i64) -> i64 {
        if self.run { (self.end - now).max(0) } else { self.left }
    }

    /// The play/pause button: pauses a running timer, resumes a paused one, starts a finished one again.
    pub(crate) fn toggle(&mut self, now: i64) {
        if self.done {
            self.restart(now);
        } else if self.run {
            self.left = self.remaining(now);
            self.run = false;
        } else {
            self.end = now + self.left;
            self.run = true;
        }
    }

    /// «+1:00»: a minute more; a finished timer runs again with that minute. The length grows when what is left outgrows it.
    pub(crate) fn plus_minute(&mut self, now: i64) {
        let l = self.remaining(now) + 60_000;
        self.total = self.total.max(l);
        self.left = l;
        self.end = now + l;
        self.run = self.run || self.done;
        self.done = false;
    }

    pub(crate) fn restart(&mut self, now: i64) {
        self.run = true;
        self.done = false;
        self.left = self.total;
        self.end = now + self.total;
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Stopwatch {
    pub run: bool,
    /// When it was started last (UTC ms).
    pub start: i64,
    /// What it had counted before that, ms.
    pub acc: i64,
    /// The time on the stopwatch at each lap, ms.
    pub laps: Vec<i64>,
}

impl Stopwatch {
    pub(crate) fn elapsed(&self, now: i64) -> i64 {
        self.acc + if self.run { (now - self.start).max(0) } else { 0 }
    }

    pub(crate) fn toggle(&mut self, now: i64) {
        if self.run {
            self.acc = self.elapsed(now);
            self.run = false;
        } else {
            self.start = now;
            self.run = true;
        }
    }

    pub(crate) fn lap(&mut self, now: i64) {
        if self.run {
            self.laps.push(self.elapsed(now));
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Each lap's own time, first lap first.
    pub(crate) fn lap_times(&self) -> Vec<i64> {
        self.laps.iter().enumerate().map(|(i, &t)| t - if i > 0 { self.laps[i - 1] } else { 0 }).collect()
    }

    /// The fastest and the slowest lap's index, once there are more than two laps.
    pub(crate) fn extremes(&self) -> Option<(usize, usize)> {
        let t = self.lap_times();
        if t.len() < 3 {
            return None;
        }
        let best = (0..t.len()).min_by_key(|&i| t[i])?;
        let worst = (0..t.len()).max_by_key(|&i| t[i])?;
        Some((best, worst))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Prefs {
    /// 12-hour clock (with AM / PM).
    pub h12: bool,
    /// Running timers read «4 min 12 s» instead of «04:12».
    pub words: bool,
    /// The week starts on Sunday.
    pub sun_first: bool,
    pub snd: Sound,
    pub vol: u8,
    pub fade: bool,
    pub snz: u8,
    /// The pill on the bar.
    pub bar: bool,
    /// Rings with sound in Do not disturb.
    pub dnd_ring: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { h12: false, words: false, sun_first: false, snd: Sound::Chime, vol: 70, fade: true, snz: 10, bar: true, dnd_ring: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Alarm,
    Timer,
}

/// Something ringing: what it is and how it sounds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Ring {
    pub kind: Kind,
    pub id: u32,
    pub label: String,
    /// An alarm's time of day; a timer's length in ms.
    pub h: u8,
    pub m: u8,
    pub total: i64,
    pub snd: Sound,
    pub vol: u8,
    pub fade: bool,
    pub snz: u8,
    /// When it began ringing (UTC ms).
    pub since: i64,
}

/// What was deleted last, for Undo, and where it stood.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Deleted {
    Alarm(Alarm, usize),
    Timer(Timer, usize),
}

/// Local time ↔ UTC. Local times are seconds from 1970-01-01 00:00 on the local calendar; UTC is milliseconds since the epoch.
pub(crate) trait Tz {
    fn to_utc(&self, local: i64) -> i64;
    fn to_local(&self, utc: i64) -> i64;
}

/// Days from 1970-01-01 to a civil date (Howard Hinnant's algorithm).
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day number.
pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The weekday of a day number, Monday = 0 (1970-01-01 was a Thursday).
pub(crate) fn weekday(day: i64) -> u8 {
    (day + 3).rem_euclid(7) as u8
}

/// The first local time strictly after `after` at which alarm `a` rings (its snooze aside).
pub(crate) fn next_local(a: &Alarm, after: i64) -> i64 {
    let (day, t) = (after.div_euclid(86_400), i64::from(a.h) * 3600 + i64::from(a.m) * 60);
    (0..8).map(|d| day + d).find(|&d| (d * 86_400 + t > after) && (a.days == ONCE || a.days & (1 << weekday(d)) != 0)).map_or(after + 86_400, |d| d * 86_400 + t)
}

/// The first ring of `a` after `now` (UTC ms), its snooze aside. Looked for from two hours earlier in local time, so that a
/// local hour lived twice (the clocks going back) or skipped is still found once.
pub(crate) fn next_utc(a: &Alarm, now: i64, tz: &dyn Tz) -> i64 {
    let mut l = tz.to_local(now) - 7200;
    for _ in 0..8 {
        let o = next_local(a, l);
        let u = tz.to_utc(o);
        if u > now {
            return u;
        }
        l = o;
    }
    i64::MAX
}

/// The next time anything of `a` rings: its own time when it is on, or its snooze.
pub(crate) fn alarm_next(a: &Alarm, now: i64, tz: &dyn Tz) -> Option<i64> {
    let own = a.on.then(|| next_utc(a, now, tz));
    match (own, a.snoozed) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, y) => x.or(y),
    }
}

/// Words for how long until something: «in 7 h 30 min», «in 2 d 3 h».
pub(crate) fn until(ms: i64) -> String {
    let mins = (ms.max(0) / 60_000) as i64;
    if mins < 1 {
        return t!("меньше чем через минуту", "in under a minute", ja: "1分以内", pt: "em menos de um minuto", zh: "不到一分钟后").to_string();
    }
    let (d, h, m) = (mins / 1440, (mins % 1440) / 60, mins % 60);
    let (ud, uh, um) = (t!("д", "d", ja: "日", pt: "d", zh: "天"), t!("ч", "h", ja: "時間", pt: "h", zh: "小时"), t!("мин", "min", ja: "分", pt: "min", zh: "分钟"));
    let close = matches!(winrust_common::lang!(), winrust_common::Lang::Ja | winrust_common::Lang::Zh);
    let mut parts = Vec::new();
    if d > 0 {
        parts.push(if close { format!("{d}{ud}") } else { format!("{d} {ud}") });
    }
    if h > 0 {
        parts.push(if close { format!("{h}{uh}") } else { format!("{h} {uh}") });
    }
    if m > 0 && d == 0 {
        parts.push(if close { format!("{m}{um}") } else { format!("{m} {um}") });
    }
    let p = parts.join(if close { "" } else { " " });
    tf!("через {}", "in {}", ja: "{}後", pt: "em {}", zh: "{}后", p)
}

/// A length: «04:12» (`h:mm:ss` from an hour) or in words, «4 min 12 s». Seconds round up, as a countdown shows them.
pub(crate) fn dur(ms: i64, words: bool) -> String {
    let sec = (ms.max(0) + 999) / 1000;
    let (h, m, s) = (sec / 3600, (sec % 3600) / 60, sec % 60);
    if !words {
        return if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") };
    }
    let close = matches!(winrust_common::lang!(), winrust_common::Lang::Ja | winrust_common::Lang::Zh);
    let (uh, um, us) = (t!("ч", "h", ja: "時間", pt: "h", zh: "小时"), t!("мин", "min", ja: "分", pt: "min", zh: "分钟"), t!("с", "s", ja: "秒", pt: "s", zh: "秒"));
    let one = |n: i64, u: &str| if close { format!("{n}{u}") } else { format!("{n} {u}") };
    let mut p = Vec::new();
    if h > 0 {
        p.push(one(h, uh));
    }
    if m > 0 {
        p.push(one(m, um));
    }
    if s > 0 && !(h > 0 && m > 0) {
        p.push(one(s, us));
    }
    if p.is_empty() { one(0, us) } else { p.join(if close { "" } else { " " }) }
}

/// What is typed into the timer's field: «25 min», «1h 30», «90s», «1:30», «1:00:00», «2,5 ч», «10分»; a bare number is minutes.
/// 0 when nothing could be read. Milliseconds.
pub(crate) fn parse_dur(s: &str) -> i64 {
    let x = s.trim().to_lowercase().replace(',', ".");
    if x.is_empty() {
        return 0;
    }
    let colon: Vec<&str> = x.split(':').collect();
    if colon.len() > 1 {
        let n: Vec<i64> = colon.iter().filter_map(|p| p.trim().parse().ok()).collect();
        return match (n.len() == colon.len(), n.as_slice()) {
            (true, [m, s]) if *s < 60 => (m * 60 + s) * 1000,
            (true, [h, m, s]) if *m < 60 && *s < 60 => (h * 3600 + m * 60 + s) * 1000,
            _ => 0,
        };
    }
    let mut total = 0.0f64;
    let mut any = false;
    let mut it = x.chars().peekable();
    loop {
        while it.peek().is_some_and(|c| !c.is_ascii_digit()) {
            let c = *it.peek().unwrap();
            if !c.is_whitespace() {
                return if any { (total * 1000.0).round() as i64 } else { 0 }; // a word with no number before it: not a length
            }
            it.next();
        }
        let mut num = String::new();
        while it.peek().is_some_and(|c| c.is_ascii_digit() || *c == '.') {
            num.push(it.next().unwrap());
        }
        if num.is_empty() {
            break;
        }
        let Ok(v) = num.parse::<f64>() else { return 0 };
        while it.peek().is_some_and(|c| c.is_whitespace()) {
            it.next();
        }
        let mut unit = String::new();
        while it.peek().is_some_and(|c| c.is_alphabetic()) {
            unit.push(it.next().unwrap());
        }
        let k = match unit.as_str() {
            "h" | "hr" | "hrs" | "hour" | "hours" | "ч" | "час" | "часа" | "часов" | "時間" | "時" | "小时" | "时" => 3600.0,
            "s" | "sec" | "secs" | "second" | "seconds" | "с" | "сек" | "seg" | "秒" => 1.0,
            "" | "m" | "min" | "mins" | "minute" | "minutes" | "м" | "мин" | "минут" | "минуты" | "分" | "分钟" => 60.0,
            _ => return 0,
        };
        total += v * k;
        any = true;
    }
    if any { (total * 1000.0).round() as i64 } else { 0 }
}

/// Everything there is: what the file keeps and what rings now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Store {
    pub alarms: Vec<Alarm>,
    pub timers: Vec<Timer>,
    pub sw: Stopwatch,
    pub prefs: Prefs,
    pub next_id: u32,
    /// The last time the store looked for what is due (UTC ms).
    pub checked: i64,
    /// What rings, the one shown first; the rest wait their turn.
    pub rings: Vec<Ring>,
    pub deleted: Option<Deleted>,
}

impl Store {
    pub(crate) fn new(now: i64) -> Self {
        Self { alarms: Vec::new(), timers: Vec::new(), sw: Stopwatch::default(), prefs: Prefs::default(), next_id: 1, checked: now, rings: Vec::new(), deleted: None }
    }

    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub(crate) fn alarm(&mut self, id: u32) -> Option<&mut Alarm> {
        self.alarms.iter_mut().find(|a| a.id == id)
    }

    pub(crate) fn timer(&mut self, id: u32) -> Option<&mut Timer> {
        self.timers.iter_mut().find(|t| t.id == id)
    }

    /// «New alarm»: once, at the next five minutes after `now`, with the default sound; it is on. Its id.
    pub(crate) fn add_alarm(&mut self, now: i64, tz: &dyn Tz) -> u32 {
        let l = tz.to_local(now);
        let n = ((l.rem_euclid(86_400) + 1 + 299) / 300) * 300 % 86_400;
        let id = self.id();
        let p = self.prefs.clone();
        self.alarms.push(Alarm { id, h: (n / 3600) as u8, m: ((n % 3600) / 60) as u8, on: true, days: ONCE, label: String::new(), snd: p.snd, vol: p.vol, fade: p.fade, snz: p.snz, snoozed: None });
        id
    }

    /// A timer of `ms` that starts at once, first in the list. Its id.
    pub(crate) fn add_timer(&mut self, ms: i64, now: i64) -> u32 {
        let id = self.id();
        let p = &self.prefs;
        self.timers.insert(0, Timer { id, label: String::new(), total: ms, left: ms, end: now + ms, run: true, done: false, snd: p.snd, vol: p.vol });
        id
    }

    pub(crate) fn delete_alarm(&mut self, id: u32) {
        if let Some(i) = self.alarms.iter().position(|a| a.id == id) {
            self.deleted = Some(Deleted::Alarm(self.alarms.remove(i), i));
            self.rings.retain(|r| !(r.kind == Kind::Alarm && r.id == id));
        }
    }

    pub(crate) fn delete_timer(&mut self, id: u32) {
        if let Some(i) = self.timers.iter().position(|t| t.id == id) {
            self.deleted = Some(Deleted::Timer(self.timers.remove(i), i));
            self.rings.retain(|r| !(r.kind == Kind::Timer && r.id == id));
        }
    }

    /// Puts back what was deleted last, where it stood. A timer that ran kept running meanwhile.
    pub(crate) fn undo(&mut self) {
        match self.deleted.take() {
            Some(Deleted::Alarm(a, i)) => self.alarms.insert(i.min(self.alarms.len()), a),
            Some(Deleted::Timer(t, i)) => self.timers.insert(i.min(self.timers.len()), t),
            None => {}
        }
    }

    /// Looks at what fell due since the last look: rings it (unless it is more than [`GRACE_MS`] late) and returns whether
    /// anything changed. A once-alarm switches off when its time comes; a timer ends.
    pub(crate) fn check(&mut self, now: i64, tz: &dyn Tz) -> bool {
        let last = self.checked;
        self.checked = now;
        if now <= last {
            return false; // the clock went back: nothing fell due
        }
        let mut changed = false;
        let mut rings = Vec::new();
        for a in &mut self.alarms {
            let mut at = None;
            if a.on {
                let u = next_utc(a, last, tz);
                if u <= now {
                    at = Some(u);
                    if a.days == ONCE {
                        a.on = false;
                    }
                }
            }
            if let Some(s) = a.snoozed.filter(|&s| s <= now) {
                a.snoozed = None;
                changed = true;
                if s > last {
                    at = Some(at.map_or(s, |x: i64| x.max(s)));
                }
            }
            if let Some(u) = at {
                changed = true;
                if now - u <= GRACE_MS {
                    rings.push(Ring { kind: Kind::Alarm, id: a.id, label: a.label.clone(), h: a.h, m: a.m, total: 0, snd: a.snd, vol: a.vol, fade: a.fade, snz: a.snz, since: now });
                }
            }
        }
        for t in &mut self.timers {
            if t.run && t.end <= now {
                t.run = false;
                t.done = true;
                t.left = 0;
                changed = true;
                if now - t.end <= GRACE_MS {
                    rings.push(Ring { kind: Kind::Timer, id: t.id, label: t.label.clone(), h: 0, m: 0, total: t.total, snd: t.snd, vol: t.vol, fade: false, snz: 1, since: now });
                }
            }
        }
        if !rings.is_empty() && self.rings.is_empty() {
            rings[0].since = now;
        }
        self.rings.extend(rings);
        changed
    }

    /// When something is due next (UTC ms): an alarm, a snooze, a timer's end.
    pub(crate) fn next_due(&self, now: i64, tz: &dyn Tz) -> Option<i64> {
        let a = self.alarms.iter().filter_map(|a| alarm_next(a, now, tz));
        let t = self.timers.iter().filter(|t| t.run).map(|t| t.end);
        a.chain(t).min()
    }

    /// The first ring is answered: «Stop». The next one waiting begins.
    pub(crate) fn stop(&mut self, now: i64) {
        if !self.rings.is_empty() {
            self.rings.remove(0);
        }
        if let Some(r) = self.rings.first_mut() {
            r.since = now;
        }
    }

    /// The first ring is put off: an alarm rings again in its snooze length, a timer runs one more minute. When it rings again
    /// (UTC ms), `None` when it cannot be put off.
    pub(crate) fn snooze(&mut self, now: i64) -> Option<i64> {
        let r = self.rings.first()?.clone();
        let at = match r.kind {
            Kind::Alarm if r.snz > 0 => {
                let at = now + i64::from(r.snz) * 60_000;
                self.alarm(r.id)?.snoozed = Some(at);
                at
            }
            Kind::Timer => {
                let t = self.timer(r.id)?;
                t.total = t.total.max(60_000);
                t.left = 60_000;
                t.end = now + 60_000;
                t.run = true;
                t.done = false;
                t.end
            }
            Kind::Alarm => return None,
        };
        self.stop(now);
        Some(at)
    }

    /// How loud the first ring is at `now`, 0..1 of full: its volume, rising from a quarter of it over [`FADE_MS`] with gradual volume.
    pub(crate) fn ring_volume(&self, now: i64) -> f32 {
        let Some(r) = self.rings.first() else { return 0.0 };
        let v = f32::from(r.vol) / 100.0;
        if !r.fade {
            return v;
        }
        let k = ((now - r.since).max(0) as f32 / FADE_MS as f32).min(1.0);
        v * (0.25 + 0.75 * k)
    }

    // -- the file

    /// The store as text: one line per thing, the label last on its line.
    pub(crate) fn save(&self) -> String {
        let b = |v: bool| u8::from(v);
        let p = &self.prefs;
        let mut s = format!(
            "winrust-alarms 1\r\nprefs h12={} words={} sun={} snd={} vol={} fade={} snz={} bar={} dnd={}\r\nnext {}\r\n",
            b(p.h12), b(p.words), b(p.sun_first), p.snd.code(), p.vol, b(p.fade), p.snz, b(p.bar), b(p.dnd_ring), self.next_id
        );
        for a in &self.alarms {
            s += &format!(
                "alarm id={} h={} m={} on={} days={} snd={} vol={} fade={} snz={} snoozed={} label={}\r\n",
                a.id, a.h, a.m, b(a.on), a.days, a.snd.code(), a.vol, b(a.fade), a.snz, a.snoozed.unwrap_or(0), one_line(&a.label)
            );
        }
        for t in &self.timers {
            s += &format!(
                "timer id={} total={} left={} end={} run={} done={} snd={} vol={} label={}\r\n",
                t.id, t.total, t.left, t.end, b(t.run), b(t.done), t.snd.code(), t.vol, one_line(&t.label)
            );
        }
        let laps: Vec<String> = self.sw.laps.iter().map(i64::to_string).collect();
        s += &format!("sw run={} start={} acc={} laps={}\r\n", b(self.sw.run), self.sw.start, self.sw.acc, laps.join(","));
        s
    }

    /// The store from its text; what cannot be read is left out (a damaged line loses that line only).
    pub(crate) fn load(text: &str, now: i64) -> Self {
        let mut s = Self::new(now);
        for line in text.lines() {
            let (head, label) = line.split_once(" label=").unwrap_or((line, ""));
            let mut words = head.split_whitespace();
            let kind = words.next().unwrap_or("");
            let kv: Vec<(&str, &str)> = words.filter_map(|w| w.split_once('=')).collect();
            let get = |k: &str| kv.iter().find(|x| x.0 == k).map(|x| x.1);
            let num = |k: &str| get(k).and_then(|v| v.parse::<i64>().ok());
            let byte = |k: &str, d: u8| get(k).and_then(|v| v.parse::<u8>().ok()).unwrap_or(d);
            let flag = |k: &str, d: bool| get(k).map_or(d, |v| v == "1");
            let snd = |d: Sound| get("snd").map_or(d, Sound::parse);
            match kind {
                "prefs" => {
                    let d = Prefs::default();
                    s.prefs = Prefs {
                        h12: flag("h12", d.h12),
                        words: flag("words", d.words),
                        sun_first: flag("sun", d.sun_first),
                        snd: snd(d.snd),
                        vol: byte("vol", d.vol).min(100),
                        fade: flag("fade", d.fade),
                        snz: byte("snz", d.snz),
                        bar: flag("bar", d.bar),
                        dnd_ring: flag("dnd", d.dnd_ring),
                    };
                }
                "next" => s.next_id = line[4..].trim().parse().unwrap_or(1),
                "alarm" => {
                    let (Some(id), Some(h), Some(m)) = (num("id"), num("h"), num("m")) else { continue };
                    if !(0..24).contains(&h) || !(0..60).contains(&m) {
                        continue;
                    }
                    s.alarms.push(Alarm {
                        id: id as u32,
                        h: h as u8,
                        m: m as u8,
                        on: flag("on", true),
                        days: byte("days", ONCE) & DAILY,
                        label: label.to_string(),
                        snd: snd(Sound::Chime),
                        vol: byte("vol", 70).min(100),
                        fade: flag("fade", true),
                        snz: byte("snz", 10),
                        snoozed: num("snoozed").filter(|&v| v > 0),
                    });
                }
                "timer" => {
                    let (Some(id), Some(total)) = (num("id"), num("total")) else { continue };
                    s.timers.push(Timer {
                        id: id as u32,
                        label: label.to_string(),
                        total,
                        left: num("left").unwrap_or(total),
                        end: num("end").unwrap_or(0),
                        run: flag("run", false),
                        done: flag("done", false),
                        snd: snd(Sound::Chime),
                        vol: byte("vol", 70).min(100),
                    });
                }
                "sw" => {
                    s.sw = Stopwatch {
                        run: flag("run", false),
                        start: num("start").unwrap_or(0),
                        acc: num("acc").unwrap_or(0),
                        laps: get("laps").map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default(),
                    };
                }
                _ => {}
            }
        }
        // ids are unique and new ones come after all of them, whatever the file said
        let top = s.alarms.iter().map(|a| a.id).chain(s.timers.iter().map(|t| t.id)).max().unwrap_or(0);
        s.next_id = s.next_id.max(top + 1);
        s
    }
}

/// A label on one line of the file: no line breaks or tabs.
pub(crate) fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Writes `text` to `path` so that a crash leaves the old file or the new one, never half of one.
pub(crate) fn write_atomic(path: &std::path::Path, text: &str) -> bool {
    let tmp = path.with_extension("tmp");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zone `off` hours east of UTC, with daylight saving time (one more hour) between two UTC instants.
    struct Zone {
        off: i64,
        dst: Option<(i64, i64)>,
    }

    impl Zone {
        fn shift(&self, utc: i64) -> i64 {
            self.off * 3600 + self.dst.map_or(0, |(a, b)| if utc >= a && utc < b { 3600 } else { 0 })
        }
    }

    impl Tz for Zone {
        fn to_local(&self, utc: i64) -> i64 {
            utc.div_euclid(1000) + self.shift(utc)
        }
        /// Like Windows: a local time that does not exist (spring forward) is read in standard time, one lived twice in
        /// daylight time (its first passing).
        fn to_utc(&self, local: i64) -> i64 {
            let std_guess = (local - self.off * 3600) * 1000;
            let dst_guess = std_guess - 3_600_000;
            if self.shift(dst_guess) == self.off * 3600 + 3600 { dst_guess } else { std_guess }
        }
    }

    const UTC: Zone = Zone { off: 0, dst: None };

    fn at(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 {
        days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60
    }

    fn ms(local: i64) -> i64 {
        local * 1000
    }

    fn alarm(h: u8, m: u8, days: u8) -> Alarm {
        Alarm { id: 1, h, m, on: true, days, label: "Work".into(), snd: Sound::Rise, vol: 70, fade: true, snz: 10, snoozed: None }
    }

    #[test]
    fn the_calendar_arithmetic() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 11)), (2026, 12, 11));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(weekday(days_from_civil(2026, 12, 11)), 4, "a Friday");
        assert_eq!(weekday(days_from_civil(2026, 11, 26)), 3, "a Thursday");
    }

    #[test]
    fn the_next_ring_across_days_and_repeat_presets() {
        let fri_0724 = at(2026, 12, 11, 7, 24);
        // weekdays at 7:30 on a Friday at 7:24: today; at 7:31 Friday: on Monday
        assert_eq!(next_local(&alarm(7, 30, WEEKDAYS), fri_0724), at(2026, 12, 11, 7, 30));
        assert_eq!(next_local(&alarm(7, 30, WEEKDAYS), at(2026, 12, 11, 7, 31)), at(2026, 12, 14, 7, 30));
        // weekends: Saturday; daily: tomorrow once today's has passed; once: the next 7:30 whatever the day
        assert_eq!(next_local(&alarm(7, 30, WEEKEND), at(2026, 12, 11, 7, 31)), at(2026, 12, 12, 7, 30));
        assert_eq!(next_local(&alarm(7, 30, DAILY), at(2026, 12, 11, 7, 30)), at(2026, 12, 12, 7, 30), "strictly after");
        assert_eq!(next_local(&alarm(7, 30, ONCE), at(2026, 12, 13, 8, 0)), at(2026, 12, 14, 7, 30));
        // one weekday: a week later when today's has passed
        assert_eq!(next_local(&alarm(7, 30, 1 << 4), at(2026, 12, 11, 7, 31)), at(2026, 12, 18, 7, 30));
        // midnight and the end of the year
        assert_eq!(next_local(&alarm(0, 0, DAILY), at(2026, 12, 31, 23, 59)), at(2027, 1, 1, 0, 0));
    }

    #[test]
    fn the_next_ring_across_daylight_saving_time() {
        // +1 h zone with DST from 2026-03-29 01:00 UTC (02:00 local jumps to 03:00) to 2026-10-25 01:00 UTC (03:00 back to 02:00)
        let z = Zone { off: 1, dst: Some((ms(at(2026, 3, 29, 1, 0)), ms(at(2026, 10, 25, 1, 0)))) };
        let a = alarm(7, 0, DAILY);
        // the evening before spring forward: tomorrow's 7:00 is 05:00 UTC (summer time), one hour sooner than a fixed offset says
        let eve = ms(at(2026, 3, 28, 21, 0));
        assert_eq!(next_utc(&a, eve, &z), ms(at(2026, 3, 29, 5, 0)));
        // the evening before fall back: tomorrow's 7:00 is 06:00 UTC (winter time)
        assert_eq!(next_utc(&a, ms(at(2026, 10, 24, 20, 0)), &z), ms(at(2026, 10, 25, 6, 0)));
        // an alarm in the hour lived twice (02:30) rings once: after its first passing the next is a day later
        let twice = alarm(2, 30, DAILY);
        let first = next_utc(&twice, ms(at(2026, 10, 24, 22, 0)), &z);
        assert_eq!(first, ms(at(2026, 10, 25, 0, 30)), "02:30 summer time");
        assert_eq!(next_utc(&twice, first, &z), ms(at(2026, 10, 26, 1, 30)), "not again at 02:30 winter time the same night");
        // an alarm in the hour skipped (02:30 on spring forward) still rings that night
        let skipped = next_utc(&twice, ms(at(2026, 3, 28, 22, 0)), &z);
        assert!(skipped > ms(at(2026, 3, 28, 22, 0)) && skipped <= ms(at(2026, 3, 29, 2, 0)), "{skipped}");
        // and the check rings it once across the night of fall back, looked at every minute
        let mut s = Store::new(ms(at(2026, 10, 24, 22, 0)));
        s.alarms.push(twice);
        let mut rang = 0;
        let mut t = ms(at(2026, 10, 24, 22, 0));
        while t < ms(at(2026, 10, 25, 4, 0)) {
            t += 60_000;
            s.check(t, &z);
            rang += s.rings.len();
            s.rings.clear();
        }
        assert_eq!(rang, 1);
    }

    #[test]
    fn a_twelve_hour_clock_and_the_new_alarm() {
        let mut s = Store::new(0);
        // 7:24:10 → the next five minutes: 7:25; 23:58 → 0:00
        let id = s.add_alarm(ms(at(2026, 12, 11, 7, 24) + 10), &UTC);
        let a = s.alarms.iter().find(|a| a.id == id).unwrap();
        assert_eq!((a.h, a.m, a.days, a.on), (7, 25, ONCE, true));
        let id = s.add_alarm(ms(at(2026, 12, 11, 23, 58)), &UTC);
        assert_eq!(s.alarms.iter().find(|a| a.id == id).map(|a| (a.h, a.m)), Some((0, 0)));
        assert_eq!(crate::ui::alarms_panel::clock_text(0, 5, true), ("12:05".to_string(), "AM"));
        assert_eq!(crate::ui::alarms_panel::clock_text(12, 0, true), ("12:00".to_string(), "PM"));
        assert_eq!(crate::ui::alarms_panel::clock_text(19, 30, true), ("7:30".to_string(), "PM"));
        assert_eq!(crate::ui::alarms_panel::clock_text(7, 5, false), ("07:05".to_string(), ""));
        // the hour stepper of a 12-hour clock stays in its half of the day
        assert_eq!(crate::ui::alarms_panel::step_hour(11, 1, true), 0);
        assert_eq!(crate::ui::alarms_panel::step_hour(23, 1, true), 12);
        assert_eq!(crate::ui::alarms_panel::step_hour(0, -1, false), 23);
    }

    #[test]
    fn ringing_snoozing_and_missed_rings() {
        let t0 = ms(at(2026, 12, 11, 7, 0));
        let mut s = Store::new(t0);
        s.alarms.push(alarm(7, 30, ONCE));
        assert_eq!(s.next_due(t0, &UTC), Some(ms(at(2026, 12, 11, 7, 30))));
        assert!(!s.check(t0 + 60_000, &UTC) && s.rings.is_empty());
        // at 7:30:00.2 it rings, and a once-alarm switches off
        let ring_at = ms(at(2026, 12, 11, 7, 30)) + 200;
        assert!(s.check(ring_at, &UTC));
        assert_eq!(s.rings.len(), 1);
        assert!(!s.alarms[0].on);
        // gradual volume: a quarter at first, all of it after FADE_MS
        assert!((s.ring_volume(ring_at) - 0.7 * 0.25).abs() < 1e-4);
        assert!((s.ring_volume(ring_at + FADE_MS) - 0.7).abs() < 1e-4);
        // snooze: again in ten minutes, even though it is off
        assert_eq!(s.snooze(ring_at), Some(ring_at + 600_000));
        assert!(s.rings.is_empty());
        assert_eq!(s.next_due(ring_at, &UTC), Some(ring_at + 600_000));
        s.check(ring_at + 600_000, &UTC);
        assert_eq!(s.rings.len(), 1);
        assert_eq!(s.alarms[0].snoozed, None);
        s.stop(ring_at + 600_000);
        assert!(s.rings.is_empty());
        // no snooze: cannot be put off
        s.alarms[0].snz = 0;
        s.alarms[0].on = true;
        s.check(ms(at(2026, 12, 12, 7, 30)), &UTC);
        assert_eq!(s.snooze(ms(at(2026, 12, 12, 7, 30))), None);
        // the PC slept over the alarm: three minutes late it rings, twenty minutes late it does not (and still switches off)
        for (late, rings) in [(3, 1), (20, 0)] {
            let mut s = Store::new(t0);
            s.alarms.push(alarm(7, 30, ONCE));
            s.check(ms(at(2026, 12, 11, 7, 30 + late)), &UTC);
            assert_eq!((s.rings.len(), s.alarms[0].on), (rings, false), "{late} min late");
        }
        // a clock set back finds nothing due
        let mut s = Store::new(t0);
        s.alarms.push(alarm(7, 30, DAILY));
        assert!(!s.check(t0 - 3_600_000, &UTC));
        assert!(s.rings.is_empty());
    }

    #[test]
    fn timers_pause_resume_and_plus_a_minute() {
        let mut s = Store::new(0);
        let id = s.add_timer(300_000, 1000);
        let t = s.timer(id).unwrap();
        assert_eq!(t.remaining(1000 + 108_000), 192_000);
        t.toggle(1000 + 108_000); // pause with 3:12 left
        assert!(!t.run);
        assert_eq!(t.remaining(999_999), 192_000, "a paused timer keeps what was left");
        t.toggle(500_000); // resume
        assert_eq!(t.end, 500_000 + 192_000);
        t.plus_minute(500_000);
        assert_eq!((t.remaining(500_000), t.total), (252_000, 300_000));
        // +1:00 with more left than the length: the length grows
        t.plus_minute(500_000);
        t.plus_minute(500_000);
        assert_eq!((t.remaining(500_000), t.total), (372_000, 372_000));
        // it runs out: rings and is done; +1:00 makes it run again
        let end = t.end;
        assert!(s.check(end + 10, &UTC));
        let t = s.timer(id).unwrap();
        assert!(t.done && !t.run && t.remaining(end + 10) == 0);
        assert_eq!(s.rings[0].kind, Kind::Timer);
        // «+1 min» on the ringing card
        assert_eq!(s.snooze(end + 10), Some(end + 10 + 60_000));
        let t = s.timer(id).unwrap();
        assert!(t.run && !t.done);
        // the play button of a finished timer starts it again from its length
        t.run = false;
        t.done = true;
        t.toggle(2_000_000);
        assert!(t.run && t.end == 2_000_000 + t.total);
    }

    #[test]
    fn laps_fastest_and_slowest() {
        let mut sw = Stopwatch::default();
        sw.lap(100); // not running: no lap
        assert!(sw.laps.is_empty());
        sw.toggle(0);
        for t in [41_200, 83_900, 121_800, 160_500] {
            sw.lap(t);
        }
        assert_eq!(sw.lap_times(), vec![41_200, 42_700, 37_900, 38_700]);
        assert_eq!(sw.extremes(), Some((2, 1)));
        sw.toggle(185_300);
        assert_eq!(sw.elapsed(999_999), 185_300);
        // two laps are not enough to call one the best
        let mut two = Stopwatch { laps: vec![1000, 3000], ..Stopwatch::default() };
        assert_eq!(two.extremes(), None);
        two.reset();
        assert_eq!(two, Stopwatch::default());
    }

    #[test]
    fn durations_written_and_read() {
        assert_eq!(dur(252_000, false), "04:12");
        assert_eq!(dur(3_725_000, false), "1:02:05");
        assert_eq!(dur(251_100, false), "04:12", "seconds round up");
        assert_eq!(dur(252_000, true), "4 мин 12 с");
        assert_eq!(dur(5_400_000, true), "1 ч 30 мин");
        assert_eq!(dur(0, true), "0 с");
        assert_eq!(until(27_000_000), "через 7 ч 30 мин");
        assert_eq!(until(30_000), "меньше чем через минуту");
        assert_eq!(until(2 * 86_400_000 + 3 * 3_600_000 + 5 * 60_000), "через 2 д 3 ч");
        for (s, sec) in [
            ("25 min", 1500),
            ("25", 1500),
            ("1h 30", 5400),
            ("90s", 90),
            ("1:30", 90),
            ("1:00:00", 3600),
            ("2,5 ч", 9000),
            ("10 мин", 600),
            ("7 мин", 420),
            ("1ч30м", 5400),
            ("10分", 600),
            ("1時間", 3600),
            ("", 0),
            ("abc", 0),
            ("1:75", 0),
            ("5 parsecs", 0),
        ] {
            assert_eq!(parse_dur(s), sec * 1000, "{s:?}");
        }
    }

    #[test]
    fn delete_and_undo_keep_the_place() {
        let mut s = Store::new(0);
        for _ in 0..3 {
            s.add_alarm(0, &UTC);
        }
        let mid = s.alarms[1].id;
        s.delete_alarm(mid);
        assert_eq!(s.alarms.len(), 2);
        s.undo();
        assert_eq!(s.alarms[1].id, mid);
        let t = s.add_timer(60_000, 0);
        s.delete_timer(t);
        assert!(s.timers.is_empty());
        s.undo();
        assert_eq!(s.timers[0].id, t);
    }

    #[test]
    fn the_file_round_trip() {
        let mut s = Store::new(5);
        s.prefs = Prefs { h12: true, words: true, sun_first: true, snd: Sound::Radar, vol: 35, fade: false, snz: 15, bar: false, dnd_ring: true };
        s.alarms.push(Alarm { label: "Work = early label=x".into(), snoozed: Some(123), ..alarm(7, 30, WEEKDAYS) });
        s.alarms.push(Alarm { id: 2, on: false, label: String::new(), ..alarm(23, 0, DAILY) });
        s.add_timer(300_000, 1000);
        s.timers[0].label = "Tea\nwith\tmilk".into();
        s.sw = Stopwatch { run: true, start: 77, acc: 5, laps: vec![41_200, 83_900] };
        let back = Store::load(&s.save(), 5);
        let mut want = s.clone();
        want.timers[0].label = "Tea with milk".into();
        want.next_id = 3; // alarm 2 was added by hand past the counter: the file's reader moves it on
        assert_eq!(back, want);
        // a damaged line costs that line only; a new store from nothing has no alarms
        let text = s.save().replace("alarm id=2 h=23", "alarm id=2 h=99");
        assert_eq!(Store::load(&text, 5).alarms.len(), 1);
        assert_eq!(Store::load("", 5), Store::new(5));
        // the next id is past every id in the file
        assert!(Store::load("alarm id=40 h=1 m=2\r\n", 0).next_id > 40);
    }

    #[test]
    fn the_file_is_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("topbar-alarms-test-{}", std::process::id()));
        let path = dir.join("alarms.txt");
        assert!(write_atomic(&path, "one"));
        assert!(write_atomic(&path, "two"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert!(!path.with_extension("tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
