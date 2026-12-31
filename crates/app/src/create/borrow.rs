//! The beat of a song taken as steps: its kick, snare and hat heard on the sixteenths of its own tempo, and the bar or
//! two that stand best for the whole of it kept, each hit as loud and as early or late as it is played there.

use realfft::RealFftPlanner;
use realfft::num_complex::Complex32;

use super::{Channel, Project, STEP, Sound};

const FFT: usize = 1024;
const HOP: usize = 256;
/// The drums heard: each one's band in Hz, and which of [`super::DRUMS`] plays it.
const KICK: usize = 0;
const SNARE: usize = 1;
const HAT: usize = 2;
const BANDS: [(f32, f32); 4] = [(35.0, 115.0), (1500.0, 6000.0), (7500.0, 16000.0), (150.0, 420.0)];
const PLAYED: [u8; 3] = [0, 1, 3];
/// Weaker than this share of the loudest hit in the loop, it is what another drum or a melody leaves in the band.
const LEAST: [f32; 3] = [0.42, 0.45, 0.3];
/// Two bars alike by this much are one bar played twice.
const SAME: f32 = 0.94;

/// One step of a drum: its velocity, 0 when it rests, and how many ticks later than the grid it falls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stroke {
    pub vel: u8,
    pub shift: i8,
}

/// A beat a song plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Beat {
    pub bpm: f32,
    /// Beats to its bar.
    pub beats: u8,
    /// The kick's, the snare's and the hat's steps, one bar or two.
    pub rows: [Vec<Stroke>; 3],
}

/// How much louder each band gets from one hop to the next, where only what is struck shows, and how loud the kick's
/// band is.
fn onsets(rate: u32, frames: &[[f32; 2]]) -> ([Vec<f32>; 4], Vec<f32>) {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> =
        (0..FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos()).collect();
    let bin = |hz: f32| ((hz * FFT as f32 / rate as f32).round() as usize).clamp(1, FFT / 2);
    let bins = BANDS.map(|(lo, hi)| bin(lo)..bin(hi).max(bin(lo) + 1));
    let (mut time, mut freq) = (vec![0.0f32; FFT], vec![Complex32::default(); FFT / 2 + 1]);
    let mut scratch = fft.make_scratch_vec();
    let mut before = vec![0.0f32; FFT / 2 + 1];
    let mut level = Vec::with_capacity(frames.len() / HOP + 1);
    let mut out: [Vec<f32>; 4] = std::array::from_fn(|_| Vec::with_capacity(frames.len() / HOP + 1));
    for at in (0..frames.len()).step_by(HOP) {
        // The hop stands at the middle of its window.
        for (i, (t, w)) in time.iter_mut().zip(&window).enumerate() {
            let f = (at + i).checked_sub(FFT / 2).and_then(|k| frames.get(k));
            *t = f.map_or(0.0, |f| (f[0] + f[1]) * 0.5 * w);
        }
        if fft.process_with_scratch(&mut time, &mut freq, &mut scratch).is_err() {
            break;
        }
        level.push(freq[bins[KICK].clone()].iter().map(|x| x.norm()).sum());
        for (row, bins) in out.iter_mut().zip(&bins) {
            let mut up = 0.0;
            for k in bins.clone() {
                // The root keeps soft strokes in the count beside loud ones.
                let now = freq[k].norm().sqrt();
                up += (now - before[k]).max(0.0);
                before[k] = now;
            }
            row.push(up / bins.len() as f32);
        }
    }
    (out, level)
}

/// The level only one value in twenty passes, to measure the rest by.
fn high(v: impl Iterator<Item = f32>) -> f32 {
    let mut v: Vec<f32> = v.collect();
    if v.is_empty() {
        return 1.0;
    }
    let k = (v.len() - 1) * 19 / 20;
    v.select_nth_unstable_by(k, f32::total_cmp).1.max(1e-9)
}

