//! Draws the window. Nothing here runs while the window is hidden.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use whylag::{
    analyze::{Cause, Report, Verdict, analyze, frozen_times},
    apps, close,
    days::{self, Day},
    example,
    feedback::{self, Answer},
    games::{self, Session},
    health::{Starter, Checkup, Kind, Place, State},
    install::version,
    lang::{self, tr},
    log::{self, Entry},
    model::{Program, Sample, Usage},
    sampler::{HISTORY_SECS, LISTED, REPORT_SECS, last_minute},
    saved,
    settings::Settings,
    slow::{self, Finding},
    send,
    update::Release,
};
use windows::{
    Win32::{
        Foundation::{COLORREF, FILETIME, HWND, POINT, RECT, SYSTEMTIME},
        Graphics::Gdi::*,
        System::{
            LibraryLoader::GetModuleHandleW,
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
            Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        },
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{DI_NORMAL, DrawIconEx, HICON, IMAGE_ICON, LR_SHARED, LoadImageW},
        },
    },
    core::{PCWSTR, w},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Live,
    Report,
    History,
    Checkup,
    Settings,
    Welcome,
    /// Asks whether to install the file that was opened.
    Install,
}

/// What a click does.
#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Live,
    History,
    Checkup,
    Settings,
    /// Why it is slow, health or startup programs in the checkup.
    Look(u8),
    /// Finds out why the PC is slow and what to do.
    Help,
    /// Closes a program from the list under the reasons.
    Close(u8),
    /// Turns a program that starts with Windows on or off.
    Starter(u8),
    /// Opens a page of Windows Settings.
    GoTo(Place),
    /// What the user thinks of the open report.
    Answer(Answer),
    /// Shows the last games.
    Games,
    /// What the PC is for.
    Mode(u32),
    ToggleAll,
    ToggleStartup,
    ToggleNet,
    ToggleAuto,
    ToggleNotify,
    ToggleStutter,
    ToggleTop,
    ToggleSound,
    ToggleWarnMemory,
    ToggleWarnHeat,
    ToggleWarnSlow,
    ToggleMayClose,
    ToggleMayStartup,
    ToggleGames,
    ToggleSumUp,
    Theme(u32),
    /// One of the color themes.
    Palette(u32),
    Language(u32),
    StutterMs(u32),
    /// Days of history.
    Keep(u32),
    /// Opens the folder with the files.
    Folder,
    /// Saves one file to send to whoever improves WhyLag.
    Export,
    /// Sends the same to the inbox, after asking.
    Send,
    /// A group of settings.
    Group(u8),
    /// Freezes, programs or games in History.
    List(u8),
    /// Shows past freezes from this one on.
    From(usize),
    /// Shows only the freezes of the program that came up at this time.
    Program(u64),
    AllFreezes,
    ChangeShortcut,
    ClearHistory,
    /// Opens the saved report of the freeze at this time.
    Open(u64),
    Copy,
    Exit,
    Welcome,
    Install,
    /// Looks for a newer version, or gets the one that was found.
    Update,
    /// Only runs this time.
    NotNow,
    /// Shows a made-up report.
    Example,
    /// How many minutes the charts of the large window show.
    Minutes(i32),
    /// What the list of programs is sorted by.
    Sort(Part),
    /// Makes a report about this many seconds ago.
    Explain(i32),
}

struct Theme {
    back: COLORREF,
    text: COLORREF,
    soft: COLORREF,
    line: COLORREF,
    bar: COLORREF,
    accent: COLORREF,
    /// Something needs a look.
    warn: COLORREF,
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
    /// The knob of a switch that is off.
    knob: COLORREF,
    /// Everything runs well.
    good: COLORREF,
    /// One color for each `Part`, in the same order.
    parts: [COLORREF; 6],
}

/// The parts of the PC, each with its own color and icon.
#[derive(Clone, Copy, PartialEq)]
pub enum Part {
    Cpu,
    Memory,
    Graphics,
    Heat,
    Disk,
    Internet,
}

impl Part {
    fn icon(self) -> &'static str {
        match self {
            Self::Cpu => "\u{E950}",
            Self::Memory => "\u{EEA0}",
            Self::Graphics => "\u{E7F4}",
            Self::Heat => "\u{E9CA}",
            Self::Disk => "\u{EDA2}",
            Self::Internet => icon::GLOBE,
        }
    }

    /// The part behind a freeze, if one is known.
    fn behind(cause: Cause) -> Option<Self> {
        Some(match cause {
            Cause::Cpu | Cause::Slowed => Self::Cpu,
            Cause::Memory => Self::Memory,
            Cause::Graphics | Cause::GraphicsMemory | Cause::Driver => Self::Graphics,
            Cause::Heat => Self::Heat,
            Cause::Disk => Self::Disk,
            Cause::Network => Self::Internet,
            Cause::Stutter
            | Cause::Hardware
            | Cause::Crash
            | Cause::Shutdown
            | Cause::Unknown => return None,
        })
    }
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

/// The colors that differ between the themes. Orange is left for warnings.
struct Tint {
    accent: u32,
    /// A softer shade next to it.
    second: u32,
    back: u32,
    line: u32,
    /// Card, open tab and a switch that is off. Light themes share theirs.
    card: u32,
    raised: u32,
    off: u32,
}

const fn dark(t: Tint) -> Theme {
    Theme {
        back: rgb(t.back),
        text: rgb(0xECEEFA),
        soft: rgb(0xA0A4BA),
        line: rgb(t.line),
        bar: rgb(0x777B93),
        accent: rgb(t.accent),
        warn: rgb(0xF2B872),
        hot: rgb(0xF28B8B),
        mark: rgb(0x43392C),
        card: rgb(t.card),
        track: rgb(t.card),
        raised: rgb(t.raised),
        off: rgb(t.off),
        knob: rgb(0xECEEFA),
        good: rgb(0x7FD1A5),
        parts: shades(t),
    }
}

const fn light(t: Tint) -> Theme {
    Theme {
        back: rgb(t.back),
        text: rgb(0x1D1E2B),
        soft: rgb(0x5F6176),
        line: rgb(t.line),
        bar: rgb(0x9A9CB0),
        accent: rgb(t.accent),
        warn: rgb(0xB26A12),
        hot: rgb(0xCF3E3E),
        mark: rgb(0xFBE8CE),
        card: rgb(t.card),
        track: rgb(t.line),
        raised: rgb(t.raised),
        off: rgb(t.off),
        knob: rgb(0xFFFFFF),
        good: rgb(0x1E8A5A),
        parts: shades(t),
    }
}

/// Two shades that take turns, so neighbours differ and the page stays calm.
const fn shades(t: Tint) -> [COLORREF; 6] {
    let (first, second) = (rgb(t.accent), rgb(t.second));
    [first, second, second, first, first, second]
}

const PALETTES: [&str; 4] = ["Violet", "Blue", "Mint", "Rose"];
#[rustfmt::skip]
static DARK: [Theme; 4] = [
    dark(Tint { accent: 0xA5A8F5, second: 0xC3C2FB, back: 0x15161F, line: 0x2B2E42, card: 0x1E202E, raised: 0x373B55, off: 0x585C78 }),
    dark(Tint { accent: 0x7FB8EA, second: 0xBBD9F4, back: 0x111820, line: 0x263443, card: 0x19232E, raised: 0x31445A, off: 0x52667B }),
    dark(Tint { accent: 0x7FD1B3, second: 0xBDE8D8, back: 0x111917, line: 0x263733, card: 0x192521, raised: 0x314940, off: 0x506B62 }),
    dark(Tint { accent: 0xE8A3BF, second: 0xF5CFDF, back: 0x1A1519, line: 0x3A2D37, card: 0x261E24, raised: 0x4E3B49, off: 0x735A6B }),
];
#[rustfmt::skip]
static LIGHT: [Theme; 4] = [
    light(Tint { accent: 0x5B57D1, second: 0x8B88E6, back: 0xF6F6FC, line: 0xE6E6F3, card: 0xFFFFFF, raised: 0xFFFFFF, off: 0x9698AE }),
    light(Tint { accent: 0x1F6FB0, second: 0x4A90C8, back: 0xF4F8FC, line: 0xE0EAF3, card: 0xFFFFFF, raised: 0xFFFFFF, off: 0x8D9BAA }),
    light(Tint { accent: 0x14785C, second: 0x3F9C7F, back: 0xF3F9F7, line: 0xDDEBE6, card: 0xFFFFFF, raised: 0xFFFFFF, off: 0x8AA098 }),
    light(Tint { accent: 0xB0446F, second: 0xC96F92, back: 0xFCF6F8, line: 0xF3E3EA, card: 0xFFFFFF, raised: 0xFFFFFF, off: 0xAA929D }),
];

const WIDTH: i32 = 460;
/// The large window needs this much room. Below, it is one column.
const WIDE: i32 = 860;
const PAD: i32 = 28;
/// Where cards begin, and the space inside them.
const EDGE: i32 = 18;
/// Whether there is a newer version.
pub enum Update {
    Unknown,
    Looking,
    Latest,
    Ready(Release),
    Loading,
    Failed(&'static str),
}

/// Whether an export was sent.
pub enum Sending {
    /// There is nowhere to send it.
    Impossible,
    Ready,
    Now,
    /// The number of the file in the inbox.
    Sent(String),
    Failed(&'static str),
}

const INSIDE: i32 = 16;
/// How long a switch takes to slide.
const SLIDE: Duration = Duration::from_millis(160);

/// Symbols in the icon font of Windows 11.
mod icon {
    pub const EYE: &str = "\u{E7B3}";
    pub const LIGHT: &str = "\u{EA80}";
    pub const THEME: &str = "\u{E790}";
    pub const PIN: &str = "\u{E718}";
    pub const BRIGHTNESS: &str = "\u{E706}";
    pub const SLIDERS: &str = "\u{E9E9}";
    pub const GAME: &str = "\u{E7FC}";
    pub const SOUND: &str = "\u{E767}";
    pub const CLOCK: &str = "\u{E81C}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const DELETE: &str = "\u{E74D}";
    pub const EXPORT: &str = "\u{E74E}";
    pub const SEND: &str = "\u{E724}";
    pub const POWER: &str = "\u{E7E8}";
    pub const GLOBE: &str = "\u{E774}";
    pub const PAUSE: &str = "\u{E769}";
    pub const STOPWATCH: &str = "\u{E916}";
    pub const BELL: &str = "\u{EA8F}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const UPDATE: &str = "\u{E895}";
    pub const BATTERY: &str = "\u{E83F}";
    pub const HEALTH: &str = "\u{E9D9}";
    pub const UPGRADE: &str = "\u{E74A}";
    pub const USER: &str = "\u{E77B}";
    pub const UNKNOWN: &str = "\u{E9CE}";
    pub const LANGUAGE: &str = "\u{F2B7}";
    pub const GEAR: &str = "\u{E713}";
    pub const PROGRAM: &str = "\u{ECAA}";
    pub const CLOSE: &str = "\u{E8BB}";
}
/// Readings at or above this are drawn in the warning color, see `Row::hot`.
const HOT: f64 = 90.0;

/// The groups of settings.
const GROUPS: [&str; 5] = ["General", "Watching", "Notices", "Permissions", "Data"];
/// The parts of the checkup.
const LOOKS: [&str; 3] = ["Why slow?", "Health", "Startup"];

/// How many past freezes fit in the window.
const SHOWN: usize = 6;

/// How much memory is free, in GB, and how busy the processor is, in percent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    pub free: f64,
    pub cpu: f64,
}

/// The average of the last seconds, because one reading can be a peak.
pub fn load(samples: &[Sample]) -> Load {
    const LAST: usize = 4;
    let last = &samples[samples.len().saturating_sub(LAST)..];
    let average = |value: fn(&Sample) -> f64| last.iter().map(value).sum::<f64>() / last.len().max(1) as f64;
    Load { free: average(|s| s.mem_avail as f64 / (1u64 << 30) as f64), cpu: average(|s| s.cpu) }
}

/// What became of a program that the user closed from here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Help {
    Waiting,
    Closed,
    /// Before and after.
    Helped(Load, Load),
    /// It runs on without a window.
    Hidden,
    Open,
    Refused,
}

/// A program that could be closed to make the PC faster.
#[derive(Clone, Debug, PartialEq)]
pub struct Closable {
    pub name: String,
    ram: f64,
    cpu: f64,
}

/// The programs that are worth closing, the most useful first.
fn closable(found: &[Finding], programs: &[Program], possible: &[String]) -> Vec<Closable> {
    const MOST: usize = 4;
    let Some(cause) = found.first().map(|f| f.cause) else { return Vec::new() };
    let value = |p: &Program| match cause {
        Cause::Memory => p.ram,
        Cause::Disk => p.io,
        _ => p.cpu,
    };
    // Less would not be felt.
    let least = match cause {
        Cause::Memory => 2e8,
        Cause::Disk => 1e6,
        _ => 3.0,
    };
    let mut list: Vec<&Program> = programs
        .iter()
        .filter(|p| value(p) >= least && possible.iter().any(|name| name.eq_ignore_ascii_case(&p.name)))
        .collect();
    list.sort_by(|a, b| value(b).total_cmp(&value(a)));
    let list = list.into_iter().take(MOST);
    list.map(|p| Closable { name: p.name.to_string(), ram: p.ram, cpu: p.cpu }).collect()
}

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
    /// The moment of the charts under the mouse, in seconds before their end.
    cursor: Option<i32>,
    hover: Option<Action>,
    focus: Option<Action>,
    /// The size of the window in pixels while it is maximized.
    full: Option<(i32, i32)>,
    /// The maximized window has room for more than one column.
    wide: bool,
    minutes: i32,
    sort: Part,
    /// The open group of settings, and the open list in History.
    group: u8,
    list: u8,
    /// The first freeze in the list.
    from: usize,
    /// Only the freezes of this program.
    filter: Option<String>,
    games: Vec<Session>,
    /// What jumped the most in each freeze without a clear cause.
    jumps: HashMap<u64, Option<Jump>>,
    /// Numbers of the last days, for the checkup.
    days: Vec<Day>,
    /// What the user said about reports.
    answers: Vec<(u64, Answer)>,
    /// The open part of the checkup.
    look: u8,
    /// Why the PC is slow. None: too early to say.
    slow: Option<Vec<Finding>>,
    /// What could be closed because of that.
    pub closable: Vec<Closable>,
    /// The program that was closed from here, and what became of it.
    pub help: Option<(String, Help)>,
    /// None while it is still looking.
    pub checkup: Option<Checkup>,
    /// The report is the made-up one.
    example: bool,
    /// The switch that is sliding, and since when.
    sliding: Option<(Action, Instant)>,
    /// The installed version that would be replaced.
    pub replaces: Option<String>,
    pub update: Update,
    pub sending: Sending,
    #[cfg(test)]
    texts: Vec<String>,
}

