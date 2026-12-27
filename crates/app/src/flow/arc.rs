//! Flow's set-level brain: where the night is (warm-up, build, peak, release, a sing-along, a slow song) and what
//! the next one to five songs should aim for. The shape is learned from real DJ sets (Raveform, see docs/flow.md)
//! and bent by the owner's own sessions and by how the room answers; there are no per-country rules.

/// Points along a set, from its first to its last song.
pub const BINS: usize = 20;

/// Energy over the set (loudness and onset density), 0 its lowest point to 1 its highest: the median of 215
/// Raveform mixes measured from their audio, smoothed. A short warm-up, a dip mid-set, the top after it, a wind-down.
pub const SET_ENERGY: [f32; BINS] = [
    0.0, 0.61, 0.88, 0.95, 0.93, 0.92, 0.94, 0.92, 0.88, 0.82, 0.81, 0.94, 1.0, 0.93, 0.88, 0.88, 0.88, 0.86, 0.82,
    0.65,
];
/// Tempo over the set in BPM from the set's median, the mean of 4,245 Raveform beat grids.
pub const SET_TEMPO: [f32; BINS] = [
    -1.62, -1.59, -1.33, -1.09, -0.86, -0.73, -0.55, -0.39, -0.22, -0.15, 0.15, 0.18, 0.28, 0.34, 0.55, 0.68, 0.8,
    0.89, 0.86, 0.74,
];
/// How much likelier a widely played track is at each tenth of a set than on average (Raveform, 78,344 plays).
pub const KNOWN_LIFT: [f32; 10] = [0.909, 0.955, 0.981, 1.015, 1.005, 1.03, 1.061, 1.082, 0.965, 1.01];
/// Tempo steps between neighbouring twentieths of a set: the median and the 90th percentile, in BPM.
pub const TEMPO_STEP: (f32, f32) = (0.1, 1.27);
/// Songs between two widely known ones, the median in real sets.
pub const KNOWN_GAP: f32 = 2.0;
/// Songs held near the top before a step down, the median in the measured mixes was 1 to 2 (p75 2).
pub const PEAK_RUN: f32 = 2.0;

/// What a coming song is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The opening: room to breathe, nothing big yet.
    Warmup,
    /// Climbing toward a peak.
    Build,
    /// The top of the arc.
    Peak,
    /// A song everyone knows and sings.
    SingAlong,
    /// A step down after a peak, to rebuild from.
    Release,
    /// A slow song: the room rests or pairs up.
    Slow,
    /// The last songs.
    Close,
}

/// One song as it went in this session.
#[derive(Clone, Copy, Debug, Default)]
pub struct Played {
    /// Seconds from the start of the session when it began.
    pub at: f32,
    pub energy: f32,
    pub bpm: f32,
    /// How far its style was from the one before, 0 the same to 1 another world, as the ranker measures it.
    pub turn: f32,
    /// How widely known it is and how much it is sung, each 0 to 1 (see `audience`).
    pub known: f32,
    pub sung: f32,
    /// The room's answer: skipped -1, kept 0.3, liked 1, a volume move ±0.3, summed; 0 while it plays.
    pub answer: f32,
}

/// Where and when the session is.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    /// A party (dancing, a crowd) rather than listening.
    pub party: bool,
    /// The local hour, 0 to 24.
    pub hour: f32,
    /// Seconds since the session began.
    pub now: f32,
    /// The length asked for, in minutes, if any.
    pub planned: Option<f32>,
    /// Party mode's room sensing (motion and loudness), -1 to 1, 0 when not sensed.
    pub room: f32,
}

impl Default for Context {
    fn default() -> Self {
        Self { party: false, hour: 20.0, now: 0.0, planned: None, room: 0.0 }
    }
}

/// What the next song should aim for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub slot: Slot,
    /// Energy, 0 to 1, and how far from it is still fine.
    pub energy: f32,
    pub spread: f32,
    /// The tempo range in BPM; half and double time count as in range.
    pub bpm: (f32, f32),
    /// How far its style may turn from the songs before, 0 to 1 (as [`Played::turn`]).
    pub drift: f32,
    /// How much a widely known, sung song is wanted here, 0 to 1.
    pub sing: f32,
    /// Where in the set it falls, 0 to 1.
    pub at: f32,
}

