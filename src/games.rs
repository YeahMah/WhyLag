//! Sums up each time a game was played, in one small text file on this PC.

use crate::{apps, log::folder, model::Sample, stutter::Recent};
use std::{fs, path::PathBuf, sync::Arc};

const KEEP: usize = 200;
/// Shorter ones are not worth a line.
const LEAST: f64 = 180.0;
/// So much play before a comparison means something.
const ENOUGH: (usize, f64) = (3, 3600.0);
/// Away from the game this long, it counts as over.
const AWAY: f64 = 300.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// When it ended, in seconds since 1970, UTC.
    pub time: u64,
    pub name: String,
    pub secs: f64,
    /// Degrees Celsius of the graphics card, 0 when not known.
    pub hottest: f64,
    pub freezes: u32,
    /// How often it kept stuttering for a while, not each single hitch.
    pub stutters: u32,
}

impl Session {
    /// Such as "1 h 5 min, up to 71 °C, 2 freezes, no stutter".
    pub fn about(&self) -> String {
        let minutes = (self.secs / 60.0).round() as u64;
        let mut text = match minutes / 60 {
            0 => format!("{minutes} min"),
            hours => format!("{hours} h {} min", minutes % 60),
        };
        if self.hottest > 0.0 {
            text += &format!(", up to {:.0} °C", self.hottest);
        }
        text += &match self.freezes {
            0 => ", no freezes".to_string(),
            1 => ", 1 freeze".to_string(),
            n => format!(", {n} freezes"),
        };
        text += &match self.stutters {
            0 => ", no stutter".to_string(),
            1 => ", stuttered once".to_string(),
            n => format!(", stuttered {n} times"),
        };
        text
    }

    /// Compares it with the earlier ones of the same game, once there are enough.
    pub fn compared(&self, all: &[Self]) -> Option<&'static str> {
        let before = |s: &&Self| s.name == self.name && s.time < self.time;
        let before: Vec<&Self> = all.iter().filter(before).collect();
        let hours = before.iter().map(|s| s.secs).sum::<f64>() / 3600.0;
        if before.len() < ENOUGH.0 || hours * 3600.0 < ENOUGH.1 {
            return None;
        }
        let trouble = |s: &Self| (s.freezes + s.stutters) as f64;
        let usual = before.iter().map(|s| trouble(s)).sum::<f64>() / hours;
        // What this one would have had if it had gone as usual.
        let expected = usual * self.secs / 3600.0;
        let now = trouble(self);
        let warm: Vec<f64> = before.iter().map(|s| s.hottest).filter(|h| *h > 0.0).collect();
        let warm = (!warm.is_empty()).then(|| warm.iter().sum::<f64>() / warm.len() as f64);
        Some(if now >= 2.0 && now >= expected * 2.0 {
            "Worse than usual"
        } else if expected >= 2.0 && now <= expected / 2.0 {
            "Better than usual"
        } else if warm.is_some_and(|w| self.hottest >= w + 8.0) {
            "Hotter than usual"
        } else {
            "As usual"
        })
    }

    pub(crate) fn line(&self) -> String {
        let name = self.name.replace(['\t', '\r', '\n'], " ");
        let Self { time, secs, hottest, freezes, stutters, .. } = self;
        format!("{time}\t{secs:.0}\t{hottest:.0}\t{freezes}\t{stutters}\t{name}\n")
    }

    fn parse(line: &str) -> Option<Self> {
        let mut parts = line.splitn(6, '\t');
        let mut number = || parts.next()?.parse::<u64>().ok();
        Some(Self {
            time: number()?,
            secs: number()? as f64,
            hottest: number()? as f64,
            freezes: number()? as u32,
            stutters: number()? as u32,
            name: parts.next()?.into(),
        })
    }
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("games.txt"))
}

/// Oldest first.
pub fn read() -> Vec<Session> {
    let text = file().and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines().filter_map(Session::parse).collect()
}

fn save(list: &[Session]) {
    if let Some(file) = file() {
        let _ = fs::write(file, list.iter().map(Session::line).collect::<String>());
    }
}

pub fn add(session: Session) {
    apps::remember(&session.name);
    let mut list = read();
    list.push(session);
    save(&list[list.len().saturating_sub(KEEP)..]);
}

/// Forgets everything before this time.
pub fn prune(before: u64) {
    let mut list = read();
    let all = list.len();
    list.retain(|s| s.time >= before);
    if list.len() < all {
        save(&list);
    }
}

pub fn clear() {
    if let Some(file) = file() {
        let _ = fs::remove_file(file);
    }
}

struct Playing {
    name: Arc<str>,
    sum: Session,
    away: f64,
    hung: bool,
    hitches: Recent,
    stuttering: bool,
}

/// Follows the game being played, one at a time.
#[derive(Default)]
pub struct GameWatch(Option<Playing>);