impl View {
    pub fn new(settings: Settings, shortcut_ok: bool) -> Self {
        let sort = first_sort(&settings);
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
            full: None,
            wide: false,
            minutes: 5,
            sort,
            group: 0,
            list: 0,
            from: 0,
            filter: None,
            games: Vec::new(),
            jumps: HashMap::new(),
            days: Vec::new(),
            answers: Vec::new(),
            look: 0,
            slow: None,
            closable: Vec::new(),
            help: None,
            checkup: None,
            example: false,
            sliding: None,
            replaces: None,
            update: Update::Unknown,
            sending: if send::possible() { Sending::Ready } else { Sending::Impossible },
            #[cfg(test)]
            texts: Vec::new(),
        }
    }

    pub fn load_history(&mut self) {
        self.entries = log::read();
        self.saved = saved::list();
        self.games = games::read();
        self.answers = feedback::read();
        for e in self.entries.iter().filter(|e| e.cause == Cause::Unknown) {
            if self.saved.contains(&e.time) && !self.jumps.contains_key(&e.time) {
                let jump = saved::load(e.time).and_then(|(_, samples)| jump(&samples));
                self.jumps.insert(e.time, jump);
            }
        }
    }

    /// What to say about the open report when it has no clear cause.
    fn jump_text(&self) -> Option<String> {
        let report = self.report.as_ref()?;
        let unclear = report.cause == Cause::Unknown && report.verdict != Verdict::Nothing;
        (unclear && !self.samples.is_empty()).then(|| jumped(jump(&self.samples)))
    }

    /// The line under a past freeze.
    fn reason(&self, e: &Entry) -> String {
        let how = if e.auto { ", noticed by itself" } else { "" };
        let jump = self.jumps.get(&e.time).copied();
        let text = match (e.cause, jump) {
            // The title already says that there is no clear cause.
            (Cause::Unknown, Some(jump)) if e.name.is_empty() => jumped(jump),
            (Cause::Unknown, None) if e.name.is_empty() => "No readings were kept".into(),
            (Cause::Unknown, Some(Some((part, most)))) => {
                format!("No clear cause, {part} up to {most:.0}%")
            }
            (Cause::Unknown, _) => "No clear cause".into(),
            (Cause::Stutter, _) => "Stutter, no clear cause".into(),
            (cause, _) => cause.text().into(),
        };
        text + how
    }

    /// Finds out why the PC is slow, from all readings.
    pub fn set_slow(&mut self, samples: &[Sample]) {
        self.slow = slow::now(samples);
        let programs = samples.last().map_or(&[][..], |s| &s.programs);
        self.closable = closable(self.slow.as_deref().unwrap_or_default(), programs, &close::possible());
        self.days = days::read();
        self.entries = log::read();
    }

    pub fn set_look(&mut self, look: u8) {
        self.look = look;
    }

    /// The user chose what the PC is for.
    pub fn mode_changed(&mut self) {
        self.sort = first_sort(&self.settings);
    }

    /// The open report with its readings and time.
    pub fn open_report(&self) -> Option<(&Report, &[Sample], u64)> {
        Some((self.report.as_ref()?, &self.samples, self.time))
    }

    /// Called when the window was maximized (with its size) or restored.
    /// True when it went from one to the other.
    pub fn set_full(&mut self, full: Option<(i32, i32)>, dpi: u32) -> bool {
        let changed = self.full.is_some() != full.is_some();
        self.full = full;
        self.wide = full.is_some_and(|(width, _)| width * 96 >= WIDE * dpi as i32);
        self.cursor = None;
        changed
    }

    /// The large window shows the list of freezes next to the live readings.
    pub fn wide(&self) -> bool {
        self.wide
    }

    /// Takes over what the live page needs from all readings.
    pub fn set_live(&mut self, samples: Vec<Sample>) {
        self.samples = if self.wide { samples } else { last_minute(&samples).to_vec() };
        self.report = None;
    }

    pub fn set_minutes(&mut self, minutes: i32) {
        self.minutes = minutes;
        self.cursor = None;
    }

    pub fn set_group(&mut self, group: u8) {
        self.group = group;
    }

    /// Opens a list in History, from its start.
    pub fn set_list(&mut self, list: u8) {
        (self.list, self.from, self.filter) = (list, 0, None);
    }

    pub fn set_from(&mut self, from: usize) {
        self.from = from;
    }

    pub fn show_program(&mut self, time: u64) {
        let name = self.entries.iter().find(|e| e.time == time && !e.name.is_empty());
        let name = name.map(|e| e.name.clone());
        self.set_list(0);
        self.filter = name;
    }

    pub fn set_sort(&mut self, sort: Part) {
        self.sort = sort;
    }

    /// The last freeze with a report, if the large window has none open.
    pub fn missing_report(&self) -> Option<u64> {
        let missing = self.wide && self.page == Page::History && self.report.is_none();
        self.saved.last().copied().filter(|_| missing)
    }

    pub fn show_example(&mut self) {
        let samples = example::minute();
        self.show_report(analyze(&samples), samples, log::now());
        (self.repeats, self.example) = (None, true);
    }

    /// Seconds shown in each chart.
    fn span(&self) -> i32 {
        if self.wide && self.page == Page::Live {
            self.minutes * 60
        } else {
            REPORT_SECS as i32
        }
    }

    pub fn show_report(&mut self, report: Report, samples: Vec<Sample>, time: u64) {
        self.load_history();
        let entries = &self.entries;
        self.example = false;
        self.time = time;
        self.copied = false;
        self.repeats = named(&report).and_then(|name| {
            let count = log::count(entries, name, log::now());
            (count > 1).then(|| format!("{count} times in the last 7 days."))
        });
        self.report = Some(report);
        self.samples = samples;
        self.page = Page::Report;
        (self.focus, self.cursor) = (None, None);
    }

    pub fn action_at(&self, at: POINT) -> Option<Action> {
        let inside =
            |r: &RECT| (r.left..r.right).contains(&at.x) && (r.top..r.bottom).contains(&at.y);
        let button = self.buttons.iter().find(|b| inside(&b.0)).map(|b| b.1);
        let explain = || self.charts.age_at(at).filter(|_| self.wide && self.page == Page::Live);
        button.or_else(|| explain().map(Action::Explain))
    }

    /// True when the window has to be drawn again.
    pub fn mouse_at(&mut self, at: Option<POINT>) -> bool {
        let hover = at.and_then(|at| self.action_at(at));
        let cursor = at.and_then(|at| self.charts.age_at(at));
        let old = (self.hover, self.cursor);
        (self.hover, self.cursor) = (hover, cursor);
        old != (hover, cursor)
    }

    /// The report as plain text, to send to someone.
    pub fn report_text(&self) -> Option<String> {
        let report = self.report.as_ref()?;
        let (label, headline, note) = report.title();
        let mut lines = vec![format!(
            "WhyLag? {}, {}",
            version(),
            tr(&moment(self.time))
        )];
        let headline = tr(&apps::show(headline));
        lines.push(label.map_or(headline.clone(), |l| format!("{}: {headline}", tr(l))));
        lines.extend(note.map(tr));
        lines.extend(self.jump_text().map(|t| tr(&t)));
        lines.push(String::new());
        lines.extend(report.details.iter().map(|line| tr(&tidy(report, line))));
        if let Some(tip) = &report.tip {
            lines.extend([String::new(), format!("{}:", tr("What you can do")), tr(&tidy(report, tip))]);
        }
        if self.samples.is_empty() {
            return Some(lines.join("\r\n"));
        }
        lines.extend([String::new(), format!("{}:", tr("Highest in the last minute"))]);
        for row in self.rows() {
            lines.push(format!("{}: {}", tr(row.name), tr(&row.report(&self.samples))));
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
                part: Part::Heat,
                value: Sample::degrees,
                show: |s| match s.degrees() {
                    0.0 => "-".into(),
                    degrees => format!("{degrees:.0} °C"),
                },
            });
        }
        rows.push(Row::percent("Disk", Sample::disk_percent));
        // Next to the other calm one, see `Row::calm`.
        rows.sort_by_key(Row::calm);
        let live = matches!(self.page, Page::Live);
        let graphics = |row: &Row| matches!(row.part, Part::Graphics | Part::Heat);
        if live && self.settings.hides_games() {
            rows.retain(|row| !graphics(row));
        } else if live && self.settings.mode == 1 {
            rows.sort_by_key(|row| row.part != Part::Graphics);
        }
        // The large window also shows the time before the check was turned on.
        if (live && self.settings.net) || (!live && has(|s| s.net.is_some())) {
            rows.push(Row {
                name: "Ping",
                part: Part::Internet,
                value: net_level,
                show: net_text,
            });
        }
        rows
    }

    /// Whether a switch is on. None for everything that is not a switch.
    pub fn is_on(&self, action: Action) -> Option<bool> {
        Some(match action {
            Action::ToggleAll => self.settings.show_all,
            Action::ToggleStartup => self.startup,
            Action::ToggleNet => self.settings.net,
            Action::ToggleAuto => self.settings.auto,
            Action::ToggleNotify => self.settings.notify,
            Action::ToggleStutter => self.settings.stutter,
            Action::ToggleTop => self.settings.top,
            Action::ToggleSound => self.settings.sound,
            Action::ToggleWarnMemory => self.settings.warn_memory,
            Action::ToggleWarnHeat => self.settings.warn_heat,
            Action::ToggleWarnSlow => self.settings.warn_slow,
            Action::ToggleMayClose => self.settings.may_close,
            Action::ToggleMayStartup => self.settings.may_startup,
            Action::Starter(index) => self.checkup.as_ref()?.starters.get(index as usize)?.on,
            Action::ToggleGames => self.settings.games,
            Action::ToggleSumUp => self.settings.sum_up,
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
        if self.settings.theme != 0 {
            self.dark = self.settings.theme == 2;
        }
    }

    /// Window content size in pixels.
    pub fn measure(&self, dpi: u32) -> (i32, i32) {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut pen = Pen::new(dc, dpi, self.theme(), false);
            self.layout(&mut pen);
            let size = self.full.unwrap_or((pen.px(WIDTH), pen.y));
            drop(pen);
            let _ = DeleteDC(dc);
            size
        }
    }

    pub fn paint(&mut self, window: HWND) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let screen = BeginPaint(window, &mut ps);
            self.draw(screen, GetDpiForWindow(window), |dc, _, width, height| {
                let _ = BitBlt(screen, 0, 0, width, height, Some(dc), 0, 0, SRCCOPY);
            });
            let _ = EndPaint(window, &ps);
        }
    }

    /// Draws everything off screen. `done` gets the picture, its pixels and size.
    fn draw(&mut self, screen: HDC, dpi: u32, done: impl FnOnce(HDC, &[u32], i32, i32)) {
        unsafe {
            let (width, height) = self.measure(dpi);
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
                return;
            };
            let old = SelectObject(dc, bitmap.into());
            let mut pen = Pen::new(dc, dpi, self.theme(), true);
            // SAFETY: the bitmap has this many pixels and is deleted after the pen.
            pen.pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (width * height) as usize);
            pen.stride = width;
            pen.cursor = self.cursor;
            pen.mirror = if lang::arabic() { width } else { 0 };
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
            #[cfg(test)]
            self.texts.append(&mut pen.texts);
            drop(pen);
            (self.buttons, self.charts) = (buttons, charts);
            let _ = GdiFlush();
            // SAFETY: as above, and nothing draws any more.
            done(dc, std::slice::from_raw_parts(bits as *const u32, (width * height) as usize), width, height);
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
        }
    }

    fn themes(&self) -> &'static [Theme; 4] {
        if self.dark { &DARK } else { &LIGHT }
    }

    /// The color of the page and its text, for the title bar.
    pub fn title_colors(&self) -> [COLORREF; 2] {
        [self.theme().back, self.theme().text]
    }

    fn theme(&self) -> &'static Theme {
        &self.themes()[self.settings.palette as usize]
    }

    fn layout(&self, p: &mut Pen) {
        p.span = self.span();
        if let Some((width, height)) = self.full {
            let alone = matches!(self.page, Page::Welcome | Page::Install);
            if self.wide && !alone {
                return self.layout_wide(p, width, height);
            }
            p.column((width - p.wide) / 2, p.wide);
            if alone {
                p.y = ((height - p.px(500)) / 3).max(0);
            }
        }
        if self.page == Page::Welcome {
            self.welcome(p);
            return p.space(20);
        }
        if self.page == Page::Install {
            self.install(p);
            return p.space(20);
        }
        p.space(14);
        self.tabs(p);
        p.space(20);
        match self.page {
            Page::Live => self.live(p),
            Page::Report => self.report(p, None),
            Page::History => self.history(p, None),
            Page::Checkup => self.checkup(p),
            Page::Settings => self.settings(p),
            Page::Welcome | Page::Install => {}
        }
        p.space(20);
    }

    /// The maximized window: readings and programs, or freezes and a report.
    fn layout_wide(&self, p: &mut Pen, width: i32, height: i32) {
        let across = (width - p.px(20)).min(p.px(1560));
        let left = (width - across) / 2;
        let bottom = height - p.px(18);
        // Columns have empty edges, so let them overlap a little.
        let overlap = p.px(EDGE * 2 - 12);
        p.y = p.px(14);
        p.column(left, p.px(WIDTH));
        self.tabs(p);
        p.space(20);
        let top = p.y;
        if matches!(self.page, Page::Settings | Page::Checkup) {
            let settings = self.page == Page::Settings;
            // All groups next to each other, if there is room.
            let one = ((across + overlap * 2) / 3).min(p.px(500));
            if one < p.px(430) || height < p.px(720) {
                p.column((width - p.wide) / 2, p.wide);
                return if settings { self.settings(p) } else { self.checkup(p) };
            }
            if !settings {
                let mut lowest = top;
                for look in 0..3 {
                    p.y = top;
                    p.column(left + (one - overlap) * look as i32, one);
                    p.text(LOOKS[look as usize], 20, true, p.theme.text);
                    p.space(12);
                    self.part_of_checkup(p, look);
                    lowest = lowest.max(p.y);
                }
                p.y = lowest + p.px(22);
                p.column(left, (one - overlap) * 2 + one);
                return self.month(p, bottom);
            }
            for (i, groups) in [&[0][..], &[1, 4], &[2, 3]].into_iter().enumerate() {
                p.y = top;
                p.column(left + (one - overlap) * i as i32, one);
                for &group in groups {
                    p.text(GROUPS[group as usize], 20, true, p.theme.text);
                    p.space(12);
                    self.group(p, group);
                    p.space(22);
                }
            }
        } else if self.page == Page::Live {
            let side = (across * 38 / 100).clamp(p.px(420), p.px(600));
            let main = across - side + overlap;
            p.column(left, main);
            self.headline(p);
            p.space(14);
            let body = p.y;
            p.y = top;
            p.column(left + main - overlap, side);
            self.periods(p);
            p.y = body;
            self.programs(p, bottom);
            self.recent(p, bottom);

            p.y = body;
            p.column(left, main);
            let rows = self.rows();
            let room = bottom - body - p.px(28);
            let heights = p.tile_heights(room, &rows, &self.samples, 102, 330);
            p.tiles(&rows, &self.samples, false, &heights, |row| Some(self.note(row)));
            p.space(10);
            let text = "Point at a chart to go back in time. Click it for a report about that moment.";
            p.under_charts(text, &self.samples, log::now());
        } else {
            let side = p.px(WIDTH);
            p.column(left, side);
            self.history(p, Some(bottom));
            p.y = top;
            p.column(left + side - overlap, (across - side + overlap).min(p.px(1120)));
            if self.report.is_some() {
                self.report(p, Some(bottom));
            } else {
                p.text("Click a freeze to see its report here.", 15, false, p.theme.soft);
            }
        }
    }

    /// The first thing a new user sees.
    fn welcome(&self, p: &mut Pen) {
        p.space(26);
        p.app_icon(56);
        p.space(14);
        p.text("Welcome to WhyLag?", 26, true, p.theme.text);
        p.space(4);
        let text = "Finds out why your PC, a game or an app froze.";
        p.text(text, 15, false, p.theme.soft);
        p.space(18);
        let shortcut = format!("Press {} after a freeze", self.settings.shortcut());
        let steps = [
            (icon::EYE, "It watches quietly", "You can close the window. It stays next to the clock."),
            (icon::KEYBOARD, &shortcut, "You see what most likely caused it."),
            (icon::LIGHT, "Try what it suggests", "It changes nothing unless you allow it."),
        ];
        p.card(|p| {
            for (i, (icon, name, about)) in steps.into_iter().enumerate() {
                if i > 0 {
                    p.divider();
                }
                p.option(icon, name, about, 0, |_, _| {});
            }
        });
        p.space(12);
        p.card(|p| {
            self.mode(p);
            p.divider();
            self.language(p);
        });
        p.space(18);
        let y = p.y;
        let next = p.main_button(p.at(PAD), "Start", Action::Live, self.state(Action::Live)) + p.px(8);
        p.y = y;
        p.button_at(next, "See an example", Action::Example, self.state(Action::Example));
    }

    /// Shown when a file is opened that is not the installed program.
    fn install(&self, p: &mut Pen) {
        p.space(26);
        p.app_icon(56);
        p.space(14);
        let (title, text, button) = match &self.replaces {
            Some(old) if old == version() => (
                "Update WhyLag?",
                format!("Another build of version {old}. Your history and settings stay."),
                "Update",
            ),
            Some(old) => (
                "Update WhyLag?",
                format!("From version {old} to {}. Your history and settings stay.", version()),
                "Update",
            ),
            None => (
                "Install WhyLag?",
                format!("Version {}, only for you. No administrator needed.", version()),
                "Install",
            ),
        };
        p.text(title, 26, true, p.theme.text);
        p.space(4);
        p.text(&text, 15, false, p.theme.soft);
        p.space(18);
        let steps = [
            (icon::EYE, "Opens like any other program", "Press the Windows key and type WhyLag."),
            (icon::FOLDER, "One fixed place", "You can delete the file you opened afterwards."),
            (icon::DELETE, "Easy to remove", "In Windows Settings, under Installed apps."),
        ];
        p.card(|p| {
            for (i, (icon, name, about)) in steps.into_iter().enumerate() {
                if i > 0 {
                    p.divider();
                }
                p.option(icon, name, about, 0, |_, _| {});
            }
        });
        p.space(12);
        p.card(|p| self.language(p));
        p.space(18);
        let y = p.y;
        let next = p.main_button(p.at(PAD), button, Action::Install, self.state(Action::Install)) + p.px(8);
        p.y = y;
        p.button_at(next, "Not now", Action::NotNow, self.state(Action::NotNow));
    }

    /// How much time the charts show.
    fn periods(&self, p: &mut Pen) {
        if self.settings.hides_games() {
            let (top, action) = (p.y, Action::ToggleAll);
            p.y += p.px(2);
            p.button_at(p.at(EDGE), "Show graphics", action, self.state(action));
            p.y = top;
        }
        let right = p.end(EDGE);
        let r = RECT {
            left: right - p.px(240),
            top: p.y,
            right,
            bottom: p.y + p.px(34),
        };
        p.round(r, 12, p.theme.track);
        let gap = p.px(3);
        let width = (r.right - r.left - gap * 2) / 3;
        for (i, minutes) in [1, 5, 10].into_iter().enumerate() {
            let left = r.left + gap + width * i as i32;
            let r = RECT {
                left,
                top: r.top + gap,
                right: left + width,
                bottom: r.bottom - gap,
            };
            let action = Action::Minutes(minutes);
            let open = self.minutes == minutes;
            p.tab(r, 14, &format!("{minutes} min"), action, open, self.state(action));
        }
    }

    /// What each program uses now, or at the moment under the mouse.
    fn programs(&self, p: &mut Pen, bottom: i32) {
        let picked = p.cursor.and_then(|age| reading(&self.samples, age));
        let (line, top) = (p.px(27), p.y);
        let rows = ((bottom - top - p.px(80)) / line).clamp(1, LISTED as i32);
        let card = RECT {
            left: p.at(EDGE),
            top,
            right: p.end(EDGE),
            bottom: top + p.px(80) + rows * line,
        };
        p.panel(card);
        let (left, right) = (p.at(EDGE + INSIDE), p.end(EDGE + INSIDE));
        let title = match (picked, self.samples.last()) {
            (Some(s), Some(last)) => {
                let time = log::now().saturating_sub((last.t - s.t).round() as u64);
                format!("Programs at {}", clock(time))
            }
            _ => "Programs now".into(),
        };
        let r = RECT {
            left,
            top: top + p.px(8),
            right,
            bottom: top + p.px(36),
        };
        p.label(&title, r, 15, true, p.theme.text, DT_LEFT);

        let mut columns = vec![
            (Part::Cpu, "CPU"),
            (Part::Memory, "Memory"),
            (Part::Graphics, "Graphics"),
            (Part::Disk, "Disk"),
        ];
        if self.settings.hides_games() {
            columns.retain(|c| c.0 != Part::Graphics);
        }
        let width = p.px(if p.mirror > 0 { 84 } else { 74 }); // Arabic names are longer
        // On a small screen, names matter more than the last column.
        if right - left - width * (columns.len() as i32) < p.px(130) {
            columns.pop();
        }
        let names = right - width * columns.len() as i32;
        let cell = |i: usize, top: i32| RECT {
            left: names + width * i as i32,
            top,
            right: names + width * (i as i32 + 1),
            bottom: top + line,
        };
        let head = r.bottom + p.px(2);
        for (i, &(part, name)) in columns.iter().enumerate() {
            let (hover, focus) = self.state(Action::Sort(part));
            let color = match self.sort == part {
                true => p.theme.parts[part as usize],
                false if hover => p.theme.text,
                false => p.theme.soft,
            };
            let r = cell(i, head);
            p.label(name, r, 13, true, color, DT_RIGHT);
            if focus {
                p.outline(r, 6);
            }
            p.button_pushed(r, Action::Sort(part));
        }
        let mut list: Vec<&Program> = picked
            .or(self.samples.last())
            .map_or(Vec::new(), |s| s.programs.iter().collect());
        list.sort_by(|a, b| used(b, self.sort).total_cmp(&used(a, self.sort)));
        for (i, program) in list.into_iter().take(rows as usize).enumerate() {
            let top = head + line * (i as i32 + 1);
            let r = RECT {
                left,
                top,
                right: names,
                bottom: top + line,
            };
            let size = p.px(18);
            let icon = RECT {
                left,
                top: top + (line - size) / 2 + p.px(1),
                right: left + size,
                bottom: top + (line - size) / 2 + p.px(1) + size,
            };
            p.program_icon(&program.name, None, icon);
            let r = RECT { left: icon.right + p.px(9), ..r };
            p.label(&apps::show(&program.name), r, 13, false, p.theme.text, DT_LEFT);
            for (i, &(part, _)) in columns.iter().enumerate() {
                let sorted = self.sort == part;
                let color = if sorted { p.theme.text } else { p.theme.soft };
                let text = used_text(program, part);
                p.label(&text, cell(i, top), 13, sorted, color, DT_RIGHT);
            }
        }
        p.y = card.bottom;
    }

    /// The last freezes, if there is room for them, and the week below.
    fn recent(&self, p: &mut Pen, bottom: i32) {
        p.space(12);
        let (top, line) = (p.y, p.px(48));
        let week = p.px(12 + 40 + 118);
        let show_week = !self.entries.is_empty() && bottom - top >= week + p.px(48) + line * 3;
        let end = bottom;
        let bottom = if show_week { bottom - week } else { bottom };
        let fit = (bottom - top - p.px(48)) / line;
        if fit < 1 {
            return;
        }
        let newest: Vec<&Entry> = self.entries.iter().rev().collect();
        let rows = log::runs(&newest);
        let shown = rows.len().min(fit as usize);
        let card = RECT {
            left: p.at(EDGE),
            top,
            right: p.end(EDGE),
            bottom: top + p.px(48) + line * shown.max(1) as i32,
        };
        p.panel(card);
        let title = RECT {
            left: p.at(EDGE + INSIDE),
            top: top + p.px(8),
            right: card.right,
            bottom: top + p.px(36),
        };
        p.label("Recent freezes", title, 15, true, p.theme.text, DT_LEFT);
        p.y = title.bottom + p.px(6);
        if shown == 0 {
            p.text("Nothing yet.", 13, false, p.theme.soft);
        }
        // Line the list up with the title.
        let (left, wide, inset) = (p.left, p.wide, p.px(EDGE + INSIDE - PAD));
        p.column(left + inset, wide - inset * 2);
        self.rows_of(p, &rows[..shown]);
        p.column(left, wide);
        if show_week && end - card.bottom >= week {
            p.y = card.bottom + p.px(12);
            self.week(p, Some("Freezes in the last 7 days"));
        }
    }

    /// Freezes per day in the last week.
    fn week(&self, p: &mut Pen, title: Option<&str>) {
        const DAY: u64 = 24 * 3600;
        let date = |unix: u64| {
            let t = local(unix).1;
            (t.wYear, t.wMonth, t.wDay)
        };
        let now = log::now();
        let days: Vec<(usize, u16)> = (0..7)
            .rev()
            .map(|ago| {
                let day = now.saturating_sub(ago * DAY);
                let count = self.entries.iter().filter(|e| date(e.time) == date(day));
                (count.count(), local(day).1.wDayOfWeek)
            })
            .collect();
        let most = days.iter().map(|d| d.0).max().unwrap_or(0).max(1) as i32;
        let head = if title.is_some() { p.px(40) } else { 0 };
        let r = RECT {
            left: p.at(EDGE),
            top: p.y,
            right: p.end(EDGE),
            bottom: p.y + p.px(118) + head,
        };
        p.panel(r);
        if let Some(title) = title {
            let r = RECT {
                left: p.at(EDGE + INSIDE),
                top: r.top + p.px(8),
                right: p.end(EDGE + INSIDE),
                bottom: r.top + p.px(36),
            };
            p.label(title, r, 15, true, p.theme.text, DT_LEFT);
        }
        let left = p.at(EDGE + INSIDE);
        let width = (p.end(EDGE + INSIDE) - left) / 7;
        for (i, (count, weekday)) in days.into_iter().enumerate() {
            // Days run to the right in every language, like the charts.
            let left = left + width * if p.mirror > 0 { 6 - i } else { i } as i32;
            let label = RECT {
                left,
                top: r.bottom - p.px(28),
                right: left + width,
                bottom: r.bottom - p.px(8),
            };
            let today = i == 6;
            let ink = if today { p.theme.text } else { p.theme.soft };
            const NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            let name = NAMES.get(weekday as usize).unwrap_or(&"");
            p.label(name, label, 12, today, ink, DT_CENTER);
            let height = (p.px(48) * count as i32 / most).max(p.px(3));
            let middle = left + width / 2;
            let bar = RECT {
                left: middle - p.px(11),
                top: label.top - p.px(4) - height,
                right: middle + p.px(11),
                bottom: label.top - p.px(4),
            };
            let color = if count > 0 { p.theme.accent } else { p.theme.line };
            p.round(bar, 4, color);
            if count > 0 {
                let above = RECT {
                    left,
                    top: bar.top - p.px(20),
                    right: left + width,
                    bottom: bar.top - p.px(2),
                };
                p.label(&count.to_string(), above, 12, true, p.theme.text, DT_CENTER);
            }
        }
        p.y = r.bottom;
    }

    /// The last 30 days in three small charts, if there is room for them.
    fn month(&self, p: &mut Pen, bottom: i32) {
        const DAY: u64 = 24 * 3600;
        const SHOWN: usize = 30;
        let height = (bottom - p.y).min(p.px(290));
        if height < p.px(190) {
            return;
        }
        let card = RECT { left: p.at(EDGE), top: p.y, right: p.end(EDGE), bottom: p.y + height };
        p.panel(card);
        let (left, right) = (p.at(EDGE + INSIDE), p.end(EDGE + INSIDE));
        let title = RECT { left, top: card.top + p.px(8), right, bottom: card.top + p.px(36) };
        p.label("Last 30 days", title, 15, true, p.theme.text, DT_LEFT);
        let watched = self.days.iter().filter(|d| d.watched > 0.0).count();
        if watched < 7 {
            let text = "It fills up day by day while WhyLag? runs.";
            p.label(text, title, 12, false, p.theme.soft, DT_RIGHT);
        }

        let now = log::now();
        let date = |unix: u64| {
            let t = local(unix).1;
            (t.wYear, t.wMonth, t.wDay)
        };
        let ago = |i: usize| now.saturating_sub((SHOWN - 1 - i) as u64 * DAY);
        let entries: Vec<_> = self.entries.iter().map(|e| date(e.time)).collect();
        let freezes = |i: usize| entries.iter().filter(|d| **d == date(ago(i))).count() as f64;
        let minutes = |i: usize, value: fn(&Day) -> f64| {
            let day = (ago(i) / DAY) as u32;
            self.days.iter().find(|d| d.day == day).map_or(0.0, |d| (value(d) / 60.0).round())
        };
        let charts: [(&str, Vec<f64>, &str, f64, COLORREF); 3] = [
            ("Freezes", (0..SHOWN).map(freezes).collect(), "", 3.0, p.theme.accent),
            (
                "Memory almost full",
                (0..SHOWN).map(|i| minutes(i, |d| d.memory)).collect(),
                " min",
                10.0,
                p.theme.parts[Part::Memory as usize],
            ),
            (
                "Processor fully busy",
                (0..SHOWN).map(|i| minutes(i, |d| d.cpu)).collect(),
                " min",
                10.0,
                p.theme.parts[Part::Cpu as usize],
            ),
        ];
        let gap = p.px(32);
        let wide = (right - left - gap * 2) / 3;
        for (i, (name, values, unit, least, color)) in charts.into_iter().enumerate() {
            let left = left + (wide + gap) * i as i32;
            let top = title.bottom + p.px(8);
            let head = RECT { left, top, right: left + wide, bottom: top + p.px(22) };
            p.label(name, head, 13, false, p.theme.text, DT_LEFT);
            let sum: f64 = values.iter().sum();
            let text = if sum > 0.0 { format!("{sum:.0}{unit} in total") } else { "none".into() };
            p.label(&text, head, 13, true, p.theme.text, DT_RIGHT);

            let foot = RECT { top: card.bottom - p.px(30), bottom: card.bottom - p.px(10), ..head };
            let base = foot.top - p.px(4);
            let room = base - head.bottom - p.px(10);
            // One small number should not look like a disaster.
            let most = values.iter().copied().fold(least, f64::max);
            for (day, value) in values.into_iter().enumerate() {
                // Days run to the right in every language, like the charts.
                let at = if p.mirror > 0 { SHOWN - 1 - day } else { day } as i32;
                let from = left + wide * at / SHOWN as i32;
                let to = left + wide * (at + 1) / SHOWN as i32 - p.px(3);
                let height = ((room as f64 * value / most) as i32).max(p.px(3));
                let bar = RECT { left: from, top: base - height, right: to, bottom: base };
                p.round(bar, 3, if value > 0.0 { color } else { p.theme.line });
            }
            let first = when(ago(0));
            let first = first.split(',').next().unwrap_or_default();
            let (start, end) = if p.mirror > 0 { (DT_RIGHT, DT_LEFT) } else { (DT_LEFT, DT_RIGHT) };
            p.label(first, foot, 12, false, p.theme.soft, start);
            p.label("Today", foot, 12, false, p.theme.soft, end);
        }
        p.y = card.bottom;
    }

    fn state(&self, action: Action) -> (bool, bool) {
        (self.hover == Some(action), self.focus == Some(action))
    }

    fn tabs(&self, p: &mut Pen) {
        let (left, right) = (p.at(EDGE), p.end(EDGE));
        let r = RECT {
            left,
            top: p.y,
            right,
            bottom: p.y + p.px(36),
        };
        p.round(r, 12, p.theme.track);
        let tabs = [
            ("Live", Action::Live, Page::Live),
            ("History", Action::History, Page::History),
            ("Checkup", Action::Checkup, Page::Checkup),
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
            // The large window shows reports on the history page.
            let beside = self.wide && (self.page, page) == (Page::Report, Page::History);
            p.tab(r, 14, name, action, self.page == page || beside, self.state(action));
        }
        p.y = r.bottom;
    }

    fn live(&self, p: &mut Pen) {
        self.headline(p);
        p.space(14);
        let rows = self.rows();
        let heights = p.small_heights(&rows, &self.samples, 102);
        p.tiles(&rows, &self.samples, false, &heights, |row| Some(self.note(row)));
        p.space(10);
        let text = "You can close this window. It keeps watching.";
        p.under_charts(text, &self.samples, log::now());
        p.space(12);
        p.card(|p| {
            let about = "See why, and what you can do.";
            self.command(p, icon::HEALTH, "Is the PC slow?", about, "Help me", Action::Help);
        });
        // What matters most for this use.
        match self.settings.mode {
            1 => {
                let Some(game) = self.games.last() else { return };
                p.space(12);
                p.card(|p| {
                    p.space(10);
                    self.game(p, game, Some(Action::Games));
                });
            }
            2 => {
                p.space(12);
                let about = match self.checkup.as_ref().map(Checkup::to_look_at) {
                    None => "Drives, restarts and startup programs.".into(),
                    Some(count) => to_look_at(count),
                };
                p.card(|p| {
                    self.command(p, icon::HEALTH, "Checkup", &about, "Open", Action::Checkup);
                });
                self.show_gaming(p);
            }
            _ => {}
        }
    }

    /// Brings back what is hidden for work.
    fn show_gaming(&self, p: &mut Pen) {
        if self.settings.hides_games() {
            p.space(12);
            self.button_row(p, &[("Show gaming parts", Action::ToggleAll)]);
        }
    }

    /// Slow, health and startup programs, one at a time.
    fn checkup(&self, p: &mut Pen) {
        p.text("Checkup", 26, true, p.theme.text);
        p.space(12);
        let items = [0, 1, 2].map(|i| (LOOKS[i as usize], Action::Look(i), self.look == i));
        self.parts(p, &items);
        p.space(16);
        self.part_of_checkup(p, self.look);
    }

    fn part_of_checkup(&self, p: &mut Pen, look: u8) {
        match look {
            0 => self.why_slow(p),
            1 => self.health(p),
            _ => self.starters(p),
        }
    }

    /// What became of the program that the user closed.
    fn helped(&self, p: &mut Pen, name: &str, help: Help) {
        let name = apps::show(name);
        let (color, title, about) = match help {
            Help::Waiting | Help::Closed => (
                p.theme.bar,
                format!("Waiting for {name}"),
                "It may be asking you to save. This takes a few seconds.".into(),
            ),
            Help::Helped(before, now) => (
                p.theme.good,
                format!("{name} is closed"),
                format!(
                    "Free memory: {:.1} GB before, {:.1} GB now. Processor: {:.0}% busy before, {:.0}% now.",
                    before.free, now.free, before.cpu, now.cpu
                ),
            ),
            Help::Hidden => (
                p.theme.warn,
                format!("{name} still runs"),
                "Its window is closed, but it runs on, usually next to the clock. Right-click its \
                 icon there to exit it."
                    .into(),
            ),
            Help::Open => (
                p.theme.warn,
                format!("{name} is still open"),
                "Look at its window. It may be asking you to save.".into(),
            ),
            Help::Refused => (
                p.theme.warn,
                format!("{name} could not be closed"),
                "It has no window any more, or it runs as administrator. Close it yourself.".into(),
            ),
        };
        p.status(color, &title);
        p.space(4);
        p.text(&about, 14, false, p.theme.soft);
        p.space(14);
        if !matches!(help, Help::Waiting | Help::Closed) {
            self.button_row(p, &[("Check again", Action::Checkup)]);
        }
    }

    /// Programs that can be closed because of what was found.
    fn close_list(&self, p: &mut Pen) {
        if self.closable.is_empty() {
            return;
        }
        p.text("You can close", 15, true, p.theme.text);
        p.space(8);
        p.card(|p| {
            p.space(6);
            for (i, program) in self.closable.iter().enumerate() {
                let (top, line, size) = (p.y, p.px(46), p.px(22));
                let (left, right) = (p.at(EDGE + INSIDE), p.end(EDGE + INSIDE));
                let icon = RECT {
                    left,
                    top: top + (line - size) / 2,
                    right: left + size,
                    bottom: top + (line - size) / 2 + size,
                };
                p.program_icon(&program.name, None, icon);
                let button = right - p.width("Close", 13, true) - p.px(28);
                let name = RECT {
                    left: icon.right + p.px(12),
                    top: top + p.px(4),
                    right: button - p.px(10),
                    bottom: top + p.px(25),
                };
                p.label(&apps::show(&program.name), name, 14, true, p.theme.text, DT_LEFT);
                let about = RECT { top: name.bottom - p.px(1), bottom: top + line - p.px(3), ..name };
                let gb = program.ram / (1u64 << 30) as f64;
                let text = format!("Memory {gb:.1} GB, processor {:.0}%", program.cpu);
                p.label(&text, about, 12, false, p.theme.soft, DT_LEFT);
                p.y = top + p.px(8);
                let action = Action::Close(i as u8);
                p.button_at(button, "Close", action, self.state(action));
                p.y = top + line;
            }
            p.space(6);
        });
        p.space(14);
    }

    fn why_slow(&self, p: &mut Pen) {
        if let Some((name, help)) = &self.help {
            return self.helped(p, name, *help);
        }
        match &self.slow {
            None => p.status(p.theme.bar, "Still watching"),
            Some(found) if found.is_empty() => p.status(p.theme.good, "Nothing slows it down"),
            Some(_) => p.status(p.theme.warn, "Here is why"),
        }
        p.space(4);
        let text = match &self.slow {
            None => "It needs a minute of readings first. Check again soon.",
            Some(found) if found.is_empty() => {
                "Nothing took too much lately. If it gets slow, check again."
            }
            Some(_) => "What took too much in the last minutes.",
        };
        p.text(text, 14, false, p.theme.soft);
        p.space(14);
        let found = self.slow.as_deref().unwrap_or_default();
        if !found.is_empty() {
            p.card(|p| {
                for (i, f) in found.iter().enumerate() {
                    if i > 0 {
                        p.divider();
                    }
                    let part = Part::behind(f.cause).unwrap_or(Part::Cpu);
                    let also: Vec<&str> = f.who.as_deref().into_iter().collect();
                    let (about, color) = (apps::tidy(&f.about, &also), p.theme.parts[part as usize]);
                    p.option_in(part.icon(), color, f.title, &about, 0, |_, _| {});
                }
            });
            p.space(14);
        }
        self.close_list(p);
        self.button_row(p, &[("Check again", Action::Checkup)]);
    }

    fn health(&self, p: &mut Pen) {
        let Some(checkup) = &self.checkup else {
            return p.status(p.theme.bar, "Looking...");
        };
        let count = checkup.to_look_at();
        p.status(if count == 0 { p.theme.good } else { p.theme.warn }, &to_look_at(count));
        p.space(14);
        p.card(|p| {
            for (i, item) in checkup.items.iter().enumerate() {
                if i > 0 {
                    p.divider();
                }
                let icon = match item.kind {
                    Kind::Drive => Part::Disk.icon(),
                    Kind::Restart => icon::POWER,
                    Kind::Update => icon::UPDATE,
                    Kind::Battery => icon::BATTERY,
                    Kind::Startup => icon::STOPWATCH,
                    Kind::Upgrade => icon::UPGRADE,
                };
                let color = match item.state {
                    State::Good => p.theme.good,
                    State::Note => p.theme.soft,
                    State::Look => p.theme.warn,
                };
                let width = item.place.map_or(0, |_| p.width("Open", 13, true) + p.px(28));
                p.option_in(icon, color, &item.title, &item.about, width, |p, r| {
                    if let Some(place) = item.place {
                        let (y, action) = (p.y, Action::GoTo(place));
                        p.y = r.top - p.px(2);
                        p.button_at(r.left, "Open", action, self.state(action));
                        p.y = y;
                    }
                });
            }
        });
        p.space(12);
        p.text("This page only looks. It changes nothing.", 12, false, p.theme.soft);
    }

    fn starters(&self, p: &mut Pen) {
        /// More do not fit on small screens. One less leaves room to say so.
        const MOST: usize = 8;
        let Some(checkup) = &self.checkup else {
            return p.status(p.theme.bar, "Looking...");
        };
        let list = &checkup.starters;
        if !list.iter().any(|s| s.on) {
            p.text("No program starts with Windows.", 14, false, p.theme.soft);
            p.space(12);
        }
        let groups: [(&str, fn(&Starter) -> bool); 3] = [
            ("Start with Windows", |s| s.on && s.switch.is_some()),
            ("Turned off", |s| !s.on),
            ("For all users, often drivers", |s| s.on && s.switch.is_none()),
        ];
        let most = if list.len() > MOST { MOST - 1 } else { MOST };
        let mut room = most;
        for (title, belongs) in groups {
            // The number of each stays, because it says which switch was clicked.
            let group: Vec<_> = list.iter().enumerate().filter(|(_, s)| belongs(s)).collect();
            let shown = group.len().min(room);
            if shown == 0 {
                continue;
            }
            room -= shown;
            p.text(&format!("{title}: {}", group.len()), 13, true, p.theme.text);
            p.space(6);
            p.card(|p| {
                p.space(4);
                for (i, starter) in &group[..shown] {
                    self.starter(p, *i, starter);
                }
                p.space(4);
            });
            p.space(12);
        }
        if list.len() > most {
            p.text(&format!("And {} more.", list.len() - most), 13, false, p.theme.soft);
            p.space(10);
        }
        self.button_row(p, &[("Open Windows Settings", Action::GoTo(Place::Startup))]);
        p.space(12);
        let text = "Those without a switch, and apps from the Microsoft Store, can only be turned off \
                    there. Leave antivirus and drivers on.";
        p.text(text, 12, false, p.theme.soft);
    }

    fn starter(&self, p: &mut Pen, index: usize, s: &Starter) {
        let size = p.px(18);
        let (left, top, line) = (p.at(EDGE + INSIDE), p.y, p.px(32));
        let end = p.end(EDGE + INSIDE);
        if s.switch.is_some() {
            let (height, action) = (p.px(24), Action::Starter(index as u8));
            let top = top + (line - height) / 2;
            let r = RECT { left: end - p.px(42), top, right: end, bottom: top + height };
            p.switch(r, self.knob(action), action, self.state(action));
        }
        let icon = RECT {
            left,
            top: top + (line - size) / 2,
            right: left + size,
            bottom: top + (line - size) / 2 + size,
        };
        p.program_icon(s.file.as_deref().unwrap_or("x.exe"), None, icon);
        let r = RECT {
            left: icon.right + p.px(12),
            top,
            right: end - p.px(56),
            bottom: top + line,
        };
        let name = s.file.as_deref().map_or(s.name.clone(), apps::show);
        let color = if s.on { p.theme.text } else { p.theme.soft };
        p.label(&name, r, 14, false, color, DT_LEFT);
        p.y += line;
    }

    /// Asks whether the answer was right, to improve the next version.
    fn question(&self, p: &mut Pen, report: &Report) {
        let answer = self.answers.iter().find(|a| a.0 == self.time).map(|a| a.1);
        if self.example {
            return;
        }
        if report.verdict == Verdict::Nothing {
            p.space(10);
            if answer.is_some() {
                // A freeze right after another one is not listed twice.
                let text = match self.saved.contains(&self.time) {
                    true => "Noted, thank you. It is in History.",
                    false => "Noted, thank you.",
                };
                p.text(text, 13, false, p.theme.soft);
            } else {
                let action = Action::Answer(Answer::Missed);
                self.button_row(p, &[("But something did freeze", action)]);
            }
            return p.space(6);
        }
        // "Not sure" is neither right nor wrong.
        let unsure = report.verdict == Verdict::NotSure && report.cause == Cause::Unknown;
        if unsure || !self.saved.contains(&self.time) {
            return;
        }
        p.space(8);
        let (top, height) = (p.y, p.px(32));
        let label = RECT { left: p.at(PAD), top, right: p.end(PAD), bottom: top + height };
        let text = "Was this right?";
        p.label(text, label, 14, true, p.theme.text, DT_LEFT);
        let left = label.left + p.width(text, 14, true) + p.px(16);
        let r = RECT { left, right: left + p.px(130), ..label };
        p.round(r, 11, p.theme.track);
        let item = |name, a| (name, Action::Answer(a), answer == Some(a));
        self.pills(p, r, 13, &[item("Yes", Answer::Right), item("No", Answer::Wrong)]);
        if answer.is_some() {
            // Behind the buttons, so they stay under the mouse.
            let r = RECT { left: r.right + p.px(14), ..label };
            p.label("Thank you", r, 13, false, p.theme.soft, DT_LEFT);
        }
        p.y = top + height;
        p.space(6);
    }

    fn headline(&self, p: &mut Pen) {
        let (color, title, about) = condition(last_minute(&self.samples), p.theme);
        if self.wide {
            // The small window has it below the charts.
            let (y, text) = (p.y, "Is the PC slow?");
            let left = p.end(PAD) - p.width(text, 13, true) - p.px(28);
            p.button_at(left, text, Action::Help, self.state(Action::Help));
            p.y = y;
        }
        p.status(color, title);
        p.space(4);
        let shortcut = self.settings.shortcut();
        if !self.shortcut_ok {
            let text = format!(
                "Another program already uses {shortcut}. Choose a different shortcut in Settings."
            );
            p.text(&text, 14, false, p.theme.hot);
        } else if let Some(about) = about {
            p.text(about, 14, false, p.theme.soft);
        } else {
            let text = format!("Something froze? Press {shortcut} to see why.");
            p.text(&text, 14, false, p.theme.soft);
        }
    }

    /// The line under a live chart: who uses the most.
    fn note(&self, row: &Row) -> (String, String) {
        let now = self.samples.last();
        let top = |list: fn(&Sample) -> &Vec<Usage>, least: f64, show: fn(f64) -> String| {
            let most = now.and_then(|s| list(s).first());
            most.filter(|u| u.value >= least)
                .map_or(("Nothing much".into(), String::new()), |u| {
                    (apps::show(&u.name), show(u.value))
                })
        };
        let percent = |v: f64| format!("{v:.0}%");
        match row.part {
                Part::Cpu => top(|s| &s.top_cpu, 0.0, percent),
                Part::Memory => top(
                    |s| &s.top_ram,
                    0.0,
                    |v| format!("{:.1} GB", v / (1u64 << 30) as f64),
                ),
                Part::Graphics => top(|s| &s.top_gpu, 1.0, percent),
                Part::Disk => top(|s| &s.top_io, 1e5, |v| format!("{:.1} MB/s", v / 1e6)),
                Part::Heat | Part::Internet => {
                ("Highest".into(), row.peak(&self.samples))
            }
        }
    }

    /// With `bottom`, the charts grow to fill the large window.
    fn report(&self, p: &mut Pen, bottom: Option<i32>) {
        let Some(report) = &self.report else { return };
        if self.example {
            p.text("This is only an example. Nothing froze.", 13, false, p.theme.soft);
            p.space(8);
        }
        let copy = if self.copied { "Copied" } else { "Copy report" };
        if bottom.is_some() && !self.example {
            // At the top, where even a small screen has room.
            let (y, left) = (p.y, p.end(PAD) - p.width(copy, 13, true) - p.px(28));
            p.button_at(left, copy, Action::Copy, self.state(Action::Copy));
            p.y = y;
        }
        let samples = &self.samples;
        let (label, headline, note) = report.title();
        let top = p.y;
        let (mut left, right) = (p.at(PAD), p.end(PAD));
        if let Some(name) = named(report) {
            let size = p.px(44);
            let r = RECT {
                left,
                top: top + p.px(4),
                right: left + size,
                bottom: top + p.px(4) + size,
            };
            p.program_icon(name, Part::behind(report.cause), r);
            left = r.right + p.px(14);
        }
        if let Some(label) = label {
            p.text_in(left, right, label, 13, true, p.theme.accent);
        }
        p.text_in(left, right, &apps::show(headline), 26, true, p.theme.text);
        let jump = self.jump_text();
        let remarks: Vec<&str> =
            note.into_iter().chain(jump.as_deref()).chain(self.repeats.as_deref()).collect();
        if !remarks.is_empty() {
            p.space(2);
            p.text_in(left, right, &remarks.join(". "), 13, false, p.theme.soft);
        }
        if named(report).is_some() {
            p.y = p.y.max(top + p.px(52));
        }
        p.space(14);
        for line in &report.details {
            p.text(&tidy(report, line), 15, false, p.theme.text);
            p.space(6);
        }
        if let Some(tip) = &report.tip {
            p.space(8);
            p.text("What you can do", 13, true, p.theme.accent);
            p.space(2);
            p.text(&tidy(report, tip), 15, false, p.theme.text);
            p.space(6);
        }
        self.question(p, report);
        p.space(14);
        // There are no readings from before a sudden shutdown.
        if samples.is_empty() {
            if bottom.is_none() {
                p.button(copy, Action::Copy, self.state(Action::Copy));
            }
            return;
        }
        let rows = self.rows();
        let heights = match bottom {
            Some(bottom) => p.tile_heights(bottom - p.y - p.px(28), &rows, samples, 64, 260),
            None => p.small_heights(&rows, samples, 84),
        };
        p.tiles(&rows, samples, true, &heights, |_| None);
        p.space(10);
        let mut text = format!("Highest in the minute before {}.", moment(self.time));
        let froze = !frozen_times(samples).is_empty();
        let stuttered = samples.iter().any(|s| s.hitches.count > 0);
        text += match (froze, stuttered) {
            (true, true) => " Shaded: frozen or stuttering.",
            (true, false) => " Shaded: frozen.",
            (false, true) => " Shaded: stuttering.",
            (false, false) => "",
        };
        p.under_charts(&text, samples, self.time);
        if self.example || bottom.is_some() {
            return;
        }
        p.space(14);
        p.button(copy, Action::Copy, self.state(Action::Copy));
    }

    /// Pills next to each other, of which one is open.
    fn pills(&self, p: &mut Pen, r: RECT, size: i32, items: &[(&str, Action, bool)]) {
        let gap = p.px(3);
        let width = (r.right - r.left - gap * 2) / items.len() as i32;
        for (i, &(name, action, open)) in items.iter().enumerate() {
            let left = r.left + gap + width * i as i32;
            let r = RECT {
                left,
                top: r.top + gap,
                right: left + width,
                bottom: r.bottom - gap,
            };
            p.tab(r, size, name, action, open, self.state(action));
        }
    }

    /// Pills over the whole column, below the title of a page.
    fn parts(&self, p: &mut Pen, items: &[(&str, Action, bool)]) {
        let r = RECT {
            left: p.at(EDGE),
            top: p.y,
            right: p.end(EDGE),
            bottom: p.y + p.px(34),
        };
        p.round(r, 12, p.theme.track);
        self.pills(p, r, 13, items);
        p.y = r.bottom;
    }

    fn button_row(&self, p: &mut Pen, items: &[(&str, Action)]) {
        let (top, mut left) = (p.y, p.at(PAD));
        for &(name, action) in items {
            p.y = top;
            left = p.button_at(left, name, action, self.state(action)) + p.px(8);
        }
    }

    /// With `bottom`, as many rows as fit above it.
    fn history(&self, p: &mut Pen, bottom: Option<i32>) {
        p.text("History", 26, true, p.theme.text);
        p.space(12);
        let hides = self.settings.hides_games();
        let list = if hides && self.list == 2 { 0 } else { self.list };
        let items = [
            ("Freezes", Action::List(0), list == 0),
            ("Programs", Action::List(1), list == 1),
            ("Games", Action::List(2), list == 2),
        ];
        self.parts(p, if hides { &items[..2] } else { &items });
        p.space(14);
        match list {
            0 => self.freezes(p, bottom),
            1 => self.offenders(p, bottom),
            _ => self.games(p, bottom),
        }
    }

    /// How many rows fit, with room for `below` under them.
    fn fitting(&self, p: &Pen, bottom: Option<i32>, below: i32) -> usize {
        bottom.map_or(SHOWN, |bottom| {
            ((bottom - p.y - p.px(10 + below)) / p.px(48)).max(1) as usize
        })
    }

    fn freezes(&self, p: &mut Pen, bottom: Option<i32>) {
        let wanted = |e: &&Entry| self.filter.as_ref().is_none_or(|name| e.name == *name);
        let all: Vec<&Entry> = self.entries.iter().rev().filter(wanted).collect();
        let text = match &self.filter {
            _ if self.entries.is_empty() => {
                "Nothing yet. When something freezes, it shows up here.".to_string()
            }
            Some(name) => format!("Only {}.", apps::show(name)),
            None => match log::repeat_offender(&self.entries, log::now()) {
                Some((name, count)) => {
                    format!("{} came up {count} times in the last 7 days.", apps::show(name))
                }
                None => "No program came up more than once in the last 7 days.".into(),
            },
        };
        p.text(&text, 14, false, p.theme.soft);
        p.space(14);
        if self.entries.is_empty() {
            return;
        }
        if bottom.is_some() && self.filter.is_none() {
            self.week(p, None);
            p.space(12);
        }
        let fit = self.fitting(p, bottom, 14 + 30 + 12 + 18);
        // The list of one program shows each of its freezes.
        let rows = if self.filter.is_some() { all.chunks(1).collect() } else { log::runs(&all) };
        let from = if self.from < rows.len() { self.from } else { 0 };
        p.card(|p| {
            p.space(10);
            self.rows_of(p, &rows[from..rows.len().min(from + fit)]);
        });
        let mut buttons = Vec::new();
        if self.filter.is_some() {
            buttons.push(("Show all", Action::AllFreezes));
        }
        if from > 0 {
            buttons.push(("Newer", Action::From(from.saturating_sub(fit))));
        }
        if from + fit < rows.len() {
            buttons.push(("Older", Action::From(from + fit)));
        }
        if !buttons.is_empty() {
            p.space(14);
            self.button_row(p, &buttons);
        }
        p.space(12);
        p.text("Click a freeze to see its report.", 12, false, p.theme.soft);
    }

    /// Which programs came up most often.
    fn offenders(&self, p: &mut Pen, bottom: Option<i32>) {
        let list = log::offenders(&self.entries);
        if list.is_empty() {
            let text = "Nothing yet. Programs that froze or caused a freeze show up here.";
            return p.text(text, 14, false, p.theme.soft);
        }
        p.text("Programs that froze or caused a freeze.", 14, false, p.theme.soft);
        p.space(14);
        let fit = self.fitting(p, bottom, 12 + 18);
        p.card(|p| {
            p.space(10);
            for o in list.iter().take(fit) {
                let open = Action::Program(o.time);
                let about = match o.cause {
                    Cause::Unknown => format!("Mostly unknown. Last on {}", when(o.time)),
                    cause => format!("Mostly: {}. Last on {}", cause.text(), when(o.time)),
                };
                let count = match o.count {
                    1 => "once".to_string(),
                    n => format!("{n} times"),
                };
                let color = color_of(o.cause, p.theme);
                let icon = (o.name.as_str(), Part::behind(o.cause));
                let open = Some((open, self.state(open)));
                p.entry(color, icon, &apps::show(&o.name), &about, &count, open, false);
            }
        });
        p.space(12);
        p.text("Click a program to see its freezes.", 12, false, p.theme.soft);
    }

    /// How the last games went.
    fn games(&self, p: &mut Pen, bottom: Option<i32>) {
        if self.games.is_empty() {
            let text = if self.settings.games {
                "Nothing yet. Play a game for a few minutes, and once you close it, its summary \
                 shows up here."
            } else {
                "Turned off. Turn on \"Remember games\" in Settings."
            };
            return p.text(text, 14, false, p.theme.soft);
        }
        p.text("How each game went, once you closed it.", 14, false, p.theme.soft);
        p.space(14);
        let fit = self.fitting(p, bottom, 0);
        p.card(|p| {
            p.space(10);
            for g in self.games.iter().rev().take(fit) {
                self.game(p, g, None);
            }
        });
    }

    fn game(&self, p: &mut Pen, g: &Session, open: Option<Action>) {
        let color = match (g.freezes, g.stutters) {
            (0, 0) => p.theme.good,
            (0, _) => p.theme.warn,
            _ => p.theme.hot,
        };
        let mut about = g.about();
        if let Some(compared) = g.compared(&self.games) {
            about = format!("{compared}. {about}");
        }
        let open = open.map(|action| (action, self.state(action)));
        let name = apps::show(&g.name);
        p.entry(color, (&g.name, None), &name, &about, &when(g.time), open, false);
    }

    /// One row for each freeze, or for several that belong together.
    fn rows_of(&self, p: &mut Pen, rows: &[&[&Entry]]) {
        for row in rows {
            let [e] = row else {
                self.run(p, row);
                continue;
            };
            let icon = (e.name.as_str(), Part::behind(e.cause));
            let open = Action::Open(e.time);
            let open = self.saved.contains(&e.time).then_some((open, self.state(open)));
            let cause = self.reason(e);
            // The large window shows the report next to the list.
            let shown = self.wide && self.report.is_some() && self.time == e.time;
            let color = color_of(e.cause, p.theme);
            p.entry(color, icon, &e.title(), &cause, &when(e.time), open, shown);
        }
    }

    /// Several freezes of one program. A click shows them one by one.
    fn run(&self, p: &mut Pen, run: &[&Entry]) {
        let all: Vec<Entry> = run.iter().map(|e| (*e).clone()).collect();
        let (Some(sum), Some(first)) = (log::offenders(&all).pop(), run.last()) else { return };
        let minutes = (sum.time - first.time).div_ceil(60).max(1);
        let about = format!("{} times in {minutes} min", sum.count);
        let open = Action::Program(sum.time);
        let shown = self.wide && self.report.is_some() && run.iter().any(|e| e.time == self.time);
        let icon = (sum.name.as_str(), Part::behind(sum.cause));
        let open = Some((open, self.state(open)));
        let color = color_of(sum.cause, p.theme);
        p.entry(color, icon, &apps::show(&sum.name), &about, &when(sum.time), open, shown);
    }

    /// One group of settings, chosen above.
    fn settings(&self, p: &mut Pen) {
        p.text("Settings", 26, true, p.theme.text);
        p.space(12);
        let items = [
            (GROUPS[0], Action::Group(0), self.group == 0),
            (GROUPS[1], Action::Group(1), self.group == 1),
            (GROUPS[2], Action::Group(2), self.group == 2),
            (GROUPS[3], Action::Group(3), self.group == 3),
            (GROUPS[4], Action::Group(4), self.group == 4),
        ];
        self.parts(p, &items);
        p.space(12);
        self.group(p, self.group);
    }

    fn group(&self, p: &mut Pen, group: u8) {
        match group {
            0 => self.general(p),
            1 => self.watching(p),
            2 => self.notices(p),
            3 => self.permissions(p),
            _ => self.data(p),
        }
    }

    fn toggle(&self, p: &mut Pen, icon: &str, name: &str, about: &str, action: Action) {
        let width = p.px(44);
        p.option(icon, name, about, width, |p, r| {
            p.switch(r, self.knob(action), action, self.state(action));
        });
    }

    fn choice(
        &self,
        p: &mut Pen,
        icon: &str,
        name: &str,
        about: &str,
        items: &[(&str, Action, bool)],
    ) {
        let widest = items.iter().map(|i| p.width(i.0, 12, true)).max().unwrap_or(0);
        let width = (widest + p.px(14)).max(p.px(54)) * items.len() as i32 + p.px(6);
        p.option(icon, name, about, width, |p, r| {
            let r = RECT {
                top: r.top - p.px(2),
                bottom: r.bottom + p.px(2),
                ..r
            };
            p.round(r, 11, p.theme.line);
            self.pills(p, r, 12, items);
        });
    }

    fn command(&self, p: &mut Pen, icon: &str, name: &str, about: &str, button: &str, action: Action) {
        let width = p.width(button, 13, true) + p.px(28);
        p.option(icon, name, about, width, |p, r| {
            let y = p.y;
            p.y = r.top - p.px(2);
            let state = self.state(action);
            match action {
                _ if action == Action::Help || button == "Update" => p.main_button(r.left, button, action, state),
                _ => p.button_at(r.left, button, action, state),
            };
            p.y = y;
        });
    }

    /// A dot in the color of each theme.
    fn palettes(&self, p: &mut Pen) {
        let (size, gap) = (p.px(28), p.px(6));
        let count = PALETTES.len() as i32;
        let chosen = self.settings.palette;
        let width = size * count + gap * (count - 1);
        p.option(icon::THEME, "Theme", PALETTES[chosen as usize], width, |p, r| {
            for (i, theme) in self.themes().iter().enumerate() {
                let left = r.left + (size + gap) * i as i32;
                let top = r.top + (r.bottom - r.top - size) / 2;
                let r = RECT { left, top, right: left + size, bottom: top + size };
                let action = Action::Palette(i as u32);
                p.swatch(r, theme.accent, chosen == i as u32, action, self.state(action));
            }
        });
    }

    fn language(&self, p: &mut Pen) {
        let language = self.settings.language;
        let items = [
            ("Auto", Action::Language(0), language == 0),
            ("English", Action::Language(1), language == 1),
            ("العربية", Action::Language(2), language == 2),
        ];
        self.choice(p, icon::LANGUAGE, "Language", "Auto follows Windows.", &items);
    }

    fn mode(&self, p: &mut Pen) {
        let mode = self.settings.mode;
        let items = [
            ("Gaming", Action::Mode(1), mode == 1),
            ("Balanced", Action::Mode(0), mode == 0),
            ("Work", Action::Mode(2), mode == 2),
        ];
        self.choice(p, icon::USER, "Used for", "Changes what you see.", &items);
    }

    fn general(&self, p: &mut Pen) {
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
        p.card(|p| {
            self.mode(p);
            if self.settings.mode == 2 {
                p.divider();
                let about = "Graphics card, games and stutters.";
                self.toggle(p, icon::GAME, "Show gaming parts too", about, Action::ToggleAll);
            }
        });
        p.space(12);
        p.card(|p| {
            let about = "Starts quietly, without this window.";
            self.toggle(p, icon::POWER, "Start with Windows", about, Action::ToggleStartup);
            p.divider();
            let about = "While it is small.";
            self.toggle(p, icon::PIN, "Stay on top of other windows", about, Action::ToggleTop);
            p.divider();
            let theme = self.settings.theme;
            let items = [
                ("Auto", Action::Theme(0), theme == 0),
                ("Light", Action::Theme(1), theme == 1),
                ("Dark", Action::Theme(2), theme == 2),
            ];
            self.palettes(p);
            p.divider();
            self.choice(p, icon::BRIGHTNESS, "Colors", "Auto follows Windows.", &items);
            p.divider();
            self.language(p);
        });
        p.space(12);
        p.card(|p| {
            let (width, action) = (p.keys_width(&keys), Action::ChangeShortcut);
            p.option(icon::KEYBOARD, "Shortcut", about, width, |p, r| {
                p.keys(r, &keys, self.capturing, action, self.state(action));
            });
        });
        p.space(12);
        p.card(|p| self.updates(p));
        p.space(16);
        self.button_row(p, &[("How it works", Action::Welcome), ("Exit", Action::Exit)]);
    }

    fn updates(&self, p: &mut Pen) {
        let (about, button) = match &self.update {
            Update::Unknown => ("Looks on GitHub, only when you click.", "Check for updates"),
            Update::Looking => ("Looking for a newer version...", ""),
            Update::Latest => ("You have the latest version.", "Check again"),
            Update::Ready(new) => {
                let about = format!("Version {} is here. WhyLag? closes and opens again.", new.version);
                return self.command(p, icon::UPDATE, &running(), &about, "Update", Action::Update);
            }
            Update::Loading => ("Downloading the new version...", ""),
            Update::Failed(why) => (*why, "Try again"),
        };
        if button.is_empty() {
            return p.option(icon::UPDATE, &running(), about, 0, |_, _| {});
        }
        self.command(p, icon::UPDATE, &running(), about, button, Action::Update);
    }

    fn watching(&self, p: &mut Pen) {
        if self.settings.hides_games() {
            p.card(|p| {
                let about = "Adds them to History quietly.";
                self.toggle(p, icon::PAUSE, "Notice freezes by itself", about, Action::ToggleAuto);
                p.divider();
                let about = "Pings 1.1.1.1. Not your download speed.";
                self.toggle(p, icon::GLOBE, "Check the ping", about, Action::ToggleNet);
            });
            return self.show_gaming(p);
        }
        p.card(|p| {
            let about = "Adds them to History quietly.";
            self.toggle(p, icon::PAUSE, "Notice freezes by itself", about, Action::ToggleAuto);
            p.divider();
            let about = "Times the game, changes nothing in it.";
            self.toggle(p, icon::STOPWATCH, "Notice short stutters", about, Action::ToggleStutter);
            p.divider();
            let least = self.settings.stutter_ms;
            let items = [
                ("100", Action::StutterMs(100), least == 100),
                ("150", Action::StutterMs(150), least == 150),
                ("250", Action::StutterMs(250), least == 250),
            ];
            let about = "In milliseconds.";
            self.choice(p, icon::SLIDERS, "Shortest stutter", about, &items);
        });
        p.space(12);
        p.card(|p| {
            let about = "How long you played and how it went.";
            self.toggle(p, icon::GAME, "Remember games", about, Action::ToggleGames);
            p.divider();
            let about = "Pings 1.1.1.1. Not your download speed.";
            self.toggle(p, icon::GLOBE, "Check the ping", about, Action::ToggleNet);
        });
    }

    fn notices(&self, p: &mut Pen) {
        p.card(|p| {
            let about = if self.settings.auto {
                "A small notice once you left the game."
            } else {
                "Works only with \"Notice freezes by itself\"."
            };
            self.toggle(p, icon::BELL, "Tell me after a freeze", about, Action::ToggleNotify);
            p.divider();
            let about = "Busy for a minute, and no game is open.";
            self.toggle(p, icon::HEALTH, "Tell me when the PC is slow", about, Action::ToggleWarnSlow);
            p.divider();
            let about = "Before it makes the PC slow.";
            self.toggle(p, Part::Memory.icon(), "Warn when memory is full", about, Action::ToggleWarnMemory);
            p.divider();
            if !self.settings.hides_games() {
                let about = "When it slows down. NVIDIA only.";
                self.toggle(p, Part::Heat.icon(), "Warn about a hot graphics card", about, Action::ToggleWarnHeat);
                p.divider();
                let about = "Time played, heat, freezes and stutters.";
                self.toggle(p, icon::GAME, "Sum up after a game", about, Action::ToggleSumUp);
                p.divider();
            }
            self.toggle(p, icon::SOUND, "Sound", "Notices make a sound.", Action::ToggleSound);
        });
    }

    fn permissions(&self, p: &mut Pen) {
        p.card(|p| {
            let about = "Only when you click Close, and it asks first.";
            self.toggle(p, icon::CLOSE, "Close programs", about, Action::ToggleMayClose);
            p.divider();
            let about = "Only those you switch. You can turn them on again.";
            self.toggle(p, icon::POWER, "Change startup programs", about, Action::ToggleMayStartup);
        });
        p.space(12);
        let text = "Off until you allow it. WhyLag? works without them too, and never needs administrator rights.";
        p.text(text, 12, false, p.theme.soft);
    }

    fn data(&self, p: &mut Pen) {
        p.card(|p| {
            let days = self.settings.keep_days;
            let items = [
                ("30 days", Action::Keep(30), days == 30),
                ("90 days", Action::Keep(90), days == 90),
                ("All", Action::Keep(0), days == 0),
            ];
            self.choice(p, icon::CLOCK, "Keep history", "Older ones are deleted.", &items);
            p.divider();
            let about = "Freezes, reports, games and settings.";
            self.command(p, icon::FOLDER, "Your files", about, "Open", Action::Folder);
            self.sending(p);
            p.divider();
            let about = "A file on your desktop, only on this PC.";
            self.command(p, icon::EXPORT, "Save the report", about, "Save", Action::Export);
            p.divider();
            let about = "Freezes, reports and games.";
            self.command(p, icon::DELETE, "Clear history", about, "Clear", Action::ClearHistory);
        });
        p.space(12);
        let text = match self.sending {
            Sending::Impossible => "Everything stays on this PC.",
            _ => "Everything stays on this PC until you send it.",
        };
        p.text(text, 12, false, p.theme.soft);
    }

    fn sending(&self, p: &mut Pen) {
        const NAME: &str = "Send to the developer";
        let sent;
        let (about, button) = match &self.sending {
            Sending::Impossible => return,
            Sending::Ready => ("A report over the internet, to improve WhyLag?.", "Send"),
            Sending::Now => ("Sending...", ""),
            Sending::Sent(code) => {
                sent = format!("Sent, thank you! Its number is {code}.");
                (sent.as_str(), "")
            }
            Sending::Failed(why) => (*why, "Try again"),
        };
        p.divider();
        if button.is_empty() {
            return p.option(icon::SEND, NAME, about, 0, |_, _| {});
        }
        self.command(p, icon::SEND, NAME, about, button, Action::Send);
    }
}

