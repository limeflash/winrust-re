//! topbar: a frame of a bar: the view and the live state gathered from the program, drawn and put on screen, and a repaint
//! only when something shown changed (split out of main.rs; shares its items through `super::*`).
use super::*;

/// Repaints only when something shown changed; `tick`: every 10th tick anyway as a safety net.
pub(crate) unsafe fn repaint_if_changed(hwnd: HWND, tick: bool) {
    let (last, quiet) = SIG.get();
    let s = view_sig();
    if s != last || (tick && quiet >= 10) {
        SIG.set((s, 0));
        let _ = hwnd;
        bars::invalidate_all();
    } else if tick {
        SIG.set((s, quiet + 1));
    }
}

/// The mode changed (the Dark style tile, or Windows itself): the bar and whatever is open are painted again in it.
pub(crate) unsafe fn theme_changed() {
    bars::invalidate_all();
    ui::panel::refresh();
    ui::notice_pop::changed(None);
}

/// Hash of everything the bar paints from polled state.
unsafe fn view_sig() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    BTNS.with_borrow(|b| b.iter().for_each(|b| (b.pin, b.icon as usize, b.wins.iter().map(|&w| (w as usize, IsIconic(w))).collect::<Vec<_>>()).hash(&mut h)));
    // what each bar shows of them: a window moving to the other monitor moves its button
    bars::all().iter().for_each(|b| b.btns.borrow().iter().for_each(|x| (x.idx, x.wins.iter().map(|&w| w as usize).collect::<Vec<_>>()).hash(&mut h)));
    (GetForegroundWindow() as usize, BAT.get(), VOL.get(), WIFI.get(), INET.get(), EXPLORER_UP.load(Relaxed), clock_texts(), lang_name()).hash(&mut h);
    notify::with(|s| (s.badge(), s.dnd())).hash(&mut h);
    TAPPS.with_borrow(|t| t.iter().for_each(|x| (x.hwnd as usize, x.uid, x.icon as usize, x.hidden, &x.tip).hash(&mut h)));
    // the widgets and the other monitors' tray: their switches, and the programs chosen for that tray
    {
        use i18n::style::{CPU_WIDGET, LOAD_GRAPH, RAM_WIDGET, TRAY_OTHER_MONITORS};
        let tray2 = TRAY_OTHER_MONITORS.get();
        (CPU_WIDGET.get(), RAM_WIDGET.get(), LOAD_GRAPH.get(), tray2, tray2.then(picks)).hash(&mut h);
    }
    h.finish()
}

unsafe fn clock_texts() -> (String, String) {
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    let (mut a, mut b) = ([0u16; 40], [0u16; 40]);
    let n = GetTimeFormatW(0x0400, 2, &t, null(), a.as_mut_ptr(), 40).max(1) as usize - 1; // LOCALE_USER_DEFAULT, TIME_NOSECONDS
    let m = GetDateFormatW(0x0400, 1, &t, null(), b.as_mut_ptr(), 40).max(1) as usize - 1; // DATE_SHORTDATE
    (String::from_utf16_lossy(&a[..n]), String::from_utf16_lossy(&b[..m]))
}

/// What `bar` shows now, gathered from the program's state.
unsafe fn build_view(bar: &bars::BarCx) -> barui::View {
    let s = bar.scale.get();
    let fg = GetForegroundWindow();
    let apps = {
        let shown = bar.btns.borrow();
        BTNS.with_borrow(|btns| {
            shown
                .iter()
                .filter_map(|bb| btns.get(bb.idx).map(|b| (b, &bb.wins)))
                .map(|(b, wins)| {
                    let ic = match b.pin {
                        Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                        None => b.icon,
                    };
                    let ic = if ic.is_null() { wins.first().map_or(ic, |&w| icon_of(w)) } else { ic }; // a pin whose icon failed to load (#91)
                    let active = wins.contains(&fg);
                    let flash = !active && FLASH.with_borrow(|f| wins.iter().any(|w| f.contains(w))); // lit until it is activated
                    barui::AppView { icon: wicon(ic), wins: wins.len(), active, flash, color: icon_color(ic) }
                })
                .collect()
        })
    };
    let full = bar.full();
    // a lighter bar shows the icons chosen for the other monitors, when the settings say so
    let tray2 = !full && i18n::style::TRAY_OTHER_MONITORS.get();
    let (tray, blink) = if full || tray2 {
        let idx = if full { bar_idx() } else { tray2_idx() };
        let tick = windows_sys::Win32::System::SystemInformation::GetTickCount();
        TAPPS.with_borrow(|t| (idx.iter().map(|&i| wicon(t[i].icon)).collect(), idx.iter().map(|&i| tray2 && blinks(t[i].changed, tick)).collect()))
    } else {
        (Vec::new(), Vec::new())
    };
    let (time, date) = clock_texts();
    let (bat, ac) = BAT.get();
    let (vol, muted) = VOL.get();
    let mon = bar.mon.get();
    barui::View {
        style: style(),
        side: i18n::style::side(),
        size: i18n::style::bar_size(),
        align_left: i18n::style::align_left(),
        start_left: i18n::style::start_left(),
        screen: (mon.w() as f32 / s, mon.h() as f32 / s),
        full,
        op: i18n::style::bar_opacity() as f32 / 100.0,
        apps,
        tray,
        battery: (bat >= 0).then_some((bat, ac)),
        vol: (if vol < 0 { 50 } else { vol }, muted),
        net: match net() {
            Link::Wifi(q) => barui::Net::Wifi(q),
            Link::NoInternet(q) => barui::Net::NoInternet(q),
            Link::Cable => barui::Net::Cable,
            Link::Offline => barui::Net::Offline,
        },
        lang: lang_name(),
        time,
        date,
        unread: notify::with(|s| s.badge()).unwrap_or(0),
        dnd: notify::with(|s| s.dnd()),
        rec: if full { snip::rec_time() } else { None },
        alarm: if full { alarms_live::pill() } else { None },
        desk_on: desk_on_for(bar),
        // the load capsule is the main bar's alone
        mon: if bar.main { load::segs(i18n::style::CPU_WIDGET.get(), i18n::style::RAM_WIDGET.get()) } else { Vec::new() },
        mon_graph: i18n::style::LOAD_GRAPH.get(),
        tray2,
        blink,
    }
}

