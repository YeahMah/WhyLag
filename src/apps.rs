//! Real names and icons of programs, such as "Google Chrome" for chrome.exe.
//! They come from the program's file on the disk. No running program is opened.
//! Everything slow happens on a thread of its own, so a stuck disk never
//! blocks the window.

use crate::{log::folder, names::part_of_windows};
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        mpsc::{Sender, channel},
    },
};
use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS},
    Win32::{
        Foundation::UNICODE_STRING,
        Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, QueryDosDeviceW, VerQueryValueW,
        },
        UI::WindowsAndMessaging::{HICON, PrivateExtractIconsW},
    },
    core::{HSTRING, PWSTR},
};

/// Asks for the file of one process without opening the process.
const SYSTEM_PROCESS_ID_INFORMATION: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(88);
/// Longer ones are advertising, not names.
const LONGEST: usize = 40;
/// What game engines and frameworks write when nobody chose a name.
const MEANINGLESS: &[&str] = &[
    "application",
    "bootstrappackagedgame",
    "electron",
    "game",
    "launcher",
    "ue4 game",
    "ue4game",
    "unity",
    "unity player",
    "unrealgame",
];

struct App {
    /// As Windows gives it, or with a drive letter when it was remembered.
    path: String,
    /// None until its file was read. Empty when the file has no good name.
    name: Option<String>,
    /// Written down, because the history mentions it.
    kept: bool,
}

#[derive(Default)]
struct Known {
    apps: HashMap<String, App>,
    /// The programs seen since WhyLag started. Others are only remembered.
    seen: HashSet<String>,
    /// Icon handles by program and size. None: asked for, or it has none.
    icons: HashMap<(String, i32), Option<isize>>,
}

enum Job {
    Name(String),
    Icon(String, i32),
}