/// The program and its version.
fn running() -> String {
    format!("WhyLag? {}", version())
}

fn first_sort(settings: &Settings) -> Part {
    if settings.mode == 1 { Part::Graphics } else { Part::Cpu }
}

fn to_look_at(count: usize) -> String {
    match count {
        0 => "All good".into(),
        1 => "1 thing to look at".into(),
        n => format!("{n} things to look at"),
    }
}

/// The program or thing a report is about.
fn named(report: &Report) -> Option<&str> {
    match &report.verdict {
        Verdict::Culprit(name, _)
        | Verdict::Froze(name)
        | Verdict::Stuttered(name)
        | Verdict::Crashed(name) => Some(name),
        Verdict::Nothing | Verdict::NotSure => None,
    }
}

/// A sentence of a report with the real names of programs.
fn tidy(report: &Report, line: &str) -> String {
    let own: Vec<&str> = named(report).into_iter().chain(report.frozen.as_deref()).collect();
    apps::tidy(line, &own)
}

/// A part of the PC and how high it went, in percent.
type Jump = (&'static str, f64);
type Value = fn(&Sample) -> f64;

/// What rose the most above its usual level. None when all of it was calm.
fn jump(samples: &[Sample]) -> Option<Jump> {
    /// Less is always there.
    const LEAST: f64 = 5.0;
    let parts: [(&str, Value); 4] = [
        ("CPU", |s| s.cpu),
        ("Memory", Sample::mem_percent),
        ("Graphics", Sample::gpu_percent),
        ("Disk", Sample::disk_percent),
    ];
    let rise = |(name, value): (&'static str, Value)| {
        let mut values: Vec<f64> = samples.iter().map(value).collect();
        values.sort_by(f64::total_cmp);
        let (most, usual) = (*values.last()?, values[values.len() / 2]);
        Some((most - usual, (name, most)))
    };
    let highest = parts.into_iter().filter_map(rise).max_by(|a, b| a.0.total_cmp(&b.0))?;
    (highest.0 >= LEAST).then_some(highest.1)
}

fn jumped(jump: Option<Jump>) -> String {
    match jump {
        Some((part, most)) => format!("Biggest jump: {part} up to {most:.0}%"),
        None => "Nothing stood out in the readings".into(),
    }
}

fn color_of(cause: Cause, theme: &Theme) -> COLORREF {
    if matches!(cause, Cause::Crash | Cause::Shutdown | Cause::Hardware) {
        return theme.hot;
    }
    Part::behind(cause).map_or(theme.bar, |part| theme.parts[part as usize])
}

/// How the PC is doing: a color, a title, and what to say about it.
fn condition(
    samples: &[Sample],
    theme: &Theme,
) -> (COLORREF, &'static str, Option<&'static str>) {
    /// Shorter peaks are normal, so look at the average of a few seconds.
    const LAST: usize = 5;
    let Some(now) = samples.last() else {
        return (theme.bar, "Starting", None);
    };
    if now.hung.is_some() {
        return (theme.hot, "Something is frozen", None);
    }
    let last = &samples[samples.len().saturating_sub(LAST)..];
    let busy = |value: fn(&Sample) -> f64| {
        last.len() == LAST && last.iter().map(value).sum::<f64>() / LAST as f64 >= HOT
    };
    if busy(Sample::mem_percent) {
        let about = "Close programs you do not need to free some.";
        (theme.hot, "Memory is almost full", Some(about))
    } else if busy(|s| s.cpu) {
        (theme.hot, "The CPU is very busy", None)
    } else if busy(Sample::disk_percent) {
        (theme.hot, "The disk is very busy", None)
    } else if !frozen_times(samples).is_empty() {
        (theme.warn, "Something just froze", None)
    } else if busy(Sample::gpu_percent) {
        let about = "The graphics card is fully used, which is normal in games.";
        (theme.good, "All smooth", Some(about))
    } else {
        (theme.good, "All smooth", None)
    }
}

/// How much of one thing a program uses.
fn used(program: &Program, part: Part) -> f64 {
    match part {
        Part::Memory => program.ram,
        Part::Graphics => program.gpu,
        Part::Disk => program.io,
        _ => program.cpu,
    }
}

fn used_text(program: &Program, part: Part) -> String {
    const GB: f64 = (1u64 << 30) as f64;
    const MB: f64 = (1u64 << 20) as f64;
    match (part, used(program, part)) {
        (Part::Memory, v) if v >= GB => format!("{:.1} GB", v / GB),
        (Part::Memory, v) if v >= MB => format!("{:.0} MB", v / MB),
        (Part::Disk, v) if v >= 1e5 => format!("{:.1} MB/s", v / 1e6),
        (Part::Cpu | Part::Graphics, v) if v >= 0.5 => format!("{v:.0}%"),
        _ => "-".into(),
    }
}

/// Chart height for the ping: 300 ms or no answer fills it.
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
    part: Part,
    /// Chart height, 0-100.
    value: fn(&Sample) -> f64,
    show: fn(&Sample) -> String,
}

