#![windows_subsystem = "windows"]
//! The window, the shortcut and the icon next to the clock.

mod view;

use std::{
    cell::RefCell,
    mem::size_of,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use view::{Action, Page, View};
use whylag::{
    analyze::analyze,
    log::{self, Entry},
    model::Sample,
    net::Net,
    sampler, saved,
    settings::{self, Settings},
    stutter::Stutter,
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
        },
        Graphics::{
            Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
            Gdi::{
                GetMonitorInfoW, HMONITOR, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
                MonitorFromWindow, ScreenToClient,
            },
        },
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Threading::CreateMutexW,
        },
        UI::{
            HiDpi::{
                AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                GetDpiForWindow, SetProcessDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                GetKeyState, HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, TME_LEAVE,
                TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey, VIRTUAL_KEY, VK_CONTROL,
                VK_ESCAPE, VK_MENU, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
            },
            Shell::{
                NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME,
                NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK,
                NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP,
                SHQueryUserNotificationState, Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

const CLASS: PCWSTR = w!("WhyLagWindow");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);
const HOTKEY: i32 = 1;
const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second copy of WhyLag to the one already running.
const WM_SHOW_AGAIN: u32 = WM_APP + 2;
/// The sampler noticed a freeze: whether to tell the user, and its time.
const WM_FROZE: u32 = WM_APP + 3;
const MENU_SHOW: usize = 1;
const MENU_EXIT: usize = 2;
const MENU_LIVE: usize = 3;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Runs only while the live readings are on screen.
const LIVE_TIMER: usize = 1;
/// Runs only while a notice waits for the user to leave the game.
const NOTICE_TIMER: usize = 2;
/// Runs only while a switch slides.
const SLIDE_TIMER: usize = 3;

struct App {
    history: sampler::History,
    view: View,
    net: Net,
    stutter: Stutter,
    auto: Arc<AtomicBool>,
    /// A freeze was noticed that the user has not looked at yet.
    unseen: bool,
    /// Freezes the user was not told about yet: the time of the last, and how many.
    waiting: Option<(u64, u32)>,
    /// The freeze in the notice on screen.
    told: Option<u64>,
    taskbar_created: u32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Never hold this while calling something that sends window messages.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

fn main() -> windows::core::Result<()> {
    unsafe {
        let _single = CreateMutexW(None, false, w!("WhyLag.SingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let quiet = std::env::args().any(|a| a == settings::QUIET);
            if let (false, Ok(window)) = (quiet, FindWindowW(CLASS, None)) {
                let mut pid = 0;
                GetWindowThreadProcessId(window, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let _ = PostMessageW(Some(window), WM_SHOW_AGAIN, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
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
            &HSTRING::from(concat!("WhyLag ", env!("CARGO_PKG_VERSION"))),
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
        let choices = Settings::load();
        let shortcut_ok = register(window, &choices);
        let net = Net::start(choices.net);
        let stutter = Stutter::start(choices.stutter);
        let auto = Arc::new(AtomicBool::new(choices.auto));
        let notice = auto.clone();
        let target = window.0 as isize;
        let history = sampler::start(net.clone(), stutter.clone(), move |samples| {
            if notice.load(Ordering::Relaxed) {
                let report = analyze(samples);
                if let Some(time) = log::add(Entry::new(&report, true), &report, samples) {
                    // A program that froze while closing is nothing to worry about.
                    let tell = report.lasted > 0.0 && !report.closed;
                    let (tell, time) = (WPARAM(tell as usize), LPARAM(time as isize));
                    let _ = PostMessageW(Some(HWND(target as _)), WM_FROZE, tell, time);
                }
            }
        });
        let app = App {
            history,
            view: View::new(choices, shortcut_ok),
            net,
            stutter,
            auto,
            unseen: false,
            waiting: None,
            told: None,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        tray(window, NIM_ADD);
        if !std::env::args().any(|a| a == settings::QUIET) {
            open(window, Page::Live);
        }

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
    }
    Ok(())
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
}

fn open(window: HWND, page: Page) {
    stop_capture(window);
    with_app(|app| {
        app.view.page = page;
        match page {
            Page::Live => app.view.samples = app.samples(),
            Page::History => app.view.load_history(),
            Page::Settings => app.view.startup = settings::starts_with_windows(),
            Page::Report => {}
        }
    });
    if page == Page::History {
        seen(window);
    }
    present(window);
    if page == Page::Live {
        unsafe { SetTimer(Some(window), LIVE_TIMER, 1000, None) };
    } else {
        stop_live(window);
    }
}

/// Answers "what just happened?" from the last minute of readings.
fn investigate(window: HWND) {
    stop_live(window); // the answer stays as it was when you asked
    stop_capture(window);
    with_app(|app| {
        let samples = app.samples();
        let report = analyze(&samples);
        let entry = Entry::new(&report, false);
        let time = entry.time;
        log::add(entry, &report, &samples);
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
    stop_notice(window);
    let had_dot = with_app(|app| {
        app.waiting = None;
        std::mem::take(&mut app.unseen)
    });
    if had_dot == Some(true) {
        tray(window, NIM_MODIFY);
    }
}

/// The sampler noticed a freeze by itself and it is over.
fn froze(window: HWND, tell: bool, time: u64) {
    let visible = unsafe { IsWindowVisible(window) }.as_bool();
    let (looking, waiting) = with_app(|app| {
        let looking = visible && app.view.page == Page::History;
        if looking {
            app.view.load_history();
        } else {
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

/// Shows the waiting notice, but never over a game or a full screen program.
fn try_notice(window: HWND) {
    let state = unsafe { SHQueryUserNotificationState() };
    if !state.is_ok_and(|s| s == QUNS_ACCEPTS_NOTIFICATIONS || s == QUNS_APP) {
        return;
    }
    stop_notice(window);
    let Some((time, count)) = with_app(|app| app.waiting.take()).flatten() else {
        return;
    };
    let Some((report, _)) = saved::load(time) else {
        return;
    };
    let name = report.frozen.as_deref().unwrap_or("The PC");
    let title = format!("{name} froze for about {:.0} seconds", report.lasted);
    let text = match count {
        1 => "Click to see what happened.".to_string(),
        n => format!("There were {n} freezes. Click to see the last one."),
    };
    with_app(|app| app.told = Some(time));
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_USER | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME,
        ..Default::default()
    };
    copy_text(&mut data.szInfoTitle, &title);
    copy_text(&mut data.szInfo, &text);
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
}

fn stop_notice(window: HWND) {
    let _ = unsafe { KillTimer(Some(window), NOTICE_TIMER) };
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
        Action::Settings => return open(window, Page::Settings),
        Action::Open(time) => return open_saved(window, time),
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
            let text = w!("Delete the whole list of past freezes?");
            let style = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2;
            if unsafe { MessageBoxW(Some(window), text, w!("WhyLag"), style) } == IDYES {
                log::clear();
            }
            return open(window, Page::History);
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
        Action::ToggleNet | Action::ToggleAuto | Action::ToggleNotify | Action::ToggleStutter => {
            with_app(|app| {
                let choices = &mut app.view.settings;
                match action {
                    Action::ToggleNet => choices.net = !choices.net,
                    Action::ToggleStutter => choices.stutter = !choices.stutter,
                    Action::ToggleNotify => choices.notify = !choices.notify,
                    _ => choices.auto = !choices.auto,
                }
                choices.save();
                app.net.set(choices.net);
                app.stutter.set(choices.stutter);
                app.auto.store(choices.auto, Ordering::Relaxed);
            });
        }
    }
    if with_app(|app| app.view.is_on(action)).flatten() != before {
        slide(window, action);
    }
    present(window);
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
        let open = IsWindowVisible(window).as_bool();
        let reference = if open { window } else { GetForegroundWindow() };
        let area = work_area(MonitorFromWindow(reference, MONITOR_DEFAULTTONEAREST));
        if !open {
            // Move first: the size depends on the scaling of that screen.
            let (x, y) = (area.left + 50, area.top + 50);
            let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(window, None, x, y, 0, 0, flags);
        }
        let dpi = GetDpiForWindow(window);
        let Some((size, dark)) = with_app(|app| {
            app.view.refresh_theme();
            (app.view.measure(dpi), app.view.dark())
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
        let topmost = Some(HWND_TOPMOST);
        let _ = SetWindowPos(window, topmost, x, y, width, height, SWP_SHOWWINDOW);
        redraw(window);
        let _ = SetForegroundWindow(window);
    }
}

/// Resizes the open window when a new row appeared or went away.
fn fit(window: HWND) {
    unsafe {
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
    copy_text(&mut data.szTip, &format!("WhyLag ({shortcut}){news}"));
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
        let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, w!("What just happened?"));
        let _ = AppendMenuW(menu, MF_STRING, MENU_LIVE, w!("Live readings"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Exit"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(window); // so a click elsewhere closes the menu
        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
    }
}

extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_HOTKEY => investigate(window),
        WM_SHOW_AGAIN => open(window, Page::Live),
        WM_TIMER if w.0 == LIVE_TIMER => {
            with_app(|app| app.view.samples = app.samples());
            fit(window);
            redraw(window);
        }
        WM_TIMER if w.0 == SLIDE_TIMER => {
            if with_app(|app| app.view.still_sliding()) != Some(true) {
                let _ = unsafe { KillTimer(Some(window), SLIDE_TIMER) };
            }
            redraw(window);
        }
        WM_FROZE => froze(window, w.0 != 0, l.0 as u64),
        WM_TIMER if w.0 == NOTICE_TIMER => try_notice(window),
        WM_TRAY => match l.0 as u32 {
            NIN_BALLOONUSERCLICK => {
                if let Some(time) = with_app(|app| app.told.take()).flatten() {
                    open_saved(window, time);
                }
            }
            WM_LBUTTONUP => investigate(window),
            WM_RBUTTONUP => tray_menu(window),
            _ => {}
        },
        WM_COMMAND => match w.0 & 0xFFFF {
            MENU_SHOW => investigate(window),
            MENU_LIVE => open(window, Page::Live),
            MENU_EXIT => {
                let _ = unsafe { DestroyWindow(window) };
            }
            _ => {}
        },
        WM_PAINT => {
            with_app(|app| app.view.paint(window));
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
            if let Some((width, height)) = with_app(|app| app.view.measure(dpi)) {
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
        WM_DESTROY => {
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

fn stop_live(window: HWND) {
    let _ = unsafe { KillTimer(Some(window), LIVE_TIMER) };
}

fn hide(window: HWND) {
    stop_live(window);
    stop_capture(window);
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
}
