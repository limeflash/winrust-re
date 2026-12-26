//! The user's own tabs of the Start launcher: groups of apps beside "All apps", with folders inside them, and the folders the
//! user made in "All apps" itself. This file is the model alone (what a tab holds, what a drop or a menu choice does to it, how it
//! is written down); `ui::start_panel` draws it.
//!
//! An app is named by what the Start menu opens for it (the path of its shortcut or exe, or `shell:AppsFolder\<id>`), the same
//! string the pins of `apps.rs` keep, so a tab survives a reload of the app list and an app that was uninstalled simply does not
//! show until it is back.
//!
//! Kept in `%APPDATA%\topbar-start-tabs.txt`, plain text, one line each, the fields divided by tabs:
//!
//! ```text
//! seen
//! first   1
//! all     folder:Utilities|C:\..\Calculator.lnk|C:\..\Clock.lnk
//! tab     Work    C:\..\Outlook.lnk       folder:Documents|C:\..\Word.lnk|C:\..\Excel.lnk
//! ```
//!
//! `seen`: the "Make it yours" card was dismissed. `first`: how many tabs stand before "All apps" in the row (no line: none); the
//! row's first one is shown when Start opens. `all`: the folders of "All apps" (its loose apps are the machine's list).
//! `tab`: a tab's name and what it holds, in order. `loose`: the apps the user took out of a folder of Windows' own Start menu
//! (those folders themselves are read from Windows each time and never written here). `order`: every app of "All apps" as the user
//! arranged them, once one was moved (`pin:` before those pinned to Start then; see [`Tabs::arranged`]). A line that starts with anything else is
//! skipped, so a later version can add its own.

use std::path::PathBuf;

/// The longest name of a tab or a folder, in characters (the design's `slice(0, 24)`).
pub const NAME_MAX: usize = 24;

const FILE: &str = "topbar-start-tabs.txt";
const FOLDER: &str = "folder:";
const PIN: &str = "pin:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub apps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    App(String),
    Folder(Folder),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub name: String,
    pub items: Vec<Item>,
}

/// Which list a folder lives in: "All apps" or the user's tab number `n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    All,
    Tab(usize),
}

/// What an app is dropped on inside a list: another app (the two become a folder) or the folder in slot `n` of that list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Onto<'a> {
    App(&'a str),
    Folder(usize),
}

#[derive(Default)]
pub struct Tabs {
    /// The folders of "All apps", in the order they were made. Only folders: an app outside them is wherever the app list has it.
    pub all: Vec<Item>,
    pub tabs: Vec<Tab>,
    /// How many of the tabs stand before "All apps" in the row (see [`Tabs::row`]).
    pub before: usize,
    /// The onboarding card was dismissed with "Got it".
    pub seen: bool,
    /// Apps that stand loose in "All apps" whatever folder of Windows' own Start menu they are in: the user took them out of it.
    pub loose: Vec<String>,
    /// Every app of "All apps" in the user's order, and whether it was pinned to Start then; empty until one is moved.
    order: Vec<(String, bool)>,
    /// Where every change is written; `None` keeps the tabs in memory only (the demo data, the tests).
    file: Option<PathBuf>,
}

/// Two names of the same app: paths differ in case between the app list and what was written down.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// A name as it is kept: no control characters and no `|` (they divide the fields of the file), trimmed, at most [`NAME_MAX`] long.
fn clean(name: &str) -> String {
    let flat: String = name.chars().map(|c| if c.is_control() || c == '|' { ' ' } else { c }).collect();
    flat.trim().chars().take(NAME_MAX).collect::<String>().trim_end().to_string()
}

/// A list without the app, wherever it was (loose or in a folder); a folder left empty goes with it.
fn strip(items: &mut Vec<Item>, app: &str) {
    for it in items.iter_mut() {
        if let Item::Folder(f) = it {
            f.apps.retain(|a| !same(a, app));
        }
    }
    items.retain(|it| match it {
        Item::App(a) => !same(a, app),
        Item::Folder(f) => !f.apps.is_empty(),
    });
}

fn holds(items: &[Item], app: &str) -> bool {
    items.iter().any(|it| match it {
        Item::App(a) => same(a, app),
        Item::Folder(f) => f.apps.iter().any(|a| same(a, app)),
    })
}

impl Tabs {
    /// Tabs that live in memory only.
    #[must_use]
    pub fn memory() -> Self {
        Self::default()
    }

