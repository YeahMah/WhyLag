//! Keeps the full answer for each past freeze, one small text file each, so it
//! can be opened again from History.

use crate::{
    analyze::{Cause, Confidence, Report, SPEED_MATTERS, Verdict},
    log::folder,
    heat::Heat,
    model::{DiskUse, GpuUse, NetUse, Sample, Usage},
    stutter::Hitches,
};
use std::{fmt::Write, fs, path::PathBuf};

const FIRST_LINE: &str = "whylag report 1";
/// The oldest are removed first. One is about 4 KB.
const KEEP: usize = 100;

fn reports() -> Option<PathBuf> {
    let folder = folder()?.join("reports");
    fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// When each saved freeze happened, oldest first.
pub fn list() -> Vec<u64> {
    let files = reports().and_then(|f| fs::read_dir(f).ok());
    let mut times: Vec<u64> = files
        .into_iter()
        .flatten()
        .filter_map(|f| f.ok()?.file_name().to_str()?.strip_suffix(".txt")?.parse().ok())
        .collect();
    times.sort_unstable();
    times
}

pub fn save(time: u64, report: &Report, samples: &[Sample]) {
    let Some(folder) = reports() else { return };
    let _ = fs::write(folder.join(format!("{time}.txt")), to_text(report, samples));
    let times = list();
    for old in &times[..times.len().saturating_sub(KEEP)] {
        remove(*old);
    }
}

pub fn load(time: u64) -> Option<(Report, Vec<Sample>)> {
    from_text(&raw(time)?)
}

/// The file as it is.
pub fn raw(time: u64) -> Option<String> {
    fs::read_to_string(reports()?.join(format!("{time}.txt"))).ok()
}

/// The biggest users during the minute, and readings that no chart shows. Only
/// an exported file needs them, to find out why an answer was wrong.
fn evidence(samples: &[Sample]) -> String {
    const SHOWN: usize = 3;
    type List = fn(&Sample) -> &Vec<Usage>;
    let lists: [(&str, List); 5] = [
        ("cpu", |s| &s.top_cpu),
        ("memory", |s| &s.top_ram),
        ("graphics", |s| &s.top_gpu),
        ("graphics memory", |s| &s.top_vram),
        ("disk", |s| &s.top_io),
    ];
    let mut out = String::new();
    for (what, list) in lists {
        // The highest of each program, not the average, so short peaks count.
        let mut most: Vec<(&str, f64)> = Vec::new();
        for u in samples.iter().flat_map(list) {
            match most.iter_mut().find(|m| m.0 == &*u.name) {
                Some(m) => m.1 = m.1.max(u.value),
                None => most.push((&u.name, u.value)),
            }
        }
        most.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (name, value) in most.into_iter().take(SHOWN) {
            let name = name.replace(['\t', '\r', '\n'], " ");
            let _ = writeln!(out, "top\t{what}\t{value:.1}\t{name}");
        }
    }
    let peak = |value: fn(&Sample) -> f64| samples.iter().map(value).fold(0.0, f64::max);
    let others = [
        ("hard faults per second", peak(|s| s.hard_faults)),
        ("disk ms per request", peak(|s| s.disk.as_ref().map_or(0.0, |d| d.latency_ms))),
        ("promised memory %", peak(|s| 100.0 * s.commit_total as f64 / s.commit_limit.max(1) as f64)),
        ("longest stutter ms", peak(|s| s.hitches.longest_ms)),
    ];
    for (what, value) in others {
        let _ = writeln!(out, "peak\t{what}\t{value:.1}");
    }
    let speeds = samples.iter().filter(|s| s.cpu >= SPEED_MATTERS).filter_map(|s| s.speed);
    if let Some(lowest) = speeds.reduce(f64::min) {
        let _ = writeln!(out, "low\tbusy processor speed %\t{lowest:.1}");
    }
    out
}

/// Forgets everything before this time.
pub fn prune(before: u64) {
    list().into_iter().filter(|t| *t < before).for_each(remove);
}

pub fn clear() {
    list().into_iter().for_each(remove);
}

fn remove(time: u64) {
    if let Some(folder) = reports() {
        let _ = fs::remove_file(folder.join(format!("{time}.txt")));
    }
}

fn to_text(report: &Report, samples: &[Sample]) -> String {
    let clean = |s: &str| s.replace(['\t', '\r', '\n'], " ");
    let mut out = format!("{FIRST_LINE}\n");
    let (kind, name) = match &report.verdict {
        Verdict::Culprit(name, c) => (c.text(), name.as_str()),
        Verdict::Froze(name) => ("Froze", name.as_str()),
        Verdict::Stuttered(name) => ("Stuttered", name.as_str()),
        Verdict::Crashed(name) => ("Crashed", name.as_str()),
        Verdict::Nothing => ("Nothing", ""),
        Verdict::NotSure => ("Not sure", ""),
    };
    let _ = writeln!(out, "verdict\t{kind}\t{}", clean(name));
    let _ = writeln!(out, "cause\t{}", report.cause.text());
    let _ = writeln!(out, "closed\t{}", report.closed as u8);
    let _ = writeln!(out, "lasted\t{:.1}", report.lasted);
    if let Some(name) = &report.frozen {
        let _ = writeln!(out, "frozen\t{}", clean(name));
    }
    for line in &report.details {
        let _ = writeln!(out, "detail\t{}", clean(line));
    }
    if let Some(tip) = &report.tip {
        let _ = writeln!(out, "tip\t{}", clean(tip));
    }
    if !samples.is_empty() {
        out += &evidence(samples);
    }
    // Only what the charts need. "-" stands for "not known".
    let part = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.1}"));
    for s in samples {
        let _ = writeln!(
            out,
            "sample\t{:.2}\t{:.2}\t{:.1}\t{:.1}\t{}\t{}\t{}\t{}\t{}\t{}",
            s.t,
            s.dt,
            s.cpu,
            s.mem_percent(),
            part(s.gpu.map(|g| g.busy)),
            part(s.disk.as_ref().map(|d| d.busy)),
            s.net.map_or("-".into(), |n| n.ms.map_or("none".into(), |ms| format!("{ms:.1}"))),
            s.hung.is_some() as u8,
            part(s.gpu.and_then(|g| g.heat).map(|h| h.degrees)),
            s.hitches.count,
        );
    }
    out
}