/// What the owner's past sessions taught, kept between sessions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    /// Typical session length in minutes, party and listening.
    pub party_minutes: f32,
    pub listen_minutes: f32,
    /// A correction to the energy arc per fifth of a set, learned from which songs were kept or skipped.
    pub bend: [f32; 5],
    /// Energy kept at each six-hour stretch of the day (night, morning, afternoon, evening), and its weight.
    pub by_hour: [f32; 4],
    pub hour_weight: [f32; 4],
    /// How many songs the owner keeps near the top before a release.
    pub peak_run: f32,
    /// Sessions learned from.
    pub sessions: u32,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            party_minutes: 180.0,
            listen_minutes: 60.0,
            bend: [0.0; 5],
            by_hour: [0.5; 4],
            hour_weight: [0.0; 4],
            peak_run: PEAK_RUN,
            sessions: 0,
        }
    }
}

/// How fast a profile follows a new session.
const LEARN: f32 = 0.2;

fn lerp(t: &[f32], x: f32) -> f32 {
    let f = x.clamp(0.0, 1.0) * (t.len() - 1) as f32;
    let i = (f as usize).min(t.len() - 2);
    t[i] + (t[i + 1] - t[i]) * (f - i as f32)
}

fn quarter(hour: f32) -> usize {
    (hour.rem_euclid(24.0) / 6.0) as usize % 4
}

impl Profile {
    /// Learn from a finished session: its length, the energy the owner kept at each point and hour, and how long
    /// the top was held before a song was skipped.
    pub fn learn(&mut self, songs: &[Played], c: &Context) {
        if songs.len() < 3 {
            return;
        }
        let minutes = c.now.max(songs.last().map_or(0.0, |s| s.at)) / 60.0;
        let len = if c.party { &mut self.party_minutes } else { &mut self.listen_minutes };
        *len += LEARN * (minutes.clamp(15.0, 600.0) - *len);
        let plan = Plan::new(self, c, songs);
        for s in songs {
            let at = (s.at / 60.0 / minutes.max(1.0)).min(1.0);
            let want = plan.energy_at(at);
            // A kept song pulls the arc toward its energy there, a skipped one pushes it away.
            let pull = if s.answer < 0.0 { -0.5 } else { s.answer.min(1.0) };
            let b = ((at * 5.0) as usize).min(4);
            self.bend[b] = (self.bend[b] + LEARN * 0.5 * pull * (s.energy - want)).clamp(-0.3, 0.3);
            if s.answer >= 0.0 {
                let q = quarter(c.hour - (c.now - s.at) / 3600.0);
                self.hour_weight[q] += 1.0;
                self.by_hour[q] += (s.energy - self.by_hour[q]) / self.hour_weight[q].min(20.0);
            }
        }
        // The top held: runs of songs near the session's top, and whether the run ended in a skip.
        let top = songs.iter().map(|s| s.energy).fold(0.0, f32::max) - 0.1;
        // A run cut by a skip says one song less; a run the room stayed with to its end says it can be that long.
        let mut run = 0.0f32;
        for s in songs {
            if s.energy < top {
                if run >= 2.0 {
                    self.peak_run += LEARN * (run - self.peak_run).max(0.0);
                }
                run = 0.0;
            } else if s.answer < 0.0 {
                self.peak_run += LEARN * (run.max(1.0) - self.peak_run);
                run = 0.0;
            } else {
                run += 1.0;
            }
        }
        self.peak_run = self.peak_run.clamp(1.0, 8.0);
        self.sessions += 1;
    }

    /// One line to keep between sessions; see [`Profile::from_line`].
    pub fn to_line(self) -> String {
        let mut v = vec![self.party_minutes, self.listen_minutes, self.peak_run, self.sessions as f32];
        v.extend(self.bend);
        v.extend(self.by_hour);
        v.extend(self.hour_weight);
        v.iter().map(|x| format!("{x:.4}")).collect::<Vec<_>>().join(" ")
    }

