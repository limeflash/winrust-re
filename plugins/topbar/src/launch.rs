//! topbar: starting things: files, shortcuts and Store apps with the user's normal token, WinRust's own tools, Start and
//! search; keys sent to the system and windows asked to close (split out of main.rs; shares its items through `super::*`).
use super::*;

/// A Run-box command ("cmd", "%appdata%", "control") as a real path the shell can draw an icon for: environment
/// variables expanded, a bare name looked up on PATH like Win+R does. Anything else comes back as it was.
pub(crate) unsafe fn resolve_cmd(s: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::SearchPathW;
    let e = expand_env(s);
    if e.contains(['\\', '/', ':']) {
        return e;
    }
    let mut b = [0u16; 520];
    let n = SearchPathW(null(), wide(&e).as_ptr(), wide(".exe").as_ptr(), b.len() as u32, b.as_mut_ptr(), null_mut()) as usize;
    if n > 0 && n < b.len() { String::from_utf16_lossy(&b[..n]) } else { e }
}

/// "%windir%\explorer.exe" -> "C:\Windows\explorer.exe" (unknown variables stay as they are).
pub(crate) fn expand_env(s: &str) -> String {
    let parts: Vec<&str> = s.split('%').collect();
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        match std::env::var(p) {
            // odd pieces sit between two '%': a variable name
            Ok(v) if i % 2 == 1 && i + 1 < parts.len() => out.push_str(&v),
            _ if i % 2 == 1 && i + 1 < parts.len() => out.push_str(&format!("%{p}%")),
            _ if i % 2 == 1 => out.push_str(&format!("%{p}")), // a lone '%' with nothing to close it
            _ => out.push_str(p),
        }
    }
    out
}

/// Presses the keys in order, releases them in reverse (e.g. Win+A).
pub(crate) unsafe fn keys(vks: &[u16]) {
    let send = |vk: u16, up: bool| {
        let mut i: INPUT = zeroed();
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki.wVk = vk;
        i.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
        SendInput(1, &i, size_of::<INPUT>() as i32);
    };
    vks.iter().for_each(|&v| send(v, false));
    vks.iter().rev().for_each(|&v| send(v, true));
}

/// Hands a swallowed Win release back to the shell (see `run::kb_hook`): an unassigned key tap (so no Start opens), then
/// the Win key's own up, in one SendInput call: no real key lands in between, and a refusal cannot take only the tap and
/// leave Win held (#308). false = Windows took nothing or only a part (UIPI, the secure desktop).
pub(crate) unsafe fn win_release(vk: u16) -> bool {
    let key = |vk: u16, flags: KEYBD_EVENT_FLAGS| {
        let mut i: INPUT = zeroed();
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki.wVk = vk;
        i.Anonymous.ki.dwFlags = flags;
        i
    };
    let v = [key(0xE8, 0), key(0xE8, KEYEVENTF_KEYUP), key(vk, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY)];
    SendInput(v.len() as u32, v.as_ptr(), size_of::<INPUT>() as i32) == v.len() as u32
}

/// WM_CLOSE. A window of an elevated app ignores it from our normal-rights process (UIPI), so then
/// ask for admin once (UAC) and let an elevated taskkill send the close request.
pub(crate) unsafe fn close_window(w: HWND) {
    if PostMessageW(w, WM_CLOSE, 0, 0) == 0 {
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, &mut pid);
        ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide("taskkill.exe").as_ptr(), wide(&format!("/PID {pid}")).as_ptr(), null(), SW_HIDE);
    }
}

/// App id of the Store app a .lnk of a pin points into (its package folder), None for anything else.
unsafe fn msix_app_id(lnk: &str) -> Option<String> {
    let (family, _) = msix_family(&lnk_target(&wide(lnk)))?;
    let prefix = format!("{family}!").to_lowercase();
    apps::apps_folder().into_iter().map(|a| a.1).find(|id| id.to_lowercase().starts_with(&prefix))
}

