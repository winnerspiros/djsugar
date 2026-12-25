//! Tracks that go together: the ones linked by hand, and the ones played one after another. Each list holds a
//! track's key and the keys of its partners, both ways round.

pub type Pairs = Vec<(String, Vec<String>)>;

/// Pairs two tracks; false when they already were, or are the same track.
pub fn pair(pairs: &mut Pairs, a: &str, b: &str) -> bool {
    if a == b || paired(pairs, a, b) {
        return false;
    }
    for (from, to) in [(a, b), (b, a)] {
        match pairs.iter_mut().find(|(k, _)| k == from) {
            Some((_, with)) => with.push(to.to_string()),
            None => pairs.push((from.to_string(), vec![to.to_string()])),
        }
    }
    true
}

pub fn unpair(pairs: &mut Pairs, a: &str, b: &str) {
    for (from, to) in [(a, b), (b, a)] {
        if let Some((_, with)) = pairs.iter_mut().find(|(k, _)| k == from) {
            with.retain(|k| k != to);
        }
    }
    pairs.retain(|(_, with)| !with.is_empty());
}

pub fn paired(pairs: &Pairs, a: &str, b: &str) -> bool {
    partners(pairs, a).iter().any(|k| k == b)
}

/// The partners of a track, oldest first.
pub fn partners<'a>(pairs: &'a Pairs, key: &str) -> &'a [String] {
    pairs.iter().find(|(k, _)| k == key).map_or(&[], |(_, with)| with.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_holds_both_ways_until_it_is_undone() {
        let mut pairs = Pairs::new();
        assert!(pair(&mut pairs, "a", "b"));
        assert!(pair(&mut pairs, "a", "c"));
        assert!(!pair(&mut pairs, "b", "a"), "already paired");
        assert!(!pair(&mut pairs, "a", "a"), "not with itself");
        assert_eq!(partners(&pairs, "a"), ["b", "c"]);
        assert_eq!(partners(&pairs, "c"), ["a"]);
        unpair(&mut pairs, "b", "a");
        assert_eq!(partners(&pairs, "a"), ["c"]);
        assert!(partners(&pairs, "b").is_empty());
        assert_eq!(pairs.len(), 2, "a track with no partner is dropped");
    }
}

/// The most tracks of the collection suggested for one track.
pub const ALIKE: usize = 12;
/// How far apart two tempos may be, as a part of the slower one, and how many steps round the key wheel two
/// keys, for the tracks to mix without effort.
const TEMPO: f32 = 0.06;
const STEPS: f32 = 1.0;

/// What is known of a track for suggesting others: its artist in lower case, its tempo and its key.
pub type Known<'a> = (&'a str, f32, Option<sugar_analysis::Key>);

/// How well a track goes with another, higher the better; None when nothing ties them. The same artist counts
/// most; a tempo within reach and a key next on the wheel count together.
pub fn alike(of: Known<'_>, other: Known<'_>) -> Option<f32> {
    let same = !of.0.is_empty() && of.0 == other.0;
    let apart = if of.1 > 0.0 && other.1 > 0.0 { (of.1 - other.1).abs() / of.1.min(other.1) } else { 1.0 };
    let steps = crate::automix::key_steps(of.2, other.2);
    let mixes = apart <= TEMPO && steps <= STEPS;
    if !same && !mixes {
        return None;
    }
    Some(if same { 2.0 } else { 0.0 } + if mixes { 1.0 - apart / TEMPO * 0.5 - steps * 0.25 } else { 0.0 })
}

#[cfg(test)]
mod alike_tests {
    use super::*;

    #[test]
    fn same_artist_first_then_what_mixes() {
        let key = |tonic| Some(sugar_analysis::Key { tonic, minor: false });
        let of = ("a", 124.0, key(0));
        let same = alike(of, ("a", 90.0, key(5))).unwrap();
        let mixes = alike(of, ("b", 125.0, key(7))).unwrap();
        assert!(same > mixes && mixes > 0.0);
        assert!(alike(of, ("a", 124.0, key(0))).unwrap() > same, "same artist and mixes");
        assert_eq!(alike(of, ("b", 140.0, key(0))), None, "too fast");
        assert_eq!(alike(of, ("b", 124.0, key(3))), None, "clashing key");
        assert_eq!(alike(("", 0.0, None), ("", 0.0, None)), None, "nothing known");
    }
}

