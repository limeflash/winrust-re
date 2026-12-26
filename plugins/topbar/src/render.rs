//! `topbar --render <file.png> [classic|floating|dock] [bottom|left|right] [0|1|2] [hover=<element>] [press=<element>]
//! [open=gear|start|qs|clock|tray|lang] [scale=1.25] [op=85] [battery] [batt=<percent>] [charging] [tray=2] [apps=8] [drag=<app>,<app>,<t>] [icon=<16|20|24|28|32>]`
//!
//! Draws one frame of the bar through the same renderer as the real one, with the mockup's fake buttons (8 apps, the focused
//! one lit), onto a plain backdrop, and writes the strip around it to a PNG. It never touches the system taskbar and creates
//! no window, so it is safe to run next to the user's desktop. `<element>` is a name (gear, search, taskview, start, chevron,
//! lang, wifi, volume, battery, restart, power, clock) or the number of an app button (1..).
//! `drag=<app>,<app>,<t>` shows an app button (0..) picked up and carried `t` (0..1) of the way to another's place.
//! `desk=<n>` shows the buttons as they are on desktop `n` (1..) of the bar's own demo desktops (`desks_demo`): the pinned apps
//! stay, each with the windows it has on that desktop.
//! `cpu=<percent>` and `ram=<percent>` show the load capsule's segments (the mockup's made-up minute that ends there; 85 and
//! more is high load), `graph` draws them as bars, `hover=cpu|ram` lights one. `second tray2=<n>` is a lighter bar with `n` (0..4)
//! of the other monitors' tray icons and its arrow, `blink=<i>` has icon `i` (0..) blinking and `t=<ms>` says how far into its
//! second the flicker is (`open=tray` lights the arrow). `nocombine` gives every window a button of its own (the setting "never
//! combine"): the demo's two windows of the file manager and three of Edge stand side by side. `ime=native|alpha` is the language
//! button of a Chinese layout whose input method types hanzi or plain letters.
//! `glass[=clear|reg|thick]` is the glass material at that density, `tint=bar|light|dark` its colour, `norim` takes the lit edge away
//! and `solid` is the fallback (nothing blurs behind the bar); `wall=prism|dusk|sea|hills|main` puts a picture behind the bar, and the
//! picture's own blur stands in for the system's (`glass_backdrop`). `topbar --bench glass` times the glass bar's frames.
use super::*;
use ui::bar::Net;
use ui::quick_popup as qp;
use winrust_common::style::{Side, Style};

mod demo;
mod island;
pub(crate) use demo::*;
pub(crate) use island::{demo_facts, demo_track, render_island};

/// Three windows far off the screen (a panel or the bar, its shadow, the scrim) and the per-frame timings of what the live UI
/// does with its surfaces: composed windows (the live path) or, with `ulw`, layered ones.
struct Bench {
    win: [HWND; 3],
    draw: Vec<f64>,
    end: Vec<f64>,
    present: Vec<f64>,
    total: Vec<f64>,
    /// What the GPU still needed after the CPU was done (composed windows only; a layered frame waits for it in `end`).
    gpu: Vec<f64>,
}

impl Bench {
    unsafe fn new() -> Self {
        let make = |ex: u32| {
            let h = CreateWindowExW(ex | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(), WS_POPUP, -5000, -5000, 1, 1, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!h.is_null(), "benchmark window creation failed: {}", GetLastError());
            h
        };
        let (a, b, c) = (make(ui::gfx::window_ex()), make(ui::gfx::window_ex_through()), make(ui::gfx::window_ex_through()));
        ui::gfx::through(whwnd(b));
        ui::gfx::through(whwnd(c));
        for h in [a, b, c] {
            ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        Self { win: [a, b, c], draw: Vec::new(), end: Vec::new(), present: Vec::new(), total: Vec::new(), gpu: Vec::new() }
    }

    fn record(&mut self, elapsed: std::time::Duration, end: std::time::Duration, present: std::time::Duration, gpu: std::time::Duration) {
        self.gpu.push(gpu.as_secs_f64() * 1000.0);
        self.draw.push(elapsed.saturating_sub(end).as_secs_f64() * 1000.0);
        self.end.push(end.as_secs_f64() * 1000.0);
        self.present.push(present.as_secs_f64() * 1000.0);
        self.total.push((elapsed + present).as_secs_f64() * 1000.0);
    }

    /// Puts `surface` on window `slot` (0 the panel or bar, 1 its shadow, 2 the scrim) as the live UI does.
    fn show(&self, slot: usize, surface: &ui::gfx::Surface, alpha: u8) {
        assert!(surface.present(whwnd(self.win[slot]), -5000, -5000, alpha), "presenting a frame failed in benchmark");
    }

    fn report(&mut self, name: &str) {
        fn stats(v: &mut [f64]) -> (f64, f64, f64) {
            v.sort_by(f64::total_cmp);
            (v.iter().sum::<f64>() / v.len() as f64, v[(v.len() * 95).div_ceil(100) - 1], v[v.len() - 1])
        }
        let (a, b, c, t, g) = (stats(&mut self.draw), stats(&mut self.end), stats(&mut self.present), stats(&mut self.total), stats(&mut self.gpu));
        let (ws, private) = memory();
        println!("{name:13} | {:6.3} {:6.3} {:7.3} | {:6.3} {:6.3} {:7.3} | {:6.3} {:6.3} {:7.3} | {:6.3} {:6.3} {:7.3} | {:6.3} {:6.3} {:7.3} | {ws:4.0} {private:4.0}", a.0, a.1, a.2, b.0, b.1, b.2, c.0, c.1, c.2, t.0, t.1, t.2, g.0, g.1, g.2);
    }
}

impl Drop for Bench {
    fn drop(&mut self) { unsafe { for h in self.win { DestroyWindow(h); } } }
}

/// This process's working set and private bytes, MB.
pub(crate) fn memory() -> (f64, f64) {
    // SAFETY: a plain query into a local.
    unsafe {
        let mut c: windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS = zeroed();
        c.cb = size_of::<windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS>() as u32;
        windows_sys::Win32::System::ProcessStatus::K32GetProcessMemoryInfo(windows_sys::Win32::System::Threading::GetCurrentProcess(), &mut c, c.cb);
        (c.WorkingSetSize as f64 / 1_048_576.0, c.PagefileUsage as f64 / 1_048_576.0)
    }
}

pub(crate) unsafe fn bench() {
    // %TEMP%, not the working directory: %ProgramData% is redirected below and drivers write there too (NVIDIA's umdlogs)
    let scratch = std::env::temp_dir().join(format!("topbar-bench-{}", std::process::id()));
    std::fs::create_dir(&scratch).expect("create benchmark scratch directory");
    // The benchmark is a separate process; all settings writes stay in its private scratch directory.
    // SAFETY: single-threaded here, before any other thread exists that could read the environment.
    unsafe { std::env::set_var("ProgramData", &scratch) };
    i18n::style::set_anim(i18n::style::Anim::Full);
    // the live path (composed windows) unless `ulw` asks for the layered ones; `topbar --bench [ulw]`
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let ulw = std::env::args().any(|a| a == "ulw");
    let composed = !ulw && ui::gfx::compose_windows();
    println!("{} windows; ms per frame, mean / p95 / max; memory in MB: working set, private", if composed { "composed" } else { "layered" });
    println!("surface       | encode  mean    p95     max |    end  mean    p95     max | present mean    p95     max |  total  mean    p95     max |    gpu  mean    p95     max |   ws priv");
    for name in ["bar", "settings", "start", "quick", "search", "taskview", "power-restart"] {
        // `topbar --bench glass[=clear|reg|thick] [tint=..] [solid]`: the bar's frames are the glass bar's
        let mut a: Vec<String> = vec!["unused.png".into(), name.into(), "width=2560".into(), "height=1440".into(), "bench".into()];
        a.extend(std::env::args().filter(|a| name == "bar" && (a.starts_with("glass") || a.starts_with("tint=") || a == "solid" || a == "norim")));
        render_panel(&a);
    }
    // Quick settings' sound list opening (the height of the panel moves with it)
    render_panel(&["unused.png".into(), "quick".into(), "click=23".into(), "width=2560".into(), "height=1440".into(), "bench".into()]);
    island::bench();
    std::fs::remove_dir_all(scratch).expect("remove benchmark scratch directory");
}

/// What the mockup's bar holds: name, colour of its indicators, windows, an exe whose icon stands in for the brand's.
pub(crate) const APPS: [(&str, u32, usize, &str); 8] = [
    ("Claude", 0xe58a66, 1, r"C:\Windows\System32\mspaint.exe"),
    ("File manager", 0xf6c453, 2, r"C:\Windows\explorer.exe"),
    ("Microsoft Edge", 0x3cc4f2, 3, r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
    ("Spotify", 0x1ed760, 1, r"C:\Windows\System32\notepad.exe"),
    ("Task Manager", 0x4fd38a, 1, r"C:\Windows\System32\Taskmgr.exe"),
    ("Outlook", 0x3cc4f2, 0, r"C:\Windows\System32\calc.exe"),
    ("Discord", 0x8291ff, 1, r"C:\Windows\System32\cmd.exe"),
    ("Telegram", 0x3fb4ea, 1, r"C:\Windows\System32\control.exe"),
];

/// The apps the design adds to those eight to fill the bar past its room (`apps=<n>`): name, windows, an exe for the icon.
const MORE_APPS: [(&str, usize, &str); 18] = [
    ("Terminal", 1, r"C:\Windows\System32\cmd.exe"),
    ("Settings", 0, r"C:\Windows\System32\control.exe"),
    ("Photos", 0, r"C:\Windows\System32\mspaint.exe"),
    ("Notepad", 1, r"C:\Windows\System32\notepad.exe"),
    ("Calculator", 0, r"C:\Windows\System32\calc.exe"),
    ("Calendar", 0, r"C:\Windows\System32\mmc.exe"),
    ("Paint", 0, r"C:\Windows\System32\mspaint.exe"),
    ("Maps", 0, r"C:\Windows\System32\magnify.exe"),
    ("Weather", 0, r"C:\Windows\System32\perfmon.exe"),
    ("Store", 0, r"C:\Windows\System32\msinfo32.exe"),
    ("Clock", 0, r"C:\Windows\System32\resmon.exe"),
    ("Snipping Tool", 0, r"C:\Windows\System32\SnippingTool.exe"),
    ("Mail", 1, r"C:\Windows\System32\charmap.exe"),
    ("Media Player", 0, r"C:\Windows\System32\dxdiag.exe"),
    ("Sticky Notes", 0, r"C:\Windows\System32\osk.exe"),
    ("Camera", 0, r"C:\Windows\System32\cleanmgr.exe"),
    ("Disk map", 0, r"C:\Windows\System32\dfrgui.exe"),
    ("Video player", 0, r"C:\Windows\System32\taskmgr.exe"),
];

/// The demo's app `i` (0..): the mockup's eight, then the design's eighteen more, then those again.
pub(crate) fn demo_app(i: usize) -> (&'static str, u32, usize, &'static str) {
    match i.checked_sub(APPS.len()) {
        None => APPS[i],
        Some(k) => {
            let (name, wins, exe) = MORE_APPS[k % MORE_APPS.len()];
            (name, 0x8a90a2, wins, exe)
        }
    }
}

thread_local! {
    /// What the popup of "+N" lists in a picture (`--render-panel more`).
    static MORE_ROWS: RefCell<Vec<ui::more_popup::Row>> = const { RefCell::new(Vec::new()) };
}

fn key_of(name: &str) -> i32 {
    match name {
        "more" => MORE,
        "gear" => GEAR,
        "search" => SEARCH,
        "taskview" => TASKVIEW,
        "start" => 0,
        "chevron" => TAPP,
        "lang" => LANG,
        "wifi" => WIFI_I,
        "volume" => VOL_I,
        "battery" => BAT_I,
        "restart" => POW_R,
        "power" => POW_S,
        "hibernate" => POW_H,
        "clock" => CLOCK,
        "showdesk" => SHOWDESK,
        "cpu" => MON_CPU,
        "ram" => MON_RAM,
        "gpu" => MON_GPU,
        "chevron2" => TAPP2,
        n => n.parse().unwrap_or(NONE),
    }
}

/// Alpha-blends a premultiplied BGRA layer onto an opaque canvas, `alpha` being the window's constant alpha.
pub(crate) fn blend(dst: &mut [u32], (dw, dh): (i32, i32), src: &[u32], sw: i32, (x, y): (i32, i32), alpha: u8) {
    for sy in 0..src.len() as i32 / sw.max(1) {
        let ty = y + sy;
        if ty < 0 || ty >= dh {
            continue;
        }
        for sx in 0..sw {
            let tx = x + sx;
            if tx < 0 || tx >= dw {
                continue;
            }
            let p = src[(sy * sw + sx) as usize];
            let k = u32::from(alpha);
            let ch = |s: u32| ((p >> s) & 255) * k / 255;
            let sa = ch(24);
            let d = &mut dst[(ty * dw + tx) as usize];
            let mix = |s: u32| (ch(s) + ((*d >> s) & 255) * (255 - sa) / 255).min(255);
            *d = 0xff00_0000 | mix(16) << 16 | mix(8) << 8 | mix(0);
        }
    }
}

/// Why the settings page of a picture says glass is solid (`gl=`): 0 nothing, then `glass::Why` in its order.
static GLASS_WHY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The glass a picture is asked for: `glass[=clear|reg|thick]` (the density), `tint=bar|light|dark`, `norim` (no lit edge) and
/// `solid` (the fallback: nothing blurs behind the bar). `None` without `glass` and `solid`: the bar as it always was. On it:
/// `icons=s|m|l|xl` (the dock's app icons), `nolift` (the icon under the pointer stays put), `field` (search as a field);
/// `render` also takes `nosearch` (no search at all), `label` (the name above the hovered app's icon) and `fs` (a full-screen
/// window is in front: the bar has left its tab).
fn glass_arg(args: &[String]) -> Option<barui::Glass> {
    use i18n::style::{DockIcon, GlassDensity, GlassTint};
    let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k));
    let solid = args.iter().any(|a| a == "solid");
    let density = get("glass=").map(GlassDensity::parse).or_else(|| (solid || args.iter().any(|a| a == "glass")).then(GlassDensity::default))?;
    let has = |k: &str| args.iter().any(|a| a == k);
    Some(barui::Glass { density, tint: get("tint=").map_or(GlassTint::Bar, GlassTint::parse), rim: !has("norim"), solid, icon: get("icons=").map_or(DockIcon::M, DockIcon::parse), lift: !has("nolift"), field: has("field") })
}

