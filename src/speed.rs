//! How fast the processor runs, compared to the speed it is sold with. Windows
//! counts this itself. It runs on its own thread, so that slow counters cannot
//! hold up the other readings.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::System::{
        Performance::*,
        Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST},
    },
    core::w,
};

const INTERVAL: Duration = Duration::from_secs(1);
const FRESH: Duration = Duration::from_millis(2500);
/// Lets the value go above 100. The windows crate has no name for it.
const NO_CAP: u32 = 0x8000;

#[derive(Clone, Default)]
pub struct Speed(Arc<Mutex<Option<(Instant, f64)>>>);

impl Speed {
    pub fn start() -> Self {
        let speed = Self::default();
        let shared = speed.clone();
        let _ = std::thread::Builder::new()
            .name("speed".into())
            .spawn(move || {
                // It matters most while the processor is busy.
                let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
                let Some(counter) = Counter::open() else {
                    return;
                };
                loop {
                    std::thread::sleep(INTERVAL);
                    let reading = counter.read().map(|percent| (Instant::now(), percent));
                    *shared.0.lock().unwrap() = reading;
                }
            });
        speed
    }

    /// 100 is the normal speed. Most processors go above it for a while.
    pub fn latest(&self) -> Option<f64> {
        let latest = *self.0.lock().unwrap();
        latest.filter(|(at, _)| at.elapsed() < FRESH).map(|(_, percent)| percent)
    }
}

struct Counter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl Counter {
    fn open() -> Option<Self> {
        let path = w!(r"\Processor Information(_Total)\% Processor Performance");
        let (mut query, mut counter) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
        unsafe {
            if PdhOpenQueryW(None, 0, &mut query) != 0
                || PdhAddEnglishCounterW(query, path, 0, &mut counter) != 0
            {
                return None;
            }
            PdhCollectQueryData(query); // only a starting point
        }
        Some(Self { query, counter })
    }

    fn read(&self) -> Option<f64> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        let format = PDH_FMT(PDH_FMT_DOUBLE.0 | NO_CAP);
        // SAFETY: the format asks for the double that is read here.
        let percent = unsafe {
            if PdhCollectQueryData(self.query) != 0
                || PdhGetFormattedCounterValue(self.counter, format, None, &mut value) != 0
                || value.CStatus > 1
            {
                return None;
            }
            value.Anonymous.doubleValue
        };
        // Some virtual machines only ever say 0.
        (percent.is_finite() && percent > 0.0).then_some(percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_says_how_fast_the_processor_runs() {
        let Some(counter) = Counter::open() else { return };
        std::thread::sleep(Duration::from_millis(200));
        if let Some(percent) = counter.read() {
            assert!((1.0..1000.0).contains(&percent), "{percent}");
        }
    }
}
