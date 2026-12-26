//! Flow's own parts on the pad studio: chords read from the song's chroma and key, groove and swing from its drum
//! onsets, and candidate pad actions (re-drum, bass or chords under a voice, bridge loop, riser, fill, interlude)
//! with features for the planner to weigh. Nothing here decides: Flow picks, and [`commands`] writes it.

use djsugar_engine::pad_seq::{MAX_LATE, MAX_LEN, PADS, PadCommand, Step};
use sugar_analysis::Key;

/// What the song gives the generator, all in seconds from the start of the song.
#[derive(Clone, Copy, Debug)]
pub struct Song<'a> {
    pub bpm: f64,
    /// Where the first bar starts.
    pub first: f64,
    pub key: Option<Key>,
    /// One 12-bin chroma (C first) per bar; may be empty.
    pub chroma: &'a [[f32; 12]],
    /// Onsets of the drum stem split by band: kick-like, snare-like, hat-like.
    pub low: &'a [f64],
    pub mid: &'a [f64],
    pub high: &'a [f64],
}

/// The song's feel over one bar of 16ths.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Groove {
    /// How often each band hits each 16th, 0 to 1 per bar.
    pub density: [[f32; 16]; 3],
    /// How late each 16th lands, in the engine's 256ths of a 16th (0 when early or on time).
    pub late: [u8; 16],
    /// The `[PadSeq] swing` that matches the off 16ths, 0 to 0.75.
    pub swing: f64,
}

/// What a part is for; the planner chooses which, when and whether.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Redrum,
    Bassline,
    Chords,
    BridgeLoop,
    Riser,
    Fill,
    Interlude,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Kick,
    Snare,
    Hat,
    Bass,
    Chord,
    Riser,
}

/// One pad's part: the bundled sample it plays and its lane.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub role: Role,
    /// Path under `res/samples/`.
    pub sample: &'static str,
    pub length: usize,
    pub steps: Vec<Step>,
}

/// Numbers the planner may weigh, each 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Features {
    /// How closely it follows the song's own groove and harmony.
    pub fit: f32,
    /// Hits per step over all lanes.
    pub density: f32,
    /// How far it strays from the song (the seed's variation).
    pub novelty: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub kind: Use,
    pub bars: usize,
    /// Bars before the target (a section change) at which it should start; 0 for at it.
    pub lead: usize,
    pub swing: f64,
    pub lanes: Vec<Lane>,
    pub features: Features,
}

/// The song's groove from its drum onsets, folded onto one bar.
pub fn groove(song: &Song) -> Groove {
    let mut g = Groove::default();
    let sixteenth = 15.0 / song.bpm.max(1.0);
    let mut offsets = [(0.0f64, 0u32); 16];
    let mut bars = 1.0f32;
    for (band, onsets) in [song.low, song.mid, song.high].into_iter().enumerate() {
        for &t in onsets {
            let pos = (t - song.first) / sixteenth;
            if pos < -0.5 {
                continue;
            }
            let near = pos.round();
            let step = (near as i64).rem_euclid(16) as usize;
            g.density[band][step] += 1.0;
            offsets[step].0 += pos - near;
            offsets[step].1 += 1;
            bars = bars.max((near / 16.0).floor() as f32 + 1.0);
        }
    }
    for row in &mut g.density {
        for d in row.iter_mut() {
            *d = (*d / bars).min(1.0);
        }
    }
    let mean = |s: usize| offsets[s].0 / f64::from(offsets[s].1.max(1));
    let avg = |from: usize| (from..16).step_by(2).map(&mean).sum::<f64>() / 8.0;
    g.swing = (avg(1) - avg(0)).clamp(0.0, 0.75);
    for (s, l) in g.late.iter_mut().enumerate() {
        // The swing already moves the odd steps; what is left is their push or drag.
        let own = mean(s) - if s % 2 == 1 { g.swing } else { 0.0 };
        *l = (own * 256.0).round().clamp(0.0, f64::from(MAX_LATE)) as u8;
    }
    g
}

const MAJOR: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
const MINOR: [u8; 7] = [0, 2, 3, 5, 7, 8, 10];

/// The triad on each scale degree of `key`, as pitch classes.
fn triads(key: Key) -> [[u8; 3]; 7] {
    let scale = if key.minor { MINOR } else { MAJOR };
    std::array::from_fn(|d| [0, 2, 4].map(|i| (key.tonic + scale[(d + i) % 7]) % 12))
}

