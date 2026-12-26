//! The temperature of NVIDIA cards, from the library that comes with their
//! driver. Other cards and the processor would need administrator rights or a
//! driver of our own, so they are left out.

use std::{ffi::c_void, mem::transmute};
use windows::{
    Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    core::{PCSTR, s, w},
};

type Device = *mut c_void;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heat {
    /// Degrees Celsius.
    pub degrees: f64,
    /// The card runs slower to cool down.
    pub slowed: bool,
}

pub struct Cards {
    devices: Vec<Device>,
    temperature: unsafe extern "C" fn(Device, u32, *mut u32) -> i32,
    slow_reasons: Option<unsafe extern "C" fn(Device, *mut u64) -> i32>,
}

/// The two reasons that mean "too hot": decided by the driver, or by the card.
const TOO_HOT: u64 = 0x20 | 0x40;

impl Cards {
    pub fn open() -> Option<Self> {
        unsafe {
            let library =
                LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let find = |name: PCSTR| GetProcAddress(library, name);
            // SAFETY: these are the documented signatures of NVIDIA's library.
            let init: unsafe extern "C" fn() -> i32 = transmute(find(s!("nvmlInit_v2"))?);
            let count: unsafe extern "C" fn(*mut u32) -> i32 =
                transmute(find(s!("nvmlDeviceGetCount_v2"))?);
            let get: unsafe extern "C" fn(u32, *mut Device) -> i32 =
                transmute(find(s!("nvmlDeviceGetHandleByIndex_v2"))?);
            let temperature = transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "C" fn(Device, u32, *mut u32) -> i32,
            >(find(s!("nvmlDeviceGetTemperature"))?);
            let slow_reasons = find(s!("nvmlDeviceGetCurrentClocksEventReasons"))
                .or_else(|| find(s!("nvmlDeviceGetCurrentClocksThrottleReasons")))
                .map(|f| {
                transmute::<
                    unsafe extern "system" fn() -> isize,
                    unsafe extern "C" fn(Device, *mut u64) -> i32,
                >(f)
            });
            let mut n = 0;
            if init() != 0 || count(&mut n) != 0 {
                return None;
            }
            let devices: Vec<Device> = (0..n)
                .filter_map(|i| {
                    let mut device = std::ptr::null_mut();
                    (get(i, &mut device) == 0).then_some(device)
                })
                .collect();
            (!devices.is_empty()).then_some(Self {
                devices,
                temperature,
                slow_reasons,
            })
        }
    }

    /// The hottest card.
    pub fn read(&self) -> Option<Heat> {
        self.devices
            .iter()
            .filter_map(|&device| unsafe {
                let mut degrees = 0;
                if (self.temperature)(device, 0, &mut degrees) != 0 {
                    return None;
                }
                let mut reasons = 0;
                let known = self.slow_reasons.is_some_and(|f| f(device, &mut reasons) == 0);
                Some(Heat {
                    degrees: degrees as f64,
                    slowed: known && reasons & TOO_HOT != 0,
                })
            })
            .max_by(|a, b| a.degrees.total_cmp(&b.degrees))
    }
}
