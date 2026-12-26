//! Reads the graphics card numbers Windows keeps for Task Manager. Runs on its
//! own thread, so a graphics driver that hangs cannot stop the other readings.

use crate::heat::{Cards, Heat};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::System::{
        Performance::*,
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        Registry::{
            HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_QWORD, RegCloseKey, RegEnumKeyExW,
            RegGetValueW, RegOpenKeyExW,
        },
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

/// The busiest graphics card, by process ID.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    pub busy: f64,
    pub by_pid: HashMap<u32, f64>,
    pub vram_used: f64,
    /// 0 when the card shares normal memory and has little of its own.
    pub vram_total: f64,
    pub vram_by_pid: HashMap<u32, f64>,
    pub heat: Option<Heat>,
}

#[derive(Clone, Default)]
pub struct Gpu(Arc<Mutex<Option<(Instant, Arc<Reading>)>>>);

const INTERVAL: Duration = Duration::from_secs(1);
const FRESH: Duration = Duration::from_millis(2500);
const MIN_VRAM: f64 = 2.0 * (1u64 << 30) as f64;

impl Gpu {
    pub fn start() -> Self {
        let gpu = Self::default();
        let shared = gpu.clone();
        let _ = std::thread::Builder::new()
            .name("gpu".into())
            .spawn(move || {
                let Some(mut query) = Query::open() else {
                    return;
                };
                let cards = Cards::open();
                let laptop = has_battery();
                loop {
                    std::thread::sleep(INTERVAL);
                    let reading = query.read().map(|mut r| {
                        // Asking could wake up the sleeping card of a laptop.
                        if !laptop || r.busy >= 20.0 {
                            r.heat = cards.as_ref().and_then(Cards::read);
                        }
                        (Instant::now(), Arc::new(r))
                    });
                    *shared.0.lock().unwrap() = reading;
                }
            });
        gpu
    }

    pub fn latest(&self) -> Option<Arc<Reading>> {
        let latest = self.0.lock().unwrap();
        latest
            .as_ref()
            .filter(|(at, _)| at.elapsed() < FRESH)
            .map(|(_, r)| r.clone())
    }
}

fn has_battery() -> bool {
    const NONE: u8 = 128;
    let mut power = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.BatteryFlag & NONE == 0
}

struct Query {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    process_memory: PDH_HCOUNTER,
    buffer: Vec<u64>,
    /// Memory on each card, by adapter ID.
    cards: HashMap<u64, f64>,
}

