//! A checkup of the PC: room on the drives, restarts, programs that start with
//! Windows, and whether an upgrade would help. It only looks, and can take a
//! moment, so it never runs on the thread of the window.

use crate::{
    apps,
    days::{self, Day},
    disk::on_hard_disk,
};
use std::{path::PathBuf, time::Duration};
use windows::{
    Win32::{
        Foundation::ERROR_MORE_DATA,
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
        System::{
            Environment::ExpandEnvironmentStringsW,
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
            Registry::*,
            SystemInformation::{
                GetSystemTimeAsFileTime, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
            },
        },
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Good,
    /// Nothing to do, or too early to say.
    Note,
    /// Worth a look.
    Look,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Drive,
    Restart,
    Update,
    Battery,
    Startup,
    Upgrade,
}

/// A page of Windows Settings where the user can do something about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Storage,
    Startup,
    Update,
    Battery,
}

impl Place {
    pub fn address(self) -> &'static str {
        match self {
            Self::Storage => "ms-settings:storagesense",
            Self::Startup => "ms-settings:startupapps",
            Self::Update => "ms-settings:windowsupdate",
            Self::Battery => "ms-settings:batterysaver",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub state: State,
    pub title: String,
    pub about: String,
    pub place: Option<Place>,
}

/// A program that starts with Windows, or would if it was not turned off.
#[derive(Clone, Debug, PartialEq)]
pub struct Starter {
    /// What the program called itself there.
    pub name: String,
    /// Its file name, when that says which program it is.
    pub file: Option<String>,
    pub on: bool,
    /// Where Windows notes whether it is on. None when it is there for all
    /// users, because changing that needs an administrator.
    pub switch: Option<Switch>,
}

/// The list and the name of a program in what Windows notes for this user.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Switch {
    list: &'static str,
    name: String,
}

impl Switch {
    /// Does the same as the switch in Windows Settings. The program and its
    /// entry stay, so it can always be turned on again.
    fn set(&self, on: bool) -> bool {
        set_approved(&format!(r"{APPROVED}\{}", self.list), &self.name, on)
    }
}

fn set_approved(path: &str, name: &str, on: bool) -> bool {
    // 2 is on, 3 is off, followed by when it was turned off.
    let mut value = [0u8; 12];
    value[0] = if on { 2 } else { 3 };
    if !on {
        let now = unsafe { GetSystemTimeAsFileTime() };
        value[4..8].copy_from_slice(&now.dwLowDateTime.to_le_bytes());
        value[8..].copy_from_slice(&now.dwHighDateTime.to_le_bytes());
    }
    let (path, name) = (HSTRING::from(path), HSTRING::from(name));
    let data = Some(value.as_ptr() as _);
    let size = value.len() as u32;
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &path, &name, REG_BINARY.0, data, size) }.is_ok()
}

/// Windows Settings notes here what the user turned off.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Clone, Debug)]
pub struct Checkup {
    pub items: Vec<Item>,
    pub starters: Vec<Starter>,
}

impl Checkup {
    pub fn to_look_at(&self) -> usize {
        self.items.iter().filter(|i| i.state == State::Look).count()
    }

    /// Turns a program that starts with Windows on or off. True when it worked.
    pub fn switch(&mut self, index: usize) -> bool {
        let Some(starter) = self.starters.get_mut(index) else { return false };
        let on = !starter.on;
        if !starter.switch.as_ref().is_some_and(|s| s.set(on)) {
            return false;
        }
        starter.on = on;
        let new = startup(&self.starters);
        if let Some(item) = self.items.iter_mut().find(|i| i.kind == Kind::Startup) {
            *item = new;
        }
        true
    }
}

pub fn check() -> Checkup {
    let starters = starters();
    let system = std::env::var("SystemDrive").ok().and_then(|d| d.chars().next()).unwrap_or('C');
    let mut items = vec![drives(&room(), system)];
    items.push(restart(Duration::from_millis(unsafe { GetTickCount64() })));
    if update_waits() {
        items.push(Item {
            kind: Kind::Update,
            state: State::Look,
            title: "An update waits for a restart".into(),
            about: "Windows can be slow until then.".into(),
            place: Some(Place::Update),
        });
    }
    items.extend(battery());
    items.push(startup(&starters));
    items.push(upgrade(&days::read(), memory(), on_hard_disk(system)));
    // What needs a look comes first.
    items.sort_by_key(|i| i.state != State::Look);
    Checkup { items, starters }
}

