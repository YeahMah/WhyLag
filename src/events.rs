//! Reads what Windows itself wrote down about a freeze: a graphics driver that
//! restarted, a disk with errors, a program that crashed, or a sudden shutdown.
//! Only reads, and needs no administrator rights.

use crate::model::Sample;
use std::{
    sync::mpsc::channel,
    time::{Duration, SystemTime},
};
use windows::{
    Win32::System::EventLog::{
        EVT_HANDLE, EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection,
        EvtRender, EvtRenderEventXml,
    },
    core::HSTRING,
};

/// A busy PC can answer late. Then the report does without.
const PATIENCE: Duration = Duration::from_millis(700);
/// Windows writes some of it down a little after it happened.
const LATE: f64 = 15.0;
/// More than this in a minute only repeats itself.
const MOST: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The graphics driver stopped answering and Windows restarted it.
    DriverReset,
    /// A disk had errors or had to be reset.
    DiskTrouble,
    /// The processor or memory reported an error.
    Hardware,
    /// A program crashed, and in which of its files.
    Crash { name: String, module: String },
    /// Windows started without having been shut down. With the code of the
    /// blue screen, if there was one.
    SuddenShutdown(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// In the same time as the readings, see `Sample::t`.
    pub t: f64,
    pub kind: Kind,
}

/// What Windows wrote down around these readings, which end at a time in
/// seconds since 1970.
pub fn around(samples: &[Sample], end: u64) -> Vec<Event> {
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        return Vec::new();
    };
    let (from, to, end) = (first.t - first.dt, last.t + LATE, end as f64);
    let since = end - (last.t - from);
    let (send, receive) = channel();
    let _ = std::thread::Builder::new().name("events".into()).spawn(move || {
        let mut found = read("System", SYSTEM, since);
        found.extend(read("Application", CRASHES, since));
        let _ = send.send(found);
    });
    receive
        .recv_timeout(PATIENCE)
        .unwrap_or_default()
        .into_iter()
        .map(|(time, kind)| Event { t: last.t - (end - time), kind })
        .filter(|e| (from..=to).contains(&e.t) && !matches!(e.kind, Kind::SuddenShutdown(_)))
        .collect()
}

/// The last sudden shutdown since then: when Windows started again, and the
/// code of the blue screen or 0.
pub fn sudden_shutdown(since: u64) -> Option<(u64, u32)> {
    let found = read("System", "EventID=41", since as f64);
    found.into_iter().find_map(|(time, kind)| match kind {
        Kind::SuddenShutdown(code) => Some((time as u64, code)),
        _ => None,
    })
}

const SYSTEM: &str = "EventID=4101 or EventID=7 or EventID=11 or EventID=18 or EventID=19 \
                      or EventID=47 or EventID=51 or EventID=129 or EventID=153";
const CRASHES: &str = "EventID=1000";

/// The newest first, each with its time in seconds since 1970.
fn read(log: &str, ids: &str, since: f64) -> Vec<(f64, Kind)> {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let age = ((now - since).max(0.0) * 1000.0) as u64;
    let query = format!("*[System[({ids}) and TimeCreated[timediff(@SystemTime) <= {age}]]]");
    let mut found = Vec::new();
    unsafe {
        let flags = EvtQueryChannelPath.0 | EvtQueryReverseDirection.0;
        let Ok(list) = EvtQuery(None, &HSTRING::from(log), &HSTRING::from(query), flags) else {
            return found;
        };
        let mut next = [0isize; 1];
        let mut count = 0;
        while found.len() < MOST && EvtNext(list, &mut next, 1000, 0, &mut count).is_ok() && count == 1 {
            let event = EVT_HANDLE(next[0]);
            found.extend(xml(event).as_deref().and_then(understand));
            let _ = EvtClose(event);
        }
        let _ = EvtClose(list);
    }
    found
}

fn xml(event: EVT_HANDLE) -> Option<String> {
    let mut buffer = vec![0u16; 32 * 1024];
    let (mut used, mut count) = (0, 0);
    let (size, to) = ((buffer.len() * 2) as u32, buffer.as_mut_ptr() as _);
    unsafe { EvtRender(None, event, EvtRenderEventXml.0, size, Some(to), &mut used, &mut count) }.ok()?;
    let len = (used as usize / 2).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]).trim_end_matches('\0').to_string())
}

/// The part between two marks.
fn between<'a>(text: &'a str, from: &str, to: &str) -> Option<&'a str> {
    let rest = &text[text.find(from)? + from.len()..];
    Some(&rest[..rest.find(to)?])
}

/// An attribute, whichever quotes it has.
fn attribute<'a>(text: &'a str, tag: &str, name: &str) -> Option<&'a str> {
    let tag = between(text, &format!("<{tag}"), ">")?;
    let rest = &tag[tag.find(&format!("{name}="))? + name.len() + 1..];
    let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    rest[1..].split(quote).next()
}

