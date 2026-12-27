//! Puts past freezes, their reports, games and a few facts about the PC into
//! one text that the user can save as a file, or send to whoever improves WhyLag.
//! Nothing is sent from here. Folders of programs are left out, because they can contain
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

/// Explains a saved file to whoever opens it. A sent one does not need it, and the inbox
/// takes only what `text` writes.
const GUIDE: &str = "\
A report of WhyLag?, saved on this PC. How to read it:
- Times are seconds since 1970, UTC. Days are days since 1970.
- freezes: auto was noticed by itself, asked was asked for by the user.
- games: how many seconds it was played, the hottest graphics card in Celsius, freezes and stutters.
- days: seconds in which WhyLag? watched, and in which memory, processor or disk were too busy.
- report: one freeze and the readings before it, one line for each second. The numbers in a sample:
  seconds since the PC started, seconds covered, processor %, memory %, graphics card %, disk %,
  ping in ms, 1 if a window did not answer, graphics card in Celsius, short stutters.
  \"-\" was not known, and \"none\" is a ping without an answer.
- An unknown cause means that there was no clear one.

";

/// Saves the file on the desktop and returns where.
pub fn save() -> std::io::Result<PathBuf> {
    let t = unsafe { GetLocalTime() };
    let name = format!(
        "WhyLag-report-{}{:02}{:02}-{:02}{:02}{:02}.txt",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let folder = desktop().ok_or_else(|| std::io::Error::other("Windows did not say where the desktop is."))?;
    let path = folder.join(name);
    fs::write(&path, format!("{GUIDE}{}", text(0)))?;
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

/// What is in the file, without anything from before this time.
pub fn text(since: u64) -> String {
    let mut out = format!("WhyLag export 1\nversion\t{}\n", version());
    for (what, value) in pc() {
        let _ = writeln!(out, "{what}\t{value}");
    }
    let mut entries = log::read();
    entries.retain(|e| e.time >= since);
    out += "\n== freezes: time, how, cause, program ==\n";
    out.extend(entries.iter().map(log::Entry::line));
    out += "\n== games: time, seconds, degrees, freezes, stutters, name ==\n";
    out.extend(games::read().iter().filter(|s| s.time >= since).map(games::Session::line));
    out += "\n== answers: report, what the user said ==\n";
    let mut answers = feedback::read();
    answers.retain(|a| a.0 >= since);
    out += &feedback::lines(&answers);
    out += "\n== days: day, seconds watched, memory full, cpu full, disk slow ==\n";
    out.extend(days::read().iter().filter(|d| (d.day as u64 + 1) * 86400 > since).map(days::Day::line));
    out += "\n== names ==\n";
    let mut names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).filter(|n| !n.is_empty()).collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        let _ = writeln!(out, "{name}\t{}", apps::show(name));
    }
    for time in saved::list().into_iter().filter(|t| *t >= since) {
        // A PC that went off while writing leaves a damaged one behind.
        if let Some(report) = saved::raw(time).filter(|_| saved::load(time).is_some()) {
            let _ = write!(out, "\n== report {time} ==\n{report}");
        }
    }
    // The name of a program can contain anything.
    out.replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), " ")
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
    fn leaves_out_what_is_older() {
        let all = text(u32::MAX as u64 * 86400);
        let (_, sections) = all.split_once("\n\n").unwrap();
        assert_eq!(sections.lines().filter(|l| l.starts_with("== ")).count(), 5);
        assert!(sections.lines().all(|l| l.is_empty() || l.starts_with("== ")), "{sections}");

        let since = log::now() - 86400;
        let recent = text(since);
        let reports = recent.lines().filter_map(|l| l.strip_prefix("== report ")?.strip_suffix(" ==")?.parse::<u64>().ok());
        let expected = saved::list().into_iter().filter(|t| *t >= since && saved::load(*t).is_some());
        assert_eq!(reports.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
    }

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