impl Row {
    fn percent(name: &'static str, value: fn(&Sample) -> f64) -> Self {
        let (part, show): (_, fn(&Sample) -> String) = match name {
            "CPU" => (Part::Cpu, |s| format!("{:.0}%", s.cpu)),
            "Memory" => (Part::Memory, |s| format!("{:.0}%", s.mem_percent())),
            "Graphics" => (Part::Graphics, |s| format!("{:.0}%", s.gpu_percent())),
            _ => (Part::Disk, |s| format!("{:.0}%", s.disk_percent())),
        };
        Self {
            name,
            part,
            value,
            show,
        }
    }

    /// Whether a value is a warning. Games use the whole graphics card, so that
    /// is none.
    fn hot(&self, value: f64) -> bool {
        value >= HOT && self.part != Part::Graphics
    }

    /// Heat and ping hardly move, so they need less room.
    fn calm(&self) -> bool {
        matches!(self.part, Part::Heat | Part::Internet)
    }

    /// Whether it was too high for some seconds, so it deserves more room.
    fn trouble(&self, samples: &[Sample], span: i32) -> bool {
        const LEAST: f64 = 5.0;
        let from = samples.last().map_or(0.0, |s| s.t) - span as f64;
        let slowed = |s: &Sample| {
            self.part == Part::Heat && s.gpu.and_then(|g| g.heat).is_some_and(|h| h.slowed)
        };
        let bad = |s: &&Sample| s.t > from && (self.hot((self.value)(s)) || slowed(s));
        samples.iter().filter(bad).map(|s| s.dt).sum::<f64>() >= LEAST
    }

