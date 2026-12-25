//! The settings of WinRust (HuhDept/WinRust, the project this one began from) taken over once, when the bar of WinRust:RE starts for
//! the first time. WinRust keeps the bar's options in `%APPDATA%\topbar-*.txt`, a number each (no file: its default); ours are words
//! and switches under `%ProgramData%\WinRust`. Only what the person changed there is carried over, and only what has a counterpart.
//!
//! WinRust's own files stay as they are. The few that both read under one name and that change here (`style.txt`, `glass.txt`, the
//! apps pinned to Start) are copied to `%APPDATA%\WinRust\before-import` first.
use crate::style as st;
use std::path::{Path, PathBuf};

/// Written at the first start whether or not there was anything to take: a WinRust installed later is not imported.
const DONE: &str = r"WinRust\import-done.txt";
const BACKUP: &str = r"WinRust\before-import";

/// Files under `%ProgramData%\WinRust` that only this project writes, beside the switches of `style::FLAGS`.
const OURS: [&str; 18] = [
    "accent.txt", "all-bars.txt", "anim.txt", "app-colors.txt", "app-icon.txt", "apps-on.txt", "device-battery.txt", "dnd.txt", "dock-full.txt", "dock-icon.txt",
    "dock-search.txt", "glass-density.txt", "glass-tint.txt", "group-click.txt", "icon-gap.txt", "island-delay.txt", "mark.txt", "other-bars.txt",
];
/// And under `%APPDATA%`.
const OURS_USER: [&str; 8] = [
    "topbar-desktops.txt", "topbar-emoji.txt", "topbar-qs-order.txt", "topbar-snip.txt", "topbar-start-tabs.txt", "topbar-tray-order.txt",
    r"WinRust\alarms.txt", r"WinRust\reminders.txt",
];

/// The two folders the settings are in.
struct Dirs {
    /// `%APPDATA%`.
    user: PathBuf,
    /// `%ProgramData%\WinRust`.
    shared: PathBuf,
}

/// What is to be written.
#[derive(Default, Debug, PartialEq)]
struct Plan {
    user: Vec<(String, String)>,
    shared: Vec<(String, String)>,
}

impl Plan {
    fn flag(&mut self, f: &st::Flag, on: bool) {
        self.put(&format!("{}.txt", f.name()), if on { "1" } else { "0" });
    }
    fn put(&mut self, file: &str, text: &str) {
        self.shared.push((file.to_string(), text.to_string()));
    }
}

/// Takes WinRust's settings over if this is the first start of WinRust:RE for this person; call it before the settings are read.
pub fn once() {
    let (Some(user), Some(shared)) = (std::env::var_os("APPDATA").map(PathBuf::from), crate::data_file("")) else { return };
    run(&Dirs { user, shared }, &now());
}

/// The local time as `yyyy-mm-dd hh:mm`, the way WinRust writes its reminders.
fn now() -> String {
    // SAFETY: fills a plain struct of ours.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

fn run(d: &Dirs, now: &str) {
    let done = d.user.join(DONE);
    if done.exists() {
        return;
    }
    let _ = std::fs::create_dir_all(d.user.join("WinRust"));
    let _ = std::fs::write(&done, "The settings of WinRust are looked for once, at the first start.\r\n");
    if used(d) {
        return;
    }
    let plan = plan(d, now);
    for (dir, files) in [(&d.user, &plan.user), (&d.shared, &plan.shared)] {
        for (name, text) in files {
            let _ = put(&dir.join(name), text, &d.user.join(BACKUP));
        }
    }
}

/// WinRust:RE has settings of its own already: they are not touched.
fn used(d: &Dirs) -> bool {
    // (glass.txt is the one switch whose name WinRust uses too)
    let flags = st::FLAGS.iter().map(|f| format!("{}.txt", f.name())).filter(|n| n != "glass.txt");
    flags.chain(OURS.map(String::from)).any(|n| d.shared.join(n).exists()) || OURS_USER.iter().any(|n| d.user.join(n).exists())
}

/// Writes a file; the one that stands there is copied to `backup` first, and stays when that fails. The bar may run elevated and
/// anyone can put a link into ProgramData: what stands there is removed and the file is made anew, never written through.
fn put(file: &Path, text: &str, backup: &Path) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(file.parent().unwrap_or(file))?;
    if file.exists() {
        std::fs::create_dir_all(backup)?;
        std::fs::copy(file, backup.join(file.file_name().unwrap_or_default()))?;
    }
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    std::fs::OpenOptions::new().write(true).create_new(true).open(file)?.write_all(text.as_bytes())
}

