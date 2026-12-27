#![windows_subsystem = "windows"]
//! The window, the shortcut and the icon next to the clock.

mod view;

use std::{
    cell::RefCell,
    mem::size_of,
    sync::{
        Arc, Mutex,
        atomic::Ordering,
    },
    time::{Duration, Instant},
};
use view::{Action, Help, Load, Page, Sending, Update, View, load};
use whylag::{
    analyze::{Verdict, analyze_with, sudden_shutdown},
    apps,
    close::{self, Closing, Left},
    events, export,
    feedback::{self, Answer},
    games,
    health::{self, Checkup},
    install::{self, Opened, version},
    lang::{self, tr},
    log::{self, Entry},
    model::Sample,
    net::Net,
    sampler::{self, Event, last_minute, minute_until},
    saved, send,
    settings::{self, Settings},
    stutter::Stutter,
    update::{self, Found},
};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
        },
        Graphics::{
            Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
            Gdi::{
                GetMonitorInfoW, HMONITOR, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
                MonitorFromWindow, ScreenToClient,
            },
        },
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Threading::{CreateMutexW, GetCurrentThreadId},
        },
        UI::{
            HiDpi::{
                AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                GetDpiForWindow, SetProcessDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                GetDoubleClickTime, GetKeyState, HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, TME_LEAVE,
                TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey, VIRTUAL_KEY, VK_CONTROL,
                VK_ESCAPE, VK_MENU, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
            },
            Shell::{
                NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME,
                NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK,
                NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP,
                SHQueryUserNotificationState, ShellExecuteW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

const CLASS: PCWSTR = w!("WhyLagWindow");
/// Held by the one WhyLag that runs.
const SINGLE: PCWSTR = w!("WhyLag.SingleInstance");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0);
const HOTKEY: i32 = 1;
const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second copy of WhyLag to the one already running.
const WM_SHOW_AGAIN: u32 = WM_APP + 2;
/// The sampler noticed a freeze: whether to tell the user, and its time.
const WM_FROZE: u32 = WM_APP + 3;
/// Something else to tell the user is in the list of alerts.
const WM_ALERT: u32 = WM_APP + 4;
/// The name or icon of a program was found.
const WM_PROGRAM: u32 = WM_APP + 5;
/// The checkup is done.
const WM_CHECKED: u32 = WM_APP + 6;
/// Looking for a newer version or downloading it is done.
const WM_UPDATE: u32 = WM_APP + 7;
/// Sending an export is done.
const WM_SENT: u32 = WM_APP + 8;
const MENU_SHOW: usize = 1;
const MENU_EXIT: usize = 2;
const MENU_LIVE: usize = 3;
const MENU_HELP: usize = 4;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Runs only while the live readings are on screen.
const LIVE_TIMER: usize = 1;
/// Runs only while a notice waits for the user to leave the game.
const NOTICE_TIMER: usize = 2;
/// Runs only while a switch slides.
const SLIDE_TIMER: usize = 3;
/// Runs only while a program is asked to close.
const CLOSE_TIMER: usize = 4;

/// What a click on the notice opens.
#[derive(Clone, Copy)]
enum Told {
    Report(u64),
    Live,
    Help,
    Games,
}

/// A program that the user closed from here, to say whether it helped.
struct Asked {
    closing: Closing,
    since: Instant,
    /// When it was gone.
    gone: Option<Instant>,
    before: Load,
}

/// Something to tell the user that is not a freeze.
struct Alert {
    title: String,
    text: String,
    opens: Told,
    /// Useless later, so it does not wait until a game ends.
    only_now: bool,
}

struct App {
    history: sampler::History,
    /// The game being played, which the sampler follows.
    playing: Arc<Mutex<games::GameWatch>>,
    view: View,
    net: Net,
    stutter: Stutter,
    /// The choices, for the sampler.
    shared: Arc<Mutex<Settings>>,
    alerts: Arc<Mutex<Vec<Alert>>>,
    /// The result of the checkup, from the thread that made it.
    checked: Arc<Mutex<Option<(u32, Checkup)>>>,
    /// The number of the last checkup. The results of earlier ones are outdated.
    checkups: u32,
    /// When a startup program was last turned on or off.
    switched: Option<Instant>,
    /// What came out of looking for a newer version, from its thread.
    found: Arc<Mutex<Option<Found>>>,
    /// The number of the sent export or what went wrong, from its thread.
    sent: Arc<Mutex<Option<Result<String, &'static str>>>>,
    asked: Option<Asked>,
    /// Readings from before this say nothing about why it is slow now,
    /// because the user closed something.
    helped: f64,
    /// A freeze was noticed that the user has not looked at yet.
    unseen: bool,
    /// Freezes the user was not told about yet: the time of the last, and how many.
    waiting: Option<(u64, u32)>,
    /// What the notice on screen is about.
    told: Option<Told>,
    taskbar_created: u32,
    /// The window is only a button in the taskbar.
    minimized: bool,
    /// Open the installed program once this one has closed.
    hand_over: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Never hold this while calling something that sends window messages.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Asks the running WhyLag to exit and waits until it did.
fn close_running() -> bool {
    for i in 0..50 {
        let Ok(window) = (unsafe { FindWindowW(CLASS, None) }) else { return true };
        if i == 0 {
            let exit = WPARAM(MENU_EXIT);
            let _ = unsafe { PostMessageW(Some(window), WM_COMMAND, exit, LPARAM(0)) };
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

/// A message in the chosen language.
fn message(window: Option<HWND>, text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let text: Vec<String> = text.split("\n\n").map(tr).collect();
    let style = if lang::arabic() { style | MB_RTLREADING | MB_RIGHT } else { style };
    unsafe { MessageBoxW(window, &HSTRING::from(text.join("\n\n")), w!("WhyLag?"), style) }
}

thread_local! {
    /// What the buttons of the next question say.
    static BUTTONS: RefCell<Option<[HSTRING; 3]>> = const { RefCell::new(None) };
}

/// A question with three buttons of its own: IDYES, IDNO and IDCANCEL.
fn named_message(window: HWND, text: &str, buttons: [&str; 3]) -> MESSAGEBOX_RESULT {
    /// Windows has no other way to name them without newer controls.
    unsafe extern "system" fn name(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code == HCBT_ACTIVATE as i32 {
            let window = HWND(w.0 as _);
            if unsafe { GetDlgItem(Some(window), IDYES.0) }.is_ok()
                && let Some(names) = BUTTONS.take()
            {
                for (id, name) in [IDYES, IDNO, IDCANCEL].into_iter().zip(&names) {
                    let _ = unsafe { SetDlgItemTextW(window, id.0, name) };
                }
            }
        }
        unsafe { CallNextHookEx(None, code, w, l) }
    }
    BUTTONS.set(Some(buttons.map(|b| HSTRING::from(tr(b)))));
    let hook = unsafe { SetWindowsHookExW(WH_CBT, Some(name), None, GetCurrentThreadId()) };
    let Ok(hook) = hook else { return IDCANCEL }; // never ask with the wrong buttons
    let answer = message(Some(window), text, MB_YESNOCANCEL | MB_ICONQUESTION);
    let _ = unsafe { UnhookWindowsHookEx(hook) };
    BUTTONS.set(None);
    answer
}

/// Started from the list of apps in Windows.
fn uninstall(quiet: bool) {
    lang::choose(Settings::load().language);
    let ask = |text, style| quiet || message(None, text, style | MB_ICONQUESTION) == IDYES;
    if !ask("Remove WhyLag? from this PC?", MB_YESNO) {
        return;
    }
    let text = "Also delete your past freezes, games and settings?";
    let data = !quiet && ask(text, MB_YESNO | MB_DEFBUTTON2);
    let done = if close_running() {
        install::uninstall(data).map_err(|e| e.to_string())
    } else {
        Err("WhyLag? is still running. Exit it first.".into())
    };
    if quiet {
        return;
    }
    let (text, style) = match done {
        Ok(()) => ("WhyLag? was removed.".to_string(), MB_ICONINFORMATION),
        Err(e) => (format!("WhyLag? could not be removed completely.\n\n{e}"), MB_ICONERROR),
    };
    message(None, &text, style);
}

/// Replaces the version that downloaded this one, then opens it.
fn replace() {
    lang::choose(Settings::load().language);
    let done = if close_running() && ended() {
        install::install().map_err(|e| e.to_string())
    } else {
        Err("WhyLag? is still running. Exit it first.".into())
    };
    if let Err(e) = done {
        message(None, &format!("WhyLag? could not be updated.\n\n{e}"), MB_ICONERROR);
    }
    open_installed();
}

/// Waits until no other WhyLag runs. Its window is gone a moment before it ends.
fn ended() -> bool {
    for _ in 0..100 {
        unsafe {
            let Ok(single) = CreateMutexW(None, false, SINGLE) else { return false };
            let other = GetLastError() == ERROR_ALREADY_EXISTS;
            let _ = CloseHandle(single);
            if !other {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn main() -> windows::core::Result<()> {
    let quiet = std::env::args().any(|a| a == settings::QUIET);
    if std::env::args().any(|a| a == install::UNINSTALL) {
        uninstall(quiet);
        return Ok(());
    }
    if std::env::args().any(|a| a == install::UPDATE) {
        replace();
        return Ok(());
    }
    // Windows starts it quietly, and then there is nobody to ask.
    let copy = if quiet { Opened::Installed } else { install::this_copy() };
    match &copy {
        Opened::Outdated => {
            open_installed();
            return Ok(());
        }
        // Otherwise the older one would just show itself.
        Opened::Update(_) => {
            close_running();
        }
        Opened::Installed | Opened::New => {}
    }
    unsafe {
        let single = CreateMutexW(None, false, SINGLE)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let (false, Ok(window)) = (quiet, FindWindowW(CLASS, None)) {
                let mut pid = 0;
                GetWindowThreadProcessId(window, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let _ = PostMessageW(Some(window), WM_SHOW_AGAIN, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        install::clean_up();
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _))?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_TOPMOST,
            CLASS,
            &HSTRING::from(format!("WhyLag? {}", version())),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            None,
            None,
            Some(instance),
            None,
        )?;

        settings::refresh_startup();
        let mut choices = Settings::load();
        lang::choose(choices.language);
        let target = window.0 as isize;
        apps::start(move || {
            let _ = PostMessageW(Some(HWND(target as _)), WM_PROGRAM, WPARAM(0), LPARAM(0));
        });
        look_for_shutdown(target, &mut choices);
        let shortcut_ok = register(window, &choices);
        let net = Net::start(choices.net);
        let stutter = Stutter::start(choices.stutter, choices.stutter_ms);
        let shared = Arc::new(Mutex::new(choices));
        let alerts = Arc::new(Mutex::new(Vec::new()));
        prune(choices.keep_days);
        let (current, waiting) = (shared.clone(), alerts.clone());
        let (history, playing) = sampler::start(net.clone(), stutter.clone(), move |event| {
            let choices = *current.lock().unwrap();
            let window = Some(HWND(target as _));
            let alert = |title: String, text: &str, opens, only_now| {
                let text = text.into();
                waiting.lock().unwrap().push(Alert { title, text, opens, only_now });
                let _ = PostMessageW(window, WM_ALERT, WPARAM(0), LPARAM(0));
            };
            match event {
                Event::Froze(samples) if choices.auto => {
                    let report = analyze_with(samples, &events::around(samples, log::now()));
                    if let Some(time) = log::add(Entry::new(&report, true), &report, samples) {
                        // A program that froze while closing is nothing to worry about.
                        let tell = report.lasted > 0.0 && !report.closed;
                        let (tell, time) = (WPARAM(tell as usize), LPARAM(time as isize));
                        let _ = PostMessageW(window, WM_FROZE, tell, time);
                    }
                    prune(choices.keep_days);
                }
                Event::MemoryFull(most) if choices.warn_memory => {
                    let text = most.map_or("Close programs you do not need.".into(), |u| {
                        let gb = u.value / (1u64 << 30) as f64;
                        let name = apps::show(&u.name);
                        format!("{name} uses the most, {gb:.1} GB. Click to see what you can do.")
                    });
                    alert("Memory is almost full".into(), &text, Told::Help, true);
                }
                Event::Slow if choices.warn_slow => {
                    let text = "Click to see why and what you can do.";
                    alert("The PC is busy and may be slow".into(), text, Told::Help, true);
                }
                Event::TooHot(degrees) if choices.warn_heat => {
                    let title = format!("The graphics card got too hot: {degrees:.0} °C");
                    let text = "It slowed itself down. Clean out dust and give the fans room.";
                    alert(title, text, Told::Live, false);
                }
                Event::Played(session) => {
                    if choices.sum_up {
                        let mut text = session.about();
                        if let Some(compared) = session.compared(&games::read()) {
                            text = format!("{compared}. {text}");
                        }
                        alert(apps::show(&session.name), &text, Told::Games, false);
                    }
                    if choices.games {
                        games::add(session);
                        prune(choices.keep_days);
                    }
                }
                _ => {}
            }
        });
        let app = App {
            history,
            playing,
            view: View::new(choices, shortcut_ok),
            net,
            stutter,
            shared,
            alerts,
            checked: Default::default(),
            checkups: 0,
            switched: None,
            found: Default::default(),
            sent: Default::default(),
            asked: None,
            helped: 0.0,
            unseen: false,
            waiting: None,
            told: None,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            minimized: false,
            hand_over: false,
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        tray(window, NIM_ADD);
        match copy {
            Opened::New => open(window, Page::Install),
            Opened::Update(old) => {
                with_app(|app| app.view.replaces = Some(old));
                open(window, Page::Install);
            }
            _ if quiet => {}
            _ => home(window),
        }

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
        if with_app(|app| app.hand_over) == Some(true) {
            let _ = CloseHandle(single); // so the installed one may start
            open_installed();
        }
    }
    Ok(())
}

/// Adds a sudden shutdown since the last look to the history.
fn look_for_shutdown(window: isize, choices: &mut Settings) {
    const DAY: u32 = 24 * 3600;
    let now = log::now() as u32;
    let since = match choices.checked {
        0 => now - DAY,
        last => last,
    };
    choices.checked = now;
    choices.save();
    if !choices.auto {
        return;
    }
    // Windows is busy right after it started, so nothing waits for this.
    std::thread::spawn(move || {
        let Some((time, code)) = events::sudden_shutdown(since as u64) else { return };
        let report = sudden_shutdown(code);
        let entry = Entry { time, ..Entry::new(&report, true) };
        if let Some(time) = log::add(entry, &report, &[]) {
            let window = Some(HWND(window as _));
            let _ = unsafe { PostMessageW(window, WM_FROZE, WPARAM(1), LPARAM(time as isize)) };
        }
    });
}

fn open_installed() {
    if let Some(program) = install::program() {
        let _ = std::process::Command::new(program).spawn();
    }
}

/// Installs this file, then goes on with the installed program.
fn install_now(window: HWND) {
    match install::install() {
        Ok(()) => {
            with_app(|app| app.hand_over = true);
            let _ = unsafe { DestroyWindow(window) };
        }
        Err(e) => {
            let text = format!("WhyLag? could not be installed.\n\n{e}");
            message(Some(window), &text, MB_ICONERROR);
        }
    }
}

fn register(window: HWND, choices: &Settings) -> bool {
    unsafe {
        let _ = UnregisterHotKey(Some(window), HOTKEY);
        let mods = HOT_KEY_MODIFIERS(choices.mods) | MOD_NOREPEAT;
        RegisterHotKey(Some(window), HOTKEY, mods, choices.key).is_ok()
    }
}

impl App {
    fn samples(&self) -> Vec<Sample> {
        self.history.lock().unwrap().iter().cloned().collect()
    }

    fn load_live(&mut self) {
        let samples = self.samples();
        self.view.set_live(samples);
    }
}

/// The live readings, or the welcome page for a new user.
fn home(window: HWND) {
    let new = with_app(|app| {
        let choices = &mut app.view.settings;
        let new = !std::mem::replace(&mut choices.welcomed, true);
        if new {
            choices.save();
        }
        new
    });
    open(window, if new == Some(true) { Page::Welcome } else { Page::Live });
}

fn open(window: HWND, page: Page) {
    stop_capture(window);
    with_app(|app| {
        app.view.page = page;
        app.view.mouse_at(None);
        match page {
            Page::Live => {
                app.load_live();
                app.view.load_history(); // the large window lists the last freezes
            }
            Page::History => {
                app.view.set_list(0);
                app.view.load_history();
                fill_report(app);
            }
            Page::Checkup => {
                let samples = app.samples();
                let from = samples.partition_point(|s| s.t < app.helped);
                app.view.set_slow(&samples[from..]);
                if app.asked.is_none() {
                    app.view.help = None;
                }
            }
            Page::Settings => {
                app.view.startup = settings::starts_with_windows();
                // An old answer may not be true any more.
                if matches!(app.view.update, Update::Latest | Update::Failed(_)) {
                    app.view.update = Update::Unknown;
                }
            }
            Page::Report | Page::Welcome | Page::Install => {}
        }
    });
    if page == Page::History {
        seen(window);
    }
    let live = with_app(|app| app.view.settings.mode == 2 && app.view.checkup.is_none());
    if page == Page::Checkup || page == Page::Live && live == Some(true) {
        check_up(window);
    }
    present(window);
    if page == Page::Live {
        unsafe { SetTimer(Some(window), LIVE_TIMER, 1000, None) };
    } else {
        stop_live(window);
    }
}

/// Why it is slow, and what the user can close.
fn help(window: HWND) {
    with_app(|app| app.view.set_look(0));
    open(window, Page::Checkup);
}

/// Whether the user allows something, asking when it is still off.
fn allowed(window: HWND, permission: fn(&mut Settings) -> &mut bool, about: &str) -> bool {
    if with_app(|app| *permission(&mut app.view.settings)) == Some(true) {
        return true;
    }
    let text = format!(
        "{about}\n\nDo you allow it? You can turn it off again in Settings, under Permissions."
    );
    let style = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2;
    if message(Some(window), &text, style) != IDYES {
        return false;
    }
    with_app(|app| {
        let choices = &mut app.view.settings;
        *permission(choices) = true;
        choices.save();
        *app.shared.lock().unwrap() = *choices;
    });
    true
}

/// Asks a program to close, after the user confirmed it.
fn close_program(window: HWND, index: u8) {
    let name = with_app(|app| {
        let free = app.asked.is_none();
        app.view.closable.get(index as usize).filter(|_| free).map(|p| p.name.clone())
    });
    let Some(name) = name.flatten() else { return };
    let about = "WhyLag? may not close programs yet. It only asks them to close, like a click on X.";
    if !allowed(window, |s| &mut s.may_close, about) {
        return present(window);
    }
    let text = format!("Close {}?\n\nSave your work in it first.", apps::show(&name));
    let style = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2;
    if message(Some(window), &text, style) != IDYES {
        return present(window);
    }
    let closing = close::ask(&name);
    let refused = closing.is_none();
    with_app(|app| {
        let before = load(&app.samples());
        app.asked = closing.map(|closing| Asked { closing, since: Instant::now(), gone: None, before });
        let state = if refused { Help::Refused } else { Help::Waiting };
        app.view.help = Some((name, state));
    });
    if !refused {
        unsafe { SetTimer(Some(window), CLOSE_TIMER, 500, None) };
    }
    present(window);
}

/// Looks whether the program is gone, and what that changed.
fn look_at_closing(window: HWND) {
    /// The readings need a moment to show the difference.
    const SETTLE: Duration = Duration::from_secs(5);
    const HIDDEN: Duration = Duration::from_secs(10);
    const WAIT: Duration = Duration::from_secs(30);
    let done = with_app(|app| {
        let Some(asked) = &mut app.asked else { return true };
        let waited = asked.since.elapsed();
        let state = match asked.closing.left() {
            Left::Nothing => {
                let gone = asked.gone.get_or_insert_with(Instant::now).elapsed();
                (gone >= SETTLE).then_some(Help::Closed)
            }
            Left::Hidden => (waited >= HIDDEN).then_some(Help::Hidden),
            Left::Open => (waited >= WAIT).then_some(Help::Open),
        };
        let Some(state) = state else { return false };
        let before = asked.before;
        let samples = app.samples();
        let state = match state {
            Help::Closed => {
                app.helped = samples.last().map_or(0.0, |s| s.t);
                Help::Helped(before, load(&samples))
            }
            state => state,
        };
        if let Some(help) = &mut app.view.help {
            help.1 = state;
        }
        app.asked = None;
        true
    });
    if done == Some(true) {
        let _ = unsafe { KillTimer(Some(window), CLOSE_TIMER) };
        if unsafe { IsWindowVisible(window) }.as_bool() {
            fit(window);
            redraw(window);
        }
    }
}

/// Looks at the PC on another thread, because a slow disk can take its time.
fn check_up(window: HWND) {
    let next = |app: &mut App| {
        app.checkups += 1;
        (app.checkups, app.checked.clone())
    };
    let Some((number, result)) = with_app(next) else { return };
    let window = window.0 as isize;
    std::thread::spawn(move || {
        let checkup = health::check();
        let mut result = result.lock().unwrap();
        if result.as_ref().is_none_or(|r| r.0 < number) {
            *result = Some((number, checkup));
        }
        drop(result);
        let _ = unsafe { PostMessageW(Some(HWND(window as _)), WM_CHECKED, WPARAM(0), LPARAM(0)) };
    });
}

/// Looks for a newer version, or downloads the one that was found.
fn update(window: HWND) {
    let Some((found, release)) = with_app(|app| {
        let release = match &app.view.update {
            Update::Looking | Update::Loading => return None,
            Update::Ready(release) => Some(release.clone()),
            Update::Unknown | Update::Latest | Update::Failed(_) => None,
        };
        app.view.update = if release.is_some() { Update::Loading } else { Update::Looking };
        Some((app.found.clone(), release))
    })
    .flatten() else {
        return;
    };
    let target = window.0 as isize;
    std::thread::spawn(move || {
        let result = release.map_or_else(update::look, |r| update::download(&r));
        *found.lock().unwrap() = Some(result);
        let _ = unsafe { PostMessageW(Some(HWND(target as _)), WM_UPDATE, WPARAM(0), LPARAM(0)) };
    });
    present(window);
}

/// Shows what was found, or lets the downloaded version take over.
fn updated(window: HWND) {
    let Some(found) = with_app(|app| app.found.lock().unwrap().take()).flatten() else { return };
    let state = match found {
        Found::Latest => Update::Latest,
        Found::Newer(release) => Update::Ready(release),
        Found::Failed(why) => Update::Failed(why),
        Found::Downloaded(file) => {
            let mut new = std::process::Command::new(file);
            // Someone who did not install it is asked by the new version first.
            if install::this_copy() == Opened::Installed {
                new.arg(install::UPDATE);
            }
            if new.spawn().is_ok() {
                let _ = unsafe { DestroyWindow(window) };
                return;
            }
            Update::Failed("Windows did not open the new version, so nothing was changed.")
        }
    };
    with_app(|app| app.view.update = state);
    if unsafe { IsWindowVisible(window) }.as_bool() {
        fit(window);
        redraw(window);
    }
}

/// Keeps what the user said about the open report.
fn answer(window: HWND, answer: Answer) {
    with_app(|app| {
        let Some((report, samples, time)) = app.view.open_report() else { return };
        if answer == Answer::Missed {
            // It was not saved, because nothing was noticed.
            let entry = Entry { time, ..Entry::new(report, false) };
            log::add(entry, report, samples);
        }
        feedback::give(time, answer);
        app.view.load_history();
    });
    present(window);
}

/// The large window shows a report next to the past freezes.
fn fill_report(app: &mut App) {
    if let Some(time) = app.view.missing_report()
        && let Some((report, samples)) = saved::load(time)
    {
        app.view.show_report(report, samples, time);
    }
}

/// Makes a report about an earlier moment of the live charts.
fn explain(window: HWND, age: i32) {
    /// What happens right after a freeze belongs to it.
    const AFTER: f64 = 5.0;
    let done = with_app(|app| {
        let all = &app.view.samples;
        let now = all.last()?.t;
        let samples = minute_until(all, now - age as f64 + AFTER).to_vec();
        let time = log::now().saturating_sub((now - samples.last()?.t).round() as u64);
        let report = analyze_with(&samples, &events::around(&samples, time));
        app.view.show_report(report, samples, time);
        Some(())
    });
    if done.flatten().is_some() {
        stop_live(window);
        present(window);
    }
}

/// Answers "what just happened?" from the last minute of readings.
fn investigate(window: HWND) {
    stop_live(window); // the answer stays as it was when you asked
    stop_capture(window);
    with_app(|app| {
        let samples = last_minute(&app.samples()).to_vec();
        let report = analyze_with(&samples, &events::around(&samples, log::now()));
        let entry = Entry::new(&report, false);
        let time = entry.time;
        // Without a freeze there is nothing to remember.
        if report.verdict != Verdict::Nothing {
            log::add(entry, &report, &samples);
        }
        app.view.show_report(report, samples, time);
    });
    seen(window);
    present(window);
}

/// Shows the saved report of an earlier freeze.
fn open_saved(window: HWND, time: u64) {
    let Some((report, samples)) = saved::load(time) else {
        return open(window, Page::History);
    };
    stop_live(window);
    stop_capture(window);
    with_app(|app| app.view.show_report(report, samples, time));
    seen(window);
    present(window);
}

/// The user looked, so the dot and the waiting notice can go.
fn seen(window: HWND) {
    let had_dot = with_app(|app| {
        app.waiting = None;
        std::mem::take(&mut app.unseen)
    });
    stop_notice(window);
    if had_dot == Some(true) {
        tray(window, NIM_MODIFY);
    }
}

/// The sampler noticed a freeze by itself and it is over.
fn froze(window: HWND, tell: bool, time: u64) {
    let visible = unsafe { IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() };
    let (looking, waiting) = with_app(|app| {
        let listed = app.view.page == Page::History || app.view.wide();
        let looking = visible && listed;
        app.view.load_history();
        if !looking {
            app.unseen = true;
            if tell && app.view.settings.notify {
                app.waiting = Some((time, app.waiting.map_or(1, |w| w.1 + 1)));
            }
        }
        (looking, app.waiting.is_some())
    })
    .unwrap_or_default();
    if looking {
        fit(window);
        redraw(window);
    } else {
        tray(window, NIM_MODIFY);
    }
    if waiting {
        unsafe { SetTimer(Some(window), NOTICE_TIMER, 3000, None) };
    }
}

/// No game or full screen program is in front.
fn may_tell() -> bool {
    let state = unsafe { SHQueryUserNotificationState() };
    state.is_ok_and(|s| s == QUNS_ACCEPTS_NOTIFICATIONS || s == QUNS_APP)
}

/// There is a new alert. It comes with the next tick of the timer.
fn alerted(window: HWND) {
    let now = may_tell();
    with_app(|app| app.alerts.lock().unwrap().retain(|a| now || !a.only_now));
    unsafe { SetTimer(Some(window), NOTICE_TIMER, 3000, None) };
    stop_notice(window);
}

/// Shows the waiting notice, but never over a game or a full screen program.
fn try_notice(window: HWND) {
    if !may_tell() {
        return;
    }
    let frozen = with_app(|app| app.waiting.take()).flatten();
    let freeze = frozen.and_then(|(time, count)| {
        let (report, _) = saved::load(time)?;
        let name = report.frozen.as_deref().map_or("The PC".into(), apps::show);
        Some(Alert {
            title: if report.lasted > 0.0 {
                format!("{name} froze for about {:.0} seconds", report.lasted)
            } else {
                report.title().1.into()
            },
            text: match count {
                1 => "Click to see what happened.".to_string(),
                n => format!("There were {n} freezes. Click to see the last one."),
            },
            opens: Told::Report(time),
            only_now: false,
        })
    });
    let next = || {
        with_app(|app| {
            let mut alerts = app.alerts.lock().unwrap();
            (!alerts.is_empty()).then(|| alerts.remove(0))
        })
        .flatten()
    };
    if let Some(alert) = freeze.or_else(next) {
        tell(window, &alert);
    }
    // One notice replaces another, so give the next one some time.
    unsafe { SetTimer(Some(window), NOTICE_TIMER, 10_000, None) };
    stop_notice(window);
}

fn tell(window: HWND, alert: &Alert) {
    let sound = with_app(|app| {
        app.told = Some(alert.opens);
        app.view.settings.sound
    });
    let quiet = if sound == Some(true) { Default::default() } else { NIIF_NOSOUND };
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_USER | quiet | NIIF_RESPECT_QUIET_TIME,
        ..Default::default()
    };
    // The mark makes Windows start at the right, even when a name comes first.
    let side = if lang::arabic() { "\u{200F}" } else { "" };
    copy_text(&mut data.szInfoTitle, &format!("{side}{}", tr(&alert.title)));
    copy_text(&mut data.szInfo, &format!("{side}{}", tr(&alert.text)));
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
}

/// Stops the timer, unless something is still waiting to be told.
fn stop_notice(window: HWND) {
    let more = with_app(|app| app.waiting.is_some() || !app.alerts.lock().unwrap().is_empty());
    if more != Some(true) {
        let _ = unsafe { KillTimer(Some(window), NOTICE_TIMER) };
    }
}

/// Deletes what is older than this many days. 0 keeps all.
fn prune(days: u32) {
    if days > 0 {
        let before = log::now().saturating_sub(days as u64 * 24 * 3600);
        log::prune(before);
        games::prune(before);
    }
}

/// Above other windows or not. A large window would hide all others.
fn place(window: HWND) -> HWND {
    let top = with_app(|app| app.view.settings.top) == Some(true);
    if top && !unsafe { IsZoomed(window) }.as_bool() {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    }
}

/// Fills a fixed Windows text field, always leaving the ending zero.
fn copy_text(to: &mut [u16], text: &str) {
    let room = to.len() - 1;
    for (to, from) in to[..room].iter_mut().zip(text.encode_utf16()) {
        *to = from;
    }
}

/// Puts text on the clipboard. True when it worked.
fn copy(window: HWND, text: &str) -> bool {
    const UNICODE_TEXT: u32 = 13;
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(window)).is_err() {
            return false;
        }
        let put = || -> windows::core::Result<()> {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&units[..]))?;
            // SAFETY: the memory is as large as the text. Windows owns it afterwards.
            let to = GlobalLock(memory) as *mut u16;
            if to.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), to, units.len());
            let _ = GlobalUnlock(memory);
            SetClipboardData(UNICODE_TEXT, Some(HANDLE(memory.0)))?;
            Ok(())
        };
        let done = put().is_ok();
        let _ = CloseClipboard();
        done
    }
}

/// Slides the switch, unless animations are turned off in Windows.
fn slide(window: HWND, action: Action) {
    let mut animate = windows::core::BOOL(1);
    let (ask, to) = (SPI_GETCLIENTAREAANIMATION, &mut animate as *mut _ as _);
    let _ = unsafe { SystemParametersInfoW(ask, 0, Some(to), Default::default()) };
    if animate.as_bool() {
        with_app(|app| app.view.slide(action));
        unsafe { SetTimer(Some(window), SLIDE_TIMER, 10, None) };
    }
}

fn act(window: HWND, action: Action) {
    let before = with_app(|app| app.view.is_on(action)).flatten();
    match action {
        Action::Live => return open(window, Page::Live),
        Action::History => return open(window, Page::History),
        Action::Checkup => return open(window, Page::Checkup),
        Action::Help => return help(window),
        Action::Close(index) => return close_program(window, index),
        Action::Starter(index) => {
            // It moves to another group, so the second half of a double click
            // would hit the program that took its place.
            let wait = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
            if with_app(|app| app.switched.is_some_and(|s| s.elapsed() < wait)) != Some(false) {
                return;
            }
            let about = "WhyLag? may not change startup programs yet. It only uses the same switch as Windows Settings.";
            if !allowed(window, |s| &mut s.may_startup, about) {
                return present(window);
            }
            let checkup = |app: &mut App| Some(app.view.checkup.as_mut()?.switch(index as usize));
            if with_app(checkup).flatten() != Some(true) {
                message(Some(window), "Windows did not allow the change.", MB_ICONERROR);
            }
            with_app(|app| app.switched = Some(Instant::now()));
            check_up(window); // shows what Windows really noted
        }
        Action::Settings => return open(window, Page::Settings),
        Action::Update => return update(window),
        Action::Games => {
            open(window, Page::History);
            with_app(|app| app.view.set_list(2));
        }
        Action::Look(look) => {
            with_app(|app| app.view.set_look(look));
        }
        Action::GoTo(place) => {
            let address = HSTRING::from(place.address());
            unsafe { ShellExecuteW(None, w!("open"), &address, None, None, SW_SHOWNORMAL) };
            return;
        }
        Action::Answer(given) => return answer(window, given),
        Action::Open(time) => return open_saved(window, time),
        Action::Welcome => return open(window, Page::Welcome),
        Action::Install => return install_now(window),
        Action::NotNow => return home(window),
        Action::Explain(age) => return explain(window, age),
        Action::Example => {
            with_app(|app| app.view.show_example());
            return present(window);
        }
        Action::Minutes(minutes) => {
            with_app(|app| app.view.set_minutes(minutes));
            return redraw(window);
        }
        Action::Sort(part) => {
            with_app(|app| app.view.set_sort(part));
            return redraw(window);
        }
        Action::Copy => {
            let text = with_app(|app| app.view.report_text()).flatten();
            let done = text.is_some_and(|text| copy(window, &text));
            with_app(|app| app.view.copied = done);
            return redraw(window);
        }
        Action::Exit => {
            let _ = unsafe { DestroyWindow(window) };
            return;
        }
        Action::ClearHistory => {
            let text = "Delete all past freezes, their reports and games?";
            let style = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2;
            if message(Some(window), text, style) == IDYES {
                log::clear();
                games::clear();
            }
            return present(window);
        }
        Action::ChangeShortcut => {
            // Let go of the old keys, so they can be pressed here too.
            let _ = unsafe { UnregisterHotKey(Some(window), HOTKEY) };
            with_app(|app| app.view.capturing = true);
        }
        Action::ToggleStartup => {
            settings::start_with_windows(!settings::starts_with_windows());
            with_app(|app| app.view.startup = settings::starts_with_windows());
        }
        Action::Folder => {
            if let Some(folder) = log::folder() {
                let folder = HSTRING::from(folder.as_path());
                unsafe { ShellExecuteW(None, w!("open"), &folder, None, None, SW_SHOWNORMAL) };
            }
            return;
        }
        Action::Export => return export_now(window),
        Action::Send => return send_now(window),
        Action::Group(group) => {
            stop_capture(window);
            with_app(|app| app.view.set_group(group));
        }
        Action::List(list) => {
            with_app(|app| app.view.set_list(list));
        }
        Action::From(from) => {
            with_app(|app| app.view.set_from(from));
        }
        Action::Program(time) => {
            if with_app(|app| app.view.page != Page::History) == Some(true) {
                open(window, Page::History);
            }
            with_app(|app| app.view.show_program(time));
        }
        Action::AllFreezes => {
            with_app(|app| app.view.set_list(0));
        }
        _ => {
            with_app(|app| {
                let choices = &mut app.view.settings;
                let switch = match action {
                    Action::ToggleAll => &mut choices.show_all,
                    Action::ToggleNet => &mut choices.net,
                    Action::ToggleStutter => &mut choices.stutter,
                    Action::ToggleNotify => &mut choices.notify,
                    Action::ToggleTop => &mut choices.top,
                    Action::ToggleSound => &mut choices.sound,
                    Action::ToggleWarnMemory => &mut choices.warn_memory,
                    Action::ToggleWarnHeat => &mut choices.warn_heat,
                    Action::ToggleWarnSlow => &mut choices.warn_slow,
                    Action::ToggleMayClose => &mut choices.may_close,
                    Action::ToggleMayStartup => &mut choices.may_startup,
                    Action::ToggleGames => &mut choices.games,
                    Action::ToggleSumUp => &mut choices.sum_up,
                    Action::ToggleAuto => &mut choices.auto,
                    _ => &mut false,
                };
                *switch = !*switch;
                match action {
                    Action::Mode(mode) => choices.mode = mode,
                    Action::Theme(theme) => choices.theme = theme,
                    Action::Palette(palette) => choices.palette = palette,
                    Action::Language(language) => choices.language = language,
                    Action::StutterMs(ms) => choices.stutter_ms = ms,
                    Action::Keep(days) => choices.keep_days = days,
                    _ => {}
                }
                choices.save();
                lang::choose(choices.language);
                app.net.set(choices.net);
                app.stutter.set(choices.stutter, choices.stutter_ms);
                *app.shared.lock().unwrap() = *choices;
                if matches!(action, Action::Mode(_) | Action::ToggleAll) {
                    app.view.mode_changed();
                }
            });
        }
    }
    if matches!(action, Action::Language(_)) {
        tray(window, NIM_MODIFY);
    }
    if with_app(|app| app.view.is_on(action)).flatten() != before {
        slide(window, action);
    }
    present(window);
}

/// Says what will be in the file, saves it, and shows it in its folder.
fn export_now(window: HWND) {
    let text = "This saves a report as a file on your desktop. It stays on this PC, and nothing is sent.\n\n\
         In it: past freezes and their reports, games, names of programs, and your processor, \
         memory, graphics card and Windows version.\n\nSave it?";
    let style = MB_YESNO | MB_ICONQUESTION;
    if message(Some(window), text, style) != IDYES {
        return;
    }
    match export::save() {
        Ok(path) => {
            use std::os::windows::process::CommandExt;
            let select = format!("/select,\"{}\"", path.display());
            let _ = std::process::Command::new("explorer.exe").raw_arg(select).spawn();
        }
        Err(e) => {
            message(Some(window), &format!("The file could not be saved.\n\n{e}"), MB_ICONERROR);
        }
    }
}

/// Asks, and sends exactly the text that the user could look at.
fn send_now(window: HWND) {
    if with_app(|app| matches!(app.view.sending, Sending::Now)) != Some(false) {
        return;
    }
    let text = send::text();
    let about = "Send a report of the last 30 days to the developer of WhyLag?\n\n\
         It goes over the internet and helps to improve the program.\n\n\
         In it: past freezes and their reports, games, names of programs, and your processor, \
         memory, graphics card and Windows version.\n\n\
         Your name and folders are not in it. Only the developer can read it, and it is deleted after 90 days.";
    let shown = log::folder().map(|f| f.join("to-send.txt"));
    let answer = loop {
        let answer = named_message(window, about, ["Send", "Look at it", "Cancel"]);
        let Some(file) = shown.as_ref().filter(|_| answer == IDNO) else { break answer };
        match std::fs::write(file, &text) {
            Ok(()) => {
                let file = HSTRING::from(file.as_path());
                unsafe { ShellExecuteW(None, w!("open"), &file, None, None, SW_SHOWNORMAL) };
            }
            Err(e) => {
                message(Some(window), &format!("The file could not be saved.\n\n{e}"), MB_ICONERROR);
            }
        }
    };
    if let Some(file) = shown {
        let _ = std::fs::remove_file(file);
    }
    if answer != IDYES {
        return;
    }
    let Some(result) = with_app(|app| {
        app.view.sending = Sending::Now;
        app.sent.clone()
    }) else {
        return;
    };
    let target = window.0 as isize;
    std::thread::spawn(move || {
        *result.lock().unwrap() = Some(send::send(&text));
        let _ = unsafe { PostMessageW(Some(HWND(target as _)), WM_SENT, WPARAM(0), LPARAM(0)) };
    });
    present(window);
}

fn sent(window: HWND) {
    with_app(|app| {
        if let Some(result) = app.sent.lock().unwrap().take() {
            app.view.sending = result.map_or_else(Sending::Failed, Sending::Sent);
        }
    });
    if unsafe { IsWindowVisible(window) }.as_bool() {
        fit(window);
        redraw(window);
    }
}

/// Ends waiting for a new shortcut and turns the current one back on.
fn stop_capture(window: HWND) {
    with_app(|app| {
        if std::mem::take(&mut app.view.capturing) {
            app.view.shortcut_ok = register(window, &app.view.settings);
        }
    });
}

fn key_down(window: HWND, key: VIRTUAL_KEY) {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    let Some((capturing, focused)) = with_app(|a| (a.view.capturing, a.view.focused())) else {
        return;
    };
    if capturing {
        let mods = down(VK_CONTROL) as u32 * settings::CTRL
            + down(VK_MENU) as u32 * settings::ALT
            + down(VK_SHIFT) as u32 * settings::SHIFT;
        if key == VK_ESCAPE {
            stop_capture(window);
        } else if settings::valid(mods, key.0 as u32) {
            with_app(|app| {
                let choices = &mut app.view.settings;
                (choices.mods, choices.key) = (mods, key.0 as u32);
                choices.save();
            });
            stop_capture(window);
            tray(window, NIM_MODIFY); // the tip shows the shortcut
        } else {
            return;
        }
        return present(window);
    }
    match key {
        VK_ESCAPE => hide(window),
        VK_TAB => {
            with_app(|app| app.view.move_focus(down(VK_SHIFT)));
            redraw(window);
        }
        VK_RETURN | VK_SPACE => {
            if let Some(action) = focused {
                act(window, action);
            }
        }
        _ => {}
    }
}

fn point(l: LPARAM) -> POINT {
    POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}

fn redraw(window: HWND) {
    let _ = unsafe { InvalidateRect(Some(window), None, false) };
}

/// Sizes the window to its content and shows it on the screen in use.
fn present(window: HWND) {
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let zoomed = IsZoomed(window).as_bool();
        let open = IsWindowVisible(window).as_bool();
        let reference = if open { window } else { GetForegroundWindow() };
        let area = work_area(MonitorFromWindow(reference, MONITOR_DEFAULTTONEAREST));
        if !open && !zoomed {
            // Move first: the size depends on the scaling of that screen.
            let (x, y) = (area.left + 50, area.top + 50);
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(window, None, x, y, 0, 0, flags);
        }
        let dpi = GetDpiForWindow(window);
        let Some((size, dark, colors)) = with_app(|app| {
            app.view.refresh_theme();
            (app.view.measure(dpi), app.view.dark(), app.view.title_colors())
        }) else {
            return;
        };
        let dark = windows::core::BOOL::from(dark);
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as _,
            size_of_val(&dark) as u32,
        );
        // The title bar looks like part of the page.
        for (what, color) in [DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR].into_iter().zip(colors) {
            let _ = DwmSetWindowAttribute(window, what, &color as *const _ as _, size_of_val(&color) as u32);
        }
        if zoomed {
            // Not ShowWindow: its first call in a program also restores the size.
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_SHOWWINDOW;
            let _ = SetWindowPos(window, None, 0, 0, 0, 0, flags);
            redraw(window);
            let _ = SetForegroundWindow(window);
            return;
        }
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: size.0,
            bottom: size.1,
        };
        let _ = AdjustWindowRectExForDpi(&mut frame, STYLE, false, WS_EX_TOPMOST, dpi);
        let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
        let mut at = RECT::default();
        let _ = GetWindowRect(window, &mut at);
        let (x, y) = if open {
            (at.left, at.top.min(area.bottom - height).max(area.top))
        } else {
            (
                (area.left + area.right - width) / 2,
                (area.top + area.bottom - height) / 2,
            )
        };
        let _ = SetWindowPos(window, Some(place(window)), x, y, width, height, SWP_SHOWWINDOW);
        redraw(window);
        let _ = SetForegroundWindow(window);
    }
}

