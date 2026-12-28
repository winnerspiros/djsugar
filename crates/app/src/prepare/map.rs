//! Every song's map, kept on disk beside its analysis and in memory once read, and the background pass that maps
//! the library one song at a time under the heat rules.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use djsugar_engine::songmap::{self, SongMap};

/// From this heat level up the pass waits: maps are for later, and at heat 2 during play they took a third to
/// two thirds of a core on the owner's phone; started at heat 1 they took it to 2 within a minute.
const HOLD_HEAT: u8 = 1;
/// How long the first song must play steadily before any map is made: at launch they took a third of the CPU
/// while the first song loaded.
const PLAYED_FIRST: std::time::Duration = std::time::Duration::from_secs(30);

/// The rest before each song mapped while music plays.
const PLAYING_REST: std::time::Duration = std::time::Duration::from_secs(60);

/// What the phone is doing, as far as the pass's rule needs it.
#[derive(Clone, Copy, Default)]
struct Now {
    loading: bool,
    mix: bool,
    heat: u8,
    /// The heat governor holds background work: it stays so a while after the heat falls.
    held: bool,
    playing: bool,
    away: bool,
    charging: bool,
    /// The first song has not yet played a few seconds steadily: the sound is still settling in.
    early: bool,
}

/// What the DJ asked of the pass: nothing, maps now past every hold but a warm phone, or past that too.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, PartialOrd, Ord)]
pub enum Push {
    #[default]
    None,
    Now,
    Warm,
}

