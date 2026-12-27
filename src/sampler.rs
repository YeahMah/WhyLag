//! Takes one cheap reading of the whole machine at a time. One query returns
//! every process, so no other process is ever opened.

use crate::{
    analyze::{STALL, browser, disk_slow, ram_full},
    apps,
    days::Tracker,
    disk::Disks,
    games::{GameWatch, Session},
    gpu::Gpu,
    log,
    model::{GpuUse, Program, Sample, Usage},
    names,
    net::Net,
    speed::Speed,
    stutter::{Recent, Stutter},
};
use std::{
    collections::{HashMap, VecDeque},
    ffi::c_void,
    mem::{size_of, transmute},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS},
    Win32::{
        Foundation::{FILETIME, HWND, RECT, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{
                GetCurrentThread, GetSystemTimes, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
            },
            WindowsProgramming::QueryUnbiasedInterruptTime,
        },
        UI::WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
            IsHungAppWindow,
        },
    },
    core::{s, w},
};

/// Seconds of history kept, in memory only.
pub const HISTORY_SECS: f64 = 600.0;
/// Seconds that a report looks at.
pub const REPORT_SECS: f64 = 60.0;
const INTERVAL: Duration = Duration::from_secs(1);
const TOP: usize = 5;
/// The list of programs is right for this many, whatever it is sorted by.
pub const LISTED: usize = 8;
/// A program in front that uses this much of the graphics card is a game.
const GAME_GPU: f64 = 20.0;

pub type History = Arc<Mutex<VecDeque<Sample>>>;

/// SYSTEM_PROCESS_INFORMATION as 64-bit Windows lays it out.
#[repr(C)]
struct ProcessInfo {
    next_entry: u32,
    threads: u32,
    private_working_set: i64,
    hard_faults: u32,
    threads_peak: u32,
    cycles: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UNICODE_STRING,
    base_priority: i32,
    pid: usize,
    parent_pid: usize,
    handles: u32,
    session: u32,
    key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    quotas: [usize; 4],
    pagefile: usize,
    peak_pagefile: usize,
    private_bytes: usize,
    operations: [i64; 3],
    read_bytes: i64,
    write_bytes: i64,
    other_bytes: i64,
}
const _: () = assert!(size_of::<ProcessInfo>() == 256);
const SYSTEM_PROCESS_INFORMATION: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(5);

/// Last seen counters of one process.
struct Seen {
    create_time: i64,
    cpu: i64,
    io: i64,
    faults: u32,
    name: Arc<str>,
    round: u32,
    /// More tries to learn the name of a service that is still starting.
    retries: u8,
}

#[derive(Default, Clone, Copy)]
struct Totals {
    cpu: f64,
    ram: f64,
    commit: f64,
    io: f64,
    gpu: f64,
    vram: f64,
}

pub struct Sampler {
    buffer: Vec<u64>,
    seen: HashMap<u32, Seen>,
    totals: HashMap<Arc<str>, Totals>,
    disks: Disks,
    round: u32,
    last_t: f64,
    last_cpu: (u64, u64),
    cores: u32,
    front: Option<Arc<str>>,
    /// The process that last stopped responding: PID, start time and name.
    last_hung: Option<(u32, i64, Arc<str>)>,
    gpu: Gpu,
    speed: Speed,
    net: Net,
    stutter: Stutter,
    ghost: Option<unsafe extern "system" fn(HWND) -> HWND>,
}

impl Sampler {
    pub fn new(net: Net, stutter: Stutter) -> Self {
        // When a program hangs, Windows puts a stand-in "ghost" window over
        // it. This finds the real window; without it we just skip the ghost.
        let ghost = unsafe {
            GetModuleHandleW(w!("user32.dll"))
                .ok()
                .and_then(|m| GetProcAddress(m, s!("HungWindowFromGhostWindow")))
                .map(|f| transmute::<_, unsafe extern "system" fn(HWND) -> HWND>(f))
        };
        let mut sampler = Self {
            buffer: vec![0; 64 * 1024],
            seen: HashMap::new(),
            totals: HashMap::new(),
            disks: Disks::default(),
            round: 0,
            last_t: 0.0,
            last_cpu: (0, 0),
            cores: std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
            front: None,
            last_hung: None,
            gpu: Gpu::start(),
            speed: Speed::start(),
            net,
            stutter,
            ghost,
        };
        sampler.sample(); // the first reading is only a starting point
        sampler
    }

