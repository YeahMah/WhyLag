//! Turns the last minute of readings into an answer. A program is named only
//! when it clearly stands out; otherwise the answer is "Not sure".

use crate::model::{Sample, Usage};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// This program most likely caused it.
    Culprit(String, Confidence),
    /// This program froze, but nothing explains why.
    Froze(String),
    NotSure,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub verdict: Verdict,
    /// Short sentences with the evidence.
    pub details: Vec<String>,
}

/// Less history than this proves nothing.
const MIN_HISTORY: f64 = 5.0;
/// Pressure shorter than this is normal and not felt as a freeze.
const MIN_EPISODE: f64 = 2.5;
/// One reading is due every second. A gap this long means the PC stalled.
const STALL: f64 = 3.0;
/// Pressure that ended longer ago than this is weaker evidence.
const RECENT: f64 = 20.0;
/// Windows needs about 5 s to call a program hung, so look back further.
const HUNG_LOOKBACK: f64 = 8.0;

const CPU_FULL: f64 = 90.0;
const COMMIT_FULL: f64 = 0.95;
const PAGING: f64 = 300.0; // hard faults per second
const DISK_BUSY: f64 = 90.0;
const DISK_SLOW_MS: f64 = 25.0;

struct Finding {
    who: Option<(String, Confidence)>,
    text: String,
}

pub fn analyze(samples: &[Sample]) -> Report {
    let covered: f64 = samples.iter().map(|s| s.dt).sum();
    let Some(last) = samples.last().filter(|_| covered >= MIN_HISTORY) else {
        return Report {
            verdict: Verdict::NotSure,
            details: vec!["WhyLag just started and has not seen enough yet.".into()],
        };
    };

    let hung = episode(samples, 0.0, |s| s.hung.is_some());
    let stall = samples.iter().rposition(|s| s.dt >= STALL).map(|i| &samples[i..=i]);

    // If we know when the freeze was, only pressure around that time counts.
    let around = [hung, stall]
        .into_iter()
        .flatten()
        .map(|e| (start(e) - HUNG_LOOKBACK, e[e.len() - 1].t))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
    let relevant = |e: &&[Sample]| {
        around.is_none_or(|(from, to)| e[e.len() - 1].t >= from && start(e) <= to)
    };

    let memory = episode(samples, MIN_EPISODE, |s| ram_full(s) || commit_full(s));
    let cpu = episode(samples, MIN_EPISODE, |s| s.cpu >= CPU_FULL);
    let disk = episode(samples, MIN_EPISODE, disk_slow);

    // Memory first: running out of it also makes the CPU and disk busy.
    let mut findings: Vec<Finding> = [
        memory.filter(relevant).map(|e| memory_finding(e, last.t)),
        cpu.filter(relevant).map(|e| cpu_finding(e, last.t)),
        disk.filter(relevant).map(|e| disk_finding(e, last.t)),
    ]
    .into_iter()
    .flatten()
    .collect();
    // Stable sort: the most certain first, in the order above when equal.
    findings.sort_by_key(|f| std::cmp::Reverse(f.who.as_ref().map(|w| w.1)));

    let mut details = Vec::new();
    let frozen = hung.and_then(|e| e[e.len() - 1].hung.clone());
    if let (Some(name), Some(e)) = (&frozen, hung) {
        details.push(format!("{name} stopped responding{}.", ago(e, last.t)));
    }
    if let Some(e) = stall {
        details.push(format!(
            "The whole PC stalled for about {:.0} seconds{}.",
            e[0].dt,
            ago(e, last.t)
        ));
    }

    let culprit = findings.first().and_then(|f| f.who.clone());
    details.extend(findings.iter().map(|f| f.text.clone()));
    if findings.is_empty() {
        details.push("CPU, memory and disk all looked normal.".into());
        if let (Some(name), Some(e)) = (&frozen, hung)
            && average(e, |s| &s.top_cpu, name) * last.cores as f64 >= 80.0
        {
            details.push(format!("{name} was keeping at least one CPU core busy meanwhile."));
        }
    }

    let verdict = match (culprit, frozen) {
        (Some((name, confidence)), _) => Verdict::Culprit(name, confidence),
        (None, Some(name)) => Verdict::Froze(name.to_string()),
        (None, None) => Verdict::NotSure,
    };
    Report { verdict, details }
}

fn ram_full(s: &Sample) -> bool {
    // Under 6% free, but never more than 1.5 GB, so big PCs are not "full" early.
    let limit = (s.mem_total as f64 * 0.06).min(1.5 * GB);
    s.mem_total > 0 && (s.mem_avail as f64) < limit
}