/// What the system does behind a glass bar, for a picture: the canvas under the bar's last frame blurred and saturated as the
/// design's `backdrop-filter` says for the density (8 px and 1.4, 24 and 1.5, 48 and 1.3) and cut to the bar's corners. The
/// live bar never does this: there the blur is DWM's (`glass.rs`), whose radius is its own.
unsafe fn glass_backdrop(canvas: &mut [u32], (sw, sh): (i32, i32), p: &barui::Placement, glass: barui::Glass, scale: f32) {
    use i18n::style::GlassDensity;
    let Some(radius) = p.glass else { return };
    let (sigma, saturate) = match glass.density {
        GlassDensity::Clear => (8.0, 1.4),
        GlassDensity::Regular => (24.0, 1.5),
        GlassDensity::Frosted => (48.0, 1.3),
    };
    // the bar and three sigmas around it; what is beyond the screen repeats the edge, so the blur does not darken there
    let ((x, y, w, h), m) = (p.bar, (3.0 * sigma * scale).ceil() as i32);
    let (gw, gh) = (w + 2 * m, h + 2 * m);
    let px: Vec<u32> = (0..gw * gh).map(|i| canvas[((y - m + i / gw).clamp(0, sh - 1) * sw + (x - m + i % gw).clamp(0, sw - 1)) as usize]).collect();
    let Ok(mut gfx) = ui::gfx::Gfx::new(scale) else { return };
    let mut surf = ui::gfx::Surface::composed();
    let _ = gfx.paint(&mut surf, w, h, |c| {
        if let Some(pic) = c.blurred(&px, gw, gh, sigma, saturate) {
            c.picture_cover(&pic, ui::gfx::Rect::new(0.0, 0.0, w as f32 / scale, h as f32 / scale), radius as f32 / scale, 1.0);
        }
    });
    blend(canvas, (sw, sh), surf.pixels(), w, (x, y), 255);
}

