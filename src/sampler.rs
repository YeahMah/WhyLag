//! Takes one cheap reading of the whole machine at a time. One query returns
//! every process, so no other process is ever opened.

use crate::{
    disk::Disks,
    model::{Sample, Usage},
};
use std::{
    collections::{HashMap, VecDeque},
    ffi::c_void,
    mem::{size_of, transmute},
    sync::{Arc, Mutex},
    time::Duration,
};
use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS},
    Win32::{
        Foundation::{FILETIME, HWND, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING},
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{
                GetCurrentThread, GetSystemTimes, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
            },
            WindowsProgramming::QueryUnbiasedInterruptTime,
        },
        UI::WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsHungAppWindow,
        },
    },
    core::{s, w},
};

/// Seconds of history kept, in memory only.
pub const HISTORY_SECS: f64 = 60.0;
const INTERVAL: Duration = Duration::from_secs(1);
const TOP: usize = 5;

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
}

#[derive(Default, Clone, Copy)]
struct Totals {
    cpu: f64,
    ram: f64,
    commit: f64,
    io: f64,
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
    ghost: Option<unsafe extern "system" fn(HWND) -> HWND>,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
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

        let mut memory =
            MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
            out.mem_total = memory.ullTotalPhys;
            out.mem_avail = memory.ullAvailPhys;
            out.commit_limit = memory.ullTotalPageFile;
            out.commit_total = memory.ullTotalPageFile.saturating_sub(memory.ullAvailPageFile);
        }

        if self.query_processes() {
            self.read_processes(&mut out, total_delta);
        }
        out.disk = self.disks.sample();
        out.hung = self.hung_program();
        out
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
                        (s.cpu, s.io, s.faults, s.round) = (cpu, io, p.hard_faults, round);
                        s.name.clone()
                    }
                    _ => {
                        let name = display_name(pid, &p.image_name);
                        self.seen.insert(
                            pid,
                            Seen {
                                create_time: p.create_time,
                                cpu,
                                io,
                                faults: p.hard_faults,
                                name: name.clone(),
                                round,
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
            }
            if p.next_entry == 0 {
                break;
            }
            entry = unsafe { entry.add(p.next_entry as usize) };
        }
        let round = self.round;
        self.seen.retain(|_, s| s.round == round);

        out.hard_faults = faults as f64 / out.dt;
        out.io_total = self.totals.values().map(|t| t.io).sum();
        out.top_cpu = top(&self.totals, |t| t.cpu);
        out.top_ram = top(&self.totals, |t| t.ram);
        out.top_commit = top(&self.totals, |t| t.commit);
        out.top_io = top(&self.totals, |t| t.io);
    }

    fn hung_program(&self) -> Option<Arc<str>> {
        unsafe {
            let mut window = GetForegroundWindow();
            if window.is_invalid() {
                return None;
            }
            let mut class = [0u16; 16];
            let len = GetClassNameW(window, &mut class) as usize;
            if String::from_utf16_lossy(&class[..len]) == "Ghost" {
                window = self.ghost?(window);
                if window.is_invalid() {
                    return None;
                }
            } else if !IsHungAppWindow(window).as_bool() {
                return None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            self.seen.get(&pid).map(|s| s.name.clone())
        }
    }
}

fn top(totals: &HashMap<Arc<str>, Totals>, value: impl Fn(&Totals) -> f64) -> Vec<Usage> {
    let mut best: Vec<(&Arc<str>, f64)> = Vec::with_capacity(TOP + 1);
    for (name, t) in totals {
        let v = value(t);
        if v <= 0.0 || (best.len() == TOP && best[TOP - 1].1 >= v) {
            continue;
        }
        let at = best.partition_point(|b| b.1 >= v);
        best.insert(at, (name, v));
        best.truncate(TOP);
    }
    best.into_iter().map(|(name, value)| Usage { name: name.clone(), value }).collect()
}

fn display_name(pid: u32, image: &UNICODE_STRING) -> Arc<str> {
    if pid == 4 {
        return "Windows (System)".into();
    }
    if image.Buffer.is_null() || image.Length == 0 {
        return format!("Process {pid}").into();
    }
    // SAFETY: the name points into the buffer that Windows just filled.
    let name = unsafe {
        let units = std::slice::from_raw_parts(image.Buffer.0, image.Length as usize / 2);
        String::from_utf16_lossy(units)
    };
    // Every Windows service runs as svchost.exe. Adding them up would blame
    // services that have nothing to do with each other.
    if name.eq_ignore_ascii_case("svchost.exe") {
        return format!("Windows service (PID {pid})").into();
    }
    name.into()
}

/// Seconds since boot, not counting sleep, so sleep never looks like a freeze.
fn now() -> f64 {
    let mut t = 0u64;
    let _ = unsafe { QueryUnbiasedInterruptTime(&mut t) };
    t as f64 / 1e7
}

fn cpu_times() -> (u64, u64) {
    let (mut idle, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default());
    let _ = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) };
    let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    (n(idle), n(kernel) + n(user)) // kernel time includes idle time
}

/// Starts the background thread that keeps the last minute of readings.
pub fn start() -> History {
    let history = History::default();
    let shared = history.clone();
    std::thread::Builder::new()
        .name("sampler".into())
        .spawn(move || {
            // The work is tiny, but it has to run while other programs hog the CPU.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
            let mut sampler = Sampler::new();
            loop {
                std::thread::sleep(INTERVAL);
                let sample = sampler.sample();
                let mut history = shared.lock().unwrap();
                while history.front().is_some_and(|s| s.t < sample.t - HISTORY_SECS) {
                    history.pop_front();
                }
                history.push_back(sample);
            }
        })
        .expect("could not start the sampler thread");
    history
}
