//! Turns the last minute of readings into an answer. A program is named only
//! when it clearly stands out; otherwise it says that there is no clear cause.

use crate::{
    events::{Event, Kind},
    heat::Heat,
    model::{Sample, Usage},
    names::part_of_windows,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    Low,
    Medium,
    High,
}

impl Confidence {
    pub fn text(self) -> &'static str {
        match self {
            Self::Low => "Low confidence",
            Self::Medium => "Medium confidence",
            Self::High => "High confidence",
        }
    }

    pub fn from_text(text: &str) -> Option<Self> {
        [Self::Low, Self::Medium, Self::High]
            .into_iter()
            .find(|c| c.text() == text)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// This program most likely caused it.
    Culprit(String, Confidence),
    /// This program froze, but nothing explains why.
    Froze(String),
    /// This game kept having short hitches, but nothing explains why.
    Stuttered(String),
    /// Windows wrote down that this program crashed.
    Crashed(String),
    /// Nothing froze and everything looked normal.
    Nothing,
    NotSure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Memory,
    Cpu,
    GraphicsMemory,
    Graphics,
    Disk,
    Network,
    Heat,
    /// The processor ran below its normal speed.
    Slowed,
    Stutter,
    Driver,
    Hardware,
    Crash,
    Shutdown,
    Unknown,
}

impl Cause {
    const ALL: [Self; 14] = [
        Self::Memory,
        Self::Cpu,
        Self::GraphicsMemory,
        Self::Graphics,
        Self::Disk,
        Self::Network,
        Self::Heat,
        Self::Slowed,
        Self::Stutter,
        Self::Driver,
        Self::Hardware,
        Self::Crash,
        Self::Shutdown,
        Self::Unknown,
    ];

    pub fn text(self) -> &'static str {
        match self {
            Self::Memory => "Memory",
            Self::Cpu => "CPU",
            Self::GraphicsMemory => "Graphics memory",
            Self::Graphics => "Graphics card",
            Self::Disk => "Disk",
            Self::Network => "Connection",
            Self::Heat => "Heat",
            Self::Slowed => "Slow processor",
            Self::Stutter => "Stutter, cause unknown",
            Self::Driver => "Graphics driver",
            Self::Hardware => "Hardware",
            Self::Crash => "Crash",
            Self::Shutdown => "Sudden shutdown",
            Self::Unknown => "Cause unknown",
        }
    }

    /// The answer when no single program is behind it.
    pub fn headline(self) -> Option<&'static str> {
        Some(match self {
            Self::Memory => "Memory was full",
            Self::Cpu => "The CPU was too busy",
            Self::GraphicsMemory => "Graphics memory was full",
            Self::Graphics => "The graphics card was fully used",
            Self::Disk => "The disk was too slow",
            Self::Slowed => "The processor slowed down",
            Self::Shutdown => "The PC shut down suddenly",
            _ => return None,
        })
    }

    pub fn from_text(text: &str) -> Option<Self> {
        if text == "Internet" {
            return Some(Self::Network); // from before 1.1
        }
        Self::ALL.into_iter().find(|c| c.text() == text)
    }
}

#[derive(Clone, Debug)]
pub struct Report {
    pub verdict: Verdict,
    pub cause: Cause,
    /// Short sentences with the evidence.
    pub details: Vec<String>,
    /// One thing the user could try.
    pub tip: Option<String>,
    /// The frozen program closed during the freeze or right after it.
    pub closed: bool,
    /// About how many seconds the freeze took. 0 when there was none.
    pub lasted: f64,
    /// The program that stopped responding, even if another one caused it.
    pub frozen: Option<String>,
}

impl Report {
    /// What to say next to a program that froze or stuttered.
    fn remark(&self) -> &'static str {
        match self.cause {
            Cause::Slowed => "The processor slowed down",
            _ => "No clear cause",
        }
    }

    /// A small heading, the main answer, and a remark.
    pub fn title(&self) -> (Option<&str>, &str, Option<&str>) {
        match &self.verdict {
            Verdict::Culprit(name, c) => (Some("Likely culprit"), name, Some(c.text())),
            Verdict::Froze(name) if self.closed => (Some("Froze, then closed"), name, None),
            Verdict::Froze(name) => (Some("Froze"), name, Some(self.remark())),
            Verdict::Stuttered(name) => (Some("Stuttered"), name, Some(self.remark())),
            Verdict::Crashed(name) => (Some("Crashed"), name, None),
            Verdict::Nothing => (None, "No freeze noticed", None),
            Verdict::NotSure => match self.cause.headline() {
                Some(headline) if self.cause == Cause::Shutdown => (None, headline, None),
                Some(headline) => {
                    (Some("What stood out"), headline, Some("No single program is behind it"))
                }
                // Nothing in particular froze, but there was a freeze.
                None if self.lasted > 0.0 => {
                    (Some("Froze"), "The whole PC", Some("No clear cause"))
                }
                None => (None, "No clear cause", None),
            },
        }
    }
}

/// Less history than this proves nothing.
const MIN_HISTORY: f64 = 5.0;
/// Pressure shorter than this is normal and not felt as a freeze.
const MIN_EPISODE: f64 = 2.5;
/// One reading is due every second. A gap this long means the PC stalled.
pub const STALL: f64 = 3.0;
/// Pressure that ended longer ago than this is weaker evidence.
const RECENT: f64 = 20.0;
/// Windows calls a program hung after it has not answered for this long.
const HUNG_AFTER: f64 = 5.0;
/// What caused it started before that, so look back further.
const HUNG_LOOKBACK: f64 = 8.0;
/// Closing this soon after a freeze has something to do with it.
const CLOSED_AFTER: f64 = 10.0;