    pub fn sample(&mut self) -> Sample {
        let t = now();
        let dt = (t - self.last_t).max(0.001);
        self.last_t = t;

        let (idle, total) = cpu_times();
        let (idle_delta, total_delta) = (
            idle.saturating_sub(self.last_cpu.0) as f64,
            total.saturating_sub(self.last_cpu.1) as f64,
        );
        self.last_cpu = (idle, total);

        let mut out = Sample {
            t,
            dt,
            cores: self.cores,
            cpu: if total_delta > 0.0 {
                (100.0 * (1.0 - idle_delta / total_delta)).clamp(0.0, 100.0)
            } else {
                0.0
            },
            ..Default::default()
        };

        let mut memory = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
            out.mem_total = memory.ullTotalPhys;
            out.mem_avail = memory.ullAvailPhys;
            out.commit_limit = memory.ullTotalPageFile;
            out.commit_total = memory
                .ullTotalPageFile
                .saturating_sub(memory.ullAvailPageFile);
        }

        if self.query_processes() {
            self.read_processes(&mut out, total_delta);
            out.closed = self.hung_closed();
        }
        out.disk = self.disks.sample();
        out.net = self.net.latest();
        out.speed = self.speed.latest();
        out.hitches = self.stutter.take();
        self.look_at_front(&mut out);
        out
    }

    /// Whether a program with this name runs.
    fn running(&self, name: &str) -> bool {
        self.totals.contains_key(name)
    }

    fn query_processes(&mut self) -> bool {
        loop {
            let mut needed = 0;
            let bytes = (self.buffer.len() * 8) as u32;
            let status = unsafe {
                NtQuerySystemInformation(
                    SYSTEM_PROCESS_INFORMATION,
                    self.buffer.as_mut_ptr() as *mut c_void,
                    bytes,
                    &mut needed,
                )
            };
            if status != STATUS_INFO_LENGTH_MISMATCH {
                return status.is_ok();
            }
            // A little spare room for processes that start meanwhile.
            let size = needed.max(bytes) as usize + 64 * 1024;
            self.buffer = vec![0; size / 8];
        }
    }

    fn read_processes(&mut self, out: &mut Sample, cpu_elapsed: f64) {
        let first = self.round == 0;
        self.round = self.round.wrapping_add(1).max(1);
        self.totals.clear();
        let gpu = self.gpu.latest();
        let mut services = None;
        let mut faults = 0u64;
        let mut entry = self.buffer.as_ptr() as *const u8;
        loop {
            // SAFETY: Windows filled the buffer with a chain of these, each 8-aligned.
            let p = unsafe { &*(entry as *const ProcessInfo) };
            let pid = p.pid as u32;
            if pid != 0 {
                let cpu = p.user_time + p.kernel_time;
                let io = p.read_bytes + p.write_bytes;
                let round = self.round;
                let (mut old_cpu, mut old_io, mut old_faults) = (0, 0, 0);
                let name = match self.seen.get_mut(&pid) {
                    Some(s) if s.create_time == p.create_time => {
                        (old_cpu, old_io, old_faults) = (s.cpu, s.io, s.faults);
                        if s.retries > 0 {
                            s.retries -= 1;
                            let list = services.get_or_insert_with(names::services);
                            if let Some(name) = list.get(&pid) {
                                s.name = name.clone();
                                s.retries = 0;
                            }
                        }
                        (s.cpu, s.io, s.faults, s.round) = (cpu, io, p.hard_faults, round);
                        s.name.clone()
                    }
                    _ => {
                        let (name, retries) = match display_name(pid, &p.image_name) {
                            Some(name) => (name, 0),
                            // Every Windows service runs as svchost.exe. Adding them
                            // up would blame services that have nothing in common.
                            None => match services.get_or_insert_with(names::services).get(&pid) {
                                Some(name) => (name.clone(), 0),
                                None => (format!("Windows service (PID {pid})").into(), 3),
                            },
                        };
                        apps::saw(pid, &name);
                        self.seen.insert(
                            pid,
                            Seen {
                                create_time: p.create_time,
                                cpu,
                                io,
                                faults: p.hard_faults,
                                name: name.clone(),
                                round,
                                retries,
                            },
                        );
                        name
                    }
                };
                let total = self.totals.entry(name).or_default();
                if !first {
                    if cpu_elapsed > 0.0 {
                        total.cpu += 100.0 * (cpu - old_cpu).max(0) as f64 / cpu_elapsed;
                    }
                    total.io += (io - old_io).max(0) as f64 / out.dt;
                    faults += p.hard_faults.saturating_sub(old_faults) as u64;
                }
                total.ram += p.private_working_set as f64;
                total.commit += p.private_bytes as f64;
                if let Some(gpu) = &gpu {
                    total.gpu += gpu.by_pid.get(&pid).unwrap_or(&0.0);
                    total.vram += gpu.vram_by_pid.get(&pid).unwrap_or(&0.0);
                }
            }
            if p.next_entry == 0 {
                break;
            }
            entry = unsafe { entry.add(p.next_entry as usize) };
        }
        self.totals.values_mut().for_each(Totals::limit);
        let round = self.round;
        self.seen.retain(|_, s| s.round == round);

        out.hard_faults = faults as f64 / out.dt;
        out.io_total = self.totals.values().map(|t| t.io).sum();
        out.top_cpu = top(&self.totals, |t| t.cpu);
        out.top_ram = top(&self.totals, |t| t.ram);
        out.top_commit = top(&self.totals, |t| t.commit);
        out.top_io = top(&self.totals, |t| t.io);
        out.top_gpu = top(&self.totals, |t| t.gpu);
        out.top_vram = top(&self.totals, |t| t.vram);
        out.programs = programs(&self.totals);
        out.gpu = gpu.map(|g| GpuUse {
            busy: g.busy,
            vram_used: g.vram_used,
            vram_total: g.vram_total,
            heat: g.heat,
        });
    }

    /// Names the program that stopped responding once its process is gone.
    fn hung_closed(&mut self) -> Option<Arc<str>> {
        let (pid, create_time, _) = self.last_hung.as_ref()?;
        // Windows reuses PIDs, so the start time has to match too.
        if self
            .seen
            .get(pid)
            .is_some_and(|s| s.create_time == *create_time)
        {
            return None;
        }
        self.last_hung.take().map(|(_, _, name)| name)
    }

    fn look_at_front(&mut self, out: &mut Sample) {
        unsafe {
            let mut window = GetForegroundWindow();
            if window.is_invalid() {
                self.stutter.game_in_front(false);
                return;
            }
            let mut class = [0u16; 16];
            let len = GetClassNameW(window, &mut class) as usize;
            let ghost = String::from_utf16_lossy(&class[..len]) == "Ghost";
            if ghost {
                let Some(find) = self.ghost else { return };
                window = find(window);
                if window.is_invalid() {
                    return;
                }
            }
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            // Our own window says nothing about what was in use before it.
            let ours = pid == std::process::id();
            let program = self
                .seen
                .get(&pid)
                .filter(|s| !ours && !ghost && may_be_game(&s.name));
            let draws = program.is_some_and(|s| {
                out.top_gpu.iter().any(|u| u.name == s.name && u.value >= GAME_GPU)
            });
            let game = draws || program.is_some() && full_screen(window);
            self.stutter.game_in_front(game);
            // Video players fill the screen too, so this asks for more.
            out.game = program.filter(|_| draws).map(|s| s.name.clone());
            if !ours {
                self.front = self.seen.get(&pid).map(|s| s.name.clone());
                if ghost || IsHungAppWindow(window).as_bool() {
                    out.hung = self.front.clone();
                    if let Some(s) = self.seen.get(&pid) {
                        self.last_hung = Some((pid, s.create_time, s.name.clone()));
                    }
                }
            }
            out.front = self.front.clone();
        }
    }
}