    pub fn from_line(line: &str) -> Option<Self> {
        let v: Vec<f32> = line.split_whitespace().map(str::parse).collect::<Result<_, _>>().ok()?;
        if v.len() != 17 || v.iter().any(|x| !x.is_finite()) {
            return None;
        }
        let mut p = Self { party_minutes: v[0], listen_minutes: v[1], peak_run: v[2], ..Self::default() };
        p.sessions = v[3] as u32;
        p.bend.copy_from_slice(&v[4..9]);
        p.by_hour.copy_from_slice(&v[9..13]);
        p.hour_weight.copy_from_slice(&v[13..17]);
        Some(p)
    }
}

/// A session's arc, read from its songs so far.
struct Plan {
    /// The energy range the arc is drawn in.
    low: f32,
    high: f32,
    /// Expected length in seconds.
    length: f32,
    bend: [f32; 5],
    party: bool,
}

impl Plan {
    fn new(p: &Profile, c: &Context, songs: &[Played]) -> Self {
        let mut length = c.planned.unwrap_or(if c.party { p.party_minutes } else { p.listen_minutes }) * 60.0;
        // Past the expected end while the room still answers, the night goes on: keep a fifth more ahead.
        if c.now > length * 0.9 {
            length = c.now / 0.85;
        }
        let q = quarter(c.hour);
        let hour = if p.hour_weight[q] > 2.0 { p.by_hour[q] } else { 0.55 };
        // A party spans the room's full range, listening a narrower band around the owner's usual energy.
        let (mut low, mut high) = if c.party { (0.35, 0.95) } else { (hour - 0.2, hour + 0.15) };
        let kept: Vec<f32> = songs.iter().filter(|s| s.answer >= 0.0).map(|s| s.energy).collect();
        if kept.len() >= 4 {
            let mean = kept.iter().sum::<f32>() / kept.len() as f32;
            let mid = (low + high) / 2.0;
            low += 0.5 * (mean - mid);
            high += 0.5 * (mean - mid);
        }
        Self {
            low: low.clamp(0.0, 0.8),
            high: high.clamp(0.3, 1.0),
            length: length.max(600.0),
            bend: p.bend,
            party: c.party,
        }
    }

    fn energy_at(&self, at: f32) -> f32 {
        let shape = lerp(&SET_ENERGY, at);
        (self.low + (self.high - self.low) * shape + lerp(&self.bend, at)).clamp(0.0, 1.0)
    }
}

/// The room's recent answer, -1 to 1, the newest songs weighing most, with party sensing added.
pub fn mood(songs: &[Played], c: &Context) -> f32 {
    let mut w = 1.0;
    let (mut sum, mut total) = (0.0, 0.0);
    for s in songs.iter().rev().take(6) {
        sum += w * s.answer.clamp(-1.0, 1.0);
        total += w;
        w *= 0.6;
    }
    let heard = if total > 0.0 { sum / total } else { 0.0 };
    (heard + 0.5 * c.room).clamp(-1.0, 1.0)
}

/// Whether the room wants more energy (> 0) or less (< 0): the answers to the last steps up and down.
fn lean(songs: &[Played]) -> f32 {
    let mut l = 0.0;
    for w in songs.windows(2).rev().take(5) {
        let step = w[1].energy - w[0].energy;
        if step.abs() > 0.05 && w[1].answer != 0.0 {
            l += step.signum() * w[1].answer.clamp(-1.0, 1.0);
        }
    }
    (l / 3.0).clamp(-1.0, 1.0)
}