struct Shared {
    known: Mutex<Known>,
    jobs: Mutex<Sender<Job>>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

/// Starts the thread. It calls `ready` when a name or an icon was found.
pub fn start(ready: impl Fn() + Send + 'static) {
    let mut known = Known::default();
    let text = file().and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    known.apps.extend(text.lines().filter_map(parse));
    let (jobs, todo) = channel();
    let shared = Shared {
        known: Mutex::new(known),
        jobs: Mutex::new(jobs),
    };
    if SHARED.set(shared).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("apps".into()).spawn(move || {
        while let Ok(job) = todo.recv() {
            if work(job) {
                ready();
            }
        }
    });
}

/// Does one job. True when there is something new to show.
fn work(job: Job) -> bool {
    let Some(shared) = SHARED.get() else { return false };
    let path = |key: &str| {
        let known = shared.known.lock().unwrap();
        known.apps.get(key).map(|a| a.path.clone())
    };
    match job {
        Job::Name(key) => {
            let Some(path) = path(&key).and_then(|p| dos_path(&p)) else { return false };
            let name = description(&path).unwrap_or_default();
            let new = !name.is_empty();
            let mut known = shared.known.lock().unwrap();
            if let Some(app) = known.apps.get_mut(&key) {
                app.path = path.display().to_string();
                app.name = Some(name);
                if app.kept {
                    save(&known);
                }
            }
            new
        }
        Job::Icon(key, size) => {
            let icon = path(&key).and_then(|p| dos_path(&p)).and_then(|p| load_icon(&p, size));
            let new = icon.is_some();
            shared.known.lock().unwrap().icons.insert((key, size), icon);
            new
        }
    }
}

fn ask(shared: &Shared, job: Job) {
    let _ = shared.jobs.lock().unwrap().send(job);
}

/// A process with this name started. Cheap: it only asks Windows for the path.
pub fn saw(pid: u32, name: &str) {
    let Some(shared) = SHARED.get() else { return };
    if name.starts_with("Windows service") || shared.known.lock().unwrap().seen.contains(name) {
        return;
    }
    let Some(path) = path_of(pid) else { return };
    // Windows reuses PIDs, so another program may have it by now.
    if is_file(name) && !path.to_lowercase().ends_with(&format!("\\{}", name.to_lowercase())) {
        return;
    }
    let mut known = shared.known.lock().unwrap();
    known.seen.insert(name.into());
    let kept = known.apps.get(name).is_some_and(|a| a.kept);
    // Read it again even when remembered: it could have been updated.
    let old = known.apps.remove(name).and_then(|a| a.name);
    let again = old.is_some();
    known.apps.insert(name.into(), App { path, name: old, kept });
    drop(known);
    if again {
        ask(shared, Job::Name(name.into()));
    }
}

/// Makes a program known that may not run now. Returns its file name.
pub fn add(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.to_string();
    if let Some(shared) = SHARED.get() {
        let mut known = shared.known.lock().unwrap();
        let app = || App { path: path.display().to_string(), name: None, kept: false };
        known.apps.entry(name.clone()).or_insert_with(app);
    }
    Some(name)
}

fn is_file(name: &str) -> bool {
    name.len() > 4 && name.is_char_boundary(name.len() - 4) && name[name.len() - 4..].eq_ignore_ascii_case(".exe")
}

/// The name to show for a program.
pub fn show(name: &str) -> String {
    if !is_file(name) {
        return name.into();
    }
    if name.eq_ignore_ascii_case("whylag.exe") {
        return "WhyLag?".into();
    }
    // Its file only says "Microsoft Windows Operating System".
    if name.eq_ignore_ascii_case("securityhealthsystray.exe") {
        return "Windows Security".into();
    }
    let plain = || name[..name.len() - 4].to_string();
    let Some(shared) = SHARED.get() else { return plain() };
    let mut known = shared.known.lock().unwrap();
    let Some(app) = known.apps.get_mut(name) else { return plain() };
    match &app.name {
        Some(good) if !good.is_empty() => good.clone(),
        Some(_) => plain(),
        None => {
            app.name = Some(String::new()); // so it is asked only once
            drop(known);
            ask(shared, Job::Name(name.into()));
            plain()
        }
    }
}

/// Replaces file names inside a sentence. `also` are names it may contain
/// that are not known from running programs.
pub fn tidy(text: &str, also: &[&str]) -> String {
    let mut names: Vec<String> = also.iter().filter(|n| is_file(n)).map(|n| n.to_string()).collect();
    if let Some(shared) = SHARED.get() {
        let known = shared.known.lock().unwrap();
        names.extend(known.apps.keys().filter(|n| is_file(n) && text.contains(*n)).cloned());
    }
    // "a.exe" is also the end of "java.exe", so the longest go first.
    names.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    names.dedup();
    names.iter().fold(text.to_string(), |text, name| replace(&text, name, &show(name)))
}

/// Replaces whole words only.
fn replace(text: &str, from: &str, to: &str) -> String {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(from) {
        let (before, after) = (&rest[..at], &rest[at + from.len()..]);
        let last = before.chars().next_back().or(out.chars().next_back());
        let whole = !last.is_some_and(part) && !after.starts_with(char::is_alphanumeric);
        out += before;
        out += if whole { to } else { from };
        rest = after;
    }
    out + rest
}

/// The icon of a program as a Windows handle, once it was loaded.
pub fn icon(name: &str, size: i32) -> Option<HICON> {
    let shared = SHARED.get()?;
    let key = (name.to_string(), size);
    let mut known = shared.known.lock().unwrap();
    if let Some(icon) = known.icons.get(&key) {
        return icon.map(|i| HICON(i as *mut c_void));
    }
    if known.apps.contains_key(name) {
        known.icons.insert(key, None);
        drop(known);
        ask(shared, Job::Icon(name.into(), size));
    }
    None
}

/// Writes down the programs this text mentions, so the history can still name
/// them when they are not running.
pub fn remember(text: &str) {
    let Some(shared) = SHARED.get() else { return };
    let mut known = shared.known.lock().unwrap();
    let mut new = Vec::new();
    for (key, app) in known.apps.iter_mut() {
        if !app.kept && text.contains(key.as_str()) {
            app.kept = true;
            new.push(key.clone());
        }
    }
    if new.is_empty() {
        return;
    }
    save(&known);
    drop(known);
    // Reading the name saves it once more, now with the name.
    new.into_iter().for_each(|key| ask(shared, Job::Name(key)));
}

/// Forgets every written down program that is not `wanted` any more.
pub fn prune(wanted: impl Fn(&str) -> bool) {
    let Some(shared) = SHARED.get() else { return };
    let mut known = shared.known.lock().unwrap();
    let mut changed = false;
    for (key, app) in known.apps.iter_mut() {
        if app.kept && !wanted(key) {
            app.kept = false;
            changed = true;
        }
    }
    if changed {
        save(&known);
    }
}

/// Deletes the file, also when the thread never started.
pub fn clear() {
    prune(|_| false);
    if let Some(file) = file() {
        let _ = fs::remove_file(file);
    }
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("programs.txt"))
}