/// How the pass may run now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rule {
    /// Not at all, for this reason.
    Stop(&'static str),
    /// On the little cores only, a minute's rest before each song unless pushed, with this reason.
    Small(&'static str),
    /// On the background cores.
    Free,
}

/// The heat at which nothing is mapped, however pushed: a map begun stops there anyway.
const HOT_STOP: u8 = 3;

/// The pass's rule: stops when warm, while a deck loads or a mix plays, and with the app off the screen unless
/// charging; keeps to the little cores while music plays. Pushed, only loading and heat stop it.
fn rule(n: Now, push: Push) -> Rule {
    let warm = match push {
        Push::None => n.held || n.heat >= HOLD_HEAT,
        Push::Now => n.heat >= djsugar_engine::background::HOT,
        Push::Warm => false,
    };
    if n.heat >= HOT_STOP {
        Rule::Stop("the phone is hot")
    } else if warm {
        Rule::Stop("the phone is warm")
    } else if n.loading {
        Rule::Stop("a deck is loading")
    } else if push != Push::None {
        if n.playing { Rule::Small("music is playing") } else { Rule::Free }
    } else if n.mix {
        Rule::Stop("a mix is under way")
    } else if n.early {
        Rule::Stop("the first song has not yet played 30 s steadily")
    } else if n.away && !n.charging {
        Rule::Stop("the app is off the screen and the phone is not charging")
    } else if n.playing {
        Rule::Small("music is playing")
    } else {
        Rule::Free
    }
}

/// Whether the first song has played [`PLAYED_FIRST`] steadily; it stays so. Always so off a phone.
fn played_first() -> bool {
    static PLAYED: AtomicBool = AtomicBool::new(false);
    if !cfg!(target_os = "android") || PLAYED.load(Ordering::Relaxed) {
        return true;
    }
    let played = djsugar_engine::background::music_for().is_some_and(|p| p >= PLAYED_FIRST);
    PLAYED.store(played, Ordering::Relaxed);
    played
}

fn rule_now() -> Rule {
    use djsugar_engine::background as bg;
    let n = Now {
        loading: crate::estimate::loading(),
        mix: bg::mix_under_way(),
        heat: bg::heat(),
        held: bg::held_for_heat(),
        playing: bg::playing(),
        away: bg::away(),
        charging: bg::charging(),
        early: !played_first(),
    };
    rule(n, pushed())
}

fn pushed() -> Push {
    match pass().push.load(Ordering::Relaxed) {
        0 => Push::None,
        1 => Push::Now,
        _ => Push::Warm,
    }
}

/// Says when the rule changes, at most once a minute: a change in between is said when the minute is up.
struct Said {
    last: Option<Rule>,
    at: Option<std::time::Instant>,
}

impl Said {
    /// The line to log for `r` at `now`, if one is due.
    fn line(&mut self, r: Rule, now: std::time::Instant) -> Option<String> {
        if self.last == Some(r) || self.at.is_some_and(|t| now.duration_since(t).as_secs() < 60) {
            return None;
        }
        let first = self.last.is_none();
        self.last = Some(r);
        if first && r == Rule::Free {
            return None;
        }
        self.at = Some(now);
        Some(match r {
            Rule::Stop(why) => format!("song maps stop: {why}"),
            Rule::Small(why) => format!("song maps go on, one a minute on the little cores: {why}"),
            Rule::Free => "song maps go on at full pace".to_string(),
        })
    }
}

struct Pass {
    maps: Mutex<HashMap<PathBuf, Arc<SongMap>>>,
    queue: Mutex<VecDeque<PathBuf>>,
    wake: Condvar,
    wanted: AtomicUsize,
    done: AtomicUsize,
    started: AtomicBool,
    /// Files the pass tried and could not map, so they are not asked for again and again.
    tried: Mutex<HashSet<PathBuf>>,
    /// The DJ's [`Push`], as a number; let go when nothing waits.
    push: AtomicU8,
    /// The song being mapped, and the rule the pass last met (None while nothing waits).
    doing: Mutex<Option<PathBuf>>,
    met: Mutex<Option<Rule>>,
    /// Songs made by the pass and the ms they took, for how long the rest will take.
    made: AtomicU64,
    made_ms: AtomicU64,
}

fn pass() -> &'static Pass {
    static P: OnceLock<Pass> = OnceLock::new();
    P.get_or_init(|| Pass {
        maps: Mutex::new(HashMap::new()),
        queue: Mutex::new(VecDeque::new()),
        wake: Condvar::new(),
        wanted: AtomicUsize::new(0),
        done: AtomicUsize::new(0),
        started: AtomicBool::new(false),
        tried: Mutex::new(HashSet::new()),
        push: AtomicU8::new(0),
        doing: Mutex::new(None),
        met: Mutex::new(None),
        made: AtomicU64::new(0),
        made_ms: AtomicU64::new(0),
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The map of a song's file if it is made: a lookup, cheap enough for every frame.
pub fn get(path: &Path) -> Option<Arc<SongMap>> {
    lock(&pass().maps).get(path).cloned()
}

/// Songs mapped and songs asked for, for "N of M mapped".
pub fn progress() -> (usize, usize) {
    let p = pass();
    (p.done.load(Ordering::Relaxed), p.wanted.load(Ordering::Relaxed))
}

/// Asks for these songs to be mapped, the first first (the caller puts songs in a set and the newest added
/// ahead). Kept maps are read, not made again. Asking again replaces the order of what is still waiting.
pub fn want(paths: Vec<PathBuf>) {
    // Each file's age is read from the disk: on the screen's thread that held the first frames 830 ms at launch.
    let _ = std::thread::Builder::new().name("song-maps-order".into()).spawn(move || order(paths));
}

fn order(mut paths: Vec<PathBuf>) {
    // Newest files first: what was just added is what a set is being made of.
    let age = |x: &PathBuf| std::fs::metadata(x).and_then(|m| m.modified()).ok();
    paths.sort_by_cached_key(|x| std::cmp::Reverse(age(x)));
    let p = pass();
    let known = lock(&p.maps);
    let fresh: VecDeque<PathBuf> = paths.iter().filter(|x| !known.contains_key(*x)).cloned().collect();
    p.wanted.store(paths.len(), Ordering::Relaxed);
    p.done.store(paths.len() - fresh.len(), Ordering::Relaxed);
    drop(known);
    *lock(&p.queue) = fresh;
    start(p);
}

/// Wakes the pass, starting it the first time.
fn start(p: &'static Pass) {
    p.wake.notify_one();
    if !p.started.swap(true, Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("song-maps".into()).spawn(work);
    }
}

/// Asks for the songs among these that no pass has seen to be mapped after those waiting: a song whose file came
/// after the library's look, as an online song kept on the phone does, is listed in Prepare and mapped like any.
pub fn also<'a>(paths: impl Iterator<Item = &'a Path>) {
    let p = pass();
    let fresh = {
        let (known, mut q) = (lock(&p.maps), lock(&p.queue));
        let fresh = unseen(paths, &known, &q, &lock(&p.tried));
        q.extend(fresh.iter().cloned());
        fresh.len()
    };
    if fresh == 0 {
        return;
    }
    p.wanted.fetch_add(fresh, Ordering::Relaxed);
    crate::log::note(&format!("song maps: {fresh} more asked for, songs that came after the library's look"));
    start(p);
}

/// The paths neither mapped, nor waiting, nor tried already (a file that would not map is not asked for again).
fn unseen<'a>(
    paths: impl Iterator<Item = &'a Path>,
    known: &HashMap<PathBuf, Arc<SongMap>>,
    queue: &VecDeque<PathBuf>,
    tried: &HashSet<PathBuf>,
) -> Vec<PathBuf> {
    let waiting: HashSet<&Path> = queue.iter().map(PathBuf::as_path).collect();
    let mut fresh: Vec<PathBuf> = Vec::new();
    for x in paths {
        if !known.contains_key(x) && !waiting.contains(x) && !tried.contains(x) && !fresh.iter().any(|f| f == x) {
            fresh.push(x.to_path_buf());
        }
    }
    fresh
}

/// Puts one song at the front, for a song just put into a set or opened in Prepare.
pub fn first(path: &Path) {
    let p = pass();
    if lock(&p.maps).contains_key(path) {
        return;
    }
    let mut q = lock(&p.queue);
    q.retain(|x| x != path);
    q.push_front(path.to_path_buf());
    p.wake.notify_one();
}

/// The DJ's "map now": these songs go to the front and the pass is pushed past its holds (see [`rule`]) until
/// nothing waits; with none given, what waits is pushed. Mapped songs are left as they are.
pub fn now(paths: &[PathBuf], push: Push) {
    let p = pass();
    let (fresh, waiting) = {
        let (known, mut q, mut tried) = (lock(&p.maps), lock(&p.queue), lock(&p.tried));
        // A song this finder refused stays refused: asked again it would only be counted refused again.
        let fresh: Vec<&PathBuf> =
            paths.iter().filter(|x| !known.contains_key(*x) && !songmap::refused(&on_disk((*x).clone()))).collect();
        for x in &fresh {
            // A song tried before was counted done; one never seen was never counted.
            if tried.remove(*x) {
                if p.done.load(Ordering::Relaxed) > 0 {
                    p.done.fetch_sub(1, Ordering::Relaxed);
                }
            } else if !q.contains(x) {
                p.wanted.fetch_add(1, Ordering::Relaxed);
            }
        }
        q.retain(|x| !fresh.contains(&x));
        for x in fresh.iter().rev() {
            q.push_front((*x).clone());
        }
        (fresh.len(), q.len())
    };
    if waiting > 0 && push != Push::None {
        p.push.fetch_max(push as u8, Ordering::Relaxed);
        crate::log::note(&format!(
            "song maps: {fresh} more asked for now by the DJ, {waiting} waiting, pushed {push:?}"
        ));
    }
    start(p);
}

/// "Map again": the kept map is thrown away and a fresh one made first, pushed as [`now`] is.
pub fn again(path: &Path) {
    let p = pass();
    if let Some(kept) = songmap::kept_at(&on_disk(path.to_path_buf())) {
        let _ = std::fs::remove_file(&kept);
        let _ = std::fs::remove_file(kept.with_extension("refused"));
    }
    if lock(&p.maps).remove(path).is_some() {
        // Counted done, and so tried: [`now`] counts it again.
        lock(&p.tried).insert(path.to_path_buf());
    }
    now(&[path.to_path_buf()], Push::Now);
}

/// A song's file dropped from the library (a TIDAL save that was another song): its map, and its place in the
/// queue, go with it.
pub fn forget(path: &Path) {
    let p = pass();
    lock(&p.queue).retain(|x| x != path);
    lock(&p.maps).remove(path);
    lock(&p.tried).insert(path.to_path_buf());
}

/// Lets the pass keep to its own rule again.
pub fn calm() {
    pass().push.store(0, Ordering::Relaxed);
    pass().wake.notify_one();
}

/// What the pass is doing, for the jobs strip.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub waiting: usize,
    pub doing: Option<PathBuf>,
    /// The rule last met, None while nothing waits.
    pub rule: Option<Rule>,
    pub push: Push,
    /// The ms a song has taken on average here, once one was made.
    pub each_ms: Option<u64>,
}