/// The targets for the next `n` songs (one to five), from the songs so far, the context and the profile.
pub fn next(songs: &[Played], c: &Context, p: &Profile, n: usize) -> Vec<Target> {
    let plan = Plan::new(p, c, songs);
    let song_len = typical_length(songs);
    let mood = mood(songs, c);
    let lean = lean(songs);
    let recent_bpm = median(songs.iter().rev().take(5).map(|s| s.bpm).filter(|b| *b > 0.0).collect());
    // How the room took this session's turns of style and its sung songs, -1 to 1, 0 before any.
    let took = |of: &dyn Fn(&Played) -> bool| {
        let a: Vec<f32> =
            songs.iter().filter(|s| of(s) && s.answer != 0.0).map(|s| s.answer.clamp(-1.0, 1.0)).collect();
        if a.is_empty() { 0.0 } else { a.iter().sum::<f32>() / a.len() as f32 }
    };
    let turns = took(&|s| s.turn > 0.5);
    let sung = took(&|s| s.sung > 0.5);
    let mut energies: Vec<f32> = songs.iter().map(|s| s.energy).collect();
    let mut since_known = songs.iter().rev().take_while(|s| s.known < 0.7).count() as f32;
    let mut out = Vec::new();
    for k in 0..n.clamp(1, 5) {
        let at = ((c.now + song_len * (k as f32 + 0.5)) / plan.length).min(1.0);
        let mut energy = plan.energy_at(at) + 0.12 * lean + 0.05 * mood;
        let last = energies.last().copied().unwrap_or(energy);
        // Energy moves in steps a room follows: a fifth of the range at most.
        energy = energy.clamp(last - 0.2, last + 0.15);
        let top = plan.high - 0.08;
        let held = energies.iter().rev().take_while(|e| **e >= top).count() as f32;
        let tired = mood < -0.3 && last >= top;
        let mut slot = if at < 0.15 {
            Slot::Warmup
        } else if at > 0.92 {
            Slot::Close
        } else if energy >= top {
            Slot::Peak
        } else {
            Slot::Build
        };
        if !matches!(slot, Slot::Warmup) && held > 0.0 && (held >= p.peak_run || tired) {
            // A release after the top was held long enough: a deeper one, a slow song, late in a long night.
            slot = if plan.party && at > 0.5 && held >= p.peak_run + 2.0 { Slot::Slow } else { Slot::Release };
            energy = last - if matches!(slot, Slot::Slow) { 0.35 } else { 0.2 };
        } else if !plan.party && mood < -0.5 && last > plan.low + 0.2 {
            slot = Slot::Release;
            energy = last - 0.15;
        }
        let lift = lerp(&KNOWN_LIFT, at);
        let due = (since_known / KNOWN_GAP).min(1.5);
        let mut sing =
            (0.3 * lift * due + if plan.party { 0.2 } else { 0.0 } - 0.2 * mood.min(0.0) + 0.2 * sung).clamp(0.0, 1.0);
        if matches!(slot, Slot::Peak | Slot::Build) && plan.party && due >= 1.0 && at > 0.3 && lift >= 1.0 {
            slot = Slot::SingAlong;
            sing = (sing + 0.4).min(1.0);
        }
        if matches!(slot, Slot::Close) {
            // The last songs: the best known, and a step down only when it is late and quiet.
            sing = sing.max(0.6);
        }
        let energy = energy.clamp(0.0, 1.0);
        let spread = match slot {
            Slot::Warmup => 0.15,
            Slot::Peak | Slot::SingAlong => 0.08,
            _ => 0.12,
        };
        let tempo_step = lerp(&SET_TEMPO, at) - lerp(&SET_TEMPO, (c.now / plan.length).min(1.0));
        let centre = if recent_bpm > 0.0 { recent_bpm + tempo_step } else { 0.0 };
        let width = TEMPO_STEP.1 * 3.0 * (1.0 + mood.min(0.0).abs());
        let bpm = match slot {
            _ if centre == 0.0 => (0.0, 0.0),
            Slot::Slow => (centre * 0.55, centre * 0.85),
            Slot::Release => (centre - 2.0 * width, centre + width * 0.5),
            _ => (centre - width, centre + width),
        };
        // Style holds while the room is with it, opens up when it turns away, and turns most at a release.
        let drift =
            (0.25 + 0.35 * (-mood).max(0.0) + if matches!(slot, Slot::Release | Slot::Slow) { 0.2 } else { 0.0 }
                - if matches!(slot, Slot::Peak) { 0.1 } else { 0.0 }
                + 0.15 * turns)
                .clamp(0.05, 1.0);
        out.push(Target { slot, energy, spread, bpm, drift, sing, at });
        energies.push(energy);
        since_known = if sing > 0.6 { 0.0 } else { since_known + 1.0 };
    }
    out
}