    fn highest<'a>(&self, samples: &'a [Sample]) -> Option<&'a Sample> {
        samples
            .iter()
            .max_by(|a, b| (self.value)(a).total_cmp(&(self.value)(b)))
    }

    fn peak(&self, samples: &[Sample]) -> String {
        match self.highest(samples) {
            Some(s) if s.net.is_some_and(|n| n.ms.is_none()) && self.part == Part::Internet => {
                "dropped".into()
            }
            Some(s) => (self.show)(s),
            None => String::new(),
        }
    }

    /// The highest reading, as written in a copied report.
    fn report(&self, samples: &[Sample]) -> String {
        match self.peak(samples) {
            text if text.is_empty() || text == "dropped" => text,
            text => format!("peak {text}"),
        }
    }
}

/// Where the charts are in the window.
#[derive(Default)]
struct Charts {
    places: Vec<RECT>,
    /// Seconds in each of them.
    span: i32,
}

impl Charts {
    /// How many seconds before the end this point is.
    fn age_at(&self, at: POINT) -> Option<i32> {
        let inside =
            |r: &&RECT| (r.left..r.right).contains(&at.x) && (r.top..r.bottom).contains(&at.y);
        let r = self.places.iter().find(inside)?;
        Some(self.span - 1 - (at.x - r.left) * self.span / (r.right - r.left))
    }
}

