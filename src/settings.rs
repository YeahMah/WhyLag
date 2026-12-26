//! The few choices the user has, and starting with Windows.

use crate::{install, log::folder};
use std::fs;
use windows::{
    Win32::System::Registry::*,
    core::{HSTRING, PCWSTR, w},
};

pub const CTRL: u32 = 2;
pub const ALT: u32 = 1;
pub const SHIFT: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Ping the router and the internet.
    pub net: bool,
    /// Write freezes to the history without being asked.
    pub auto: bool,
    /// Show a small notice after a freeze.
    pub notify: bool,
    /// Look for short hitches in games.
    pub stutter: bool,
    /// The small window stays above other windows.
    pub top: bool,
    /// 0 follows Windows, 1 is light, 2 is dark.
    pub theme: u32,
    /// Which color theme: violet, blue, mint or rose.
    pub palette: u32,
    /// 0 follows Windows, 1 is English, 2 is Arabic.
    pub language: u32,
    /// Shorter hitches do not count.
    pub stutter_ms: u32,
    /// Notices make a sound.
    pub sound: bool,
    /// Tell the user when memory is almost full.
    pub warn_memory: bool,
    /// Tell the user when the graphics card got too hot.
    pub warn_heat: bool,
    /// Tell the user when the PC is busy for a while.
    pub warn_slow: bool,
    /// Permission to ask a program to close, after a click.
    pub may_close: bool,
    /// Permission to change which programs start with Windows, after a click.
    pub may_startup: bool,
    /// Remember how long games were played.
    pub games: bool,
    /// Show a notice with the sum after a game.
    pub sum_up: bool,
    /// Delete older freezes and games. 0 keeps them.
    pub keep_days: u32,
    /// The welcome page was shown.
    pub welcomed: bool,
    /// What the PC is for: 0 is a bit of everything, 1 is games, 2 is work.
    /// It only changes what is shown.
    pub mode: u32,
    /// Shows the parts about games, even for work.
    pub show_all: bool,
    /// When sudden shutdowns were last looked for, in seconds since 1970.
    pub checked: u32,
    /// CTRL, ALT and SHIFT added together.
    pub mods: u32,
    /// Windows key code.
    pub key: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            net: false,
            auto: true,
            notify: true,
            stutter: true,
            top: true,
            theme: 0,
            palette: 0,
            language: 0,
            stutter_ms: 100,
            sound: false,
            warn_memory: true,
            warn_heat: true,
            warn_slow: true,
            may_close: false,
            may_startup: false,
            games: true,
            sum_up: false,
            keep_days: 0,
            welcomed: false,
            mode: 0,
            show_all: false,
            checked: 0,
            mods: CTRL | ALT,
            key: b'W' as u32,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let file = folder().map(|f| f.join("settings.txt"));
        Self::parse(
            &file
                .and_then(|f| fs::read_to_string(f).ok())
                .unwrap_or_default(),
        )
    }

    pub fn save(&self) {
        if let Some(folder) = folder() {
            let _ = fs::write(folder.join("settings.txt"), self.text());
        }
    }

    fn text(&self) -> String {
        let values = [
            ("internet", self.net as u32),
            ("auto", self.auto as u32),
            ("notify", self.notify as u32),
            ("stutter", self.stutter as u32),
            ("on_top", self.top as u32),
            ("theme", self.theme),
            ("palette", self.palette),
            ("language", self.language),
            ("stutter_ms", self.stutter_ms),
            ("sound", self.sound as u32),
            ("warn_memory", self.warn_memory as u32),
            ("warn_heat", self.warn_heat as u32),
            ("warn_slow", self.warn_slow as u32),
            ("may_close", self.may_close as u32),
            ("may_startup", self.may_startup as u32),
            ("games", self.games as u32),
            ("sum_up", self.sum_up as u32),
            ("keep_days", self.keep_days),
            ("welcomed", self.welcomed as u32),
            ("mode", self.mode),
            ("show_all", self.show_all as u32),
            ("checked", self.checked),
            ("shortcut_mods", self.mods),
            ("shortcut_key", self.key),
        ];
        values.map(|(name, value)| format!("{name}={value}\n")).concat()
    }

    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for (name, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let Ok(value) = value.trim().parse::<u32>() else {
                continue;
            };
            match name.trim() {
                "internet" => s.net = value != 0,
                "auto" => s.auto = value != 0,
                "notify" => s.notify = value != 0,
                "stutter" => s.stutter = value != 0,
                "on_top" => s.top = value != 0,
                "theme" => s.theme = value,
                "palette" => s.palette = value.min(3),
                "language" => s.language = value.min(2),
                "stutter_ms" => s.stutter_ms = value.clamp(100, 1000),
                "sound" => s.sound = value != 0,
                "warn_memory" => s.warn_memory = value != 0,
                "warn_heat" => s.warn_heat = value != 0,
                "warn_slow" => s.warn_slow = value != 0,
                "may_close" => s.may_close = value == 1,
                "may_startup" => s.may_startup = value == 1,
                "games" => s.games = value != 0,
                "sum_up" => s.sum_up = value != 0,
                "keep_days" => s.keep_days = value,
                "welcomed" => s.welcomed = value != 0,
                "mode" => s.mode = value.min(2),
                "show_all" => s.show_all = value != 0,
                "checked" => s.checked = value,
                "shortcut_mods" => s.mods = value,
                "shortcut_key" => s.key = value,
                _ => {}
            }
        }
        if !valid(s.mods, s.key) {
            (s.mods, s.key) = (Self::default().mods, Self::default().key);
        }
        s
    }

    /// Whether the parts about games stay out of sight.
    pub fn hides_games(&self) -> bool {
        self.mode == 2 && !self.show_all
    }

    pub fn shortcut(&self) -> String {
        let mut text = String::new();
        for (bit, name) in [(CTRL, "Ctrl+"), (ALT, "Alt+"), (SHIFT, "Shift+")] {
            if self.mods & bit != 0 {
                text += name;
            }
        }
        match self.key {
            0x70..=0x7B => text += &format!("F{}", self.key - 0x6F),
            key => text.push(key as u8 as char),
        }
        text
    }
}