const GB: f64 = (1u64 << 30) as f64;

/// Letter, free and all bytes of each built-in drive.
fn room() -> Vec<(char, f64, f64)> {
    const FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    let letters = (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| (b'A' + i) as char);
    letters
        .filter_map(|letter| {
            let root = HSTRING::from(format!("{letter}:\\"));
            let (mut free, mut all) = (0u64, 0u64);
            unsafe {
                if GetDriveTypeW(&root) != FIXED {
                    return None;
                }
                GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut all), None).ok()?;
            }
            Some((letter, free as f64, all as f64))
        })
        .collect()
}

fn drives(room: &[(char, f64, f64)], system: char) -> Item {
    // Windows needs room to work. Other drives may well be nearly full.
    let full = |&&(letter, free, all): &&(char, f64, f64)| match letter == system {
        true => free < 10.0 * GB || (free < 0.1 * all && free < 50.0 * GB),
        false => free < 2.0 * GB && all > 20.0 * GB,
    };
    let say = |d: &(char, f64, f64)| format!("{}: has {:.0} GB free of {:.0}", d.0, d.1 / GB, d.2 / GB);
    let bad: Vec<_> = room.iter().filter(full).collect();
    let (state, title, about) = match bad.first() {
        Some(first) if first.0 == system => (
            State::Look,
            format!("Drive {} is almost full", first.0),
            format!("{}. Windows gets slow without room.", say(first)),
        ),
        Some(first) => (State::Look, format!("Drive {} is almost full", first.0), format!("{}.", say(first))),
        None => {
            let list: Vec<String> = room.iter().map(|d| format!("{}: {:.0} GB", d.0, d.1 / GB)).collect();
            (State::Good, "Enough room on the drives".into(), format!("Free: {}.", list.join(", ")))
        }
    };
    let place = (state == State::Look).then_some(Place::Storage);
    Item { kind: Kind::Drive, state, title, about, place }
}

fn restart(on: Duration) -> Item {
    let days = on.as_secs() / (24 * 3600);
    let (state, title, about) = match days {
        // Shut down keeps a part of Windows as it is, so only a restart counts.
        14.. => (
            State::Look,
            format!("Not restarted for {days} days"),
            "Choose Restart, not Shut down. That clears up a lot.",
        ),
        2.. => (State::Good, format!("Restarted {days} days ago"), "Now and then a restart is good."),
        _ => (State::Good, "Restarted recently".into(), "Now and then a restart is good."),
    };
    Item { kind: Kind::Restart, state, title, about: about.into(), place: None }
}

fn update_waits() -> bool {
    let path = r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired";
    Key::open(HKEY_LOCAL_MACHINE, path).is_some()
}

fn battery() -> Option<Item> {
    let mut power = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut power) }.ok()?;
    (power.SystemStatusFlag == 1).then(|| Item {
        kind: Kind::Battery,
        state: State::Look,
        title: "Battery saver is on".into(),
        about: "It makes the PC slower on purpose.".into(),
        place: Some(Place::Battery),
    })
}

/// Counts what the user can turn off. The others are only mentioned, so that
/// the number goes down with every program that is turned off.
fn startup(starters: &[Starter]) -> Item {
    let on = |own: bool| starters.iter().filter(|s| s.on && s.switch.is_some() == own).count();
    let (count, others) = (on(true), on(false));
    let state = if count > 0 && count + others >= 9 { State::Look } else { State::Good };
    let about = match (state, count, others) {
        (State::Look, ..) => "Turning some off makes the start faster.".into(),
        (_, 0, 0) => "That keeps the start fast.".into(),
        (_, _, 0) => "See which ones under Startup.".into(),
        (_, _, 1) => "And 1 more for all users, often a driver.".into(),
        (_, _, n) => format!("And {n} more for all users, often drivers."),
    };
    let title = match count {
        0 if others > 0 => "None of your programs starts with Windows".into(),
        0 => "No program starts with Windows".into(),
        1 => "1 program starts with Windows".into(),
        n => format!("{n} programs start with Windows"),
    };
    let place = (state == State::Look).then_some(Place::Startup);
    Item { kind: Kind::Startup, state, title, about, place }
}