/// The seconds of a chart of this length that lie between two times.
fn seconds(span: i32, samples: &[Sample], from: f64, to: f64) -> std::ops::Range<i32> {
    let now = samples.last().map_or(0.0, |s| s.t);
    let end = (span - (now - to).round() as i32).min(span);
    (end - ((to - from).round() as i32).max(1)).max(0)..end
}

/// The height of a chart at a point between two seconds. The line is smooth,
/// but it goes through every reading and never above or below its neighbors.
fn between(values: &[f64], at: f64) -> f64 {
    let at = at.clamp(0.0, (values.len() - 1) as f64);
    let i = at as usize;
    let part = at - i as f64;
    let value = |i: usize| values[i.min(values.len() - 1)];
    let (a, b, c, d) = (value(i.saturating_sub(1)), value(i), value(i + 1), value(i + 2));
    let curve = b
        + 0.5
            * part
            * (c - a
                + part * (2.0 * a - 5.0 * b + 4.0 * c - d + part * (3.0 * (b - c) + d - a)));
    curve.clamp(b.min(c), b.max(c))
}

/// The reading from this many seconds before the last one.
fn reading(samples: &[Sample], age: i32) -> Option<&Sample> {
    const ALL: i32 = HISTORY_SECS as i32 + 1;
    samples
        .iter()
        .rfind(|s| seconds(ALL, samples, s.t - s.dt, s.t).contains(&(ALL - 1 - age)))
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

/// Only the time of day.
fn clock(unix: u64) -> String {
    let t = local(unix).1;
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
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
    /// The column being filled, in pixels.
    left: i32,
    wide: i32,
    /// Seconds in each chart.
    span: i32,
    fonts: Vec<(i32, Face, HFONT)>,
    original: Option<HGDIOBJ>,
    buttons: Vec<(RECT, Action)>,
    charts: Charts,
    cursor: Option<i32>,
    /// The width of the window when everything goes from right to left, or 0.
    /// The layout counts from the left, and only drawing turns it around.
    mirror: i32,
    /// Every text that was drawn.
    #[cfg(test)]
    texts: Vec<String>,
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
            left: 0,
            wide: (WIDTH * dpi as i32 + 48) / 96,
            span: REPORT_SECS as i32,
            fonts: Vec::new(),
            original: None,
            buttons: Vec::new(),
            charts: Charts::default(),
            cursor: None,
            mirror: 0,
            #[cfg(test)]
            texts: Vec::new(),
        }
    }

    /// Where a box really is in the window.
    fn place(&self, r: RECT) -> RECT {
        if self.mirror == 0 {
            return r;
        }
        RECT { left: self.mirror - r.right, right: self.mirror - r.left, ..r }
    }

    /// How to draw a text at this side: from right to left when it is Arabic.
    fn side(&self, text: &str, align: DRAW_TEXT_FORMAT) -> DRAW_TEXT_FORMAT {
        let align = match align {
            DT_LEFT if self.mirror > 0 => DT_RIGHT,
            DT_RIGHT if self.mirror > 0 => DT_LEFT,
            align => align,
        };
        if lang::has_arabic(text) { align | DT_RTLREADING } else { align }
    }

    fn button_pushed(&mut self, r: RECT, action: Action) {
        let r = self.place(r);
        self.buttons.push((r, action));
    }

    fn px(&self, v: i32) -> i32 {
        (v * self.dpi + 48) / 96
    }

    fn column(&mut self, left: i32, wide: i32) {
        (self.left, self.wide) = (left, wide);
    }

    /// A distance from the left side of the column.
    fn at(&self, v: i32) -> i32 {
        self.left + self.px(v)
    }

    /// A distance from the right side of the column.
    fn end(&self, v: i32) -> i32 {
        self.left + self.wide - self.px(v)
    }

    fn app_icon(&mut self, size: i32) {
        let size = self.px(size);
        if self.draw {
            unsafe {
                if let Ok(module) = GetModuleHandleW(None) {
                    let id = PCWSTR(1 as _);
                    let icon = LoadImageW(Some(module.into()), id, IMAGE_ICON, size, size, LR_SHARED);
                    if let Ok(icon) = icon {
                        let left = self.at(PAD);
                        let r = RECT { left, right: left + size, ..Default::default() };
                        let (x, y, icon) = (self.place(r).left, self.y, HICON(icon.0));
                        let _ = DrawIconEx(self.dc, x, y, icon, size, size, 0, None, DI_NORMAL);
                    }
                }
            }
        }
        self.y += size;
    }

    fn space(&mut self, v: i32) {
        self.y += self.px(v);
    }

    fn fill(&self, r: RECT, color: COLORREF) {
        if self.draw {
            unsafe {
                SetDCBrushColor(self.dc, color);
                FillRect(self.dc, &self.place(r), HBRUSH(GetStockObject(DC_BRUSH).0));
            }
        }
    }

    /// A filled box with smooth round corners.
    fn round(&mut self, r: RECT, radius: i32, color: COLORREF) {
        self.shape(r, self.px(radius) as f32, None, color);
    }

    /// The back of a card, with a thin line around it.
    fn panel(&mut self, r: RECT) {
        self.round(r, 16, self.theme.card);
        let width = self.px(1).max(1) as f32;
        self.shape(r, self.px(16) as f32, Some(width), self.theme.line);
    }

    /// A color to choose, with a ring around the chosen one.
    fn swatch(&mut self, r: RECT, color: COLORREF, chosen: bool, action: Action, (hover, focus): (bool, bool)) {
        let inset = self.px(if chosen || hover { 5 } else { 4 });
        self.dot(r.left + inset, r.top + inset, r.right - r.left - inset * 2, color);
        if chosen {
            self.shape(r, self.px(14) as f32, Some(self.px(2) as f32), color);
        }
        if focus {
            self.outline(r, 14);
        }
        self.button_pushed(r, action);
    }

    /// GDI has no smooth edges, so this blends the edge pixels itself. With
    /// `border` it draws only a line of that width along the inside.
    fn shape(&mut self, r: RECT, radius: f32, border: Option<f32>, color: COLORREF) {
        if self.pixels.is_empty() {
            return;
        }
        let r = self.place(r);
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
                left: self.at(EDGE),
                top,
                right: self.end(EDGE),
                bottom: self.y,
            };
            self.panel(r);
            self.y = top;
        }
        content(self);
    }

    /// A thin line between two rows of a card.
    fn divider(&mut self) {
        let r = RECT {
            left: self.at(EDGE + INSIDE + 34),
            top: self.y,
            right: self.end(EDGE),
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
        let (left, right) = (self.at(PAD), self.end(PAD));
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
        #[cfg(test)]
        self.texts.push(text.into());
        let text = tr(text);
        let mut units: Vec<u16> = text.encode_utf16().collect();
        let mut r = RECT {
            left,
            top: self.y,
            right,
            bottom: self.y,
        };
        // Program names can be long and have no spaces, so allow breaks inside.
        let format = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL | self.side(&text, DT_LEFT);
        unsafe {
            DrawTextW(self.dc, &mut units, &mut r, format | DT_CALCRECT);
            r.right = right;
            if self.draw {
                DrawTextW(self.dc, &mut units, &mut self.place(r), format);
            }
        }
        self.y = r.bottom;
    }

    /// Text in one line inside a box.
    fn label(
        &mut self,
        text: &str,
        r: RECT,
        size: i32,
        bold: bool,
        color: COLORREF,
        align: DRAW_TEXT_FORMAT,
    ) {
        if self.draw && !text.is_empty() {
            self.font(size, bold, color);
            #[cfg(test)]
            self.texts.push(text.into());
            let text = tr(text);
            let mut units: Vec<u16> = text.encode_utf16().collect();
            let format = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
            let format = format | self.side(&text, align);
            unsafe { DrawTextW(self.dc, &mut units, &mut self.place(r), format) };
        }
    }

    /// An icon at the left of a box.
    fn symbol(&mut self, icon: &str, r: RECT, size: i32, color: COLORREF) {
        self.symbol_at(icon, r, size, color, DT_LEFT);
    }

    fn symbol_at(
        &mut self,
        icon: &str,
        r: RECT,
        size: i32,
        color: COLORREF,
        align: DRAW_TEXT_FORMAT,
    ) {
        if self.draw {
            self.face(size, Face::Icons, color);
            let mut units: Vec<u16> = icon.encode_utf16().collect();
            let format = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | self.side(icon, align);
            unsafe { DrawTextW(self.dc, &mut units, &mut self.place(r), format) };
        }
    }

    /// The icon of a program in a square. Until it is loaded, or for something
    /// that is no program, a symbol for the part of the PC or the kind of thing.
    fn program_icon(&mut self, name: &str, part: Option<Part>, r: RECT) {
        if !self.draw {
            return;
        }
        let size = r.right - r.left;
        if let Some(icon) = apps::icon(name, size) {
            let r = self.place(r);
            let _ = unsafe { DrawIconEx(self.dc, r.left, r.top, icon, size, size, 0, None, DI_NORMAL) };
            return;
        }
        let program = name.to_ascii_lowercase().ends_with(".exe");
        let (symbol, color) = match part {
            _ if program => (icon::PROGRAM, self.theme.soft),
            _ if name.starts_with("Windows") => (icon::GEAR, self.theme.soft),
            Some(part) => (part.icon(), self.theme.parts[part as usize]),
            None => (icon::UNKNOWN, self.theme.soft),
        };
        // Font sizes are not in pixels of this screen, but scaled ones.
        let points = size * 96 / self.dpi * 7 / 8;
        self.symbol_at(symbol, r, points, color, DT_CENTER);
    }

    fn width(&mut self, text: &str, size: i32, bold: bool) -> i32 {
        if text.is_empty() {
            return 0; // Windows would read past the end of an empty text
        }
        self.font(size, bold, self.theme.text);
        let mut units: Vec<u16> = tr(text).encode_utf16().collect();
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
        size: i32,
        name: &str,
        action: Action,
        open: bool,
        (hover, focus): (bool, bool),
    ) {
        if open {
            self.round(r, 9, self.theme.raised);
        }
        let color = if open || hover {
            self.theme.text
        } else {
            self.theme.soft
        };
        self.label(name, r, size, true, color, DT_CENTER);
        if focus {
            self.outline(r, 9);
        }
        self.button_pushed(r, action);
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
        self.shape(knob, size as f32 / 2.0, None, mix(self.theme.knob, self.theme.back, at));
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
        self.button_pushed(around, action);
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
            (self.theme.line, self.theme.text)
        };
        if hover {
            back = mix(back, self.theme.text, 0.12);
        }
        let mut left = r.left;
        // Keys are read from left to right in every language.
        let mut keys = keys.to_vec();
        if self.mirror > 0 {
            keys.reverse();
        }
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
        self.button_pushed(around, action);
    }

    /// Returns where it ends.
    fn button(&mut self, text: &str, action: Action, state: (bool, bool)) -> i32 {
        self.button_at(self.at(PAD), text, action, state)
    }

    fn button_at(&mut self, left: i32, text: &str, action: Action, state: (bool, bool)) -> i32 {
        self.any_button(left, text, action, state, false)
    }

    /// The button most people want, in the color of the theme.
    fn main_button(&mut self, left: i32, text: &str, action: Action, state: (bool, bool)) -> i32 {
        self.any_button(left, text, action, state, true)
    }

    fn any_button(&mut self, left: i32, text: &str, action: Action, state: (bool, bool), main: bool) -> i32 {
        let right = left + self.width(text, 13, true) + self.px(28);
        let r = RECT {
            left,
            top: self.y,
            right,
            bottom: self.y + self.px(30),
        };
        let (hover, focus) = state;
        let (mut back, color) = match main {
            true => (self.theme.accent, self.theme.back),
            false => (self.theme.line, self.theme.text),
        };
        if hover {
            back = mix(back, self.theme.text, 0.12);
        }
        self.round(r, 10, back);
        self.label(text, r, 13, true, color, DT_CENTER);
        if focus {
            self.outline(r, 8);
        }
        self.button_pushed(r, action);
        self.y = r.bottom;
        r.right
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
        self.option_in(icon, self.theme.accent, name, about, width, control);
    }

    fn option_in(
        &mut self,
        icon: &str,
        color: COLORREF,
        name: &str,
        about: &str,
        width: i32,
        control: impl Fn(&mut Self, RECT),
    ) {
        self.space(11);
        let top = self.y;
        let left = self.at(EDGE + INSIDE);
        let right = self.end(EDGE + INSIDE);
        let (from, to) = (left + self.px(34), right - width - self.px(14));
        self.text_in(from, to, name, 15, true, self.theme.text);
        self.text_in(from, to, about, 13, false, self.theme.soft);
        let bottom = self.y;
        let r = RECT {
            left,
            top,
            right: from,
            bottom,
        };
        self.symbol(icon, r, 18, color);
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

    /// A dot in the color of the state, and its title.
    fn status(&mut self, color: COLORREF, title: &str) {
        let (left, top) = (self.at(PAD), self.y);
        self.text_in(left + self.px(24), self.end(PAD), title, 26, true, self.theme.text);
        let size = self.px(12);
        let top = top + (self.y - top - size) / 2 + self.px(1);
        self.dot(left, top, size, color);
    }

    fn dot(&mut self, left: i32, top: i32, size: i32, color: COLORREF) {
        let r = RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        };
        self.shape(r, size as f32 / 2.0, None, color);
    }

    /// One past freeze. With a report, a click opens it. The icon belongs to a
    /// program or else to a part, and carries a dot in the color of the cause.
    #[allow(clippy::too_many_arguments)]
    fn entry(
        &mut self,
        color: COLORREF,
        (program, part): (&str, Option<Part>),
        name: &str,
        cause: &str,
        when: &str,
        open: Option<(Action, (bool, bool))>,
        shown: bool,
    ) {
        let (left, right) = (self.at(PAD), self.end(PAD));
        let middle = right - self.px(110);
        let (top, half) = (self.y, self.px(20));
        let mut back = self.theme.card;
        if let Some((action, (hover, focus))) = open {
            let m = self.px(6);
            let r = RECT {
                left: left - m,
                top: top - self.px(4),
                right: right + m,
                bottom: top + half * 2 + self.px(3),
            };
            if hover || shown {
                back = if shown { mix(self.theme.line, self.theme.accent, 0.2) } else { self.theme.line };
                self.round(r, 8, back);
            }
            if focus {
                self.outline(r, 8);
            }
            self.button_pushed(r, action);
        }
        let size = self.px(26);
        let icon = RECT {
            left,
            top: top + half - self.px(1) - size / 2,
            right: left + size,
            bottom: top + half - self.px(1) - size / 2 + size,
        };
        self.program_icon(program, part, icon);
        let (dot, ring) = (self.px(9), self.px(2));
        let (x, y) = (icon.right - dot + ring, icon.bottom - dot + ring);
        self.dot(x - ring, y - ring, dot + ring * 2, back);
        self.dot(x, y, dot, color);
        let left = icon.right + self.px(12);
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

    /// One line under the charts, or the time under the mouse.
    fn under_charts(&mut self, text: &str, samples: &[Sample], end: u64) {
        let r = RECT {
            left: self.at(PAD),
            top: self.y,
            right: self.end(PAD),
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

    /// How high each pair of charts can be, in pixels, to fill this room
    /// together. Calm ones get less of it, and those with trouble more.
    fn tile_heights(
        &self,
        room: i32,
        rows: &[Row],
        samples: &[Sample],
        least: i32,
        most: i32,
    ) -> Vec<i32> {
        let shares: Vec<(f32, bool)> = rows
            .chunks(2)
            .map(|pair| match pair.iter().any(|r| r.trouble(samples, self.span)) {
                true => (1.4, false),
                false if pair.iter().all(Row::calm) => (0.55, true),
                false => (1.0, false),
            })
            .collect();
        let all: f32 = shares.iter().map(|s| s.0).sum();
        let room = room - self.px(8) * (shares.len() as i32 - 1);
        let height = |(share, calm): (f32, bool)| {
            let least = if calm { least - 14 } else { least };
            ((room as f32 * share / all) as i32).clamp(self.px(least), self.px(most))
        };
        shares.into_iter().map(height).collect()
    }

    /// The same for the small window, which grows with its content.
    fn small_heights(&self, rows: &[Row], samples: &[Sample], usual: i32) -> Vec<i32> {
        rows.chunks(2)
            .map(|pair| match pair.iter().any(|r| r.trouble(samples, self.span)) {
                true => self.px(usual + 24),
                false if pair.iter().all(Row::calm) => self.px(usual - 14),
                false => self.px(usual),
            })
            .collect()
    }

    /// All charts, two next to each other. `note` is the line under a chart.
    fn tiles(
        &mut self,
        rows: &[Row],
        samples: &[Sample],
        peak: bool,
        heights: &[i32],
        note: impl Fn(&Row) -> Option<(String, String)>,
    ) {
        let (left, right, gap) = (self.at(EDGE), self.end(EDGE), self.px(8));
        let half = (right - left - gap) / 2;
        for (i, (pair, &height)) in rows.chunks(2).zip(heights).enumerate() {
            if i > 0 {
                self.y += gap;
            }
            let notes: Vec<_> = pair.iter().map(&note).collect();
            for (i, (row, note)) in pair.iter().zip(notes).enumerate() {
                let start = left + (half + gap) * i as i32;
                let r = RECT {
                    left: start,
                    top: self.y,
                    // One without a neighbor takes the whole width.
                    right: if pair.len() == 1 { right } else { start + half },
                    bottom: self.y + height,
                };
                self.tile(r, row, samples, peak, note);
            }
            self.y += height;
        }
    }

    /// One chart: icon, name, a large number, and the last minute. The number is
    /// the last or highest reading, or the one under the mouse.
    fn tile(
        &mut self,
        r: RECT,
        row: &Row,
        samples: &[Sample],
        peak: bool,
        note: Option<(String, String)>,
    ) {
        if !self.draw {
            return;
        }
        self.panel(r);
        let color = self.theme.parts[row.part as usize];
        let m = self.px(12);
        let (left, right) = (r.left + m, r.right - m);
        let head = RECT {
            left,
            top: r.top + self.px(8),
            right,
            bottom: r.top + self.px(34),
        };
        self.symbol(row.part.icon(), head, 16, color);
        let name = RECT {
            left: left + self.px(24),
            ..head
        };
        let title = if peak {
            format!("{} peak", row.name)
        } else {
            row.name.into()
        };
        self.label(&title, name, 13, false, self.theme.text, DT_LEFT);

        let picked = self.cursor.and_then(|c| reading(samples, c));
        let shown = match (picked, peak) {
            (Some(s), _) => Some(s),
            (None, true) => row.highest(samples),
            (None, false) => samples.last(),
        };
        let text = match picked {
            None if peak => row.peak(samples),
            _ => shown.map_or(String::new(), row.show),
        };
        let hot = shown.is_some_and(|s| row.hot((row.value)(s)));
        let ink = if hot { self.theme.hot } else { self.theme.text };
        // Words such as "no answer" need more room than numbers.
        let size = if text.starts_with(|c: char| c.is_ascii_digit()) {
            19
        } else {
            14
        };
        self.label(&text, head, size, true, ink, DT_RIGHT);

        let chart = RECT {
            left,
            top: head.bottom + self.px(4),
            right,
            bottom: r.bottom - self.px(if note.is_some() { 28 } else { 10 }),
        };
        // Time runs to the right in every language.
        let place = self.place(chart);
        let mirror = std::mem::take(&mut self.mirror);
        self.chart(place, row, samples, color);
        self.mirror = mirror;
        if let Some((name, value)) = note {
            let r = RECT {
                left,
                top: chart.bottom + self.px(5),
                right,
                bottom: chart.bottom + self.px(23),
            };
            let width = self.width(&value, 12, false);
            self.label(&value, r, 12, false, self.theme.soft, DT_RIGHT);
            let r = RECT {
                right: right - width - self.px(8),
                ..r
            };
            self.label(&name, r, 12, false, self.theme.soft, DT_LEFT);
        }
        self.charts.places.push(place);
        self.charts.span = self.span;
    }

    /// The last minute as a line with a soft fill below it.
    fn chart(&mut self, r: RECT, row: &Row, samples: &[Sample], color: COLORREF) {
        let width = r.right - r.left;
        let span = self.span;
        let x_of = |second: i32| r.left + second * width / span;
        let hitches = samples.iter().filter(|s| s.hitches.count > 0);
        let hitches = hitches.map(|s| (s.t - s.dt, s.t));
        for (from, to) in frozen_times(samples).into_iter().chain(hitches) {
            let range = seconds(span, samples, from, to);
            if !range.is_empty() {
                let left = x_of(range.start);
                let mark = RECT {
                    left,
                    // Short ones have to stay visible among ten minutes.
                    right: x_of(range.end).max(left + self.px(2)).min(r.right),
                    ..r
                };
                self.fill(mark, self.theme.mark);
            }
        }
        let base = RECT {
            top: r.bottom - 1,
            ..r
        };
        self.fill(base, self.theme.line);

        // A stalled reading covers several seconds, so it fills all of them.
        let mut values = vec![None; span as usize];
        for s in samples {
            for second in seconds(span, samples, s.t - s.dt, s.t) {
                values[second as usize] = Some((row.value)(s).clamp(0.0, 100.0));
            }
        }
        let Some(first) = values.iter().position(Option::is_some) else {
            return;
        };
        let mut before = 0.0;
        let values: Vec<f64> = values[first..]
            .iter()
            .map(|v| {
                before = v.unwrap_or(before);
                before
            })
            .collect();
        let second_at = |x: f64| x / width as f64 * span as f64 - 0.5 - first as f64;
        let value_at = |x: f64| {
            if span <= width {
                return between(&values, second_at(x));
            }
            // Several seconds share a pixel. Show the highest, so no peak is lost.
            let end = values.len() - 1;
            let from = (second_at(x - 0.5).max(0.0) as usize).min(end);
            let to = (second_at(x + 0.5).max(0.0) as usize).clamp(from, end);
            values[from..=to].iter().copied().fold(0.0, f64::max)
        };
        let thick = self.dpi as f64 / 96.0 * 0.8;
        let room = (r.bottom - r.top) as f64 - thick * 2.0 - 1.0;
        let y_of = |value: f64| r.bottom as f64 - 1.0 - thick - value / 100.0 * room;

        let _ = unsafe { GdiFlush() }; // GDI must be done before touching the pixels
        // On a very small screen, charts can reach below the window.
        let rows = self.pixels.len() as i32 / self.stride;
        for x in x_of(first as i32)..r.right.min(self.stride) {
            let at = (x - r.left) as f64;
            let value = value_at(at + 0.5);
            let y = y_of(value);
            let slope = y_of(value_at(at + 1.0)) - y_of(value_at(at));
            let steep = slope.hypot(1.0);
            let color = if row.hot(value) { self.theme.hot } else { color };
            let color = rgb(color.0); // bitmaps keep red and blue the other way around
            for line_y in r.top..r.bottom.min(rows) {
                let pixel = &mut self.pixels[(line_y * self.stride + x) as usize];
                let below = line_y as f64 + 0.5 - y;
                let line = (thick + 0.5 - below.abs() / steep).clamp(0.0, 1.0);
                let fill = (below + 0.5).clamp(0.0, 1.0) * 0.16;
                *pixel = mix(COLORREF(*pixel), color, line.max(fill) as f32).0;
            }
        }

        let picked = self.cursor.filter(|c| *c < span && reading(samples, *c).is_some());
        if let Some(second) = picked.map(|age| span - 1 - age) {
            let x = (second as f64 + 0.5) * width as f64 / span as f64;
            let y = y_of(value_at(x)).round() as i32;
            let x = r.left + x as i32;
            let line = RECT {
                left: x,
                right: x + self.px(1).max(1),
                ..r
            };
            self.fill(line, self.theme.soft);
            let size = self.px(7);
            self.dot(x - size / 2, y - size / 2, size, self.theme.text);
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use whylag::{
        analyze::sudden_shutdown,
        health::{Item, Switch},
        heat::Heat,
        model::NetUse,
        update,
    };

    /// Ten minutes with something of everything.
    fn samples() -> Vec<Sample> {
        let minute = example::minute();
        (0..600)
            .map(|i| {
                let mut s = minute[i % 60].clone();
                s.t = 1000.0 + i as f64;
                s.net = Some(NetUse { ms: Some(70.0 + (i % 7) as f64), router_ok: Some(true) });
                if let Some(g) = &mut s.gpu {
                    g.heat = Some(Heat { degrees: 61.0, slowed: false });
                }
                if i < 540 {
                    (s.hung, s.cpu) = (None, 20.0 + (i % 13) as f64);
                }
                let program = |name: &str, cpu, ram| Program {
                    name: name.into(),
                    cpu,
                    ram,
                    gpu: cpu / 2.0,
                    io: cpu * 1e6,
                };
                s.programs = vec![
                    program("chrome.exe", 12.0, 2.1e9),
                    program("Windows Defender", 3.0, 3e8),
                    program("my-game.exe", 40.0, 5e9),
                ];
                s
            })
            .collect()
    }

    fn view(mode: u32, dpi: u32, full: Option<(i32, i32)>) -> View {
        let settings = Settings { mode, net: true, theme: 2, language: 2, ..Default::default() };
        let mut v = View::new(settings, true);
        v.set_full(full, dpi);
        let now = log::now();
        let entry = |ago: u64, name: &str, cause, auto| Entry { time: now - ago, name: name.into(), cause, auto };
        v.entries = vec![
            entry(900_000, "my-game.exe", Cause::Crash, true),
            entry(500_000, "", Cause::Shutdown, true),
            entry(200_000, "", Cause::Memory, false),
            entry(90_000, "my-game.exe", Cause::Stutter, true),
            entry(20_900, "chrome.exe", Cause::Unknown, true),
            entry(20_500, "chrome.exe", Cause::Cpu, true),
            entry(20_000, "chrome.exe", Cause::Unknown, true),
            entry(9000, "my-game.exe", Cause::Unknown, true),
            entry(5000, "", Cause::Unknown, false),
            entry(60, "video-export.exe", Cause::Cpu, true),
        ];
        v.saved = v.entries.iter().map(|e| e.time).collect();
        v.jumps = [(now - 9000, Some(("CPU", 64.0))), (now - 5000, Some(("Disk", 31.0)))].into();
        let game = |time, freezes, stutters| Session {
            time,
            name: "my-game.exe".into(),
            secs: 7500.0,
            hottest: 71.0,
            freezes,
            stutters,
        };
        v.games = vec![game(now - 9000, 0, 0), game(now - 500, 2, 1)];
        let day = (now / 86_400) as u32;
        v.days = (0..20)
            .map(|i| Day {
                day: day - i,
                watched: 9000.0,
                memory: (i % 4) as f64 * 300.0,
                cpu: (i % 5) as f64 * 90.0,
                disk: 0.0,
            })
            .collect();
        let item = |kind, state, title: &str, about: &str, place| Item {
            kind,
            state,
            title: title.into(),
            about: about.into(),
            place,
        };
        let starter = |name: &str, on, own: bool| Starter {
            name: name.into(),
            file: None,
            on,
            switch: own.then(Switch::default),
        };
        v.checkup = Some(Checkup {
            items: vec![
                item(
                    Kind::Drive,
                    State::Look,
                    "Drive C is almost full",
                    "C: has 8 GB free of 500. Windows gets slow without room.",
                    Some(Place::Storage),
                ),
                item(Kind::Restart, State::Good, "Restarted 3 days ago", "Now and then a restart is good.", None),
                item(Kind::Startup, State::Good, "1 program starts with Windows", "And 3 more for all users, often drivers.", None),
                item(Kind::Upgrade, State::Note, "Is an upgrade worth it?", "It needs 7 days of use to say. So far: 2.", None),
            ],
            starters: vec![
                // As many as fit, in all three groups.
                starter("Steam", true, true),
                starter("Windows Security", true, false),
                starter("Windows Defender", true, false),
                starter("video-export", true, false),
                starter("chrome", false, true),
                starter("my-game", false, true),
                starter("chrome", false, true),
                starter("video-export", false, true),
            ],
        });
        v
    }

    /// Set WHYLAG_PICTURES to a folder to look at the pages.
    fn draw(v: &mut View, dpi: u32, name: &str) {
        v.draw(HDC::default(), dpi, |_, pixels, width, height| {
            assert!(pixels.iter().any(|p| p & 0xFF_FFFF != v_back()), "{name} is empty");
            let Some(folder) = std::env::var_os("WHYLAG_PICTURES") else { return };
            let size = pixels.len() * 4;
            let mut file = b"BM".to_vec();
            for n in [54 + size as u32, 0, 54, 40, width as u32, -height as u32, 1 | 32 << 16, 0, size as u32, 0, 0, 0, 0] {
                file.extend(n.to_le_bytes());
            }
            file.extend(pixels.iter().flat_map(|p| p.to_le_bytes()));
            std::fs::write(std::path::Path::new(&folder).join(format!("{name}.bmp")), file).unwrap();
        });
    }

    fn v_back() -> u32 {
        rgb(DARK[0].back.0).0
    }

    /// Draws every page and returns the texts on them.
    fn pages(language: &str) -> Vec<String> {
        let all = samples();
        let mut texts = Vec::new();
        for (size, dpi, full) in [("small", 96, None), ("large", 120, Some((1900, 1040)))] {
            for mode in [1, 2] {
                let mut v = view(mode, dpi, full);
                let name = |page: &str| format!("{language}-{size}-{mode}-{page}");
                let live = if v.wide { all.clone() } else { last_minute(&all).to_vec() };
                v.samples = live.clone();
                draw(&mut v, dpi, &name("live"));
                v.page = Page::Checkup;
                for look in 0..3 {
                    v.look = look;
                    v.set_slow_for_test(&all);
                    draw(&mut v, dpi, &name(&format!("checkup{look}")));
                }
                v.look = 0;
                let (before, now) = (Load { free: 0.9, cpu: 97.0 }, Load { free: 3.1, cpu: 24.0 });
                let states = [Help::Waiting, Help::Helped(before, now), Help::Hidden, Help::Open, Help::Refused];
                for (i, state) in states.into_iter().enumerate() {
                    v.help = Some(("chrome.exe".into(), state));
                    draw(&mut v, dpi, &name(&format!("help{i}")));
                }
                v.help = None;
                v.page = Page::Settings;
                for palette in if size == "small" && mode == 1 { 0..4 } else { 0..0 } {
                    (v.settings.palette, v.group) = (palette, 0);
                    for dark in [false, true] {
                        v.dark = dark;
                        draw(&mut v, dpi, &name(&format!("palette{palette}-{dark}")));
                    }
                }
                v.settings.palette = 0;
                for group in 0..5 {
                    v.group = group;
                    draw(&mut v, dpi, &name(&format!("settings{group}")));
                }
                let states = [
                    Update::Looking,
                    Update::Latest,
                    Update::Ready(Release { version: "2.0".into(), ..Default::default() }),
                    Update::Loading,
                ];
                let failed = update::FAILURES.map(Update::Failed);
                v.group = 0;
                for (i, state) in states.into_iter().chain(failed).enumerate() {
                    v.update = state;
                    draw(&mut v, dpi, &name(&format!("update{i}")));
                }
                let states = [Sending::Impossible, Sending::Ready, Sending::Now, Sending::Sent("A7K2M9".into())];
                v.group = 4;
                for (i, state) in states.into_iter().chain(send::FAILURES.map(Sending::Failed)).enumerate() {
                    v.sending = state;
                    draw(&mut v, dpi, &name(&format!("send{i}")));
                }
                v.samples = last_minute(&all).to_vec();
                v.report = Some(analyze(&v.samples));
                v.repeats = Some("3 times in the last 7 days.".into());
                v.time = v.entries.last().unwrap().time;
                v.page = Page::History;
                for list in 0..3 {
                    v.set_list(list);
                    draw(&mut v, dpi, &name(&format!("history{list}")));
                }
                v.page = Page::Report;
                draw(&mut v, dpi, &name("report"));
                v.report = Some(Report { cause: Cause::Unknown, verdict: Verdict::NotSure, ..analyze(&live) });
                draw(&mut v, dpi, &name("unclear"));
                let mut slow = v.samples.clone();
                for s in slow.iter_mut().rev().take(12) {
                    (s.cpu, s.speed, s.top_cpu) = (92.0, Some(58.0), Vec::new());
                }
                v.report = Some(analyze(&slow));
                draw(&mut v, dpi, &name("slowed"));
                (v.report, v.samples) = (Some(sudden_shutdown(0x116)), Vec::new());
                draw(&mut v, dpi, &name("shutdown"));
                v.page = Page::Welcome;
                draw(&mut v, dpi, &name("welcome"));
                (v.page, v.replaces) = (Page::Install, Some("1.3".into()));
                draw(&mut v, dpi, &name("install"));
                v.replaces = Some(version().into());
                draw(&mut v, dpi, &name("rebuild"));
                texts.append(&mut v.texts);
            }
        }
        texts.sort();
        texts.dedup();
        texts
    }

    impl View {
        /// Like `set_slow`, but without the files of this PC.
        fn set_slow_for_test(&mut self, samples: &[Sample]) {
            self.slow = slow::now(samples);
            let possible = ["chrome.exe".to_string(), "my-game.exe".to_string()];
            let programs = &samples[samples.len() - 1].programs;
            self.closable = closable(self.slow.as_deref().unwrap(), programs, &possible);
            assert_eq!(self.closable.len(), 2);
        }
    }

    #[test]
    fn only_programs_that_help_are_offered_to_close() {
        let program = |name: &str, cpu, ram| Program { name: name.into(), cpu, ram, gpu: 0.0, io: 0.0 };
        let programs = [
            program("Windows Defender", 60.0, 3e8),
            program("small.exe", 0.1, 1e7),
            program("Chrome.exe", 5.0, 3e9),
            program("work.exe", 30.0, 5e8),
            program("no-window.exe", 90.0, 9e9),
        ];
        let possible = ["chrome.exe", "small.exe", "work.exe"].map(String::from);
        let names = |cause| {
            let found = [Finding { cause, title: "", about: String::new(), who: None }];
            closable(&found, &programs, &possible).into_iter().map(|c| c.name).collect::<Vec<_>>()
        };
        assert_eq!(names(Cause::Memory), ["Chrome.exe", "work.exe"]);
        assert_eq!(names(Cause::Cpu), ["work.exe", "Chrome.exe"]);
        assert!(closable(&[], &programs, &possible).is_empty());
    }

    #[test]
    fn every_page_is_drawn_and_translated() {
        lang::choose(1);
        pages("english");
        lang::choose(2);
        // Names, units and keys are the same in every language.
        let same = [
            "chrome", "my-game", "video-export", "Windows Defender", "Steam", "English", "Ctrl", "Alt", "W",
        ];
        let left: Vec<String> = pages("arabic")
            .into_iter()
            .filter(|text| {
                let words = text.chars().filter(|c| c.is_ascii_alphabetic()).count();
                let unit = text.starts_with(|c: char| c.is_ascii_digit()) && words <= 3;
                let version = text.starts_with("WhyLag? ") && words == 6;
                let known = same.contains(&text.as_str()) || unit || version || words == 0;
                // Sentences must have no English left, except names.
                let shown = tr(text);
                let inside = ["WhyLag", "GitHub", "NVIDIA", "GB", "SSD", "ms", "USB", "exe", "Esc", "0x116", "A7K2M9"];
                let names = inside.iter().chain(&same).chain(&["C"]);
                let rest = names.fold(shown, |t, name| t.replace(name, ""));
                !known && rest.contains(|c: char| c.is_ascii_alphabetic())
            })
            .collect();
        assert!(left.is_empty(), "not translated: {left:#?}");
    }

    #[test]
    fn the_biggest_jump_is_not_what_is_always_high() {
        let calm = |cpu| Sample { cpu, mem_total: 100, mem_avail: 40, dt: 1.0, ..Default::default() };
        let mut list = vec![calm(3.0); 30];
        assert_eq!(jump(&list), None);
        list.push(calm(50.0));
        assert_eq!(jump(&list), Some(("CPU", 50.0)));
        assert_eq!(jump(&[]), None);
    }
}