/// What the owner's listening says of artists: those he let play to the end, and those he passed over in a
/// song's first seconds, newest last and few, so the line follows his mood of now.
#[derive(Clone, Debug, Default)]
pub struct Taste {
    pub liked: Vec<String>,
    pub skipped: Vec<String>,
}

/// How many artists of each kind [`Taste`] keeps.
const TASTE_KEEP: usize = 8;
/// A song left before this many seconds was passed over; one heard to within this many of its end was liked.
pub const SKIPPED_BEFORE: f64 = 30.0;
pub const LIKED_WITHIN: f64 = 20.0;

impl Taste {
    /// Notes how a song by `artist` ended: played to the end, passed over early, or neither.
    pub fn heard(&mut self, artist: &str, played: f64, length: f64) {
        let who = sound(artist);
        if who.is_empty() {
            return;
        }
        let list = if played < SKIPPED_BEFORE {
            &mut self.skipped
        } else if length > 0.0 && length - played <= LIKED_WITHIN {
            &mut self.liked
        } else {
            return;
        };
        list.retain(|a| *a != who);
        list.push(who);
        if list.len() > TASTE_KEEP {
            list.remove(0);
        }
    }
}

/// A name as it sounds, for telling one song in other spellings: letters of other scripts spelled in Latin,
/// accents, case and marks dropped, and the spellings Latin has for one sound made one.
pub fn sound(name: &str) -> String {
    let latin = sugar_net::latin::latin(name).to_lowercase();
    let mut plain = String::with_capacity(latin.len());
    for c in latin.chars() {
        if c.is_alphanumeric() {
            plain.push(c);
        } else if !plain.ends_with(' ') && !plain.is_empty() {
            plain.push(' ');
        }
    }
    let mut out = plain.trim_end().to_string();
    for (from, to) in [("ou", "u"), ("ph", "f"), ("th", "t"), ("kh", "h"), ("ch", "h"), ("ck", "k")] {
        out = out.replace(from, to);
    }
    let mut keyed = String::with_capacity(out.len());
    for c in out.chars() {
        let c = match c {
            'y' | 'j' => 'i',
            'w' => 'v',
            'c' | 'q' => 'k',
            c => c,
        };
        if !keyed.ends_with(c) || c == ' ' {
            keyed.push(c);
        }
    }
    keyed
}

/// Words that make an upload another cut of a song, or not a song to play next at all.
const CUTS: [&str; 14] = [
    "live",
    "sped up",
    "speed up",
    "slowed",
    "reverb",
    "nightcore",
    "type beat",
    "1 hour",
    "one hour",
    "8d",
    "karaoke",
    "instrumental",
    "bass boosted",
    "extended mix",
];

/// Whether an upload is another cut of a song (live, faster, slower, an hour of it, a beat made like it).
pub fn a_cut(title: &str) -> bool {
    let t = format!(" {} ", sound(title));
    // The words are said as the title is, so a spelling of either side cannot hide one.
    CUTS.iter().any(|w| t.contains(&format!(" {} ", sound(w)))) || crate::listen::not_a_song(title)
}

/// The song an upload is, by its name as it sounds: its title without what is in brackets or after a bar, and
/// without the artist written into it.
pub fn song_key(title: &str) -> String {
    sound(&crate::listen::plain_title(title))
}

/// Why a song offered is not lined up, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Known,
    Cut,
    Length,
    Twice,
}

impl Refused {
    pub fn why(self) -> &'static str {
        match self {
            Self::Known => "played or lined up already",
            Self::Cut => "another cut of a song (live, sped up, slowed, an hour of it, a type beat)",
            Self::Length => "too short or too long for a song",
            Self::Twice => "the same song offered twice",
        }
    }
}