impl Query {
    fn open() -> Option<Self> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            let add = |path: PCWSTR| {
                let mut counter = PDH_HCOUNTER::default();
                (PdhAddEnglishCounterW(query, path, 0, &mut counter) == 0).then_some(counter)
            };
            let query = Self {
                engines: add(w!(r"\GPU Engine(*)\Utilization Percentage"))?,
                memory: add(w!(r"\GPU Adapter Memory(*)\Dedicated Usage"))?,
                process_memory: add(w!(r"\GPU Process Memory(*)\Dedicated Usage"))?,
                query,
                buffer: Vec::new(),
                cards: card_memory(),
            };
            PdhCollectQueryData(query.query);
            Some(query)
        }
    }

    fn read(&mut self) -> Option<Reading> {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        // A card has several engines (3D, video, copy). Like Task Manager,
        // the busiest one stands for the card.
        let mut engines: HashMap<(u64, u32), f64> = HashMap::new();
        let mut uses: Vec<(u64, u32, u32, f64)> = Vec::new();
        self.each(self.engines, |name, value| {
            if value > 0.0
                && let (Some(card), Some(pid), Some(engine)) =
                    (card_id(name), number(name, "pid_"), number(name, "_eng_"))
            {
                *engines.entry((card, engine)).or_default() += value;
                uses.push((card, engine, pid, value));
            }
        });
        let busiest = engines.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
        let mut out = Reading::default();
        let mut memory: HashMap<u64, f64> = HashMap::new();
        self.each(self.memory, |name, value| {
            if let Some(card) = card_id(name) {
                *memory.entry(card).or_default() += value;
            }
        });
        // With nothing running, show the card with the most memory in use.
        let card = busiest.map(|b| b.0.0).or_else(|| {
            memory
                .iter()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|m| *m.0)
        })?;
        if let Some((key, busy)) = busiest {
            out.busy = busy.min(100.0);
            for (card, engine, pid, value) in uses {
                if (card, engine) == key {
                    *out.by_pid.entry(pid).or_default() += value;
                }
            }
        }
        out.vram_used = memory.get(&card).copied().unwrap_or(0.0);
        out.vram_total = self
            .cards
            .get(&card)
            .copied()
            .filter(|&m| m >= MIN_VRAM)
            .unwrap_or(0.0);
        let by_pid = &mut out.vram_by_pid;
        self.each(self.process_memory, |name, value| {
            if value > 0.0
                && card_id(name) == Some(card)
                && let Some(pid) = number(name, "pid_")
            {
                *by_pid.entry(pid).or_default() += value;
            }
        });
        Some(out)
    }

    fn each(&mut self, counter: PDH_HCOUNTER, mut f: impl FnMut(&str, f64)) {
        let mut name = String::new();
        unsafe {
            for _ in 0..3 {
                let (mut bytes, mut count) = ((self.buffer.len() * 8) as u32, 0);
                let items = self.buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
                let status = PdhGetFormattedCounterArrayW(
                    counter,
                    PDH_FMT_DOUBLE,
                    &mut bytes,
                    &mut count,
                    (!self.buffer.is_empty()).then_some(items),
                );
                if status == PDH_MORE_DATA {
                    self.buffer.resize(bytes as usize / 8 + 1024, 0);
                    continue;
                }
                if status == 0 && !self.buffer.is_empty() {
                    // SAFETY: Windows wrote `count` items and their names.
                    for item in std::slice::from_raw_parts(items, count as usize) {
                        if item.FmtValue.CStatus <= 1 {
                            name.clear();
                            name.extend(item.szName.as_wide().iter().map(|&c| c as u8 as char));
                            f(&name, item.FmtValue.Anonymous.doubleValue);
                        }
                    }
                }
                return;
            }
        }
    }
}

/// The number after `key` in a name like "pid_12_luid_0x0_0xDA34_phys_0_eng_3".
fn number(name: &str, key: &str) -> Option<u32> {
    let rest = &name[name.find(key)? + key.len()..];
    rest.split('_').next()?.parse().ok()
}

fn card_id(name: &str) -> Option<u64> {
    let mut parts = name[name.find("luid_")? + 5..].split('_');
    let mut hex = || u64::from_str_radix(parts.next()?.get(2..)?, 16).ok();
    Some(hex()? << 32 | hex()?)
}

fn card_memory() -> HashMap<u64, f64> {
    let mut cards = HashMap::new();
    let root = w!(r"SOFTWARE\Microsoft\DirectX");
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, root, None, KEY_READ, &mut key).is_err() {
            return cards;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let name_ptr = Some(PWSTR(name.as_mut_ptr()));
            if RegEnumKeyExW(key, i, name_ptr, &mut len, None, None, None, None).is_err() {
                break;
            }
            let sub = HSTRING::from_wide(&name[..len as usize]);
            let get = |value: PCWSTR| {
                let (mut data, mut size) = (0u64, 8u32);
                RegGetValueW(
                    key,
                    &sub,
                    value,
                    RRF_RT_REG_QWORD,
                    None,
                    Some(&mut data as *mut u64 as _),
                    Some(&mut size),
                )
                .is_ok()
                .then_some(data)
            };
            if let (Some(id), Some(memory)) =
                (get(w!("AdapterLuid")), get(w!("DedicatedVideoMemory")))
            {
                cards.insert(id, memory as f64);
            }
        }
        let _ = RegCloseKey(key);
    }
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_counter_names() {
        let name = "pid_10156_luid_0x00000001_0x0000DA34_phys_0_eng_10_engtype_Copy";
        assert_eq!(number(name, "pid_"), Some(10156));
        assert_eq!(number(name, "_eng_"), Some(10));
        assert_eq!(card_id(name), Some(0x1_0000_DA34));
        assert_eq!(card_id("nonsense"), None);
    }
}
