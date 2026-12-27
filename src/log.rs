//! Remembers past freezes in one small text file on this PC.

use crate::{
    analyze::{Cause, Report, Verdict},
    apps, days, feedback, games,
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
            Verdict::Culprit(name, _)
            | Verdict::Froze(name)
            | Verdict::Stuttered(name)
            | Verdict::Crashed(name) => name.clone(),
            Verdict::Nothing | Verdict::NotSure => String::new(),
        };
        Self {
            time: now(),
            auto,
            name,
            cause: report.cause,
        }
    }

    /// What to call it in a list.
    pub fn title(&self) -> String {
        match self.cause.headline() {
            _ if !self.name.is_empty() => apps::show(&self.name),
            Some(headline) => headline.into(),
            // Without a program it only notices when everything stood still.
            None if self.auto => "The whole PC".into(),
            None => "No clear cause".into(),
        }
    }

    pub(crate) fn line(&self) -> String {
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
    let named = [Some(&entry.name), report.frozen.as_ref()];
    let text: Vec<&str> = named.into_iter().flatten().chain(&report.details).map(|s| s.as_str()).collect();
    apps::remember(&text.join("\n"));
    let late = entries.last().is_some_and(|last| last.time > time);
    if late || entries.len() >= KEEP {
        if entries.len() >= KEEP {
            entries.drain(..entries.len() - KEEP / 2);
        }
        entries.push(entry);
        entries.sort_by_key(|e| e.time);
        let _ = fs::write(file, entries.iter().map(Entry::line).collect::<String>());
    } else if let Ok(mut f) = fs::OpenOptions::new().append(true).create(true).open(file) {
        let _ = f.write_all(entry.line().as_bytes());
    }
    Some(time)
}

/// Forgets everything before this time.
pub fn prune(before: u64) {
    let _lock = LOCK.lock().unwrap();
    let mut entries = load();
    let all = entries.len();
    entries.retain(|e| e.time >= before);
    if entries.len() < all
        && let Some(file) = file()
    {
        let _ = fs::write(file, entries.iter().map(Entry::line).collect::<String>());
    }
    saved::prune(before);
    feedback::prune(before);
    let games = games::read();
    apps::prune(|name| {
        entries.iter().any(|e| e.name == name) || games.iter().any(|g| g.name == name)
    });
}

/// Puts freezes of the same program together that followed each other closely, such as a
/// program that is started again and again. Takes the newest first, and keeps the order.
pub fn runs<'a>(entries: &'a [&'a Entry]) -> Vec<&'a [&'a Entry]> {
    /// At most this long between two of them.
    const APART: u64 = 15 * 60;
    /// Fewer are clearer one by one.
    const LEAST: usize = 3;
    let same = |a: &&Entry, b: &&Entry| {
        a.auto && b.auto && !a.name.is_empty() && a.name == b.name && a.time.abs_diff(b.time) <= APART
    };
    let split = |run: &'a [&'a Entry]| run.chunks(if run.len() < LEAST { 1 } else { run.len() });
    entries.chunk_by(same).flat_map(split).collect()
}

/// One program in the list of past freezes.
#[derive(Clone, Debug, PartialEq)]
pub struct Offender {
    pub name: String,
    pub count: usize,
    /// What was behind it most often.
    pub cause: Cause,
    /// The last time.
    pub time: u64,
}

/// Every named program, the one with the most freezes first.
pub fn offenders(entries: &[Entry]) -> Vec<Offender> {
    let mut list: Vec<Offender> = Vec::new();
    for e in entries.iter().filter(|e| !e.name.is_empty()) {
        if list.iter().any(|o| o.name == e.name) {
            continue;
        }
        let own: Vec<&Entry> = entries.iter().filter(|o| o.name == e.name).collect();
        let times = |cause: Cause| own.iter().filter(|o| o.cause == cause).count();
        let cause = own.iter().map(|o| o.cause).max_by_key(|c| times(*c));
        list.push(Offender {
            name: e.name.clone(),
            count: own.len(),
            cause: cause.unwrap_or(e.cause),
            time: own.iter().map(|o| o.time).max().unwrap_or(e.time),
        });
    }
    list.sort_by_key(|o| std::cmp::Reverse((o.count, o.time)));
    list
}

pub fn clear() {
    let _lock = LOCK.lock().unwrap();
    if let Some(file) = file() {
        let _ = fs::remove_file(file);
    }
    saved::clear();
    feedback::clear();
    days::clear();
    apps::clear();
}

fn repeats(entries: &[Entry], new: &Entry) -> bool {
    entries.last().is_some_and(|last| {
        new.time.abs_diff(last.time) < SAME_FREEZE && (new.auto || last.name == new.name)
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
    fn sums_up_each_program() {
        let mut list = [
            entry(10, false, "a.exe"),
            entry(20, true, "b.exe"),
            entry(30, true, ""),
            entry(40, true, "b.exe"),
            entry(50, true, "b.exe"),
        ];
        list[1].cause = Cause::Cpu;
        let sums = offenders(&list);
        assert_eq!(sums.len(), 2);
        assert_eq!((&*sums[0].name, sums[0].count, sums[0].time), ("b.exe", 3, 50));
        assert_eq!(sums[0].cause, Cause::Memory);
    }

    #[test]
    fn puts_repeated_freezes_together() {
        let list = [
            entry(9000, true, "a.exe"),
            entry(8900, true, "a.exe"),
            entry(8100, true, "a.exe"),
            entry(8000, true, "b.exe"),
            entry(7900, true, "b.exe"),
            entry(7800, true, ""),
            entry(7700, true, ""),
            entry(7600, true, ""),
            entry(5000, true, "a.exe"),
            entry(4900, true, "a.exe"),
            entry(3000, true, "a.exe"),
        ];
        let list: Vec<&Entry> = list.iter().collect();
        let sizes: Vec<usize> = runs(&list).iter().map(|r| r.len()).collect();
        assert_eq!(sizes, [3, 1, 1, 1, 1, 1, 1, 1, 1]);
        assert!(runs(&[]).is_empty());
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