/// The app id a pin of a Store app carries: a shortcut with no exe of its own (see `pin_aumid`) is started by that id.
pub(crate) unsafe fn store_pin_id(lnk: &str) -> Option<String> {
    if !lnk.to_lowercase().ends_with(".lnk") || !lnk_target(&wide(lnk)).is_empty() {
        return None;
    }
    Some(lnk_aumid(&wide(lnk))).filter(|id| !id.is_empty())
}

/// The app id of Windows' own Settings app (ImmersiveControlPanel), whatever its letter case.
fn is_windows_settings(aumid: &str) -> bool {
    aumid.to_lowercase().starts_with("windows.immersivecontrolpanel_")
}

/// Starts a Store app by its app id. false = it did not start (the caller falls back to explorer).
unsafe fn activate_app(aumid: &str) -> bool {
    use windows::Win32::UI::Shell::{ACTIVATEOPTIONS, ApplicationActivationManager, IApplicationActivationManager};
    CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_ALL)
        .and_then(|m| m.ActivateApplication(PCWSTR(wide(aumid).as_ptr()), PCWSTR::null(), ACTIVATEOPTIONS(0)))
        .is_ok()
}

/// Opens a file, shortcut, URI or program with the desktop user's normal token: the bar itself may run elevated (see the
/// launcher), and everything started from it must not inherit that.
pub(crate) unsafe fn open(path: &[u16]) {
    let n = path.iter().position(|&c| c == 0).unwrap_or(path.len());
    let p = String::from_utf16_lossy(&path[..n]);
    if p.to_lowercase().ends_with(".lnk") {
        bump(&p);
        // the pin of a Steam game is started by Steam, as its Start entry is: the game's own exe often fails outside it
        if let Some(id) = pins::steam_pin_game(&p) {
            return open(&wide(&winrust_common::steam::run_uri(id)));
        }
    }
    if p.to_lowercase().starts_with("ms-settings:") {
        return winrust_common::settings::open(&p); // needs Explorer as shell: it is started for the time Settings is open
    }
    // Store (MSIX) apps: by app id through the activation manager. A path into the protected package folder ("no app
    // associated") and shell:AppsFolder via explorer ("class not registered" when Explorer is not the shell) both fail.
    let aumid = if p.to_lowercase().starts_with(r"shell:appsfolder\") { Some(p[r"shell:appsfolder\".len()..].to_string()) } else { msix_app_id(&p).or_else(|| store_pin_id(&p)) };
    if let Some(id) = aumid {
        // Windows' Settings app does not start without Explorer as the shell: the same way as ms-settings: (WinRust
        // Settings when installed, else Explorer lent for the time Settings is open)
        if is_windows_settings(&id) {
            return winrust_common::settings::open("ms-settings:");
        }
        // The activation manager can take seconds to give up on an app that will not start, and the explorer fallback
        // shows its own error: never on the bar's thread (the bar froze until that dialog was closed).
        std::thread::spawn(move || {
            // SAFETY: COM is initialised for this thread alone and released before it ends.
            unsafe {
                let com = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).is_ok();
                if !activate_app(&id) {
                    let _ = Command::new("explorer.exe").arg(&p).spawn();
                }
                if com {
                    windows::Win32::System::Com::CoUninitialize();
                }
            }
        });
        return;
    }
    // A program is a path to Explorer, and Explorer is not the shell on a WinRust machine: `explorer.exe wt.exe` only
    // opens a folder window, so the Win+X "Terminal" item showed the file manager and a task manager never started.
    if winrust_common::launch::is_program(&p) {
        winrust_common::launch::program(&p);
        return;
    }
    // Everything else through explorer.exe: it hands paths, shortcuts, shell addresses and URIs to the shell with the
    // desktop user's normal token. ShellExecuteW from here would inherit this bar's admin rights, and an elevated app
    // cannot receive files dragged in from normal windows (UIPI), and PrtSc / Win+Shift+S (ms-screenclip:) do not work
    // when started elevated. With an argument and no explorer shell running, explorer.exe hands the target to its COM
    // host and does not become a shell or raise a taskbar.
    //
    // A web link goes to the default browser itself, with the user's token: by the command registered for the link's own
    // scheme, with its flags, as the shell would run it. When there is no such command (a Store browser, which is started
    // by its class and not by a command line) or it does not start, through explorer.exe like the rest.
    if let Some(scheme) = web_scheme(&p)
        && let Some((exe, args)) = handler_start(handler_command(scheme).as_deref(), &p)
        && winrust_common::proc::spawn_as_user(std::path::Path::new(&exe), &args).is_ok()
    {
        return;
    }
    use std::os::windows::process::CommandExt;
    if Command::new("explorer.exe").raw_arg(explorer_arg(&p)).spawn().is_err() {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&p).as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

/// The scheme of an address that is started by the command registered for its scheme: the web (`http`, `https`: the default
/// browser's own business) and Steam's (`steam`: its client starts the game, or Steam itself first). Each has its own handler.
fn web_scheme(p: &str) -> Option<&'static str> {
    let p = p.to_ascii_lowercase();
    if p.starts_with("https://") {
        Some("https")
    } else if p.starts_with("http://") {
        Some("http")
    } else if p.starts_with("steam://") {
        Some("steam")
    } else {
        None
    }
}

