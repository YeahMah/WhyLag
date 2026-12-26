//! Remembers past freezes in one small text file on this PC.

use crate::{
    analyze::{Cause, Report, Verdict},
    model::Sample,
    saved,
};
use std::{fs, io::Write, path::PathBuf, sync::Mutex, time::SystemTime};

const KEEP: usize = 500;
const WEEK: u64 = 7 * 24 * 3600;
/// Two looks at the same freeze within this time count once.
const SAME_FREEZE: u64 = 60;

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Seconds since 1970, UTC.
    pub time: u64,
    /// Noticed by WhyLag itself, not by a key press.
    pub auto: bool,
    /// Empty when not sure.
    pub name: String,
    pub cause: Cause,
}

impl Entry {
    pub fn new(report: &Report, auto: bool) -> Self {
        let name = match &report.verdict {
            Verdict::Culprit(name, _) | Verdict::Froze(name) | Verdict::Stuttered(name) => {
                name.clone()
            }
            Verdict::NotSure => String::new(),
        };
        Self {
            time: now(),
            auto,
            name,
            cause: report.cause,
        }
    }

    fn line(&self) -> String {
        let name = self.name.replace(['\t', '\r', '\n'], " ");
        let how = if self.auto { "auto" } else { "asked" };
        format!("{}\t{how}\t{}\t{name}\n", self.time, self.cause.text())
    }

    fn parse(line: &str) -> Option<Self> {
        let mut parts = line.splitn(4, '\t');
        Some(Self {
            time: parts.next()?.parse().ok()?,
            auto: parts.next()? == "auto",
            cause: Cause::from_text(parts.next()?)?,
            name: parts.next()?.to_string(),
        })
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Where WhyLag keeps its two files.
pub fn folder() -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("WhyLag");
    fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("history.txt"))
}

/// Oldest first.
pub fn read() -> Vec<Entry> {
    let _lock = LOCK.lock().unwrap();
    load()
}

fn load() -> Vec<Entry> {
    let text = file()
        .and_then(|f| fs::read_to_string(f).ok())
        .unwrap_or_default();
    text.lines().filter_map(Entry::parse).collect()
}

/// Adds a freeze with its full report. Returns its time, or None when it was
/// already in the list.
pub fn add(entry: Entry, report: &Report, samples: &[Sample]) -> Option<u64> {
    let _lock = LOCK.lock().unwrap();
    let file = file()?;
    let time = entry.time;
    let mut entries = load();
    if repeats(&entries, &entry) {
        return None;
    }
    saved::save(time, report, samples);
    if entries.len() >= KEEP {
        entries.drain(..entries.len() - KEEP / 2);
        entries.push(entry);
        let _ = fs::write(file, entries.iter().map(Entry::line).collect::<String>());
    } else if let Ok(mut f) = fs::OpenOptions::new().append(true).create(true).open(file) {
        let _ = f.write_all(entry.line().as_bytes());
    }
    Some(time)
}

pub fn clear() {
    let _lock = LOCK.lock().unwrap();
    if let Some(file) = file() {
        let _ = fs::remove_file(file);
    }
    saved::clear();
}

fn repeats(entries: &[Entry], new: &Entry) -> bool {
    entries.last().is_some_and(|last| {
        new.time.saturating_sub(last.time) < SAME_FREEZE && (new.auto || last.name == new.name)
    })
}

/// How often this program was named in the last 7 days.
pub fn count(entries: &[Entry], name: &str, now: u64) -> usize {
    entries
        .iter()
        .filter(|e| e.name == name && now.saturating_sub(e.time) < WEEK)
        .count()
}

/// The program named most often in the last 7 days, if more than once.
pub fn repeat_offender(entries: &[Entry], now: u64) -> Option<(&str, usize)> {
    entries
        .iter()
        .filter(|e| !e.name.is_empty())
        .map(|e| (e.name.as_str(), count(entries, &e.name, now)))
        .max_by_key(|e| e.1)
        .filter(|e| e.1 > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(time: u64, auto: bool, name: &str) -> Entry {
        Entry {
            time,
            auto,
            name: name.into(),
            cause: Cause::Memory,
        }
    }

    #[test]
    fn lines_survive_a_round_trip() {
        let e = entry(1_800_000_000, true, "my game.exe");
        assert_eq!(Entry::parse(e.line().trim_end()), Some(e));
        assert_eq!(Entry::parse("damaged"), None);
        let unsure = entry(5, false, "");
        assert_eq!(
            Entry::parse(unsure.line().trim_end_matches('\n')),
            Some(unsure)
        );
    }

    #[test]
    fn one_freeze_counts_once() {
        let old = [entry(1000, false, "a.exe")];
        assert!(repeats(&old, &entry(1030, true, "b.exe")));
        assert!(repeats(&old, &entry(1030, false, "a.exe")));
        assert!(!repeats(&old, &entry(1030, false, "b.exe")));
        assert!(!repeats(&old, &entry(1100, true, "a.exe")));
    }

    #[test]
    fn finds_what_keeps_coming_back() {
        let now = 10 * WEEK;
        let list = [
            entry(now - WEEK - 1, false, "old.exe"),
            entry(now - 900, false, "old.exe"),
            entry(now - 800, false, "a.exe"),
            entry(now - 700, false, ""),
            entry(now - 600, false, ""),
            entry(now - 500, false, ""),
            entry(now - 400, true, "a.exe"),
        ];
        assert_eq!(repeat_offender(&list, now), Some(("a.exe", 2)));
        assert_eq!(repeat_offender(&list[..3], now), None);
    }
}