/// The app's choice of what comes next from the songs offered for `seed_title`: the played or lined up
/// (`known`), other cuts, odd lengths and repeats refused, the rest weighted by order and [`Taste`] and
/// spread so one artist does not follow itself, `last_artist` lined up last.
pub fn line_up(
    seed_title: &str,
    offered: Vec<sugar_net::Hit>,
    known: &std::collections::HashSet<String>,
    taste: &Taste,
    last_artist: &str,
) -> (Vec<sugar_net::Hit>, Vec<(String, Refused)>) {
    let cuts_too = a_cut(seed_title);
    let mut seen = std::collections::HashSet::new();
    let mut refused = Vec::new();
    let mut kept: Vec<(f32, String, sugar_net::Hit)> = Vec::new();
    let n = offered.len().max(1) as f32;
    for (at, h) in offered.into_iter().enumerate() {
        let key = song_key(&h.title);
        let why = if key.is_empty() || known.contains(&key) {
            Some(Refused::Known)
        } else if !cuts_too && a_cut(&h.title) {
            Some(Refused::Cut)
        } else if h.seconds != 0 && !(90..=540).contains(&h.seconds) {
            Some(Refused::Length)
        } else if !seen.insert(key) {
            Some(Refused::Twice)
        } else {
            None
        };
        if let Some(why) = why {
            refused.push((h.title, why));
            continue;
        }
        let who = sound(&h.artist);
        let mut score = 1.0 - at as f32 / n;
        if taste.liked.contains(&who) {
            score += 0.5;
        }
        if taste.skipped.contains(&who) {
            score -= 0.8;
        }
        kept.push((score, who, h));
    }
    // Best first, keeping the service's order among equals.
    kept.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out = Vec::with_capacity(kept.len());
    let mut last = sound(last_artist);
    while !kept.is_empty() {
        let at = kept.iter().position(|k| k.1.is_empty() || k.1 != last).unwrap_or(0);
        let (_, who, h) = kept.remove(at);
        last = who;
        out.push(h);
    }
    (out, refused)
}

#[cfg(test)]
mod line_tests {
    use super::*;

    fn hit(title: &str, artist: &str, seconds: u32) -> sugar_net::Hit {
        sugar_net::Hit {
            id: format!("{artist}/{title}"),
            title: title.into(),
            artist: artist.into(),
            seconds,
            ..Default::default()
        }
    }

    #[test]
    fn one_name_in_greek_georgian_and_latin_sounds_the_same() {
        assert_eq!(sound("Φοίβος Δεληβοριάς"), sound("Foivos Delivorias"));
        assert_eq!(sound("ΝΙΝΟ"), sound("Nino"));
        assert_eq!(sound("ნინო"), sound("Nino"));
        assert_eq!(sound("Земфира"), sound("Zemfira"));
        assert_eq!(sound("Thanasis Papakonstantinou"), sound("Θανάσης Παπακωνσταντίνου"));
        assert_ne!(sound("Nino"), sound("Nina"));
    }

    #[test]
    fn other_cuts_and_known_songs_are_refused_and_artists_spread() {
        let known: std::collections::HashSet<String> = [song_key("Gia Emas")].into_iter().collect();
        let offered = vec![
            hit("Γιά Εμάς (Official Video)", "Lobo", 200),
            hit("Ta Kalokairia (Live)", "Mario", 210),
            hit("Ta Kalokairia sped up", "Mario", 150),
            hit("Ta Kalokairia", "Mario", 210),
            hit("Τα Καλοκαίρια", "Mario", 210),
            hit("PLIGES type beat", "JK Beats", 180),
            hit("Deep House Mix 1 hour", "Mixes", 3600),
            hit("Second", "Mario", 200),
            hit("Other", "Lena", 200),
            hit("Short", "Lena", 20),
        ];
        let (out, refused) = line_up("Gia Emas", offered, &known, &Taste::default(), "Mario");
        let titles: Vec<_> = out.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(titles, ["Other", "Ta Kalokairia", "Second"], "{refused:?}");
        let why = |t: &str| refused.iter().find(|r| r.0 == t).map(|r| r.1);
        assert_eq!(why("Γιά Εμάς (Official Video)"), Some(Refused::Known));
        assert_eq!(why("Ta Kalokairia (Live)"), Some(Refused::Cut));
        assert_eq!(why("Ta Kalokairia sped up"), Some(Refused::Cut));
        assert_eq!(why("Τα Καλοκαίρια"), Some(Refused::Twice));
        assert_eq!(why("PLIGES type beat"), Some(Refused::Cut));
        assert_eq!(why("Short"), Some(Refused::Length));
    }

