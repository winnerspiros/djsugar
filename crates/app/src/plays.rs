//! What was played and when, from the player and the decks alike: a line a play in `plays.tsv`, and the same
//! plays told by day and by sitting for the player's History page.

use std::collections::HashMap;
use std::io::Write;

/// How long a track plays before it counts as played, in seconds.
pub const COUNTS_AFTER: f64 = 10.0;
/// The most plays kept; the oldest go first.
const KEEP: usize = 10_000;
/// A pause longer than this starts another sitting, in seconds.
const SITTING_GAP: u64 = 45 * 60;
const FILE: &str = "plays.tsv";

/// One play: when it began, in seconds since 1970, whether it was on the decks rather than the player, and the
/// track's key, title and artist as they were then.
#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub at: u64,
    pub decks: bool,
    pub key: String,
    pub title: String,
    pub artist: String,
}

impl Play {
    fn line(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        let side = if self.decks { "D" } else { "P" };
        format!("{}\t{side}\t{}\t{}\t{}\n", self.at, clean(&self.key), clean(&self.title), clean(&self.artist))
    }

    fn parse(line: &str) -> Option<Self> {
        let mut f = line.split('\t');
        let at = f.next()?.parse().ok()?;
        let decks = f.next()? == "D";
        let key = f.next().filter(|k| !k.is_empty())?.to_string();
        let (title, artist) = (f.next().unwrap_or_default().to_string(), f.next().unwrap_or_default().to_string());
        Some(Self { at, decks, key, title, artist })
    }
}

/// Every play kept, oldest first, with how often each track was played.
#[derive(Debug, Default)]
pub struct Plays {
    pub all: Vec<Play>,
    counts: HashMap<String, u32>,
    /// Goes up with every change, so what is worked out from the plays is worked out again.
    pub rev: u64,
}

impl Plays {
    pub fn load() -> Self {
        let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join(FILE)).ok()).unwrap_or_default();
        Self::from_text(&text)
    }

    /// Reads the plays again, as another copy of the app may have added to them.
    pub fn reload(&mut self) {
        let was = self.rev;
        *self = Self::load();
        self.rev += was + 1;
    }

    fn from_text(text: &str) -> Self {
        let mut all: Vec<Play> = text.lines().filter_map(Play::parse).collect();
        all.sort_by_key(|p| p.at);
        let mut plays = Self { all, ..Self::default() };
        plays.counted();
        plays
    }

    fn counted(&mut self) {
        self.counts.clear();
        for p in &self.all {
            *self.counts.entry(p.key.clone()).or_default() += 1;
        }
        self.rev += 1;
    }

    /// How many times the track with `key` was played.
    pub fn count(&self, key: &str) -> u32 {
        self.counts.get(key).copied().unwrap_or(0)
    }

    /// Keeps a play, written straight to the end of the file.
    pub fn add(&mut self, play: Play) {
        *self.counts.entry(play.key.clone()).or_default() += 1;
        let line = play.line();
        self.all.push(play);
        self.rev += 1;
        if self.all.len() > KEEP {
            self.all.drain(..self.all.len() - KEEP);
            self.counted();
            self.save();
            return;
        }
        let Some(d) = crate::store::dir() else { return };
        let _ = std::fs::create_dir_all(&d);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join(FILE)) {
            let _ = f.write_all(line.as_bytes());
        }
    }

    /// Gives `to` the plays of `from`, those at `only` where given; the times of the plays moved.
    pub fn rekey(&mut self, from: &str, to: &str, only: Option<&[u64]>) -> Vec<u64> {
        let mut moved = Vec::new();
        for p in self.all.iter_mut().filter(|p| p.key == from && only.is_none_or(|o| o.contains(&p.at))) {
            p.key = to.to_string();
            moved.push(p.at);
        }
        if !moved.is_empty() {
            self.counted();
            self.save();
        }
        moved
    }

    /// Forgets every play.
    pub fn clear(&mut self) {
        self.all.clear();
        self.counted();
        self.save();
    }

    fn save(&self) {
        let Some(d) = crate::store::dir() else { return };
        let _ = std::fs::create_dir_all(&d);
        let text: String = self.all.iter().map(Play::line).collect();
        let tmp = d.join("plays.tsv.new");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, d.join(FILE));
        }
    }

    /// Each track's key once, the last played first.
    pub fn recent(&self) -> Vec<&str> {
        let mut seen = std::collections::HashSet::new();
        self.all.iter().rev().map(|p| p.key.as_str()).filter(|k| seen.insert(*k)).collect()
    }
}