pub(crate) unsafe fn render(args: &[String]) {    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let (mut style, mut side, mut size) = (Style::Classic, Side::Bottom, 1u8);
    let (mut hover, mut press, mut open, mut scale, mut op) = (NONE, NONE, "", 1.0f32, 0.85f32);
    let (mut battery, mut tray, mut n_apps) = (false, 0usize, 8usize);
    let (mut batt, mut charging) = (98, false); // `batt=<percent>` `charging`: what the battery shows (`t=<ms>` moves its bars)
    let (mut unread, mut dnd) = (0usize, false);
    let mut rec_time = None::<String>;
    // `alarm=next|idle|off|run|ring`: the alarms pill as it shows the next alarm, a running timer or a ring
    let mut alarm_pill = None::<barui::AlarmPill>;
    let mut desk_on = false; // `deskon`: the windows are away, the show-desktop button is lit
    let (mut second, mut same) = (false, false); // a bar on another monitor (1920x1080): the lighter one, or with `same` the whole one
    let mut drag = None::<(usize, usize, f32)>; // `drag=<app>,<app>,<t>`: an app button carried `t` (0..1) of the way to another's place
    let mut desk = None::<usize>; // `desk=<n>`: the buttons of the demo's desktop n
    let (mut cpu, mut ram, mut gpu, mut graph) = (None::<u8>, None::<u8>, None::<u8>, false); // the load capsule's segments
    let (mut tray2, mut blink, mut t_blink) = (None::<usize>, None::<usize>, 0u64); // a lighter bar's tray icons
    let mut nocombine = false; // `nocombine`: every window has a button of its own
    let mut ime = 0u8; // `ime=native|alpha`: the language button of a Chinese layout whose input method is in that mode
    let mut icon_px = 0u8; // `icon=<16|20|24|28|32>`: the "App icons" row's size
    // the app buttons' marks and badges (v0.8.4): `mark=pill|dot|none`, `markc=<app>` (that app's mark in pink), `discord=<n>`
    // (the Discord button's unread count), `attn=<app>` (that app asks for attention), `nodot` (the old lit button for it), `net`
    // (the network's segment, `netoff` with no connection)
    let (mut markc, mut discord, mut attn) = (None::<usize>, 0u32, None::<usize>);
    if args.iter().any(|a| a.starts_with("mark=") || a == "nodot" || a == "net" || a == "netoff") {
        // these are settings: the scratch folder's, never the machine's
        // SAFETY: single-threaded here, before any other thread exists that could read the environment.
        unsafe { std::env::set_var("ProgramData", std::env::temp_dir().join("topbar-render")) };
        i18n::style::ATTENTION_DOT.set(!args.iter().any(|a| a == "nodot"));
        i18n::style::NET_WIDGET.set(args.iter().any(|a| a == "net" || a == "netoff"));
        i18n::style::set_mark(args.iter().find_map(|a| a.strip_prefix("mark=")).map_or(i18n::style::Mark::Pill, i18n::style::Mark::parse));
    }
    let Some(file) = args.first() else { return };
    for a in &args[1..] {
        match a.split_once('=') {
            Some(("mark" | "glass" | "tint" | "wall" | "icons" | "devs", _)) => {}
            Some(("markc", v)) => markc = v.parse().ok(),
            Some(("discord", v)) => discord = v.parse().unwrap_or(0),
            Some(("attn", v)) => attn = v.parse().ok(),
            Some(("icon", v)) => icon_px = v.parse().unwrap_or(0),
            Some(("desk", v)) => desk = v.parse::<usize>().ok().and_then(|n| n.checked_sub(1)),
            Some(("hover", v)) => hover = key_of(v),
            Some(("press", v)) => press = key_of(v),
            Some(("open", v)) => open = Box::leak(v.to_string().into_boxed_str()),
            Some(("scale", v)) => scale = v.parse().unwrap_or(1.0),
            Some(("op", v)) => op = v.parse::<f32>().unwrap_or(85.0) / 100.0,
            Some(("tray", v)) => tray = v.parse().unwrap_or(0),
            Some(("apps", v)) => n_apps = v.parse().unwrap_or(8),
            Some(("unread", v)) => unread = v.parse().unwrap_or(0),
            Some(("rec", v)) => rec_time = Some(v.to_string()),
            Some(("alarm", v)) => {
                use barui::{AlarmPill, PillState};
                alarm_pill = match v {
                    "next" => Some(AlarmPill { state: PillState::Next, timer: false, text: "07:30".into() }),
                    "next12" => Some(AlarmPill { state: PillState::Next, timer: false, text: "7:30 AM".into() }),
                    "idle" => Some(AlarmPill { state: PillState::Idle, timer: false, text: String::new() }),
                    "off" => Some(AlarmPill { state: PillState::Off, timer: false, text: String::new() }),
                    "run" => Some(AlarmPill { state: PillState::Run, timer: true, text: "03:12 +1".into() }),
                    "ring" => Some(AlarmPill { state: PillState::Ring, timer: false, text: "07:30".into() }),
                    "done" => Some(AlarmPill { state: PillState::Ring, timer: true, text: "Done".into() }),
                    _ => None,
                };
            }
            Some(("cpu", v)) => cpu = v.parse().ok(),
            Some(("ram", v)) => ram = v.parse().ok(),
            Some(("gpu", v)) => gpu = v.parse().ok(),
            Some(("tray2", v)) => tray2 = v.parse().ok(),
            Some(("blink", v)) => blink = v.parse().ok(),
            Some(("batt", v)) => (battery, batt) = (true, v.parse().unwrap_or(98)),
            Some(("ime", v)) => ime = if v == "native" { 1 } else { 2 },
            Some(("t", v)) => t_blink = v.parse().unwrap_or(0),
            Some(("drag", v)) => {
                let n: Vec<f32> = v.split(',').filter_map(|n| n.parse().ok()).collect();
                drag = (n.len() == 3).then(|| (n[0] as usize, n[1] as usize, n[2]));
            }
            _ => match a.as_str() {
                "dnd" => dnd = true,
                "graph" => graph = true,
                "deskon" => desk_on = true,
                "second" => second = true,
                "same" => same = true,
                "battery" => battery = true,
                "charging" => charging = true,
                "nocombine" => nocombine = true,
                "0" | "1" | "2" | "3" => size = a.parse().unwrap_or(1),
                "hibernate" | "recycle" | "nostart" | "noclock" | "traydot" => {} // v0.8.8's options of the bar: read where the view is made
                "bottom" | "left" | "right" => side = Side::parse(a),
                "light" | "dark" => {} // the mode: set once in main
                "nodot" | "net" | "netoff" => {} // read above
                "noshrink" => {} // the "Shrink icons" switch is off: read where the view is made
                "glass" | "norim" | "solid" | "nolift" | "field" | "nosearch" | "label" | "fs" => {} // the glass: read by `glass_arg`, like "glass=", "tint=" and "wall=" above
                s => style = Style::parse(s),
            },
        }
    }
    SCALE.set(scale);
    let Ok(mut bar) = barui::Bar::new(scale) else { return };
    let icon = |path: &str| {
        let ic = if std::path::Path::new(path).exists() { item_icon(path, icon_load_px(icon_px, scale)) } else { null_mut() };
        wicon(ic)
    };
    // the demo's apps as the bar's own buttons (each pinned, with made-up windows; the second app's first window is in front),
    // through the function that decides the live bar's: with `nocombine` every window has its own
    let win = |i: usize, k: usize| (i * 16 + k + 1) as HWND;
    let pinned = (0..n_apps).map(|i| {
        let wins = desk.map_or(demo_app(i).2, |d| crate::desks_demo::windows_of(i, d));
        Btn { pin: Some(i), wins: (0..wins).map(|k| win(i, k)).collect(), icon: null_mut(), app: 0 }
    });
    let apps: Vec<barui::AppView> = btns_of(pinned.collect(), nocombine, &mut Vec::new(), |_| null_mut())
        .iter()
        .map(|b| {
            let i = b.pin.unwrap_or(0);
            let (name, color, _, exe) = demo_app(i);
            let active = b.wins.contains(&win(1, 0));
            barui::AppView {
                icon: icon(exe),
                wins: b.wins.len(),
                active,
                flash: attn == Some(i) && !active,
                color: ui::gfx::Rgba::hex(color),
                mark: (markc == Some(i)).then(|| ui::gfx::Rgba::hex(0xf472b6)),
                overlay: wicon(std::ptr::null_mut()),
                count: if name == "Discord" { discord } else { 0 },
            }
        })
        .collect();
    let tray_icons: Vec<_> = (0..tray).map(|_| icon(r"C:\Windows\System32\notepad.exe")).collect();
    let tray2_icons: Vec<_> = PICK_EXES.iter().take(tray2.unwrap_or(0).min(ui::tray_pick::MAX)).map(|exe| icon(exe)).collect();
    if cpu.is_some() || ram.is_some() || gpu.is_some() {
        load::demo(cpu.unwrap_or(14), ram.unwrap_or(48), gpu.unwrap_or(31));
    }
    load::demo_net(!args.iter().any(|a| a == "netoff"));
    let screen = if second { (1920.0, 1080.0) } else { (1440.0, 900.0) };
    let (sw, sh) = ((screen.0 * scale).round() as i32, (screen.1 * scale).round() as i32);
    let mut view = barui::View {
        glass: glass_arg(args),
        style,
        side,
        size,
        align_left: args.iter().any(|a| a == "alignl"),
        fit: args.iter().any(|a| a == "fit"),
        shrink: !args.iter().any(|a| a == "noshrink"),
        start_left: args.iter().any(|a| a == "startl"),
        buttons: [true, !args.iter().any(|a| a == "nosearch"), true, true, true, true],
        recycle: args.iter().any(|a| a == "recycle"),
        hibernate: args.iter().any(|a| a == "hibernate"),
        start: !args.iter().any(|a| a == "nostart"),
        clock: !args.iter().any(|a| a == "noclock"),
        tray_dot: vec![args.iter().any(|a| a == "traydot")],
        chevron_dot: args.iter().any(|a| a == "traydot"),
        // `devs=low|all`: the mockup's low mouse, or its four devices
        devs: match args.iter().find_map(|a| a.strip_prefix("devs=")) {
            Some("all") => ui::devs::demo(),
            Some(_) => ui::devs::demo().into_iter().filter(ui::devs::Dev::low).collect(),
            None => Vec::new(),
        },
        app_gap: 0.0,
        tray_px: 18.0,
        icon: icon_px,
        screen,
        full: !second || same,
        op,
        apps,
        blink: (0..tray2_icons.len()).map(|i| blink == Some(i)).collect(),
        tray: if second && !same { tray2_icons } else { tray_icons },
        mon: if second { Vec::new() } else { load::segs(cpu.is_some(), ram.is_some(), gpu.is_some(), i18n::style::NET_WIDGET.get()) },
        mon_graph: graph,
        tray2: tray2.is_some(),
        chevron: true,
        battery: battery.then_some((batt, charging)),
        effects: true,
        vol: (72, false),
        net: Net::Wifi(85),
        lang: if ime == 0 { "RUS".into() } else { lang_label(0x0804_0804, ime, String::new) },
        time: "03:57".into(),
        date: "11/26/2026".into(),
        unread,
        dnd,
        rec: if second && !same { None } else { rec_time },
        alarm: if second && !same { None } else { alarm_pill },
        desk_on,
    };
    let still = barui::Live { now: 0, hot: NONE, press: NONE, ..Default::default() };
    let shown = barui::Live {
        now: 100_000,
        hot: hover,
        press,
        gear: open == "gear",
        start: open == "start",
        search: open == "search",
        qs: open == "qs",
        cal: open == "clock",
        alarm: open == "alarm",
        lang: open == "lang",
        tray: open == "tray",
        task: open == "taskview",
        more: open == "more",
        jump: None,
        hidden: args.iter().any(|a| a == "fs"), // `fs`: a full-screen window is in front, the glass bar has left its tab
        tab: true,
        drag: None,
    };
    bar.frame(&view, &still);
    // a drag under way: the button is where the pointer has carried it, and the list is already in the order a drop would
    // leave (the bar reorders it as the button passes the others)
    let carried = drag.filter(|d| d.0 < view.apps.len() && d.1 < view.apps.len()).and_then(|(from, to, t)| {
        let mid = |i: usize| bar.layout().center_of(i as i32 + 1).map(|c| if side == Side::Bottom { c.0 } else { c.1 });
        let (a, b) = (mid(from)?, mid(to)?);
        let pos = a + (b - a) * t;
        let slot = (0..view.apps.len()).min_by(|&i, &j| (mid(i).unwrap_or(a) - pos).abs().total_cmp(&(mid(j).unwrap_or(a) - pos).abs()))?;
        let app = view.apps.remove(from);
        view.apps.insert(slot, app);
        Some((slot as i32 + 1, pos))
    });
    let shown = barui::Live { drag: carried, ..shown };
    bar.frame(&view, &shown); // the targets are set here...
    let p = bar.frame(&view, &barui::Live { now: 110_000 + t_blink, ..shown }); // ...and reached here

    // where everything is, in screen dip: the numbers to hold against the mockup's DOM
    let (wx, wy) = (p.win.0 as f32 / scale, p.win.1 as f32 / scale);
    let dump: String = bar
        .layout()
        .items
        .iter()
        .map(|i| format!("{:?} {} {:.1},{:.1},{:.1},{:.1}
", i.kind, i.key, wx + i.rect.x, wy + i.rect.y, i.rect.w, i.rect.h))
        .collect();
    let _ = std::fs::write(format!("{file}.txt"), dump);

    // the strip around the bar on a plain backdrop (or with `wall=dusk|sea|hills|main` one of the demo's pictures: something for
    // glass to blur), the shadow window under the bar window like on screen
    let wall = args.iter().find_map(|a| a.strip_prefix("wall="));
    let mut canvas: Vec<u32> = (0..sw * sh)
        .map(|i| {
            if let Some(name) = wall {
                let (r, g, b) = crate::desks_demo::picture_at(name, (i % sw) as f32 / sw as f32, (i / sw) as f32 / sh as f32);
                return 0xff00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
            }
            let t = (i / sw) as f32 / sh as f32;
            let c = |a: f32, b: f32| (a + (b - a) * t) as u32;
            0xff00_0000 | c(10.0, 24.0) << 16 | c(13.0, 32.0) << 8 | c(20.0, 52.0)
        })
        .collect();
    let (bar_surf, shadow_surf) = bar.surfaces();
    if let Some((x, y, w, _)) = p.shadow {
        blend(&mut canvas, (sw, sh), shadow_surf.pixels(), w, (x, y), p.shadow_alpha);
    }
    if let Some(g) = view.glass {
        glass_backdrop(&mut canvas, (sw, sh), &p, g, scale);
    }
    blend(&mut canvas, (sw, sh), bar_surf.pixels(), p.win.2, (p.win.0, p.win.1), p.alpha);
    // `label`: the name above the hovered app's icon, as the glass bar shows it instead of the hint
    if let (Some(g), Some(r), true) = (view.glass, bar.screen_rect(hover).filter(|_| hover >= 1), args.iter().any(|a| a == "label")) {
        let mut tip = ui::tip::Tip::new(scale, (sw, sh));
        let along = if side == Side::Bottom { (r.0 + r.2) / 2 } else { (r.1 + r.3) / 2 };
        let Ok(mut gfx) = ui::gfx::Gfx::new(scale) else { return };
        tip.show(&mut gfx, demo_app(hover as usize - 1).0, ui::tip::Place::label(side, r, along, scale, g.light(), g.lift), 0, 120, None);
        let (win, _, alpha) = tip.frame(&mut gfx, 10_000);
        blend(&mut canvas, (sw, sh), tip.surface().pixels(), win.2, (win.0, win.1), alpha);
    }
    let (x0, y0, x1, y1) = match (side, style) {
        (Side::Bottom, _) => (0, sh - (170.0 * scale) as i32, sw, sh),
        (Side::Left, _) => (0, 0, (200.0 * scale) as i32, sh),
        (Side::Right, _) => (sw - (200.0 * scale) as i32, 0, sw, sh),
    };
    let (w, h) = (x1 - x0, y1 - y0);
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in y0..y1 {
        out.extend_from_slice(&canvas[(y * sw + x0) as usize..(y * sw + x1) as usize]);
    }
    if bar.gfx().save_png(file, w as u32, h as u32, &out).is_err() {
        let _ = std::fs::write(format!("{file}.err.txt"), "could not write the png");
    }
}

// ---------------------------------------------------------------------------------------------------------------------

/// `topbar --render-panel <file.png> tray|lang|tip|quick|wifi|calendar|start|search|settings[:<page>]|toast|jumplist|preview|taskview|
/// switcher|menu|power-restart|power-shutdown|power-busy|remove-ask|remove-working|remove-failed [classic|floating|dock] [bottom|left|right] [scale=1.25] [t=<ms>] [hover=<n>] [n=<icons>] [real] [at=<n>]
/// [q=<text>] [state=<name>] [builtins] [wins=<n>] [recent] [kind=ctx|clock|winx] [desks=<n>]`
///
/// `quick` shows the list of sound devices after a click on the Sound card's button: `click=23 after=800`. `switcher` takes
/// `permon` (the list is one monitor's) and `state=desk-on` (opened from the desktop), `menu kind=winx` shows the sign-out submenu with `hover=23`.
///
/// `quick` and `wifi` also take the state of the mockup's fake machine: `on=<tiles, 0..8>` `vol=<n>` `muted` `bright=<n>`
/// `batt=<n|none>` `charging` `media` `wifioff`, and for `wifi` `ask=<ssid>` (the password prompt), `menu=<ssid>` (the context
/// menu) or `searching` (the refresh button spins); `quick` also takes the order of the tiles: `order=<tiles by place>` (the rest follow as the design has them),
/// `hide=<tiles>` (tiles the machine has nothing for) and `drag=<tile>,<slot>,<t>` (that tile picked up and carried `t`,
/// 0..1, of the way to that slot); `calendar` takes `today=<y-m-d>`, `view=<y-m>`, `sel=<y-m-d>` and
/// `state=rem|done|typing|past|edit` (the mockup's reminders, in a state of their card; without it there are none); `ring` takes
/// `state=timer|reminder|missed`.
///
/// `settings` takes a page (look, glass, templates, layout, items, apps, displays, start, island, windows, keys, shot, system, lang, upd, help, reset,
/// rollback, calendar; main, colors, buttons and widgets lead to where their rows are now) and, besides the above, `q=<text>` (typed in the search),
/// `flags=<name>,<name>` (switches the other way round, by the names of their files: `start-compact`, `fit-content`, ...), `click=1721 after=600`
/// ("Defaults": the head offers "Undo"), `height=<px>` (a low screen), `scroll=<px>`, `lang=<en|ru|ja|pt|zh>`,
/// `open=<colour row>`, `upd=busy|done`, `tpl=<n>` sample templates, `follow=<n>,<n>` (the light and the dark one of them that follow Windows), `tiled`, `del`, `size=<0|1|2>`, `op=<percent>`, `hide`, `hidesmart` (auto-hide: always, under windows),
/// `alignl`, `appicon=<16|20|24|28|32>`, `accent=<blue|teal|lilac|amber|rose>`, `dir=fwd|bwd` (the page has just arrived: `t` is the time since); `toast` takes `text=<words>`. Both run on a scratch `%ProgramData%`: the
/// settings and the language are theirs, the machine's own are never read or written.
///
/// Draws a popup panel through the same frame as the live one, next to the bar, on a backdrop with something to blur, and
/// writes the area around it to a PNG. `t` is the time since the panel opened (default: at rest), `hover` the hovered item,
/// `n` the number of tray icons, `real` the machine's own keyboard layouts instead of the three of the mockup, and for `tip`
/// the element it hints at is `at` (an app button number, default 3). `start` shows the launcher's own made-up machine (the design's
/// apps, tabs, files and account): `state=<default|tab|picker|newtab|rename|drag-tab|drag-app|welcome|empty|folder|folder-new|
/// menu-app|menu-app-pinned|menu-hit|menu-hit-pinned|menu-folder|menu-tab|recent|recent-img|norecent|kb|many|notabs|toast>`, `q` what is typed, `desks` how many desktops;
/// with `real` it shows this machine's apps and account instead. For `search`: `q` is what is typed; the apps and the recent
/// files are the machine's; `state=all|long|load|icons|end|silent|cut|wait|none|text` is the long list of files (see `SearchPanel::demo`). `jumplist` and `preview` belong to app button `at`
/// (`wins` windows, `groups=half,three,quad,col,twin,rows,min` before the previews, `recent` files in the jump list, `nokill` with "End process" switched off), `menu` is the bar's context menu (`kind=ctx`,
/// `state=undo|all|locked|locked-hidden|win10|one|nokeys|recording`), the clock's or Win+X, and
/// `taskview` shows `wins` windows on `desks` desktops; the live thumbnails are faked here (there is no window to show).
/// `bluetooth` is the Bluetooth page of quick settings: `bt=few|many|off|none|load|fail|note|up|down` (the board's states), `scroll=<px>`; `noadapter` (with
/// `quick`) a PC without Bluetooth. `devs` is the card over the devices' charge on the bar.
/// `osd` is the volume keys' pill: `vol=<n>`, `muted`, `hide` (the bar hides: the pill stands by the edge).
/// `load` is the card over a segment of the load capsule: `kind=cpu|ram|gpu|net`, `state=hot` (high load), `size=<0|1|2>`, `graph`.
/// `tray2` is a lighter bar's menu of tray icons: `state=three|none|limit|closed` (the mockup's states); `traylist` is the main
/// bar's list of them (right click on the arrow) with `n` programs, the first three kept on the bar. With
/// `own`, `taskview` and `start` show the bar's own demo desktops instead (`desks_demo`; `taskview own drag=<card>,<tile>`
/// carries a window card onto a tile, `hover=2001` shows a tile's cross, `menu=<n>` desktop n's menu of pictures, in both).
/// The bar under any of them is glass with `glass[=clear|reg|thick]`, `tint=bar|light|dark`, `norim`, `solid` (see `render`); `more dock
/// apps=26 glass wall=prism` is "+N" and its popup on the glass dock.
pub(crate) unsafe fn render_panel(args: &[String]) {
    use ui::panel::{Anchor, Popup};
    ui::qs_order::headless(); // a picture is not the user's panel: the order they saved is neither read nor changed
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let Some(file) = args.first() else { return };
    let what = args.get(1).map_or("tray", String::as_str).to_string();
    let benchmarking = args.iter().any(|a| a == "bench");
    let (mut style, mut side, mut scale, mut t, mut hover, mut n_icons, mut real, mut at) = (Style::Classic, Side::Bottom, 1.0f32, 5000u64, None, 6usize, false, 3i32);
    let mut query = String::new();
    let (mut screen_w, mut screen_h) = (1440.0f32, 900.0f32);
    let (mut t_given, mut lang_arg, mut open_row, mut upd, mut tpl, mut text) = (false, "en", None, "", 0usize, "Alt+Tab lists windows from this monitor only");
    let (mut tiled, mut del, mut hide, mut alignl, mut bar_size, mut opacity, mut accent) = (false, false, i18n::style::AutoHide::Off, false, 1u8, 85u8, "blue");
    let mut app_icon = 0u8; // `appicon=<px>`: what the App icons row shows
    let mut follow = ""; // `follow=<n>,<n>`: the sample templates the Follow Windows rows hold (0: none)
    let (mut dir_arg, mut mode_arg) = ("", "auto"); // `mode=light|dark|auto`: what the Appearance row shows (the picture itself is `light` or not)
    // the desktop's menu (`desk`): where the pointer is (DIPs) and what the desktop says its state is
    let (mut desk_at, mut desk_sort, mut desk_size, mut desk_auto, mut desk_shown) = ((400.0f32, 300.0f32), "name", "medium", true, true);
    let (mut desk_rec, mut desk_disk, mut desk_term) = (false, true, false); // `term`: WinRust's terminal is installed
    // the menu for files (`filemenu`): which state of the mockup's board, and where the pointer is when it is not that state's own
    let (mut fm_state, mut fm_at) = ("text", None::<(f32, f32)>);
    let (mut apps_on, mut other_bars, mut one_display) = (String::new(), String::new(), false); // the bar page's monitor rows
    let (mut click, mut after, mut busy, mut per_monitor) = (None::<i32>, 0u64, false, false);
    // the notification centre (`calendar`) and the pop-ups (`popups`): what is in the store
    let (mut notes_arg, mut expand, mut reply_text, mut pops_arg) = ("demo", "", None::<&str>, "msg,shot,cal");
    let (mut dnd_flag, mut undo_flag) = (false, false);
    let (mut n_wins, mut recent, mut kind, mut n_desks) = (3usize, false, "ctx", 2usize);
    let (mut n_apps, mut attn) = (8usize, None::<usize>); // `apps=<n>`: that many apps on the bar (the design's 8 and its 18 more); `attn=<app>`: that one asks for attention
    for a in args.iter().skip(2) {
        match a.split_once('=') {
            Some(("flags" | "gl" | "density" | "dicons" | "dsearch" | "dfull" | "cal" | "form" | "scroll" | "ren" | "vol" | "bt", _)) => {} // the glass, calendars and templates pages: read where the panel is made
            Some(("width", v)) => screen_w = v.parse().unwrap_or(1440.0),
            Some(("height", v)) => screen_h = v.parse().unwrap_or(900.0),
            Some(("q", v)) => query = v.to_string(),
            Some(("scale", v)) => scale = v.parse().unwrap_or(1.0),
            Some(("t", v)) => {
                t = v.parse().unwrap_or(5000);
                t_given = true;
            }
            Some(("lang", v)) => lang_arg = Box::leak(v.to_string().into_boxed_str()),
            Some(("open", v)) => open_row = v.parse().ok(),
            Some(("upd", v)) => upd = Box::leak(v.to_string().into_boxed_str()),
            Some(("tpl", v)) => tpl = v.parse().unwrap_or(0),
            Some(("text", v)) => text = Box::leak(v.to_string().into_boxed_str()),
            Some(("size", v)) => bar_size = v.parse().unwrap_or(1),
            Some(("appicon", v)) => app_icon = v.parse().unwrap_or(0),
            Some(("follow", v)) => follow = Box::leak(v.to_string().into_boxed_str()),
            Some(("op", v)) => opacity = v.parse().unwrap_or(85),
            Some(("accent", v)) => accent = Box::leak(v.to_string().into_boxed_str()),
            Some(("dir", v)) => dir_arg = Box::leak(v.to_string().into_boxed_str()),
            Some(("mode", v)) => mode_arg = Box::leak(v.to_string().into_boxed_str()),
            Some(("x", v)) => {
                desk_at.0 = v.parse().unwrap_or(400.0);
                fm_at = Some((desk_at.0, fm_at.map_or(desk_at.1, |a| a.1)));
            }
            Some(("y", v)) => {
                desk_at.1 = v.parse().unwrap_or(300.0);
                fm_at = Some((fm_at.map_or(desk_at.0, |a| a.0), desk_at.1));
            }
            Some(("state", v)) => fm_state = Box::leak(v.to_string().into_boxed_str()),
            Some(("sort", v)) => desk_sort = Box::leak(v.to_string().into_boxed_str()),
            Some(("icons", v)) => desk_size = Box::leak(v.to_string().into_boxed_str()),
            Some(("auto", v)) => desk_auto = v == "1",
            Some(("shown", v)) => desk_shown = v == "1",
            Some(("appson", v)) => apps_on = v.to_string(),
            Some(("other", v)) => other_bars = v.to_string(),
            Some(("hover", v)) => hover = v.parse().ok(),
            Some(("click", v)) => click = v.parse().ok(),
            Some(("after", v)) => after = v.parse().unwrap_or(0),
            Some(("n", v)) => n_icons = v.parse().unwrap_or(6),
            Some(("at", v)) => at = v.parse().unwrap_or(3),
            Some(("wins", v)) => n_wins = v.parse().unwrap_or(3),
            Some(("desks", v)) => n_desks = v.parse().unwrap_or(2),
            Some(("kind", v)) => kind = Box::leak(v.to_string().into_boxed_str()),
            Some(("notes", v)) => notes_arg = Box::leak(v.to_string().into_boxed_str()),
            Some(("expand", v)) => expand = Box::leak(v.to_string().into_boxed_str()),
            Some(("reply", v)) => reply_text = Some(Box::leak(v.to_string().into_boxed_str())),
            Some(("pops", v)) => pops_arg = Box::leak(v.to_string().into_boxed_str()),
            Some(("apps", v)) => n_apps = v.parse().unwrap_or(8),
            Some(("attn", v)) => attn = v.parse().ok(),
            Some(("glass" | "tint" | "wall", _)) => {} // read by `glass_arg`, and where the backdrop is made (it was taken for a style, the classic one)
            _ => match a.as_str() {
                "dnd" => dnd_flag = true,
                "undo" => undo_flag = true,
                "real" => real = true,
                "rec" if what == "desk" => desk_rec = true,
                "nodisk" => desk_disk = false,
                "term" => desk_term = true,
                "busy" => busy = true,
                "permon" => per_monitor = true,
                "onedisplay" => one_display = true,
                "tiled" => tiled = true,
                "del" => del = true,
                "hide" => hide = i18n::style::AutoHide::Always,
                "hidesmart" => hide = i18n::style::AutoHide::Smart,
                "alignl" => alignl = true,
                "recent" => recent = true,
                "muted" => {} // `osd muted`, `quick muted`
                "island" => {} // `settings:island island`: read where the switches are set
                "nokill" => {} // `jumplist nokill`: "End process" is switched off; read where the jump list is made
                "noshrink" => {} // `more noshrink`: the "Shrink icons" switch is off; read where the view is made
                "glass" | "norim" | "solid" => {} // the glass of the bar (`glass_arg`), with "glass=" and "tint="
                "bottom" | "left" | "right" => side = Side::parse(a),
                "light" | "dark" => {} // the mode: set once in main
                s => style = Style::parse(s),
            },
        }
    }
    let notifying = matches!(what.as_str(), "calendar" | "popups");
    let base = if notifying { NOTIFY_BASE } else { 0 };
    if notifying {
        // the machine's own notifications are never read: the store holds the mockup's
        ui::notice::set_icon_loader(|p| {
            // SAFETY: the shell makes the icon; the handle lives as long as the process.
            unsafe { item_icon(p, 32) as isize }
        });
        crate::alarms_live::demo(|_| ()); // the header's alarms button shows the demo's alarms, not the user's
    }
    let sandbox = what.starts_with("settings") || what == "alarms" || what == "ring" || what == "toast" || what == "osd" || what == "load" || what == "tray2" || notifying || lang_arg != "en"; // a language is the scratch folder's too
    if sandbox {
        // SAFETY: single-threaded at this point; the process only ever reads these settings from its own scratch folder.
        if !benchmarking { unsafe { std::env::set_var("ProgramData", std::env::temp_dir().join("topbar-render")) }; }
        i18n::set_lang(i18n::Lang::parse(lang_arg));
        if what.starts_with("settings") {
            i18n::style::reset_all(); // an earlier picture may have clicked something
        }
        i18n::style::set_style(style);
        i18n::style::set_side(side);
        i18n::style::set_bar_size(bar_size);
        i18n::style::set_app_icon(app_icon);
        i18n::style::set_bar_opacity(opacity);
        i18n::style::set_autohide(hide);
        i18n::style::set_align_left(alignl);
        i18n::style::set_accent(i18n::style::Accent::parse(accent));
        i18n::style::set_mode_pref(i18n::style::ModePref::parse(mode_arg));
        i18n::style::set_light(args.iter().any(|a| a == "light")); // the pick above followed Windows: the picture is what `light` says
        i18n::style::set_bar_on_all_displays(!one_display);
        i18n::style::set_apps_on(i18n::style::AppsOn::parse(&apps_on));
        i18n::style::set_other_bars(i18n::style::OtherBars::parse(&other_bars));
        i18n::style::FLAGS.iter().for_each(|f| f.reset()); // the switches of the settings pages as a new machine has them
        i18n::style::ISLAND.set(args.iter().any(|a| a == "island")); // `settings:island island`: the Dynamic Island switched on
        // `flags=start-compact,start-folders,...`: these switches (the names of their files) the other way round
        for name in args.iter().filter_map(|a| a.strip_prefix("flags=")).flat_map(|v| v.split(',')) {
            i18n::style::FLAGS.iter().filter(|f| f.name() == name).for_each(|f| f.set(!f.standard()));
        }
        if !t_given && matches!(what.as_str(), "toast" | "osd") {
            t = 800;
        }
    }
    if notifying {
        demo_notes(what == "popups", notes_arg, expand, reply_text, (dnd_flag, undo_flag), pops_arg, base); // worded in the language chosen above
    }
    SCALE.set(scale);
    let Ok(mut bar) = barui::Bar::new(scale) else { return };
    if !t_given && what == "clipboard" && fm_state == "admin" { t = 800; } // the toast lives 3 s: at the default 5 s it was gone, and the picture was an empty desktop
    let icon = |path: &str| {
        let ic = if std::path::Path::new(path).exists() { item_icon(path, icon_load_px(0, scale)) } else { null_mut() };
        wicon(ic)
    };
    let apps: Vec<barui::AppView> = (0..n_apps)
        .map(|i| {
            let (_, color, wins, exe) = demo_app(i);
            barui::AppView { icon: icon(exe), wins, active: i == 1, flash: attn == Some(i), color: ui::gfx::Rgba::hex(color), mark: None, overlay: wicon(std::ptr::null_mut()), count: 0 }
        })
        .collect();
    // the load capsule's card: the mockup's made-up minute, under high load with `state=hot`
    let load_key = match kind { "ram" => MON_RAM, "gpu" => MON_GPU, "net" => MON_NET, _ => MON_CPU };
    if what == "load" {
        if fm_state == "hot" { load::demo(92, 88, 94) } else { load::demo(23, 48, 37) }
        load::demo_net(fm_state != "off");
    }
    // `cal=on|none|sync|busy`: the mockup's calendars at its made-up moment (Thursday 26 November 2026, 12:41), never the machine's
    if let Some(state) = args.iter().find_map(|a| a.strip_prefix("cal=")) {
        crate::alarms_live::demo_clock((crate::alarms::days_from_civil(2026, 11, 26) * 86_400 + 12 * 3600 + 41 * 60) * 1000);
        crate::calendars::demo(if state == "on" { "" } else { state });
    }
    // a lighter bar's menu of tray icons: the mockup's eight programs in one of its states
    if what == "tray2" {
        demo_picks(fm_state, &icon);
    }
    let tray2_shown: Vec<_> = if what == "tray2" { demo_pick_rows().iter().filter(|r| r.on && !r.away).map(|r| r.icon).collect() } else { Vec::new() };
    let (sw, sh) = ((screen_w * scale).round() as i32, (screen_h * scale).round() as i32);
    let view = barui::View {
        glass: glass_arg(args),
        style,
        side,
        size: if what == "load" { bar_size } else { 1 },
        align_left: false,
        fit: false,
        shrink: !args.iter().any(|a| a == "noshrink"),
        start_left: false,
        buttons: [true; 6],
        recycle: false,
        hibernate: false,
        start: true,
        clock: true,
        tray_dot: Vec::new(),
        chevron_dot: false,
        devs: if what == "devs" { ui::devs::demo() } else { Vec::new() },
        app_gap: 0.0,
        tray_px: 18.0,
        icon: 0,
        screen: (screen_w, screen_h),
        full: what != "tray2",
        op: 0.85,
        apps,
        tray: tray2_shown,
        mon: if what == "load" { load::segs(true, true, load_key == MON_GPU, load_key == MON_NET) } else { Vec::new() },
        mon_graph: args.iter().any(|a| a == "graph"),
        tray2: what == "tray2",
        chevron: true,
        blink: Vec::new(),
        battery: None,
        effects: true,
        vol: (72, false),
        net: Net::Wifi(85),
        lang: "RUS".into(),
        time: "03:57".into(),
        date: "11/26/2026".into(),
        unread: 0,
        dnd: false,
        rec: None,
        alarm: (what == "alarms").then(|| barui::AlarmPill { state: barui::PillState::Next, timer: false, text: "07:30".into() }),
        desk_on: false,
    };
    let lit = barui::Live {
        now: 100_000,
        hot: if what == "tip" || what == "preview" { at } else if what == "devs" { DEVBAT } else if what == "load" { load_key } else { NONE },
        tray: what == "tray" || what == "tray2",
        lang: what == "lang",
        start: what == "start",
        search: what == "search",
        gear: what.starts_with("settings"),
        qs: matches!(what.as_str(), "quick" | "wifi" | "bluetooth"),
        cal: what == "calendar",
        task: what == "taskview",
        more: what == "more",
        jump: (what == "jumplist").then_some(at),
        ..Default::default()
    };
    if benchmarking && what == "bar" {
        let mut bench = Bench::new();
        for i in 0..240 {
            // the pointer sweeps the app buttons, a new one every 60 ms: icons jump, plates grow, the column set changes
            let hot = 1 + (i / 15) as i32 % 8;
            windows_sys::Win32::Graphics::Dwm::DwmFlush(); // frames start on the compositor's tick, as the live ones do; a commit that outruns it would block
            ui::gfx::bench_start();
            let start = std::time::Instant::now();
            let p = bar.frame(&view, &barui::Live { now: i * 4, hot, ..lit });
            let elapsed = start.elapsed();
            let end = ui::gfx::bench_end();
            let start = std::time::Instant::now();
            ui::gfx::shape(whwnd(bench.win[0]), bar.shape());
            bench.show(0, bar.surfaces().0, p.alpha);
            if p.shadow.is_some() { bench.show(1, bar.surfaces().1, p.shadow_alpha); }
            ui::gfx::commit();
            let present = start.elapsed();
            bench.record(elapsed, end, present, ui::gfx::gpu_wait());
        }
        bench.report("bar");
        // at rest nothing asks for a frame: the pointer leaves, the last motion ends, and the bar says it is not busy
        let (mut t, mut busy) = (240 * 4, true);
        while busy && t < 240 * 4 + 6000 {
            busy = bar.frame(&view, &barui::Live { now: t, hot: NONE, ..lit }).busy;
            t += 16;
        }
        println!("  bar at rest: {}", if busy { "STILL ASKING FOR FRAMES after 6 s".to_string() } else { format!("no frame wanted {} ms after the pointer left", t - 240 * 4) });
        return;
    }
    bar.frame(&view, &barui::Live { now: 0, hot: NONE, press: NONE, ..Default::default() });
    bar.frame(&view, &lit);
    let p = bar.frame(&view, &barui::Live { now: 110_000, ..lit });

    // a backdrop with something to blur: a dark desktop with a few lit windows, or with `wall=dusk|sea|hills|main` one of the
    // demo's own pictures and no windows (the installer's preview of the desktop)
    let wall = args.iter().find_map(|a| a.strip_prefix("wall="));
    let mut canvas: Vec<u32> = (0..sw * sh)
        .map(|i| {
            if let Some(name) = wall {
                let (r, g, b) = crate::desks_demo::picture_at(name, (i % sw) as f32 / sw as f32, (i / sw) as f32 / sh as f32);
                return 0xff00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
            }
            let (x, y) = ((i % sw) as f32 / scale, (i / sw) as f32 / scale);
            let mut c = [5.0, 7.0, 12.0];
            let mut lit = |x0: f32, y0: f32, w: f32, h: f32, col: [f32; 3]| {
                if x >= x0 && x < x0 + w && y >= y0 && y < y0 + h {
                    c = col;
                }
            };
            lit(300.0, 120.0, 520.0, 300.0, [34.0, 38.0, 52.0]);
            lit(820.0, 560.0, 420.0, 230.0, [96.0, 120.0, 190.0]);
            lit(900.0, 600.0, 120.0, 40.0, [240.0, 240.0, 245.0]);
            lit(1060.0, 640.0, 140.0, 120.0, [232.0, 112.0, 90.0]);
            lit(700.0, 500.0, 160.0, 160.0, [60.0, 190.0, 120.0]);
            if busy {
                // text-like stripes everywhere: what a panel with a hole in its glass would show through it
                if (y as i32 % 6) < 2 && (x as i32 % 23) < 15 {
                    c = [235.0, 235.0, 240.0];
                }
            }
            0xff00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
        })
        .collect();
    let (bar_surf, shadow_surf) = bar.surfaces();
    if let Some((x, y, w, _)) = p.shadow {
        blend(&mut canvas, (sw, sh), shadow_surf.pixels(), w, (x, y), p.shadow_alpha);
    }
    // a glass bar: what the system would blur behind it; the canvas under the bar is kept, because the bar is laid on once more
    // at the end and glass laid on twice would be twice as dense
    let under_glass = view.glass.map(|g| {
        glass_backdrop(&mut canvas, (sw, sh), &p, g, scale);
        canvas.clone()
    });
    blend(&mut canvas, (sw, sh), bar_surf.pixels(), p.win.2, (p.win.0, p.win.1), p.alpha);

    let mut gfx = ui::gfx::Gfx::new(scale).expect("the renderer");
    let key = match (what.split(':').next().unwrap_or(""), kind) {
        ("lang", _) => LANG,
        ("tip" | "jumplist" | "preview", _) => at,
        ("taskview" | "switcher", _) => TASKVIEW,
        ("menu", "clock") => CLOCK,
        ("menu", "winx") => 0,
        ("menu", _) => at,
        ("quick" | "wifi" | "bluetooth", _) => WIFI_I,
        ("devs", _) => DEVBAT,
        ("calendar" | "popups" | "month", _) => CLOCK,
        ("alarms" | "ring", _) => ALARM_I,
        ("start", _) => 0,
        ("search", _) => SEARCH,
        ("settings" | "toast" | "osd", _) => GEAR,
        ("load", _) => load_key,
        ("tray2", _) => TAPP2,
        ("more", _) => MORE,
        _ => TAPP,
    };
    let r = bar.screen_rect(key).unwrap_or((0, 0, 0, 0));
    let anchor = Anchor { side, button: r, bar: (p.rest.0, p.rest.1, p.rest.0 + p.rest.2, p.rest.1 + p.rest.3), screen: (sw, sh), origin: (0, 0) };
    // the bar's own menu stands at a click on an empty spot: where the board has it
    let anchor = if what == "menu" && kind == "ctx" {
        let (x, y) = ((330.0 * scale) as i32, (420.0 * scale) as i32);
        let button = if side == Side::Bottom { (x, anchor.bar.1, x + 1, anchor.bar.3) } else { (anchor.bar.0, y, anchor.bar.2, y + 1) };
        menus::own_anchor(Anchor { button, ..anchor }, scale)
    } else {
        anchor
    };
    let around = |b: (i32, i32, i32, i32)| {
        let m = (110.0 * scale) as i32;
        let (x0, y0, x1, y1) = (b.0 - m, b.1 - m, b.0 + b.2 + m, b.1 + b.3 + m);
        (x0.min(anchor.bar.0).max(0), y0.min(anchor.bar.1).max(0), x1.max(anchor.bar.2).min(sw), y1.max(anchor.bar.3).min(sh))
    };
    let whole = what == "search" || args.iter().any(|a| a == "whole"); // `whole`: the screen, not the panel with a margin (the installer's previews)
    let crop = if what == "toast" || (what == "clipboard" && fm_state == "admin") {
        let text = if what == "clipboard" { hist::admin_text() } else { text }; // `clipboard state=admin`: what a pick for an elevated window says
        let mut toast = ui::toast::Toast::new(scale, (sw, sh));
        let sign = if args.iter().any(|a| a == "wait") { ui::toast::Sign::Wait } else if args.iter().any(|a| a == "none") { ui::toast::Sign::Nothing } else { ui::toast::Sign::Done };
        toast.show(&mut gfx, sign, text, side, (p.rest.0, p.rest.1, p.rest.0 + p.rest.2, p.rest.1 + p.rest.3), 0);
        let (win, _, alpha) = toast.frame(&mut gfx, t);
        blend(&mut canvas, (sw, sh), toast.surface().pixels(), win.2, (win.0, win.1), alpha);
        around(win)
    } else if what == "osd" {
        // the volume keys' pill: `vol=<n>`, `muted`; `t` is the time since the key (it rests from 180 ms to 1.2 s)
        let vol = args.iter().find_map(|a| a.strip_prefix("vol=")).and_then(|v| v.parse().ok()).unwrap_or(40);
        let over = (side == Side::Bottom && hide == i18n::style::AutoHide::Off).then_some(p.rest.1);
        let mut osd = ui::osd::Osd::new();
        osd.show((vol, args.iter().any(|a| a == "muted")), ui::osd::place((0, 0, sw, sh), over, scale), scale, 0);
        let (win, _, alpha) = osd.frame(&mut gfx, t);
        blend(&mut canvas, (sw, sh), osd.surface().pixels(), win.2, (win.0, win.1), alpha);
        around(win)
    } else if what == "tip" {
        let mut tip = ui::tip::Tip::new(scale, (sw, sh));
        let text = ["Claude", "File manager", "Microsoft Edge", "Spotify", "Task Manager", "Outlook", "Discord", "Telegram"][(at.max(1) as usize - 1) % 8];
        let along = if side == Side::Bottom { (r.0 + r.2) / 2 } else { (r.1 + r.3) / 2 };
        tip.show(&mut gfx, text, ui::tip::Place::button(side, r, along, scale), 0, 250, None);
        let (win, _, alpha) = tip.frame(&mut gfx, t);
        blend(&mut canvas, (sw, sh), tip.surface().pixels(), win.2, (win.0, win.1), alpha);
        around(win)
    } else if what == "snaphint" {
        // the snap hint under a dragged window: `state=left|right|top|corner|wait` (the board's states; `wait` is the first 150 ms,
        // when nothing shows yet). The pointer and the window stand where the board has them.
        let work = [0, 0, sw, if side == Side::Bottom { p.rest.1 } else { sh }];
        let px = |v: f32| (v * scale).round() as i32;
        let (pt, win) = match fm_state {
            "right" => ((sw - 2, px(174.0)), (sw - px(580.0), px(156.0))),
            "top" => ((px(620.0), 1), (px(330.0), 0)),
            "corner" => ((1, 1), (-px(200.0), 0)),
            _ => ((1, px(174.0)), (-px(200.0), px(156.0))),
        };
        let target = crate::snap::edge_target(pt, [0, 0, sw, sh], work).map(|(edge, rect)| crate::snap::Target { edge, rect, dpi: (96.0 * scale).round() as u32 });
        let mut dwell = ui::snap_hint::Dwell::default();
        dwell.step(target, 0);
        if let Some(t) = dwell.step(target, if fm_state == "wait" { 100 } else { ui::snap_hint::DWELL_MS }) {
            let (w, h) = (t.rect[2] - t.rect[0], t.rect[3] - t.rect[1]);
            let mut surf = ui::gfx::Surface::composed();
            ui::snap_hint::paint(&mut gfx, &mut surf, (w, h), t.dpi);
            blend(&mut canvas, (sw, sh), surf.pixels(), w, (t.rect[0], t.rect[1]), 255);
        }
        fake_window(&mut canvas, (sw, sh), (win.0, win.1, win.0 + px(780.0), win.1 + px(500.0)), 0); // the dragged window stands over the plate
        (0, 0, sw, sh)
    } else {
        let content: Box<dyn ui::panel::Content> = if what == "devs" {
            // the card over the devices' charge
            Box::new(ui::devs::Card::new(ui::devs::demo, 7.0, || {}))
        } else if matches!(what.as_str(), "quick" | "wifi" | "bluetooth") {
            let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k).and_then(|v| v.strip_prefix('=')));
            let panel = qp::QuickPanel::new(Box::new(Demo::from(args)), side, what == "wifi");
            // `drag=<tile>,<slot>,<t>`: tile picked up and carried `t` (0..1) of the way to that slot
            let drag = get("drag").map(|v| v.split(',').filter_map(|n| n.parse::<f32>().ok()).collect::<Vec<_>>()).filter(|v| v.len() == 3);
            let panel = if what == "bluetooth" { panel.at_bt().scrolled(get("scroll").and_then(|v| v.parse().ok()).unwrap_or(0.0)) } else { panel };
            // `page=night|mix`: the night light's page, the volume mixer (`mute=<n>`, `silent`)
            let panel = match get("page") {
                Some("night") => panel.at(qp::Page::Night),
                Some("mix") => panel.at(qp::Page::Mix),
                _ => panel,
            };
            let panel = if args.iter().any(|a| a == "searching") { panel.searching() } else { panel }; // `searching`: the refresh button has just been pressed
            Box::new(match (get("ask"), get("menu"), drag) {
                (Some(ssid), ..) => panel.asking(ssid),
                (_, Some(ssid), _) => panel.with_menu(ssid),
                (_, _, Some(d)) => panel.dragging(d[0] as usize, d[1] as usize, d[2]),
                _ => panel,
            })
        } else if what == "more" {
            // the popup of "+N": the apps the bar above left off (`apps=<n>`, `noshrink`, `attn=<app>`), as the live one lists them
            let n = view.apps.len();
            MORE_ROWS.set((n - bar.layout().hidden..n).map(|i| ui::more_popup::Row { app: view.apps[i].clone(), name: demo_app(i).0.into(), key: i as i32 + 1 }).collect());
            Box::new(ui::more_popup::MorePanel::new(|| MORE_ROWS.with_borrow(Clone::clone), |_, _| {}, 16.0 - (r.1 - p.rest.1) as f32 / scale))
        } else if what == "popups" {
            Box::new(ui::tray_popup::TrayPanel::new(demo_cells, |_, _, _| {}, |_, _| {})) // not shown: `render_popups` takes over
        } else if what == "alarms" {
            // the design's own alarms and timers at its made-up minute (Friday 11 December 2026, 7:24:10), in one of its states
            let state = fm_state;
            crate::alarms_live::demo(|s| crate::alarms_live::demo_state(s, state));
            let room = if side == Side::Bottom { (p.rest.1 as f32 / scale) - 24.0 } else { screen_h - 24.0 };
            Box::new(ui::alarms_panel::AlarmsPanel::new(side, room).in_state(state))
        } else if what == "ring" {
            let state = fm_state;
            crate::alarms_live::demo(|s| crate::alarms_live::demo_ring(s, state));
            Box::new(ui::alarm_ring::RingCard::new())
        } else if what == "calendar" {
            let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k).and_then(|v| v.strip_prefix('=')));
            let today = get("today").and_then(parse_date).unwrap_or((2026, 11, 26));
            DEMO_DATE.set(today);
            let view = get("view").and_then(parse_date).map_or((today.0, today.1), |d| (d.0, d.1));
            // the whole column: the mockup's room is the screen less 12 at the top and the bar's 12 and height at the bottom
            let room = if side == Side::Bottom { (p.rest.1 as f32 / scale) - 24.0 } else { screen_h - 24.0 };
            let panel = ui::cal_popup::CalPanel::new(demo_now, side, room).pick(view, get("sel").and_then(parse_date).unwrap_or(today));
            Box::new(if let Some(state) = get("state") {
                crate::reminders::demo();
                panel.in_state(state)
            } else {
                panel
            })
        } else if what == "month" {
            // the month alone under the island's date (a click on it): centred, 56 px under the top of the screen
            let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k).and_then(|v| v.strip_prefix('=')));
            let today = get("today").and_then(parse_date).unwrap_or((2026, 11, 26));
            DEMO_DATE.set(today);
            let view = get("view").and_then(parse_date).map_or((today.0, today.1), |d| (d.0, d.1));
            let at = ((sw - ui::cal_popup::CalPanel::month_width(scale)) / 2, (56.0 * scale).round() as i32);
            Box::new(ui::cal_popup::CalPanel::month(demo_now, side, at).pick(view, get("sel").and_then(parse_date).unwrap_or(today)))
        } else if what == "start" && !real {
            // The design's own machine: its apps, tabs, files, desktops and account, and nothing of this one. `state=<name>` is a
            // state of the design (see `StartPanel::in_state` and `start_demo::tabs`), `q` what is typed, `desks` how many desktops.
            let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k));
            let state = get("state=").unwrap_or("default");
            let desks = get("desks=").and_then(|v| v.parse().ok()).unwrap_or(3);
            apps::set_demo(crate::start_demo::apps_for(state).into_iter().map(|a| (a.name, a.path)).collect()); // what typing finds
            ui::search_panel::set_files(&query, crate::start_demo::files_for(&query));
            let room = ui::start_panel::StartPanel::bar_room(&anchor, scale);
            // `view=compact` is the small size (`btn=left`: the Start button stands at the left end of the bar; `glass`: of the
            // bar's glass), `winf=1` the folders of Windows' own Start menu; both on the compact boards' machine
            let compact = get("view=") == Some("compact");
            let winf = get("winf=") == Some("1");
            let mut data = if compact || winf {
                let data = crate::start_demo::board(match state { "foren" => "fo4", "fodrag" => "fo9", s => s }, desks);
                apps::set_demo(data.apps.iter().flatten().map(|a| (a.name.clone(), a.path.clone())).collect());
                data
            } else {
                crate::start_demo::data(state, desks)
            };
            if args.iter().any(|a| a == "own") {
                // `own`: the bar's own demo desktops (desks_demo), through the same model and tiles as the live bar
                data.desks = crate::desks_demo::tiles(&icon, desks);
                data.can_add_desk = vdesk::can_add(data.desks.len());
            }
            // `scope=apps|files|settings|actions` keeps the search to one kind, `sel=<n>` has the keys on item n of what was found
            let sel = get("sel=").and_then(|v| v.parse().ok()).unwrap_or(0);
            let panel = ui::start_panel::StartPanel::with_data(data, side, room);
            let panel = if winf { panel.windows_folders_on(true) } else { panel };
            let panel = if compact { panel.compact_on(true, get("btn=") == Some("left"), glass_arg(args).filter(|g| !g.solid)).on_screen((sw as f32 / scale, sh as f32 / scale)) } else { panel };
            let panel = panel.in_state(state).typed(&query).scoped(get("scope=").unwrap_or(""), sel);
            // `own menu=<n>`: desktop n's tile with its menu of pictures open (0 = the first)
            let menu = args.iter().find_map(|a| a.strip_prefix("menu=")).and_then(|v| v.parse().ok()).filter(|_| args.iter().any(|a| a == "own"));
            Box::new(match menu {
                Some(i) => panel.desk_menu(i),
                None => panel,
            })
        } else if what == "emoji" {
            // the emoji picker: `tab=sym|clip`, `cat=<0..9>`, `q` typed, `sel=<n>`, `tone` (its menu on the selected cell), `toned`
            // (thumbs and waving hand in a medium tone), `edge` (pressed to the right edge of the screen)
            use ui::emoji_panel::{EmojiPanel, Tab};
            let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k));
            let tab = match get("tab=") {
                Some("sym") => Tab::Symbols,
                Some("clip") => Tab::Clip,
                _ => Tab::Emoji,
            };
            let px = |v: f32| (v * scale).round() as i32;
            let at = if args.iter().any(|a| a == "edge") { (sw - px(8.0 + 360.0), px(160.0)) } else { (sw / 2 - px(180.0), px(160.0)) };
            let recent = ["🔥", "👍", "😂", "🎉", "❤\u{FE0F}", "🦀", "🚀", "✨"].map(String::from).to_vec();
            let tones = if args.iter().any(|a| a == "toned") { vec![("👍".into(), "🏽".into()), ("👋".into(), "🏽".into())] } else { Vec::new() };
            let clip = ["git push origin redesign/obsidian", "Скриншот 1440 × 900", "https://github.com/Lemxy/WinRust", "Kepez, Antalya"].map(String::from).to_vec();
            let cat = get("cat=").and_then(|v| v.parse().ok()).unwrap_or(0);
            let sel = get("sel=").and_then(|v| v.parse().ok()).unwrap_or(0);
            Box::new(EmojiPanel::new(at, 0, crate::emoji::Kept { recent, tones }, clip).in_state(tab, cat, &query, sel, args.iter().any(|a| a == "tone")))
        } else if what == "clipboard" {
            // the Win+V card: `state=three|many|one|two|images|pinned|menu|empty|edge|admin` (the board's states), `sel=<n>` the
            // selected card, `hover=<1000 + 4 * card (+1 its pin, +2 its cross)>`
            use hist::{Body, History};
            let dib = |w: i32, h: i32, seed: u32| {
                let mut d = vec![0u8; 40];
                d[0] = 40;
                d[4..8].copy_from_slice(&w.to_le_bytes());
                d[8..12].copy_from_slice(&h.to_le_bytes());
                (d[12], d[14]) = (1, 32);
                for y in 0..h {
                    for x in 0..w {
                        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
                        let band = ((u * 3.0 + v * 2.0 + seed as f32).sin() * 0.5 + 0.5) * 90.0;
                        d.extend([(150.0 - 60.0 * v + band * 0.4) as u8, (70.0 + 80.0 * u) as u8, (40.0 + band + 50.0 * v * (seed % 3) as f32) as u8, 255]);
                    }
                }
                Body::Image(std::sync::Arc::new(hist::image(d).expect("a demo picture")))
            };
            let text = |s: &str| Body::Text(s.to_string());
            let now = 1_800_000_000u64;
            // the oldest first, with its age in minutes and whether it is pinned
            let link = (text("https://github.com/limeflash/winrust-re/pull/2"), 1, false);
            let wide = (dib(1920, 1080, 1), 4, false);
            let note = (text("Встреча переносится на 15:30. Ссылка та же, повестка: календарь в часах, Win+V и подсказка прилипания окон."), 12, false);
            let code = |pinned| (text("cargo build --release -p topbar"), 25, pinned);
            let tall = (dib(1080, 1920, 2), 38, false);
            let small = (dib(48, 48, 3), 60, false);
            let items: Vec<(Body, u64, bool)> = match fm_state {
                "empty" => Vec::new(),
                "one" => vec![link],
                "two" => vec![code(false), link],
                "images" => vec![wide, tall, small],
                "pinned" => vec![(code(true).0, 25, true), (link.0, 1, true)],
                "many" => vec![link, wide, note, code(true), tall, small, (text("#1F6FEB"), 60, false), (text("Kepez mahallesi — забрать посылку до 19:00"), 120, false)],
                _ => vec![link, wide, note],
            };
            let mut h = History::default();
            for (body, mins, pinned) in items.into_iter().rev() {
                h.push(body, now - mins * 60);
                if pinned {
                    let id = h.items[0].id;
                    h.pin(id);
                }
            }
            let px = |v: f32| (v * scale).round() as i32;
            let pt = if fm_state == "edge" { (sw - px(20.0), sh - px(260.0)) } else { (sw / 2, px(150.0)) };
            let sel = args.iter().find_map(|a| a.strip_prefix("sel=")).and_then(|v| v.parse().ok()).unwrap_or(if fm_state == "menu" { 2 } else { 0 });
            let menu = (fm_state == "menu").then_some((2, 120.0, 300.0));
            Box::new(ui::clip_panel::ClipPanel::new(h.items, now, pt, [0, 0, sw, anchor.bar.1], scale, 0).in_state(sel, menu))
        } else if what == "start" || what == "search" {
            apps::load(); // the machine's apps, synchronously, with the icons of what is pinned
            if args.iter().any(|a| a == "builtins") {
                apps::add_demo_builtins(); // the machine may have none of the built-in apps the design draws as glyphs
            }
            if what == "start" {
                // `real`: this machine's apps, tabs and account, for a look at home (never for a published picture)
                let room = ui::start_panel::StartPanel::bar_room(&anchor, scale);
                // and this machine's desktops, as the bar's Start shows them (its own while Explorer is not running)
                crate::EXPLORER_UP.store(!find_other("Shell_TrayWnd").is_null(), Relaxed);
                let (desks, cur) = vdesk::desktops();
                let mini = vdesk::miniatures_on(&desks, cur, anchor.origin, anchor.screen);
                let tiles = crate::wins::desk_tiles(&desks, cur, mini);
                let panel = ui::start_panel::StartPanel::new(side, room, tiles, vdesk::can_add(desks.len()), |_| {}).typed(&query);
                Box::new(if args.iter().any(|a| a == "recent") { panel.in_state("recent") } else { panel })
            } else if let Some(state) = args.iter().find_map(|a| a.strip_prefix("state=")) {
                Box::new(ui::search_panel::SearchPanel::demo(screen_h, state)) // the long list of files (v0.8.8): see there
            } else if let Some(pin) = args.iter().find_map(|a| a.strip_prefix("pins=")) {
                // the pinned results (v0.8.4) on made-up files: `pins=<n>` pins made-up file n (`-` none), `gone` has it gone from
                // the disk, `menu=<row>` opens that row's menu
                let files: Vec<(String, bool)> = [r"C:\Users\Alice\Documents\Plan 2027.docx", r"D:\Finance\Budget 2027.xlsx", r"C:\Users\Alice\Desktop\Trip 2027"].iter().enumerate().map(|(i, p)| (p.to_string(), i == 2)).collect();
                let pins: Vec<String> = pin.parse::<usize>().ok().and_then(|n| files.get(n)).map(|f| f.0.clone()).into_iter().collect();
                let gone = if args.iter().any(|a| a == "gone") { pins.clone() } else { Vec::new() };
                let panel = ui::search_panel::SearchPanel::with_query(900.0, &query, Vec::new(), Vec::new());
                ui::search_panel::set_files_pinned(&query, files, pins, &gone);
                Box::new(panel.with_menu(args.iter().find_map(|a| a.strip_prefix("menu=")).and_then(|v| v.parse().ok()).unwrap_or(usize::MAX)))
            } else {
                let files = if query.chars().count() < 2 {
                    Vec::new()
                } else {
                    winrust_common::search::ask_all(&query).into_iter().take(3).map(|p| (std::fs::metadata(&p).is_ok_and(|m| m.is_dir()), p)).map(|(d, p)| (p, d)).collect()
                };
                Box::new(ui::search_panel::SearchPanel::with_query(900.0, &query, files, apps::recent(3)))
            }
        } else if what.starts_with("settings") {
            use ui::settings_panel::{Info, Page, SettingsPanel, System, Upd};
            let page = what.split_once(':').and_then(|(_, p)| Page::parse(p)).unwrap_or(Page::Look);
            let themes: Vec<_> = (0..tpl)
                .map(|i| i18n::style::Theme {
                    name: format!("Template {}", i + 1),
                    style: i18n::style::ALL[(i + 1) % 3],
                    colors: if i % 2 == 0 { [u32::MAX; 7] } else { [0x2a1a10, u32::MAX, u32::MAX, u32::MAX, 0x48a3ff, u32::MAX, u32::MAX] },
                    opacity: [85, 70, 55][i % 3],
                    accent: i18n::style::Accent::ALL[(i + 1) % 5],
                })
                .collect();
            let info = Info {
                version: "0.5.9".into(),
                auto: || Some(true),
                act: |_| {},
                wallpaper: || r"C:\Windows\Web\Wallpaper\Windows\img19.jpg".into(),
                system: || System { shell: false, tray: None, search_key: true, taskmgr_key: true, clipboard: true, wsearch_off: Some(true), taskbar_hidden: true, hibernate: true, ..System::default() },
                displays: if args.iter().any(|a| a == "onemon") { || vec![ui::settings_panel::Display { key: "main".into(), name: "1".into(), main: true, primary: true, number: 1, size: (2560, 1440), on: true }] } else { || vec![
                    ui::settings_panel::Display { key: "main".into(), name: "1 · DELL U2723QE · 2560×1440".into(), main: true, primary: true, number: 1, size: (2560, 1440), on: true },
                    ui::settings_panel::Display { key: "second".into(), name: "2 · Generic PnP Monitor · 1920×1080".into(), main: false, primary: false, number: 2, size: (1920, 1080), on: true },
                ] },
                glass: || [None, Some(glass::Why::Remote), Some(glass::Why::NoTransparency), Some(glass::Why::Refused), Some(glass::Why::Battery)][GLASS_WHY.load(Relaxed).min(4)],
            };
            // `settings:glass` and `settings:layout`: `gl=on|off|remote|notransp|refused|battery` (the glass and why it is solid),
            // `density=clear|reg|thick`, `tint=bar|light|dark`, `dicons=s|m|l|xl`, `dsearch=off|icon|field`, `dfull=peek|hide|top`
            if let Some(g) = args.iter().find_map(|a| a.strip_prefix("gl=")) {
                use i18n::style as st;
                st::GLASS.set(g != "off");
                GLASS_WHY.store(["remote", "notransp", "refused", "battery"].iter().position(|&w| w == g).map_or(0, |i| i + 1), Relaxed);
                let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k));
                // (what is not asked for is the default, whatever an earlier picture left in the scratch folder)
                st::set_glass_density(st::GlassDensity::parse(get("density=").unwrap_or_default()));
                st::set_glass_tint(st::GlassTint::parse(get("tint=").unwrap_or_default()));
                st::set_dock_icon(st::DockIcon::parse(get("dicons=").unwrap_or_default()));
                st::set_dock_search(st::DockSearch::parse(get("dsearch=").unwrap_or_default()));
                st::set_dock_full(st::DockFull::parse(get("dfull=").unwrap_or_default()));
            }
            let named = |k: usize| follow.split(',').nth(k).and_then(|n| n.parse::<usize>().ok()).filter(|&n| n > 0).map(|n| format!("Template {n}")).unwrap_or_default();
            let mut panel = SettingsPanel::new(info, themes, page).typed(&query).following(&named(0), &named(1));
            let state = match upd {
                "busy" => Upd::Busy(Some(0)),
                "done" => Upd::Done(0),
                _ => Upd::Idle,
            };
            panel.show(open_row, state, tiled, del, match dir_arg { "fwd" => Some(true), "bwd" => Some(false), _ => None });
            if page == Page::Shot {
                // `settings:shot state=<the board's state> [scroll=<px>]`: the page over a made-up settings file, never the machine's
                let catbox = "upload = 1\nurl = https://catbox.moe/user/api.php\nfile_field = fileToUpload\nfield.reqtype = fileupload";
                let (text, rec, warn) = match fm_state {
                    "rec" => ("", "rec", None),
                    "bad" => ("", "bad", None),
                    "custom" => ("key = 578\nname = Shot %window %Y-%m-%d %H-%M\nfolder = D:\\Lime\\Screenshots", "", None),
                    "keep" => ("clipboard = 0", "", Some(true)),
                    "nofile" => ("file = 0", "", None),
                    "jpg" => ("format = jpg", "", None),
                    "upload" | "sending" => (catbox, "", None),
                    "noaddr" => ("upload = 1", "", None),
                    _ => ("", "", None),
                };
                let low = matches!(fm_state, "jpg" | "nowebp" | "upload" | "sending" | "noaddr"); // these states are at the page's end
                let scroll = args.iter().find_map(|a| a.strip_prefix("scroll=")).and_then(|v| v.parse().ok()).unwrap_or(if low { 9999.0 } else { 0.0 });
                panel = panel.with_shot(text, (fm_state != "off", fm_state != "nowebp", fm_state == "sending"), rec, warn).scrolled(scroll);
            } else if let Some(px) = args.iter().find_map(|a| a.strip_prefix("scroll=")).and_then(|v| v.parse().ok()) {
                panel = panel.scrolled(px); // the other long pages (`settings:glass scroll=9999`: its end)
            }
            if let Some(k) = args.iter().find_map(|a| a.strip_prefix("keys=")) {
                panel = panel.with_keys(&k.replace(';', "\n")); // `settings:keys keys=search=Win+Q;clip=none`: the file of the settings' Shortcuts page
            }
            if let Some(name) = args.iter().find_map(|a| a.strip_prefix("ren=")) {
                panel = panel.renaming(1, name); // `settings:templates tpl=3 ren=Evening`: the second template's name being typed
            }
            if let Some(state) = args.iter().find_map(|a| a.strip_prefix("form=")) {
                panel = panel.with_cal(state); // `settings:calendar cal=on|none form=form|wrong|busy|icloud`
            }
            Box::new(panel)
        } else if what == "load" {
            let gap = barui::mon_tip_gap(&barui::shape(style, side, bar_size), bar_size);
            Box::new(ui::load_card::LoadCard::new(load_key == MON_CPU, match load_key { MON_NET => load::net_card, MON_GPU => load::gpu_card, _ => load::card }, side, gap, || {}))
        } else if what == "tray2" {
            let room = if side == Side::Bottom { p.rest.1 as f32 / scale } else { screen_h } - 24.0;
            Box::new(ui::tray_pick::TrayPick::new(demo_pick_rows, |_| {}, || {}, room))
        } else if what == "jumplist" {
            demo_jump(side, n_wins, recent, !args.iter().any(|a| a == "nokill"), args.iter().any(|a| a == "tasks"), &icon, at)
        } else if what == "preview" {
            demo_preview(n_wins, &icon, at, fm_state, args.iter().find_map(|a| a.strip_prefix("groups=")).unwrap_or(""), sw as f32 / scale - 24.0)
        } else if what == "taskview" && args.iter().any(|a| a == "own") {
            // the bar's own demo desktops; `drag=<card>,<tile>`: a window card carried onto a desktop's tile
            let drag = args.iter().find_map(|a| a.strip_prefix("drag=")).and_then(|v| v.split_once(',')).and_then(|(c, t)| Some((c.parse().ok()?, t.parse().ok()?)));
            let menu = args.iter().find_map(|a| a.strip_prefix("menu=")).and_then(|v| v.parse().ok());
            crate::desks_demo::taskview(scale, (sw, sh), &icon, drag, n_desks, menu)
        } else if what == "taskview" {
            demo_taskview(scale, (sw, sh), n_wins, n_desks, &icon)
        } else if what == "switcher" {
            demo_switcher(scale, (sw, sh), n_wins, per_monitor, args.iter().find_map(|a| a.strip_prefix("state=")).unwrap_or(""), &icon)
        } else if what == "desk" {
            use ui::desk_menu::{DeskPanel, Disk, State, place};
            use winrust_common::deskmenu::{IconSize, Sort};
            // the machine's own state is never read: the mockup's numbers (604 of 953 GB), its defaults unless the arguments say
            let st = State { sort: Sort::parse(desk_sort).unwrap_or_default(), size: IconSize::parse(desk_size).unwrap_or_default(), auto: desk_auto, shown: desk_shown, recording: desk_rec, disk: desk_disk.then_some(Disk { used: 604, total: 953 }), term: desk_term };
            let (bw, bh) = DeskPanel::size_for(desk_disk);
            let px = |v: f32| (v * scale).round() as i32;
            let (at, corner) = place((px(desk_at.0), px(desk_at.1)), (px(bw), px(bh)), (0, 0, sw, if side == Side::Bottom { p.rest.1 } else { sh }), px(12.0), scale);
            // `hover=45` (the row "Open terminal here") shows the submenu beside it: on the left when the box is at the right edge
            Box::new(DeskPanel::new(st, at, corner, ui::desk_menu::sub_left(at.0, (0, 0, sw, sh), scale), |_| {}))
        } else if what == "filemenu" {
            use ui::file_menu::{Env, FileMenu, Hooks};
            let Some(d) = crate::filemenu_demo::demo(fm_state) else { panic!("filemenu: no state called {fm_state}") };
            let at = fm_at.unwrap_or(d.at);
            let px = |v: f32| (v * scale).round() as i32;
            let menu = crate::filemenu::build(&d.facts, &d.items, d.head);
            let env = Env { scale, at: (px(at.0), px(at.1)), room: (0, 0, sw, if side == Side::Bottom { p.rest.1 } else { sh }), monitor_h: sh as f32 / scale };
            let panel = FileMenu::new(menu, env, Hooks { pick: Box::new(|_| {}), fill: Box::new(|_| {}) }, Default::default());
            // `hover=<row>` lights a row of the list; the state's own submenu opens beside its row
            panel.show(d.more, hover.map(|h: i32| h as usize).or(d.foc), d.sub);
            Box::new(panel)
        } else if what == "traylist" {
            // the tray arrow's list (right click): `n` made-up programs, the first three kept on the bar
            let names = ["Windows Security - No actions needed", "OneDrive - Up to date", "Telegram", "Discord", "Mistgate VPN: disconnected, click to connect to the fastest server", "Spotify", "NVIDIA Settings", "WinRust updater"];
            let label = |i: usize| if i < 8 { names[i].to_string() } else { format!("{} ({})", names[i % 8], i / 8 + 1) };
            let items = (0..n_icons).map(|i| ui::menu::Item::new("", label(i)).pic(icon(PICK_EXES[i % 8])).check(i < 3)).collect();
            let room = if side == Side::Bottom { p.rest.1 as f32 / scale - 20.0 } else { screen_h - 24.0 };
            Box::new(ui::menu::MenuPanel::titled(Some(menus::tray_list_title().to_string()), items, 288.0, room, side, |_| {}))
        } else if what == "menu" {
            demo_menu(kind, fm_state, side, (sh as f32 / scale) - 130.0, side == Side::Right)
        } else if let Some(which) = what.strip_prefix("remove-") {
            // the question before a Store app is removed (`remove-ask`, `remove-working`, `remove-failed`); nothing is removed
            // `remove-portable`, `remove-portable-nolnk`: an app that has no uninstaller (with a shortcut to take off, or without one)
            if let Some(kind) = which.strip_prefix("portable") {
                let lnk = (kind != "-nolnk").then(|| std::path::PathBuf::from(r"C:\Users\Alex\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Herdr.lnk"));
                let exe = std::path::Path::new(r"C:\Users\Alex\AppData\Local\Programs\herdr-app\herdr-app.exe");
                Box::new(ui::remove_popup::RemovePanel::portable("Herdr", exe, lnk, || {}, |_| Ok(())))
            } else {
                let panel = ui::remove_popup::RemovePanel::new("Photo Lab", || std::sync::mpsc::channel().1);
                Box::new(panel.in_phase(which, "0x80073CFA: Removal failed. Please contact your software vendor."))
            }
        } else if let Some(which) = what.strip_prefix("power-") {
            let kind = match which {
                "shutdown" => ui::power_popup::Kind::Shutdown,
                "hibernate" => ui::power_popup::Kind::Hibernate,
                _ => ui::power_popup::Kind::Restart,
            };
            let panel = ui::power_popup::PowerPanel::new(kind, |_| {});
            Box::new(if which == "busy" { panel.busy_since(0) } else { panel })
        } else if what == "lang" {
            let items = if real {
                layout_rows()
            } else {
                [("RUS", "Русский", "Russian · ЙЦУКЕН", true), ("ENG", "English", "United States · QWERTY", false), ("TUR", "Türkçe", "Turkish Q", false)]
                    .iter()
                    .enumerate()
                    .map(|(i, &(code, name, sub, on))| ui::lang_popup::Layout { id: i as isize, code: code.into(), name: name.into(), sub: sub.into(), on })
                    .collect()
            };
            Box::new(ui::lang_popup::LangPanel::new(items, |_| {}, || {}))
        } else {
            let exes = [
                r"C:\Windows\System32\notepad.exe",
                r"C:\Windows\System32\mspaint.exe",
                r"C:\Windows\explorer.exe",
                r"C:\Windows\System32\calc.exe",
                r"C:\Windows\System32\cmd.exe",
                r"C:\Windows\System32\control.exe",
                r"C:\Windows\System32\Taskmgr.exe",
                r"C:\Windows\System32\charmap.exe",
            ];
            DEMO.with_borrow_mut(|d| {
                *d = (0..n_icons).map(|i| ui::tray_popup::Cell { icon: icon(exes[i % exes.len()]), tip: format!("Icon {}", i + 1), token: i, dot: false }).collect();
            });
            // `lift=<icon>,<place>`: an icon carried to that place
            let lift = args.iter().find_map(|a| a.strip_prefix("lift=")).and_then(|v| v.split_once(',')).and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
            let panel = ui::tray_popup::TrayPanel::new(demo_cells, |_, _, _| {}, |_, _| {});
            Box::new(if let Some((i, to)) = lift { panel.carrying(i, to) } else { panel })
        };
        let snap = canvas.clone();
        let mut grab = |x: i32, y: i32, w: i32, h: i32| {
            Some((0..h).flat_map(|row| snap[((y + row) * sw + x) as usize..((y + row) * sw + x + w) as usize].iter().copied()).collect::<Vec<u32>>())
        };
        if what == "popups" {
            render_popups((&mut gfx, canvas.as_mut_slice()), (sw, sh), (file, scale, t), (anchor, hover), (&p, bar_surf));
            return;
        }
        let mut popup = Popup::new(&mut gfx, content, anchor, base, &mut grab);
        popup.set_hover(hover);
        if benchmarking {
            let mut bench = Bench::new();
            // `click=<id>`: the panel at rest, then the frames of what that click sets moving (Quick settings' sound list)
            // `settled`: the frames of a panel that has opened (what each mouse move of a drag draws again)
            let t0 = if click.is_some() || args.iter().any(|a| a == "settled") {
                let _ = popup.frame(&mut gfx, 2000);
                if let Some(id) = click {
                    let _ = popup.click_id(id);
                }
                2000
            } else {
                0
            };
            for i in 0..120 {
                windows_sys::Win32::Graphics::Dwm::DwmFlush();
                ui::gfx::bench_start();
                let start = std::time::Instant::now();
                let shown = popup.frame(&mut gfx, t0 + i * 4);
                let elapsed = start.elapsed();
                let end = ui::gfx::bench_end();
                let start = std::time::Instant::now();
                if let Some((_, alpha)) = shown.scrim { bench.show(2, popup.scrim_surface(), alpha); }
                if shown.shadow.2 > 0 && shown.shadow.3 > 0 { bench.show(1, popup.surfaces().1, shown.shadow_alpha); }
                ui::gfx::shape(whwnd(bench.win[0]), shown.shape.as_ref().map(std::slice::from_ref));
                bench.show(0, popup.surfaces().0, shown.alpha);
                ui::gfx::commit();
                let present = start.elapsed();
                bench.record(elapsed, end, present, ui::gfx::gpu_wait());
            }
            bench.report(&if click.is_some() { format!("{what}+click") } else { what.to_string() });
            let (mut t, mut busy) = (t0 + 120 * 4, true);
            while busy && t < 120 * 4 + 6000 {
                busy = popup.frame(&mut gfx, t).busy;
                t += 16;
            }
            println!("  {what} at rest: {}", if busy { "still asks for frames after 6 s (a content that animates by itself)".to_string() } else { format!("no frame wanted {} ms after the opening", t) });
            return;
        }
        let _ = popup.frame(&mut gfx, base); // the first frame stamps what opens with the panel (the rising blocks of the first page)
        if let Some(id) = click {
            // the panel at rest, a click on item `id`, then the frame `after` ms later (the ones in between run as the live timer does)
            let _ = popup.frame(&mut gfx, base + t);
            let _ = popup.click_id(id); // what it asks of the bar (a repaint, a toast) is not done here
            for ms in (0..after).step_by(16) {
                let _ = popup.frame(&mut gfx, base + t + ms);
            }
        }
        let shown = popup.frame(&mut gfx, base + t + after);
        for (i, h) in popup.holes().iter().enumerate() {
            fake_window(&mut canvas, (sw, sh), h.rect, i);
        }
        let (panel, shade) = popup.surfaces();
        if let Some((r, a)) = shown.scrim {
            blend(&mut canvas, (sw, sh), popup.scrim_surface().pixels(), r.2, (r.0, r.1), a);
        }
        blend(&mut canvas, (sw, sh), shade.pixels(), shown.shadow.2, (shown.shadow.0, shown.shadow.1), shown.shadow_alpha);
        blend(&mut canvas, (sw, sh), panel.pixels(), shown.win.2, (shown.win.0, shown.win.1), shown.alpha);
        if let Some(under) = &under_glass {
            let (x, y, w, h) = p.bar;
            for row in y.max(0)..(y + h).min(sh) {
                let at = |x: i32| (row * sw + x.clamp(0, sw)) as usize;
                canvas[at(x)..at(x + w)].copy_from_slice(&under[at(x)..at(x + w)]);
            }
        }
        blend(&mut canvas, (sw, sh), bar_surf.pixels(), p.win.2, (p.win.0, p.win.1), p.alpha); // the bar stands above every panel
        if let Some((text, along, top)) = popup.tip() {
            let mut tip = ui::tip::Tip::new(scale, (sw, sh));
            let place = ui::tip::Place { side: Side::Bottom, along, edge: top - (8.0 * scale).round() as i32, mon: (0, 0, 0, 0), glass: None };
            tip.show(&mut gfx, &text, place, 0, 0, None);
            let (win, _, alpha) = tip.frame(&mut gfx, 5000);
            blend(&mut canvas, (sw, sh), tip.surface().pixels(), win.2, (win.0, win.1), alpha);
        }
        if whole {
            (0, 0, sw, sh)
        } else if what == "filemenu" {
            // the box and what stands beside it (the submenu, the shadows)
            let (b, m, side_room) = (popup.rect(), (60.0 * scale) as i32, (350.0 * scale) as i32);
            ((b.0 - side_room).max(0), (b.1 - m).max(0), (b.0 + b.2 + side_room).min(sw), (b.1 + b.3 + m).min(sh))
        } else if what == "desk" {
            // the box alone with room for its shadow: the desktop's menu stands where the pointer was, not at the bar; with the
            // submenu open, what stands beside the box too
            let (b, m) = (popup.rect(), (30.0 * scale) as i32);
            let side_room = if hover.is_some_and(|h| h >= ui::desk_menu::TERM_ROW) { (300.0 * scale) as i32 } else { m };
            ((b.0 - side_room).max(0), (b.1 - m).max(0), (b.0 + b.2 + side_room).min(sw), (b.1 + b.3 + m).min(sh))
        } else {
            around(popup.rect())
        }
    };
    let (x0, y0, x1, y1) = crop;
    let (w, h) = (x1 - x0, y1 - y0);
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in y0..y1 {
        out.extend_from_slice(&canvas[(y * sw + x0) as usize..(y * sw + x1) as usize]);
    }
    if gfx.save_png(file, w as u32, h as u32, &out).is_err() {
        let _ = std::fs::write(format!("{file}.err.txt"), "could not write the png");
    }
}