    #[test]
    fn a_line_begun_from_a_cut_keeps_cuts() {
        let (out, _) = line_up(
            "Song (Slowed + Reverb)",
            vec![hit("Other slowed", "A", 200)],
            &Default::default(),
            &Taste::default(),
            "",
        );
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn artists_let_play_come_first_and_those_skipped_last() {
        let mut taste = Taste::default();
        taste.heard("Λένα", 195.0, 200.0);
        taste.heard("Bore", 4.0, 200.0);
        taste.heard("Middle", 100.0, 200.0);
        assert_eq!(taste.liked, [sound("Lena")]);
        assert_eq!(taste.skipped, [sound("Bore")]);
        let offered = vec![hit("One", "Bore", 200), hit("Two", "X", 200), hit("Three", "Lena", 200)];
        let (out, _) = line_up("Seed", offered, &Default::default(), &taste, "");
        let titles: Vec<_> = out.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(titles, ["Three", "Two", "One"]);
    }
}

/// How long after the last press of next the song it ended on is fetched: presses closer than this are one run.
/// A thumb pressing as fast as it can, as on the phone, lands about 300 to 400 ms apart: at 150 ms each press
/// was a fetch of its own, begun and stopped.
pub const PRESS_GAP: std::time::Duration = std::time::Duration::from_millis(450);

/// A run of next presses not yet acted on: the song it ends on, for which deck, that deck's load before it, and
/// how many presses since when.
#[derive(Clone, Debug)]
pub struct Run {
    pub hit: sugar_net::Hit,
    pub deck: usize,
    pub was: u64,
    pub presses: u32,
    pub first: std::time::Instant,
    pub last: std::time::Instant,
    /// The song of the list being played that the run is on, when it is one: loaded, not fetched.
    pub entry: Option<usize>,
}

/// The run of next presses under way, if any.
#[derive(Clone, Debug, Default)]
pub struct Presses(Option<Run>);

impl Presses {
    /// One press more: `hit` is now the song gone on to, the one before it let go unfetched.
    pub fn press(&mut self, hit: sugar_net::Hit, deck: usize, was: u64, now: std::time::Instant) {
        match &mut self.0 {
            Some(r) => {
                r.hit = hit;
                r.deck = deck;
                r.presses += 1;
                r.last = now;
                r.entry = None;
            }
            None => self.0 = Some(Run { hit, deck, was, presses: 1, first: now, last: now, entry: None }),
        }
    }

    /// One press more on the list being played: its song `entry`, named by `hit`, is gone on to.
    pub fn press_entry(&mut self, hit: sugar_net::Hit, entry: usize, deck: usize, was: u64, now: std::time::Instant) {
        self.press(hit, deck, was, now);
        if let Some(r) = &mut self.0 {
            r.entry = Some(entry);
        }
    }

    pub fn waiting(&self) -> bool {
        self.0.is_some()
    }

    /// The song gone on to, without taking it: its name and picture are shown at once, its sound follows.
    pub fn song(&self) -> Option<&sugar_net::Hit> {
        self.0.as_ref().map(|r| &r.hit)
    }

    /// The run, once no press has come for [`PRESS_GAP`] by `now`.
    pub fn due(&mut self, now: std::time::Instant) -> Option<Run> {
        if self.0.as_ref().is_some_and(|r| now.saturating_duration_since(r.last) >= PRESS_GAP) {
            return self.0.take();
        }
        None
    }
}

#[cfg(test)]
mod press_tests {
    use super::*;