/// How well a song fits a target, 0 to 1: the ranker's arc term. An energy not yet analysed fits as one a
/// spread off would.
pub fn fit(t: &Target, energy: Option<f32>, bpm: f32, turn: f32, known: f32) -> f32 {
    let e = energy.map_or(UNHEARD, |e| (-((e - t.energy) / t.spread.max(0.02)).powi(2) / 2.0).exp());
    // A tempo not known is half a fit, never a full one.
    let b = if t.bpm.1 <= 0.0 {
        1.0
    } else if bpm <= 0.0 {
        0.5
    } else {
        let d = [bpm, bpm * 2.0, bpm / 2.0]
            .iter()
            .map(|x| if *x < t.bpm.0 { t.bpm.0 - x } else { (x - t.bpm.1).max(0.0) })
            .fold(f32::MAX, f32::min);
        (-d / 6.0).exp()
    };
    let s = if turn <= t.drift { 1.0 } else { (-(turn - t.drift) * 4.0).exp() };
    let k = 1.0 - t.sing * (1.0 - known.clamp(0.0, 1.0)) * 0.7;
    e * b * s * k
}

/// The energy fit of a song not yet analysed: a spread off the target.
const UNHEARD: f32 = 0.61;

fn typical_length(songs: &[Played]) -> f32 {
    let gaps: Vec<f32> = songs.windows(2).map(|w| w[1].at - w[0].at).filter(|g| *g > 30.0).collect();
    let m = median(gaps);
    if m > 0.0 { m } else { 210.0 }
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

// ---- The session as it plays ----

/// A gap between songs this long ends a session: it is learnt from and the next one starts afresh.
const SESSION_GAP: u64 = 40 * 60;
/// The file the profile is kept in, under the store.
const FILE: &str = "flow-arc-profile";

#[derive(Default)]
struct Live {
    songs: Vec<Played>,
    keys: Vec<String>,
    start: u64,
    last: u64,
    party: bool,
    profile: Option<Profile>,
}

fn live() -> std::sync::MutexGuard<'static, Live> {
    static L: std::sync::Mutex<Live> = std::sync::Mutex::new(Live {
        songs: Vec::new(),
        keys: Vec::new(),
        start: 0,
        last: 0,
        party: false,
        profile: None,
    });
    L.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn hour_now() -> f32 {
    ((secs() as i64 + crate::plays::local_offset()).rem_euclid(86_400)) as f32 / 3600.0
}

fn profile(l: &mut Live) -> &mut Profile {
    l.profile.get_or_insert_with(|| {
        let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join(FILE)).ok());
        text.as_deref().and_then(Profile::from_line).unwrap_or_default()
    })
}

/// A song began (or is known better now: the same `key` again updates it): its energy 0 to 1, tempo (0 not
/// known), how widely known and how sung it is.
pub fn began(key: &str, energy: f32, bpm: f32, known: f32, sung: f32) {
    let now = secs();
    let mut l = live();
    if l.last > 0 && now.saturating_sub(l.last) > SESSION_GAP {
        finish(&mut l, now);
    }
    if l.start == 0 {
        l.start = now;
    }
    l.last = now;
    if l.keys.last().is_some_and(|k| k == key) {
        if let Some(s) = l.songs.last_mut() {
            (s.energy, s.known, s.sung) = (energy, known.max(s.known), sung.max(s.sung));
            if bpm > 0.0 {
                s.bpm = bpm;
            }
        }
        return;
    }
    let at = now.saturating_sub(l.start) as f32;
    l.songs.push(Played { at, energy, bpm, turn: 0.0, known, sung, answer: 0.0 });
    l.keys.push(key.to_owned());
}

/// How far the song playing turned from the one before in style, 0 to 1, as the ranker measured it.
pub fn turned(turn: f32) {
    if let Some(s) = live().songs.last_mut() {
        s.turn = turn.clamp(0.0, 1.0);
    }
}

/// The room answered the song playing; see [`Played::answer`].
pub fn answered(how: f32) {
    if let Some(s) = live().songs.last_mut() {
        s.answer = (s.answer + how).clamp(-1.0, 1.0);
    }
}

/// Party mode on or off.
pub fn party(on: bool) {
    live().party = on;
}

