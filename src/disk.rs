//! Reads the disk counters Windows already keeps. Disks are opened with no
//! read or write access, and only for the moment of the query, so WhyLag
//! never blocks a drive from being ejected.

use crate::model::DiskUse;
use std::{collections::BTreeMap, ffi::c_void, mem::size_of};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
            GetDriveTypeW, GetLogicalDrives, OPEN_EXISTING,
        },
        System::{
            IO::DeviceIoControl,
            Ioctl::{
                DEVICE_SEEK_PENALTY_DESCRIPTOR, DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE,
                IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_QUERY_PROPERTY,
                PropertyStandardQuery, STORAGE_DEVICE_NUMBER, STORAGE_PROPERTY_QUERY,
                StorageDeviceSeekPenaltyProperty,
            },
        },
    },
    core::HSTRING,
};

const DRIVE_FIXED: u32 = 3;
/// Samples between looks for added or removed drives.
const RESCAN_EVERY: u32 = 60;

#[derive(Default)]
struct Disk {
    label: String,
    previous: Option<DISK_PERFORMANCE>,
}

#[derive(Default)]
pub struct Disks {
    disks: BTreeMap<u32, Disk>,
    until_rescan: u32,
}

struct Device(HANDLE);

impl Device {
    fn open(path: &str) -> Option<Self> {
        unsafe {
            CreateFileW(
                &HSTRING::from(path),
                0, // no access to the contents, only to device information
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .ok()
        .map(Self)
    }

    fn query<T: Default>(&self, code: u32) -> Option<T> {
        let mut out = T::default();
        let mut returned = 0;
        // SAFETY: only used with the plain C structs these codes return.
        unsafe {
            DeviceIoControl(
                self.0,
                code,
                None,
                0,
                Some(&mut out as *mut T as *mut c_void),
                size_of::<T>() as u32,
                Some(&mut returned),
                None,
            )
        }
        .ok()?;
        Some(out)
    }
}

/// Whether a drive is a hard disk with spinning parts, if the drive says so.
pub fn on_hard_disk(letter: char) -> Option<bool> {
    let device = Device::open(&format!(r"\\.\{letter}:"))?;
    let question = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut out = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut returned = 0;
    // SAFETY: both are the plain C structs that this code works with.
    unsafe {
        DeviceIoControl(
            device.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&question as *const _ as *const c_void),
            size_of_val(&question) as u32,
            Some(&mut out as *mut _ as *mut c_void),
            size_of_val(&out) as u32,
            Some(&mut returned),
            None,
        )
    }
    .ok()?;
    Some(out.IncursSeekPenalty)
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Disks {
    fn rescan(&mut self) {
        let mut labels: BTreeMap<u32, String> = BTreeMap::new();
        let mask = unsafe { GetLogicalDrives() };
        for i in (0..26u8).filter(|i| mask & (1 << i) != 0) {
            let letter = (b'A' + i) as char;
            let root = HSTRING::from(format!("{letter}:\\"));
            if unsafe { GetDriveTypeW(&root) } != DRIVE_FIXED {
                continue;
            }
            let number = Device::open(&format!(r"\\.\{letter}:"))
                .and_then(|d| d.query::<STORAGE_DEVICE_NUMBER>(IOCTL_STORAGE_GET_DEVICE_NUMBER));
            if let Some(number) = number {
                let label = labels.entry(number.DeviceNumber).or_default();
                if !label.is_empty() {
                    label.push(' ');
                }
                label.push(letter);
                label.push(':');
            }
        }
        self.disks.retain(|n, _| labels.contains_key(n));
        for (n, label) in labels {
            self.disks.entry(n).or_default().label = label;
        }
    }

    /// Use of the busiest disk since the last call.
    pub fn sample(&mut self) -> Option<DiskUse> {
        if self.until_rescan == 0 {
            self.rescan();
            self.until_rescan = RESCAN_EVERY;
        }
        self.until_rescan -= 1;

        let mut worst: Option<DiskUse> = None;
        for (n, disk) in &mut self.disks {
            let now = Device::open(&format!(r"\\.\PhysicalDrive{n}"))
                .and_then(|d| d.query::<DISK_PERFORMANCE>(IOCTL_DISK_PERFORMANCE));
            if let (Some(a), Some(b)) = (&disk.previous, &now)
                && let Some(u) = usage(a, b, &disk.label)
                && worst
                    .as_ref()
                    .is_none_or(|w| (u.stuck, u.busy) > (w.stuck, w.busy))
            {
                worst = Some(u);
            }
            disk.previous = now;
        }
        worst
    }
}

fn usage(a: &DISK_PERFORMANCE, b: &DISK_PERFORMANCE, label: &str) -> Option<DiskUse> {
    let elapsed = (b.QueryTime - a.QueryTime) as f64; // 100 ns units
    if elapsed <= 0.0 {
        return None;
    }
    let idle = (b.IdleTime - a.IdleTime) as f64;
    let busy = (100.0 * (1.0 - idle / elapsed)).clamp(0.0, 100.0);
    let ops = b.ReadCount.wrapping_sub(a.ReadCount) as f64
        + b.WriteCount.wrapping_sub(a.WriteCount) as f64;
    let time = (b.ReadTime - a.ReadTime + b.WriteTime - a.WriteTime) as f64;
    let bytes = (b.BytesRead - a.BytesRead + b.BytesWritten - a.BytesWritten) as f64;
    Some(DiskUse {
        label: label.to_string(),
        busy,
        latency_ms: if ops > 0.0 { time / ops / 1e4 } else { 0.0 },
        bytes_per_sec: bytes / (elapsed / 1e7),
        stuck: ops == 0.0 && a.QueueDepth > 0 && b.QueueDepth > 0 && busy > 95.0,
    })
}