    /// The user's tabs, as they were left.
    #[must_use]
    pub fn load() -> Self {
        Self::at(crate::appdata_file(FILE))
    }

    /// The tabs kept in `file` (none yet when it is not there); every change is written back to it.
    #[must_use]
    pub fn at(file: PathBuf) -> Self {
        let mut t = Self::parse(&std::fs::read_to_string(&file).unwrap_or_default());
        t.file = Some(file);
        t
    }

    #[must_use]
    pub fn parse(text: &str) -> Self {
        let item = |s: &str| match s.strip_prefix(FOLDER) {
            Some(rest) => {
                let mut parts = rest.split('|');
                let name = clean(parts.next().unwrap_or_default());
                let apps: Vec<String> = parts.filter(|a| !a.is_empty()).map(str::to_string).collect();
                (!apps.is_empty()).then_some(Item::Folder(Folder { name, apps }))
            }
            None => (!s.is_empty()).then(|| Item::App(s.to_string())),
        };
        let mut t = Self::default();
        for line in text.lines() {
            let mut fields = line.split('\t');
            match fields.next() {
                Some("seen") => t.seen = true,
                Some("first") => t.before = fields.next().and_then(|n| n.trim().parse().ok()).unwrap_or(0),
                Some("loose") => t.loose.extend(fields.filter(|a| !a.is_empty()).map(str::to_string)),
                Some("order") => t.order.extend(fields.filter(|a| !a.is_empty()).map(|a| a.strip_prefix(PIN).map_or((a.to_string(), false), |a| (a.to_string(), true)))),
                Some("all") => t.all.extend(fields.filter_map(item).filter(|i| matches!(i, Item::Folder(_)))),
                Some("tab") => {
                    let name = clean(fields.next().unwrap_or_default());
                    if !name.is_empty() {
                        t.tabs.push(Tab { name, items: fields.filter_map(item).collect() });
                    }
                }
                _ => {}
            }
        }
        t.before = t.before.min(t.tabs.len());
        t
    }

    /// The file's text for these tabs.
    #[must_use]
    pub fn text(&self) -> String {
        let item = |it: &Item| match it {
            Item::App(a) => a.clone(),
            Item::Folder(f) => format!("{FOLDER}{}|{}", f.name, f.apps.join("|")),
        };
        let mut out = String::new();
        if self.seen {
            out.push_str("seen\n");
        }
        if self.before > 0 {
            out.push_str(&format!("first\t{}\n", self.before));
        }
        if !self.all.is_empty() {
            out.push_str("all");
            self.all.iter().for_each(|it| out.push_str(&format!("\t{}", item(it))));
            out.push('\n');
        }
        if !self.loose.is_empty() {
            out.push_str(&format!("loose\t{}\n", self.loose.join("\t")));
        }
        if !self.order.is_empty() {
            out.push_str("order");
            self.order.iter().for_each(|(a, pin)| out.push_str(&format!("\t{}{a}", if *pin { PIN } else { "" })));
            out.push('\n');
        }
        for t in &self.tabs {
            out.push_str(&format!("tab\t{}", t.name));
            t.items.iter().for_each(|it| out.push_str(&format!("\t{}", item(it))));
            out.push('\n');
        }
        out
    }

    /// Writes the tabs down after a change. A write that fails is not reported: the tabs stay as they are until the bar closes.
    fn changed(&self) {
        if let Some(f) = &self.file {
            let _ = std::fs::write(f, self.text());
        }
    }

    // ---- the onboarding card ----

    /// "Got it": the card is not shown again.
    pub fn set_seen(&mut self) {
        if !self.seen {
            self.seen = true;
            self.changed();
        }
    }

    // ---- tabs ----

    /// A new tab at the end, and its number; `None` for a name that is empty once cleaned.
    pub fn add_tab(&mut self, name: &str) -> Option<usize> {
        let name = clean(name);
        if name.is_empty() {
            return None;
        }
        self.tabs.push(Tab { name, items: Vec::new() });
        self.changed();
        Some(self.tabs.len() - 1)
    }

    /// Renames a tab; an empty name leaves it as it was (false).
    pub fn rename_tab(&mut self, i: usize, name: &str) -> bool {
        let name = clean(name);
        let Some(t) = self.tabs.get_mut(i).filter(|_| !name.is_empty()) else { return false };
        t.name = name;
        self.changed();
        true
    }