/// The targets for the next `n` songs of the session playing; `room` is party mode's sensing, -1 to 1.
pub fn ahead(n: usize, room: f32) -> Vec<Target> {
    let mut l = live();
    let c = Context {
        party: l.party,
        hour: hour_now(),
        now: if l.start > 0 { secs().saturating_sub(l.start) as f32 } else { 0.0 },
        planned: None,
        room,
    };
    let p = *profile(&mut l);
    next(&l.songs, &c, &p, n)
}

/// Whether the next song is to lift the set: a build or a peak at or above the energy of the one playing.
pub fn lifts(room: f32) -> bool {
    let last = live().songs.last().map(|s| s.energy);
    let t = ahead(1, room)[0];
    matches!(t.slot, Slot::Build | Slot::Peak | Slot::SingAlong) && last.is_none_or(|e| t.energy >= e - 0.02)
}

/// Learns from the session that ended and keeps the profile.
fn finish(l: &mut Live, now: u64) {
    let c = Context {
        party: l.party,
        hour: hour_now() - now.saturating_sub(l.last) as f32 / 3600.0,
        now: l.last.saturating_sub(l.start) as f32,
        planned: None,
        room: 0.0,
    };
    let songs = std::mem::take(&mut l.songs);
    l.keys.clear();
    l.start = 0;
    let p = profile(l);
    p.learn(&songs, &c);
    let line = p.to_line();
    if let Some(d) = crate::store::dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join(FILE), line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(energies: &[f32], answer: f32) -> Vec<Played> {
        energies
            .iter()
            .enumerate()
            .map(|(i, e)| Played { at: i as f32 * 210.0, energy: *e, bpm: 124.0, answer, ..Played::default() })
            .collect()
    }

    fn party(now: f32) -> Context {
        Context { party: true, hour: 23.0, now, planned: Some(180.0), room: 0.0 }
    }

    #[test]
    fn learned_tables_rise_over_the_set() {
        const { assert!(SET_ENERGY[BINS - 1] > SET_ENERGY[0] && SET_TEMPO[15] > SET_TEMPO[0]) };
        const { assert!(KNOWN_LIFT[7] > KNOWN_LIFT[0]) };
    }

    #[test]
    fn an_hour_warms_up_builds_breathes_and_peaks_higher() {
        let p = Profile::default();
        let c = Context { party: false, hour: 20.0, now: 0.0, planned: Some(60.0), room: 0.0 };
        let plan = Plan::new(&p, &c, &[]);
        let e = |at: f32| plan.energy_at(at);
        let over = |lo: f32, hi: f32| (0..20).map(move |i| e(lo + (hi - lo) * i as f32 / 20.0));
        let first = over(0.1, 0.3).fold(0.0, f32::max);
        let breather = over(0.4, 0.55).fold(1.0, f32::min);
        let second = over(0.55, 0.75).fold(0.0, f32::max);
        assert!(e(0.0) < e(0.05) && e(0.05) < first, "warm-up then build");
        assert!(breather < first && second > first, "{first} {breather} {second}");
        let t = next(&set(&[0.5, 0.6], 0.3), &c, &p, 5);
        assert_eq!(t.len(), 5);
        assert!(t.windows(2).all(|w| w[1].at >= w[0].at));
    }

    #[test]
    fn an_unheard_energy_fits_less_than_the_target_and_more_than_far() {
        let t = next(&[], &party(600.0), &Profile::default(), 1)[0];
        let on = fit(&t, Some(t.energy), 0.0, 0.0, 1.0);
        let unheard = fit(&t, None, 0.0, 0.0, 1.0);
        let far = fit(&t, Some((t.energy + 0.5).min(1.0)), 0.0, 0.0, 1.0);
        assert!(on > unheard && unheard > far, "{on} {unheard} {far}");
    }

    #[test]
    fn opens_with_a_warmup_and_builds() {
        let p = Profile::default();
        let start = next(&[], &party(0.0), &p, 1)[0];
        assert_eq!(start.slot, Slot::Warmup);
        let songs = set(&[0.4, 0.45, 0.5, 0.55, 0.6, 0.62, 0.65, 0.66, 0.7, 0.72, 0.74, 0.75], 0.3);
        let mid = next(&songs, &party(12.0 * 210.0), &p, 3);
        assert_eq!(mid.len(), 3);
        assert!(mid[0].energy > start.energy, "{mid:?} {start:?}");
        assert!(mid.iter().all(|t| t.bpm.0 < 124.0 + 5.0 && t.bpm.1 > 124.0));
    }

    #[test]
    fn releases_after_the_top_is_held() {
        let p = Profile::default();
        let mut e = vec![0.5; 20];
        e.extend([0.95; 4]);
        let songs = set(&e, 0.3);
        let t = next(&songs, &party(24.0 * 210.0), &p, 1)[0];
        assert!(matches!(t.slot, Slot::Release | Slot::Slow), "{t:?}");
        assert!(t.energy < 0.9);
    }

    #[test]
    fn a_long_held_peak_late_gives_a_slow_song() {
        let p = Profile::default();
        let mut e = vec![0.6; 30];
        e.extend([0.95; 6]);
        let t = next(&set(&e, 0.3), &party(36.0 * 210.0), &p, 1)[0];
        assert_eq!(t.slot, Slot::Slow);
        assert!(t.bpm.1 < 124.0);
    }

    #[test]
    fn skips_on_steps_up_lower_the_aim() {
        let p = Profile::default();
        let base = [0.5, 0.55, 0.5, 0.6, 0.5, 0.65, 0.5, 0.7];
        let mut liked = set(&base, 0.3);
        let mut skipped = liked.clone();
        for (i, s) in skipped.iter_mut().enumerate() {
            s.answer = if i % 2 == 1 { -1.0 } else { 0.3 };
        }
        for (i, s) in liked.iter_mut().enumerate() {
            s.answer = if i % 2 == 1 { 1.0 } else { 0.3 };
        }
        let c = party(8.0 * 210.0);
        let up = next(&liked, &c, &p, 1)[0];
        let down = next(&skipped, &c, &p, 1)[0];
        assert!(down.energy < up.energy - 0.1, "{down:?} {up:?}");
        assert!(down.drift > up.drift);
    }

    #[test]
    fn sing_along_comes_due_in_a_party() {
        let p = Profile::default();
        let e: Vec<f32> = (0..30).map(|i| 0.5 + i as f32 * 0.01).collect();
        let t = next(&set(&e, 0.3), &party(30.0 * 210.0), &p, 3);
        assert!(t.iter().any(|t| t.slot == Slot::SingAlong), "{t:?}");
    }

    #[test]
    fn listening_stays_in_a_narrow_band() {
        let p = Profile::default();
        let c = Context { now: 30.0 * 60.0, ..Context::default() };
        let e = next(&set(&[0.5; 8], 0.3), &c, &p, 1)[0].energy;
        assert!((0.3..0.75).contains(&e), "{e}");
    }

    #[test]
    fn learns_session_length_and_bend() {
        let mut p = Profile::default();
        let mut songs = set(&[0.9; 12], 0.3);
        for s in songs.iter_mut().take(4) {
            s.answer = -1.0;
        }
        let c = Context { party: true, hour: 22.0, now: 12.0 * 210.0, planned: None, room: 0.0 };
        p.learn(&songs, &c);
        assert!(p.party_minutes < 180.0 && p.sessions == 1);
        assert!(p.bend[0] != 0.0 && p.bend.iter().any(|b| *b > 0.0), "{:?}", p.bend);
        let back = Profile::from_line(&p.to_line()).expect("round trip");
        assert!((back.party_minutes - p.party_minutes).abs() < 1e-3 && back.sessions == 1);
        assert!(Profile::from_line("1 2").is_none());
    }

    #[test]
    fn fit_prefers_the_target() {
        let t =
            Target { slot: Slot::Peak, energy: 0.9, spread: 0.08, bpm: (124.0, 128.0), drift: 0.2, sing: 0.0, at: 0.6 };
        assert!(fit(&t, Some(0.9), 126.0, 0.1, 0.0) > 0.9);
        assert!(fit(&t, Some(0.9), 63.0, 0.1, 0.0) > 0.9, "half time counts");
        assert!(fit(&t, Some(0.5), 126.0, 0.1, 0.0) < 0.1);
        assert!(fit(&t, Some(0.9), 140.0, 0.1, 0.0) < 0.2);
        assert!(fit(&t, Some(0.9), 126.0, 0.9, 0.0) < 0.1);
    }
}