const CPU_FULL: f64 = 90.0;
const COMMIT_FULL: f64 = 0.95;
const PAGING: f64 = 300.0; // hard faults per second
const DISK_BUSY: f64 = 90.0;
const DISK_SLOW_MS: f64 = 25.0;
const GPU_FULL: f64 = 95.0;
const VRAM_FULL: f64 = 0.95;
const HEAT_EPISODE: f64 = 3.0;
/// A processor with little to do slows down on purpose, so its speed only
/// counts when it is at least this busy.
pub const SPEED_MATTERS: f64 = 60.0;
/// Below this share of its normal speed something holds it back.
const SPEED_LOW: f64 = 80.0;
const SPEED_EPISODE: f64 = 3.0;
/// Fewer hitches than this in a minute are normal.
const HITCHES: u32 = 3;
const NET_EPISODE: f64 = 4.0;
const NET_SLOW_MS: f64 = 250.0;

struct Finding {
    cause: Cause,
    tip: Option<String>,
    who: Option<(String, Confidence)>,
    text: String,
}

/// Without what Windows wrote down.
pub fn analyze(samples: &[Sample]) -> Report {
    analyze_with(samples, &[])
}

/// About a PC that started again without having been shut down.
pub fn sudden_shutdown(code: u32) -> Report {
    let (detail, tip) = if code == 0 {
        (
            "The PC went off without shutting Windows down. That happens when the power fails, \
             when the power button is held, or when the PC froze completely."
                .to_string(),
            "Nothing, if you turned it off yourself. If it keeps happening, check the power \
             cable and whether the PC gets too hot.",
        )
    } else {
        (
            format!("Windows crashed with a blue screen, code 0x{code:X}."),
            "Once is nothing to worry about. If it keeps happening, install Windows updates and \
             the newest graphics driver, and search the web for the code.",
        )
    };
    Report {
        verdict: Verdict::NotSure,
        cause: Cause::Shutdown,
        details: vec![detail],
        tip: Some(tip.into()),
        closed: false,
        lasted: 0.0,
        frozen: None,
    }
}