    /// The row as it stands: the tabs by their numbers, and `None` for "All apps" among them.
    #[must_use]
    pub fn row(&self) -> Vec<Option<usize>> {
        let mut row: Vec<Option<usize>> = (0..self.tabs.len()).map(Some).collect();
        row.insert(self.before.min(row.len()), None);
        row
    }

    /// What stands in place `from` of the row ("All apps" too) goes to place `to`, and the ones between move up. The new number of
    /// every tab by its old one; `None` when nothing moved.
    pub fn move_in_row(&mut self, from: usize, to: usize) -> Option<Vec<usize>> {
        let mut row = self.row();
        if from == to || from >= row.len() || to >= row.len() {
            return None;
        }
        let it = row.remove(from);
        row.insert(to, it);
        self.before = row.iter().position(Option::is_none)?;
        let order: Vec<usize> = row.into_iter().flatten().collect();
        let mut new = vec![0; order.len()];
        order.iter().enumerate().for_each(|(now, &old)| new[old] = now);
        self.tabs = order.iter().map(|&old| self.tabs[old].clone()).collect();
        self.changed();
        Some(new)
    }

    /// Deletes a tab and hands it back, for the toast's Undo.
    pub fn delete_tab(&mut self, i: usize) -> Option<Tab> {
        if i >= self.tabs.len() {
            return None;
        }
        let gone = self.tabs.remove(i);
        self.before -= usize::from(i < self.before);
        self.changed();
        Some(gone)
    }

    /// Undo of [`Tabs::delete_tab`]: the tab back in place `at` of the row (at the end when the row has got shorter since). Its number.
    pub fn restore_tab(&mut self, at: usize, tab: Tab) -> usize {
        let first = at <= self.before; // it stands before "All apps"
        let at = if first { at } else { (at - 1).min(self.tabs.len()) };
        self.before += usize::from(first);
        self.tabs.insert(at, tab);
        self.changed();
        at
    }

    /// The tab shows the app, loose or in one of its folders.
    #[must_use]
    pub fn has(&self, i: usize, app: &str) -> bool {
        self.tabs.get(i).is_some_and(|t| holds(&t.items, app))
    }

    /// How many apps a tab holds, those in its folders too.
    #[must_use]
    pub fn count(&self, i: usize) -> usize {
        self.tabs.get(i).map_or(0, |t| t.items.iter().map(|it| if let Item::Folder(f) = it { f.apps.len() } else { 1 }).sum())
    }

    /// Adds an app at the end of a tab (a drop on its chip, a tick in the picker). False when it is there already.
    pub fn add_app(&mut self, i: usize, app: &str) -> bool {
        let Some(t) = self.tabs.get_mut(i).filter(|t| !holds(&t.items, app)) else { return false };
        t.items.push(Item::App(app.to_string()));
        self.changed();
        true
    }

    /// Takes an app out of a tab, wherever in it it was.
    pub fn remove_app(&mut self, i: usize, app: &str) {
        if let Some(t) = self.tabs.get_mut(i) {
            strip(&mut t.items, app);
            self.changed();
        }
    }

    /// The picker's tick and the menu's "Show in tabs": in if it was out, out if it was in. True = it is in now.
    pub fn toggle_app(&mut self, i: usize, app: &str) -> bool {
        if self.has(i, app) {
            self.remove_app(i, app);
            false
        } else {
            self.add_app(i, app)
        }
    }

    // ---- the order of "All apps" ----

    /// The places in `apps` (the machine's order: each app and whether it is pinned to Start) in the user's order. An app that has
    /// come since, or was pinned or unpinned since, stands after the one it follows in the machine's order.
    #[must_use]
    pub fn arranged(&self, apps: &[(String, bool)]) -> Vec<usize> {
        if self.order.is_empty() {
            return (0..apps.len()).collect();
        }
        let at: std::collections::HashMap<(String, bool), usize> = self.order.iter().enumerate().map(|(i, (a, pin))| ((a.to_lowercase(), *pin), i)).collect();
        let place = |i: usize| at.get(&(apps[i].0.to_lowercase(), apps[i].1)).copied();
        let mut out: Vec<usize> = (0..apps.len()).filter(|&i| place(i).is_some()).collect();
        out.sort_by_key(|&i| place(i));
        for i in (0..apps.len()).filter(|&i| place(i).is_none()) {
            let to = i.checked_sub(1).and_then(|before| out.iter().position(|&x| x == before)).map_or(0, |p| p + 1);
            out.insert(to, i);
        }
        out
    }

    /// The user moved an app of "All apps": all of them as they stand now.
    pub fn set_order(&mut self, order: Vec<(String, bool)>) {
        self.order = order;
        self.changed();
    }