fn save(known: &Known) {
    let Some(file) = file() else { return };
    let kept = known.apps.iter().filter(|(_, a)| a.kept);
    let mut lines: Vec<String> = kept
        .map(|(key, a)| format!("{key}\t{}\t{}\n", a.name.as_deref().unwrap_or(""), a.path))
        .collect();
    lines.sort_unstable();
    let _ = fs::write(file, lines.concat());
}

fn parse(line: &str) -> Option<(String, App)> {
    let mut parts = line.splitn(3, '\t');
    let (key, name, path) = (parts.next()?, parts.next()?, parts.next()?);
    let app = App {
        path: path.into(),
        name: Some(name.into()).filter(|n: &String| !n.is_empty()),
        kept: true,
    };
    Some((key.into(), app))
}

/// Such as \Device\HarddiskVolume3\Games\game.exe.
pub(crate) fn path_of(pid: u32) -> Option<String> {
    #[repr(C)]
    struct Request {
        pid: usize,
        name: UNICODE_STRING,
    }
    let mut buffer = [0u16; 1024];
    let mut request = Request {
        pid: pid as usize,
        name: UNICODE_STRING {
            Length: 0,
            MaximumLength: size_of_val(&buffer) as u16,
            Buffer: PWSTR(buffer.as_mut_ptr()),
        },
    };
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_PROCESS_ID_INFORMATION,
            &mut request as *mut _ as *mut c_void,
            size_of::<Request>() as u32,
            std::ptr::null_mut(),
        )
    };
    let len = request.name.Length as usize / 2;
    (status.is_ok() && len > 0).then(|| String::from_utf16_lossy(&buffer[..len.min(1024)]))
}

/// Finds the drive letter that belongs to a path from Windows.
fn dos_path(path: &str) -> Option<PathBuf> {
    if !path.starts_with('\\') {
        return Some(path.into());
    }
    ('A'..='Z').find_map(|letter| {
        let mut target = [0u16; 512];
        let drive = HSTRING::from(format!("{letter}:"));
        let len = unsafe { QueryDosDeviceW(&drive, Some(&mut target)) };
        let end = target.iter().position(|c| *c == 0).filter(|_| len > 0)?;
        let rest = path.strip_prefix(&String::from_utf16_lossy(&target[..end]))?;
        rest.starts_with('\\').then(|| format!("{letter}:{rest}").into())
    })
}