fn memory() -> f64 {
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let _ = unsafe { GlobalMemoryStatusEx(&mut memory) };
    memory.ullTotalPhys as f64
}

/// Honest advice needs some days of use. `disk`: Windows is on a hard disk
/// with spinning parts, if known.
fn upgrade(days: &[Day], memory: f64, disk: Option<bool>) -> Item {
    /// Days with this much use count.
    const USED: f64 = 1800.0;
    const DAYS: usize = 7;
    const LAST: usize = 30;
    let item = |state, title: &str, about: String| Item {
        kind: Kind::Upgrade,
        state,
        title: title.into(),
        about,
        place: None,
    };
    if disk == Some(true) {
        let about = "Windows is on an old kind of disk. A new SSD makes the biggest difference.";
        return item(State::Look, "An SSD would help most", about.into());
    }
    let used: Vec<&Day> = days.iter().rev().filter(|d| d.watched >= USED).take(LAST).collect();
    if used.len() < DAYS {
        let about = format!("It needs {DAYS} days of use to say. So far: {}.", used.len());
        return item(State::Note, "Is an upgrade worth it?", about);
    }
    // A minute is long enough to be felt.
    let full = used.iter().filter(|d| d.memory >= 60.0).count();
    if full >= 3 && full * 5 >= used.len() {
        let gb = (memory / GB).round();
        let about = format!("Your {gb:.0} GB were almost full on {full} of {} days.", used.len());
        return item(State::Look, "More memory would help", about);
    }
    let sum = |value: fn(&Day) -> f64| used.iter().map(|d| value(d)).sum::<f64>();
    let busy = 100.0 * sum(|d| d.cpu) / sum(|d| d.watched);
    if busy >= 10.0 {
        let about = format!("It was fully busy {busy:.0}% of the time. Look under \"Why slow?\" for the reason.");
        return item(State::Look, "The processor is often at its limit", about);
    }
    let about = format!("Memory and processor kept up on the last {} days.", used.len());
    item(State::Good, "No upgrade needed", about)
}

struct Key(HKEY);