/// The pointer and the open panels, as `bar` shows them: a button is lit on the bar the open panel came from only.
unsafe fn build_live(bar: &bars::BarCx) -> barui::Live {
    // the centre is the calendar's: open, it has seen what arrived (and the pop-ups are gone); closed, it has been seen
    let cal = ui::panel::is_open(ui::panel::Id::Cal);
    if notify::with(|s| s.centre_open()) != cal {
        notify::with(|s| if cal { s.open_centre() } else { s.close_centre() });
        ui::notice_pop::changed(None);
    }
    let now = now_ms();
    let (pk, pt) = bar.press.get();
    let lit = bars::lit(bar);
    let open = |id| lit && ui::panel::is_open(id);
    barui::Live {
        now,
        hot: bar.hot.get(),
        press: if now.saturating_sub(pt) < 220 { pk } else { NONE },
        gear: open(ui::panel::Id::Bar),
        start: open(ui::panel::Id::Start),
        search: open(ui::panel::Id::Search),
        qs: open(ui::panel::Id::Qs),
        cal: lit && cal,
        alarm: open(ui::panel::Id::Alarms),
        lang: open(ui::panel::Id::Lang),
        tray: open(ui::panel::Id::Tray),
        task: open(ui::panel::Id::Task),
        jump: if open(ui::panel::Id::Jump) { JL_KEY.get() } else { None },
        hidden: (bar.fs.get() && !bar.fs_peek.get().out()) || (i18n::style::autohide() && bar.desk_hide.get()),
        drag: carried_button(bar),
    }
}

/// Draws one frame of a bar (and of its shadow) and puts it on screen; asks for the next one while anything moves.
/// Everything that wants the bar redrawn invalidates it, WM_PAINT lands here.
pub(crate) unsafe fn redraw(hwnd: HWND) {
    let Some(bar) = bars::of(hwnd) else { return };
    let live = build_live(&bar); // first: it tells the notifications whether their centre is open, and the badge follows
    let view = build_view(&bar);
    let Some(p) = bar.ui.borrow_mut().as_mut().map(|b| b.frame(&view, &live)) else { return };
    let shadow = bar.shadow;
    // what pulses by itself (a segment under high load, a blinking tray icon) is drawn ten times a second, not at every refresh,
    // and not at all while the bar is slid away
    let pulse = p.pulse && !p.gone;
    if bar.pulse.replace(pulse) != pulse {
        if pulse { SetTimer(hwnd, PULSE_TIMER, 100, None); } else { KillTimer(hwnd, PULSE_TIMER); }
    }
    if p.gone {
        ShowWindow(hwnd, SW_HIDE); // not just moved away: a hidden bar cannot cover a game
        ShowWindow(shadow, SW_HIDE);
        pacing::set(hwnd as isize, false);
        return;
    }
    if let Some(b) = bar.ui.borrow().as_ref() {
        b.present(whwnd(hwnd), whwnd(shadow));
    }
    if IsWindowVisible(hwnd) == 0 {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    // the shadow of the floating styles stands right under the bar; the flat style has none
    // (backdrop-filter: blur(30px) saturate(1.4) of the mockup would be a third, "glass" window here, behind the bar)
    if p.shadow.is_some() {
        if IsWindowVisible(shadow) == 0 {
            ShowWindow(shadow, SW_SHOWNOACTIVATE);
        }
        SetWindowPos(shadow, hwnd, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    } else {
        ShowWindow(shadow, SW_HIDE);
    }
    pacing::set(hwnd as isize, p.busy || live.press != NONE);
}

/// The timer of a bar on which something pulses by itself (see `redraw`).
pub(crate) const PULSE_TIMER: usize = 14;