/// Plays in one sitting, the last first: numbers into [`Plays::all`].
#[derive(Debug, Clone, PartialEq)]
pub struct Sitting {
    pub from: u64,
    pub to: u64,
    pub plays: Vec<usize>,
}

/// A day's sittings, the last first, under the day's name.
#[derive(Debug, Clone, PartialEq)]
pub struct Day {
    pub name: String,
    pub sittings: Vec<Sitting>,
}

/// The plays `keep` lets through, by day and sitting, the newest first. `now` is the time and `offset` the
/// local clock's lead on UTC, both in seconds.
pub fn days(all: &[Play], keep: impl Fn(&Play) -> bool, now: u64, offset: i64) -> Vec<Day> {
    let today = day_of(now, offset);
    let mut out: Vec<Day> = Vec::new();
    let mut last: Option<(i64, u64)> = None;
    for (n, p) in all.iter().enumerate().rev().filter(|(_, p)| keep(p)) {
        let day = day_of(p.at, offset);
        match last {
            Some((d, _)) if d != day => out.push(Day { name: day_name(day, today), sittings: Vec::new() }),
            None => out.push(Day { name: day_name(day, today), sittings: Vec::new() }),
            _ => {}
        }
        let Some(d) = out.last_mut() else { continue };
        let apart = last.filter(|l| l.0 == day).is_none_or(|l| l.1.saturating_sub(p.at) > SITTING_GAP);
        match d.sittings.last_mut() {
            // A play stamped earlier than the one before it (the clock was set back) still lies inside its sitting.
            Some(s) if !apart => {
                (s.from, s.to) = (s.from.min(p.at), s.to.max(p.at));
                s.plays.push(n);
            }
            _ => d.sittings.push(Sitting { from: p.at, to: p.at, plays: vec![n] }),
        }
        last = Some((day, p.at));
    }
    out
}

fn day_of(at: u64, offset: i64) -> i64 {
    (at as i64 + offset).div_euclid(86_400)
}

const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn day_name(day: i64, today: i64) -> String {
    let weekday = WEEKDAYS[(day + 4).rem_euclid(7) as usize];
    match today - day {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => weekday.into(),
        _ => {
            let ((y, m, d), (now_y, ..)) = (civil(day), civil(today));
            let month = MONTHS[(m - 1) as usize];
            if y == now_y { format!("{weekday} {d} {month}") } else { format!("{d} {month} {y}") }
        }
    }
}

/// The year, month and day of a day counted from 1970.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// The local time of day as 21:04.
pub fn clock(at: u64, offset: i64) -> String {
    let secs = (at as i64 + offset).rem_euclid(86_400);
    format!("{}:{:02}", secs / 3600, secs % 3600 / 60)
}

/// What part of the day a sitting began in.
pub fn part_of_day(at: u64, offset: i64) -> &'static str {
    match (at as i64 + offset).rem_euclid(86_400) / 3600 {
        5..=11 => "Morning",
        12..=16 => "Afternoon",
        17..=21 => "Evening",
        _ => "Night",
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The local clock's lead on UTC in seconds, as the system's `date` tells it; UTC where it cannot be asked.
#[cfg(not(target_os = "android"))]
pub fn local_offset() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| {
        let said = std::process::Command::new("date").arg("+%z").output().ok();
        said.and_then(|o| parse_offset(String::from_utf8_lossy(&o.stdout).trim())).unwrap_or(0)
    })
}