    #[test]
    fn twenty_presses_fifty_ms_apart_are_one_run_ending_on_the_last_song() {
        let t0 = std::time::Instant::now();
        let ms = |n: u64| t0 + std::time::Duration::from_millis(n);
        let mut p = Presses::default();
        for n in 0..20u64 {
            let hit = sugar_net::Hit { id: format!("s{n}"), ..Default::default() };
            p.press(hit, 1, 7, ms(n * 50));
            assert!(p.due(ms(n * 50 + 49)).is_none(), "nothing fetched while the presses go on");
        }
        let gap = PRESS_GAP.as_millis() as u64;
        let run = p.due(ms(19 * 50 + gap)).expect("due once they stop");
        assert_eq!((run.hit.id.as_str(), run.presses, run.was, run.deck), ("s19", 20, 7, 1));
        assert_eq!(run.last.duration_since(run.first), std::time::Duration::from_millis(950));
        assert!(!p.waiting() && p.due(ms(5000)).is_none(), "taken once");
    }

    #[test]
    fn five_presses_a_thumb_makes_on_the_phone_are_one_run() {
        let t0 = std::time::Instant::now();
        let ms = |n: u64| t0 + std::time::Duration::from_millis(n);
        let mut p = Presses::default();
        for n in 0..5u64 {
            p.press(sugar_net::Hit { id: format!("s{n}"), ..Default::default() }, 1, 7, ms(n * 375));
            assert!(p.due(ms(n * 375 + 374)).is_none(), "the next press comes before the gap ends");
        }
        assert_eq!(p.due(ms(4 * 375 + 450)).map(|r| r.presses), Some(5));
    }
}

/// How many songs' related lists are kept, the newest.
pub const KEEP_RELATED: usize = 300;

/// How long after an empty answer a song's related songs are asked for again.
pub const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);

/// How many asks for related songs may be under way at once.
pub const ASKS_AT_ONCE: usize = 2;

/// How long an ask for related songs may go unanswered before its place is freed.
const STUCK: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a slow ask, its place freed, is still waited for before its song may be asked for again.
const GIVEN_UP: std::time::Duration = std::time::Duration::from_secs(300);

/// The asks for related songs of the player's line, keyed by song: those under way, and those wanted next,
/// the newest first.
#[derive(Clone, Debug, Default)]
pub struct Asks {
    flying: Vec<(String, std::time::Instant)>,
    waiting: Vec<String>,
    /// Asks past STUCK whose answers may still come: never sent twice, their late answers taken.
    late: Vec<(String, std::time::Instant)>,
    /// The related panel's ask: kept wanted through the line's own asks until it is answered.
    pinned: Option<String>,
}

impl Asks {
    /// Wants `key` first, through the line's asks that follow, until it is answered.
    pub fn pin(&mut self, key: String) {
        self.pinned = Some(key);
    }

    /// The asks wanted but not yet begun.
    pub fn waiting(&self) -> Vec<String> {
        self.waiting.clone()
    }

    /// The songs now wanted, the newest first, those already answered left out: returns the asks to start now
    /// and how many waiting were overtaken and dropped.
    pub fn want(&mut self, wanted: &[String]) -> (Vec<String>, usize) {
        // An ask that never answers (a hung connection, a panic) must not hold its place for the session.
        let before = self.flying.len();
        let (slow, kept): (Vec<_>, Vec<_>) = self.flying.drain(..).partition(|f| f.1.elapsed() >= STUCK);
        self.flying = kept;
        self.late.extend(slow);
        self.late.retain(|f| f.1.elapsed() < GIVEN_UP);
        if self.flying.len() < before {
            crate::log::note(&format!(
                "related songs: {} asks gave no answer in {} s; their places are freed and their late answers awaited",
                before - self.flying.len(),
                STUCK.as_secs()
            ));
        }
        let pinned = self.pinned.clone();
        let wanted: Vec<String> =
            pinned.iter().chain(wanted.iter().filter(|k| pinned.as_ref() != Some(*k))).cloned().collect();
        let dropped = self.waiting.iter().filter(|k| !wanted.contains(k)).count();
        let asked = |k: &String| self.flying.iter().chain(&self.late).any(|f| f.0 == *k);
        self.waiting = wanted.iter().filter(|k| !asked(k)).cloned().collect();
        let mut start = Vec::new();
        while self.flying.len() < ASKS_AT_ONCE && !self.waiting.is_empty() {
            let k = self.waiting.remove(0);
            self.flying.push((k.clone(), std::time::Instant::now()));
            start.push(k);
        }
        (start, dropped)
    }

