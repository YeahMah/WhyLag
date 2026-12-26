//! Draws the window. Nothing here runs while the window is hidden.

use std::time::{Duration, Instant};
use whylag::{
    analyze::{Report, Verdict, frozen_times},
    log::{self, Entry},
    model::{Sample, Usage},
    sampler::HISTORY_SECS,
    saved,
    settings::Settings,
};
use windows::{
    Win32::{
        Foundation::{COLORREF, FILETIME, HWND, POINT, RECT, SYSTEMTIME},
        Graphics::Gdi::*,
        System::{
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
            Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        },
        UI::HiDpi::GetDpiForWindow,
    },
    core::w,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Live,
    Report,
    History,
    Settings,
}

/// What a click does.
#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Live,
    History,
    Settings,
    ToggleStartup,
    ToggleNet,
    ToggleAuto,
    ToggleNotify,
    ToggleStutter,
    ChangeShortcut,
    ClearHistory,
    /// Opens the saved report of the freeze at this time.
    Open(u64),
    Copy,
    Exit,
}

struct Theme {
    back: COLORREF,
    text: COLORREF,
    soft: COLORREF,
    line: COLORREF,
    hover: COLORREF,
    bar: COLORREF,
    accent: COLORREF,
    hot: COLORREF,
    /// Behind the bars while something was frozen.
    mark: COLORREF,
    card: COLORREF,
    /// Behind the tabs.
    track: COLORREF,
    /// The open tab and the keys of the shortcut.
    raised: COLORREF,
    /// A switch that is off.
    off: COLORREF,
}

const fn rgb(hex: u32) -> COLORREF {
    COLORREF((hex & 0xFF) << 16 | hex & 0xFF00 | hex >> 16)
}

/// A color between two others: 0 is the first, 1 the second.
fn mix(from: COLORREF, to: COLORREF, part: f32) -> COLORREF {
    let channel = |shift: u32| {
        let (a, b) = ((from.0 >> shift & 0xFF) as f32, (to.0 >> shift & 0xFF) as f32);
        ((a + (b - a) * part).round() as u32) << shift
    };
    COLORREF(channel(0) | channel(8) | channel(16))
}

const DARK: Theme = Theme {
    back: rgb(0x1C1C1E),
    text: rgb(0xF4F4F5),
    soft: rgb(0xA1A1AA),
    line: rgb(0x2E2E32),
    hover: rgb(0x3F3F46),
    bar: rgb(0x71717A),
    accent: rgb(0xF59A1E),
    hot: rgb(0xF87171),
    mark: rgb(0x4A3216),
    card: rgb(0x27272B),
    track: rgb(0x27272B),
    raised: rgb(0x3F3F46),
    off: rgb(0x62626C),
};
const LIGHT: Theme = Theme {
    back: rgb(0xFFFFFF),
    text: rgb(0x18181B),
    soft: rgb(0x63636B),
    line: rgb(0xE8E8EB),
    hover: rgb(0xD4D4D8),
    bar: rgb(0xA1A1AA),
    accent: rgb(0xA85B00),
    hot: rgb(0xD92D20),
    mark: rgb(0xFCE4C4),
    card: rgb(0xF4F4F5),
    track: rgb(0xE8E8EB),
    raised: rgb(0xFFFFFF),
    off: rgb(0x8A8A93),
};

const WIDTH: i32 = 460;
const PAD: i32 = 28;
/// Where cards begin, and the space inside them.
const EDGE: i32 = 18;
const INSIDE: i32 = 16;
/// How long a switch takes to slide.
const SLIDE: Duration = Duration::from_millis(160);

/// Symbols in the icon font of Windows 11.
mod icon {
    pub const POWER: &str = "\u{E7E8}";
    pub const GLOBE: &str = "\u{E774}";
    pub const PAUSE: &str = "\u{E769}";
    pub const STOPWATCH: &str = "\u{E916}";
    pub const BELL: &str = "\u{EA8F}";
    pub const KEYBOARD: &str = "\u{E765}";
}
/// Readings at or above this are drawn in the warning color.
const HOT: f64 = 90.0;

/// How many past freezes fit in the window.
const SHOWN: usize = 8;

pub struct View {
    pub page: Page,
    pub samples: Vec<Sample>,
    pub entries: Vec<Entry>,
    /// Which of them have a report that can be opened.
    saved: Vec<u64>,
    pub settings: Settings,
    pub startup: bool,
    /// The shortcut works, so no other program has it.
    pub shortcut_ok: bool,
    /// Waiting for the user to press a new shortcut.
    pub capturing: bool,
    report: Option<Report>,
    /// "This happened before" for the report.
    repeats: Option<String>,
    /// When the report was made, in seconds since 1970.
    time: u64,
    /// The report is on the clipboard.
    pub copied: bool,
    dark: bool,
    buttons: Vec<(RECT, Action)>,
    charts: Charts,
    /// The second of the charts under the mouse.
    cursor: Option<i32>,
    hover: Option<Action>,
    focus: Option<Action>,
    /// The switch that is sliding, and since when.
    sliding: Option<(Action, Instant)>,
}

impl View {
    pub fn new(settings: Settings, shortcut_ok: bool) -> Self {
        Self {
            page: Page::Live,
            samples: Vec::new(),
            entries: Vec::new(),
            saved: Vec::new(),
            settings,
            startup: false,
            shortcut_ok,
            capturing: false,
            report: None,
            repeats: None,
            time: 0,
            copied: false,
            dark: true,
            buttons: Vec::new(),
            charts: Charts::default(),
            cursor: None,
            hover: None,
            focus: None,
            sliding: None,
        }
    }