/// Letters, digits and F1-F12, with Ctrl or Alt so typing still works.
pub fn valid(mods: u32, key: u32) -> bool {
    mods & (CTRL | ALT) != 0 && mods < 8 && matches!(key, 0x30..=0x39 | 0x41..=0x5A | 0x70..=0x7B)
}

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
/// Where Task Manager and Windows Settings note that a startup app is off.
const APPROVED: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const NAME: PCWSTR = w!("WhyLag");
pub const QUIET: &str = "--quiet";

/// The installed program, or this file when nothing is installed.
fn command() -> Option<String> {
    let installed = install::program().filter(|p| p.exists());
    let program = installed.or_else(|| std::env::current_exe().ok())?;
    Some(format!("\"{}\" {QUIET}", program.display()))
}

pub fn starts_with_windows() -> bool {
    unsafe {
        let run = RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        );
        let (mut state, mut size) = ([0u8; 12], 12u32);
        let off = RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED,
            NAME,
            RRF_RT_REG_BINARY,
            None,
            Some(state.as_mut_ptr() as _),
            Some(&mut size),
        )
        .is_ok()
            && state[0] & 1 != 0;
        run.is_ok() && !off
    }
}

pub fn start_with_windows(on: bool) {
    unsafe {
        if on {
            let Some(command) = command() else { return };
            let value = HSTRING::from(command);
            let bytes = (value.len() as u32 + 1) * 2;
            let data = Some(value.as_ptr() as _);
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, data, bytes);
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, NAME);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
        }
    }
}

/// Keeps starting with Windows working after the program was moved.
pub fn refresh_startup() {
    if starts_with_windows() {
        start_with_windows(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let s = Settings {
            net: true,
            auto: false,
            notify: false,
            stutter: false,
            top: false,
            theme: 2,
            palette: 3,
            language: 2,
            stutter_ms: 250,
            sound: true,
            warn_memory: false,
            warn_heat: false,
            warn_slow: false,
            may_close: true,
            may_startup: true,
            games: false,
            sum_up: true,
            keep_days: 30,
            welcomed: true,
            mode: 2,
            show_all: true,
            checked: 1_800_000_000,
            mods: CTRL | SHIFT,
            key: 0x79,
        };
        assert_eq!(Settings::parse(&s.text()), s);
        assert_eq!(s.shortcut(), "Ctrl+Shift+F10");
        assert_eq!(Settings::default().shortcut(), "Ctrl+Alt+W");
        // Nothing is allowed until the user says so, also after an update.
        let old = Settings::parse("internet=1\ngames=1\n");
        assert!(!old.may_close && !old.may_startup);
    }

    #[test]
    fn damaged_settings_fall_back() {
        assert_eq!(
            Settings::parse("internet=x\nnonsense\n"),
            Settings::default()
        );
        // A plain letter would swallow normal typing.
        assert_eq!(
            Settings::parse("shortcut_mods=0\nshortcut_key=65"),
            Settings::default()
        );
    }
}