impl Key {
    fn open(root: HKEY, path: &str) -> Option<Self> {
        let mut key = HKEY::default();
        unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) }.ok().ok()?;
        Some(Self(key))
    }

    /// Every text value with its name.
    fn texts(&self) -> Vec<(String, String)> {
        let mut list = Vec::new();
        for i in 0.. {
            let (mut name, mut len) = ([0u16; 512], 512u32);
            let (mut data, mut size, mut kind) = ([0u16; 2048], 4096u32, 0u32);
            let done = unsafe {
                let name = Some(PWSTR(name.as_mut_ptr()));
                let data = Some(data.as_mut_ptr() as *mut u8);
                RegEnumValueW(self.0, i, name, &mut len, None, Some(&mut kind), data, Some(&mut size))
            };
            if done == ERROR_MORE_DATA {
                continue; // too long to read, but others follow
            }
            if done.is_err() {
                break;
            }
            if kind == REG_SZ.0 || kind == REG_EXPAND_SZ.0 {
                let text = &data[..(size as usize / 2).min(data.len())];
                let text = String::from_utf16_lossy(text).trim_end_matches('\0').to_string();
                list.push((String::from_utf16_lossy(&name[..len as usize]), text));
            }
        }
        list
    }

    fn first_byte(&self, name: &str) -> Option<u8> {
        let (mut data, mut size) = ([0u8; 64], 64u32);
        let name = HSTRING::from(name);
        let to = Some(data.as_mut_ptr());
        unsafe { RegQueryValueExW(self.0, PCWSTR(name.as_ptr()), None, None, to, Some(&mut size)) }.ok().ok()?;
        (size > 0).then_some(data[0])
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// What starts with Windows, and what was turned off. Apps from the Microsoft
/// Store keep their own list, which is only in Windows Settings.
fn starters() -> Vec<Starter> {
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
    let on = |root, list: &str, name: &str| {
        let key = Key::open(root, &format!(r"{APPROVED}\{list}"));
        key.and_then(|k| k.first_byte(name)).is_none_or(|b| b & 1 == 0)
    };
    let switch = |root, list, name: &str| {
        (root == HKEY_CURRENT_USER).then(|| Switch { list, name: name.into() })
    };
    let mut found: Vec<Starter> = Vec::new();
    for (root, path, list) in [
        (HKEY_CURRENT_USER, RUN, "Run"),
        (HKEY_LOCAL_MACHINE, RUN, "Run"),
        (HKEY_LOCAL_MACHINE, RUN32, "Run32"),
    ] {
        for (name, command) in Key::open(root, path).map(|k| k.texts()).unwrap_or_default() {
            let file = program_of(&expand(&command)).filter(|p| p.exists());
            if let Some(file) = file.filter(|_| !name.is_empty()) {
                let file = telling(&file).then(|| apps::add(&file)).flatten();
                let (on, switch) = (on(root, list, &name), switch(root, list, &name));
                found.push(Starter { name, file, on, switch });
            }
        }
    }
    for (root, base) in [(HKEY_CURRENT_USER, "APPDATA"), (HKEY_LOCAL_MACHINE, "ProgramData")] {
        let Some(base) = std::env::var_os(base) else { continue };
        let folder = PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let file = entry.file_name().to_string_lossy().to_string();
            if file.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let name = entry.path().file_stem().map(|s| s.to_string_lossy().to_string());
            let list = "StartupFolder";
            let (on, switch) = (on(root, list, &file), switch(root, list, &file));
            found.push(Starter { name: name.unwrap_or(file), file: None, on, switch });
        }
    }
    // What the user cannot change here is only worth showing while it is on.
    found.retain(|s| s.on || s.switch.is_some());
    in_order(found)
}

/// Sorted by name only, so that nothing changes its place in the list when it is
/// turned off. Of two with the same name, the one that is on stays, but one for
/// this user never stands for one for all users.
fn in_order(mut found: Vec<Starter>) -> Vec<Starter> {
    let same = |s: &Starter| (s.name.to_lowercase(), s.switch.is_none());
    found.sort_by_key(|s| (same(s), !s.on));
    found.dedup_by(|a, b| same(a) == same(b));
    found
}

fn expand(text: &str) -> String {
    let mut out = [0u16; 2048];
    let len = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(text), Some(&mut out)) } as usize;
    match len {
        1..=2048 => String::from_utf16_lossy(&out[..len - 1]),
        _ => text.into(),
    }
}

/// The program in a command line.
fn program_of(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split('"').next().filter(|p| !p.is_empty()).map(PathBuf::from);
    }
    // Without quotes the path can still contain spaces.
    let end = command.to_ascii_lowercase().find(".exe").map(|at| at + 4)?;
    Some(command[..end].into())
}