/// The row's size nearest to `px`, never its 0 ("Auto").
fn nearest(sizes: &[u8], px: u32) -> String {
    sizes.iter().filter(|&&s| s > 0).min_by_key(|&&s| px.abs_diff(u32::from(s))).map_or(String::new(), u8::to_string)
}

fn plan(d: &Dirs, now: &str) -> Plan {
    let mut p = Plan::default();
    let text = |f: PathBuf| std::fs::read(f).ok().map(|b| String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_string());
    // an option of WinRust's bar; 0 is its default, whatever that is
    let opt = |name: &str| text(d.user.join(format!("topbar-{name}.txt"))).and_then(|s| s.trim().parse::<u32>().ok());
    let on = |name: &str| opt(name).is_some_and(|v| v != 0);

    // switches: WinRust's name, ours, and what ours becomes when WinRust's is on
    let switches: [(&str, &st::Flag, bool); 26] = [
        ("no-search", &st::SHOW_SEARCH, false),
        ("no-taskview", &st::SHOW_TASKVIEW, false),
        ("no-gear", &st::SHOW_GEAR, false),
        ("no-lang", &st::SHOW_INPUT_LANGUAGE, false),
        ("no-power", &st::SHOW_RESTART, false),
        ("no-power", &st::SHOW_SHUTDOWN, false),
        ("recycle-bin", &st::SHOW_RECYCLE, true),
        ("never-combine", &st::NEVER_COMBINE, true),
        ("no-discord-count", &st::DISCORD_COUNT, false),
        ("fit-content", &st::FIT_CONTENT, true),
        ("lock", &st::BAR_LOCK, true),
        ("widget-cpu", &st::CPU_WIDGET, true),
        ("widget-memory", &st::RAM_WIDGET, true),
        ("widget-gpu", &st::GPU_WIDGET, true),
        ("widget-network", &st::NET_WIDGET, true),
        ("island", &st::ISLAND, true),
        ("island-notch", &st::ISLAND_NOTCH, true),
        ("island-fullscreen", &st::ISLAND_FULL, true),
        ("island-stats", &st::ISLAND_PC, true),
        ("second-no-start", &st::SECOND_START, false),
        ("second-no-pins", &st::SECOND_PINS, false),
        ("second-no-tray", &st::SECOND_TRAY, false),
        ("second-no-clock", &st::SECOND_CLOCK, false),
        ("no-kill", &st::SHOW_KILL, false),
        ("no-alttab-hover", &st::ALTTAB_HOVER, false),
        ("no-snip", &st::CAPTURE_KEYS, false),
    ];
    for (theirs, ours, value) in switches {
        if on(theirs) {
            p.flag(ours, value);
        }
    }
    if opt("prtsc-region") == Some(1) {
        p.flag(&st::PRTSC_REGION, true);
    }
    if opt("mid-click") == Some(1) {
        p.flag(&st::MIDDLE_NEW, true);
    }
    // at rest WinRust's island is a thin line unless it was told to be a pill (two older files said the same)
    let rest = opt("island-rest").unwrap_or(if !on("island-slim") && on("island-keep-open") { 2 } else { 0 });
    if on("island") && rest != 2 {
        p.flag(&st::ISLAND_THIN, true);
    }
    // these two are on by being there
    if d.user.join("winrust-desktop-primary.txt").exists() {
        p.flag(&st::DESKTOP_PRIMARY, true);
    }
    if d.user.join("topbar-primary-only.txt").exists() {
        p.put("all-bars.txt", "off");
    }
    if on("own-monitor") {
        p.put("apps-on.txt", st::AppsOn::Here.name());
    }

    // choices
    match opt("group-click") {
        Some(1) => p.put("group-click.txt", st::GroupClick::Minimize.name()),
        Some(2) => p.put("group-click.txt", st::GroupClick::Cycle.name()),
        _ => {}
    }
    match opt("indicator-style") {
        Some(1) => p.put("mark.txt", st::Mark::Dot.name()),
        Some(3) => p.put("mark.txt", st::Mark::None.name()),
        _ => {}
    }
    match opt("island-delay") {
        Some(1) => p.put("island-delay.txt", st::IslandDelay::Short.name()),
        Some(2) => p.put("island-delay.txt", st::IslandDelay::Long.name()),
        _ => {}
    }
    // the room on each side of an icon there (8 by default, then 4, 6, 11 and 14), the width of the whole button here
    if let Some(gap) = opt("spacing").and_then(|i| [-8, -4, 6, 12].get((i as usize).checked_sub(1)?)) {
        p.put("icon-gap.txt", &gap.to_string());
    }
    if let Some(px) = opt("app-icon-px").filter(|&v| v > 0) {
        p.put("app-icon.txt", &nearest(&st::APP_ICON_SIZES, px));
    }
    if let Some(px) = opt("tray-icon-px").filter(|&v| v > 0) {
        p.put("tray-icon.txt", &nearest(&st::TRAY_ICON_SIZES, px));
    }

    // the clock's format: a version, the hours (0, 12 or 24), the date, and bits of which the first is the seconds
    if let Ok([1, hours, _, bits]) = std::fs::read(d.user.join("bar-clock.txt")).as_deref() {
        if bits & 1 != 0 {
            p.flag(&st::CLOCK_SECONDS, true);
        }
        if matches!(hours, 12 | 24) {
            p.put("clock-24h.txt", if *hours == 24 { "1" } else { "0" });
        }
    }

    // the look; a style we do not have is read as the classic bar as it is
    let floating = text(d.shared.join("floating.txt")).is_some_and(|s| s.trim() == "1");
    match text(d.shared.join("style.txt")).unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "oxid" | "macos" => {
            p.put("style.txt", st::Style::Dock.name());
            p.flag(&st::GLASS, true);
        }
        "dock" => {}
        s => {
            if floating {
                p.put("style.txt", st::Style::Floating.name());
            }
            match s {
                "win11-light" => p.put("mode.txt", st::ModePref::Light.name()),
                "win11-dark" => p.put("mode.txt", st::ModePref::Dark.name()),
                _ => {}
            }
        }
    }

    // the apps pinned to Start: groups there, one list here
    if let Some(flat) = text(d.user.join("topbar-start.txt")).and_then(|t| flat_pins(&t)) {
        p.user.push(("topbar-start.txt".into(), flat));
    }
    if let Some(book) = text(d.user.join("topbar-reminders.txt")).and_then(|t| reminders(&t, now)) {
        p.user.push((r"WinRust\reminders.txt".into(), book));
    }
    p
}