    pub fn load_history(&mut self) {
        self.entries = log::read();
        self.saved = saved::list();
    }

    pub fn show_report(&mut self, report: Report, samples: Vec<Sample>, time: u64) {
        let entries = &log::read();
        self.time = time;
        self.copied = false;
        self.repeats = match &report.verdict {
            Verdict::Culprit(name, _) | Verdict::Froze(name) | Verdict::Stuttered(name) => {
                let count = log::count(entries, name, log::now());
                (count > 1).then(|| format!("{count} times in the last 7 days."))
            }
            Verdict::NotSure => None,
        };
        self.report = Some(report);
        self.samples = samples;
        self.page = Page::Report;
        self.focus = None;
    }

    pub fn action_at(&self, at: POINT) -> Option<Action> {
        let inside =
            |r: &RECT| (r.left..r.right).contains(&at.x) && (r.top..r.bottom).contains(&at.y);
        self.buttons.iter().find(|b| inside(&b.0)).map(|b| b.1)
    }

    /// True when the window has to be drawn again.
    pub fn mouse_at(&mut self, at: Option<POINT>) -> bool {
        let hover = at.and_then(|at| self.action_at(at));
        let cursor = at.and_then(|at| self.charts.second_at(at));
        let old = (self.hover, self.cursor);
        (self.hover, self.cursor) = (hover, cursor);
        old != (hover, cursor)
    }

    /// The report as plain text, to send to someone.
    pub fn report_text(&self) -> Option<String> {
        let report = self.report.as_ref()?;
        let (label, headline, note) = report.title();
        let mut lines = vec![format!(
            "WhyLag {}, {}",
            env!("CARGO_PKG_VERSION"),
            moment(self.time)
        )];
        lines.push(label.map_or(headline.into(), |l| format!("{l}: {headline}")));
        lines.extend(note.map(String::from));
        lines.push(String::new());
        lines.extend(report.details.iter().cloned());
        if let Some(tip) = &report.tip {
            lines.extend([String::new(), "What you can do:".into(), tip.clone()]);
        }
        lines.extend([String::new(), "Highest in the last minute:".into()]);
        for row in self.rows() {
            lines.push(format!("{}: {}", row.name, row.peak(&self.samples)));
        }
        Some(lines.join("\r\n"))
    }

    /// The charts that have something to show.
    fn rows(&self) -> Vec<Row> {
        let has = |f: fn(&Sample) -> bool| self.samples.iter().any(f);
        let mut rows = vec![
            Row::percent("CPU", |s| s.cpu),
            Row::percent("Memory", Sample::mem_percent),
        ];
        if has(|s| s.gpu.is_some()) {
            rows.push(Row::percent("Graphics", Sample::gpu_percent));
        }
        if has(|s| s.degrees() > 0.0) {
            rows.push(Row {
                name: "GPU heat",
                value: Sample::degrees,
                show: |s| match s.degrees() {
                    0.0 => "-".into(),
                    degrees => format!("{degrees:.0} °C"),
                },
            });
        }
        rows.push(Row::percent("Disk", Sample::disk_percent));
        let live = matches!(self.page, Page::Live);
        if (live && self.settings.net) || (!live && has(|s| s.net.is_some())) {
            rows.push(Row {
                name: "Internet",
                value: net_level,
                show: net_text,
            });
        }
        rows
    }

    /// Whether a switch is on. None for everything that is not a switch.
    pub fn is_on(&self, action: Action) -> Option<bool> {
        Some(match action {
            Action::ToggleStartup => self.startup,
            Action::ToggleNet => self.settings.net,
            Action::ToggleAuto => self.settings.auto,
            Action::ToggleNotify => self.settings.notify,
            Action::ToggleStutter => self.settings.stutter,
            _ => return None,
        })
    }

    pub fn slide(&mut self, action: Action) {
        self.sliding = Some((action, Instant::now()));
    }

    /// False once the switch has arrived.
    pub fn still_sliding(&mut self) -> bool {
        self.sliding = self.sliding.filter(|s| s.1.elapsed() < SLIDE);
        self.sliding.is_some()
    }

    /// Where the knob of a switch is: 0 is off, 1 is on.
    fn knob(&self, action: Action) -> f32 {
        let done = match self.sliding {
            Some((a, since)) if a == action => {
                (since.elapsed().as_secs_f32() / SLIDE.as_secs_f32()).min(1.0)
            }
            _ => 1.0,
        };
        let eased = 1.0 - (1.0 - done).powi(3);
        if self.is_on(action) == Some(true) { eased } else { 1.0 - eased }
    }

    pub fn focused(&self) -> Option<Action> {
        self.focus
    }

