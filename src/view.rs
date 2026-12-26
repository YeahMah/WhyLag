//! Draws the window. Nothing here runs while the window is hidden.

use whylag::{
    analyze::{Confidence, Report, Verdict},
    model::{Sample, Usage},
    sampler::HISTORY_SECS,
};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, RECT},
        Graphics::Gdi::*,
        System::{
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
            SystemInformation::GetLocalTime,
        },
        UI::HiDpi::GetDpiForWindow,
    },
    core::w,
};

pub enum Content {
    /// Readings as they come in.
    Live { hotkey: bool, samples: Vec<Sample> },
    Report { report: Report, samples: Vec<Sample> },
}

struct Theme {
    back: COLORREF,
    text: COLORREF,
    soft: COLORREF,
    line: COLORREF,
    bar: COLORREF,
    accent: COLORREF,
    hot: COLORREF,
}

const fn rgb(hex: u32) -> COLORREF {
    COLORREF((hex & 0xFF) << 16 | hex & 0xFF00 | hex >> 16)
}

const DARK: Theme = Theme {
    back: rgb(0x1C1C1E),
    text: rgb(0xF4F4F5),
    soft: rgb(0xA1A1AA),
    line: rgb(0x2E2E32),
    bar: rgb(0x71717A),
    accent: rgb(0xF59A1E),
    hot: rgb(0xF87171),
};
const LIGHT: Theme = Theme {
    back: rgb(0xFFFFFF),
    text: rgb(0x18181B),
    soft: rgb(0x63636B),
    line: rgb(0xE8E8EB),
    bar: rgb(0xA1A1AA),
    accent: rgb(0xA85B00),
    hot: rgb(0xD92D20),
};

const WIDTH: i32 = 460;
const PAD: i32 = 28;
/// Readings at or above this are drawn in the warning color.
const HOT: f64 = 90.0;

pub struct View {
    content: Content,
    dark: bool,
    time: String,
}

impl View {
    pub fn new(content: Content) -> Self {
        Self { content, dark: true, time: String::new() }
    }

    pub fn set(&mut self, content: Content) {
        let t = unsafe { GetLocalTime() };
        self.time = format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond);
        self.content = content;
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

    pub fn paint(&self, window: HWND) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let screen = BeginPaint(window, &mut ps);
            let (width, height) = self.measure(GetDpiForWindow(window));
            // Draw off screen and copy once, so nothing flickers.
            let dc = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let old = SelectObject(dc, bitmap.into());
            let mut pen = Pen::new(dc, GetDpiForWindow(window), self.theme(), true);
            pen.fill(RECT { left: 0, top: 0, right: width, bottom: height }, pen.theme.back);
            self.layout(&mut pen);
            drop(pen);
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
        p.space(24);
        match &self.content {
            Content::Live { hotkey, samples } => {
                p.text("Watching now", 26, true, p.theme.text);
                p.space(8);
                p.text(
                    if *hotkey {
                        "Something froze? Press Ctrl+Alt+W to see what caused it."
                    } else {
                        "Another program already uses Ctrl+Alt+W, so the shortcut is off. \
                         After a freeze, click the WhyLag icon next to the clock instead."
                    },
                    15,
                    false,
                    if *hotkey { p.theme.soft } else { p.theme.hot },
                );
                p.space(18);
                p.rule();
                p.space(18);
                let now = samples.last();
                let top = |list: fn(&Sample) -> &Vec<Usage>| now.and_then(|s| list(s).first());
                p.chart("CPU", samples, |s| s.cpu, "now");
                p.most(top(|s| &s.top_cpu).map(|u| format!("{}, {:.0}%", u.name, u.value)));
                p.chart("Memory", samples, Sample::mem_percent, "now");
                p.most(
                    top(|s| &s.top_ram)
                        .map(|u| format!("{}, {:.1} GB", u.name, u.value / (1u64 << 30) as f64)),
                );
                p.chart("Disk", samples, Sample::disk_percent, "now");
                p.most(
                    top(|s| &s.top_io)
                        .filter(|u| u.value >= 1e5)
                        .map(|u| format!("{}, {:.1} MB/s", u.name, u.value / 1e6)),
                );
                p.space(4);
                p.text(
                    "You can close this window. WhyLag keeps watching.",
                    12,
                    false,
                    p.theme.soft,
                );
                p.space(20);
            }
            Content::Report { report, samples } => {
                let (label, headline, note) = match &report.verdict {
                    Verdict::Culprit(name, c) => (
                        Some("Likely culprit"),
                        name.as_str(),
                        Some(match c {
                            Confidence::High => "High confidence",
                            Confidence::Medium => "Medium confidence",
                            Confidence::Low => "Low confidence",
                        }),
                    ),
                    Verdict::Froze(name) => (Some("Froze"), name.as_str(), Some("Not sure why")),
                    Verdict::NotSure => (None, "Not sure", None),
                };
                if let Some(label) = label {
                    p.text(label, 13, true, p.theme.accent);
                    p.space(2);
                }
                p.text(headline, 26, true, p.theme.text);
                if let Some(note) = note {
                    p.space(2);
                    p.text(note, 13, false, p.theme.soft);
                }
                p.space(14);
                for line in &report.details {
                    p.text(line, 15, false, p.theme.text);
                    p.space(6);
                }
                p.space(14);
                p.rule();
                p.space(18);
                p.chart("CPU", samples, |s| s.cpu, "peak");
                p.chart("Memory", samples, Sample::mem_percent, "peak");
                p.chart("Disk", samples, Sample::disk_percent, "peak");
                p.space(2);
                p.text(
                    &format!("The minute before {}. Nothing leaves this PC.", self.time),
                    12,
                    false,
                    p.theme.soft,
                );
                p.space(20);
            }
        }
    }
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
}

