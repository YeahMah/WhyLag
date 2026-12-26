//! Notices short hitches in games, which are too short for Windows to call a
//! freeze. A few times a second it sends the game an empty message and times
//! the answer. A game answers once per frame, so a late answer is a hitch.
//! The message does nothing, and the game is never opened or changed.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST},
    UI::WindowsAndMessaging::{
        GetForegroundWindow, SMTO_ABORTIFHUNG, SMTO_NORMAL, SendMessageTimeoutW, WM_NULL,
    },
};

/// Longer than this is a freeze, which is noticed another way.
const FREEZE: Duration = Duration::from_secs(5);
const PAUSE: Duration = Duration::from_millis(40);
const IDLE: Duration = Duration::from_millis(500);
const WAIT_MS: u32 = 500;

/// Hitches since the last look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hitches {
    pub count: u32,
    pub longest_ms: f64,
}

/// The hitches of the last half minute. A few while a game loads are normal.
#[derive(Default)]
pub struct Recent(VecDeque<f64>);

impl Recent {
    const SECONDS: usize = 6;
    const WITHIN: f64 = 30.0;

    /// Takes one reading. One with several hitches counts once.
    pub fn add(&mut self, t: f64, hitches: u32) {
        if hitches > 0 {
            self.0.push_back(t);
        }
        self.0.retain(|old| t - old < Self::WITHIN);
    }

    /// Enough of them to be felt as stutter.
    pub fn lasting(&self) -> bool {
        self.0.len() >= Self::SECONDS
    }

    pub fn calm(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Default)]
struct Shared {
    /// The user wants this.
    on: AtomicBool,
    /// Shorter hitches than this many milliseconds do not count.
    least: AtomicU32,
    /// The program in front is a game, as far as we can tell.
    game: AtomicBool,
    found: Mutex<Hitches>,
}

#[derive(Clone, Default)]
pub struct Stutter(Arc<Shared>);

impl Stutter {
    pub fn start(on: bool, least_ms: u32) -> Self {
        let stutter = Self::default();
        stutter.set(on, least_ms);
        let shared = stutter.0.clone();
        let _ = std::thread::Builder::new()
            .name("stutter".into())
            .spawn(move || {
                // Late wake-ups here would look like hitches of the game.
                let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
                loop {
                    let wanted = || {
                        shared.on.load(Ordering::Relaxed) && shared.game.load(Ordering::Relaxed)
                    };
                    if !wanted() {
                        std::thread::sleep(IDLE);
                        continue;
                    }
                    std::thread::sleep(PAUSE);
                    let window = unsafe { GetForegroundWindow() };
                    let least = Duration::from_millis(shared.least.load(Ordering::Relaxed) as u64);
                    if let Some(took) = answer_time(window)
                        && (least..FREEZE).contains(&took)
                        && wanted()
                    {
                        let mut found = shared.found.lock().unwrap();
                        found.count += 1;
                        found.longest_ms = found.longest_ms.max(took.as_secs_f64() * 1000.0);
                    }
                }
            });
        stutter
    }

    pub fn set(&self, on: bool, least_ms: u32) {
        self.0.least.store(least_ms, Ordering::Relaxed);
        self.0.on.store(on, Ordering::Relaxed);
    }

    pub fn game_in_front(&self, game: bool) {
        self.0.game.store(game, Ordering::Relaxed);
    }

    pub fn take(&self) -> Hitches {
        std::mem::take(&mut self.0.found.lock().unwrap())
    }
}

/// How long the window took to answer. None when it left the front, never
/// answered, or does not take messages from us.
fn answer_time(window: HWND) -> Option<Duration> {
    if window.is_invalid() {
        return None;
    }
    let start = Instant::now();
    loop {
        let asked = Instant::now();
        let flags = SMTO_NORMAL | SMTO_ABORTIFHUNG;
        let answer = unsafe {
            SendMessageTimeoutW(window, WM_NULL, WPARAM(0), LPARAM(0), flags, WAIT_MS, None)
        };
        // Loading and switching windows also take a moment, but not in front.
        if unsafe { GetForegroundWindow() } != window {
            return None;
        }
        if answer.0 != 0 {
            return Some(start.elapsed());
        }
        // Refused at once, rather than waited for.
        let refused = asked.elapsed() < Duration::from_millis(WAIT_MS as u64 / 2);
        if refused || start.elapsed() > FREEZE {
            return None;
        }
    }
}
