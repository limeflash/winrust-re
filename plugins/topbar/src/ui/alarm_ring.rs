//! topbar: the card of a ring (the design's `.rg`): what rings, Snooze (or «+1 min» for a timer) and Stop, at the top of the
//! screen. It does not take the focus and does not close when another window is clicked; the bar opens it when something
//! starts ringing and closes it when nothing rings any more.
use super::anim::SNAP;
use super::gfx::{Align, Canvas, Font, Gfx, Rect, Rgba};
use super::panel::{Along, Button, Content, Cx, Entry, Frame, Id, Look, Origin, Place, Pose, Shadow};
use crate::alarms::{self as al, Kind, Ring};
use crate::alarms_live as live;
use winrust_ui::widgets::look;

const W: f32 = 400.0;
const H: f32 = 130.0;
const SNOOZE: i32 = 1;
const STOP: i32 = 2;

const T1: Rgba = Rgba::hex(0xeceef4);
const T3: Rgba = Rgba::hex(0x8a90a2);

pub struct RingCard {
    /// What rings, read again every frame (the next one in the queue takes its place after Stop).
    ring: Option<Ring>,
    h12: bool,
}

impl RingCard {
    #[must_use]
    pub fn new() -> Self {
        let mut me = Self { ring: None, h12: false };
        me.read();
        me
    }

    fn read(&mut self) {
        (self.ring, self.h12) = live::with(|s| (s.rings.first().cloned(), s.prefs.h12));
    }

    fn can_snooze(&self) -> bool {
        self.ring.as_ref().is_some_and(|r| r.kind == Kind::Timer || r.snz > 0)
    }

    fn buttons(&self) -> (Option<Rect>, Rect) {
        let y = 14.0 + 48.0 + 14.0;
        if self.can_snooze() {
            let w = (W - 28.0 - 8.0) / 2.0;
            (Some(Rect::new(14.0, y, w, 40.0)), Rect::new(14.0 + w + 8.0, y, w, 40.0))
        } else {
            (None, Rect::new(14.0, y, W - 28.0, 40.0))
        }
    }
}

impl Content for RingCard {
    fn id(&self) -> Id {
        Id::Ring
    }

    fn look(&self) -> Look {
        Look::glass(22.0, 0.92, Shadow { dy: 24.0, blur: 60.0, color: Rgba::css(0, 0, 0, 0.55) })
    }

    fn entry(&self) -> Entry {
        // `al_rgIn`: down from 24 px above and from .96, .38 s
        Entry { from: Pose { opacity: 0.0, dx: 0.0, dy: -24.0, k: 0.96, clip: None }, dur: 380, ease: SNAP, origin: Origin::Frac(0.5, 0.0) }
    }

    fn place(&self) -> Place {
        Place { along: Along::Top(16.0), gap: 0.0 }
    }

    fn size(&mut self, _g: &mut Gfx) -> (f32, f32) {
        (W, H)
    }

    fn modal(&self) -> bool {
        true
    }

    fn activates(&self) -> bool {
        false
    }

    fn pulse(&self) -> u32 {
        33
    }

    fn escape(&mut self) -> bool {
        true // Esc does not silence an alarm by accident; Stop does
    }

    fn draw(&mut self, c: &mut Canvas<'_>, f: &mut Frame<'_>) {
        self.read();
        let Some(r) = self.ring.clone() else { return };
        let a = look::accent();
        let now = f.now;
        let timer = r.kind == Kind::Timer;
        // the glyph in its tile, two rings spreading from it (`al_rgw`) and the bell rocking (`al_rgb`)
        let tile = Rect::new(14.0, 14.0, 48.0, 48.0);
        for delay in [0, 900] {
            let t = ((now + 1800 - delay) % 1800) as f32 / 1800.0;
            let e = 1.0 - (1.0 - t).powi(2);
            let k = 1.0 + 0.7 * e;
            let g = Rect::new(tile.cx() - 24.0 * k, tile.cy() - 24.0 * k, 48.0 * k, 48.0 * k);
            c.ring(g.inset(-1.0), 16.0 * k + 1.0, 2.0, a.alpha(0.6 * 0.8 * (1.0 - e)));
        }
        c.fill(tile, 16.0, a.alpha(0.24));
        let ph = (now % 900) as f32 / 900.0;
        let turn = -12.0 * (ph * std::f32::consts::TAU).cos();
        let glyph = if timer { super::icons::TIMER } else { super::icons::ALARM };
        // rocking about the top of the glyph (`transform-origin: 50% 10%`)
        let pivot = (tile.cx(), tile.cy() - 12.0 + 2.4);
        c.rotated(pivot.0, pivot.1, turn, |c| c.icon(glyph, (tile.cx(), tile.cy()), 24.0, 1.9, a.accent_text(), 0.0));
        // the text
        let name = if r.label.is_empty() { None } else { Some(r.label.as_str()) };
        let (title, sub) = if timer {
            let t = t!("Таймер завершён", "Timer finished", ja: "タイマーが終了しました", pt: "Timer concluído", zh: "计时器已结束");
            (name.map_or(t.to_string(), |n| format!("{t} · {n}")), al::dur(r.total, true))
        } else {
            let word = t!("Будильник", "Alarm", ja: "アラーム", pt: "Alarme", zh: "闹钟");
            (name.unwrap_or(word).to_string(), format!("{} · {word}", super::alarms_panel::clock_line(r.h, r.m, self.h12)))
        };
        let tx = 14.0 + 48.0 + 14.0;
        let tw = W - tx - 14.0 - 14.0 - 21.0;
        c.text_fit(&title, Rect::new(tx, 38.0 - 21.0, tw, 20.0), Font::new(16.0, 600), T1, Align::Start);
        c.text_fit(&sub, Rect::new(tx, 38.0 + 3.0, tw, 16.0), Font::new(12.5, 400), T3, Align::Start);
        super::alarms_panel::eq(c, Rect::new(W - 14.0 - 21.0, 38.0 - 10.0, 21.0, 20.0), a.accent_text(), 4, 3.0, now);
        // the buttons
        let (snooze, stop) = self.buttons();
        if let Some(s) = snooze {
            let h = f.hover(SNOOZE, 150, SNAP);
            c.fill(s, 13.0, Rgba::white(0.09 + 0.04 * h));
            let label = if timer { format!("+1 {}", t!("мин", "min", ja: "分", pt: "min", zh: "分钟")) } else { tf!("Отложить на {} мин", "Snooze {} min", ja: "{} 分後に再通知", pt: "Adiar {} min", zh: "{} 分钟后提醒", r.snz) };
            c.text_fit(&label, s.inset(8.0), Font::new(13.0, 600), T1, Align::Center);
        }
        let h = f.hover(STOP, 150, SNAP);
        c.fill(stop, 13.0, a.accent_fill().mix(Rgba::pure_white(1.0), 0.1 * h));
        c.text(t!("Выключить", "Stop", ja: "停止", pt: "Parar", zh: "停止"), stop, Font::new(13.0, 600), Rgba::pure_white(1.0), Align::Center);
    }

    fn hit(&self, x: f32, y: f32) -> Option<i32> {
        let (snooze, stop) = self.buttons();
        if snooze.is_some_and(|r| r.contains(x, y)) {
            Some(SNOOZE)
        } else if stop.contains(x, y) {
            Some(STOP)
        } else {
            None
        }
    }

    fn click(&mut self, id: i32, b: Button, cx: &mut Cx) {
        if b != Button::Left {
            return;
        }
        // the answer runs once the card is gone: it may open the next ring's card
        cx.close_then(move || live::answer(id == SNOOZE));
    }
}