/// The command line registered for opening links of a scheme (`"C:\..\brave.exe" --single-argument %1`), as Windows reads
/// the association Settings shows. `None`: there is none, or the handler has no command line (it is started by its class).
pub(crate) fn handler_command(scheme: &str) -> Option<String> {
    use windows_sys::Win32::UI::Shell::AssocQueryStringW;
    const NOTRUNCATE: u32 = 0x20;
    const IS_PROTOCOL: u32 = 0x1000;
    const COMMAND: i32 = 1;
    let mut buf = [0u16; 2048];
    let mut n = buf.len() as u32;
    // SAFETY: the text goes into a local buffer of the size given.
    let rc = unsafe { AssocQueryStringW(NOTRUNCATE | IS_PROTOCOL, COMMAND, wide(scheme).as_ptr(), null(), buf.as_mut_ptr(), &mut n) };
    (rc == 0 && n > 1).then(|| String::from_utf16_lossy(&buf[..(n as usize - 1).min(buf.len())])).filter(|c| !c.trim().is_empty())
}

/// The program and the arguments that open `url` by a handler's registered command: the command taken apart as a command
/// line is (the program may stand unquoted with spaces in its path: it ends at `.exe`), and the link put where `%1` or `%L`
/// stands, or added at the end when the command names no place for it. The link goes in as it is and is not read again: a
/// `%20` in it stays what it is. Other placeholders (`%*`, `%2`..) have nothing to stand for and go. `None`: no command, or
/// no program in it: the caller goes another way.
fn handler_start(command: Option<&str>, url: &str) -> Option<(String, Vec<String>)> {
    let command = command?.trim();
    // the program: in quotes, or up to the end of the first `.exe` that a space or the end follows, or the first word
    let (exe, rest) = if let Some(quoted) = command.strip_prefix('"') {
        let (exe, rest) = quoted.split_once('"')?;
        (exe, rest)
    } else {
        let low = command.to_ascii_lowercase();
        let end = low.match_indices(".exe").map(|(i, _)| i + 4).find(|&e| low[e..].chars().next().is_none_or(char::is_whitespace)).or_else(|| command.find(char::is_whitespace)).unwrap_or(command.len());
        command.split_at(end)
    };
    if exe.trim().is_empty() || !exe.to_ascii_lowercase().ends_with(".exe") {
        return None; // a handler that is not a program (rundll32-less stubs, a bare class): not ours to guess at
    }
    // the arguments: parted at spaces outside quotes, the quotes taken off; then the placeholders
    let (mut args, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for ch in rest.chars() {
        match ch {
            '"' => (quoted, any) = (!quoted, true),
            c if c.is_whitespace() && !quoted => {
                if std::mem::take(&mut any) {
                    args.push(std::mem::take(&mut cur));
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        args.push(cur);
    }
    let mut placed = false;
    let mut out = Vec::with_capacity(args.len() + 1);
    for arg in args {
        let mut text = String::new();
        let mut chars = arg.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, chars.peek().copied()) {
                ('%', Some('1' | 'L' | 'l')) => {
                    chars.next();
                    text.push_str(url);
                    placed = true;
                }
                ('%', Some('%')) => {
                    chars.next();
                    text.push('%');
                }
                ('%', Some(d)) if d == '*' || d.is_ascii_digit() || matches!(d, 'D' | 'd' | 'V' | 'v' | 'W' | 'w' | 'S' | 's' | 'I' | 'i') => {
                    chars.next();
                }
                _ => text.push(c),
            }
        }
        if !text.is_empty() {
            out.push(text);
        }
    }
    if !placed {
        out.push(url.to_string());
    }
    Some((exe.trim().to_string(), out))
}

/// What is handed to explorer.exe as its one argument: always in double quotes. explorer.exe reads its command line by
/// rules of its own, where a comma and an equals sign part the arguments: `explorer.exe https://site/search?q=word` (which is
/// what the standard quoting gives for an argument without spaces) lost everything from the `=` on and opened Documents, and
/// so did a folder with a comma in its name. In quotes it is one target, whatever is in it. A quote cannot be in a path or in
/// an address that is written out properly (`%22`): one that is there is dropped, so nothing can end the quoting early.
fn explorer_arg(target: &str) -> String {
    format!("\"{}\"", target.replace('"', ""))
}

pub(crate) use winrust_common::from_wide as wstr_of;

/// The junk remover (purge, installed on request): lists what it would delete and asks for YES in its own elevated console.
pub(crate) fn purge_installed() -> bool {
    winrust_common::installed(r"purge\purge.exe").is_some()
}

pub(crate) unsafe fn open_purge() {
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        let exe = PathBuf::from(pf).join(r"purge\purge.exe");
        ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide(&exe.to_string_lossy()).as_ptr(), wide("--ask").as_ptr(), null(), SW_SHOWNORMAL);
    }
}