    // ---- the folders of Windows' own Start menu ----

    /// The apps leave the folder Windows has them in, for good: they stand loose in "All apps".
    pub fn loosen(&mut self, apps: &[String]) {
        let n = self.loose.len();
        for a in apps {
            if !self.is_loose(a) {
                self.loose.push(a.clone());
            }
        }
        if self.loose.len() > n {
            self.changed();
        }
    }

    #[must_use]
    pub fn is_loose(&self, app: &str) -> bool {
        self.loose.iter().any(|a| same(a, app))
    }

    /// A folder of Windows becomes the user's own, with the apps it shows now: its slot among the folders of "All apps". (A name or
    /// an app given to a folder of Windows does this; Windows' own folder stays as it is.)
    pub fn adopt(&mut self, name: &str, apps: Vec<String>) -> usize {
        apps.iter().for_each(|a| strip(&mut self.all, a));
        self.all.push(Item::Folder(Folder { name: clean(name), apps }));
        self.changed();
        self.all.len() - 1
    }

    // ---- folders ----

    fn list_mut(&mut self, p: Place) -> Option<&mut Vec<Item>> {
        match p {
            Place::All => Some(&mut self.all),
            Place::Tab(i) => self.tabs.get_mut(i).map(|t| &mut t.items),
        }
    }

    /// The folder in slot `slot` of a list.
    #[cfg(test)]
    fn folder(&self, p: Place, slot: usize) -> Option<&Folder> {
        let list = match p {
            Place::All => &self.all,
            Place::Tab(i) => &self.tabs.get(i)?.items,
        };
        match list.get(slot)? {
            Item::Folder(f) => Some(f),
            Item::App(_) => None,
        }
    }

    /// An app dropped on another app or on a folder of the same list (also the menu's "Move to folder"). On an app: the two
    /// become a folder called `new_name` where the app it was dropped on stood. On a folder: the app joins it. The slot of the
    /// folder, `None` when nothing changed (dropped on itself, a slot that is no folder).
    pub fn merge(&mut self, p: Place, onto: Onto<'_>, app: &str, new_name: &str) -> Option<usize> {
        let implicit = p == Place::All;
        let items = self.list_mut(p)?;
        let slot = match onto {
            Onto::App(target) => {
                if same(target, app) {
                    return None;
                }
                strip(items, app);
                let made = Item::Folder(Folder { name: clean(new_name), apps: vec![target.to_string(), app.to_string()] });
                if implicit {
                    // the loose apps of "All apps" are not in the list: the folder is simply one more
                    strip(items, target);
                    items.push(made);
                    items.len() - 1
                } else {
                    let i = items.iter().position(|it| matches!(it, Item::App(a) if same(a, target)))?;
                    items[i] = made;
                    i
                }
            }
            Onto::Folder(slot) => {
                let Some(Item::Folder(f)) = items.get(slot) else { return None };
                if f.apps.iter().any(|a| same(a, app)) {
                    return None;
                }
                // The app leaves where it was (its loose place, or another folder, which goes when this was its last app) and
                // joins the folder; what went from before the folder moves the folder's slot up.
                let mut before = 0;
                let mut kept = Vec::with_capacity(items.len());
                for (k, mut it) in std::mem::take(items).into_iter().enumerate() {
                    let keep = match &mut it {
                        Item::Folder(f) if k == slot => {
                            f.apps.push(app.to_string());
                            true
                        }
                        Item::Folder(f) => {
                            f.apps.retain(|a| !same(a, app));
                            !f.apps.is_empty()
                        }
                        Item::App(a) => !same(a, app),
                    };
                    if keep {
                        kept.push(it);
                    } else if k < slot {
                        before += 1;
                    }
                }
                *items = kept;
                slot - before
            }
        };
        self.changed();
        Some(slot)
    }

    /// The menu's "New folder with this app": a folder of one, where the app stood (at the end when it was in another folder).
    pub fn new_folder_with(&mut self, p: Place, app: &str, new_name: &str) -> Option<usize> {
        let implicit = p == Place::All;
        let items = self.list_mut(p)?;
        let made = Item::Folder(Folder { name: clean(new_name), apps: vec![app.to_string()] });
        let slot = match items.iter().position(|it| matches!(it, Item::App(a) if same(a, app))) {
            Some(i) if !implicit => {
                items[i] = made;
                i
            }
            _ => {
                strip(items, app);
                items.push(made);
                items.len() - 1
            }
        };
        self.changed();
        Some(slot)
    }