/// WinRust's `topbar-start.txt` without its groups (`[name]`, their apps indented under it); None when it has none.
fn flat_pins(text: &str) -> Option<String> {
    let header = |l: &str| l.starts_with('[') && l.trim_end().ends_with(']');
    text.lines().any(|l| header(l) || l.starts_with([' ', '\t'])).then(|| {
        let apps: Vec<&str> = text.lines().filter(|l| !header(l)).map(str::trim).filter(|l| !l.is_empty()).collect();
        apps.join("\n")
    })
}

/// WinRust's reminders (`yyyy-mm-dd hh:mm|text`, `:daily` and the like after the time) as the bar's own file. Ours do not repeat:
/// one that did comes once, at its next time. What is past is kept as done and does not ring.
fn reminders(text: &str, now: &str) -> Option<String> {
    let rows: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let (when, what) = l.split_once('|')?;
            let (date, time) = when.trim().split_once(' ')?;
            let mut t = time.split(':').map(|n| n.parse::<u32>().ok());
            let (h, m) = (t.next()??, t.next()??);
            let mut n = date.split('-').map(|n| n.parse::<u32>().ok());
            let (y, mo, day) = (n.next()??, n.next()??, n.next()??);
            let what: String = what.trim().chars().take(80).collect();
            (h < 24 && m < 60 && !what.is_empty()).then(|| (format!("{y:04}-{mo:02}-{day:02}"), format!("{h:02}:{m:02}"), what))
        })
        .enumerate()
        .map(|(i, (date, time, what))| {
            let state = if format!("{date} {time}").as_str() < now { "done" } else { "wait" };
            format!("reminder id={} at={date}T{time} state={state} snoozed=0 text={what}\r\n", i + 1)
        })
        .collect();
    (!rows.is_empty()).then(|| format!("winrust-reminders 1\r\n{}", rows.concat()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const NOW: &str = "2026-12-25 12:00";

    /// Two folders of the test's own, filled and removed again.
    struct Pc(PathBuf, Dirs);
    impl Pc {
        fn new(name: &str, user: &[(&str, &str)], shared: &[(&str, &str)]) -> Pc {
            let root = std::env::temp_dir().join(format!("winrust-import-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let d = Dirs { user: root.join("user"), shared: root.join("shared") };
            for (dir, files) in [(&d.user, user), (&d.shared, shared)] {
                fs::create_dir_all(dir).unwrap();
                files.iter().for_each(|(n, t)| fs::write(dir.join(n), t).unwrap());
            }
            Pc(root, d)
        }
        fn user(&self, n: &str) -> Option<String> {
            fs::read_to_string(self.1.user.join(n)).ok()
        }
        fn shared(&self, n: &str) -> Option<String> {
            fs::read_to_string(self.1.shared.join(n)).ok()
        }
        fn shared_count(&self) -> usize {
            fs::read_dir(&self.1.shared).unwrap().count()
        }
    }
    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_winrust_bar_comes_over_with_what_was_changed_in_it() {
        let user = [
            ("topbar-no-search.txt", "1"), ("topbar-no-gear.txt", "0"), ("topbar-no-power.txt", "1"), ("topbar-never-combine.txt", "1\r\n"),
            ("topbar-widget-cpu.txt", "2"), ("topbar-island.txt", "1"), ("topbar-island-delay.txt", "2"), ("topbar-group-click.txt", "2"),
            ("topbar-indicator-style.txt", "3"), ("topbar-spacing.txt", "4"), ("topbar-app-icon-px.txt", "48"), ("topbar-tray-icon-px.txt", "19"),
            ("topbar-primary-only.txt", "1"), ("topbar-own-monitor.txt", "1"), ("topbar-prtsc-region.txt", "2"), ("winrust-desktop-primary.txt", ""),
            ("bar-clock.txt", "\u{1}\u{c}\u{0}\u{1}"), ("topbar-no-kill.txt", "junk"),
        ];
        let pc = Pc::new("all", &user, &[("lang.txt", "de"), ("bar-size.txt", "2")]);
        run(&pc.1, NOW);
        let want = [
            ("show-search", "0"), ("show-restart", "0"), ("show-shutdown", "0"), ("never-combine", "1"), ("widget-cpu", "1"), ("island", "1"), ("island-thin", "1"),
            ("island-delay", "long"), ("group-click", "cycle"), ("mark", "none"), ("icon-gap", "12"), ("app-icon", "32"), ("tray-icon", "20"),
            ("all-bars", "off"), ("apps-on", "here"), ("win-d-primary", "1"), ("clock-seconds", "1"), ("clock-24h", "0"), ("lang", "de"), ("bar-size", "2"),
        ];
        for (n, v) in want {
            assert_eq!(pc.shared(&format!("{n}.txt")).as_deref(), Some(v), "{n}");
        }
        assert_eq!(pc.shared_count(), want.len(), "and nothing that was not changed");
        for (n, t) in user {
            assert_eq!(pc.user(n).as_deref(), Some(t), "WinRust's own {n} stays");
        }
    }

    #[test]
    fn settings_of_our_own_are_never_touched() {
        for ours in [&[("show-gear.txt", "1")][..], &[("accent.txt", "teal")]] {
            let pc = Pc::new("own", &[("topbar-no-search.txt", "1")], &[ours, &[("style.txt", "oxid")]].concat());
            run(&pc.1, NOW);
            assert_eq!((pc.shared_count(), pc.shared("style.txt").as_deref()), (2, Some("oxid")));
        }
        let pc = Pc::new("tabs", &[("topbar-no-search.txt", "1"), ("topbar-start-tabs.txt", "seen\n")], &[]);
        run(&pc.1, NOW);
        assert_eq!(pc.shared_count(), 0);
    }

    #[test]
    fn it_happens_at_the_first_start_only() {
        let pc = Pc::new("once", &[], &[]);
        run(&pc.1, NOW);
        assert_eq!(pc.shared_count(), 0, "no WinRust here");
        fs::write(pc.1.user.join("topbar-no-search.txt"), "1").unwrap();
        run(&pc.1, NOW);
        assert_eq!(pc.shared_count(), 0);
    }

    #[test]
    fn the_look_becomes_the_nearest_of_ours_and_what_it_was_is_kept() {
        // (WinRust's style, its "floating" switch) -> our style, mode and glass
        for (style, float, want, mode, glass) in [
            ("oxid", "0", "dock", None, true),
            ("dock", "1", "dock", None, false),
            ("win11-dark", "0", "classic", Some("dark"), false),
            ("win11-light", "1", "floating", Some("light"), false),
            ("terminal", "0", "classic", None, false),
        ] {
            let was = "liquid=1\ntint=40\n";
            let pc = Pc::new("look", &[], &[("style.txt", style), ("floating.txt", float), ("glass.txt", was)]);
            run(&pc.1, NOW);
            assert_eq!(st::Style::parse(&pc.shared("style.txt").unwrap()).name(), want, "{style}");
            assert_eq!(pc.shared("mode.txt").as_deref(), mode, "{style}");
            assert_eq!(pc.shared("glass.txt").as_deref(), Some(if glass { "1" } else { was }), "{style}");
            if glass {
                assert_eq!(pc.user(r"WinRust\before-import\glass.txt").as_deref(), Some(was));
                assert_eq!(pc.user(r"WinRust\before-import\style.txt").as_deref(), Some(style));
            }
        }
    }

    #[test]
    fn groups_of_pinned_apps_become_one_list() {
        let was = "C:\\a.lnk\n[Games]\n  C:\\b.lnk\n  shell:AppsFolder\\c\nC:\\[d].lnk";
        let pc = Pc::new("pins", &[("topbar-start.txt", was)], &[]);
        run(&pc.1, NOW);
        assert_eq!(pc.user("topbar-start.txt").as_deref(), Some("C:\\a.lnk\nC:\\b.lnk\nshell:AppsFolder\\c\nC:\\[d].lnk"));
        assert_eq!(pc.user(r"WinRust\before-import\topbar-start.txt").as_deref(), Some(was));
        assert_eq!(flat_pins("C:\\a.lnk\nC:\\b.lnk"), None, "a plain list is left alone");
    }

    #[test]
    fn reminders_come_over_and_the_past_ones_do_not_ring() {
        let text = "2026-12-25 11:59|Tea\n2026-12-25 12:00|Now\n2027-01-05 09:30:weekly|Call | Ann\nnonsense\n2027-01-05 25:00|No such hour\n";
        assert_eq!(
            reminders(text, NOW).unwrap(),
            "winrust-reminders 1\r\n\
             reminder id=1 at=2026-12-25T11:59 state=done snoozed=0 text=Tea\r\n\
             reminder id=2 at=2026-12-25T12:00 state=wait snoozed=0 text=Now\r\n\
             reminder id=3 at=2027-01-05T09:30 state=wait snoozed=0 text=Call | Ann\r\n"
        );
        assert_eq!(reminders("", NOW), None);
    }

    /// The names are written out here and in style.rs.
    #[test]
    fn every_file_named_here_is_one_the_settings_read() {
        let style = include_str!("style.rs");
        for n in OURS.iter().filter(|n| !matches!(**n, "app-colors.txt" | "dnd.txt")).chain(&["mode.txt", "style.txt", "tray-icon.txt"]) {
            assert!(style.contains(&format!("\"{n}\"")), "{n}");
        }
    }
}