/// The name that Task Manager shows too.
fn description(path: &Path) -> Option<String> {
    let path = HSTRING::from(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr() as _).ok()?;
        let ask = |what: &str| {
            let (mut at, mut len) = (std::ptr::null_mut(), 0u32);
            VerQueryValueW(data.as_ptr() as _, &HSTRING::from(what), &mut at, &mut len)
                .as_bool()
                .then_some((at as *const u16, len as usize))
                .filter(|(at, len)| !at.is_null() && *len > 0)
        };
        let (language, bytes) = ask(r"\VarFileInfo\Translation")?;
        if bytes < 4 {
            return None;
        }
        // SAFETY: Windows said there are at least four bytes here.
        let (language, page) = (*language, *language.add(1));
        ["FileDescription", "ProductName"].iter().find_map(|field| {
            let (at, len) = ask(&format!(r"\StringFileInfo\{language:04x}{page:04x}\{field}"))?;
            // SAFETY: the text lies inside `data`, `len` characters long.
            let units = std::slice::from_raw_parts(at, len);
            let end = units.iter().position(|c| *c == 0).unwrap_or(len);
            good_name(&String::from_utf16_lossy(&units[..end]))
        })
    }
}

/// None when it says nothing about the program.
fn good_name(text: &str) -> Option<String> {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut text = text.trim();
    if is_file(text) {
        text = &text[..text.len() - 4];
    }
    let fine = !text.is_empty()
        && text.chars().count() <= LONGEST
        && !MEANINGLESS.contains(&text.to_lowercase().as_str())
        // Only real parts of Windows may start like this, see `names`.
        && !part_of_windows(text);
    fine.then(|| text.to_string())
}

fn load_icon(path: &Path, size: i32) -> Option<isize> {
    let mut file = [0u16; 260];
    let units: Vec<u16> = path.to_str()?.encode_utf16().collect();
    file.get_mut(..units.len()).filter(|f| f.len() < 260)?.copy_from_slice(&units);
    let mut icons = [HICON::default()];
    let count = unsafe { PrivateExtractIconsW(&file, 0, size, size, Some(&mut icons), None, 0) };
    (count == 1 && !icons[0].is_invalid()).then_some(icons[0].0 as isize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_file_and_icon_of_a_running_program() {
        let path = path_of(std::process::id()).and_then(|p| dos_path(&p)).unwrap();
        let own = std::env::current_exe().unwrap();
        assert_eq!(path.file_name(), own.file_name());
        assert_eq!(path_of(3), None); // never a real PID

        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let explorer = windows.join("explorer.exe");
        assert!(load_icon(&explorer, 20).is_some());
        assert_eq!(description(&windows.join("missing.exe")), None);
        assert!(description(&windows.join("System32").join("cmd.exe")).is_none_or(|n| !n.is_empty()));
    }

    #[test]
    fn names_that_say_nothing_are_ignored() {
        assert_eq!(good_name(" Google Chrome "), Some("Google Chrome".into()));
        assert_eq!(good_name("Rob Run.exe"), Some("Rob Run".into()));
        for bad in ["", "  ", "BootstrapPackagedGame", "Electron", &"long ".repeat(20)] {
            assert_eq!(good_name(bad), None);
        }
    }

    #[test]
    fn unknown_programs_lose_only_the_ending() {
        assert_eq!(show("ROB RUN.exe"), "ROB RUN");
        assert_eq!(show("Windows Defender"), "Windows Defender");
        assert_eq!(show("WhyLag.exe"), "WhyLag?");
        assert_eq!(show(".exe"), ".exe");
        assert_eq!(show("لعبة.exe"), "لعبة");
    }

    #[test]
    fn sentences_name_programs_too() {
        let text = "a.exe froze. java.exe alone used 80%.";
        assert_eq!(tidy(text, &["a.exe"]), "a froze. java.exe alone used 80%.");
        assert_eq!(tidy(text, &["a.exe", "java.exe"]), "a froze. java alone used 80%.");
        assert_eq!(tidy(text, &[]), text);
    }

    #[test]
    fn remembered_programs_survive_a_round_trip() {
        let (key, app) = parse("a b.exe\tA & B\tC:\\x\\a b.exe").unwrap();
        assert_eq!((&*key, app.name.as_deref(), &*app.path), ("a b.exe", Some("A & B"), "C:\\x\\a b.exe"));
        assert!(parse("a.exe\t\tC:\\a.exe").unwrap().1.name.is_none());
        assert!(parse("damaged").is_none());
    }
}