/// WinRust's terminal, once the installer has put it in Program Files: the menus offer it only then (`winrust_common::terminal`).
pub(crate) fn terminal_exe() -> Option<PathBuf> {
    winrust_common::terminal::exe()
}

/// WinRust Disk, or the copy still installed under its old name until the next update moves it (`winrust_common::disk`).
pub(crate) fn disk_exe() -> Option<PathBuf> {
    winrust_common::disk::exe_in(&PathBuf::from(std::env::var_os("ProgramFiles")?))
}

/// Opens the terminal, in `dir` when one is given. The bar may run elevated: the terminal gets the user's normal token, and
/// nothing is started rather than a terminal with the bar's admin rights.
pub(crate) fn open_terminal(dir: Option<&std::path::Path>) {
    let Some(exe) = terminal_exe() else { return };
    let args = winrust_common::terminal::args(&exe, dir);
    let _ = winrust_common::proc::spawn_as_user(&exe, &args);
}

/// Opens WinRust Disk with the user's normal token (it asks for admin rights itself when it needs them to read the drive).
pub(crate) fn open_disk() {
    if let Some(exe) = disk_exe() {
        let _ = winrust_common::proc::spawn_as_user(&exe, &[]);
    }
}

/// The user's desktop folder (the known folder: it may be redirected, to OneDrive for one).
pub(crate) fn desktop_dir() -> Option<PathBuf> {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath}};
    // SAFETY: the shell allocates the string; it is copied and freed here.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// Starts the disk cleaner (rs-du, installed next to the task manager) elevated: it reads the raw volume.