    /// Takes an app out of a folder: it stands loose after the folder again, and a folder left empty goes. True when the folder
    /// is still there.
    pub fn remove_from_folder(&mut self, p: Place, slot: usize, app: &str) -> bool {
        let implicit = p == Place::All;
        let Some(items) = self.list_mut(p) else { return false };
        let Some(Item::Folder(f)) = items.get_mut(slot) else { return false };
        f.apps.retain(|a| !same(a, app));
        let left = !f.apps.is_empty();
        if !left {
            items.remove(slot);
        }
        if !implicit {
            items.insert(slot + usize::from(left), Item::App(app.to_string()));
        }
        self.changed();
        left
    }

    /// The slot of an app that stands loose in tab `i`.
    #[must_use]
    pub fn slot_of(&self, i: usize, app: &str) -> Option<usize> {
        self.tabs.get(i)?.items.iter().position(|it| matches!(it, Item::App(a) if same(a, app)))
    }

    /// A loose app of tab `i` goes before what stands in slot `to` (one past the last: to the end).
    pub fn move_in_tab(&mut self, i: usize, app: &str, to: usize) -> bool {
        let Some(from) = self.slot_of(i, app) else { return false };
        let items = &mut self.tabs[i].items;
        if to > items.len() || to == from || to == from + 1 {
            return false;
        }
        let it = items.remove(from);
        items.insert(if to > from { to - 1 } else { to }, it);
        self.changed();
        true
    }

    /// An app of a folder dropped on the place of another app of it: it takes that place, and the apps between the two move one
    /// place towards where it was. (By their names: the folder may hold apps that are not installed now, and they are not shown.)
    pub fn move_in_folder(&mut self, p: Place, slot: usize, app: &str, onto: &str) -> bool {
        let Some(Item::Folder(f)) = self.list_mut(p).and_then(|l| l.get_mut(slot)) else { return false };
        let at = |id: &str| f.apps.iter().position(|a| same(a, id));
        let (Some(from), Some(to)) = (at(app), at(onto)) else { return false };
        if from == to {
            return false;
        }
        let it = f.apps.remove(from);
        f.apps.insert(to, it);
        self.changed();
        true
    }

    /// "Unpack folder": its apps stand loose where the folder stood.
    pub fn unpack(&mut self, p: Place, slot: usize) {
        let implicit = p == Place::All;
        let Some(items) = self.list_mut(p) else { return };
        if !matches!(items.get(slot), Some(Item::Folder(_))) {
            return;
        }
        let Item::Folder(f) = items.remove(slot) else { return };
        if !implicit {
            for (k, a) in f.apps.into_iter().enumerate() {
                if !holds(items, &a) {
                    items.insert((slot + k).min(items.len()), Item::App(a));
                }
            }
        }
        self.changed();
    }