/// Resizes the open window when a new row appeared or went away.
fn fit(window: HWND) {
    unsafe {
        if IsIconic(window).as_bool() || IsZoomed(window).as_bool() {
            return;
        }
        let dpi = GetDpiForWindow(window);
        let Some((width, height)) = with_app(|app| app.view.measure(dpi)) else { return };
        let mut now = RECT::default();
        let _ = GetClientRect(window, &mut now);
        if (now.right, now.bottom) != (width, height) {
            let mut frame = RECT { left: 0, top: 0, right: width, bottom: height };
            let _ = AdjustWindowRectExForDpi(&mut frame, STYLE, false, WS_EX_TOPMOST, dpi);
            let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(window, None, 0, 0, w, h, flags);
        }
    }
}

/// The window was minimized, maximized or restored. Nothing is drawn while
/// minimized, and the maximized window shows more.
fn resized(window: HWND, kind: u32, size: POINT) {
    if kind == SIZE_MINIMIZED {
        with_app(|app| app.minimized = true);
        stop_live(window);
        stop_capture(window);
        return;
    }
    let full = (kind == SIZE_MAXIMIZED).then_some((size.x, size.y));
    let dpi = unsafe { GetDpiForWindow(window) };
    let Some((before, changed, page)) = with_app(|app| {
        let before = std::mem::replace(&mut app.minimized, false);
        (before, app.view.set_full(full, dpi), app.view.page)
    }) else {
        return;
    };
    if changed {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(window, Some(place(window)), 0, 0, 0, 0, flags) };
    }
    if before || changed {
        match page {
            Page::Live => {
                with_app(|app| {
                    app.load_live();
                    app.view.load_history();
                });
                unsafe { SetTimer(Some(window), LIVE_TIMER, 1000, None) };
            }
            Page::History => {
                with_app(|app| {
                    app.view.load_history();
                    fill_report(app);
                });
                seen(window);
            }
            Page::Report | Page::Checkup | Page::Settings | Page::Welcome | Page::Install => {}
        }
        fit(window);
    }
    redraw(window);
}