/// The best-matching diatonic triad per bar, with how well it matched (0 to 1).
pub fn chords(song: &Song) -> Vec<([u8; 3], f32)> {
    let Some(key) = song.key else { return Vec::new() };
    let all = triads(key);
    song.chroma
        .iter()
        .map(|c| {
            let total = c.iter().sum::<f32>().max(1e-9);
            let score = |t: &[u8; 3]| t.iter().map(|&p| c[usize::from(p)]).sum::<f32>() / total;
            let best = all.iter().copied().max_by(|a, b| score(a).total_cmp(&score(b))).unwrap_or(all[0]);
            (best, score(&best))
        })
        .collect()
}

/// A small seeded generator: the same seed gives the same parts.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Bass samples, one every minor third: (path, MIDI note).
const SUB: [(&str, i32); 8] = [
    ("pack/bass/sub/sub-E1.ogg", 28),
    ("pack/bass/sub/sub-G1.ogg", 31),
    ("pack/bass/sub/sub-As1.ogg", 34),
    ("pack/bass/sub/sub-Cs2.ogg", 37),
    ("pack/bass/sub/sub-E2.ogg", 40),
    ("pack/bass/sub/sub-G2.ogg", 43),
    ("pack/bass/sub/sub-As2.ogg", 46),
    ("pack/bass/sub/sub-Cs3.ogg", 49),
];
/// FM piano around the middle, one every major third.
const KEYS: [(&str, i32); 6] = [
    ("pack/keys/fm-piano/fmpiano-c3-vl2.ogg", 48),
    ("pack/keys/fm-piano/fmpiano-e3-vl2.ogg", 52),
    ("pack/keys/fm-piano/fmpiano-g#3-vl2.ogg", 56),
    ("pack/keys/fm-piano/fmpiano-c4-vl2.ogg", 60),
    ("pack/keys/fm-piano/fmpiano-e4-vl2.ogg", 64),
    ("pack/keys/fm-piano/fmpiano-g#4-vl2.ogg", 68),
];
const KICK: &str = "pack/drums/tr808/808-bd-bd2550.ogg";
const SNARE: &str = "pack/drums/tr808/808-sd-sd2525.ogg";
const HAT: &str = "pack/drums/tr808/808-ch-ch.ogg";
const RISERS: [(&str, f64); 3] = [
    ("pack/fx/risers/noise-up-2s.ogg", 2.0),
    ("pack/fx/risers/noise-up-4s.ogg", 4.0),
    ("pack/fx/risers/noise-up-8s.ogg", 8.0),
];

/// The pack's drum one-shots, for Flow's stabs.
pub const DRUMS: [&str; 3] = [KICK, SNARE, HAT];

/// The pack's tonal one-shots nearest a key's tonic (0 C to 11 B): the sub and the piano, each with how many
/// semitones its own note is off the tonic, -6 to 6.
pub fn tonal(tonic: i32) -> Vec<(&'static str, i32)> {
    [SUB.as_slice(), KEYS.as_slice()]
        .into_iter()
        .map(|set| {
            let off = |r: i32| (r - tonic + 6).rem_euclid(12) - 6;
            let (path, root) = set.iter().copied().min_by_key(|&(_, r)| off(r).abs()).unwrap_or(set[0]);
            (path, off(root))
        })
        .collect()
}