pub fn analyze_with(samples: &[Sample], events: &[Event]) -> Report {
    let covered: f64 = samples.iter().map(|s| s.dt).sum();
    let Some(last) = samples.last().filter(|_| covered >= MIN_HISTORY) else {
        return Report {
            verdict: Verdict::NotSure,
            cause: Cause::Unknown,
            tip: None,
            closed: false,
            lasted: 0.0,
            frozen: None,
            details: vec!["It just started and has not seen enough yet.".into()],
        };
    };

    let hung = episode(samples, 0.0, |s| s.hung.is_some());
    let stall = samples
        .iter()
        .rposition(|s| s.dt >= STALL)
        .map(|i| &samples[i..=i]);

    // If we know when the freeze was, only pressure around that time counts.
    let around = [hung, stall]
        .into_iter()
        .flatten()
        .map(|e| (start(e) - HUNG_LOOKBACK, e[e.len() - 1].t))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
    let hitches = hitches(samples);
    let around = around.or(hitches.as_ref().map(|h| (h.from - MIN_EPISODE, h.to)));
    let relevant =
        |e: &&[Sample]| around.is_none_or(|(from, to)| e[e.len() - 1].t >= from && start(e) <= to);

    let memory = episode(samples, MIN_EPISODE, |s| ram_full(s) || commit_full(s));
    let cpu = episode(samples, MIN_EPISODE, |s| s.cpu >= CPU_FULL);
    let vram = episode(samples, MIN_EPISODE, vram_full);
    let gpu = episode(samples, MIN_EPISODE, |s| s.gpu_percent() >= GPU_FULL);
    // A program that loads while its window is frozen fills the card too. That is not the cause.
    let late = gpu.filter(relevant).is_some_and(|e| {
        hung.is_some_and(|h| {
            let began = start(h) - HUNG_AFTER;
            let before = |s: &Sample| (began - HUNG_LOOKBACK..=began).contains(&s.t);
            start(e) > began && !samples.iter().any(|s| before(s) && s.gpu_percent() >= GPU_FULL)
        })
    });
    let gpu = gpu.filter(|_| !late);
    let disk = episode(samples, MIN_EPISODE, disk_slow);
    let net = episode(samples, NET_EPISODE, net_bad);
    let heat = episode(samples, HEAT_EPISODE, |s| heat(s).is_some_and(|h| h.slowed));

    let slowed = episode(samples, SPEED_EPISODE, slowed);

    let noted = |test: fn(&Kind) -> bool| {
        /// Windows writes it down when it gave up waiting, or a little later.
        const AFTER: f64 = 10.0;
        events.iter().any(|e| {
            test(&e.kind) && around.is_none_or(|(from, to)| (from..=to + AFTER).contains(&e.t))
        })
    };
    let crash = events.iter().find_map(|e| match &e.kind {
        // Only what was in use. Something in the background is not felt.
        Kind::Crash { name, module } => samples
            .iter()
            .flat_map(|s| [&s.front, &s.hung, &s.closed])
            .flatten()
            .find(|used| used.eq_ignore_ascii_case(name))
            .map(|used| (used.to_string(), module.as_str())),
        _ => None,
    });

    // Memory first: running out of it also makes the CPU and disk busy.
    let mut findings: Vec<Finding> = [
        noted(|k| *k == Kind::DriverReset).then(driver_finding),
        noted(|k| *k == Kind::DiskTrouble).then(disk_error_finding),
        noted(|k| *k == Kind::Hardware).then(hardware_finding),
        memory.filter(relevant).map(|e| memory_finding(e, last.t)),
        // Before the CPU: being slow is also what makes it look busy.
        slowed.filter(relevant).map(|e| slowed_finding(e, last.t)),
        cpu.filter(relevant).map(|e| cpu_finding(e, last.t)),
        vram.filter(relevant).map(|e| vram_finding(e, last.t)),
        heat.filter(relevant).map(|e| heat_finding(e, last.t)),
        gpu.filter(relevant).map(|e| gpu_finding(e, last.t)),
        disk.filter(relevant).map(|e| disk_finding(e, last.t)),
        net.filter(relevant).map(|e| net_finding(e, last.t)),
    ]
    .into_iter()
    .flatten()
    .collect();
    // Stable sort: the most certain first, in the order above when equal.
    findings.sort_by_key(|f| std::cmp::Reverse(f.who.as_ref().map(|w| w.1)));

    let mut details = Vec::new();
    let frozen = hung.and_then(|e| e[e.len() - 1].hung.clone());
    let closed = hung.is_some_and(|e| {
        let end = e[e.len() - 1].t;
        samples
            .iter()
            .filter(|s| (0.0..=CLOSED_AFTER).contains(&(s.t - end)))
            .any(|s| s.closed.is_some() && s.closed == frozen)
    });
    if let (Some(name), Some(e)) = (&frozen, hung) {
        let then = if closed { " and then closed" } else { "" };
        details.push(format!(
            "{name} stopped responding for about {:.0} seconds{then}{}.",
            duration(e) + HUNG_AFTER,
            ago(e, last.t)
        ));
    }
    if let Some(e) = stall {
        details.push(format!(
            "The whole PC stalled for about {:.0} seconds{}.",
            e[0].dt,
            ago(e, last.t)
        ));
    }

    if let Some(h) = &hitches {
        details.push(format!(
            "{} stuttered {} times in the last minute, for up to {:.0} ms.",
            h.name, h.count, h.longest_ms
        ));
    }

    if let Some((name, module)) = &crash {
        let inside = match module.is_empty() || module.eq_ignore_ascii_case(name) {
            true => String::new(),
            false => format!(" in {module}"),
        };
        details.push(format!("Windows noted that {name} crashed{inside}."));
    }

    let culprit = findings.first().and_then(|f| f.who.clone());
    details.extend(findings.iter().map(|f| f.text.clone()));
    if findings.is_empty() {
        let mut normal = vec!["CPU", "memory"];
        if !late && samples.iter().any(|s| s.gpu.is_some()) {
            normal.push("graphics card");
        }
        if samples.iter().any(|s| s.net.is_some()) {
            normal.push("ping");
        }
        details.push(format!("{} and disk all looked normal.", normal.join(", ")));

        if let (Some(name), Some(e)) = (&frozen, hung)
            && average(e, |s| &s.top_cpu, name) * last.cores as f64 >= 80.0
        {
            details.push(format!(
                "{name} was keeping at least one CPU core busy meanwhile."
            ));
        }
    }
    if late {
        details.push("The graphics card only got busy after the freeze began, so it is not the cause.".into());
    }

    let nothing = frozen.is_none()
        && stall.is_none()
        && hitches.is_none()
        && crash.is_none()
        && findings.is_empty();
    let unexplained = match (&frozen, stall, &hitches) {
        _ if crash.is_some() => Cause::Crash,
        (None, None, Some(_)) => Cause::Stutter,
        _ => Cause::Unknown,
    };
    let cause = findings.first().map_or(unexplained, |f| f.cause);
    let mut tip = findings.first().and_then(|f| f.tip.clone());
    if nothing {
        tip = Some(
            "If it happened earlier, maximize the window and click that moment in a chart. \
             Very short stutters are not always noticed."
                .into(),
        );
    }
    if let (None, Some((name, module))) = (&tip, &crash) {
        tip = Some(if graphics_driver(module) {
            "It crashed inside the graphics driver, so install the newest one.".into()
        } else {
            format!("Open {name} again. If it keeps crashing, update it or repair its files.")
        });
    }
    if let (None, Some(name)) = (&tip, &frozen) {
        // Another program in front says nothing about the one that froze.
        let works_again = last.hung.is_none() && last.front.as_ref() == Some(name);
        tip = Some(if works_again {
            "It is working again. If this keeps happening, restart it or look for an update.".into()
        } else if part_of_windows(name) {
            "Give it a minute. If it does not come back, restart the PC.".into()
        } else {
            format!("Give {name} a minute. If it stays frozen, close it in Task Manager.")
        });
    }
    if let (None, Some(h)) = (&tip, &hitches) {
        tip = Some(format!(
            "A little of this while a game loads is normal. If it goes on, try a frame rate \
             limit or lower graphics settings in {}.",
            h.name
        ));
    }
    // Waiting for a program that is gone, or closing it, makes no sense.
    if let (true, Some(name)) = (closed && crash.is_none(), &frozen)
        && !part_of_windows(name)
        && culprit.as_ref().is_none_or(|(who, _)| **who == **name)
    {
        tip = Some(format!(
            "Nothing, if you were closing {name}: programs can freeze for a moment while \
             they close. If you were still using it, open it again and see if it comes back."
        ));
    }
    let lasted = match (hung, stall) {
        (Some(e), _) => duration(e) + HUNG_AFTER,
        (None, Some(e)) => e[0].dt,
        (None, None) => 0.0,
    };
    let frozen_name = frozen.as_ref().map(|name| name.to_string());
    let verdict = match (culprit, frozen, hitches) {
        (Some((name, confidence)), _, _) => Verdict::Culprit(name, confidence),
        (None, _, _) if crash.is_some() => {
            Verdict::Crashed(crash.map(|c| c.0).unwrap_or_default())
        }
        (None, Some(name), _) => Verdict::Froze(name.to_string()),
        (None, None, Some(h)) if stall.is_none() => Verdict::Stuttered(h.name),
        _ if nothing => Verdict::Nothing,
        _ => Verdict::NotSure,
    };
    Report {
        verdict,
        cause,
        details,
        tip,
        closed,
        lasted,
        frozen: frozen_name,
    }
}