fn from_text(text: &str) -> Option<(Report, Vec<Sample>)> {
    let mut lines = text.lines();
    if lines.next()? != FIRST_LINE {
        return None;
    }
    let mut report = Report {
        verdict: Verdict::NotSure,
        cause: Cause::Unknown,
        details: Vec::new(),
        tip: None,
        closed: false,
        lasted: 0.0,
        frozen: None,
    };
    let mut samples = Vec::new();
    for (key, rest) in lines.filter_map(|l| l.split_once('\t')) {
        match key {
            "verdict" => {
                let (kind, name) = rest.split_once('\t')?;
                report.verdict = match kind {
                    "Froze" => Verdict::Froze(name.into()),
                    "Stuttered" => Verdict::Stuttered(name.into()),
                    "Crashed" => Verdict::Crashed(name.into()),
                    "Nothing" => Verdict::Nothing,
                    "Not sure" => Verdict::NotSure,
                    _ => Verdict::Culprit(name.into(), Confidence::from_text(kind)?),
                };
            }
            "cause" => report.cause = Cause::from_text(rest)?,
            "closed" => report.closed = rest == "1",
            "lasted" => report.lasted = number(rest)?,
            "frozen" => report.frozen = Some(rest.into()),
            "detail" => report.details.push(rest.into()),
            "tip" => report.tip = Some(rest.into()),
            "sample" => samples.push(sample(rest)?),
            _ => {} // from a newer version
        }
    }
    Some((report, samples))
}

fn number(text: &str) -> Option<f64> {
    text.parse().ok().filter(|v: &f64| v.is_finite())
}

