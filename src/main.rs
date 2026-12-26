#![windows_subsystem = "windows"]
//! The window, the shortcut and the icon next to the clock.

mod view;

use whylag::{analyze::analyze, model::Sample, sampler};
use std::{cell::RefCell, mem::size_of};
use view::{Content, View};
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute},
            Gdi::{
                GetMonitorInfoW, HMONITOR, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
                MonitorFromWindow,
            },
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{
            HiDpi::{
                AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                GetDpiForWindow, SetProcessDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, VK_ESCAPE,
            },
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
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
/// Runs only while the live readings are on screen.
const LIVE_TIMER: usize = 1;

struct App {
    history: sampler::History,
    view: View,
    hotkey: bool,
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
            if let Ok(window) = FindWindowW(CLASS, None) {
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
            w!("WhyLag"),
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

        let hotkey =
            RegisterHotKey(Some(window), HOTKEY, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, b'W' as u32)
                .is_ok();
        let app = App {
            history: sampler::start(),
            view: View::new(Content::Live { hotkey, samples: Vec::new() }),
            hotkey,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        tray(window, true);
        show_live(window);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

fn show_live(window: HWND) {
    with_app(App::load_live);
    present(window);
    unsafe { SetTimer(Some(window), LIVE_TIMER, 1000, None) };
}

impl App {
    fn samples(&self) -> Vec<Sample> {
        self.history.lock().unwrap().iter().cloned().collect()
    }

    fn load_live(&mut self) {
        let samples = self.samples();
        self.view.set(Content::Live { hotkey: self.hotkey, samples });
    }
}

/// Answers "what just happened?" from the last minute of readings.
fn investigate(window: HWND) {
    stop_live(window); // the answer stays as it was when you asked
    with_app(|app| {
        let samples = app.samples();
        let report = analyze(&samples);
        app.view.set(Content::Report { report, samples });
    });
    present(window);
}

/// Sizes the window to its content and shows it on the screen in use.
fn present(window: HWND) {
    unsafe {
        let mut monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
        if IsWindowVisible(window).as_bool() {
            monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        }
        let area = work_area(monitor);
        // Move first: the size depends on the scaling of that screen.
        let _ = SetWindowPos(
            window,
            None,
            area.left + 50,
            area.top + 50,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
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
        let mut frame = RECT { left: 0, top: 0, right: size.0, bottom: size.1 };
        let _ = AdjustWindowRectExForDpi(&mut frame, STYLE, false, WS_EX_TOPMOST, dpi);
        let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            (area.left + area.right - width) / 2,
            (area.top + area.bottom - height) / 2,
            width,
            height,
            SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(window), None, false);
        let _ = SetForegroundWindow(window);
    }
}

fn work_area(monitor: HMONITOR) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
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
    for (to, from) in data.szTip.iter_mut().zip("WhyLag (Ctrl+Alt+W)".encode_utf16()) {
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
        let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, w!("What just happened?\tCtrl+Alt+W"));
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
        WM_SHOW_AGAIN => show_live(window),
        WM_TIMER if w.0 == LIVE_TIMER => {
            with_app(App::load_live);
            let _ = unsafe { InvalidateRect(Some(window), None, false) };
        }
        WM_TRAY => match l.0 as u32 {
            WM_LBUTTONUP => investigate(window),
            WM_RBUTTONUP => tray_menu(window),
            _ => {}
        },
        WM_COMMAND => match w.0 & 0xFFFF {
            MENU_SHOW => investigate(window),
            MENU_LIVE => show_live(window),
            MENU_EXIT => {
                let _ = unsafe { DestroyWindow(window) };
            }
            _ => {}
        },
        WM_PAINT => {
            with_app(|app| app.view.paint(window));
        }
        WM_ERASEBKGND => return LRESULT(1), // paint covers everything
        WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => hide(window),
        WM_CLOSE => hide(window), // keeps watching; Exit is in the tray menu
        WM_DPICHANGED if unsafe { IsWindowVisible(window) }.as_bool() => {
            // SAFETY: Windows passes the suggested position in lParam.
            let r = unsafe { *(l.0 as *const RECT) };
            let dpi = (w.0 & 0xFFFF) as u32;
            if let Some((width, height)) = with_app(|app| app.view.measure(dpi)) {
                let mut f = RECT { left: 0, top: 0, right: width, bottom: height };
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
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
}