pub(crate) unsafe fn open_cleaner() {
    let Some(pf) = std::env::var_os("ProgramFiles") else { return };
    let exe = PathBuf::from(pf).join(r"rtaskmgr\rs-du.exe");
    if exe.is_file() {
        ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide(&exe.to_string_lossy()).as_ptr(), wide("C: --clean --ask").as_ptr(), null(), SW_SHOWNORMAL);
    }
}

pub(crate) unsafe extern "system" fn find_launcher(h: HWND, lp: LPARAM) -> i32 {
    let mut cls = [0u16; 32];
    let n = GetClassNameW(h, cls.as_mut_ptr(), 32).max(0) as usize;
    if String::from_utf16_lossy(&cls[..n]) == "rs_launcher" {
        *(lp as *mut HWND) = h;
        return 0;
    }
    1
}

/// The Start button and the Win key: opens the Start menu, or closes it when it is open.
pub(crate) unsafe fn start_toggle() {
    ui::panel::toggle(ui::panel::Id::Start, || {
        let a = anchor(0)?;
        apps::pinned_load(); // the search box (rs-launcher) can add to this list from another process
        thread::spawn(apps::load); // apps installed since the last open show up
        // the desktops stand in a row at the launcher's top; a single one that cannot get a neighbour is not worth the row
        let (desks, cur) = vdesk::desktops();
        let can_add = vdesk::can_add(desks.len());
        let list: Vec<ui::taskview::Desk> = if desks.len() < 2 && !can_add {
            Vec::new()
        } else {
            let mini = vdesk::miniatures_on(&desks, cur, a.origin, a.screen);
            wins::desk_tiles(&desks, cur, mini)
        };
        let room = ui::start_panel::StartPanel::bar_room(&a, SCALE.get());
        let panel = ui::start_panel::StartPanel::new(a.side, room, list, can_add, move |p| {
            // SAFETY: keys go to the system, which switches or makes the desktop.
            unsafe {
                match p {
                    ui::start_panel::DeskPick::Go(i) => vdesk::go(cur, i),
                    ui::start_panel::DeskPick::New => vdesk::add(),
                    ui::start_panel::DeskPick::Wallpaper(i) => {
                        if let Some(id) = desks_win::with(|m| m.desks.get(i).map(|d| d.id)) {
                            desks_wall::choose(id);
                        }
                    }
                    ui::start_panel::DeskPick::MainWallpaper(i) => {
                        if let Some(id) = desks_win::with(|m| m.desks.get(i).map(|d| d.id)) {
                            desks_wall::set(id, None);
                        }
                    }
                }
            }
        })
        .desk_walls(vdesk::own()); // the bar's own desktops take a picture each (a right click on a tile)
        Some((Box::new(panel), a))
    });
}

/// "Uninstall" of a Store app in the Start menu: the bar's own question, whose button removes it for this user (on a thread of
/// its own; the app list is read again when it is gone).
pub(crate) unsafe fn remove_confirm(name: String, family: String) {
    ui::panel::toggle(ui::panel::Id::Remove, || {
        let a = anchor(0)?;
        let start = move || {
            let (tx, rx) = std::sync::mpsc::channel();
            let family = family.clone();
            thread::spawn(move || {
                let done = uninstall::remove_store(&family);
                if done.is_ok() {
                    apps::load();
                }
                let _ = tx.send(done);
            });
            rx
        };
        Some((Box::new(ui::remove_popup::RemovePanel::new(&name, start)), a))
    });
}