fn commit_full(s: &Sample) -> bool {
    s.commit_limit > 0 && s.commit_total as f64 >= COMMIT_FULL * s.commit_limit as f64
}

fn disk_slow(s: &Sample) -> bool {
    // A fast SSD can be 100% busy and still answer at once. Only slow counts.
    s.disk
        .as_ref()
        .is_some_and(|d| d.stuck || (d.busy >= DISK_BUSY && d.latency_ms >= DISK_SLOW_MS))
}

fn cpu_finding(e: &[Sample], now: f64) -> Finding {
    let total = weighted(e, |s| s.cpu);
    let mut text = format!("CPU was {total:.0}% busy for {}{}.", secs(e), ago(e, now));
    let who = leader(e, |s| &s.top_cpu).and_then(|(name, used, _)| {
        let share = used / total;
        let confidence = match share {
            0.7.. => Confidence::High,
            0.45.. => Confidence::Medium,
            _ => return None,
        };
        text += &format!(" {name} alone used {used:.0}%.");
        Some((name, aged(confidence, e, now)))
    });
    if who.is_none() {
        text += " No single program stood out.";
    }
    Finding { who, text }
}

fn memory_finding(e: &[Sample], now: f64) -> Finding {
    let last = &e[e.len() - 1];
    let ram = e.iter().any(ram_full);
    let paging = weighted(e, |s| s.hard_faults) >= PAGING;
    let mut text = if ram {
        let peak = e.iter().map(Sample::mem_percent).fold(0.0, f64::max);
        format!("Memory was {peak:.0}% full{}.", ago(e, now))
    } else {
        format!("Windows almost ran out of memory it can promise to programs{}.", ago(e, now))
    };
    if paging {
        text += " Programs had to wait while Windows moved memory from disk.";
    }
    let (list, size): (fn(&Sample) -> &Vec<Usage>, f64) = if ram {
        (|s| &s.top_ram, last.mem_total as f64)
    } else {
        (|s| &s.top_commit, last.commit_limit as f64)
    };
    let who = leader(e, list).and_then(|(name, used, second)| {
        let share = used / size;
        if share < 0.25 || used < 1.5 * second {
            return None;
        }
        let confidence = if paging && share >= 0.4 { Confidence::High } else { Confidence::Medium };
        text += &format!(" {name} was using {:.1} GB.", used / GB);
        Some((name, aged(confidence, e, now)))
    });
    if who.is_none() {
        text += " No single program stood out.";
    }
    Finding { who, text }
}

fn disk_finding(e: &[Sample], now: f64) -> Finding {
    let label = e.iter().rev().find_map(|s| s.disk.as_ref()).map_or("", |d| d.label.as_str());
    let mut text = if e.iter().any(|s| s.disk.as_ref().is_some_and(|d| d.stuck)) {
        format!("Disk {label} stopped answering{}.", ago(e, now))
    } else {
        let ms = weighted(e, |s| s.disk.as_ref().map_or(0.0, |d| d.latency_ms));
        format!(
            "Disk {label} was overloaded for {}{}, taking {ms:.0} ms per request.",
            secs(e),
            ago(e, now)
        )
    };
    // Windows mixes disk and other traffic in its per-program numbers, so the
    // program must explain most of both, and is never more than Medium.
    let disk = weighted(e, |s| s.disk.as_ref().map_or(0.0, |d| d.bytes_per_sec));
    let all = weighted(e, |s| s.io_total);
    let who = leader(e, |s| &s.top_io).and_then(|(name, used, _)| {
        if disk <= 0.0 || used < 0.5 * disk || used < 0.6 * all {
            return None;
        }
        text += &format!(" {name} was reading and writing the most ({:.0} MB/s).", used / 1e6);
        Some((name, aged(Confidence::Medium, e, now)))
    });
    if who.is_none() {
        text += " It is not clear which program caused it.";
    }
    Finding { who, text }
}

const GB: f64 = (1u64 << 30) as f64;

/// The most recent stretch of at least `min` seconds where `test` holds.
/// One reading that fails in the middle does not end the stretch.
fn episode(samples: &[Sample], min: f64, test: impl Fn(&Sample) -> bool) -> Option<&[Sample]> {
    let mut end = samples.len();
    while let Some(last) = samples[..end].iter().rposition(&test) {
        let mut first = last;
        while first > 0 {
            if test(&samples[first - 1]) {
                first -= 1;
            } else if first > 1 && test(&samples[first - 2]) {
                first -= 2;
            } else {
                break;
            }
        }
        let e = &samples[first..=last];
        if e.iter().filter(|s| test(s)).map(|s| s.dt).sum::<f64>() >= min {
            return Some(e);
        }
        end = first;
    }
    None
}

