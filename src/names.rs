//! Turns process names into names people know.

use std::{collections::HashMap, sync::Arc};
use windows::Win32::System::Services::*;

/// Programs that are part of Windows and must not be closed.
const WINDOWS: &[(&str, &str)] = &[
    ("audiodg.exe", "Windows sound"),
    ("compattelrunner.exe", "Windows compatibility check"),
    ("csrss.exe", "Windows core (csrss.exe)"),
    ("dwm.exe", "Windows desktop (dwm.exe)"),
    ("explorer.exe", "Windows Explorer"),
    ("lsass.exe", "Windows sign-in (lsass.exe)"),
    ("memcompression", "Windows memory compression"),
    ("memory compression", "Windows memory compression"),
    ("msmpeng.exe", "Windows Defender"),
    ("registry", "Windows registry"),
    ("searchindexer.exe", "Windows Search"),
    ("secure system", "Windows protected memory"),
    ("services.exe", "Windows services (services.exe)"),
    ("tiworker.exe", "Windows Update installer"),
    ("trustedinstaller.exe", "Windows Update installer"),
    ("vmmem", "Windows virtual machine"),
    ("vmmemwsl", "Windows Subsystem for Linux"),
    ("wmiprvse.exe", "Windows management (WmiPrvSE.exe)"),
];

pub fn friendly(file: &str) -> Arc<str> {
    let lower = file.to_ascii_lowercase();
    WINDOWS
        .iter()
        .find(|w| w.0 == lower)
        .map_or(file, |w| w.1)
        .into()
}

pub fn part_of_windows(name: &str) -> bool {
    name.starts_with("Windows ")
}

/// Which services run in each service process.
pub fn services() -> HashMap<u32, Arc<str>> {
    let mut found: HashMap<u32, Vec<String>> = HashMap::new();
    unsafe {
        let Ok(manager) = OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE) else {
            return HashMap::new();
        };
        let mut buffer = vec![0u64; 32 * 1024]; // the most Windows returns at once
        let mut resume = 0;
        loop {
            let (mut needed, mut count) = (0, 0);
            let bytes =
                std::slice::from_raw_parts_mut(buffer.as_mut_ptr() as *mut u8, buffer.len() * 8);
            let result = EnumServicesStatusExW(
                manager,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                Some(bytes),
                &mut needed,
                &mut count,
                Some(&mut resume),
                None,
            );
            // SAFETY: Windows wrote `count` entries, with names in the same buffer.
            let list = std::slice::from_raw_parts(
                buffer.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW,
                count as usize,
            );
            for s in list {
                let name = s.lpDisplayName.to_string().unwrap_or_default();
                found
                    .entry(s.ServiceStatusProcess.dwProcessId)
                    .or_default()
                    .push(name);
            }
            if result.is_ok() || count == 0 {
                break;
            }
        }
        let _ = CloseServiceHandle(manager);
    }
    let label = |names: Vec<String>| match names.len() {
        1 => format!("Windows service: {}", names[0]),
        n => format!("Windows service: {} (+{} more)", names[0], n - 1),
    };
    found
        .into_iter()
        .map(|(pid, names)| (pid, label(names).into()))
        .collect()
}
