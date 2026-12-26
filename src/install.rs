//! Makes WhyLag a normal installed program, for this user only: a copy in a
//! fixed place, a Start menu entry and a line in Windows' list of apps.

use crate::{games, log, settings};
use std::{fs, os::windows::process::CommandExt, path::PathBuf, process::Command, time::Duration};
use windows::{
    Win32::{
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                IPersistFile,
            },
            Registry::*,
            Threading::CREATE_NO_WINDOW,
        },
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{HSTRING, Interface, PCWSTR, w},
};

/// Started by Windows to remove the program.
pub const UNINSTALL: &str = "--uninstall";
/// Started by the version before, to replace it without asking again.
pub const UPDATE: &str = "--update";
const ENTRY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WhyLag");

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The version as people read it: 1.0, but 1.0.1.
pub fn version() -> &'static str {
    short(env!("CARGO_PKG_VERSION"))
}

fn short(version: &str) -> &str {
    version.strip_suffix(".0").unwrap_or(version)
}

fn numbers(version: &str) -> [u32; 3] {
    let mut parts = version.split('.').map(|p| p.parse().unwrap_or(0));
    std::array::from_fn(|_| parts.next().unwrap_or(0))
}

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Programs\WhyLag"))
}

/// Where the installed program is, or would be.
pub fn program() -> Option<PathBuf> {
    Some(folder()?.join("WhyLag.exe"))
}

/// Where a newer version is kept until it replaced this one.
pub fn downloaded() -> Option<PathBuf> {
    Some(folder()?.join("WhyLag-update.exe"))
}

/// Deletes the download after an update. It may still be closing.
pub fn clean_up() {
    let Some(file) = downloaded().filter(|f| f.exists()) else { return };
    std::thread::spawn(move || patiently(|| fs::remove_file(&file)));
}

fn shortcut() -> Option<PathBuf> {
    let menu = r"Microsoft\Windows\Start Menu\Programs\WhyLag.lnk";
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(menu))
}

/// What to do with the file that was opened.
#[derive(Clone, Debug, PartialEq)]
pub enum Opened {
    /// It is the installed program.
    Installed,
    /// The same file or a newer version is installed, so open that.
    Outdated,
    /// It could replace this installed version.
    Update(String),
    /// Nothing is installed.
    New,
}

pub fn this_copy() -> Opened {
    let Some(program) = program().filter(|p| p.exists()) else {
        return Opened::New;
    };
    let same = |a: &PathBuf, b: &PathBuf| {
        a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a, b)| a == b)
    };
    if std::env::current_exe().is_ok_and(|own| same(&own, &program)) {
        return Opened::Installed;
    }
    let installed = installed_version().unwrap_or("0".into());
    // Several builds can share a number, so a different file can replace it too.
    let other = || std::env::current_exe().and_then(fs::read).ok() != fs::read(&program).ok();
    if numbers(&installed) == numbers(version()) && other() {
        return Opened::Update(installed);
    }
    compare(&installed, version())
}

/// Whether this version is newer than the running one.
pub fn is_newer(version: &str) -> bool {
    numbers(version) > numbers(self::version())
}

fn compare(installed: &str, own: &str) -> Opened {
    if numbers(installed) >= numbers(own) {
        Opened::Outdated
    } else {
        Opened::Update(installed.into())
    }
}

fn installed_version() -> Option<String> {
    let (mut text, mut size) = ([0u16; 32], 64u32);
    let to = Some(text.as_mut_ptr() as _);
    let name = w!("DisplayVersion");
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, ENTRY, name, RRF_RT_REG_SZ, None, to, Some(&mut size))
    }
    .ok()
    .ok()?;
    let len = text.iter().position(|c| *c == 0)?;
    String::from_utf16(&text[..len]).ok()
}