/// Browsers fill the screen and use the graphics card for videos.
fn may_be_game(name: &str) -> bool {
    !names::part_of_windows(name) && !browser(name)
}

fn full_screen(window: HWND) -> bool {
    let (mut at, mut info) = (
        RECT::default(),
        MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        },
    );
    unsafe {
        GetWindowRect(window, &mut at).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info)
                .as_bool()
            && at == info.rcMonitor
    }
}

/// The minute of readings that ends at a time.
pub fn minute_until(samples: &[Sample], end: f64) -> &[Sample] {
    let from = samples.partition_point(|s| s.t < end - REPORT_SECS);
    let to = samples.partition_point(|s| s.t <= end);
    &samples[from..to.max(from)]
}

pub fn last_minute(samples: &[Sample]) -> &[Sample] {
    minute_until(samples, samples.last().map_or(0.0, |s| s.t))
}

impl Totals {
    /// Windows reads the clock and the use a moment apart, so a busy program can seem to use
    /// a little more than everything.
    fn limit(&mut self) {
        self.cpu = self.cpu.min(100.0);
        self.gpu = self.gpu.min(100.0);
    }
}

/// Every program that is among the biggest users of anything.
fn programs(totals: &HashMap<Arc<str>, Totals>) -> Vec<Program> {
    let values: [fn(&Totals) -> f64; 4] = [|t| t.cpu, |t| t.ram, |t| t.gpu, |t| t.io];
    let mut names: Vec<Arc<str>> = values
        .into_iter()
        .flat_map(|value| biggest(totals, LISTED, value))
        .map(|u| u.name)
        .collect();
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            let t = totals[&name];
            Program {
                name,
                cpu: t.cpu,
                ram: t.ram,
                gpu: t.gpu,
                io: t.io,
            }
        })
        .collect()
}