/// Not a helper that only starts something else.
fn telling(file: &std::path::Path) -> bool {
    let name = file.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    !["update", "rundll32", "cmd", "powershell", "wscript", "msiexec", "conhost"].contains(&&*name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_in_a_command() {
        let path = |c| program_of(c).map(|p| p.display().to_string());
        assert_eq!(path(r#""C:\a b\c.exe" --quiet"#), Some(r"C:\a b\c.exe".into()));
        assert_eq!(path(r"C:\a b\c.EXE /min"), Some(r"C:\a b\c.EXE".into()));
        assert_eq!(path("nothing"), None);
        assert!(!telling(r"C:\x\Update.exe".as_ref()) && telling(r"C:\x\chrome.exe".as_ref()));
    }

    #[test]
    fn only_drives_without_room_are_a_problem() {
        let state = |list: &[(char, f64, f64)]| drives(list, 'C').state;
        assert_eq!(state(&[('C', 100.0 * GB, 500.0 * GB), ('D', 20.0 * GB, 1000.0 * GB)]), State::Good);
        assert_eq!(state(&[('C', 60.0 * GB, 1000.0 * GB)]), State::Good);
        assert_eq!(state(&[('C', 8.0 * GB, 60.0 * GB)]), State::Look);
        assert_eq!(state(&[('C', 100.0 * GB, 500.0 * GB), ('D', 1.0 * GB, 1000.0 * GB)]), State::Look);
    }

    #[test]
    fn a_long_time_without_restart_is_noticed() {
        let days = |n: u64| restart(Duration::from_secs(n * 24 * 3600));
        assert_eq!((days(1).state, days(13).state), (State::Good, State::Good));
        assert_eq!(days(20).title, "Not restarted for 20 days");
    }

    #[test]
    fn upgrades_are_suggested_only_with_reason() {
        let days = |count: u32, memory: f64, cpu: f64| -> Vec<Day> {
            (0..count).map(|day| Day { day, watched: 7200.0, memory, cpu, disk: 0.0 }).collect()
        };
        let say = |d: &[Day], hard| upgrade(d, 8.0 * GB, hard).title;
        assert_eq!(say(&days(3, 900.0, 0.0), None), "Is an upgrade worth it?");
        assert_eq!(say(&days(10, 0.0, 0.0), Some(false)), "No upgrade needed");
        assert_eq!(say(&days(10, 900.0, 0.0), None), "More memory would help");
        assert_eq!(say(&days(10, 0.0, 2000.0), None), "The processor is often at its limit");
        assert_eq!(say(&[], Some(true)), "An SSD would help most");
    }

    #[test]
    fn a_startup_program_can_be_turned_off_and_on_again() {
        // Not the real list, so that a test never changes this PC.
        let path = format!(r"Software\WhyLagTest{}", std::process::id());
        let first = || Key::open(HKEY_CURRENT_USER, &path).and_then(|k| k.first_byte("a.lnk"));
        assert!(set_approved(&path, "a.lnk", false));
        let off = first();
        assert!(set_approved(&path, "a.lnk", true));
        let on = first();
        let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(&path)) };
        assert_eq!((off, on, first()), (Some(3), Some(2), None));
    }

    fn starter(name: &str, on: bool, own: bool) -> Starter {
        Starter { name: name.into(), file: None, on, switch: own.then(Switch::default) }
    }

    #[test]
    fn counts_what_the_user_can_turn_off() {
        let say = |own_on: usize, own_off: usize, others: usize| {
            let mut list = vec![starter("a", true, true); own_on];
            list.extend(vec![starter("b", false, true); own_off]);
            list.extend(vec![starter("c", true, false); others]);
            let item = startup(&list);
            (item.state, item.title, item.about)
        };
        // Five of the user and three for all users, then four are turned off.
        assert_eq!(say(5, 0, 3).1, "5 programs start with Windows");
        let (state, title, about) = say(1, 4, 3);
        assert_eq!((state, title.as_str()), (State::Good, "1 program starts with Windows"));
        assert_eq!(about, "And 3 more for all users, often drivers.");
        assert_eq!(say(0, 5, 1).1, "None of your programs starts with Windows");
        assert_eq!(say(0, 5, 0).1, "No program starts with Windows");
        assert_eq!((say(6, 0, 3).0, say(0, 0, 12).0), (State::Look, State::Good));
    }

    #[test]
    fn a_program_keeps_its_place_when_it_is_turned_off() {
        let names = |edge: bool| {
            let list = vec![
                starter("Teams", true, true),
                starter("edge", edge, true),
                starter("Edge", true, false),
                starter("Edge", false, true),
                starter("Audio", true, false),
            ];
            in_order(list).into_iter().map(|s| (s.name.to_lowercase(), s.switch.is_some())).collect::<Vec<_>>()
        };
        assert_eq!(names(true), names(false));
        let expected = [("audio", false), ("edge", true), ("edge", false), ("teams", true)];
        assert_eq!(names(true), expected.map(|(n, own)| (n.to_string(), own)));
    }

    #[test]
    fn checks_this_pc() {
        let checkup = check();
        assert!(checkup.items.len() >= 4);
        assert!(checkup.items.iter().all(|i| !i.title.is_empty() && !i.about.is_empty()));
    }
}
