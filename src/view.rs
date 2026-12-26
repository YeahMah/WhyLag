//! Draws the window. Nothing here runs while the window is hidden.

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
}

const fn rgb(hex: u32) -> COLORREF {
    COLORREF((hex & 0xFF) << 16 | hex & 0xFF00 | hex >> 16)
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
};

const WIDTH: i32 = 460;
const PAD: i32 = 28;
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
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let old = SelectObject(dc, bitmap.into());
            let mut pen = Pen::new(dc, GetDpiForWindow(window), self.theme(), true);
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
        let mut x = p.px(PAD);
        for (name, action, page) in [
            ("Live", Action::Live, Page::Live),
            ("History", Action::History, Page::History),
            ("Settings", Action::Settings, Page::Settings),
        ] {
            x = p.tab(x, name, action, self.page == page, self.state(action)) + p.px(22);
        }
        p.space(30);
        p.line();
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
        if !self.entries.is_empty() {
            p.space(8);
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
        p.space(18);
        let mut toggle = |name, about, on, action| {
            p.option(
                name,
                about,
                if on { "On" } else { "Off" },
                on,
                action,
                self.state(action),
            );
        };
        toggle(
            "Start with Windows",
            "Starts quietly, without opening this window.",
            self.startup,
            Action::ToggleStartup,
        );
        toggle(
            "Check the internet",
            "Sends a tiny ping to your router and to 1.1.1.1 every 2 seconds. Nothing else is sent.",
            self.settings.net,
            Action::ToggleNet,
        );
        toggle(
            "Notice freezes by itself",
            "Adds them to History without interrupting you.",
            self.settings.auto,
            Action::ToggleAuto,
        );
        toggle(
            "Notice short stutters",
            "Sends the game in front an empty message and times the answer. Changes nothing in it.",
            self.settings.stutter,
            Action::ToggleStutter,
        );
        toggle(
            "Tell me after a freeze",
            "Shows a small notice once you are out of the game. Needs \"Notice freezes\".",
            self.settings.notify,
            Action::ToggleNotify,
        );
        let shortcut = self.settings.shortcut();
        let (about, value) = if self.capturing {
            (
                "Press the new keys now, with Ctrl or Alt. Esc cancels.",
                "Press keys",
            )
        } else if self.shortcut_ok {
            ("Click to change it.", shortcut.as_str())
        } else {
            (
                "Another program uses these keys. Click to choose others.",
                shortcut.as_str(),
            )
        };
        let action = Action::ChangeShortcut;
        p.option(
            "Shortcut",
            about,
            value,
            self.capturing,
            action,
            self.state(action),
        );
        p.space(4);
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

/// Draws from top to bottom, or only measures when `draw` is false.
struct Pen {
    dc: HDC,
    dpi: i32,
    theme: &'static Theme,
    draw: bool,
    y: i32,
    fonts: Vec<(i32, bool, HFONT)>,
    original: Option<HGDIOBJ>,
    buttons: Vec<(RECT, Action)>,
    charts: Charts,
    cursor: Option<i32>,
}

impl Pen {
    fn new(dc: HDC, dpi: u32, theme: &'static Theme, draw: bool) -> Self {
        unsafe { SetBkMode(dc, TRANSPARENT) };
        Self {
            dc,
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

    fn font(&mut self, size: i32, bold: bool, color: COLORREF) {
        let known = self
            .fonts
            .iter()
            .find(|f| (f.0, f.1) == (size, bold))
            .map(|f| f.2);
        let font = known.unwrap_or_else(|| {
            let font = unsafe {
                CreateFontW(
                    -self.px(size),
                    0,
                    0,
                    0,
                    if bold { FW_SEMIBOLD } else { FW_NORMAL }.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    w!("Segoe UI"),
                )
            };
            self.fonts.push((size, bold, font));
            font
        });
        unsafe {
            let old = SelectObject(self.dc, font.into());
            self.original.get_or_insert(old);
            SetTextColor(self.dc, color);
        }
    }

    fn text(&mut self, text: &str, size: i32, bold: bool, color: COLORREF) {
        self.text_until(WIDTH - PAD, text, size, bold, color);
    }

    fn text_until(&mut self, right: i32, text: &str, size: i32, bold: bool, color: COLORREF) {
        self.font(size, bold, color);
        let mut units: Vec<u16> = text.encode_utf16().collect();
        let (left, right) = (self.px(PAD), self.px(right));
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
    fn outline(&self, r: RECT) {
        let w = self.px(2);
        for side in [
            RECT {
                bottom: r.top + w,
                ..r
            },
            RECT {
                top: r.bottom - w,
                ..r
            },
            RECT {
                right: r.left + w,
                ..r
            },
            RECT {
                left: r.right - w,
                ..r
            },
        ] {
            self.fill(side, self.theme.text);
        }
    }

    /// Returns where the tab ends.
    fn tab(
        &mut self,
        x: i32,
        name: &str,
        action: Action,
        open: bool,
        (hover, focus): (bool, bool),
    ) -> i32 {
        let right = x + self.width(name, 14, true);
        let r = RECT {
            left: x,
            top: self.y,
            right,
            bottom: self.y + self.px(30),
        };
        let color = if open || hover {
            self.theme.text
        } else {
            self.theme.soft
        };
        self.label(name, r, 14, true, color, DT_LEFT);
        if open {
            self.fill(
                RECT {
                    top: r.bottom - self.px(2),
                    ..r
                },
                self.theme.accent,
            );
        }
        let m = self.px(6);
        let hit = RECT {
            left: r.left - m,
            right: r.right + m,
            ..r
        };
        if focus {
            self.outline(hit);
        }
        self.buttons.push((hit, action));
        right
    }

    fn button_at(
        &mut self,
        r: RECT,
        text: &str,
        on: bool,
        action: Action,
        (hover, focus): (bool, bool),
    ) {
        let (back, color) = match (on, hover) {
            (true, _) => (self.theme.accent, self.theme.back),
            (false, true) => (self.theme.hover, self.theme.text),
            (false, false) => (self.theme.line, self.theme.text),
        };
        self.fill(r, back);
        self.label(text, r, 13, true, color, DT_CENTER);
        if focus {
            self.outline(r);
        }
        self.buttons.push((r, action));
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
        self.button_at(r, text, false, action, state);
        self.y = r.bottom;
    }

    /// One setting: name, short explanation, and a button on the right.
    fn option(
        &mut self,
        name: &str,
        about: &str,
        value: &str,
        on: bool,
        action: Action,
        state: (bool, bool),
    ) {
        let top = self.y;
        let width = (self.width(value, 13, true) + self.px(24)).max(self.px(56));
        let right = self.px(WIDTH - PAD);
        self.text_until(WIDTH - PAD - 130, name, 15, true, self.theme.text);
        self.text_until(WIDTH - PAD - 130, about, 13, false, self.theme.soft);
        let r = RECT {
            left: right - width,
            top: top + self.px(2),
            right,
            bottom: top + self.px(32),
        };
        self.button_at(r, value, on, action, state);
        self.y = self.y.max(r.bottom);
        self.space(16);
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
            let m = self.px(10);
            let r = RECT {
                left: left - m,
                top: top - self.px(4),
                right: right + m,
                bottom: top + half * 2 + self.px(3),
            };
            if hover {
                self.fill(r, self.theme.line);
            }
            if focus {
                self.outline(r);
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

impl Drop for Pen {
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