fn start(e: &[Sample]) -> f64 {
    e[0].t - e[0].dt
}

fn duration(e: &[Sample]) -> f64 {
    e.iter().map(|s| s.dt).sum()
}

fn weighted(e: &[Sample], value: impl Fn(&Sample) -> f64) -> f64 {
    e.iter().map(|s| value(s) * s.dt).sum::<f64>() / duration(e).max(0.001)
}

fn average(e: &[Sample], list: impl Fn(&Sample) -> &Vec<Usage>, name: &str) -> f64 {
    weighted(e, |s| list(s).iter().find(|u| &*u.name == name).map_or(0.0, |u| u.value))
}

/// The biggest user over the stretch, its average, and the runner-up's average.
fn leader(e: &[Sample], list: impl Fn(&Sample) -> &Vec<Usage>) -> Option<(String, f64, f64)> {
    let mut names: Vec<&str> = e.iter().flat_map(|s| list(s)).map(|u| &*u.name).collect();
    names.sort_unstable();
    names.dedup();
    let mut all: Vec<(&str, f64)> =
        names.into_iter().map(|n| (n, average(e, &list, n))).collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (name, used) = *all.first()?;
    Some((name.to_string(), used, all.get(1).map_or(0.0, |s| s.1)))
}

fn aged(c: Confidence, e: &[Sample], now: f64) -> Confidence {
    match c {
        _ if now - e[e.len() - 1].t <= RECENT => c,
        Confidence::High => Confidence::Medium,
        _ => Confidence::Low,
    }
}

fn secs(e: &[Sample]) -> String {
    format!("{:.0} seconds", duration(e))
}