fn work_area(monitor: HMONITOR) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = unsafe { GetMonitorInfoW(monitor, &mut info) };
    info.rcWork
}

fn tray(window: HWND, change: NOTIFY_ICON_MESSAGE) {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        ..Default::default()
    };
    let (shortcut, unseen) =
        with_app(|app| (app.view.settings.shortcut(), app.unseen)).unwrap_or_default();
    let news = if unseen { ": noticed a freeze" } else { "" };
    copy_text(&mut data.szTip, &tr(&format!("WhyLag? ({shortcut}){news}")));
    let icon = if unseen { 2 } else { 1 };
    unsafe {
        if let Ok(module) = GetModuleHandleW(None) {
            data.hIcon = LoadImageW(
                Some(module.into()),
                PCWSTR(icon as _),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_SHARED,
            )
            .map(|h| HICON(h.0))
            .unwrap_or_default();
        }
        let _ = Shell_NotifyIconW(change, &data);
    }
}

fn tray_menu(window: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, &HSTRING::from(tr("What just happened?")));
        let _ = AppendMenuW(menu, MF_STRING, MENU_HELP, &HSTRING::from(tr("Why is the PC slow?")));
        let _ = AppendMenuW(menu, MF_STRING, MENU_LIVE, &HSTRING::from(tr("Live readings")));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, &HSTRING::from(tr("Exit")));
        let side = if lang::arabic() { TPM_LAYOUTRTL } else { Default::default() };
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(window); // so a click elsewhere closes the menu
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | side, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
    }
}

extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_HOTKEY => investigate(window),
        WM_SHOW_AGAIN => home(window),
        WM_TIMER if w.0 == LIVE_TIMER => {
            with_app(App::load_live);
            fit(window);
            redraw(window);
        }
        WM_TIMER if w.0 == SLIDE_TIMER => {
            if with_app(|app| app.view.still_sliding()) != Some(true) {
                let _ = unsafe { KillTimer(Some(window), SLIDE_TIMER) };
            }
            redraw(window);
        }
        WM_TIMER if w.0 == CLOSE_TIMER => look_at_closing(window),
        WM_ALERT => alerted(window),
        WM_PROGRAM if unsafe { IsWindowVisible(window) }.as_bool() => {
            fit(window);
            redraw(window);
        }
        WM_CHECKED => {
            with_app(|app| {
                let result = app.checked.lock().unwrap().take();
                if let Some((_, checkup)) = result.filter(|r| r.0 == app.checkups) {
                    app.view.checkup = Some(checkup);
                }
            });
            if unsafe { IsWindowVisible(window) }.as_bool() {
                fit(window);
                redraw(window);
            }
        }
        WM_UPDATE => updated(window),
        WM_SENT => sent(window),
        WM_FROZE => froze(window, w.0 != 0, l.0 as u64),
        WM_TIMER if w.0 == NOTICE_TIMER => try_notice(window),
        WM_TRAY => match l.0 as u32 {
            NIN_BALLOONUSERCLICK => {
                match with_app(|app| app.told.take()).flatten() {
                    Some(Told::Report(time)) => open_saved(window, time),
                    Some(Told::Live) => open(window, Page::Live),
                    Some(Told::Help) => help(window),
                    Some(Told::Games) => {
                        open(window, Page::History);
                        act(window, Action::List(2));
                    }
                    None => {}
                }
            }
            WM_LBUTTONUP => investigate(window),
            WM_RBUTTONUP => tray_menu(window),
            _ => {}
        },
        WM_COMMAND => match w.0 & 0xFFFF {
            MENU_SHOW => investigate(window),
            MENU_LIVE => home(window),
            MENU_HELP => help(window),
            MENU_EXIT => {
                let _ = unsafe { DestroyWindow(window) };
            }
            _ => {}
        },
        WM_PAINT => {
            with_app(|app| app.view.paint(window));
        }
        WM_SIZE => resized(window, w.0 as u32, point(l)),
        WM_ACTIVATE => {
            // The user may come back from Windows Settings.
            let looking = with_app(|app| app.view.page == Page::Checkup) == Some(true);
            if w.0 & 0xFFFF != 0 && looking && unsafe { IsWindowVisible(window) }.as_bool() {
                check_up(window);
            }
            return unsafe { DefWindowProcW(window, message, w, l) };
        }
        WM_ERASEBKGND => return LRESULT(1), // paint covers everything
        WM_KEYDOWN => key_down(window, VIRTUAL_KEY(w.0 as u16)),
        // Alt and F10 combinations, only while choosing a shortcut.
        WM_SYSKEYDOWN if with_app(|a| a.view.capturing) == Some(true) => {
            key_down(window, VIRTUAL_KEY(w.0 as u16))
        }
        WM_LBUTTONUP => {
            if let Some(action) = with_app(|app| app.view.action_at(point(l))).flatten() {
                act(window, action);
            }
        }
        WM_MOUSEMOVE => {
            if with_app(|app| app.view.mouse_at(Some(point(l)))) == Some(true) {
                redraw(window);
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window,
                    dwHoverTime: 0,
                };
                let _ = unsafe { TrackMouseEvent(&mut track) };
            }
        }
        WM_MOUSELEAVE => {
            if with_app(|app| app.view.mouse_at(None)) == Some(true) {
                redraw(window);
            }
        }
        WM_SETCURSOR if l.0 as u16 as u32 == HTCLIENT => unsafe {
            let mut at = POINT::default();
            let _ = GetCursorPos(&mut at);
            let _ = ScreenToClient(window, &mut at);
            let over = with_app(|app| app.view.action_at(at)).flatten().is_some();
            let _ = SetCursor(LoadCursorW(None, if over { IDC_HAND } else { IDC_ARROW }).ok());
            return LRESULT(1);
        },
        WM_POWERBROADCAST if w.0 as u32 == PBT_APMRESUMEAUTOMATIC => {
            sampler::WOKE_UP.store(true, Ordering::Relaxed);
            return LRESULT(1);
        }

        WM_CLOSE => hide(window), // keeps watching; Exit is in the tray menu
        WM_DPICHANGED if unsafe { IsWindowVisible(window) }.as_bool() => {
            // SAFETY: Windows passes the suggested position in lParam.
            let r = unsafe { *(l.0 as *const RECT) };
            let dpi = (w.0 & 0xFFFF) as u32;
            if unsafe { IsZoomed(window) }.as_bool() {
                let (width, height) = (r.right - r.left, r.bottom - r.top);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                let _ = unsafe { SetWindowPos(window, None, r.left, r.top, width, height, flags) };
                redraw(window);
            } else if let Some((width, height)) = with_app(|app| app.view.measure(dpi)) {
                let mut f = RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                };
                unsafe {
                    let _ = AdjustWindowRectExForDpi(&mut f, STYLE, false, WS_EX_TOPMOST, dpi);
                    let _ = SetWindowPos(
                        window,
                        None,
                        r.left,
                        r.top,
                        f.right - f.left,
                        f.bottom - f.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    let _ = InvalidateRect(Some(window), None, false);
                }
            }
        }
        // Windows shuts down or the user signs out. Nothing runs after this.
        WM_ENDSESSION if w.0 != 0 => save_game(),
        WM_DESTROY => {
            save_game();
            tray(window, NIM_DELETE);
            unsafe { PostQuitMessage(0) };
        }
        _ => {
            // Explorer restarted, so the icon has to be added again.
            if with_app(|app| app.taskbar_created) == Some(message) {
                tray(window, NIM_ADD);
            }
            return unsafe { DefWindowProcW(window, message, w, l) };
        }
    }
    LRESULT(0)
}