    pub fn move_focus(&mut self, back: bool) {
        let count = self.buttons.len();
        if count == 0 {
            return;
        }
        let at = self.buttons.iter().position(|b| Some(b.1) == self.focus);
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(i), false) => (i + 1) % count,
            (Some(i), true) => (i + count - 1) % count,
        };
        self.focus = Some(self.buttons[next].1);
    }

    pub fn dark(&self) -> bool {
        self.dark
    }

    /// Follows the light or dark setting of Windows apps.
    pub fn refresh_theme(&mut self) {
        let (mut light, mut size) = (1u32, 4u32);
        let _ = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut light as *mut u32 as _),
                Some(&mut size),
            )
        };
        self.dark = light == 0;
    }

    /// Window content size in pixels.
    pub fn measure(&self, dpi: u32) -> (i32, i32) {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut pen = Pen::new(dc, dpi, self.theme(), false);
            self.layout(&mut pen);
            let size = (pen.px(WIDTH), pen.y);
            drop(pen);
            let _ = DeleteDC(dc);
            size
        }
    }

    pub fn paint(&mut self, window: HWND) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let screen = BeginPaint(window, &mut ps);
            let (width, height) = self.measure(GetDpiForWindow(window));
            // Draw off screen and copy once, so nothing flickers.
            let dc = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // the first row is the top one
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                let _ = EndPaint(window, &ps);
                return;
            };
            let old = SelectObject(dc, bitmap.into());
            let mut pen = Pen::new(dc, GetDpiForWindow(window), self.theme(), true);
            // SAFETY: the bitmap has this many pixels and is deleted after the pen.
            pen.pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (width * height) as usize);
            pen.stride = width;
            pen.cursor = self.cursor;
            pen.fill(
                RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                },
                pen.theme.back,
            );
            self.layout(&mut pen);
            let buttons = std::mem::take(&mut pen.buttons);
            let charts = std::mem::take(&mut pen.charts);
            drop(pen);
            (self.buttons, self.charts) = (buttons, charts);
            let _ = BitBlt(screen, 0, 0, width, height, Some(dc), 0, 0, SRCCOPY);
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            let _ = EndPaint(window, &ps);
        }
    }

    fn theme(&self) -> &'static Theme {
        if self.dark { &DARK } else { &LIGHT }
    }

    fn layout(&self, p: &mut Pen) {
        p.space(14);
        self.tabs(p);
        p.space(20);
        match self.page {
            Page::Live => self.live(p),
            Page::Report => self.report(p),
            Page::History => self.history(p),
            Page::Settings => self.settings(p),
        }
        p.space(20);
    }

    fn state(&self, action: Action) -> (bool, bool) {
        (self.hover == Some(action), self.focus == Some(action))
    }

    fn tabs(&self, p: &mut Pen) {
        let (left, right) = (p.px(EDGE), p.px(WIDTH - EDGE));
        let r = RECT {
            left,
            top: p.y,
            right,
            bottom: p.y + p.px(36),
        };
        p.round(r, 10, p.theme.track);
        let tabs = [
            ("Live", Action::Live, Page::Live),
            ("History", Action::History, Page::History),
            ("Settings", Action::Settings, Page::Settings),
        ];
        let gap = p.px(3);
        let width = (right - left - gap * 2) / tabs.len() as i32;
        for (i, (name, action, page)) in tabs.into_iter().enumerate() {
            let left = left + gap + width * i as i32;
            let r = RECT {
                left,
                top: r.top + gap,
                right: left + width,
                bottom: r.bottom - gap,
            };
            p.tab(r, name, action, self.page == page, self.state(action));
        }
        p.y = r.bottom;
    }

    fn live(&self, p: &mut Pen) {
        let samples = &self.samples;
        p.text("Watching now", 26, true, p.theme.text);
        p.space(8);
        let shortcut = self.settings.shortcut();
        if self.shortcut_ok {
            let text = format!("Something froze? Press {shortcut} to see what caused it.");
            p.text(&text, 15, false, p.theme.soft);
        } else {
            let text = format!(
                "Another program already uses {shortcut}. Choose a different shortcut in Settings."
            );
            p.text(&text, 15, false, p.theme.hot);
        }
        p.space(20);

        let now = samples.last();
        let top = |list: fn(&Sample) -> &Vec<Usage>| now.and_then(|s| list(s).first());
        let gb = |bytes: f64| bytes / (1u64 << 30) as f64;
        for row in self.rows() {
            p.chart(&row, samples, now.map_or(String::new(), row.show), false);
            p.most(match row.name {
                "CPU" => top(|s| &s.top_cpu).map(|u| format!("{}, {:.0}%", u.name, u.value)),
                "Memory" => {
                    top(|s| &s.top_ram).map(|u| format!("{}, {:.1} GB", u.name, gb(u.value)))
                }
                "Graphics" => top(|s| &s.top_gpu)
                    .filter(|u| u.value >= 1.0)
                    .map(|u| format!("{}, {:.0}%", u.name, u.value)),
                "Disk" => top(|s| &s.top_io)
                    .filter(|u| u.value >= 1e5)
                    .map(|u| format!("{}, {:.1} MB/s", u.name, u.value / 1e6)),
                _ => {
                    p.space(4);
                    continue;
                }
            });
        }
        p.space(2);
        let text = "You can close this window. WhyLag keeps watching.";
        p.under_charts(text, samples, log::now());
    }

    fn report(&self, p: &mut Pen) {
        let Some(report) = &self.report else { return };
        let samples = &self.samples;
        let (label, headline, note) = report.title();
        if let Some(label) = label {
            p.text(label, 13, true, p.theme.accent);
            p.space(2);
        }
        p.text(headline, 26, true, p.theme.text);
        let remarks: Vec<&str> = note.into_iter().chain(self.repeats.as_deref()).collect();
        if !remarks.is_empty() {
            p.space(2);
            p.text(&remarks.join(". "), 13, false, p.theme.soft);
        }
        p.space(14);
        for line in &report.details {
            p.text(line, 15, false, p.theme.text);
            p.space(6);
        }
        if let Some(tip) = &report.tip {
            p.space(8);
            p.text("What you can do", 13, true, p.theme.accent);
            p.space(2);
            p.text(tip, 15, false, p.theme.text);
            p.space(6);
        }
        p.space(14);
        p.line();
        p.space(18);
        for row in self.rows() {
            let peak = row.peak(samples);
            p.chart(&row, samples, peak, true);
        }
        p.space(2);
        let mut text = format!("The minute before {}.", moment(self.time));
        let froze = !frozen_times(samples).is_empty();
        let stuttered = samples.iter().any(|s| s.hitches.count > 0);
        text += match (froze, stuttered) {
            (true, true) => " Colored: frozen or stuttering.",
            (true, false) => " Colored: frozen.",
            (false, true) => " Colored: stuttering.",
            (false, false) => "",
        };
        p.under_charts(&text, samples, self.time);
        p.space(14);
        let text = if self.copied { "Copied" } else { "Copy report" };
        p.button(text, Action::Copy, self.state(Action::Copy));
    }

    fn history(&self, p: &mut Pen) {
        p.text("Past freezes", 26, true, p.theme.text);
        p.space(8);
        let text = if self.entries.is_empty() {
            "Nothing yet. When something freezes, it shows up here.".to_string()
        } else if let Some((name, count)) = log::repeat_offender(&self.entries, log::now()) {
            format!("{name} came up {count} times in the last 7 days.")
        } else {
            "No program came up more than once in the last 7 days.".into()
        };
        p.text(&text, 15, false, p.theme.soft);
        p.space(18);
        if !self.entries.is_empty() {
            p.card(|p| {
                p.space(10);
                for e in self.entries.iter().rev().take(SHOWN) {
                    let name = if e.name.is_empty() {
                        "Not sure"
                    } else {
                        &e.name
                    };
                    let how = if e.auto { ", noticed by WhyLag" } else { "" };
                    let open = Action::Open(e.time);
                    let open = self.saved.contains(&e.time).then_some((open, self.state(open)));
                    p.entry(name, &format!("{}{how}", e.cause.text()), &when(e.time), open);
                }
            });
            p.space(14);
            let action = Action::ClearHistory;
            p.button("Clear history", action, self.state(action));
            p.space(12);
        }
        let text = if self.saved.is_empty() {
            "This list is only on this PC."
        } else {
            "Click a freeze to see its report. This list is only on this PC."
        };
        p.text(text, 12, false, p.theme.soft);
    }

    fn settings(&self, p: &mut Pen) {
        p.text("Settings", 26, true, p.theme.text);
        p.space(14);
        let notice = if self.settings.auto {
            "A small notice once you left the game."
        } else {
            "Works only with \"Notice freezes by itself\"."
        };
        let switches = [
            (
                icon::POWER,
                "Start with Windows",
                "Starts quietly, without this window.",
                Action::ToggleStartup,
            ),
            (
                icon::GLOBE,
                "Check the internet",
                "Only pings your router and 1.1.1.1.",
                Action::ToggleNet,
            ),
            (
                icon::PAUSE,
                "Notice freezes by itself",
                "Adds them to History quietly.",
                Action::ToggleAuto,
            ),
            (
                icon::STOPWATCH,
                "Notice short stutters",
                "Times the game, changes nothing in it.",
                Action::ToggleStutter,
            ),
            (icon::BELL, "Tell me after a freeze", notice, Action::ToggleNotify),
        ];
        p.card(|p| {
            for (i, (icon, name, about, action)) in switches.into_iter().enumerate() {
                if i > 0 {
                    p.divider();
                }
                let width = p.px(44);
                p.option(icon, name, about, width, |p, r| {
                    p.switch(r, self.knob(action), action, self.state(action));
                });
            }
        });
        p.space(12);

        let shortcut = self.settings.shortcut();
        let about = if self.capturing {
            "Press the new keys now, with Ctrl or Alt. Esc cancels."
        } else if self.shortcut_ok {
            "Click the keys to change them."
        } else {
            "Another program uses these keys. Click to choose others."
        };
        let keys: Vec<&str> = if self.capturing {
            vec!["Press keys"]
        } else {
            shortcut.split('+').collect()
        };
        let action = Action::ChangeShortcut;
        p.card(|p| {
            let width = p.keys_width(&keys);
            p.option(icon::KEYBOARD, "Shortcut", about, width, |p, r| {
                p.keys(r, &keys, self.capturing, action, self.state(action));
            });
        });
        p.space(16);
        let action = Action::Exit;
        p.button("Exit WhyLag", action, self.state(action));
        p.space(12);
        let version = concat!("WhyLag ", env!("CARGO_PKG_VERSION"));
        p.text(version, 12, false, p.theme.soft);
    }
}