fn top(totals: &HashMap<Arc<str>, Totals>, value: impl Fn(&Totals) -> f64) -> Vec<Usage> {
    biggest(totals, TOP, value)
}

fn biggest(
    totals: &HashMap<Arc<str>, Totals>,
    count: usize,
    value: impl Fn(&Totals) -> f64,
) -> Vec<Usage> {
    let mut best: Vec<(&Arc<str>, f64)> = Vec::with_capacity(count + 1);
    for (name, t) in totals {
        let v = value(t);
        if v <= 0.0 || (best.len() == count && best[count - 1].1 >= v) {
            continue;
        }
        let at = best.partition_point(|b| b.1 >= v);
        best.insert(at, (name, v));
        best.truncate(count);
    }
    best.into_iter()
        .map(|(name, value)| Usage {
            name: name.clone(),
            value,
        })
        .collect()
}

/// None for a service host, which needs a closer look.
fn display_name(pid: u32, image: &UNICODE_STRING) -> Option<Arc<str>> {
    if pid == 4 {
        return Some("Windows (System)".into());
    }
    if image.Buffer.is_null() || image.Length == 0 {
        return Some(format!("Process {pid}").into());
    }
    // SAFETY: the name points into the buffer that Windows just filled.
    let name = unsafe {
        let units = std::slice::from_raw_parts(image.Buffer.0, image.Length as usize / 2);
        String::from_utf16_lossy(units)
    };
    (!name.eq_ignore_ascii_case("svchost.exe")).then(|| names::friendly(&name))
}

/// Seconds since boot, not counting sleep, so sleep never looks like a freeze.
fn now() -> f64 {
    let mut t = 0u64;
    let _ = unsafe { QueryUnbiasedInterruptTime(&mut t) };
    t as f64 / 1e7
}

fn cpu_times() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    let _ = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) };
    let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    (n(idle), n(kernel) + n(user)) // kernel time includes idle time
}

/// Set when the PC wakes up. Readings from before say nothing about now.
pub static WOKE_UP: AtomicBool = AtomicBool::new(false);

/// Notices that a freeze happened and is over.
#[derive(Default)]
struct FreezeWatch {
    frozen: f64,
    calm: u32,
}

