//! Keeps a few numbers for each day, to tell whether an upgrade would help.

use crate::{
    analyze::{commit_full, disk_slow, ram_full},
    log::folder,
    model::Sample,
};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

const DAY: u64 = 24 * 3600;
const KEEP: u32 = 60;
/// Seconds between writes. At most this much is lost.
const WRITE_EVERY: f64 = 300.0;

/// The user deleted the history, so today starts again too.
static CLEARED: AtomicBool = AtomicBool::new(false);

/// Seconds of one day in which something was the case.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Day {
    /// Days since 1970, UTC.
    pub day: u32,
    pub watched: f64,
    pub memory: f64,
    pub cpu: f64,
    pub disk: f64,
}

impl Day {
    pub(crate) fn line(&self) -> String {
        let Self { day, watched, memory, cpu, disk } = self;
        format!("{day}\t{watched:.0}\t{memory:.0}\t{cpu:.0}\t{disk:.0}\n")
    }

    fn parse(line: &str) -> Option<Self> {
        let mut parts = line.split('\t').map(|p| p.parse::<u32>().ok());
        let mut next = || parts.next().flatten();
        Some(Self {
            day: next()?,
            watched: next()? as f64,
            memory: next()? as f64,
            cpu: next()? as f64,
            disk: next()? as f64,
        })
    }
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("days.txt"))
}

/// Oldest first.
pub fn read() -> Vec<Day> {
    let text = file().and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines().filter_map(Day::parse).collect()
}

pub fn clear() {
    CLEARED.store(true, Ordering::Relaxed);
    if let Some(file) = file() {
        let _ = fs::remove_file(file);
    }
}

fn save(today: Day) {
    let mut list = read();
    list.retain(|d| d.day != today.day && d.day + KEEP > today.day);
    list.push(today);
    if let Some(file) = file() {
        let _ = fs::write(file, list.iter().map(Day::line).collect::<String>());
    }
}

/// Adds up today.
pub struct Tracker {
    today: Day,
    unsaved: f64,
}

impl Tracker {
    pub fn start(now: u64) -> Self {
        let day = (now / DAY) as u32;
        let today = read().into_iter().find(|d| d.day == day);
        Self { today: today.unwrap_or(Day { day, ..Default::default() }), unsaved: 0.0 }
    }

    /// Returns the day when it is time to write it down.
    fn add(&mut self, s: &Sample, now: u64) -> Option<Day> {
        let day = (now / DAY) as u32;
        let mut due = None;
        if day != self.today.day {
            due = Some(std::mem::replace(&mut self.today, Day { day, ..Default::default() }));
            self.unsaved = 0.0;
        }
        let secs = |test: bool| if test { s.dt } else { 0.0 };
        self.today.watched += s.dt;
        self.today.memory += secs(ram_full(s) || commit_full(s));
        self.today.cpu += secs(s.cpu >= 90.0);
        self.today.disk += secs(disk_slow(s));
        self.unsaved += s.dt;
        if self.unsaved >= WRITE_EVERY {
            self.unsaved = 0.0;
            due = due.or_else(|| Some(self.today.clone()));
        }
        due
    }

    pub fn step(&mut self, s: &Sample, now: u64) {
        if CLEARED.swap(false, Ordering::Relaxed) {
            *self = Self::start(now);
        }
        if let Some(day) = self.add(s, now) {
            // A stuck disk must not stop the readings.
            std::thread::spawn(move || save(day));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_up_each_day() {
        let mut t = Tracker { today: Day { day: 5, ..Default::default() }, unsaved: 0.0 };
        let s = Sample { dt: 100.0, cpu: 95.0, mem_total: 100, mem_avail: 1, ..Default::default() };
        let now = 5 * DAY;
        assert_eq!((t.add(&s, now), t.add(&s, now)), (None, None));
        let day = t.add(&s, now).unwrap();
        assert_eq!((day.watched, day.memory, day.cpu, day.disk), (300.0, 300.0, 300.0, 0.0));
        assert_eq!(Day::parse(day.line().trim_end()), Some(day.clone()));
        assert_eq!(t.add(&s, now + DAY), Some(day)); // midnight
        assert_eq!((t.today.day, t.today.watched), (6, 100.0));
        assert_eq!(Day::parse("damaged"), None);
    }
}