/// Chart height for the internet: 300 ms or no answer fills it.
fn net_level(s: &Sample) -> f64 {
    s.net
        .map_or(0.0, |n| n.ms.map_or(100.0, |ms| (ms / 3.0).min(100.0)))
}

fn net_text(s: &Sample) -> String {
    match s.net {
        None => "waiting".into(),
        Some(n) => n.ms.map_or("no answer".into(), |ms| format!("{ms:.0} ms")),
    }
}

/// One chart.
struct Row {
    name: &'static str,
    /// Bar height, 0-100.
    value: fn(&Sample) -> f64,
    show: fn(&Sample) -> String,
}

impl Row {
    fn percent(name: &'static str, value: fn(&Sample) -> f64) -> Self {
        let show: fn(&Sample) -> String = match name {
            "CPU" => |s| format!("{:.0}%", s.cpu),
            "Memory" => |s| format!("{:.0}%", s.mem_percent()),
            "Graphics" => |s| format!("{:.0}%", s.gpu_percent()),
            _ => |s| format!("{:.0}%", s.disk_percent()),
        };
        Self { name, value, show }
    }

    fn highest<'a>(&self, samples: &'a [Sample]) -> Option<&'a Sample> {
        samples
            .iter()
            .max_by(|a, b| (self.value)(a).total_cmp(&(self.value)(b)))
    }

    fn peak(&self, samples: &[Sample]) -> String {
        match self.highest(samples) {
            Some(s) if s.net.is_some_and(|n| n.ms.is_none()) && self.name == "Internet" => {
                "dropped".into()
            }
            Some(s) => format!("peak {}", (self.show)(s)),
            None => String::new(),
        }
    }
}