impl FreezeWatch {
    fn over(&mut self, s: &Sample) -> bool {
        if s.hung.is_some() || s.dt >= STALL {
            self.frozen += s.dt;
            self.calm = 0;
            return false;
        }
        self.calm += 1;
        if self.calm < 3 {
            return false;
        }
        std::mem::take(&mut self.frozen) >= 2.0
    }
}

/// Notices when something stays bad for a while, but not again and again.
#[derive(Default)]
struct Warning {
    secs: f64,
    quiet_until: f64,
}

impl Warning {
    const AFTER: f64 = 10.0;
    /// Being busy is normal for a while.
    const BUSY_AFTER: f64 = 60.0;
    const QUIET: f64 = 1800.0;

    fn due(&mut self, bad: bool, s: &Sample, after: f64) -> bool {
        self.secs = if bad { self.secs + s.dt } else { 0.0 };
        let due = self.secs >= after && s.t >= self.quiet_until;
        if due {
            self.quiet_until = s.t + Self::QUIET;
        }
        due
    }
}

/// What the sampler noticed.
pub enum Event<'a> {
    /// A freeze ended, or a game keeps stuttering. With the last minute.
    Froze(&'a [Sample]),
    /// Memory is almost full. With the program that uses the most, in bytes.
    MemoryFull(Option<Usage>),
    /// The graphics card slowed down at this many degrees.
    TooHot(f64),
    /// The processor or the disk is overloaded for a while, without a game.
    Slow,
    /// A game is over.
    Played(Session),
}

/// Notices when a game keeps stuttering. A few hitches while it loads are normal.
#[derive(Default)]
struct StutterWatch {
    recent: Recent,
    quiet_until: f64,
}

impl StutterWatch {
    /// One entry in the history is enough for a while.
    const QUIET: f64 = 300.0;

    fn keeps_stuttering(&mut self, s: &Sample) -> bool {
        self.recent.add(s.t, s.hitches.count);
        let fire = self.recent.lasting() && s.t >= self.quiet_until && s.hung.is_none();
        if fire {
            self.quiet_until = s.t + Self::QUIET;
        }
        fire
    }
}