fn ago(e: &[Sample], now: f64) -> String {
    let ago = now - e[e.len() - 1].t;
    if ago < 3.0 { String::new() } else { format!(", {ago:.0} seconds ago") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DiskUse;

    fn uses(list: &[(&str, f64)]) -> Vec<Usage> {
        list.iter().map(|(n, v)| Usage { name: (*n).into(), value: *v }).collect()
    }

    /// A quiet minute on a 16 GB PC, then changed by `edit(second, sample)`.
    fn minute(edit: impl Fn(usize, &mut Sample)) -> Vec<Sample> {
        let mut t = 1000.0;
        (0..60)
            .map(|i| {
                let mut s = Sample {
                    dt: 1.0,
                    cores: 8,
                    cpu: 5.0,
                    top_cpu: uses(&[("a.exe", 2.0), ("b.exe", 1.0)]),
                    mem_total: 16 << 30,
                    mem_avail: 8 << 30,
                    commit_total: 10 << 30,
                    commit_limit: 24 << 30,
                    top_ram: uses(&[("a.exe", 1.0 * GB), ("b.exe", 0.9 * GB)]),
                    top_commit: uses(&[("a.exe", 1.5 * GB), ("b.exe", 1.2 * GB)]),
                    disk: Some(DiskUse {
                        label: "C:".into(),
                        busy: 2.0,
                        latency_ms: 1.0,
                        bytes_per_sec: 1e5,
                        stuck: false,
                    }),
                    top_io: uses(&[("a.exe", 1e5)]),
                    io_total: 1.5e5,
                    ..Default::default()
                };
                edit(i, &mut s);
                t += s.dt;
                s.t = t;
                s
            })
            .collect()
    }

    fn slow_disk(s: &mut Sample) {
        s.disk = Some(DiskUse {
            label: "D:".into(),
            busy: 100.0,
            latency_ms: 180.0,
            bytes_per_sec: 8e7,
            stuck: false,
        });
    }

    fn culprit(name: &str, c: Confidence) -> Verdict {
        Verdict::Culprit(name.into(), c)
    }

    #[test]
    fn quiet_minute_is_not_sure() {
        let r = analyze(&minute(|_, _| {}));
        assert_eq!(r.verdict, Verdict::NotSure);
        assert_eq!(r.details, ["CPU, memory and disk all looked normal."]);
    }

    #[test]
    fn too_little_history_is_not_sure() {
        assert_eq!(analyze(&[]).verdict, Verdict::NotSure);
        let hot = minute(|_, s| {
            s.cpu = 100.0;
            s.top_cpu = uses(&[("hog.exe", 99.0)]);
        });
        assert_eq!(analyze(&hot[..3]).verdict, Verdict::NotSure);
    }

    #[test]
    fn one_program_filling_the_cpu() {
        let hog = |i: usize, s: &mut Sample, from, to| {
            if (from..to).contains(&i) {
                s.cpu = 99.0;
                s.top_cpu = uses(&[("hog.exe", 90.0), ("a.exe", 3.0)]);
            }
        };
        let r = analyze(&minute(|i, s| hog(i, s, 50, 58)));
        assert_eq!(r.verdict, culprit("hog.exe", Confidence::High));
        // The same thing long ago is weaker evidence.
        let r = analyze(&minute(|i, s| hog(i, s, 10, 20)));
        assert_eq!(r.verdict, culprit("hog.exe", Confidence::Medium));
        // A short burst is normal.
        let r = analyze(&minute(|i, s| hog(i, s, 55, 57)));
        assert_eq!(r.verdict, Verdict::NotSure);
    }

    #[test]
    fn busy_cpu_shared_by_many_blames_nobody() {
        let r = analyze(&minute(|i, s| {
            if i > 50 {
                s.cpu = 98.0;
                s.top_cpu = uses(&[("a.exe", 30.0), ("b.exe", 25.0), ("c.exe", 20.0)]);
            }
        }));
        assert_eq!(r.verdict, Verdict::NotSure);
        assert!(r.details[0].contains("No single program stood out"));
    }

    #[test]
    fn memory_hog_beats_the_busy_disk_it_causes() {
        let r = analyze(&minute(|i, s| {
            if i > 45 {
                s.mem_avail = 200 << 20;
                s.hard_faults = 4000.0;
                s.top_ram = uses(&[("leak.exe", 11.0 * GB), ("a.exe", 1.0 * GB)]);
                slow_disk(s);
                s.top_io = uses(&[("a.exe", 8e7)]);
                s.io_total = 9e7;
            }
        }));
        assert_eq!(r.verdict, culprit("leak.exe", Confidence::High));
        assert_eq!(r.details.len(), 2);
    }

    #[test]
    fn full_memory_without_a_clear_hog_blames_nobody() {
        let r = analyze(&minute(|i, s| {
            if i > 45 {
                s.mem_avail = 200 << 20;
                s.top_ram = uses(&[("a.exe", 5.0 * GB), ("b.exe", 4.5 * GB)]);
            }
        }));
        assert_eq!(r.verdict, Verdict::NotSure);
    }

    #[test]
    fn slow_disk_is_never_more_than_medium() {
        let r = analyze(&minute(|i, s| {
            if i > 50 {
                slow_disk(s);
                s.top_io = uses(&[("copy.exe", 8e7)]);
                s.io_total = 8.5e7;
            }
        }));
        assert_eq!(r.verdict, culprit("copy.exe", Confidence::Medium));
    }

    #[test]
    fn slow_disk_with_unexplained_traffic_blames_nobody() {
        let r = analyze(&minute(|i, s| {
            if i > 50 {
                slow_disk(s); // 80 MB/s, but programs account for almost nothing
            }
        }));
        assert_eq!(r.verdict, Verdict::NotSure);
    }

    #[test]
    fn busy_but_fast_disk_is_normal() {
        let r = analyze(&minute(|i, s| {
            if i > 50 {
                slow_disk(s);
                s.disk.as_mut().unwrap().latency_ms = 0.5;
            }
        }));
        assert_eq!(r.details, ["CPU, memory and disk all looked normal."]);
    }

    #[test]
    fn hung_program_without_pressure_has_no_known_cause() {
        let r = analyze(&minute(|i, s| {
            if i > 55 {
                s.hung = Some("game.exe".into());
            }
        }));
        assert_eq!(r.verdict, Verdict::Froze("game.exe".into()));
    }

    #[test]
    fn hung_program_blames_the_one_starving_it() {
        let r = analyze(&minute(|i, s| {
            if i > 48 {
                s.cpu = 100.0;
                s.top_cpu = uses(&[("hog.exe", 95.0)]);
            }
            if i > 54 {
                s.hung = Some("game.exe".into());
            }
        }));
        assert_eq!(r.verdict, culprit("hog.exe", Confidence::High));
        assert!(r.details[0].starts_with("game.exe stopped responding"));
    }

    #[test]
    fn pressure_long_before_the_freeze_is_not_blamed() {
        let r = analyze(&minute(|i, s| {
            if (5..15).contains(&i) {
                s.cpu = 100.0;
                s.top_cpu = uses(&[("hog.exe", 95.0)]);
            }
            if i > 50 {
                s.hung = Some("game.exe".into());
            }
        }));
        assert_eq!(r.verdict, Verdict::Froze("game.exe".into()));
    }

    #[test]
    fn whole_pc_stall_is_reported_without_a_guess() {
        let r = analyze(&minute(|i, s| {
            if i == 57 {
                s.dt = 7.0;
            }
        }));
        assert_eq!(r.verdict, Verdict::NotSure);
        assert!(r.details[0].contains("stalled for about 7 seconds"));
    }
}