/// Where the charts are in the window.
#[derive(Default)]
struct Charts {
    area: RECT,
    /// Width of one second.
    step: i32,
}

impl Charts {
    /// Which second is at this point, 0 for the oldest.
    fn second_at(&self, at: POINT) -> Option<i32> {
        let a = &self.area;
        let inside = (a.left..a.right).contains(&at.x) && (a.top..a.bottom).contains(&at.y);
        (inside && self.step > 0).then(|| (at.x - a.left) / self.step)
    }
}

const SECONDS: i32 = HISTORY_SECS as i32;

/// The seconds of a chart that lie between two times.
fn seconds(samples: &[Sample], from: f64, to: f64) -> std::ops::Range<i32> {
    let now = samples.last().map_or(0.0, |s| s.t);
    let end = (SECONDS - (now - to).round() as i32).min(SECONDS);
    (end - ((to - from).round() as i32).max(1)).max(0)..end
}

/// The reading shown at one second of a chart.
fn reading(samples: &[Sample], second: i32) -> Option<&Sample> {
    samples
        .iter()
        .rfind(|s| seconds(samples, s.t - s.dt, s.t).contains(&second))
}

/// Local date and time, such as "Dec 26, 04:15".
fn when(unix: u64) -> String {
    let (month, t) = local(unix);
    format!("{month} {}, {:02}:{:02}", t.wDay, t.wHour, t.wMinute)
}

/// The same with seconds.
fn moment(unix: u64) -> String {
    format!("{}:{:02}", when(unix), local(unix).1.wSecond)
}

fn local(unix: u64) -> (&'static str, SYSTEMTIME) {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let ticks = unix
        .saturating_mul(10_000_000)
        .saturating_add(116_444_736_000_000_000);
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut t) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&file, &mut utc);
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut t);
    }
    let month = MONTHS
        .get((t.wMonth as usize).wrapping_sub(1))
        .unwrap_or(&"");
    (month, t)
}

#[derive(Clone, Copy, PartialEq)]
enum Face {
    Normal,
    Bold,
    Icons,
}

/// Draws from top to bottom, or only measures when `draw` is false.
struct Pen<'a> {
    dc: HDC,
    /// The bitmap being drawn on, row by row. Empty when only measuring.
    pixels: &'a mut [u32],
    stride: i32,
    dpi: i32,
    theme: &'static Theme,
    draw: bool,
    y: i32,
    fonts: Vec<(i32, Face, HFONT)>,
    original: Option<HGDIOBJ>,
    buttons: Vec<(RECT, Action)>,
    charts: Charts,
    cursor: Option<i32>,
}