/// When something was frozen, as start and end times of the readings.
pub fn frozen_times(samples: &[Sample]) -> Vec<(f64, f64)> {
    let mut times: Vec<(f64, f64)> = Vec::new();
    let mut was_hung = false;
    for s in samples {
        let hung = s.hung.is_some();
        if hung && was_hung {
            times.last_mut().unwrap().1 = s.t;
        } else if hung {
            times.push((s.t - s.dt - HUNG_AFTER, s.t));
        } else if s.dt >= STALL {
            times.push((s.t - s.dt, s.t));
        }
        was_hung = hung;
    }
    times
}

struct HitchSum {
    name: String,
    count: u32,
    longest_ms: f64,
    from: f64,
    to: f64,
}

/// The hitches of the game that had them last, if there were enough.
fn hitches(samples: &[Sample]) -> Option<HitchSum> {
    let mut own = samples.iter().filter(|s| s.hitches.count > 0);
    let last = own.next_back()?;
    let mut sum = HitchSum {
        name: last.front.as_deref()?.into(),
        count: last.hitches.count,
        longest_ms: last.hitches.longest_ms,
        from: last.t,
        to: last.t,
    };
    for s in own.rev().filter(|s| s.front == last.front) {
        sum.count += s.hitches.count;
        sum.longest_ms = sum.longest_ms.max(s.hitches.longest_ms);
        sum.from = s.t;
    }
    (sum.count >= HITCHES).then_some(sum)
}

fn heat(s: &Sample) -> Option<Heat> {
    s.gpu?.heat
}

pub fn ram_full(s: &Sample) -> bool {
    // Under 6% free, but never more than 1.5 GB, so big PCs are not "full" early.
    let limit = (s.mem_total as f64 * 0.06).min(1.5 * GB);
    s.mem_total > 0 && (s.mem_avail as f64) < limit
}

pub fn commit_full(s: &Sample) -> bool {
    s.commit_limit > 0 && s.commit_total as f64 >= COMMIT_FULL * s.commit_limit as f64
}

pub fn disk_slow(s: &Sample) -> bool {
    // A fast SSD can be 100% busy and still answer at once. Only slow counts.
    s.disk
        .as_ref()
        .is_some_and(|d| d.stuck || (d.busy >= DISK_BUSY && d.latency_ms >= DISK_SLOW_MS))
}

fn slowed(s: &Sample) -> bool {
    s.cpu >= SPEED_MATTERS && s.speed.is_some_and(|speed| speed < SPEED_LOW)
}

fn vram_full(s: &Sample) -> bool {
    s.gpu
        .is_some_and(|g| g.vram_total > 0.0 && g.vram_used >= VRAM_FULL * g.vram_total)
}

fn net_bad(s: &Sample) -> bool {
    s.net
        .is_some_and(|n| n.ms.is_none_or(|ms| ms >= NET_SLOW_MS))
}

/// Never suggests closing a part of Windows.
fn tip_for(name: &str, tip: impl FnOnce() -> String) -> String {
    match name {
        "Windows Defender" => "Windows Defender is probably scanning. Let it finish.".into(),
        "Windows Update installer" => "Windows is installing updates. Let it finish.".into(),
        _ if part_of_windows(name) => {
            "This is part of Windows, so do not close it. If it keeps happening, restart the PC."
                .into()
        }
        _ => tip(),
    }
}

fn driver_finding() -> Finding {
    Finding {
        cause: Cause::Driver,
        tip: Some(
            "Install the newest graphics driver. If you overclocked the card, undo that.".into(),
        ),
        who: Some(("Graphics driver".into(), Confidence::High)),
        text: "Windows noted that the graphics driver stopped answering and was restarted.".into(),
    }
}

fn disk_error_finding() -> Finding {
    Finding {
        cause: Cause::Disk,
        tip: Some(
            "Back up your files. Then check the cable, or try without USB drives.".into(),
        ),
        who: Some(("Disk errors".into(), Confidence::Medium)),
        text: "Windows noted errors while reading or writing a disk.".into(),
    }
}

fn hardware_finding() -> Finding {
    Finding {
        cause: Cause::Hardware,
        tip: Some(
            "If you overclocked the processor or memory, undo that. If it keeps happening, have \
             the PC checked."
                .into(),
        ),
        who: Some(("Hardware error".into(), Confidence::Medium)),
        text: "Windows noted an error in the processor, the memory or a part next to them.".into(),
    }
}