/// "Uninstall" of a desktop app that has nothing to uninstall: the bar's own card says so, and offers to show the app's folder and, when
/// the Start menu lists it by a shortcut it may move, to take that shortcut off (to the Recycle Bin; the list is read again after).
pub(crate) unsafe fn remove_portable(name: &str, what: uninstall::Portable) {
    ui::panel::toggle(ui::panel::Id::Remove, || {
        let a = anchor(0)?;
        let exe = what.exe.clone();
        let open = move || winrust_common::reveal(&exe.to_string_lossy());
        let recycle = |p: &std::path::Path| {
            let done = uninstall::recycle_shortcut(p); // checked again here, on the worker, right before the operation
            if done.is_ok() {
                apps::load();
            }
            done
        };
        Some((Box::new(ui::remove_popup::RemovePanel::portable(name, &what.exe, what.shortcut, open, recycle)), a))
    });
}

/// The search button.
pub(crate) unsafe fn search_toggle() {
    ui::panel::toggle(ui::panel::Id::Search, || {
        let a = anchor(if i18n::style::SHOW_SEARCH.get() { SEARCH } else { 0 })?;
        let screen_h = a.screen.1 as f32 / SCALE.get();
        Some((Box::new(ui::search_panel::SearchPanel::new(screen_h)), a))
    });
}