impl Pen<'_> {
    fn new(dc: HDC, dpi: u32, theme: &'static Theme, draw: bool) -> Self {
        unsafe { SetBkMode(dc, TRANSPARENT) };
        Self {
            dc,
            pixels: &mut [],
            stride: 0,
            dpi: dpi as i32,
            theme,
            draw,
            y: 0,
            fonts: Vec::new(),
            original: None,
            buttons: Vec::new(),
            charts: Charts::default(),
            cursor: None,
        }
    }

    fn px(&self, v: i32) -> i32 {
        (v * self.dpi + 48) / 96
    }

    fn space(&mut self, v: i32) {
        self.y += self.px(v);
    }

    fn fill(&self, r: RECT, color: COLORREF) {
        if self.draw {
            unsafe {
                SetDCBrushColor(self.dc, color);
                FillRect(self.dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
            }
        }
    }

    /// A filled box with smooth round corners.
    fn round(&mut self, r: RECT, radius: i32, color: COLORREF) {
        self.shape(r, self.px(radius) as f32, None, color);
    }

    /// GDI has no smooth edges, so this blends the edge pixels itself. With
    /// `border` it draws only a line of that width along the inside.
    fn shape(&mut self, r: RECT, radius: f32, border: Option<f32>, color: COLORREF) {
        if self.pixels.is_empty() {
            return;
        }
        let _ = unsafe { GdiFlush() }; // GDI must be done before touching the pixels
        let half = ((r.right - r.left) as f32 / 2.0, (r.bottom - r.top) as f32 / 2.0);
        let center = (r.left as f32 + half.0, r.top as f32 + half.1);
        let radius = radius.min(half.0).min(half.1);
        let rows = self.pixels.len() as i32 / self.stride;
        // Bitmaps keep red and blue the other way around.
        let color = COLORREF(rgb(color.0).0);
        let (from, to) = (r.left.max(0), r.right.min(self.stride));
        let corner = radius.ceil() as i32;
        for y in r.top.max(0)..r.bottom.min(rows) {
            // Only the corners need blending. The rest is filled at once.
            let mut solid = to..to;
            if border.is_none() {
                let straight = (r.top + corner..r.bottom - corner).contains(&y);
                let inset = if straight { 0 } else { corner };
                let start = (r.left + inset).clamp(from, to.max(from));
                solid = start..(r.right - inset).clamp(start, to.max(start));
                let row = y * self.stride;
                let cells = (row + solid.start) as usize..(row + solid.end) as usize;
                self.pixels[cells].fill(color.0);
            }
            for x in (from..solid.start).chain(solid.end..to) {
                // Distance from the edge of the shape, negative inside.
                let dx = (x as f32 + 0.5 - center.0).abs() - half.0 + radius;
                let dy = (y as f32 + 0.5 - center.1).abs() - half.1 + radius;
                let mut away = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
                if let Some(width) = border {
                    away = away.max(-width - away);
                }
                let cover = (0.5 - away).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let pixel = &mut self.pixels[(y * self.stride + x) as usize];
                    *pixel = mix(COLORREF(*pixel), color, cover).0;
                }
            }
        }
    }

    /// Draws a card behind whatever `content` draws.
    fn card(&mut self, content: impl Fn(&mut Self)) {
        let top = self.y;
        if self.draw {
            // Measure first, because the card has to be behind its content.
            let buttons = self.buttons.len();
            let pixels = std::mem::take(&mut self.pixels);
            self.draw = false;
            content(self);
            self.draw = true;
            self.pixels = pixels;
            self.buttons.truncate(buttons);
            let r = RECT {
                left: self.px(EDGE),
                top,
                right: self.px(WIDTH - EDGE),
                bottom: self.y,
            };
            self.round(r, 12, self.theme.card);
            self.y = top;
        }
        content(self);
    }

    /// A thin line between two rows of a card.
    fn divider(&mut self) {
        let r = RECT {
            left: self.px(EDGE + INSIDE + 34),
            top: self.y,
            right: self.px(WIDTH - EDGE),
            bottom: self.y + self.px(1).max(1),
        };
        self.fill(r, self.theme.line);
        self.y = r.bottom;
    }

    fn font(&mut self, size: i32, bold: bool, color: COLORREF) {
        self.face(size, if bold { Face::Bold } else { Face::Normal }, color);
    }

    fn face(&mut self, size: i32, face: Face, color: COLORREF) {
        let known = self
            .fonts
            .iter()
            .find(|f| (f.0, f.1) == (size, face))
            .map(|f| f.2);
        let font = known.unwrap_or_else(|| {
            let font = unsafe {
                CreateFontW(
                    -self.px(size),
                    0,
                    0,
                    0,
                    if face == Face::Bold { FW_SEMIBOLD } else { FW_NORMAL }.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    if face == Face::Icons { w!("Segoe Fluent Icons") } else { w!("Segoe UI") },
                )
            };
            self.fonts.push((size, face, font));
            font
        });
        unsafe {
            let old = SelectObject(self.dc, font.into());
            self.original.get_or_insert(old);
            SetTextColor(self.dc, color);
        }
    }

    fn text(&mut self, text: &str, size: i32, bold: bool, color: COLORREF) {
        let (left, right) = (self.px(PAD), self.px(WIDTH - PAD));
        self.text_in(left, right, text, size, bold, color);
    }

    /// Text between two sides, in as many lines as it needs.
    fn text_in(
        &mut self,
        left: i32,
        right: i32,
        text: &str,
        size: i32,
        bold: bool,
        color: COLORREF,
    ) {
        self.font(size, bold, color);
        let mut units: Vec<u16> = text.encode_utf16().collect();
        let mut r = RECT {
            left,
            top: self.y,
            right,
            bottom: self.y,
        };
        // Program names can be long and have no spaces, so allow breaks inside.
        let format = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
        unsafe {
            DrawTextW(self.dc, &mut units, &mut r, format | DT_CALCRECT);
            r.right = right;
            if self.draw {
                DrawTextW(self.dc, &mut units, &mut r, format);
            }
        }
        self.y = r.bottom;
    }

    /// Text in one line inside a box.
    fn label(
        &mut self,
        text: &str,
        mut r: RECT,
        size: i32,
        bold: bool,
        color: COLORREF,
        align: DRAW_TEXT_FORMAT,
    ) {
        if self.draw && !text.is_empty() {
            self.font(size, bold, color);
            let mut units: Vec<u16> = text.encode_utf16().collect();
            let format = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align;
            unsafe { DrawTextW(self.dc, &mut units, &mut r, format) };
        }
    }

    fn width(&mut self, text: &str, size: i32, bold: bool) -> i32 {
        self.font(size, bold, self.theme.text);
        let mut units: Vec<u16> = text.encode_utf16().collect();
        let mut r = RECT::default();
        unsafe {
            DrawTextW(
                self.dc,
                &mut units,
                &mut r,
                DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT,
            )
        };
        r.right
    }

    /// Outline for the button chosen with the Tab key.
    fn outline(&mut self, r: RECT, radius: i32) {
        let (radius, width) = (self.px(radius) as f32, self.px(2) as f32);
        self.shape(r, radius, Some(width), self.theme.text);
    }

    fn tab(
        &mut self,
        r: RECT,
        name: &str,
        action: Action,
        open: bool,
        (hover, focus): (bool, bool),
    ) {
        if open {
            self.round(r, 7, self.theme.raised);
        }
        let color = if open || hover {
            self.theme.text
        } else {
            self.theme.soft
        };
        self.label(name, r, 14, true, color, DT_CENTER);
        if focus {
            self.outline(r, 7);
        }
        self.buttons.push((r, action));
    }

    /// Slides from left (0, off) to right (1, on).
    fn switch(&mut self, r: RECT, at: f32, action: Action, (hover, focus): (bool, bool)) {
        let height = r.bottom - r.top;
        let mut track = mix(self.theme.off, self.theme.accent, at);
        if hover {
            track = mix(track, self.theme.text, 0.12);
        }
        self.shape(r, height as f32 / 2.0, None, track);
        let inset = self.px(4);
        let size = height - inset * 2;
        let travel = (r.right - r.left - inset * 2 - size) as f32;
        let left = r.left + inset + (travel * at).round() as i32;
        let knob = RECT {
            left,
            top: r.top + inset,
            right: left + size,
            bottom: r.top + inset + size,
        };
        self.shape(knob, size as f32 / 2.0, None, self.theme.back);
        let m = self.px(4);
        let around = RECT {
            left: r.left - m,
            top: r.top - m,
            right: r.right + m,
            bottom: r.bottom + m,
        };
        if focus {
            self.outline(around, 40);
        }
        self.buttons.push((around, action));
    }

    fn key_width(&mut self, key: &str) -> i32 {
        (self.width(key, 13, true) + self.px(16)).max(self.px(28))
    }

    fn keys_width(&mut self, keys: &[&str]) -> i32 {
        let gaps = self.px(4) * (keys.len() as i32 - 1);
        keys.iter().map(|k| self.key_width(k)).sum::<i32>() + gaps
    }

    /// The shortcut, each key drawn like one on a keyboard.
    fn keys(
        &mut self,
        r: RECT,
        keys: &[&str],
        on: bool,
        action: Action,
        (hover, focus): (bool, bool),
    ) {
        let (mut back, color) = if on {
            (self.theme.accent, self.theme.back)
        } else {
            (self.theme.raised, self.theme.text)
        };
        if hover {
            back = mix(back, self.theme.text, 0.12);
        }
        let mut left = r.left;
        for key in keys {
            let right = left + self.key_width(key);
            let cap = RECT { left, right, ..r };
            self.round(cap, 6, back);
            self.label(key, cap, 13, true, color, DT_CENTER);
            left = right + self.px(4);
        }
        let m = self.px(4);
        let around = RECT {
            left: r.left - m,
            top: r.top - m,
            right: r.right + m,
            bottom: r.bottom + m,
        };
        if focus {
            self.outline(around, 9);
        }
        self.buttons.push((around, action));
    }

    fn button(&mut self, text: &str, action: Action, state: (bool, bool)) {
        let left = self.px(PAD);
        let right = left + self.width(text, 13, true) + self.px(28);
        let r = RECT {
            left,
            top: self.y,
            right,
            bottom: self.y + self.px(30),
        };
        let (hover, focus) = state;
        let back = if hover {
            self.theme.hover
        } else {
            self.theme.line
        };
        self.round(r, 8, back);
        self.label(text, r, 13, true, self.theme.text, DT_CENTER);
        if focus {
            self.outline(r, 8);
        }
        self.buttons.push((r, action));
        self.y = r.bottom;
    }

    /// One setting in a card: icon, name, short explanation, and on the right
    /// a control of this width.
    fn option(
        &mut self,
        icon: &str,
        name: &str,
        about: &str,
        width: i32,
        control: impl Fn(&mut Self, RECT),
    ) {
        self.space(11);
        let top = self.y;
        let left = self.px(EDGE + INSIDE);
        let right = self.px(WIDTH - EDGE - INSIDE);
        let (from, to) = (left + self.px(34), right - width - self.px(14));
        self.text_in(from, to, name, 15, true, self.theme.text);
        self.text_in(from, to, about, 13, false, self.theme.soft);
        let bottom = self.y;
        if self.draw {
            self.face(18, Face::Icons, self.theme.accent);
            let mut units: Vec<u16> = icon.encode_utf16().collect();
            let mut r = RECT {
                left,
                top,
                right: from,
                bottom,
            };
            let format = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_LEFT;
            unsafe { DrawTextW(self.dc, &mut units, &mut r, format) };
        }
        let height = self.px(26);
        let top = top + (bottom - top - height) / 2;
        control(
            self,
            RECT {
                left: right - width,
                top,
                right,
                bottom: top + height,
            },
        );
        self.space(12);
    }

    /// One past freeze. With a report, a click opens it.
    fn entry(
        &mut self,
        name: &str,
        cause: &str,
        when: &str,
        open: Option<(Action, (bool, bool))>,
    ) {
        let (left, right) = (self.px(PAD), self.px(WIDTH - PAD));
        let middle = right - self.px(110);
        let (top, half) = (self.y, self.px(20));
        if let Some((action, (hover, focus))) = open {
            let m = self.px(6);
            let r = RECT {
                left: left - m,
                top: top - self.px(4),
                right: right + m,
                bottom: top + half * 2 + self.px(3),
            };
            if hover {
                self.round(r, 8, self.theme.line);
            }
            if focus {
                self.outline(r, 8);
            }
            self.buttons.push((r, action));
        }
        let first = RECT {
            left,
            top,
            right: middle,
            bottom: top + half,
        };
        self.label(name, first, 14, true, self.theme.text, DT_LEFT);
        self.label(
            when,
            RECT {
                left: middle,
                right,
                ..first
            },
            13,
            false,
            self.theme.soft,
            DT_RIGHT,
        );
        let second = RECT {
            left,
            top: top + half,
            right,
            bottom: top + half * 2 - self.px(2),
        };
        self.label(cause, second, 13, false, self.theme.soft, DT_LEFT);
        self.y = second.bottom;
        self.space(10);
    }

    fn line(&mut self) {
        let (left, right) = (self.px(PAD), self.px(WIDTH - PAD));
        let bottom = self.y + self.px(1).max(1);
        self.fill(
            RECT {
                left,
                top: self.y,
                right,
                bottom,
            },
            self.theme.line,
        );
        self.y = bottom;
    }

    /// The program using the most, in one line under its chart.
    fn most(&mut self, text: Option<String>) {
        self.y -= self.px(6);
        let (left, right) = (self.px(PAD + 68), self.px(WIDTH - PAD));
        let r = RECT {
            left,
            top: self.y,
            right,
            bottom: self.y + self.px(18),
        };
        let text = text.map_or("Nothing much".into(), |t| format!("Most: {t}"));
        self.label(&text, r, 12, false, self.theme.soft, DT_LEFT);
        self.y = r.bottom;
        self.space(10);
    }

    /// One line under the charts, or the time under the mouse.
    fn under_charts(&mut self, text: &str, samples: &[Sample], end: u64) {
        let r = RECT {
            left: self.px(PAD),
            top: self.y,
            right: self.px(WIDTH - PAD),
            bottom: self.y + self.px(18),
        };
        let picked = self.cursor.and_then(|c| reading(samples, c));
        let text = match (picked, samples.last()) {
            (Some(s), Some(last)) => {
                let before = (last.t - s.t).round().max(0.0) as u64;
                let time = moment(end.saturating_sub(before));
                format!("{time}, {before} seconds earlier")
            }
            _ => text.into(),
        };
        self.label(&text, r, 12, false, self.theme.soft, DT_LEFT);
        self.y = r.bottom;
    }

    /// One row: name, a bar per second for the last minute, and a number. The
    /// number is `text`, or the reading under the mouse.
    fn chart(&mut self, row: &Row, samples: &[Sample], text: String, peak: bool) {
        let height = self.px(28);
        let (top, bottom) = (self.y, self.y + height);
        if self.draw {
            let right = self.px(WIDTH - PAD);
            let r = RECT {
                left: self.px(PAD),
                top,
                right: self.px(PAD + 64),
                bottom,
            };
            self.label(row.name, r, 13, false, self.theme.text, DT_LEFT);
            let picked = self.cursor.and_then(|c| reading(samples, c));
            let shown = match (picked, peak) {
                (Some(s), _) => Some(s),
                (None, true) => row.highest(samples),
                (None, false) => samples.last(),
            };
            let color = match shown {
                Some(s) if (row.value)(s) >= HOT => self.theme.hot,
                _ if picked.is_some() => self.theme.text,
                _ => self.theme.soft,
            };
            let text = picked.map_or(text, row.show);
            let r = RECT {
                left: right - self.px(76),
                top,
                right,
                bottom,
            };
            self.label(&text, r, 13, false, color, DT_RIGHT);

            // Whole pixels per second keep all bars the same width.
            let left = self.px(PAD + 68);
            let step = (right - self.px(84) - left) / SECONDS;
            let gap = (step / 4).max(1);
            let base = bottom - self.px(4);
            let full = height - self.px(8);
            let from_to = |r: std::ops::Range<i32>, top| RECT {
                left: left + r.start * step,
                top,
                right: left + r.end * step - gap,
                bottom: base,
            };
            let hitches = samples.iter().filter(|s| s.hitches.count > 0);
            let hitches = hitches.map(|s| (s.t - s.dt, s.t));
            for (from, to) in frozen_times(samples).into_iter().chain(hitches) {
                let range = seconds(samples, from, to);
                if !range.is_empty() {
                    self.fill(from_to(range, base - full), self.theme.mark);
                }
            }
            if picked.is_some()
                && let Some(c) = self.cursor
            {
                self.fill(from_to(c..c + 1, base - full), self.theme.hover);
            }
            let line = RECT {
                bottom: base + 1,
                ..from_to(0..SECONDS, base)
            };
            self.fill(line, self.theme.line);
            for s in samples {
                // A stalled reading covers several seconds, so draw all of them.
                for second in seconds(samples, s.t - s.dt, s.t) {
                    let v = (row.value)(s).clamp(0.0, 100.0);
                    let h = ((v / 100.0 * full as f64).round() as i32).max(1);
                    let color = if v >= HOT {
                        self.theme.hot
                    } else if picked.is_some() && self.cursor == Some(second) {
                        self.theme.text
                    } else {
                        self.theme.bar
                    };
                    self.fill(from_to(second..second + 1, base - h), color);
                }
            }
            let area = &mut self.charts.area;
            if self.charts.step == 0 {
                (area.left, area.top) = (left, top);
            }
            (area.right, area.bottom) = (left + step * SECONDS, bottom);
            self.charts.step = step;
        }
        self.y = bottom;
        self.space(8);
    }
}

impl Drop for Pen<'_> {
    fn drop(&mut self) {
        unsafe {
            if let Some(original) = self.original {
                SelectObject(self.dc, original);
            }
            for (_, _, font) in &self.fonts {
                let _ = DeleteObject((*font).into());
            }
        }
    }
}
