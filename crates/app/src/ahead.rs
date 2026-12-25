//! Songs got ready before a tap as they are looked at: which rows in sight are due, once a search's results have
//! settled or a row has stayed on screen a moment, and the queue that gets them, a few at once and within a
//! budget of bytes for the session. Nothing here touches the net; the hub does the getting.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How long a list must go unchanged, no word typed and no results merged in, before its rows are got ready.
pub const SETTLE: Duration = Duration::from_millis(280);
/// How long a row of a list being scrolled must stay in sight before it is got ready.
pub const DWELL: Duration = Duration::from_millis(400);
/// The rows of each list got ready at most, from its top in sight.
pub const ROWS: usize = 5;
/// Songs got ready at once.
pub const AT_ONCE: usize = 2;
/// Bytes got ahead in a session at most: fronts of a quarter megabyte, some hundred and more of them.
pub const BUDGET: u64 = 30_000_000;

/// Songs of the player's line, from the next, whose links and fronts are got; the rest get their match only.
/// Walking a line of 49 for links asked YouTube some 15 clients a song and held every tap behind them.
pub const LINE_FRONTS: usize = 3;

/// The battery's charge, 0 to 1, where the system tells it (Android's power supply, as BatteryManager reads it).
pub fn battery() -> Option<f32> {
    #[cfg(target_os = "android")]
    {
        let s = std::fs::read_to_string("/sys/class/power_supply/battery/capacity").ok()?;
        s.trim().parse::<f32>().ok().map(|v| (v / 100.0).clamp(0.0, 1.0))
    }
    #[cfg(not(target_os = "android"))]
    None
}

/// Songs Flow gets fully ready ahead of the one playing: decoded, analysed, profiled.
pub const FLOW_DEPTH: usize = 3;

/// The songs to get ready next, in order: the planner's hints first, then the line, each once, at most
/// [`FLOW_DEPTH`]. Mobile data is no reason to wait: the owner wants songs got on any network.
pub fn flow_queue(hints: &[usize], line: &[usize]) -> Vec<usize> {
    let mut v: Vec<usize> = Vec::with_capacity(FLOW_DEPTH);
    for &i in hints.iter().chain(line) {
        if v.len() == FLOW_DEPTH {
            break;
        }
        if !v.contains(&i) {
            v.push(i);
        }
    }
    v
}

/// Whether heavy analysis (stems, grid) may run now on the background cores: not while the phone is hot
/// or its battery low and not charging.
pub fn may_analyse(hot: bool, battery: Option<f32>, charging: bool) -> bool {
    !hot && (charging || battery.is_none_or(|b| b > 0.15))
}

/// A walk down the player's line in order, one song at a time, starting over from its top when the line changes.
#[derive(Debug, Default)]
pub struct Walk {
    version: u64,
    at: usize,
}

impl Walk {
    /// The next song of the line of `len` songs at `version` to get ready, and whether its front is got too; none
    /// once the walk is at its end.
    pub fn next(&mut self, version: u64, len: usize) -> Option<(usize, bool)> {
        if version != self.version {
            (self.version, self.at) = (version, 0);
        }
        let at = self.at;
        if at >= len {
            return None;
        }
        self.at += 1;
        Some((at, at < LINE_FRONTS))
    }

    /// Starts the walk over from the top, as the links kept come near their end.
    pub fn again(&mut self) {
        self.at = 0;
    }
}

/// A row in sight: the list it is in, that list's version (changed as its words are typed on or results merge
/// in), the song's key, and whether its list only waits to settle (a search's results, a page just opened)
/// rather than for the row to stay in sight while it is scrolled.
#[derive(Clone, Debug)]
pub struct Row {
    pub list: &'static str,
    pub version: u64,
    pub key: String,
    pub settles: bool,
}

/// A list's version from what it is of and how far its results have come: changed, its rows wait to settle anew.
pub fn version(of: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

/// When each list in sight last changed and each row came into sight.
#[derive(Debug, Default)]
pub struct Sight {
    lists: HashMap<&'static str, (u64, Instant)>,
    seen: HashMap<String, Instant>,
}

impl Sight {
    /// Takes the rows in sight now, top first within each list, and says which are due to be got ready, by their
    /// places in `rows`. A row gone from sight and back starts over; so does every row of a list that changed.
    pub fn look(&mut self, rows: &[Row], now: Instant) -> Vec<usize> {
        let mut lists = HashMap::new();
        for r in rows {
            let was = self.lists.get(r.list).filter(|l| l.0 == r.version).map_or(now, |l| l.1);
            lists.entry(r.list).or_insert((r.version, was));
        }
        self.lists = lists;
        let mut seen = HashMap::new();
        for r in rows {
            seen.entry(r.key.clone()).or_insert_with(|| self.seen.get(&r.key).copied().unwrap_or(now));
        }
        self.seen = seen;
        let mut each: HashMap<&str, usize> = HashMap::new();
        let mut due = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            let n = each.entry(r.list).or_insert(0);
            *n += 1;
            if *n > ROWS {
                continue;
            }
            let changed = self.lists.get(r.list).map_or(now, |l| l.1);
            let since = self.seen.get(&r.key).copied().unwrap_or(now).max(changed);
            let wait = if r.settles { SETTLE } else { DWELL };
            if now.duration_since(changed) >= SETTLE && now.duration_since(since) >= wait {
                due.push(i);
            }
        }
        due
    }
}

/// The songs wanted ready, in order, and those under way, done, and the bytes spent on them.
#[derive(Debug)]
pub struct Queue<T> {
    wanted: Vec<(String, T)>,
    running: usize,
    taken: HashSet<String>,
    spent: u64,
    budget: u64,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self::new(BUDGET)
    }
}

