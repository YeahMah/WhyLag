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
    sampler,
    settings::{self, Settings},
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
        },
        Graphics::{
            Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
            Gdi::{
                GetMonitorInfoW, HMONITOR, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
                MonitorFromWindow, ScreenToClient,
            },
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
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
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                Shell_NotifyIconW,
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
const MENU_SHOW: usize = 1;
const MENU_EXIT: usize = 2;
const MENU_LIVE: usize = 3;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Runs only while the live readings are on screen.
const LIVE_TIMER: usize = 1;

struct App {
    history: sampler::History,
    view: View,
    net: Net,
    auto: Arc<AtomicBool>,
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
        let auto = Arc::new(AtomicBool::new(choices.auto));
        let notice = auto.clone();
        let history = sampler::start(net.clone(), move |samples| {
            if notice.load(Ordering::Relaxed) {
                log::add(Entry::new(&analyze(samples), true));
            }
        });
        let app = App {
            history,
            view: View::new(choices, shortcut_ok),
            net,
            auto,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        tray(window, true);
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
            Page::History => app.view.entries = log::read(),
            Page::Settings => app.view.startup = settings::starts_with_windows(),
            Page::Report => {}
        }
    });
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
        log::add(Entry::new(&report, false));
        app.view.show_report(report, samples, &log::read());
    });
    present(window);
}

fn act(window: HWND, action: Action) {
    match action {
        Action::Live => return open(window, Page::Live),
        Action::History => return open(window, Page::History),
        Action::Settings => return open(window, Page::Settings),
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
        Action::ToggleNet | Action::ToggleAuto => {
            with_app(|app| {
                let choices = &mut app.view.settings;
                match action {
                    Action::ToggleNet => choices.net = !choices.net,
                    _ => choices.auto = !choices.auto,
                }
                choices.save();
                app.net.set(choices.net);
                app.auto.store(choices.auto, Ordering::Relaxed);
            });
        }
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
            tray(window, false); // the tip shows the shortcut
            tray(window, true);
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

fn tray(window: HWND, add: bool) {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        ..Default::default()
    };
    let shortcut = with_app(|app| app.view.settings.shortcut()).unwrap_or_default();
    for (to, from) in data
        .szTip
        .iter_mut()
        .zip(format!("WhyLag ({shortcut})").encode_utf16())
    {
        *to = from;
    }
    unsafe {
        if let Ok(module) = GetModuleHandleW(None) {
            data.hIcon = LoadImageW(
                Some(module.into()),
                PCWSTR(1 as _),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_SHARED,
            )
            .map(|h| HICON(h.0))
            .unwrap_or_default();
        }
        let _ = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &data);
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
        WM_TRAY => match l.0 as u32 {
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
            if with_app(|app| app.view.set_hover(app.view.action_at(point(l)))) == Some(true) {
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
            if with_app(|app| app.view.set_hover(None)) == Some(true) {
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
            tray(window, false);
            unsafe { PostQuitMessage(0) };
        }
        _ => {
            // Explorer restarted, so the icon has to be added again.
            if with_app(|app| app.taskbar_created) == Some(message) {
                tray(window, true);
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