    /// Renames a folder; an empty name becomes `fallback` (the design's "Folder").
    pub fn rename_folder(&mut self, p: Place, slot: usize, name: &str, fallback: &str) {
        let name = Some(clean(name)).filter(|n| !n.is_empty()).unwrap_or_else(|| clean(fallback));
        if let Some(Item::Folder(f)) = self.list_mut(p).and_then(|l| l.get_mut(slot)) {
            f.name = name;
            self.changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(s: &str) -> Item {
        Item::App(s.into())
    }

    fn folder(name: &str, apps: &[&str]) -> Item {
        Item::Folder(Folder { name: name.into(), apps: apps.iter().map(|a| (*a).to_string()).collect() })
    }

    fn sample() -> Tabs {
        let mut t = Tabs::memory();
        t.tabs.push(Tab { name: "Work".into(), items: vec![app("mail"), folder("Docs", &["word", "excel"]), app("notes")] });
        t.tabs.push(Tab { name: "Games".into(), items: Vec::new() });
        t
    }

    #[test]
    fn tabs_are_written_down_and_read_back_as_they_were() {
        let mut t = sample();
        t.all.push(folder("Utilities", &[r"C:\a b\calc.lnk", r"shell:AppsFolder\Microsoft.WindowsAlarms_8wekyb3d8bbwe!App"]));
        t.seen = true;
        let text = t.text();
        assert_eq!(text.lines().next(), Some("seen"));
        let back = Tabs::parse(&text);
        assert_eq!((back.seen, &back.all, &back.tabs), (true, &t.all, &t.tabs));
        // a file from a later version, a broken line, an empty folder and a nameless tab do no harm
        let odd = Tabs::parse("future\tx\n\ntab\t\tapp\ntab\tA\tfolder:Empty\tone\nall\tloose\tfolder:F|x\n");
        assert!(!odd.seen);
        assert_eq!(odd.tabs, vec![Tab { name: "A".into(), items: vec![app("one")] }]);
        assert_eq!(odd.all, vec![folder("F", &["x"])], "All apps keeps folders only");
    }

    #[test]
    fn an_app_taken_out_of_a_windows_folder_is_remembered_and_the_folder_is_never_written() {
        let file = std::env::temp_dir().join(format!("topbar-tabs-loose-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut t = Tabs::at(file.clone());
        t.loosen(&[r"C:\Programs\Git\Git Bash.lnk".into(), r"C:\Programs\Git\Git GUI.lnk".into()]);
        t.loosen(&[r"c:\programs\git\git bash.lnk".into()]); // the same app in another case
        let back = Tabs::at(file.clone());
        assert_eq!(back.loose.len(), 2);
        assert!(back.is_loose(r"C:\PROGRAMS\Git\Git GUI.lnk") && !back.is_loose("mail"));
        assert_eq!((back.all.len(), std::fs::read_to_string(&file).unwrap().contains("folder:")), (0, false));
        // one that got a name of the user's is the user's folder like any other
        let mut back = back;
        assert_eq!(back.adopt("Tools", vec!["events".into(), "services".into()]), 0);
        assert_eq!(Tabs::at(file.clone()).all, vec![folder("Tools", &["events", "services"])]);
        assert_eq!(back.adopt("Admin", vec!["services".into()]), 1, "an app is in one folder of All apps");
        assert_eq!(back.all, vec![folder("Tools", &["events"]), folder("Admin", &["services"])]);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_game_is_kept_by_its_address_in_a_tab_a_folder_and_after_a_restart() {
        let (cs, aoe) = ("steam://rungameid/730", "steam://rungameid/1466860");
        let file = std::env::temp_dir().join(format!("topbar-tabs-games-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut t = Tabs::at(file.clone());
        let games = t.add_tab("Games").unwrap();
        assert!(t.add_app(games, cs) && t.add_app(games, "mail"));
        assert_eq!(t.new_folder_with(Place::All, aoe, "Strategy"), Some(0));
        assert!(t.has(games, cs) && t.has(games, &cs.to_uppercase()), "the address is the same app in any case");
        // the file has the plain address in it, and a restart reads it back as it was
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("tab\tGames\tsteam://rungameid/730\tmail") && text.contains("folder:Strategy|steam://rungameid/1466860"), "{text}");
        let back = Tabs::at(file.clone());
        assert_eq!((&back.all, &back.tabs), (&t.all, &t.tabs));
        assert!(back.has(games, cs));
        assert_eq!(back.all, vec![folder("Strategy", &[aoe])]);
        // taking it out of its folder
        let mut back = back;
        back.remove_from_folder(Place::All, 0, aoe);
        assert!(back.all.is_empty() && Tabs::at(file.clone()).all.is_empty());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn every_change_is_kept_in_the_file() {
        let file = std::env::temp_dir().join(format!("topbar-tabs-test-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut t = Tabs::at(file.clone());
        assert!(t.tabs.is_empty() && !t.seen, "no file yet: no tabs, the card not dismissed");
        let work = t.add_tab("  Work  ").unwrap();
        assert!(t.add_app(work, "mail") && t.add_app(work, "notes"));
        t.set_seen();
        let again = Tabs::at(file.clone());
        assert!(again.seen, "Got it is remembered");
        assert_eq!(again.tabs, vec![Tab { name: "Work".into(), items: vec![app("mail"), app("notes")] }]);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_tab_is_made_renamed_moved_and_deleted() {
        let mut t = sample();
        assert_eq!(t.add_tab("   "), None, "a tab needs a name");
        assert_eq!(t.add_tab("A name that is far too long for a chip"), Some(2));
        assert_eq!(t.tabs[2].name.chars().count(), NAME_MAX);
        assert!(t.rename_tab(2, "Study\tnow") && t.tabs[2].name == "Study now", "what divides the file's fields is not kept in a name");
        assert!(!t.rename_tab(2, "") && t.tabs[2].name == "Study now");
        assert_eq!(t.row(), [None, Some(0), Some(1), Some(2)]);
        assert_eq!(t.move_in_row(3, 2), Some(vec![0, 2, 1]));
        assert_eq!(t.tabs.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Work", "Study now", "Games"]);
        assert!(t.move_in_row(3, 4).is_none() && t.move_in_row(1, 1).is_none());
        let gone = t.delete_tab(0).unwrap();
        assert_eq!((gone.name.as_str(), t.tabs.len()), ("Work", 2));
        assert_eq!((t.restore_tab(1, gone), t.before), (0, 0), "Undo puts it back where it was");
        assert_eq!(t.tabs[0].items.len(), 3);
        assert!(t.delete_tab(9).is_none());
    }

    #[test]
    fn a_tab_may_stand_before_all_apps_and_stays_there() {
        let mut t = sample();
        t.add_tab("Third");
        let names = |t: &Tabs| t.row().into_iter().map(|i| i.map_or("*", |i| t.tabs[i].name.as_str()).to_string()).collect::<Vec<_>>();
        assert_eq!(names(&t), ["*", "Work", "Games", "Third"]);
        assert!(!t.text().contains("first"), "a row nobody touched is written as it always was");
        assert_eq!(t.move_in_row(3, 0), Some(vec![1, 2, 0]));
        assert_eq!(names(&t), ["Third", "*", "Work", "Games"]);
        assert_eq!(names(&Tabs::parse(&t.text())), names(&t), "and after a restart");
        // "All apps" itself moves as well
        assert_eq!(t.move_in_row(1, 2), Some(vec![0, 1, 2]));
        assert_eq!(names(&t), ["Third", "Work", "*", "Games"]);
        // deleted and brought back, on either side of it
        for (at, i) in [(1, 1), (3, 2)] {
            let was = names(&t);
            let gone = t.delete_tab(i).unwrap();
            assert_eq!(names(&t).len(), 3);
            assert_eq!(t.restore_tab(at, gone), i);
            assert_eq!(names(&t), was);
        }
        // a file that says more than there are tabs
        assert_eq!(names(&Tabs::parse("first\t9\ntab\tA\n")), ["A", "*"]);
        assert_eq!(names(&Tabs::parse("first\tx\ntab\tA\n")), ["*", "A"]);
    }

    #[test]
    fn apps_join_and_leave_a_tab_once() {
        let mut t = sample();
        assert!(t.add_app(1, "chess"));
        assert!(!t.add_app(1, "CHESS"), "the same app under another case of its path is not added twice");
        assert!(t.has(0, "word") && !t.add_app(0, "word"), "an app in a folder of the tab is in the tab");
        assert_eq!(t.count(0), 4);
        assert!(!t.toggle_app(0, "excel") && t.toggle_app(0, "excel"));
        assert_eq!(t.tabs[0].items, vec![app("mail"), folder("Docs", &["word"]), app("notes"), app("excel")]);
        t.remove_app(0, "word");
        assert_eq!(t.tabs[0].items, vec![app("mail"), app("notes"), app("excel")], "a folder left empty goes");
        assert!(!t.add_app(7, "x"), "no such tab");
    }

    #[test]
    fn an_app_dropped_on_an_app_makes_a_folder_and_on_a_folder_joins_it() {
        let mut t = sample();
        // notes on mail: a folder where mail stood
        assert_eq!(t.merge(Place::Tab(0), Onto::App("mail"), "notes", "New folder"), Some(0));
        assert_eq!(t.tabs[0].items, vec![folder("New folder", &["mail", "notes"]), folder("Docs", &["word", "excel"])]);
        assert_eq!(t.merge(Place::Tab(0), Onto::App("x"), "x", "New folder"), None, "an app is not dropped on itself");
        // word out of Docs into the new folder; excel after it: Docs is empty and goes, the slot is still the folder's
        assert_eq!(t.merge(Place::Tab(0), Onto::Folder(0), "word", ""), Some(0));
        assert_eq!(t.merge(Place::Tab(0), Onto::Folder(0), "excel", ""), Some(0));
        assert_eq!(t.tabs[0].items, vec![folder("New folder", &["mail", "notes", "word", "excel"])]);
        assert_eq!(t.merge(Place::Tab(0), Onto::Folder(0), "word", ""), None, "it is there already");
        // a folder that stands after one that empties moves up a slot
        let mut t = sample();
        t.tabs[0].items = vec![folder("A", &["a"]), folder("B", &["b"])];
        assert_eq!(t.merge(Place::Tab(0), Onto::Folder(1), "a", ""), Some(0));
        assert_eq!(t.tabs[0].items, vec![folder("B", &["b", "a"])]);
    }

    #[test]
    fn all_apps_keeps_only_its_folders() {
        let mut t = Tabs::memory();
        assert_eq!(t.merge(Place::All, Onto::App("calc"), "clock", "New folder"), Some(0));
        assert_eq!(t.new_folder_with(Place::All, "paint", "New folder"), Some(1));
        assert_eq!(t.merge(Place::All, Onto::Folder(0), "paint", ""), Some(0), "paint's own folder is empty and goes");
        assert_eq!(t.all, vec![folder("New folder", &["calc", "clock", "paint"])]);
        assert!(t.remove_from_folder(Place::All, 0, "clock"));
        assert_eq!(t.all, vec![folder("New folder", &["calc", "paint"])], "the app is loose again: the app list has it");
        t.unpack(Place::All, 0);
        assert!(t.all.is_empty());
    }

    #[test]
    fn an_app_takes_the_place_of_another_in_its_folder() {
        let mut t = Tabs::memory();
        t.all = vec![folder("F", &["a", "b", "c", "d"])];
        assert!(t.move_in_folder(Place::All, 0, "A", "c"), "forward: it stands where c stood");
        assert_eq!(t.all, vec![folder("F", &["b", "c", "a", "d"])]);
        assert!(t.move_in_folder(Place::All, 0, "d", "b"), "and back to the first place");
        assert_eq!(t.all, vec![folder("F", &["d", "b", "c", "a"])]);
        assert!(!t.move_in_folder(Place::All, 0, "b", "b") && !t.move_in_folder(Place::All, 0, "x", "b") && !t.move_in_folder(Place::All, 3, "a", "b"));
        assert_eq!(t.all, vec![folder("F", &["d", "b", "c", "a"])]);
    }

    #[test]
    fn a_folder_is_renamed_emptied_and_unpacked() {
        let mut t = sample();
        t.rename_folder(Place::Tab(0), 1, "  Papers ", "Folder");
        t.rename_folder(Place::Tab(0), 0, "x", "Folder"); // slot 0 is an app: nothing to rename
        assert_eq!(t.folder(Place::Tab(0), 1).map(|f| f.name.as_str()), Some("Papers"));
        t.rename_folder(Place::Tab(0), 1, "", "Folder");
        assert_eq!(t.folder(Place::Tab(0), 1).map(|f| f.name.as_str()), Some("Folder"));
        assert!(t.remove_from_folder(Place::Tab(0), 1, "word"));
        assert_eq!(t.tabs[0].items, vec![app("mail"), folder("Folder", &["excel"]), app("word"), app("notes")]);
        assert!(!t.remove_from_folder(Place::Tab(0), 1, "excel"), "the last app takes the folder with it");
        assert_eq!(t.tabs[0].items, vec![app("mail"), app("excel"), app("word"), app("notes")]);
        assert_eq!(t.new_folder_with(Place::Tab(0), "word", "New folder"), Some(2));
        assert_eq!(t.merge(Place::Tab(0), Onto::Folder(2), "mail", ""), Some(1));
        t.unpack(Place::Tab(0), 1);
        assert_eq!(t.tabs[0].items, vec![app("excel"), app("word"), app("mail"), app("notes")]);
    }

    #[test]
    fn the_order_of_all_apps_survives_the_file_and_takes_in_what_is_new() {
        let list = |s: &str| s.split(' ').map(|a| a.strip_prefix('*').map_or((a.to_string(), false), |a| (a.to_string(), true))).collect::<Vec<_>>();
        let shown = |t: &Tabs, s: &str| { let l = list(s); t.arranged(&l).into_iter().map(|i| l[i].0.clone()).collect::<Vec<_>>().join(" ") };
        let mut t = Tabs::memory();
        assert_eq!(shown(&t, "*p a b c"), "p a b c", "the machine's order until something is moved");
        t.set_order(list("c *p b a"));
        let t = Tabs::parse(&t.text());
        assert_eq!(shown(&t, "*P a b c"), "c P b a");
        assert_eq!(shown(&t, "*p a b bb c"), "c p b bb a", "a new app follows the one it follows by name");
        assert_eq!(shown(&t, "*p a c"), "c p a", "one that is gone leaves no gap");
        assert_eq!(shown(&t, "*p *b a c"), "c p b a", "an app pinned now stands with the pins");
        assert_eq!(shown(&t, "*c *p a b"), "c p b a");
    }
}