impl<T> Queue<T> {
    pub fn new(budget: u64) -> Self {
        Self { wanted: Vec::new(), running: 0, taken: HashSet::new(), spent: 0, budget }
    }

    /// The songs wanted now, in order: those wanted before and no longer in sight are let go before they start.
    pub fn want(&mut self, rows: Vec<(String, T)>) {
        self.wanted = rows.into_iter().filter(|r| !self.taken.contains(&r.0)).collect();
    }

    /// Whether another may start: fewer than [`AT_ONCE`] under way, budget left, and one wanted.
    pub fn can_start(&self) -> bool {
        self.running < AT_ONCE && self.spent < self.budget && !self.wanted.is_empty()
    }

    /// The next song to get ready, now under way; each is taken once a session.
    pub fn take(&mut self) -> Option<(String, T)> {
        if !self.can_start() {
            return None;
        }
        let next = self.wanted.remove(0);
        self.taken.insert(next.0.clone());
        self.running += 1;
        Some(next)
    }

    /// Says a song taken is ready, or given up, having cost `bytes`.
    pub fn finished(&mut self, bytes: u64) {
        self.running = self.running.saturating_sub(1);
        self.spent += bytes;
    }

    /// Whether bytes are left in the budget.
    pub fn left(&self) -> bool {
        self.spent < self.budget
    }

    /// Counts `bytes` got outside the queue against its budget.
    pub fn spend(&mut self, bytes: u64) {
        self.spent += bytes;
    }

    pub fn spent(&self) -> u64 {
        self.spent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flows_queue_takes_hints_first_without_repeats() {
        assert_eq!(flow_queue(&[7, 3], &[3, 4, 5]), vec![7, 3, 4]);
        assert!(!may_analyse(true, None, true) && may_analyse(false, Some(0.1), true));
    }

    fn row(list: &'static str, version: u64, key: &str, settles: bool) -> Row {
        Row { list, version, key: key.into(), settles }
    }

    #[test]
    fn a_search_is_got_ready_only_once_typing_stops() {
        let mut s = Sight::default();
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        assert!(s.look(&[row("found", 1, "a", true)], t).is_empty());
        assert!(s.look(&[row("found", 1, "a", true)], ms(200)).is_empty());
        // Typed on: the same row waits from the new words.
        assert!(s.look(&[row("found", 2, "a", true)], ms(250)).is_empty());
        assert!(s.look(&[row("found", 2, "a", true)], ms(500)).is_empty());
        assert_eq!(s.look(&[row("found", 2, "a", true)], ms(540)), vec![0]);
    }

    #[test]
    fn a_scrolled_row_is_got_ready_once_it_stays_in_sight() {
        let mut s = Sight::default();
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        assert!(s.look(&[row("up", 0, "a", false)], t).is_empty());
        assert!(s.look(&[row("up", 0, "a", false), row("up", 0, "b", false)], ms(300)).is_empty());
        assert_eq!(s.look(&[row("up", 0, "a", false), row("up", 0, "b", false)], ms(400)), vec![0]);
        // Gone by and back: it starts over.
        assert!(s.look(&[row("up", 0, "b", false)], ms(500)).is_empty());
        assert_eq!(s.look(&[row("up", 0, "a", false), row("up", 0, "b", false)], ms(700)), vec![1]);
        assert_eq!(s.look(&[row("up", 0, "a", false), row("up", 0, "b", false)], ms(1100)), vec![0, 1]);
    }

    #[test]
    fn only_the_top_rows_of_each_list_are_got_ready() {
        let mut s = Sight::default();
        let t = Instant::now();
        let mut rows: Vec<Row> = (0..8).map(|n| row("page", 0, &format!("p{n}"), true)).collect();
        rows.push(row("related", 0, "r", true));
        s.look(&rows, t);
        let due = s.look(&rows, t + Duration::from_secs(1));
        assert_eq!(due, vec![0, 1, 2, 3, 4, 8]);
    }

    #[test]
    fn rows_no_longer_shown_are_let_go_before_they_start() {
        let mut q = Queue::new(1000);
        q.want(vec![("a".into(), ()), ("b".into(), ()), ("c".into(), ())]);
        assert_eq!(q.take().map(|t| t.0), Some("a".into()));
        q.want(vec![("x".into(), ()), ("a".into(), ())]);
        assert_eq!(q.take().map(|t| t.0), Some("x".into()));
        assert!(q.take().is_none(), "two at once at most, and a taken once");
        q.finished(10);
        assert!(!q.can_start(), "a is not taken again");
    }

    #[test]
    fn the_line_is_walked_in_order_and_from_its_top_when_it_changes() {
        let mut w = Walk::default();
        let got: Vec<_> = std::iter::from_fn(|| w.next(1, 7)).collect();
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), (0..7).collect::<Vec<_>>());
        assert_eq!(got.iter().filter(|g| g.1).count(), LINE_FRONTS, "fronts for the first few only");
        assert_eq!(w.next(1, 7), None);
        assert_eq!(w.next(2, 3), Some((0, true)), "a changed line is walked from its top");
        w.next(2, 3);
        w.again();
        assert_eq!(w.next(2, 3), Some((0, true)));
    }

    #[test]
    fn the_budget_stops_more_being_got() {
        let mut q = Queue::new(500);
        q.want((0..5).map(|n| (n.to_string(), ())).collect());
        q.take();
        q.finished(300);
        q.take();
        q.finished(300);
        assert_eq!(q.spent(), 600);
        assert!(q.take().is_none());
        assert!(!q.left());
        let mut q: Queue<()> = Queue::new(500);
        q.spend(499);
        assert!(q.left());
        q.spend(1);
        assert!(!q.left());
    }
}
