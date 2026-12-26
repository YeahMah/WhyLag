//! The few choices the user has, and starting with Windows.

use crate::log::folder;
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
        format!(
            "internet={}\nauto={}\nnotify={}\nstutter={}\nshortcut_mods={}\nshortcut_key={}\n",
            self.net as u32,
            self.auto as u32,
            self.notify as u32,
            self.stutter as u32,
            self.mods,
            self.key
        )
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

fn command() -> Option<String> {
    Some(format!(
        "\"{}\" {QUIET}",
        std::env::current_exe().ok()?.display()
    ))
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
            mods: CTRL | SHIFT,
            key: 0x79,
        };
        assert_eq!(Settings::parse(&s.text()), s);
        assert_eq!(s.shortcut(), "Ctrl+Shift+F10");
        assert_eq!(Settings::default().shortcut(), "Ctrl+Alt+W");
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