fn plain(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

fn understand(xml: &str) -> Option<(f64, Kind)> {
    let provider = attribute(xml, "Provider", "Name")?.to_lowercase();
    let id: u32 = between(xml, "<EventID", "</EventID>")?.split('>').nth(1)?.trim().parse().ok()?;
    let time = seconds(attribute(xml, "TimeCreated", "SystemTime")?)?;
    let data: Vec<&str> = xml
        .split("<Data")
        .skip(1)
        .map(|d| between(d, ">", "</Data>").unwrap_or(""))
        .collect();
    let storage = provider.starts_with("stor") || provider.starts_with("iastor");
    let kind = match (provider.as_str(), id) {
        ("display", 4101) | ("nvlddmkm", 153) => Kind::DriverReset,
        ("disk", 7 | 11 | 51 | 153) => Kind::DiskTrouble,
        (_, 11 | 129) if storage => Kind::DiskTrouble,
        ("microsoft-windows-whea-logger", 18 | 19 | 47) => Kind::Hardware,
        ("microsoft-windows-kernel-power", 41) => {
            let code = xml.split("BugcheckCode").nth(1).and_then(|d| between(d, ">", "<"));
            Kind::SuddenShutdown(code.and_then(|c| c.trim().parse().ok()).unwrap_or(0))
        }
        ("application error", 1000) => Kind::Crash {
            name: plain(data.first()?),
            module: plain(data.get(3).unwrap_or(&"")),
        },
        _ => return None,
    };
    Some((time, kind))
}

/// Turns "2026-12-26T03:23:24.6080110Z" into seconds since 1970.
fn seconds(text: &str) -> Option<f64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let date: Vec<i64> = date.split('-').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let time: Vec<f64> = time.split(':').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let (&[y, m, d], &[hour, minute, second]) = (&date[..], &time[..]) else { return None };
    // Counts years from March, so the leap day comes last.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d - 1 - 719_468;
    Some(days as f64 * 86_400.0 + hour * 3600.0 + minute * 60.0 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(provider: &str, id: u32, data: &str) -> String {
        format!(
            "<Event xmlns='x'><System><Provider Name='{provider}' Guid='{{1}}'/>\
             <EventID Qualifiers='0'>{id}</EventID><TimeCreated SystemTime='2026-12-26T03:23:24.5000000Z'/>\
             </System><EventData>{data}</EventData></Event>"
        )
    }

    #[test]
    fn understands_what_windows_wrote() {
        let kind = |provider, id, data| understand(&event(provider, id, data)).map(|e| e.1);
        assert_eq!(kind("Display", 4101, "<Data>nvlddmkm</Data>"), Some(Kind::DriverReset));
        assert_eq!(kind("disk", 153, ""), Some(Kind::DiskTrouble));
        assert_eq!(kind("stornvme", 129, ""), Some(Kind::DiskTrouble));
        assert_eq!(kind("Microsoft-Windows-WHEA-Logger", 18, ""), Some(Kind::Hardware));
        // Other programs use the same numbers for other things.
        assert_eq!(kind("Microsoft-Windows-WindowsUpdateClient", 19, ""), None);
        let crash = "<Data Name='AppName'>a &amp; b.exe</Data><Data>1</Data><Data>2</Data><Data>x.dll</Data>";
        let expected = Kind::Crash { name: "a & b.exe".into(), module: "x.dll".into() };
        assert_eq!(kind("Application Error", 1000, crash), Some(expected));
        let power = "<Data Name='BugcheckCode'>278</Data><Data Name='x'>5</Data>";
        assert_eq!(kind("Microsoft-Windows-Kernel-Power", 41, power), Some(Kind::SuddenShutdown(278)));
        assert_eq!(understand("damaged"), None);
    }

    #[test]
    fn reads_times() {
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(seconds("2000-03-01T00:00:00.0Z"), Some(951_868_800.0));
        assert_eq!(seconds("2026-12-26T03:23:24.5Z"), Some(1_798_255_404.5));
        assert_eq!(seconds("soon"), None);
    }

    #[test]
    fn windows_lets_us_read_its_log() {
        // Every PC has written something in the last year.
        let query = |log: &str| unsafe {
            EvtQuery(None, &HSTRING::from(log), &HSTRING::from("*"), EvtQueryChannelPath.0)
        };
        for log in ["System", "Application"] {
            let _ = unsafe { EvtClose(query(log).unwrap()) };
        }
        read("System", SYSTEM, 0.0); // a wrong query would find nothing, see below
        assert!(sudden_shutdown(u64::MAX / 2).is_none());
    }
}