    /// An answer came for `key`, so its place is free; how long it took, in ms.
    pub fn done(&mut self, key: &str) -> u128 {
        let took = self.flying.iter().chain(&self.late).find(|f| f.0 == key).map_or(0, |f| f.1.elapsed().as_millis());
        self.flying.retain(|f| f.0 != key);
        self.late.retain(|f| f.0 != key);
        if self.pinned.as_deref() == Some(key) {
            self.pinned = None;
        }
        took
    }

    #[cfg(test)]
    pub fn flying(&self) -> Vec<&str> {
        self.flying.iter().map(|f| f.0.as_str()).collect()
    }
}

#[cfg(test)]
mod ask_tests {
    use super::*;

    fn keys(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn two_at_once_the_newest_first_and_the_overtaken_dropped() {
        let mut a = Asks::default();
        assert_eq!(a.want(&keys(&["a", "b", "c"])), (keys(&["a", "b"]), 0));
        assert_eq!(a.want(&keys(&["d", "e", "f"])), (keys(&[]), 1), "c is overtaken");
        a.done("b");
        assert_eq!(a.want(&keys(&["d", "e", "f"])), (keys(&["d"]), 0));
        a.done("a");
        a.done("d");
        assert_eq!(a.want(&keys(&["e", "f"])), (keys(&["e", "f"]), 0));
        assert_eq!(a.flying(), ["e", "f"]);
    }

    #[test]
    fn the_panels_ask_outlasts_the_lines_asks_until_answered() {
        let mut a = Asks::default();
        assert_eq!(a.want(&keys(&["a", "b"])), (keys(&["a", "b"]), 0));
        a.pin("p".into());
        assert_eq!(a.want(&keys(&["c"])), (keys(&[]), 0), "waits for a place, ahead of c");
        assert_eq!(a.waiting(), keys(&["p", "c"]));
        a.done("a");
        assert_eq!(a.want(&keys(&["c", "p"])), (keys(&["p"]), 0), "asked once, not twice");
        a.done("p");
        assert_eq!(a.want(&keys(&["c"])), (keys(&["c"]), 0), "answered, it is wanted no more");
    }

    #[test]
    fn an_ask_that_never_answers_frees_its_place() {
        let mut a = Asks::default();
        assert_eq!(a.want(&keys(&["a", "b"])), (keys(&["a", "b"]), 0));
        let long_ago = std::time::Instant::now().checked_sub(STUCK + std::time::Duration::from_secs(1));
        a.flying[0].1 = long_ago.expect("the clock goes back that far");
        assert_eq!(a.want(&keys(&["c"])), (keys(&["c"]), 0), "a's place went to c");
        assert_eq!(a.flying(), ["b", "c"]);
    }

    #[test]
    fn a_slow_ask_is_never_sent_twice_and_its_late_answer_is_taken() {
        let mut a = Asks::default();
        assert_eq!(a.want(&keys(&["a"])), (keys(&["a"]), 0));
        let long_ago = std::time::Instant::now().checked_sub(STUCK + std::time::Duration::from_secs(1));
        a.flying[0].1 = long_ago.expect("the clock goes back that far");
        assert_eq!(a.want(&keys(&["a", "b"])), (keys(&["b"]), 0), "a is not asked again");
        assert_eq!(a.want(&keys(&["a"])), (keys(&[]), 0));
        assert!(a.done("a") > 30_000, "the late answer is taken, with its time");
        assert!(a.late.is_empty());
    }
}