/// Installs this file, or replaces the installed one with it. The installed
/// program must not be running.
pub fn install() -> Result<()> {
    let (folder, program, shortcut) = folder()
        .zip(program())
        .zip(shortcut())
        .map(|((f, p), s)| (f, p, s))
        .ok_or("Windows did not say where programs go.")?;
    let own = fs::read(std::env::current_exe()?)?;
    fs::create_dir_all(&folder)?;
    // Write it next to the old one first, so a full disk never leaves half a program.
    let fresh = folder.join("WhyLag.new");
    fs::write(&fresh, &own)?;
    patiently(|| fs::rename(&fresh, &program))?;

    if let Some(menu) = shortcut.parent() {
        fs::create_dir_all(menu)?;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(program.as_path()))?;
        link.SetWorkingDirectory(&HSTRING::from(folder.as_path()))?;
        link.SetDescription(w!("Finds out why your PC, a game or an app froze."))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(shortcut.as_path()), true)?;
    }

    let path = program.display();
    text(w!("DisplayName"), "WhyLag?")?;
    text(w!("DisplayVersion"), version())?;
    text(w!("DisplayIcon"), &path.to_string())?;
    text(w!("InstallLocation"), &folder.display().to_string())?;
    text(w!("UninstallString"), &format!("\"{path}\" {UNINSTALL}"))?;
    let quiet = format!("\"{path}\" {UNINSTALL} {}", settings::QUIET);
    text(w!("QuietUninstallString"), &quiet)?;
    number(w!("EstimatedSize"), own.len() as u32 / 1024)?;
    number(w!("NoModify"), 1)?;
    number(w!("NoRepair"), 1)?;
    if settings::starts_with_windows() {
        settings::start_with_windows(true); // now with the installed program
    }
    Ok(())
}

/// Removes the program, and with `data` also what it remembered. It must not
/// be running, other than the copy that does this.
pub fn uninstall(data: bool) -> Result<()> {
    settings::start_with_windows(false);
    if let Some(shortcut) = shortcut() {
        let _ = fs::remove_file(shortcut);
    }
    if data {
        log::clear();
        games::clear();
        if let Some(folder) = log::folder() {
            let _ = fs::remove_file(folder.join("settings.txt"));
            // Only when empty, in case someone keeps other files there.
            let _ = fs::remove_dir(folder.join("reports"));
            let _ = fs::remove_dir(folder);
        }
    }
    let (folder, program) = folder().zip(program()).ok_or("The program was not found.")?;
    if let Some(file) = downloaded() {
        let _ = fs::remove_file(file);
    }
    // A running program cannot delete itself, so this waits until it ended.
    // The paths go through the environment, where no character is special.
    let command = "/d /c for /l %i in (1,1,20) do if exist \"%WHYLAG_EXE%\" \
                   (del /f /q \"%WHYLAG_EXE%\" 2>nul & ping -n 2 127.0.0.1 >nul) \
                   & rd \"%WHYLAG_DIR%\" 2>nul";
    Command::new("cmd.exe")
        .raw_arg(command)
        .env("WHYLAG_EXE", &program)
        .env("WHYLAG_DIR", &folder)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, ENTRY) }.ok()?;
    Ok(())
}

/// A program that just closed can hold its file for a moment longer.
fn patiently<T>(mut step: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 0..20 {
        if let Ok(done) = step() {
            return Ok(done);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    step()
}

fn text(name: PCWSTR, value: &str) -> Result<()> {
    let units: Vec<u16> = value.encode_utf16().chain([0]).collect();
    set(name, REG_SZ, units.as_ptr() as _, size_of_val(&units[..]))
}

fn number(name: PCWSTR, value: u32) -> Result<()> {
    set(name, REG_DWORD, &value as *const u32 as _, size_of::<u32>())
}

fn set(name: PCWSTR, kind: REG_VALUE_TYPE, data: *const std::ffi::c_void, size: usize) -> Result<()> {
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, ENTRY, name, kind.0, Some(data), size as u32) }.ok()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_read_well() {
        assert_eq!(short("1.0.0"), "1.0");
        assert_eq!(short("1.0.1"), "1.0.1");
        assert_eq!(short("1.10.0"), "1.10");
    }

    #[test]
    fn only_a_newer_version_updates() {
        assert_eq!(compare("1.0", "1.0"), Opened::Outdated);
        assert_eq!(compare("1.10", "1.9.3"), Opened::Outdated);
        assert_eq!(compare("1.0", "1.0.1"), Opened::Update("1.0".into()));
        assert_eq!(compare("1.9", "1.10"), Opened::Update("1.9".into()));
        assert!(is_newer("999.0") && !is_newer(version()) && !is_newer("0.9.9"));
        assert_eq!(compare("damaged", "1.0"), Opened::Update("damaged".into()));
    }
}
