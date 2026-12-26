//! Plain data shared by the sampler, the analysis and the window.

use std::sync::Arc;

/// How much of one resource a program used. All processes with the same
/// file name count as one program, except Windows service hosts.
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub name: Arc<str>,
    pub value: f64,
}

#[derive(Clone, Debug, Default)]
pub struct DiskUse {
    /// Drive letters on this disk, such as "C:".
    pub label: String,
    /// Share of the time with at least one request in progress, 0-100.
    pub busy: f64,
    /// Average time per finished request.
    pub latency_ms: f64,
    pub bytes_per_sec: f64,
    /// Requests were waiting but none finished.
    pub stuck: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Sample {
    /// Seconds since boot, not counting sleep, when the sample was taken.
    pub t: f64,
    /// Seconds this sample covers. Normally about 1.
    pub dt: f64,
    pub cores: u32,

    /// 0-100, whole machine.
    pub cpu: f64,
    /// 0-100, whole machine.
    pub top_cpu: Vec<Usage>,

    pub mem_total: u64,
    pub mem_avail: u64,
    pub commit_total: u64,
    pub commit_limit: u64,
    /// Bytes of RAM only this program uses (Task Manager's "Memory").
    pub top_ram: Vec<Usage>,
    /// Bytes promised to the program, in RAM or in the page file.
    pub top_commit: Vec<Usage>,
    /// Times per second a program had to wait for memory to come from disk.
    pub hard_faults: f64,

    /// The busiest disk.
    pub disk: Option<DiskUse>,
    /// Bytes per second. Windows also counts non-disk traffic here.
    pub top_io: Vec<Usage>,
    pub io_total: f64,

    /// The program in front, if Windows says it is not responding.
    pub hung: Option<Arc<str>>,
}

impl Sample {
    pub fn mem_percent(&self) -> f64 {
        if self.mem_total == 0 {
            return 0.0;
        }
        100.0 * (1.0 - self.mem_avail as f64 / self.mem_total as f64)
    }

    pub fn disk_percent(&self) -> f64 {
        self.disk.as_ref().map_or(0.0, |d| d.busy)
    }
}