impl Status {
    /// How long the songs waiting will take at the pace now; None while held or before a song was timed.
    pub fn eta(&self) -> Option<std::time::Duration> {
        let each = self.each_ms?;
        let rest = match self.rule? {
            Rule::Stop(_) => return None,
            Rule::Small(_) if self.push == Push::None => PLAYING_REST.as_millis() as u64,
            _ => 0,
        };
        Some(std::time::Duration::from_millis((each + rest) * self.waiting as u64))
    }
}

pub fn status() -> Status {
    let p = pass();
    let made = p.made.load(Ordering::Relaxed);
    Status {
        waiting: lock(&p.queue).len(),
        doing: lock(&p.doing).clone(),
        rule: *lock(&p.met),
        push: pushed(),
        each_ms: (made > 0).then(|| p.made_ms.load(Ordering::Relaxed) / made),
    }
}

fn work() {
    djsugar_engine::background::lower_priority();
    let p = pass();
    let mut pace = djsugar_engine::background::Pace::new("song maps");
    let (mut made, mut read, mut refused, mut ms) = (0u32, 0u32, 0u32, 0u128);
    let mut said = Said { last: None, at: None };
    loop {
        let path = {
            let mut q = lock(&p.queue);
            loop {
                if let Some(x) = q.pop_front() {
                    break x;
                }
                if made + read + refused > 0 {
                    crate::log::note(&end_line(made, ms, read, refused));
                    (made, read, refused, ms) = (0, 0, 0, 0);
                }
                *lock(&p.met) = None;
                p.push.store(0, Ordering::Relaxed);
                q = p.wake.wait(q).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let file = on_disk(path.clone());
        let map = match songmap::kept(&file) {
            Some(m) => {
                read += 1;
                Some(m)
            }
            None if songmap::refused(&file) => {
                lock(&p.tried).insert(path.clone());
                refused += 1;
                None
            }
            None => {
                // The rule is asked again every half second while it stops the pass; a share of the time below.
                let small = loop {
                    let r = rule_now();
                    *lock(&p.met) = Some(r);
                    if let Some(line) = said.line(r, std::time::Instant::now()) {
                        crate::log::note(&line);
                    }
                    match r {
                        Rule::Stop(_) => std::thread::sleep(std::time::Duration::from_millis(500)),
                        Rule::Small(_) => break true,
                        Rule::Free => break false,
                    }
                };
                djsugar_engine::background::keep_to_heat_cores(u8::from(small));
                // While music plays a map took 38 to 58 % of a core with a 2 s rest: one song, then a minute's
                // rest, cut short once nothing plays.
                if small && pushed() == Push::None {
                    let rested = std::time::Instant::now();
                    while rested.elapsed() < PLAYING_REST && rule_now() != Rule::Free && pushed() == Push::None {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                }
                pace.between(false, || true);
                // A song's AAC let go for its opus while it waited is mapped from the opus.
                let file = djsugar_engine::cache::replaced(&on_disk(path.clone()));
                // A song still coming is mapped once its file is whole: asked before, it was not there yet.
                if coming(&file) {
                    lock(&p.queue).push_back(path);
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    continue;
                }
                // A file gone, as a TIDAL save dropped for being another song, is not mapped: there is nothing to read.
                if !file.is_file() {
                    lock(&p.tried).insert(path);
                    refused += 1;
                    continue;
                }
                // Song by song, after any work for a song heard: one heavy job at a time on a phone.
                let _turn = djsugar_engine::background::turn(djsugar_engine::background::Work::Maps);
                let t = std::time::Instant::now();
                *lock(&p.doing) = Some(path.clone());
                // A map begun stops only when hot (heat 3): stopped, it is lost until the next launch.
                let made_now = songmap::map_file(&file, || djsugar_engine::background::heat() < HOT_STOP);
                // A codec the streaming decoder lacks (FLAC or ALAC in MP4, Dolby) is read whole by the one the
                // decks use, which hands what it cannot read to the phone's own decoders.
                let made_now = match made_now {
                    Err(e) if e.contains("unsupported") => sugar_decode::file(&file)
                        .map_err(|why| format!("{e}; read whole: {why}"))
                        .and_then(|t| songmap::map_frames(&file, t.rate, &t.frames)),
                    made => made,
                };
                *lock(&p.doing) = None;
                match made_now {
                    Ok(m) => {
                        let grid = djsugar_engine::cache::load(&path).is_some_and(|a| a.bpm > 0.0);
                        crate::log::note(&format!(
                            "song map of {} made in {} ms for a {:.0} s song, its beats {}, on the CPU",
                            file.display(),
                            t.elapsed().as_millis(),
                            m.duration,
                            if grid { "from the kept Beat This! grid" } else { "found by the map's own tempo finder" }
                        ));
                        songmap::keep(&file, &m);
                        p.made.fetch_add(1, Ordering::Relaxed);
                        p.made_ms.fetch_add(t.elapsed().as_millis() as u64, Ordering::Relaxed);
                        made += 1;
                        ms += t.elapsed().as_millis();
                        Some(m)
                    }
                    Err(e) => {
                        crate::log::note(&format!("song map of {} not made: {e}", file.display()));
                        // A sound this decoder cannot read fails the same way every time.
                        if e == songmap::REFUSED || e.contains("unsupported") {
                            songmap::refuse(&file);
                            refused += 1;
                        }
                        lock(&p.tried).insert(path.clone());
                        None
                    }
                }
            }
        };
        if let Some(m) = map {
            lock(&p.maps).insert(path, Arc::new(m));
        }
        p.done.fetch_add(1, Ordering::Relaxed);
    }
}

/// Whether `file` is not yet there but a download of it is under way, under any ending.
fn coming(file: &Path) -> bool {
    !file.is_file()
        && file.parent().zip(file.file_stem().and_then(|s| s.to_str())).is_some_and(|(dir, stem)| {
            sugar_net::growing::named(dir, stem).is_some() || sugar_net::growing::under_way(dir, stem)
        })
}

/// The pass's end line: songs made, the seconds they took, those read as kept, and those that would not map.
fn end_line(made: u32, ms: u128, kept: u32, refused: u32) -> String {
    format!("{made} songs mapped in {} s, {kept} skipped, {refused} refused", ms.div_ceil(1000))
}

/// Whether the pass has this song waiting first, or took it first: another test may have woken the pass.
#[cfg(test)]
pub fn is_first(path: &Path) -> bool {
    let p = pass();
    if lock(&p.queue).front().is_some_and(|x| x == path) {
        return true;
    }
    let waits = |p: &Pass| lock(&p.queue).iter().any(|x| x == path);
    (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        !waits(p) && (lock(&p.tried).contains(path) || lock(&p.maps).contains_key(path))
    })
}

/// Puts a made map in, as the pass does.
#[cfg(test)]
pub fn put(path: &Path, map: SongMap) {
    lock(&pass().maps).insert(path.to_path_buf(), Arc::new(map));
}

/// The file a song's map is made of: a streamed song is named for its opus file before it comes, and may have
/// come as AAC instead, kept beside it under the same name.
fn on_disk(path: std::path::PathBuf) -> std::path::PathBuf {
    if path.is_file() {
        return path;
    }
    ["webm", "m4a", "aac"].iter().map(|e| path.with_extension(e)).find(|p| p.is_file()).unwrap_or(path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pass_keeps_off_a_busy_or_warm_phone() {
        use super::{Now, Push, Rule};
        let rule = |n| super::rule(n, Push::None);
        let n = Now::default();
        assert_eq!(rule(n), Rule::Free, "cool, quiet and on the screen: full pace");
        assert_eq!(rule(Now { heat: 2, ..n }), Rule::Stop("the phone is warm"));
        assert_eq!(rule(Now { heat: 1, ..n }), Rule::Stop("the phone is warm"), "maps wait from heat 1");
        assert_eq!(rule(Now { held: true, ..n }), Rule::Stop("the phone is warm"), "held for heat: waits");
        assert_eq!(rule(Now { mix: true, ..n }), Rule::Stop("a mix is under way"));
        assert_eq!(rule(Now { loading: true, ..n }), Rule::Stop("a deck is loading"));
        assert_eq!(rule(Now { playing: true, ..n }), Rule::Small("music is playing"), "music: little cores");
        assert!(matches!(rule(Now { early: true, ..n }), Rule::Stop(_)), "before the first song played 30 s: none");
        assert!(matches!(rule(Now { early: true, loading: true, ..n }), Rule::Stop(_)));
        assert!(matches!(rule(Now { away: true, ..n }), Rule::Stop(_)), "off the screen, not charging: stop");
        assert_eq!(rule(Now { away: true, charging: true, ..n }), Rule::Free, "off the screen on a charger: on");
        assert!(matches!(rule(Now { heat: 3, charging: true, away: true, ..n }), Rule::Stop(_)));
    }

    #[test]
    fn map_now_goes_past_the_soft_holds_but_not_past_heat_unless_told() {
        use super::{Now, Push, Rule, rule};
        let n = Now { early: true, mix: true, away: true, held: true, heat: 1, ..Now::default() };
        assert!(matches!(rule(n, Push::None), Rule::Stop(_)));
        assert_eq!(rule(n, Push::Now), Rule::Free, "pushed: the first song, the mix and heat 1 wait no more");
        assert_eq!(rule(Now { heat: 2, ..n }, Push::Now), Rule::Stop("the phone is warm"), "heat 2 still holds");
        assert_eq!(rule(Now { heat: 2, ..n }, Push::Warm), Rule::Free, "the DJ said: map anyway");
        assert_eq!(rule(Now { heat: 3, ..n }, Push::Warm), Rule::Stop("the phone is hot"), "never when hot");
        assert_eq!(rule(Now { playing: true, ..n }, Push::Now), Rule::Small("music is playing"));
        assert_eq!(rule(Now { loading: true, ..n }, Push::Warm), Rule::Stop("a deck is loading"));
    }

    #[test]
    fn the_time_left_counts_the_rest_while_music_plays() {
        use super::{Push, Rule, Status};
        let st = Status { waiting: 3, each_ms: Some(2000), rule: Some(Rule::Free), ..Status::default() };
        assert_eq!(st.eta(), Some(std::time::Duration::from_secs(6)));
        let slow = Status { rule: Some(Rule::Small("x")), ..st.clone() };
        assert_eq!(slow.eta(), Some(std::time::Duration::from_secs(186)), "a minute's rest each");
        assert_eq!(Status { push: Push::Now, ..slow }.eta(), Some(std::time::Duration::from_secs(6)));
        assert_eq!(Status { rule: Some(Rule::Stop("x")), ..st.clone() }.eta(), None, "held: no time said");
        assert_eq!(Status { each_ms: None, ..st }.eta(), None);
    }

    #[test]
    fn map_again_throws_the_kept_map_away_and_puts_the_song_first() {
        let path = std::path::PathBuf::from("/nowhere/map-again.mp3");
        super::put(&path, djsugar_engine::songmap::SongMap::guess(120.0, None, 200.0));
        super::again(&path);
        assert!(super::get(&path).is_none(), "the old map is gone, a fresh one asked for");
    }

    #[test]
    fn the_rule_is_said_once_a_change_and_at_most_once_a_minute() {
        use super::{Rule, Said};
        use std::time::{Duration, Instant};
        let t = Instant::now();
        let mut s = Said { last: None, at: None };
        assert_eq!(s.line(Rule::Free, t), None, "a pass that starts free says nothing");
        assert!(s.line(Rule::Stop("x"), t).is_some_and(|l| l.contains("stop: x")));
        assert_eq!(s.line(Rule::Stop("x"), t + Duration::from_secs(90)), None, "no change, no line");
        let mut s = Said { last: None, at: None };
        assert!(s.line(Rule::Stop("x"), t).is_some());
        assert_eq!(s.line(Rule::Free, t + Duration::from_secs(10)), None, "within the minute: held back");
        assert!(s.line(Rule::Free, t + Duration::from_secs(61)).is_some(), "said when the minute is up");
    }

    #[test]
    fn the_end_line_counts_songs_seconds_skips_and_refusals() {
        assert_eq!(super::end_line(3, 4500, 700, 2), "3 songs mapped in 5 s, 700 skipped, 2 refused");
    }

    #[test]
    fn a_song_still_coming_is_not_mapped_before_its_file_is_there() {
        // As in the owner's log: "song map of .../ug-7aIuPDgk.webm not made: No such file".
        use super::coming;
        let dir = std::path::Path::new("/still-coming-test");
        let file = dir.join("ug-7aIuPDgk.webm");
        assert!(!coming(&file), "nothing under way: mapped, and told why not");
        let song = sugar_net::growing::fetching(dir, "ug-7aIuPDgk");
        assert!(coming(&file));
        drop(song);
        assert!(!coming(&file));
    }

    #[test]
    fn a_song_put_on_a_deck_is_mapped_first() {
        let path = std::path::PathBuf::from("/nowhere/map2-first.mp3");
        let mut s = crate::state::State::new(None, |_| None, None, 48_000);
        s.entries.push(crate::library::file(path.clone(), "first", "a", "m"));
        s.meta = vec![None; s.entries.len()];
        s.load_deck(1, s.entries.len() - 1);
        assert!(super::is_first(&path), "the deck's song goes to the front of the maps");
    }

    #[test]
    fn a_guessed_map_says_so_and_has_no_parts() {
        let m = djsugar_engine::songmap::SongMap::guess(124.0, None, 200.0);
        assert!(m.guessed && m.sections.is_empty() && m.doors.is_empty());
        assert!(m.energy > 40 && m.energy < 80);
    }

    #[test]
    fn a_song_listed_after_the_look_is_asked_for_once() {
        use super::*;
        let (a, b, c) = (PathBuf::from("/x/mapped.mp3"), PathBuf::from("/x/waiting.mp3"), PathBuf::from("/x/new.m4a"));
        let bad = PathBuf::from("/x/broken.mp3");
        let known = HashMap::from([(a.clone(), Arc::new(SongMap::guess(120.0, None, 200.0)))]);
        let queue = VecDeque::from([b.clone()]);
        let tried = HashSet::from([bad.clone()]);
        let listed = [&a, &b, &c, &c, &bad];
        let fresh = unseen(listed.iter().map(|x| x.as_path()), &known, &queue, &tried);
        assert_eq!(fresh, vec![c], "only the song no pass has seen, once");
    }

    #[test]
    fn a_streamed_song_named_for_its_opus_is_mapped_from_the_aac_that_came() {
        let dir = std::env::temp_dir().join(format!("djsugar-map-on-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let webm = dir.join("abcdefghijk.webm");
        assert_eq!(super::on_disk(webm.clone()), webm, "nothing there: asked as it is");
        std::fs::write(dir.join("abcdefghijk.m4a"), b"x").unwrap();
        assert_eq!(super::on_disk(webm.clone()), dir.join("abcdefghijk.m4a"));
        std::fs::write(&webm, b"x").unwrap();
        assert_eq!(super::on_disk(webm.clone()), webm, "the opus once it is here");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