impl GameWatch {
    /// Returns the sum once a game is over.
    pub fn step(&mut self, s: &Sample, running: impl Fn(&str) -> bool, now: u64) -> Option<Session> {
        if self.0.is_none() {
            self.0 = s.game.clone().map(|name| Playing {
                sum: Session {
                    time: 0,
                    name: name.to_string(),
                    secs: 0.0,
                    hottest: 0.0,
                    freezes: 0,
                    stutters: 0,
                },
                name,
                away: 0.0,
                hung: false,
                hitches: Recent::default(),
                stuttering: false,
            });
        }
        let p = self.0.as_mut()?;
        let in_front = s.front.as_ref() == Some(&p.name);
        p.hitches.add(s.t, if in_front { s.hitches.count } else { 0 });
        if p.hitches.lasting() {
            p.sum.stutters += !p.stuttering as u32;
            p.stuttering = true;
        } else if p.hitches.calm() {
            p.stuttering = false;
        }
        if in_front {
            let hung = s.hung.is_some();
            p.away = 0.0;
            p.sum.secs += s.dt;
            p.sum.hottest = p.sum.hottest.max(s.degrees());
            p.sum.freezes += (hung && !p.hung) as u32;
            p.hung = hung;
        } else {
            p.away += s.dt;
        }
        if running(&p.name) && p.away < AWAY {
            return None;
        }
        self.finish(now)
    }

    /// Ends the game now, such as when WhyLag itself is about to close.
    pub fn finish(&mut self, now: u64) -> Option<Session> {
        let over = self.0.take()?.sum;
        (over.secs >= LEAST).then_some(Session { time: now, ..over })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_survive_a_round_trip() {
        let s = Session {
            time: 1_800_000_000,
            name: "my game.exe".into(),
            secs: 3900.0,
            hottest: 71.0,
            freezes: 1,
            stutters: 0,
        };
        assert_eq!(Session::parse(s.line().trim_end()), Some(s.clone()));
        assert_eq!(s.about(), "1 h 5 min, up to 71 °C, 1 freeze, no stutter");
        let s = Session { freezes: 0, stutters: 2, ..s };
        assert_eq!(s.about(), "1 h 5 min, up to 71 °C, no freezes, stuttered 2 times");
        assert_eq!(Session::parse("damaged"), None);
    }

    #[test]
    fn a_game_is_compared_with_earlier_ones() {
        let session = |time, stutters, hottest| Session {
            time,
            name: "a.exe".into(),
            secs: 3600.0,
            hottest,
            freezes: 0,
            stutters,
        };
        let calm = [session(1, 1, 70.0), session(2, 0, 70.0), session(3, 1, 70.0)];
        assert_eq!(session(9, 5, 70.0).compared(&calm), Some("Worse than usual"));
        assert_eq!(session(9, 1, 70.0).compared(&calm), Some("As usual"));
        assert_eq!(session(9, 0, 80.0).compared(&calm), Some("Hotter than usual"));
        assert_eq!(session(9, 5, 70.0).compared(&calm[..2]), None);
        assert_eq!(session(2, 5, 70.0).compared(&calm), None); // later ones do not count
        let bad = [session(1, 6, 70.0), session(2, 6, 70.0), session(3, 6, 70.0)];
        assert_eq!(session(9, 1, 70.0).compared(&bad), Some("Better than usual"));
    }

    #[test]
    fn a_game_is_summed_up_when_it_closes() {
        let sample = |front: &str, game: bool, hung: bool| Sample {
            dt: 1.0,
            front: Some(front.into()),
            game: game.then(|| front.into()),
            hung: hung.then(|| front.into()),
            ..Default::default()
        };
        let mut watch = GameWatch::default();
        // Menus use little of the graphics card, but still count.
        for i in 0..400 {
            let s = sample("a.exe", i < 5, (100..106).contains(&i));
            assert_eq!(watch.step(&s, |_| true, 0), None);
        }
        // A short look at something else does not end it.
        for _ in 0..60 {
            assert_eq!(watch.step(&sample("chat.exe", false, false), |_| true, 0), None);
        }
        let over = watch.step(&sample("chat.exe", false, false), |_| false, 7).unwrap();
        assert_eq!((over.time, over.secs, over.freezes), (7, 400.0, 1));
        // Too short to keep.
        assert_eq!(watch.step(&sample("b.exe", true, false), |_| true, 0), None);
        assert_eq!(watch.step(&sample("chat.exe", false, false), |_| false, 0), None);
    }

    /// Plays for some seconds, with hitches in some of them, then closes WhyLag.
    fn play(secs: u32, hitch: fn(u32) -> bool) -> Option<Session> {
        let mut watch = GameWatch::default();
        for i in 0..secs {
            let mut s = Sample {
                t: i as f64,
                dt: 1.0,
                front: Some("a.exe".into()),
                game: Some("a.exe".into()),
                ..Default::default()
            };
            s.hitches.count = hitch(i) as u32 * 3;
            assert_eq!(watch.step(&s, |_| true, 0), None);
        }
        let over = watch.finish(9);
        assert_eq!(watch.finish(9), None); // never saved twice
        over
    }

    #[test]
    fn a_game_is_kept_when_whylag_closes_first() {
        let over = play(400, |_| false).unwrap();
        assert_eq!((over.time, over.secs), (9, 400.0));
        assert_eq!(play(100, |_| false), None); // too short to keep
    }

    #[test]
    fn only_lasting_stutter_counts() {
        let stutters = |hitch| play(600, hitch).unwrap().stutters;
        assert_eq!(stutters(|i| i < 5), 0); // loading
        assert_eq!(stutters(|i| i % 10 == 0), 0); // now and then
        assert_eq!(stutters(|i| (100..160).contains(&i)), 1);
        assert_eq!(stutters(|i| (100..160).contains(&i) || (300..320).contains(&i)), 2);
    }
}