/// Files of the NVIDIA, AMD and Intel drivers that games load.
fn graphics_driver(module: &str) -> bool {
    let module = module.to_lowercase();
    ["nvwgf2", "nvoglv", "nvd3d", "nvlddmkm", "amdxx", "atidxx", "atio6", "amdvlk", "igd", "igc"]
        .iter()
        .any(|start| module.starts_with(start))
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
    let tip = match &who {
        Some((name, _)) => tip_for(name, || format!("Let {name} finish its work, or close it.")),
        None => "Close programs you are not using.".into(),
    };
    Finding {
        cause: Cause::Cpu,
        tip: Some(tip),
        who,
        text,
    }
}

fn memory_finding(e: &[Sample], now: f64) -> Finding {
    let last = &e[e.len() - 1];
    let ram = e.iter().any(ram_full);
    let paging = weighted(e, |s| s.hard_faults) >= PAGING;
    let mut text = if ram {
        let peak = e.iter().map(Sample::mem_percent).fold(0.0, f64::max);
        format!("Memory was {peak:.0}% full{}.", ago(e, now))
    } else {
        format!(
            "Windows almost ran out of memory it can promise to programs{}.",
            ago(e, now)
        )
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
        let confidence = if paging && share >= 0.4 {
            Confidence::High
        } else {
            Confidence::Medium
        };
        text += &format!(" {name} was using {:.1} GB.", used / GB);
        Some((name, aged(confidence, e, now)))
    });
    if who.is_none() {
        text += " No single program stood out.";
    }
    let tip = match &who {
        Some((name, _)) => tip_for(name, || match browser(name) {
            true => format!("Close some tabs in {name}."),
            false => format!("Save your work, then restart {name} to free its memory."),
        }),
        None => "Close programs you are not using.".into(),
    };
    Finding {
        cause: Cause::Memory,
        tip: Some(tip),
        who,
        text,
    }
}

pub fn browser(name: &str) -> bool {
    [
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "brave.exe",
        "opera.exe",
        "vivaldi.exe",
    ]
    .iter()
    .any(|b| name.eq_ignore_ascii_case(b))
}

/// The program in front for most of the stretch.
fn in_front(e: &[Sample]) -> Option<&str> {
    e[e.len() / 2].front.as_deref()
}

fn vram_finding(e: &[Sample], now: f64) -> Finding {
    let total = e
        .iter()
        .rev()
        .find_map(|s| s.gpu)
        .map_or(1.0, |g| g.vram_total);
    let mut text = format!("Graphics card memory was full{}.", ago(e, now));
    let who = leader(e, |s| &s.top_vram).and_then(|(name, used, second)| {
        if used < 0.4 * total || used < 1.5 * second {
            return None;
        }
        text += &format!(
            " {name} was using {:.1} of {:.0} GB.",
            used / GB,
            total / GB
        );
        Some((name, aged(Confidence::Medium, e, now)))
    });
    if who.is_none() {
        text += " No single program stood out.";
    }
    let tip = "In the game, lower the texture quality, and close other programs that draw a lot.";
    Finding {
        cause: Cause::GraphicsMemory,
        tip: Some(tip.into()),
        who,
        text,
    }
}

fn gpu_finding(e: &[Sample], now: f64) -> Finding {
    let total = weighted(e, Sample::gpu_percent);
    let mut text = format!(
        "The graphics card was {total:.0}% busy for {}{}.",
        secs(e),
        ago(e, now)
    );
    let mut tip = "Close programs that draw a lot, such as videos or games.".to_string();
    let who = leader(e, |s| &s.top_gpu).and_then(|(name, used, _)| {
        if used < 0.5 * total {
            return None;
        }
        text += &format!(" {name} used {used:.0}%.");
        if in_front(e) == Some(name.as_str()) {
            // Games use all of the card on purpose, so this proves nothing.
            text += " That is normal for many games, but it can feel like lag.";
            tip = format!("Try lower graphics settings or a frame rate limit in {name}.");
            return None;
        }
        tip = tip_for(&name, || format!("Close {name} while you play."));
        Some((name, aged(Confidence::Medium, e, now)))
    });
    Finding {
        cause: Cause::Graphics,
        tip: Some(tip),
        who,
        text,
    }
}

fn heat_finding(e: &[Sample], now: f64) -> Finding {
    let peak = e.iter().map(Sample::degrees).fold(0.0, f64::max);
    let text = format!(
        "The graphics card was too hot and slowed itself down for {}{}, at up to {peak:.0} °C.",
        secs(e),
        ago(e, now)
    );
    let tip = "Clean the dust out of the PC and give its fans room. A frame rate limit helps too.";
    let who = ("Graphics card heat".into(), aged(Confidence::Medium, e, now));
    Finding {
        cause: Cause::Heat,
        tip: Some(tip.into()),
        who: Some(who),
        text,
    }
}

/// Windows does not say why it slowed down, so this names no culprit.
fn slowed_finding(e: &[Sample], now: f64) -> Finding {
    let lowest = e.iter().filter_map(|s| s.speed).fold(f64::INFINITY, f64::min);
    let text = format!(
        "The processor had a lot to do, but ran at only {lowest:.0}% of its normal speed for {}{}.",
        secs(e),
        ago(e, now)
    );
    let tip = "Heat or saving power can cause this. Clean the dust out of the fans. On a laptop, \
               plug in the charger.";
    Finding {
        cause: Cause::Slowed,
        tip: Some(tip.into()),
        who: None,
        text,
    }
}