/// Where every beat falls, in hops: from the grid, leaning to what is struck near each so that a player's drift and
/// the rounding of the tempo do not add up.
fn beats(env: &[f32], first: f64, period: f64) -> Vec<f64> {
    let reach = (period * 0.08).max(1.0) as i64;
    let level = high(env.iter().copied());
    let (mut at, mut step) = (first % period, period);
    let mut out = Vec::with_capacity((env.len() as f64 / period) as usize + 1);
    while at < env.len() as f64 {
        let near = (-reach..=reach).filter_map(|d| {
            let k = usize::try_from(at.round() as i64 + d).ok()?;
            Some((d, *env.get(k)?))
        });
        let (d, v) = near.fold((0, 0.0), |b, x| if x.1 > b.1 { x } else { b });
        if v > 0.5 * level {
            at += d as f64 * 0.3;
            step = (step + d as f64 * 0.02).clamp(period * 0.99, period * 1.01);
        }
        out.push(at);
        at += step;
    }
    out
}

/// Takes out of the snare what the kick alone leaves in its bands: the least that is there under every strong kick.
fn unmixed(cells: &mut [([f32; 3], [f32; 3])]) {
    let mut left: Vec<f32> = cells.iter().filter(|c| c.0[KICK] > 0.6).map(|c| c.0[SNARE] / c.0[KICK]).collect();
    if left.is_empty() {
        return;
    }
    let k = left.len() / 5;
    let share = *left.select_nth_unstable_by(k, f32::total_cmp).1;
    let without = |c: &[f32; 3]| (c[SNARE] - share * 1.2 * c[KICK]).max(0.0);
    // A kick that never plays without the snare says nothing of its own.
    if high(cells.iter().map(|c| without(&c.0))) > 0.3 {
        cells.iter_mut().for_each(|c| c.0[SNARE] = without(&c.0));
    }
}

fn alike(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    let dot = |a: &[[f32; 3]], b: &[[f32; 3]]| -> f32 {
        a.as_flattened().iter().zip(b.as_flattened()).map(|(x, y)| x * y).sum()
    };
    let size = (dot(a, a) * dot(b, b)).sqrt();
    if size > 1e-9 { dot(a, b) / size } else { 0.0 }
}

/// How much of what `low` rises to at each hop is gone a sixth of a second later: a drum's falls, a bass note stays.
fn fleeting(rate: u32, low: &[f32]) -> Vec<f32> {
    let (after, over) = (rate as usize / 6 / HOP, 6);
    let later = |i: usize| {
        let w = low.get(i + after..(i + after + over).min(low.len())).unwrap_or_default();
        w.iter().sum::<f32>() / w.len().max(1) as f32
    };
    let peak = |i: usize| low[i..(i + 4).min(low.len())].iter().fold(0.0f32, |m, &v| m.max(v));
    (0..low.len()).map(|i| 1.0 - (later(i) / peak(i).max(1e-9)).min(1.0)).collect()
}

/// What each drum does on every sixteenth between the beats `at`: the strongest it gets near it, and how far off the
/// line that is, in steps.
fn sixteenths(heard: &[[f32; 3]], at: &[f64]) -> Vec<([f32; 3], [f32; 3])> {
    let cell = |(line, step): (f64, f64)| {
        let (from, to) = ((line - step * 0.45).ceil().max(0.0) as usize, (line + step * 0.45) as usize);
        let mut got = ([0.0f32; 3], [0.0f32; 3]);
        let near = heard.get(from..(to + 1).min(heard.len())).unwrap_or_default();
        for (i, h) in (from..).zip(near) {
            for d in 0..3 {
                if h[d] > got.0[d] {
                    (got.0[d], got.1[d]) = (h[d], ((i as f64 - line) / step) as f32);
                }
            }
        }
        got
    };
    let steps = at.windows(2).flat_map(|w| {
        let step = (w[1] - w[0]) / 4.0;
        (0..4).map(move |k| (w[0] + f64::from(k) * step, step))
    });
    steps.map(cell).collect()
}