/// The sample nearest `note` and the semitones to shift it by.
fn nearest(set: &[(&'static str, i32)], note: i32) -> (&'static str, i32) {
    let (path, root) = set.iter().copied().min_by_key(|(_, r)| (r - note).abs()).unwrap_or(set[0]);
    (path, note - root)
}

/// Drum lanes over `bars` bars: the song's density per band, varied by `wild` (0 keeps it, 1 strays).
fn drums(g: &Groove, bars: usize, wild: f32, rng: &mut Rng) -> Vec<Lane> {
    let length = (bars * 16).min(MAX_LEN);
    [(Role::Kick, KICK), (Role::Snare, SNARE), (Role::Hat, HAT)]
        .into_iter()
        .enumerate()
        .map(|(band, (role, sample))| {
            let steps = (0..length)
                .filter_map(|at| {
                    let d = g.density[band][at % 16];
                    let p = d * (1.0 - wild) + wild * rng.unit() * 0.5;
                    (rng.unit() < p).then(|| Step {
                        at: at as u8,
                        velocity: (60.0 + 67.0 * d.max(rng.unit() * wild)) as u8,
                        pitch: 0,
                        late: g.late[at % 16],
                    })
                })
                .collect();
            Lane { role, sample, length, steps }
        })
        .collect()
}

/// The chord roots and voices over `bars`, a chord a bar; the song's own when read, else drawn from its scale.
fn harmony(song: &Song, bars: usize, rng: &mut Rng) -> Vec<[u8; 3]> {
    let read = chords(song);
    let key = song.key.unwrap_or(Key { tonic: 0, minor: false });
    let all = triads(key);
    (0..bars)
        .map(|b| match read.get(b % read.len().max(1)) {
            Some(&(c, _)) => c,
            None => all[(rng.unit() * 7.0) as usize % 7],
        })
        .collect()
}

fn bass(chords: &[[u8; 3]], g: &Groove, rng: &mut Rng) -> Lane {
    let length = (chords.len() * 16).min(MAX_LEN);
    let center = 28 + i32::from(chords.first().map_or(0, |c| c[0]));
    let (sample, shift) = nearest(&SUB, center);
    let root = center - shift;
    let steps = (0..length)
        .filter(|&at| at % 16 == 0 || rng.unit() < g.density[0][at % 16].max(0.1))
        .map(|at| {
            let pc = i32::from(chords[at / 16][0]);
            // The root in the octave nearest the sample.
            let note = root + (pc - root).rem_euclid(12) - if (pc - root).rem_euclid(12) > 6 { 12 } else { 0 };
            Step {
                at: at as u8,
                velocity: if at % 4 == 0 { 115 } else { 90 },
                pitch: (note - root) as i8,
                late: g.late[at % 16],
            }
        })
        .collect();
    Lane { role: Role::Bass, sample, length, steps }
}

fn chord_lanes(chords: &[[u8; 3]], g: &Groove, rng: &mut Rng) -> Vec<Lane> {
    let length = (chords.len() * 16).min(MAX_LEN);
    // Stabs where the song's mids hit most, at least the bar's first.
    let hits: Vec<usize> = (0..16).filter(|&s| s == 0 || g.density[1][s] > 0.5 + rng.unit() * 0.3).collect();
    (0..3)
        .map(|voice| {
            let base = 60 + i32::from(chords[0][voice]);
            let (sample, shift) = nearest(&KEYS, base);
            let root = base - shift;
            let steps = (0..length)
                .filter(|at| hits.contains(&(at % 16)))
                .map(|at| {
                    let pc = i32::from(chords[at / 16][voice]);
                    let d = (pc - root).rem_euclid(12);
                    let pitch = if d > 6 { d - 12 } else { d };
                    Step { at: at as u8, velocity: 85, pitch: pitch as i8, late: g.late[at % 16] }
                })
                .collect();
            Lane { role: Role::Chord, sample, length, steps }
        })
        .collect()
}

fn density(lanes: &[Lane]) -> f32 {
    let steps: usize = lanes.iter().map(|l| l.length).sum();
    lanes.iter().map(|l| l.steps.len()).sum::<usize>() as f32 / steps.max(1) as f32
}

/// The parts Flow may play over the song, from `seed`; `wild` 0 to 1 is how far they may stray.
pub fn candidates(song: &Song, seed: u64, wild: f32) -> Vec<Candidate> {
    let mut rng = Rng(seed | 1);
    let g = groove(song);
    let wild = wild.clamp(0.0, 1.0);
    let fit = chords(song).iter().map(|c| c.1).sum::<f32>() / song.chroma.len().max(1) as f32;
    let bar = 240.0 / song.bpm.max(1.0);
    let mut out = Vec::new();
    let mut push = |kind, bars, lead, lanes: Vec<Lane>, fit: f32| {
        let features = Features { fit, density: density(&lanes), novelty: wild };
        out.push(Candidate { kind, bars, lead, swing: g.swing, lanes, features });
    };
    for bars in [1, 2, 4] {
        push(Use::Redrum, bars, 0, drums(&g, bars, wild, &mut rng), 1.0 - wild);
    }
    let h = harmony(song, 4, &mut rng);
    push(Use::Bassline, 4, 0, vec![bass(&h, &g, &mut rng)], fit);
    push(Use::Chords, 4, 0, chord_lanes(&h, &g, &mut rng), fit);
    let mut bridge = drums(&g, 2, wild, &mut rng);
    bridge.extend(chord_lanes(&h[..2], &g, &mut rng));
    push(Use::BridgeLoop, 2, 0, bridge, fit * (1.0 - wild));
    for (sample, secs) in RISERS {
        let bars = ((secs / bar).round() as usize).clamp(1, 4);
        let lane = Lane {
            role: Role::Riser,
            sample,
            length: (bars * 16).min(MAX_LEN),
            steps: vec![Step { at: 0, velocity: 120, pitch: 0, late: 0 }],
        };
        push(Use::Riser, bars, bars, vec![lane], (1.0 - (secs - bars as f64 * bar).abs() / secs).max(0.0) as f32);
    }
    let roll = (0..16).filter(|&s| s >= 8 || s % 4 == 0).map(|s| Step {
        at: s as u8,
        velocity: (60 + s * 4) as u8,
        pitch: 0,
        late: 0,
    });
    let fill = Lane { role: Role::Snare, sample: SNARE, length: 16, steps: roll.collect() };
    push(Use::Fill, 1, 1, vec![fill], 1.0 - wild);
    let mut own = drums(&g, 4, wild.max(0.3), &mut rng);
    own.push(bass(&h, &g, &mut rng));
    own.extend(chord_lanes(&h, &g, &mut rng));
    push(Use::Interlude, 4, 0, own, fit * 0.5);
    out
}

/// The pad studio's commands for `c` with its lanes on pads from `first`, and the sample each pad needs loaded
/// (pad, path). Lanes past the last pad are left out.
pub fn commands(c: &Candidate, first: usize) -> (Vec<PadCommand>, Vec<(usize, &'static str)>) {
    let mut cmds = vec![PadCommand::Swing(c.swing)];
    let mut loads = Vec::new();
    for (pad, lane) in (first..PADS).zip(&c.lanes) {
        cmds.push(PadCommand::Lane { pad, length: lane.length, steps: lane.steps.clone() });
        loads.push((pad, lane.sample));
    }
    (cmds, loads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_swing_and_chords_and_makes_parts_in_key() {
        // 120 BPM: a 16th is 0.125 s; hats on every 16th, the odd ones a third of a 16th late.
        let high: Vec<f64> = (0..64).map(|s| s as f64 * 0.125 + if s % 2 == 1 { 0.125 / 3.0 } else { 0.0 }).collect();
        let low: Vec<f64> = (0..16).map(|b| b as f64 * 0.5).collect();
        // A minor: A, C, E strong.
        let mut c = [0.0f32; 12];
        (c[9], c[0], c[4]) = (1.0, 1.0, 1.0);
        let chroma = [c; 4];
        let song = Song {
            bpm: 120.0,
            first: 0.0,
            key: Some(Key { tonic: 9, minor: true }),
            chroma: &chroma,
            low: &low,
            mid: &[],
            high: &high,
        };
        let g = groove(&song);
        assert!((g.swing - 1.0 / 3.0).abs() < 1e-6, "{}", g.swing);
        assert_eq!(g.density[0][0], 1.0);
        assert_eq!(chords(&song)[0].0, [9, 0, 4]);
        let all = candidates(&song, 7, 0.0);
        let bass = all.iter().find(|c| c.kind == Use::Bassline).unwrap();
        // Every bass note is the A root, the sample shifted at most a few semitones.
        let lane = &bass.lanes[0];
        let root = SUB.iter().find(|s| s.0 == lane.sample).unwrap().1;
        assert!(lane.steps.iter().all(|s| (root + i32::from(s.pitch)).rem_euclid(12) == 9 && s.pitch.abs() <= 6));
        let redrum = all.iter().find(|c| c.kind == Use::Redrum && c.bars == 1).unwrap();
        assert_eq!(redrum.lanes[0].steps.iter().map(|s| s.at).collect::<Vec<_>>(), vec![0, 4, 8, 12]);
        let (cmds, loads) = commands(redrum, 0);
        assert_eq!((cmds.len(), loads.len()), (4, 3));
    }
}