/// Keeps the game being played, because WhyLag closes before it does.
fn save_game() {
    with_app(|app| {
        let over = app.playing.lock().unwrap().finish(log::now());
        if let Some(session) = over.filter(|_| app.view.settings.games) {
            games::add(session);
        }
    });
}

fn stop_live(window: HWND) {
    let _ = unsafe { KillTimer(Some(window), LIVE_TIMER) };
}

fn hide(window: HWND) {
    stop_live(window);
    stop_capture(window);
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows a question for a moment: cargo test --bins -- --ignored
    #[test]
    #[ignore]
    fn the_buttons_have_their_names_and_answers() {
        for (language, first) in [(1, "Send"), (2, "أرسل")] {
            lang::choose(language);
            for wanted in [IDYES, IDNO, IDCANCEL] {
                let click = std::thread::spawn(move || {
                    for _ in 0..100 {
                        std::thread::sleep(Duration::from_millis(30));
                        let Ok(found) = (unsafe { FindWindowW(w!("#32770"), w!("WhyLag?")) }) else { continue };
                        let mut text = [0u16; 50];
                        let length = unsafe { GetDlgItemTextW(found, IDYES.0, &mut text) } as usize;
                        let _ = unsafe { PostMessageW(Some(found), WM_COMMAND, WPARAM(wanted.0 as _), LPARAM(0)) };
                        return String::from_utf16_lossy(&text[..length]);
                    }
                    String::new()
                });
                let answer = named_message(HWND::default(), "Save it?", ["Send", "Look at it", "Cancel"]);
                assert_eq!((answer, click.join().unwrap().as_str()), (wanted, first));
            }
        }
    }
}