/// The beat `frames` plays; `alone` when they are its drums and nothing else. `None` when no tempo or no drum stands
/// out.
pub fn hear(rate: u32, frames: &[[f32; 2]], alone: bool) -> Option<Beat> {
    let grid = sugar_analysis::grid(rate, frames)?;
    let ([low, noise, air, body], level) = onsets(rate, frames);
    let brief = if alone { vec![1.0; low.len()] } else { fleeting(rate, &level) };
    let tops = [&low, &noise, &air, &body].map(|b| high(b.iter().copied().filter(|v| *v > 0.0)));
    let own = |b: &[f32], k: usize, i: usize| b[i] / tops[k];
    // A kick is low and has an edge, which a bass line lacks; a snare has a body and a rattle at once.
    let heard: Vec<[f32; 3]> = (0..low.len())
        .map(|i| {
            let (l, n, a, b) = (own(&low, 0, i), own(&noise, 1, i), own(&air, 2, i), own(&body, 3, i));
            let edge = b.max(n).min(1.0);
            [l * brief[i].sqrt() * if alone { 0.4 + 0.6 * edge } else { edge }, (n * b).sqrt(), a]
        })
        .collect();
    let all: Vec<f32> = heard.iter().map(|h| h.iter().sum()).collect();
    // A tempo heard two to three or three to two off puts what is struck a third of a step beside the line.
    let own = grid.beat_frames(rate) / HOP as f64;
    let read = |by: f64| {
        let at = beats(&all, grid.first_beat / HOP as f64, own / by);
        let cells = sixteenths(&heard, &at);
        let (off, sum) =
            cells.iter().flat_map(|c| (0..3).map(move |d| (c.0[d], c.1[d]))).fold((0.0, 0.0), |a, (v, by)| {
                let v = if v > 0.4 { v } else { 0.0 };
                (a.0 + v * by.abs(), a.1 + v)
            });
        (cells, off / f32::max(sum, 1e-9), grid.bpm * by)
    };
    let mut found = read(1.0);
    for by in [1.5, 2.0 / 3.0] {
        if (60.0..=190.0).contains(&(grid.bpm * by)) {
            let other = read(by);
            if other.1 < found.1 * 0.6 {
                found = other;
            }
        }
    }
    let (mut cells, _, bpm) = found;
    if cells.len() < 32 {
        return None;
    }
    unmixed(&mut cells);
    // The bar starts where the kick is strongest and the snare is not.
    let accents: Vec<f32> =
        cells.as_chunks::<4>().0.iter().map(|c| (c[0].0[KICK] - 0.8 * c[0].0[SNARE]).max(0.0)).collect();
    let heard = sugar_analysis::meter(&accents);
    // Four beats, or three where they are plain: longer bars are more often a bass line's doing than the song's.
    let four = |n: usize| accents.iter().skip(n).step_by(4).sum::<f32>();
    let (count, down) = match heard.beats {
        3 => (3, heard.downbeat),
        _ => (4, (0..4).max_by(|&a, &b| four(a).total_cmp(&four(b)).then(b.cmp(&a))).unwrap_or(0)),
    };
    let bar = usize::from(count) * 4;
    let cells = cells.get(down * 4..)?;
    let whole: Vec<[f32; 3]> = cells.iter().map(|c| c.0).collect();
    // The two bars most like the others two bars apart: the song's own beat, not its breaks and fills.
    let pairs: Vec<&[[f32; 3]]> = whole.chunks_exact(2 * bar).collect();
    let like = |i: usize| pairs.iter().map(|p| alike(pairs[i], p)).sum::<f32>();
    let best = (0..pairs.len()).max_by(|&a, &b| like(a).total_cmp(&like(b)))?;
    // Averaged over all that play it, so that a voice over one of them does not count.
    let mut sum = vec![([0.0f32; 3], [0.0f32; 3]); 2 * bar];
    let mut played = 0.0;
    for (n, pair) in pairs.iter().enumerate().filter(|(_, p)| alike(pairs[best], p) > 0.8) {
        played += 1.0;
        for (s, c) in sum.iter_mut().zip(&cells[n * 2 * bar..][..pair.len()]) {
            for d in 0..3 {
                s.0[d] += c.0[d];
                s.1[d] += c.0[d] * c.1[d];
            }
        }
    }
    let mean: Vec<[f32; 3]> = sum.iter().map(|s| s.0.map(|v| v / played)).collect();
    let mut long = 2 * bar;
    if alike(&mean[..bar], &mean[bar..]) > SAME {
        long = bar;
    }
    let mut rows: [Vec<Stroke>; 3] = std::array::from_fn(|d| {
        let top = mean.iter().fold(0.0f32, |m, c| m.max(c[d]));
        // A drum that is hardly there at all is not played.
        let there = top > 0.25;
        let stroke = |k: usize| {
            let share = mean[k][d] / top.max(1e-9);
            // Among other instruments a kick stands out less evenly.
            let least = if d == KICK && !alone { 0.3 } else { LEAST[d] };
            if !there || share < least {
                return Stroke::default();
            }
            let late = sum[k].1[d] / sum[k].0[d].max(1e-9);
            // Closer than a hop and a half cannot be told from being in time.
            let ticks = if (f64::from(late) * 15.0 / bpm * f64::from(rate)).abs() < 1.5 * HOP as f64 {
                0.0
            } else {
                late * STEP as f32
            };
            Stroke { vel: (30.0 + 85.0 * share).round() as u8, shift: ticks.round().clamp(-11.0, 11.0) as i8 }
        };
        (0..long).map(stroke).collect::<Vec<_>>()
    });
    // A snare rattles where the hat is too: one there is the hat's own only when it plays the beats around it as well.
    // A kick or a snare on more than half the steps is the band in its place.
    for row in &mut rows[..HAT] {
        if row.iter().filter(|s| s.vel > 0).count() * 2 > long {
            row.fill(Stroke::default());
        }
    }
    let [_, snare, hat] = &mut rows;
    let struck: Vec<bool> = hat.iter().map(|s| s.vel > 0).collect();
    for (k, h) in hat.iter_mut().enumerate().filter(|(k, _)| snare[*k].vel > 0) {
        if !struck[(k + 4) % long] && !struck[(k + long - 4) % long] {
            *h = Stroke::default();
        }
    }
    let beat = Beat { bpm: bpm as f32, beats: count, rows };
    beat.rows.iter().flatten().any(|s| s.vel > 0).then_some(beat)
}

