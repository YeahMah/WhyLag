//! Asks a program to close, like a click on the X of its windows. It can still
//! ask to save, and it is never forced. Only runs when the user clicked Close
//! and allowed it in Settings. No running program is opened for this.

use crate::apps::path_of;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, WPARAM},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
        },
        UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW,
            GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
            WS_EX_TOOLWINDOW,
        },
    },
    core::BOOL,
};

/// What is left of a program that was asked to close.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Left {
    Nothing,
    /// It runs on without a window, usually next to the clock.
    Hidden,
    Open,
}

/// A program that was asked to close.
pub struct Closing {
    /// Its processes with the files they run.
    processes: Vec<(u32, String)>,
}

/// A window that the user would call a window, with its process and file.
struct Window {
    handle: HWND,
    pid: u32,
    path: String,
}

fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// Everything in the Windows folder stays open: the desktop, the taskbar and
/// the frame around apps from the Microsoft Store.
fn in_windows_folder(path: &str) -> bool {
    // Such as \Device\HarddiskVolume3\Windows\explorer.exe
    path.split('\\').nth(3).is_some_and(|folder| folder.eq_ignore_ascii_case("Windows"))
}

fn windows() -> Vec<Window> {
    extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: this is the list below, which outlives the call.
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(window) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&mut all as *mut _ as isize)) };
    all.into_iter()
        .filter_map(|handle| unsafe {
            let tool = GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            let owned = GetWindow(handle, GW_OWNER).is_ok_and(|w| !w.is_invalid());
            if tool || owned || !IsWindowVisible(handle).as_bool() || GetWindowTextLengthW(handle) == 0 {
                return None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(handle, Some(&mut pid));
            let path = path_of(pid).filter(|_| pid != std::process::id())?;
            (!in_windows_folder(&path)).then_some(Window { handle, pid, path })
        })
        .collect()
}

/// The processes that really run. Windows still knows a process that ended
/// while another program holds on to it, but then it has no threads.
fn running() -> Option<Vec<u32>> {
    let mut pids = Vec::new();
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            if entry.cntThreads > 0 {
                pids.push(entry.th32ProcessID);
            }
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    (!pids.is_empty()).then_some(pids)
}

/// The file names of all programs that can be asked to close.
pub fn possible() -> Vec<String> {
    let mut names: Vec<String> = windows().iter().map(|w| file_name(&w.path).to_string()).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// None when it has no window, or when Windows does not let us ask, because
/// the program runs as administrator.
pub fn ask(name: &str) -> Option<Closing> {
    let mut processes: Vec<(u32, String)> = Vec::new();
    for w in windows().into_iter().filter(|w| file_name(&w.path).eq_ignore_ascii_case(name)) {
        let asked = unsafe {
            // So that it can show its question about saving in front.
            let _ = AllowSetForegroundWindow(w.pid);
            PostMessageW(Some(w.handle), WM_CLOSE, WPARAM(0), LPARAM(0))
        };
        if asked.is_ok() && !processes.iter().any(|p| p.0 == w.pid) {
            processes.push((w.pid, w.path));
        }
    }
    (!processes.is_empty()).then_some(Closing { processes })
}

impl Closing {
    pub fn left(&self) -> Left {
        let alive = running();
        // Windows reuses PIDs, so the file has to match too.
        let runs = |p: &&(u32, String)| {
            alive.as_ref().is_none_or(|pids| pids.contains(&p.0)) && path_of(p.0).as_ref() == Some(&p.1)
        };
        let running: Vec<u32> = self.processes.iter().filter(runs).map(|p| p.0).collect();
        if running.is_empty() {
            Left::Nothing
        } else if windows().iter().any(|w| running.contains(&w.pid)) {
            Left::Open
        } else {
            Left::Hidden
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_folder_is_never_closed() {
        assert!(in_windows_folder(r"\Device\HarddiskVolume3\Windows\explorer.exe"));
        assert!(in_windows_folder(r"\Device\HarddiskVolume3\WINDOWS\System32\ApplicationFrameHost.exe"));
        assert!(!in_windows_folder(r"\Device\HarddiskVolume3\Program Files\Windows\a.exe"));
        assert_eq!(file_name(r"\Device\HarddiskVolume3\a b\chrome.exe"), "chrome.exe");
    }

    #[test]
    fn a_process_that_ended_is_gone_even_while_someone_holds_it() {
        let mut child = std::process::Command::new("ping.exe")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let closing = Closing { processes: vec![(pid, path_of(pid).unwrap())] };
        assert_eq!(closing.left(), Left::Hidden);
        child.kill().unwrap();
        child.wait().unwrap();
        // `child` still holds on to it here.
        assert_eq!(closing.left(), Left::Nothing);
        drop(child);
    }

    #[test]
    fn asks_only_programs_that_are_open() {
        assert!(!possible().iter().any(|name| name.eq_ignore_ascii_case("explorer.exe")));
        assert!(ask("no such program.exe").is_none());
    }
}