// ---------------------------------------------------------------------------------------------------------------------

/// `topbar --render-thumbs <file.png>`: does `DwmRegisterThumbnail` draw into the windows the panels are made of? Creates a
/// source window (left half red, right half blue), then tries three ways to show its thumbnail and looks at the screen:
/// A) registered on a layered window painted with `UpdateLayeredWindow` (what a panel is); B) registered on a plain window
/// under that layered one, which has a hole over the thumbnail (what `ui::live` does); C) on a layered window set up with
/// `SetLayeredWindowAttributes` (what the old flyouts were). Prints the colours found to `<file.png>.txt`. The windows are on
/// the screen for about a second and never take the focus.
pub(crate) unsafe fn render_thumbs(args: &[String]) {
    use ui::gfx::{Gfx, Rect, Rgba, Surface};
    use windows_sys::Win32::Graphics::Dwm::{DWM_THUMBNAIL_PROPERTIES, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE, DwmFlush, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties};
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    SetProcessDPIAware();
    let Some(file) = args.first() else { return };
    let hi = GetModuleHandleW(null());
    unsafe extern "system" fn gray_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_PAINT {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            let mut r: RECT = zeroed();
            GetClientRect(h, &mut r);
            let b = CreateSolidBrush(0x0040_4040);
            FillRect(dc, &r, b);
            DeleteObject(b);
            EndPaint(h, &ps);
            return 0;
        }
        DefWindowProcW(h, m, w, l)
    }
    unsafe extern "system" fn src_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_PAINT {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            let mut r: RECT = zeroed();
            GetClientRect(h, &mut r);
            let (red, blue) = (CreateSolidBrush(0x0000_00FF), CreateSolidBrush(0x00FF_0000));
            FillRect(dc, &RECT { left: 0, top: 0, right: r.right / 2, bottom: r.bottom }, red);
            FillRect(dc, &RECT { left: r.right / 2, top: 0, right: r.right, bottom: r.bottom }, blue);
            DeleteObject(red);
            DeleteObject(blue);
            EndPaint(h, &ps);
            return 0;
        }
        DefWindowProcW(h, m, w, l)
    }
    let class = |name: &str, p: WNDPROC| {
        let n = wide(name);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: p, hInstance: hi, lpszClassName: n.as_ptr(), ..zeroed() });
        n
    };
    let (src_c, gray_c) = (class("topbar_probe_src", Some(src_proc)), class("topbar_probe_gray", Some(gray_proc)));
    let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    let make = |c: &[u16], ex: u32, x: i32, y: i32, w: i32, h: i32| CreateWindowExW(ex, c.as_ptr(), null(), WS_POPUP | WS_VISIBLE, x, y, w, h, null_mut(), null_mut(), hi, null());
    let pump = |ms: u32| {
        let end = GetTickCount64() + u64::from(ms);
        let mut m: MSG = zeroed();
        while GetTickCount64() < end {
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        DwmFlush();
    };
    let src = make(&src_c, ex, 40, 40, 300, 200);
    pump(200);
    let (px, py, pw, ph) = (500, 300, 400, 300);
    let rect = RECT { left: 50, top: 50, right: 350, bottom: 250 };
    let props = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE, rcDestination: rect, rcSource: zeroed(), opacity: 255, fVisible: 1, fSourceClientAreaOnly: 0 };
    let mut gfx = Gfx::new(1.0).expect("the renderer");
    let mut grab = Surface::new();
    let mut report = String::new();
    // what colour the screen shows at three places of the probe area: left of the thumbnail, right of it, in the glass
    let look = |g: &mut Surface| -> (u32, u32, u32) {
        g.grab(px, py, pw, ph);
        let p = g.pixels();
        let at = |x: i32, y: i32| p[(y * pw + x) as usize] & 0x00ff_ffff;
        (at(130, 150), at(270, 150), at(20, 20))
    };
    let tint = |gfx: &mut Gfx, s: &mut Surface, a: f32, hole: bool| {
        let _ = gfx.paint(s, pw, ph, |c| {
            c.fill(Rect::new(0.0, 0.0, pw as f32, ph as f32), 20.0, Rgba::css(16, 17, 24, a));
            if hole {
                c.erase(Rect::new(50.0, 50.0, 300.0, 200.0), 12.0);
                c.fill(Rect::new(50.0, 50.0, 300.0, 200.0), 12.0, Rgba::new(0.0, 0.0, 0.0, 1.0 / 255.0));
            }
        });
    };

    // A: a layered window with per-pixel alpha, the thumbnail on it
    let l = make(&gray_c, ex | WS_EX_LAYERED, px, py, pw, ph);
    let mut surf = Surface::new();
    tint(&mut gfx, &mut surf, 0.3, false);
    surf.present(whwnd(l), px, py, 255);
    let mut id = 0isize;
    let r = DwmRegisterThumbnail(l, src, &mut id);
    DwmUpdateThumbnailProperties(id, &props);
    pump(500);
    let (a, b, c) = look(&mut grab);
    report += &format!("A UpdateLayeredWindow, thumbnail on it: register={r} left={a:06x} right={b:06x} corner={c:06x}\n");
    DwmUnregisterThumbnail(id);
    DestroyWindow(l);

    // B: a plain window under a layered one with a hole
    let h = make(&gray_c, ex, px, py, pw, ph);
    let mut id = 0isize;
    let r = DwmRegisterThumbnail(h, src, &mut id);
    DwmUpdateThumbnailProperties(id, &props);
    let l = make(&gray_c, ex | WS_EX_LAYERED, px, py, pw, ph);
    tint(&mut gfx, &mut surf, 0.82, true);
    surf.present(whwnd(l), px, py, 255);
    SetWindowPos(h, l, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); // under it
    pump(500);
    let (a, b, c) = look(&mut grab);
    let top = WindowFromPoint(POINT { x: px + 130, y: py + 150 });
    let glass = WindowFromPoint(POINT { x: px + 20, y: py + 20 });
    let which = |w: HWND| if w == l { "layered" } else if w == h { "plain" } else { "other" };
    report += &format!("B plain window under a layered one with a hole: register={r} left={a:06x} right={b:06x} corner={c:06x} pointer in the hole: {} in the glass: {}\n", which(top), which(glass));
    let _ = gfx.save_png(file, pw as u32, ph as u32, grab.pixels());
    DwmUnregisterThumbnail(id);
    DestroyWindow(l);
    DestroyWindow(h);

    // C: a layered window with a constant alpha (the old flyouts)
    let l = make(&gray_c, ex | WS_EX_LAYERED, px, py, pw, ph);
    SetLayeredWindowAttributes(l, 0, 255, LWA_ALPHA);
    let mut id = 0isize;
    let r = DwmRegisterThumbnail(l, src, &mut id);
    DwmUpdateThumbnailProperties(id, &props);
    pump(500);
    let (a, b, c) = look(&mut grab);
    report += &format!("C SetLayeredWindowAttributes, thumbnail on it: register={r} left={a:06x} right={b:06x} corner={c:06x}\n");
    DwmUnregisterThumbnail(id);
    DestroyWindow(l);
    DestroyWindow(src);
    let _ = std::fs::write(format!("{file}.txt"), report);
}