/// Starts the background thread that keeps the last minutes of readings and
/// calls `noticed` when something happened. Also returns the game being played,
/// so it can be saved when WhyLag closes first.
pub fn start(
    net: Net,
    stutter: Stutter,
    noticed: impl Fn(Event) + Send + 'static,
) -> (History, Arc<Mutex<GameWatch>>) {
    let history = History::default();
    let shared = history.clone();
    let playing = Arc::new(Mutex::new(GameWatch::default()));
    let games = playing.clone();
    std::thread::Builder::new()
        .name("sampler".into())
        .spawn(move || {
            // The work is tiny, but it has to run while other programs hog the CPU.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
            let mut sampler = Sampler::new(net, stutter);
            let mut watch = FreezeWatch::default();
            let mut stutters = StutterWatch::default();
            let (mut memory, mut heat) = (Warning::default(), Warning::default());
            let mut slow = Warning::default();
            let mut days = Tracker::start(log::now());
            loop {
                std::thread::sleep(INTERVAL);
                let sample = sampler.sample();
                days.step(&sample, log::now());
                let running = |name: &str| sampler.running(name);
                let over = games.lock().unwrap().step(&sample, running, log::now());
                if let Some(session) = over {
                    noticed(Event::Played(session));
                }
                let busy = sample.game.is_none() && (sample.cpu >= 90.0 || disk_slow(&sample));
                if slow.due(busy, &sample, Warning::BUSY_AFTER) {
                    noticed(Event::Slow);
                }
                if memory.due(ram_full(&sample), &sample, Warning::AFTER) {
                    noticed(Event::MemoryFull(sample.top_ram.first().cloned()));
                }
                let slowed = sample.gpu.and_then(|g| g.heat).is_some_and(|h| h.slowed);
                if heat.due(slowed, &sample, Warning::AFTER) {
                    noticed(Event::TooHot(sample.degrees()));
                }
                let mut history = shared.lock().unwrap();
                if WOKE_UP.swap(false, Ordering::Relaxed) {
                    history.clear();
                    watch = FreezeWatch::default();
                    continue;
                }
                while history
                    .front()
                    .is_some_and(|s| s.t < sample.t - HISTORY_SECS)
                {
                    history.pop_front();
                }
                let over = watch.over(&sample) | stutters.keeps_stuttering(&sample);
                history.push_back(sample);
                if over {
                    let samples = last_minute(history.make_contiguous()).to_vec();
                    drop(history);
                    noticed(Event::Froze(&samples));
                }
            }
        })
        .expect("could not start the sampler thread");
    (history, playing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_once_when_something_stays_bad() {
        let times = |bad: fn(u32) -> bool| -> Vec<u32> {
            let mut warning = Warning::default();
            (0..2000)
                .filter(|&i| {
                    let s = Sample {
                        t: i as f64,
                        dt: 1.0,
                        ..Default::default()
                    };
                    warning.due(bad(i), &s, Warning::AFTER)
                })
                .collect()
        };
        assert_eq!(times(|i| i % 10 != 0), []);
        assert_eq!(times(|_| true), [9, 1809]);
    }

    #[test]
    fn videos_in_a_browser_are_not_games() {
        assert!(may_be_game("game.exe"));
        assert!(!may_be_game("chrome.exe") && !may_be_game("MSEdge.exe"));
        assert!(!may_be_game("Windows Explorer"));
    }

    #[test]
    fn a_report_looks_at_one_minute() {
        let samples: Vec<Sample> = (0..300)
            .map(|i| Sample {
                t: i as f64,
                ..Default::default()
            })
            .collect();
        let ends = |s: &[Sample]| (s[0].t, s[s.len() - 1].t);
        assert_eq!(ends(last_minute(&samples)), (239.0, 299.0));
        assert_eq!(ends(minute_until(&samples, 100.0)), (40.0, 100.0));
        assert_eq!(ends(minute_until(&samples, 10.0)), (0.0, 10.0));
        assert!(minute_until(&samples, -5.0).is_empty());
        assert!(last_minute(&[]).is_empty());
    }

    #[test]
    fn the_program_list_has_the_biggest_users_of_each_thing() {
        let mut totals = HashMap::new();
        for i in 0..40 {
            let t = Totals {
                cpu: i as f64,
                ram: 40.0 - i as f64,
                ..Default::default()
            };
            totals.insert(format!("{i}.exe").into(), t);
        }
        let list = programs(&totals);
        assert_eq!(list.len(), LISTED * 2);
        assert!(list.iter().any(|p| &*p.name == "39.exe" && p.ram == 1.0));
        assert!(list.iter().any(|p| &*p.name == "0.exe"));
    }

    #[test]
    fn only_lasting_stutter_is_reported_and_not_too_often() {
        let times = |hitch: fn(u32) -> bool| -> Vec<u32> {
            let mut watch = StutterWatch::default();
            (0..400)
                .filter(|&i| {
                    let mut s = Sample {
                        t: i as f64,
                        ..Default::default()
                    };
                    s.hitches.count = hitch(i) as u32 * 3;
                    watch.keeps_stuttering(&s)
                })
                .collect()
        };
        assert_eq!(times(|i| i < 5), []); // loading
        assert_eq!(times(|i| i % 10 == 0), []); // now and then
        assert_eq!(times(|i| i % 3 == 0), [15, 315]);
    }

    #[test]
    fn a_freeze_is_reported_once_after_it_ends() {
        let run = |freeze: &[(f64, bool)]| {
            let mut watch = FreezeWatch::default();
            let calm = [(1.0, false); 6];
            calm.iter()
                .chain(freeze)
                .chain(&calm)
                .filter(|(dt, hung)| {
                    let hung = hung.then(|| "game.exe".into());
                    watch.over(&Sample {
                        dt: *dt,
                        hung,
                        ..Default::default()
                    })
                })
                .count()
        };
        assert_eq!(run(&[]), 0);
        assert_eq!(run(&[(1.0, true)]), 0); // too short to matter
        assert_eq!(run(&[(1.0, true); 5]), 1);
        assert_eq!(run(&[(6.0, false)]), 1); // the whole PC stalled
        assert_eq!(
            run(&[(1.0, true), (1.0, false), (1.0, true), (1.0, true)]),
            1
        );
    }
}