/// The device time zone's lead on UTC, asked each time so a move across zones is followed.
#[cfg(target_os = "android")]
pub fn local_offset() -> i64 {
    crate::android::utc_offset()
}

#[cfg(not(target_os = "android"))]
fn parse_offset(z: &str) -> Option<i64> {
    let (sign, digits) = match z.as_bytes().first()? {
        b'+' => (1, &z[1..]),
        b'-' => (-1, &z[1..]),
        _ => return None,
    };
    if digits.len() != 4 {
        return None;
    }
    let (h, m): (i64, i64) = (digits[..2].parse().ok()?, digits[2..].parse().ok()?);
    Some(sign * (h * 3600 + m * 60))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(at: u64, key: &str) -> Play {
        Play { at, decks: false, key: key.into(), title: key.to_uppercase(), artist: String::new() }
    }

    #[test]
    fn plays_read_back_as_written() {
        let p = Play { at: 7, decks: true, key: "/m/a\tb.mp3".into(), title: "A".into(), artist: "B".into() };
        let back = Play::parse(p.line().trim_end()).expect("parses");
        assert_eq!((back.at, back.decks, back.key.as_str(), back.title.as_str()), (7, true, "/m/a b.mp3", "A"));
        let plays = Plays::from_text(&(play(9, "x").line() + "junk\n" + &play(3, "x").line() + &play(5, "y").line()));
        assert_eq!(plays.all.iter().map(|p| p.at).collect::<Vec<_>>(), [3, 5, 9]);
        assert_eq!((plays.count("x"), plays.count("y"), plays.count("z")), (2, 1, 0));
        assert_eq!(plays.recent(), ["x", "y"]);
    }

    #[test]
    fn plays_group_by_day_and_sitting_newest_first() {
        // Thursday 17 December 2026, 12:00 UTC.
        let now = 1_797_508_800;
        let hour = 3600;
        let all = [
            play(now - 40 * 86_400, "old"),
            play(now - 26 * hour, "y1"),
            play(now - 3 * hour, "a"),
            play(now - 3 * hour + 240, "b"),
            play(now - 600, "c"),
            play(now - 300, "d"),
        ];
        let days = days(&all, |_| true, now, 0);
        let names: Vec<&str> = days.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Today", "Yesterday", "Saturday 7 November"]);
        assert_eq!(days[0].sittings.iter().map(|s| s.plays.clone()).collect::<Vec<_>>(), [vec![5, 4], vec![3, 2]]);
        assert_eq!((days[0].sittings[1].from, days[0].sittings[1].to), (now - 3 * hour, now - 3 * hour + 240));
        let back = [play(now - 300, "d"), play(now - 600, "c")];
        let set_back = &super::days(&back, |_| true, now, 0)[0].sittings[0];
        assert_eq!((set_back.from, set_back.to), (now - 600, now - 300), "a clock set back between two plays");
        let only_a = super::days(&all, |p| p.key == "a", now, 0);
        assert_eq!(only_a.len(), 1);
        assert_eq!(super::days(&all, |_| true, now, 13 * 3600)[0].name, "Today");
    }

    #[test]
    fn dates_and_clocks() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_804), (2026, 12, 17));
        assert_eq!(civil(-1), (1969, 12, 31));
        assert_eq!(clock(1_797_508_800 + 64 * 60, 3600), "14:04");
        assert_eq!(part_of_day(20 * 3600, 0), "Evening");
        assert_eq!(day_name(20_000, 20_804), "4 October 2024");
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn time_zone_offsets() {
        assert_eq!(parse_offset("+0530"), Some(19_800));
        assert_eq!(parse_offset("-0800"), Some(-28_800));
        assert_eq!(parse_offset("UTC"), None);
    }
}