fn net_finding(e: &[Sample], now: f64) -> Finding {
    let lost: Vec<_> = e
        .iter()
        .filter_map(|s| s.net)
        .filter(|n| n.ms.is_none())
        .collect();
    let count = |ok| lost.iter().filter(|n| n.router_ok == Some(ok)).count();
    let (name, text, tip) = if lost.len() * 2 < e.len() {
        let peak = e.iter().filter_map(|s| s.net?.ms).fold(0.0, f64::max);
        (
            "Internet connection",
            format!("The ping was high{}, up to {peak:.0} ms.", ago(e, now)),
            "Pause downloads and uploads, or use a cable instead of Wi-Fi.",
        )
    } else if count(false) > count(true) {
        (
            "Router or Wi-Fi",
            format!("The router stopped answering{}.", ago(e, now)),
            "Move closer to the router, use a cable, or restart the router.",
        )
    } else if count(true) > 0 {
        (
            "Internet connection",
            format!(
                "The internet dropped{}, but your router was fine.",
                ago(e, now)
            ),
            "The problem is probably at your internet provider.",
        )
    } else {
        (
            "Internet connection",
            format!("The internet dropped{}.", ago(e, now)),
            "Check the router, then your internet provider.",
        )
    };
    let who = Some((name.to_string(), aged(Confidence::Medium, e, now)));
    Finding {
        cause: Cause::Network,
        tip: Some(tip.into()),
        who,
        text,
    }
}

fn disk_finding(e: &[Sample], now: f64) -> Finding {
    let stuck = e.iter().any(|s| s.disk.as_ref().is_some_and(|d| d.stuck));
    let label = e
        .iter()
        .rev()
        .find_map(|s| s.disk.as_ref())
        .map_or("", |d| d.label.as_str());
    let mut text = if stuck {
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
        text += &format!(
            " {name} was reading and writing the most ({:.0} MB/s).",
            used / 1e6
        );
        Some((name, aged(Confidence::Medium, e, now)))
    });
    if who.is_none() {
        text += " It is not clear which program caused it.";
    }
    let tip = match &who {
        _ if stuck => "Back up your files. A disk that stops answering may be failing.".into(),
        Some((name, _)) => tip_for(name, || format!("Let {name} finish, or pause it.")),
        None => "Wait for copies, downloads and updates to finish.".into(),
    };
    Finding {
        cause: Cause::Disk,
        tip: Some(tip),
        who,
        text,
    }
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
    weighted(e, |s| {
        list(s)
            .iter()
            .find(|u| &*u.name == name)
            .map_or(0.0, |u| u.value)
    })
}