fn sample(line: &str) -> Option<Sample> {
    let parts: Vec<&str> = line.split('\t').collect();
    let get = |i: usize| number(parts.get(i)?);
    const TOTAL: u64 = 1 << 30;
    Some(Sample {
        t: get(0)?,
        dt: get(1)?,
        cpu: get(2)?,
        mem_total: TOTAL,
        mem_avail: (TOTAL as f64 * (1.0 - get(3)? / 100.0)) as u64,
        gpu: get(4).map(|busy| GpuUse {
            busy,
            heat: get(8).map(|degrees| Heat {
                degrees,
                slowed: false,
            }),
            ..Default::default()
        }),
        disk: get(5).map(|busy| DiskUse {
            busy,
            ..Default::default()
        }),
        net: (*parts.get(6)? != "-").then(|| NetUse {
            ms: get(6),
            router_ok: None,
        }),
        // Reports from 0.4.0 end before the temperature.
        hitches: Hitches {
            count: get(9).unwrap_or(0.0) as u32,
            longest_ms: 0.0,
        },
        hung: (*parts.get(7)? == "1").then(|| "".into()),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_survive_a_round_trip() {
        let report = Report {
            verdict: Verdict::Culprit("my game.exe".into(), Confidence::High),
            cause: Cause::Cpu,
            details: vec!["one\ttwo".into(), "three".into()],
            tip: Some("Wait.".into()),
            closed: true,
            lasted: 8.0,
            frozen: Some("other.exe".into()),
        };
        let full = Sample {
            t: 12.5,
            dt: 1.0,
            cpu: 61.5,
            speed: Some(72.0),
            mem_total: 1000,
            mem_avail: 620,
            gpu: Some(GpuUse {
                busy: 87.0,
                heat: Some(Heat {
                    degrees: 71.0,
                    slowed: true,
                }),
                ..Default::default()
            }),
            net: Some(NetUse {
                ms: None,
                router_ok: None,
            }),
            hung: Some("other.exe".into()),
            top_cpu: vec![Usage { name: "my game.exe".into(), value: 55.5 }],
            hitches: Hitches {
                count: 3,
                longest_ms: 120.0,
            },
            ..Default::default()
        };
        let empty = Sample {
            t: 13.5,
            dt: 1.0,
            ..Default::default()
        };
        let text = to_text(&report, &[full, empty]);
        assert!(text.contains("top\tcpu\t55.5\tmy game.exe\n"));
        assert!(text.contains("peak\tlongest stutter ms\t120.0\n"));
        assert!(text.contains("low\tbusy processor speed %\t72.0\n"));
        let (r, s) = from_text(&text).unwrap();
        assert_eq!(r.verdict, report.verdict);
        assert_eq!((r.cause, r.closed, r.lasted), (Cause::Cpu, true, 8.0));
        assert_eq!(r.details, ["one two", "three"]);
        assert_eq!((r.tip, r.frozen), (report.tip, report.frozen));
        assert_eq!((s[0].t, s[0].cpu, s[0].gpu_percent()), (12.5, 61.5, 87.0));
        assert!((s[0].mem_percent() - 38.0).abs() < 0.1);
        assert_eq!((s[0].degrees(), s[0].hitches.count), (71.0, 3));
        assert!(s[0].hung.is_some() && s[0].disk.is_none());
        assert!(s[0].net.unwrap().ms.is_none());
        assert!(s[1].hung.is_none() && s[1].gpu.is_none() && s[1].net.is_none());
    }

    #[test]
    fn reads_reports_from_0_4_0() {
        let (_, s) = from_text(&format!(
            "{FIRST_LINE}\nsample\t5.00\t1.00\t7.0\t25.0\t3.0\t1.0\t-\t0"
        ))
        .unwrap();
        assert_eq!((s[0].cpu, s[0].degrees(), s[0].hitches.count), (7.0, 0.0, 0));
    }

    #[test]
    fn damaged_reports_are_ignored() {
        assert!(from_text("").is_none());
        assert!(from_text("something else\ncause\tCPU").is_none());
        assert!(from_text(&format!("{FIRST_LINE}\nsample\t1\tx")).is_none());
        assert!(from_text(&format!("{FIRST_LINE}\nsample\t1\tNaN\t3")).is_none());
    }
}