/// Right click on Start, and Win+X: the power-user menu (Explorer's own is gone with the bar).
pub(crate) unsafe fn start_menu() {
    if let Some(a) = anchor(0) {
        menus::winx_menu(a);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn explorer_gets_its_target_whole_in_quotes() {
        use super::{explorer_arg, web_scheme};
        // what the search's web chip opens: the `=` must not part the argument
        assert_eq!(explorer_arg("https://www.bing.com/search?q=duet"), r#""https://www.bing.com/search?q=duet""#);
        assert_eq!(explorer_arg("claude://claude.ai/new?q=a%20b%26c"), r#""claude://claude.ai/new?q=a%20b%26c""#);
        assert_eq!(explorer_arg(r"C:\Users\A\Docs, old\a=b.txt"), r#""C:\Users\A\Docs, old\a=b.txt""#);
        assert_eq!(explorer_arg("ms-screenclip:"), r#""ms-screenclip:""#);
        // a quote in it cannot close the quoting and start another argument
        assert_eq!(explorer_arg(r#"https://x/?q=a" /select,C:\"#), r#""https://x/?q=a /select,C:\""#);
        assert_eq!((web_scheme("https://x"), web_scheme("HTTP://x"), web_scheme("claude://x"), web_scheme(r"C:\https://x")), (Some("https"), Some("http"), None, None));
    }

    #[test]
    fn a_game_address_reaches_steam_with_the_users_token() {
        use super::{explorer_arg, handler_start, web_scheme};
        let uri = winrust_common::steam::run_uri(730);
        assert_eq!(uri, "steam://rungameid/730");
        assert_eq!(web_scheme(&uri), Some("steam"), "the command Steam registered for its address starts it (as the user)");
        // Steam registers: "C:\Program Files (x86)\Steam\steam.exe" -- "%1"
        let cmd = r#""C:\Program Files (x86)\Steam\steam.exe" -- "%1""#;
        assert_eq!(handler_start(Some(cmd), &uri), Some((r"C:\Program Files (x86)\Steam\steam.exe".into(), vec!["--".into(), uri.clone()])));
        // no registered command (Steam not installed, or a handler without a command line): explorer.exe gets the address whole, in quotes
        assert_eq!(handler_start(None, &uri), None);
        assert_eq!(explorer_arg(&uri), r#""steam://rungameid/730""#);
        // and nothing of a game's address is taken for a program or a Store app
        assert!(!winrust_common::launch::is_program(&uri));
    }

    #[test]
    fn a_web_link_is_started_by_its_handlers_registered_command() {
        use super::handler_start;
        let url = "https://www.bing.com/search?q=rock%20%26%20roll&form=x";
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let start = |cmd: &str| handler_start(Some(cmd), url);
        // Brave, Chrome, Edge: a flag, then the link
        assert_eq!(start(r#""C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe" --single-argument %1"#), Some((r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe".into(), s(&["--single-argument", url]))));
        // Firefox: the link in quotes of its own
        assert_eq!(start(r#""C:\Program Files\Mozilla Firefox\firefox.exe" -osint -url "%1""#), Some((r"C:\Program Files\Mozilla Firefox\firefox.exe".into(), s(&["-osint", "-url", url]))));
        // no place named for the link: it goes last
        assert_eq!(start(r#""C:\Tools\open.exe" --new-window"#), Some((r"C:\Tools\open.exe".into(), s(&["--new-window", url]))));
        assert_eq!(start(r"C:\Tools\open.exe"), Some((r"C:\Tools\open.exe".into(), s(&[url]))));
        // the program unquoted, spaces in its path: it ends at its .exe
        assert_eq!(start(r"C:\Program Files\Some Browser\browser.exe -url %L"), Some((r"C:\Program Files\Some Browser\browser.exe".into(), s(&["-url", url]))));
        assert_eq!(start(r"C:\My.exe.d\Some Browser\b.EXE %1"), Some((r"C:\My.exe.d\Some Browser\b.EXE".into(), s(&[url]))));
        // the link is put in as it is: its own % and & are not read as anything, and it is one argument
        let (_, args) = start(r#""C:\b.exe" --a="%1" %* %2 100%%"#).unwrap();
        assert_eq!(args, s(&[&format!("--a={url}"), "100%"]));
        let odd = handler_start(Some(r#""C:\b.exe" %1"#), "https://x/?q=%1%L%2&a=%25").unwrap().1;
        assert_eq!(odd, s(&["https://x/?q=%1%L%2&a=%25"]), "no second expansion inside the link");
        // a handler started by its class has no command line (a Store browser): nothing to start here, the caller falls back
        assert_eq!(handler_start(None, url), None);
        assert_eq!(handler_start(Some("   "), url), None);
        assert_eq!(start(r#""C:\b.exe"#), None, "a quote that never closes");
        assert_eq!(start(r"rundll32 url.dll,FileProtocolHandler %1"), None, "not a program by its path: left to the shell's own way");
    }

    /// What this machine has registered for web links (reads only): `cargo test ... -- --ignored web_handlers_on_this_machine --nocapture`.
    #[test]
    #[ignore = "reads this machine's associations"]
    fn web_handlers_on_this_machine() {
        for scheme in ["http", "https"] {
            let command = super::handler_command(scheme);
            println!("{scheme}: {command:?}");
            println!("  starts: {:?}", super::handler_start(command.as_deref(), &format!("{scheme}://example.com/?q=a%20b&c=d")));
        }
        // a game's address: what would be run for it (nothing is started)
        let command = super::handler_command("steam");
        println!("steam: {command:?}");
        println!("  starts: {:?}", super::handler_start(command.as_deref(), &winrust_common::steam::run_uri(730)));
    }

    #[test]
    fn windows_settings_is_told_apart_from_other_store_apps() {
        assert!(super::is_windows_settings("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"));
        assert!(super::is_windows_settings("Windows.ImmersiveControlPanel_cw5n1h2txyewy!Microsoft.Windows.ImmersiveControlPanel"));
        assert!(!super::is_windows_settings("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
        assert!(!super::is_windows_settings(r"{6D809377-6AF0-444B-8957-A3773F02200E}\rust-settings\rust-settings.exe"));
    }

    #[test]
    fn expands_known_variables_only() {
        let windir = std::env::var("windir").unwrap();
        assert_eq!(super::expand_env(r"%windir%\explorer.exe"), format!(r"{windir}\explorer.exe"));
        assert_eq!(super::expand_env(r"%no_such_var_x%\a.exe"), r"%no_such_var_x%\a.exe");
        assert_eq!(super::expand_env("100% sure"), "100% sure");
    }
}
