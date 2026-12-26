//! Puts past freezes, their reports, games and a few facts about the PC into
//! one text file that the user can send to whoever improves WhyLag. Nothing is
//! sent from here. Folders of programs are left out, because they can contain
//! the name of the user.

use crate::{apps, days, feedback, games, install::version, log, saved};
use std::{fmt::Write, fs, path::PathBuf};
use windows::{
    Win32::{
        System::{
            Com::CoTaskMemFree,
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
            Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
            SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX},
        },
        UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::HSTRING,
};

/// Saves the file on the desktop and returns where.
pub fn save() -> std::io::Result<PathBuf> {
    let t = unsafe { GetLocalTime() };
    let name = format!(
        "WhyLag-export-{}{:02}{:02}-{:02}{:02}{:02}.txt",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let folder = desktop().ok_or_else(|| std::io::Error::other("Windows did not say where the desktop is."))?;
    let path = folder.join(name);
    fs::write(&path, text())?;
    Ok(path)
}

fn desktop() -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let folder = path.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(path.0 as _));
        folder
    }
}

fn text() -> String {
    let mut out = format!("WhyLag export 1\nversion\t{}\n", version());
    for (what, value) in pc() {
        let _ = writeln!(out, "{what}\t{value}");
    }
    let entries = log::read();
    out += "\n== freezes: time, how, cause, program ==\n";
    out.extend(entries.iter().map(log::Entry::line));
    out += "\n== games: time, seconds, degrees, freezes, stutters, name ==\n";
    out.extend(games::read().iter().map(games::Session::line));
    out += "\n== answers: report, what the user said ==\n";
    out += &feedback::lines(&feedback::read());
    out += "\n== days: day, seconds watched, memory full, cpu full, disk slow ==\n";
    out.extend(days::read().iter().map(days::Day::line));
    out += "\n== names ==\n";
    let mut names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).filter(|n| !n.is_empty()).collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        let _ = writeln!(out, "{name}\t{}", apps::show(name));
    }
    for time in saved::list() {
        if let Some(report) = saved::raw(time) {
            let _ = write!(out, "\n== report {time} ==\n{report}");
        }
    }
    out
}

/// What the PC is made of. No serial numbers and no names of people.
fn pc() -> Vec<(&'static str, String)> {
    const WINDOWS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    const CPU: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    const GRAPHICS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let mut list = Vec::new();
    let build = [read(WINDOWS, "DisplayVersion"), read(WINDOWS, "CurrentBuild")];
    list.push(("windows", build.into_iter().flatten().collect::<Vec<_>>().join(", build ")));
    list.extend(read(CPU, "ProcessorNameString").map(|name| ("cpu", name)));
    let threads = std::thread::available_parallelism().map_or(0, |n| n.get());
    list.push(("threads", threads.to_string()));
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
        list.push(("memory", format!("{:.1} GB", memory.ullTotalPhys as f64 / (1u64 << 30) as f64)));
    }
    for i in 0..10 {
        let key = format!(r"{GRAPHICS}\{i:04}");
        if let Some(name) = read(&key, "DriverDesc") {
            let driver = read(&key, "DriverVersion").unwrap_or_default();
            list.push(("graphics", format!("{name}, driver {driver}")));
        }
    }
    let mut power = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut power) }.is_ok() {
        const NONE: u8 = 128;
        const UNKNOWN: u8 = 255;
        let kind = match power.BatteryFlag {
            UNKNOWN => "unknown",
            flag if flag & NONE != 0 => "no",
            _ => "yes",
        };
        list.push(("battery", kind.into()));
    }
    list
}

fn read(key: &str, name: &str) -> Option<String> {
    let (mut text, mut size) = ([0u16; 256], 512u32);
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    let to = Some(text.as_mut_ptr() as _);
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &key, &name, RRF_RT_REG_SZ, None, to, Some(&mut size)) }
        .ok()
        .ok()?;
    let len = text.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&text[..len]).trim().to_string()).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_pc_but_not_the_person() {
        let list = pc();
        for what in ["windows", "cpu", "threads", "memory"] {
            assert!(list.iter().any(|(w, value)| *w == what && !value.is_empty()), "{what}");
        }
        let all = format!("{list:?}").to_lowercase();
        for secret in ["USERNAME", "COMPUTERNAME"] {
            if let Ok(value) = std::env::var(secret).map(|v| v.to_lowercase())
                && value.len() > 3
            {
                assert!(!all.contains(&value), "{secret}");
            }
        }
    }
}