impl Beat {
    /// Puts the beat in a new pattern of `p` named `name`, on the kick, snare and hat it has or new ones; the pattern.
    pub fn put(&self, p: &mut Project, name: &str) -> usize {
        let on = PLAYED.map(|d| {
            let word = super::DRUMS[usize::from(d)];
            let plays = |c: &Channel| matches!(c.sound, Sound::Drum(k) if k == d);
            let named = |c: &Channel| c.name.to_lowercase().starts_with(&word.to_lowercase());
            let found = p.channels.iter().position(plays).or_else(|| p.channels.iter().position(named));
            found.unwrap_or_else(|| p.add_channel(word, Sound::Drum(d)))
        });
        let n = p.add_pattern();
        let pat = &mut p.patterns[n];
        pat.name = name.to_owned();
        pat.resize(self.rows[0].len() as u32);
        for (row, c) in self.rows.iter().zip(on) {
            for (k, s) in row.iter().enumerate().filter(|(_, s)| s.vel > 0) {
                pat.steps[c][k] = s.vel;
                if s.shift != 0 {
                    pat.hit_mut(c, k).shift = s.shift;
                }
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::super::ideas::BEATS;
    use super::super::render::{RATE, What, render};
    use super::super::{Clip, Kind, Note, PPQ};
    use super::*;

    /// Beat `which` for sixteen bars at `bpm` with a bass line and chords over it when `band`, as sound.
    fn song(which: usize, bpm: f32, band: bool) -> (Project, Vec<[f32; 2]>) {
        let mut p = Project { bpm, ..Project::default() };
        for (steps, row) in p.patterns[0].steps.iter_mut().zip(BEATS[which].1) {
            steps.copy_from_slice(&row);
        }
        p.patterns[0].steps[3].fill(0);
        if band {
            let bass = [0, 3, 6, 11, 14].map(|k| Note::new(k * STEP, 2 * STEP, 33 + k as u8 % 5, 100));
            p.patterns[0].notes[4] = bass.to_vec();
            let pad = p.add_channel("Pad", Sound::Synth { wave: 1, attack: 60, release: 200, glide: 0 });
            p.channels[pad].volume = 0.4;
            p.patterns[0].notes[pad] = [57, 60, 64].map(|k| Note::new(0, 4 * PPQ, k, 80)).to_vec();
        }
        p.clips = vec![Clip::new(0, 0, 16 * 16, Kind::Pattern(0))];
        let sound = render(&p, What::Song, RATE).as_chunks::<2>().0.to_vec();
        (p, sound)
    }

    fn check(which: usize, bpm: f32, band: bool) {
        let (p, sound) = song(which, bpm, band);
        let name = BEATS[which].0;
        let beat = hear(RATE, &sound, !band).unwrap_or_else(|| panic!("{name}: a beat is heard"));
        assert!((beat.bpm - bpm).abs() < 1.0, "{name}: {} BPM", beat.bpm);
        let mut got = Project::default();
        let n = beat.put(&mut got, "Taken");
        let pat = &got.patterns[n];
        let on = |v: &[u8]| (0..16).filter(|&k| v[k] > 0).collect::<Vec<_>>();
        for c in 0..3 {
            // Ghost strokes under a third of a drum's loudest may be missed, nothing else.
            let strong: Vec<usize> =
                on(&p.patterns[0].steps[c].iter().map(|&v| if v > 60 { v } else { 0 }).collect::<Vec<_>>());
            let heard = on(&pat.steps[c]);
            assert!(strong.iter().all(|k| heard.contains(k)), "{name}, drum {c}: {strong:?} in {heard:?}");
            // A ghost of the snare's may be taken for a hat.
            let steps = &p.patterns[0].steps;
            let more = heard.iter().filter(|&&k| steps[c][k] == 0 && (c != HAT || steps[SNARE][k] == 0)).count();
            assert!(more <= if band { 3 } else { 0 }, "{name}, drum {c}: nothing else in {heard:?}");
        }
    }

    #[test]
    fn the_beat_of_a_song_is_taken_as_it_is_played() {
        check(2, 96.0, false);
        check(3, 130.0, false);
    }

    #[test]
    fn the_beat_is_found_under_a_band_too_with_a_few_soft_steps_beside_it() {
        check(0, 124.0, true);
        check(2, 96.0, true);
    }

    #[test]
    fn late_strokes_stay_late_and_silence_has_no_beat() {
        let mut p = Project { bpm: 100.0, ..Project::default() };
        for k in (2..16).step_by(4) {
            p.patterns[0].hit_mut(2, k).shift = 6;
        }
        p.clips = vec![Clip::new(0, 0, 16 * 12, Kind::Pattern(0))];
        let sound = render(&p, What::Song, RATE);
        let beat = hear(RATE, sound.as_chunks::<2>().0, true).expect("a beat");
        let late = beat.rows[HAT].iter().filter(|s| s.vel > 0).map(|s| s.shift).collect::<Vec<_>>();
        assert!(!late.is_empty() && late.iter().all(|s| (4..=8).contains(s)), "{late:?}");
        assert!(beat.rows[KICK].iter().all(|s| s.shift.abs() <= 2), "{:?}", beat.rows[KICK]);
        assert_eq!(hear(RATE, &vec![[0.0; 2]; RATE as usize * 20], false), None);
    }
}
