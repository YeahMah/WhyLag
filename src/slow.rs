//! Answers "why is my PC slow?" from the last minutes of readings, in words
//! that need no knowledge about computers.

use crate::{
    analyze::{Cause, browser, commit_full, disk_slow, leader, ram_full},
    model::Sample,
    names::part_of_windows,
};

/// Less than this says nothing yet.
const LEAST: f64 = 60.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub cause: Cause,
    pub title: &'static str,
    pub about: String,
    /// The program behind it, by its file name.
    pub who: Option<String>,
}

/// What is wrong right now, or else what was in all readings.
pub fn now(samples: &[Sample]) -> Option<Vec<Finding>> {
    /// Someone who asks because it is slow means the last moments.
    const LAST: f64 = 120.0;
    let end = samples.last()?.t;
    let from = samples.partition_point(|s| s.t < end - LAST);
    let recent = look(&samples[from..]).filter(|found| !found.is_empty());
    recent.or_else(|| look(samples))
}

/// None while there are too few readings. The most important first.
pub fn look(samples: &[Sample]) -> Option<Vec<Finding>> {
    let total: f64 = samples.iter().map(|s| s.dt).sum();
    let last = samples.last().filter(|_| total >= LEAST)?;
    let share = |test: fn(&Sample) -> bool| {
        samples.iter().filter(|s| test(s)).map(|s| s.dt).sum::<f64>() / total
    };
    let mut found = Vec::new();
    if share(|s| ram_full(s) || commit_full(s)) >= 0.15 {
        let who = leader(samples, |s| &s.top_ram).map(|w| (w.0, w.1));
        let about = match &who {
            Some((name, used)) => {
                let gb = used / (1u64 << 30) as f64;
                let tip = if browser(name) {
                    "Close some of its tabs."
                } else if part_of_windows(name) {
                    "Close programs you do not need."
                } else {
                    "Close it if you do not need it."
                };
                format!("Memory was almost full. {name} takes the most, {gb:.1} GB. {tip}")
            }
            None => "Memory was almost full. Close programs you do not need.".into(),
        };
        let who = who.map(|w| w.0);
        found.push(Finding { cause: Cause::Memory, title: "Too much is open at once", about, who });
    }
    let busy = share(|s| s.cpu >= 80.0) >= 0.25;
    let worker = leader(samples, |s| &s.top_cpu).map(|w| (w.0, w.1));
    if busy {
        let about = match &worker {
            Some((name, used)) if *used >= 25.0 => {
                format!("{name} keeps the processor busy, with {used:.0}% on average. {}", finish(name))
            }
            _ => "Many programs work at the same time. Close some that you do not need.".into(),
        };
        let who = worker.clone().filter(|w| w.1 >= 25.0).map(|w| w.0);
        found.push(Finding { cause: Cause::Cpu, title: "The processor is overloaded", about, who });
    }
    if share(disk_slow) >= 0.1 {
        let who = leader(samples, |s| &s.top_io).filter(|w| w.1 >= 5e6).map(|w| w.0);
        let about = match &who {
            Some(name) => format!("Files open slowly because {name} reads and writes a lot. {}", finish(name)),
            None => "Files open slowly because the disk cannot keep up. Wait for copies, downloads \
                     and updates to finish."
                .into(),
        };
        found.push(Finding { cause: Cause::Disk, title: "The disk is overloaded", about, who });
    }
    // One full core makes that program slow, even when the PC is fine.
    if let (false, Some((name, used))) = (busy, worker)
        && used * last.cores as f64 >= 80.0
    {
        let about = format!("{name} works all the time. That is fine while it does something for you.");
        let title = "One program works a lot";
        found.push(Finding { cause: Cause::Cpu, title, about, who: Some(name) });
    }
    Some(found)
}

fn finish(name: &str) -> &'static str {
    if part_of_windows(name) {
        "It is part of Windows, so let it finish."
    } else {
        "Let it finish, or close it."
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiskUse, Usage};

    fn minutes(edit: impl Fn(usize, &mut Sample)) -> Vec<Sample> {
        (0..300)
            .map(|i| {
                let mut s = Sample {
                    t: i as f64,
                    dt: 1.0,
                    cores: 8,
                    cpu: 5.0,
                    mem_total: 8 << 30,
                    mem_avail: 4 << 30,
                    commit_total: 5 << 30,
                    commit_limit: 12 << 30,
                    top_cpu: vec![Usage { name: "a.exe".into(), value: 2.0 }],
                    top_ram: vec![Usage { name: "chrome.exe".into(), value: 3e9 }],
                    ..Default::default()
                };
                edit(i, &mut s);
                s
            })
            .collect()
    }

    fn causes(samples: &[Sample]) -> Vec<Cause> {
        look(samples).unwrap().into_iter().map(|f| f.cause).collect()
    }

    #[test]
    fn a_calm_pc_has_nothing_to_fix() {
        assert_eq!(look(&minutes(|_, _| {})), Some(vec![]));
        assert_eq!(look(&minutes(|_, _| {})[..30]), None);
        // A short peak is not why it is slow.
        assert_eq!(causes(&minutes(|i, s| if i < 20 { s.cpu = 100.0 })), []);
    }

    #[test]
    fn what_just_started_counts() {
        let late = minutes(|i, s| if i > 250 { s.cpu = 100.0 });
        assert_eq!(causes(&late), []);
        assert_eq!(now(&late).unwrap()[0].cause, Cause::Cpu);
        let early = minutes(|i, s| if i < 100 { s.cpu = 100.0 });
        assert_eq!(now(&early).unwrap()[0].cause, Cause::Cpu);
    }

    #[test]
    fn full_memory_says_what_to_close() {
        let found = look(&minutes(|i, s| if i > 100 { s.mem_avail = 100 << 20 })).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].about.contains("chrome.exe takes the most") && found[0].about.contains("tabs"));
    }

    #[test]
    fn busy_processor_and_disk_are_both_named() {
        let found = look(&minutes(|i, s| {
            if i > 100 {
                s.cpu = 95.0;
                s.top_cpu = vec![Usage { name: "Windows Defender".into(), value: 85.0 }];
                s.disk = Some(DiskUse { busy: 100.0, latency_ms: 200.0, ..Default::default() });
            }
        }))
        .unwrap();
        assert_eq!(found.iter().map(|f| f.cause).collect::<Vec<_>>(), [Cause::Cpu, Cause::Disk]);
        assert!(found[0].about.contains("let it finish"));
        assert_eq!(found[1].who, None);
    }

    #[test]
    fn one_full_core_is_worth_a_mention() {
        let found = look(&minutes(|_, s| s.top_cpu[0].value = 12.0)).unwrap();
        assert_eq!((found[0].title, found[0].who.as_deref()), ("One program works a lot", Some("a.exe")));
    }
}
