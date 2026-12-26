//! What the user said about the answers. Only an exported file uses it.

use crate::log::folder;
use std::{fs, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Right,
    Wrong,
    /// Something froze, but WhyLag did not notice.
    Missed,
}

impl Answer {
    const ALL: [(Self, &str); 3] = [(Self::Right, "right"), (Self::Wrong, "wrong"), (Self::Missed, "missed")];

    fn text(self) -> &'static str {
        Self::ALL.iter().find(|a| a.0 == self).map_or("", |a| a.1)
    }
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("feedback.txt"))
}

/// The time of each report with its answer.
pub fn read() -> Vec<(u64, Answer)> {
    let text = file().and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines().filter_map(parse).collect()
}

fn parse(line: &str) -> Option<(u64, Answer)> {
    let (time, text) = line.split_once('\t')?;
    let answer = Answer::ALL.iter().find(|a| a.1 == text)?.0;
    Some((time.parse().ok()?, answer))
}

pub(crate) fn lines(list: &[(u64, Answer)]) -> String {
    list.iter().map(|(time, answer)| format!("{time}\t{}\n", answer.text())).collect()
}

fn save(list: &[(u64, Answer)]) {
    if let Some(file) = file() {
        let _ = fs::write(file, lines(list));
    }
}

/// The last answer about a report counts.
pub fn give(time: u64, answer: Answer) {
    let mut list = read();
    list.retain(|a| a.0 != time);
    list.push((time, answer));
    save(&list);
}

pub fn prune(before: u64) {
    let mut list = read();
    let all = list.len();
    list.retain(|a| a.0 >= before);
    if list.len() < all {
        save(&list);
    }
}

pub fn clear() {
    if let Some(file) = file() {
        let _ = fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_survive_a_round_trip() {
        let list = [(5, Answer::Right), (6, Answer::Wrong), (7, Answer::Missed)];
        let text = lines(&list);
        assert_eq!(text.lines().filter_map(parse).collect::<Vec<_>>(), list);
        assert_eq!(parse("5\tmaybe"), None);
    }
}