impl Pen {
    fn new(dc: HDC, dpi: u32, theme: &'static Theme, draw: bool) -> Self {
        unsafe { SetBkMode(dc, TRANSPARENT) };
        Self { dc, dpi: dpi as i32, theme, draw, y: 0, fonts: Vec::new(), original: None }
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
        let known = self.fonts.iter().find(|f| (f.0, f.1) == (size, bold)).map(|f| f.2);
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
        self.font(size, bold, color);
        let mut units: Vec<u16> = text.encode_utf16().collect();
        let (left, right) = (self.px(PAD), self.px(WIDTH - PAD));
        let mut r = RECT { left, top: self.y, right, bottom: self.y };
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

    fn rule(&mut self) {
        let (left, right) = (self.px(PAD), self.px(WIDTH - PAD));
        let bottom = self.y + self.px(1).max(1);
        self.fill(RECT { left, top: self.y, right, bottom }, self.theme.line);
        self.y = bottom;
    }

    /// The program using the most, in one line under its chart.
    fn most(&mut self, text: Option<String>) {
        self.y -= self.px(6);
        let (left, right) = (self.px(PAD + 68), self.px(WIDTH - PAD));
        let mut r = RECT { left, top: self.y, right, bottom: self.y + self.px(18) };
        if self.draw {
            self.font(12, false, self.theme.soft);
            let text = text.map_or("Nothing much".into(), |t| format!("Most: {t}"));
            let mut units: Vec<u16> = text.encode_utf16().collect();
            let format = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
            unsafe { DrawTextW(self.dc, &mut units, &mut r, format) };
        }
        self.y = r.bottom;
        self.space(12);
    }

    /// One row: name, a bar per second for the last minute, and either the
    /// highest value ("peak") or the latest one ("now").
    fn chart(
        &mut self,
        name: &str,
        samples: &[Sample],
        value: fn(&Sample) -> f64,
        kind: &str,
    ) {
        let height = self.px(28);
        let (top, bottom) = (self.y, self.y + height);
        let shown = match kind {
            "now" => samples.last().map_or(0.0, value),
            _ => samples.iter().map(value).fold(0.0, f64::max),
        };
        if self.draw {
            let middle = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
            self.font(13, false, self.theme.text);
            let mut units: Vec<u16> = name.encode_utf16().collect();
            let mut r = RECT { left: self.px(PAD), top, right: self.px(PAD + 64), bottom };
            unsafe { DrawTextW(self.dc, &mut units, &mut r, middle) };

            let color = if shown >= HOT { self.theme.hot } else { self.theme.soft };
            self.font(13, false, color);
            let mut units: Vec<u16> = format!("{kind} {shown:.0}%").encode_utf16().collect();
            let right = self.px(WIDTH - PAD);
            let mut r = RECT { left: right - self.px(76), top, right, bottom };
            unsafe { DrawTextW(self.dc, &mut units, &mut r, middle | DT_RIGHT) };

            // Whole pixels per second keep all bars the same width.
            let slots = HISTORY_SECS as i32;
            let left = self.px(PAD + 68);
            let step = (right - self.px(84) - left) / slots;
            let gap = (step / 4).max(1);
            let now = samples.last().map_or(0.0, |s| s.t);
            let base = bottom - self.px(4);
            let full = height - self.px(8);
            self.fill(
                RECT { left, top: base, right: left + step * slots - gap, bottom: base + 1 },
                self.theme.line,
            );
            for s in samples {
                let end = slots - (now - s.t).round() as i32;
                // A stalled reading covers several seconds, so draw all of them.
                for slot in (end - (s.dt.round() as i32).max(1)).max(0)..end {
                    let v = value(s).clamp(0.0, 100.0);
                    let h = ((v / 100.0 * full as f64).round() as i32).max(1);
                    let x = left + slot * step;
                    let color = if v >= HOT { self.theme.hot } else { self.theme.bar };
                    self.fill(
                        RECT { left: x, top: base - h, right: x + step - gap, bottom: base },
                        color,
                    );
                }
            }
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