/// The biggest user over the stretch, its average, and the runner-up's average.
pub(crate) fn leader(e: &[Sample], list: impl Fn(&Sample) -> &Vec<Usage>) -> Option<(String, f64, f64)> {
    let mut names: Vec<&str> = e.iter().flat_map(&list).map(|u| &*u.name).collect();
    names.sort_unstable();
    names.dedup();
    let mut all: Vec<(&str, f64)> = names
        .into_iter()
        .map(|n| (n, average(e, &list, n)))
        .collect();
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
    if ago < 3.0 {
        String::new()
    } else {
        format!(", {ago:.0} seconds ago")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiskUse, GpuUse, NetUse};

    fn uses(list: &[(&str, f64)]) -> Vec<Usage> {
        list.iter()
            .map(|(n, v)| Usage {
                name: (*n).into(),
                value: *v,
            })
            .collect()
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
    fn a_quiet_minute_had_no_freeze() {
        let r = analyze(&minute(|_, _| {}));
        assert_eq!(r.verdict, Verdict::Nothing);
        assert!(r.tip.unwrap().contains("earlier"));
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
        assert_eq!(r.verdict, Verdict::Nothing);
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
    fn a_program_that_froze_while_closing_needs_no_help() {
        let run = |gone: usize, name: &'static str| {
            analyze(&minute(|i, s| {
                if (30..38).contains(&i) {
                    s.hung = Some("game.exe".into());
                }
                if i == gone {
                    s.closed = Some(name.into());
                }
            }))
        };
        for gone in [38, 41] {
            let r = run(gone, "game.exe");
            assert_eq!(r.verdict, Verdict::Froze("game.exe".into()));
            assert!(r.closed);
            assert!(r.details[0].starts_with("game.exe stopped responding for about 13 seconds and then closed, "));
            assert!(r.tip.unwrap().starts_with("Nothing, if you were closing"));
        }
        // Closed much later, or something else closed: not related.
        for r in [run(55, "game.exe"), run(38, "other.exe")] {
            assert!(!r.closed);
            assert!(r.tip.unwrap().contains("Task Manager"));
        }
    }

    fn hitchy(s: &mut Sample, name: &str, count: u32) {
        s.front = Some(name.into());
        s.hitches.count = count;
        s.hitches.longest_ms = 180.0;
    }

    #[test]
    fn stutter_is_named_but_not_explained() {
        let r = analyze(&minute(|i, s| hitchy(s, "game.exe", (i % 10 == 0) as u32)));
        assert_eq!(r.verdict, Verdict::Stuttered("game.exe".into()));
        assert_eq!((r.cause, r.lasted), (Cause::Stutter, 0.0));
        assert!(r.details[0].contains("stuttered 6 times in the last minute, for up to 180 ms"));
        // Two hitches are normal.
        let r = analyze(&minute(|i, s| hitchy(s, "game.exe", (i % 30 == 0) as u32)));
        assert_eq!(r.verdict, Verdict::Nothing);
    }

    #[test]
    fn stutter_blames_the_program_that_caused_it() {
        let run = |from: usize| {
            analyze(&minute(|i, s| {
                hitchy(s, "game.exe", (40..50).contains(&i) as u32);
                if (from..from + 8).contains(&i) {
                    s.cpu = 99.0;
                    s.top_cpu = uses(&[("hog.exe", 90.0)]);
                }
            }))
        };
        assert_eq!(run(41).verdict, culprit("hog.exe", Confidence::High));
        assert_eq!(run(5).verdict, Verdict::Stuttered("game.exe".into()));
    }

    #[test]
    fn a_hot_graphics_card_is_blamed_only_when_it_slows_down() {
        let run = |slowed: bool| {
            analyze(&minute(|i, s| {
                s.gpu = Some(GpuUse {
                    busy: 80.0,
                    heat: Some(Heat {
                        degrees: 84.0,
                        slowed: slowed && i > 45,
                    }),
                    ..Default::default()
                });
            }))
        };
        let r = run(true);
        assert_eq!(r.verdict, culprit("Graphics card heat", Confidence::Medium));
        assert!(r.cause == Cause::Heat && r.details[0].contains("84 °C"));
        assert_eq!(run(false).verdict, Verdict::Nothing);
    }

    #[test]
    fn a_processor_that_slows_down_under_load_is_noticed() {
        let run = |cpu: f64, speed: Option<f64>, hung: bool, hog: f64| {
            analyze(&minute(|i, s| {
                if i > 45 {
                    (s.cpu, s.speed) = (cpu, speed);
                    s.top_cpu = uses(&[("hog.exe", hog)]);
                }
                if hung && i > 52 {
                    s.hung = Some("game.exe".into());
                }
            }))
        };
        let r = run(97.0, Some(55.0), false, 30.0);
        assert_eq!((&r.verdict, r.cause), (&Verdict::NotSure, Cause::Slowed));
        assert_eq!(r.title().1, "The processor slowed down");
        assert!(r.details[0].contains("only 55% of its normal speed"), "{:?}", r.details);

        let r = run(70.0, Some(55.0), true, 30.0);
        assert_eq!(r.title(), (Some("Froze"), "game.exe", Some("The processor slowed down")));
        assert!(r.tip.unwrap().contains("Heat"));

        // A program that takes everything is still the better answer.
        let r = run(97.0, Some(55.0), true, 90.0);
        assert_eq!(r.verdict, culprit("hog.exe", Confidence::High));
        assert!(r.details.iter().any(|d| d.contains("normal speed")));

        // Saving power while there is little to do, full speed, or not known.
        for (cpu, speed) in [(20.0, Some(40.0)), (70.0, Some(110.0)), (70.0, None)] {
            assert_eq!(run(cpu, speed, false, 10.0).verdict, Verdict::Nothing);
        }
    }

    #[test]
    fn does_not_say_wait_when_it_works_again() {
        let tip = |front: &'static str| {
            let r = analyze(&minute(|i, s| {
                s.front = Some(if i < 50 { "game.exe" } else { front }.into());
                if (40..45).contains(&i) {
                    s.hung = Some("game.exe".into());
                }
            }));
            r.tip.unwrap()
        };
        assert!(tip("game.exe").starts_with("It is working again"));
        assert!(tip("other.exe").contains("a minute"));
    }

    #[test]
    fn knows_when_and_how_long_it_froze() {
        let minute = minute(|i, s| {
            if (30..38).contains(&i) {
                s.hung = Some("game.exe".into());
            }
            if i == 50 {
                s.dt = 7.0;
            }
        });
        let r = analyze(&minute);
        assert_eq!((r.lasted, r.frozen.as_deref()), (13.0, Some("game.exe")));
        assert_eq!(frozen_times(&minute), [(1025.0, 1038.0), (1050.0, 1057.0)]);
        assert_eq!(frozen_times(&minute[..20]), []);
    }

    #[test]
    fn a_closed_program_does_not_hide_the_one_starving_it() {
        let run = |hog: &'static str| {
            analyze(&minute(|i, s| {
                if (45..56).contains(&i) {
                    s.cpu = 100.0;
                    s.top_cpu = uses(&[(hog, 95.0)]);
                }
                if (50..56).contains(&i) {
                    s.hung = Some("game.exe".into());
                }
                if i == 56 {
                    s.closed = Some("game.exe".into());
                }
            }))
        };
        let r = run("hog.exe");
        assert_eq!(r.verdict, culprit("hog.exe", Confidence::High));
        assert!(r.tip.unwrap().contains("hog.exe"));
        let r = run("game.exe");
        assert_eq!(r.verdict, culprit("game.exe", Confidence::High));
        assert!(r.tip.unwrap().starts_with("Nothing, if you were closing"));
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

    fn busy_card(s: &mut Sample, front: &str) {
        s.front = Some(front.into());
        s.gpu = Some(GpuUse {
            busy: 99.0,
            vram_used: 4.0 * GB,
            vram_total: 12.0 * GB,
            heat: None,
        });
        s.top_gpu = uses(&[("render.exe", 90.0), ("dwm", 5.0)]);
    }

    #[test]
    fn background_program_filling_the_graphics_card() {
        let r = analyze(&minute(|i, s| {
            if i > 50 {
                busy_card(s, "game.exe");
            }
        }));
        assert_eq!(r.verdict, culprit("render.exe", Confidence::Medium));
        assert_eq!(r.cause, Cause::Graphics);
    }

    #[test]
    fn a_game_using_the_whole_graphics_card_is_not_blamed() {
        let r = analyze(&minute(|i, s| {
            if i > 50 {
                busy_card(s, "render.exe");
            }
        }));
        assert_eq!(r.verdict, Verdict::NotSure);
        assert!(r.details[0].contains("normal for many games"));
    }

    #[test]
    fn a_card_that_got_busy_after_the_freeze_began_is_not_the_cause() {
        let run = |busy: usize| {
            analyze(&minute(|i, s| {
                if i >= busy {
                    busy_card(s, "render.exe");
                }
                if i >= 30 {
                    s.hung = Some("render.exe".into());
                }
            }))
        };
        let late = run(40);
        assert_eq!((late.verdict, late.cause), (Verdict::Froze("render.exe".into()), Cause::Unknown));
        assert!(late.details.iter().any(|d| d.contains("after the freeze began")));
        assert!(!late.details.iter().any(|d| d.contains("graphics card") && d.contains("normal")));
        // It was already full when the window stopped answering.
        let early = run(20);
        assert_eq!(early.cause, Cause::Graphics);
        assert!(!early.details.iter().any(|d| d.contains("after the freeze began")));
    }

    #[test]
    fn full_graphics_memory() {
        let full = |total: f64| {
            analyze(&minute(|i, s| {
                if i > 50 {
                    let (vram_used, vram_total) = (11.8 * GB, total);
                    s.gpu = Some(GpuUse {
                        busy: 60.0,
                        vram_used,
                        vram_total,
                        heat: None,
                    });
                    s.top_vram = uses(&[("game.exe", 9.0 * GB), ("chrome.exe", 1.0 * GB)]);
                }
            }))
        };
        assert_eq!(
            full(12.0 * GB).verdict,
            culprit("game.exe", Confidence::Medium)
        );
        assert_eq!(full(0.0).verdict, Verdict::Nothing); // size unknown
    }

    #[test]
    fn internet_problems_say_where() {
        let with = |net: NetUse| {
            analyze(&minute(|i, s| {
                s.net = Some(NetUse {
                    ms: Some(15.0),
                    router_ok: Some(true),
                });
                if (45..55).contains(&i) {
                    s.net = Some(net);
                }
            }))
        };
        let r = with(NetUse {
            ms: None,
            router_ok: Some(true),
        });
        assert_eq!(
            r.verdict,
            culprit("Internet connection", Confidence::Medium)
        );
        let r = with(NetUse {
            ms: None,
            router_ok: Some(false),
        });
        assert_eq!(r.verdict, culprit("Router or Wi-Fi", Confidence::Medium));
        let r = with(NetUse {
            ms: Some(400.0),
            router_ok: Some(true),
        });
        assert!(r.details[0].contains("up to 400 ms"));
        let r = with(NetUse {
            ms: Some(60.0),
            router_ok: Some(true),
        });
        assert_eq!(
            r.details,
            ["CPU, memory, ping and disk all looked normal."]
        );
    }

    #[test]
    fn never_suggests_closing_windows() {
        let r = analyze(&minute(|i, s| {
            if i > 50 {
                s.cpu = 99.0;
                s.top_cpu = uses(&[("Windows service: Themes", 95.0)]);
            }
        }));
        assert!(r.tip.unwrap().contains("do not close it"));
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

    fn noted(t: f64, kind: Kind) -> [Event; 1] {
        [Event { t, kind }]
    }

    #[test]
    fn what_windows_noted_explains_a_freeze() {
        let frozen = minute(|i, s| {
            if (30..38).contains(&i) {
                s.hung = Some("game.exe".into());
            }
        });
        let r = analyze_with(&frozen, &noted(1036.0, Kind::DriverReset));
        assert_eq!(r.verdict, culprit("Graphics driver", Confidence::High));
        assert_eq!(r.cause, Cause::Driver);
        // Long before the freeze it has nothing to do with it.
        let r = analyze_with(&frozen, &noted(1005.0, Kind::DriverReset));
        assert_eq!(r.verdict, Verdict::Froze("game.exe".into()));
        let r = analyze_with(&frozen, &noted(1040.0, Kind::DiskTrouble));
        assert_eq!((r.verdict, r.cause), (culprit("Disk errors", Confidence::Medium), Cause::Disk));
    }

    #[test]
    fn a_crash_counts_only_for_the_program_in_use() {
        let quiet = minute(|_, s| s.front = Some("game.exe".into()));
        let run = |name: &str, module: &str| {
            let (name, module) = (name.into(), module.into());
            analyze_with(&quiet, &noted(1050.0, Kind::Crash { name, module }))
        };
        let r = run("Game.exe", "nvwgf2umx.dll");
        assert_eq!((r.verdict, r.cause), (Verdict::Crashed("game.exe".into()), Cause::Crash));
        assert!(r.tip.unwrap().contains("graphics driver"));
        assert!(run("game.exe", "game.exe").tip.unwrap().starts_with("Open game.exe again"));
        assert_eq!(run("other.exe", "").verdict, Verdict::Nothing);
    }

    #[test]
    fn says_what_stood_out_when_no_program_is_to_blame() {
        let r = analyze(&minute(|i, s| {
            if i > 50 {
                s.cpu = 98.0;
            }
        }));
        assert_eq!(r.title().1, "The CPU was too busy");
        let r = analyze(&minute(|i, s| s.dt = if i == 57 { 7.0 } else { 1.0 }));
        assert_eq!(r.title(), (Some("Froze"), "The whole PC", Some("No clear cause")));
        assert!(sudden_shutdown(0x116).details[0].contains("0x116"));
        assert_eq!(sudden_shutdown(0).title().1, "The PC shut down suddenly");
        assert_eq!(Cause::from_text("Internet"), Some(Cause::Network));
    }
}
