//! The beats of a song taken as steps: its kick, snare and hats heard on the sixteenths of its own tempo, and the bar
//! or two that stand best for the whole of it kept, then those its other parts play instead, each hit as loud and as
//! early or late as it is played there.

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
const PLAYED: [u8; 4] = [0, 1, 3, 4];
/// A hat still this loud a tenth of a second on, and that many times longer than the song's short ones, is open.
const RINGS: f32 = 0.3;
const LONGER: f32 = 1.6;
/// The most beats taken from one song, and how many times two bars come before they count as one.
const MOST: usize = 4;
const TWICE: usize = 2;
/// Weaker than this share of the loudest hit in the loop, it is what another drum or a melody leaves in the band.
const LEAST: [f32; 3] = [0.42, 0.5, 0.375];
/// The share a kick needs on a step the snare plays too, which has some low of its own.
const UNDER_SNARE: f32 = 0.54;
/// A hat where a kick lands is one from this share of the usual hat between the kicks: under it, it is the click of
/// the kick.
const UNDER_KICK: f32 = 0.55;
/// Its loudest hit under this share of the song's strongest in its band, a drum is hardly there and not played.
const THERE: [f32; 3] = [0.25, 0.4, 0.25];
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
    /// The kick's, the snare's, the hat's and the open hat's steps, one bar or two.
    pub rows: [Vec<Stroke>; 4],
}

/// What a sixteenth holds: how strong each drum is on it, how far off the line in steps, and how much of the hat is
/// left a tenth of a second on.
type Cell = ([f32; 3], [f32; 3], f32);

/// How much louder each band gets from one hop to the next: only what is struck shows, not what is held. The last
/// row is how loud the hat's band is.
fn onsets(rate: u32, frames: &[[f32; 2]]) -> [Vec<f32>; 5] {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> =
        (0..FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos()).collect();
    let bin = |hz: f32| ((hz * FFT as f32 / rate as f32).round() as usize).clamp(1, FFT / 2);
    let bins = BANDS.map(|(lo, hi)| bin(lo)..bin(hi).max(bin(lo) + 1));
    let (mut time, mut freq) = (vec![0.0f32; FFT], vec![Complex32::default(); FFT / 2 + 1]);
    let mut scratch = fft.make_scratch_vec();
    let mut before = vec![0.0f32; FFT / 2 + 1];
    let mut out: [Vec<f32>; 5] = std::array::from_fn(|_| Vec::with_capacity(frames.len() / HOP + 1));
    for at in (0..frames.len()).step_by(HOP) {
        // The hop stands at the middle of its window.
        for (i, (t, w)) in time.iter_mut().zip(&window).enumerate() {
            let f = (at + i).checked_sub(FFT / 2).and_then(|k| frames.get(k));
            *t = f.map_or(0.0, |f| (f[0] + f[1]) * 0.5 * w);
        }
        if fft.process_with_scratch(&mut time, &mut freq, &mut scratch).is_err() {
            break;
        }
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
        let air = bins[HAT].clone();
        out[4].push(before[air.clone()].iter().sum::<f32>() / air.len() as f32);
    }
    out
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

/// The first beat and the time from one to the next, in hops, brought from near to where the song's strokes line up on
/// the sixteenths all through: a tempo a little off slides a whole step over a few dozen bars.
fn lined_up(env: &[f32], first: f64, period: f64) -> (f64, f64) {
    // A stroke counts for the hops beside it too, less, so that the best line is found from close by.
    let near: Vec<f32> = (0..env.len())
        .map(|i| {
            let at = |k: usize| env.get(k).map_or(0.0, |v| v.min(1.5));
            at(i) + 0.6 * (at(i.wrapping_sub(1)) + at(i + 1)) + 0.2 * (at(i.wrapping_sub(2)) + at(i + 2))
        })
        .collect();
    let on = |at: f64| near.get(at.round() as usize).copied().unwrap_or(0.0);
    let fits = |first: f64, period: f64| -> f32 {
        let lines = ((env.len() as f64 - first) / period * 4.0) as usize;
        (0..lines).map(|k| on(first + period * 0.25 * k as f64)).sum::<f32>() / lines.max(1) as f32
    };
    let beats = (env.len() as f64 / period).max(1.0);
    // The end of the song moves by a hop and a half from one tempo tried to the next.
    let (by, reach) = (1.5 / beats, period * 0.008);
    let tempos = (reach / by).ceil() as i32;
    let shifts = (period * 0.125).ceil() as i32;
    let start = if first < period * 0.5 { first + period } else { first };
    let mut best = (fits(start, period), start, period);
    for t in -tempos..=tempos {
        for shift in -shifts..=shifts {
            let (f, p) = (start + f64::from(shift), period + f64::from(t) * by);
            let got = fits(f, p);
            if got > best.0 {
                best = (got, f, p);
            }
        }
    }
    (best.1, best.2)
}

/// How alike each bar of four beats is to the next, over the whole song.
fn repeats(cells: &[Cell]) -> f32 {
    let whole: Vec<[f32; 3]> = cells.iter().map(|c| c.0).collect();
    let bars: Vec<f32> = whole.windows(32).step_by(4).map(|w| alike(&w[..16], &w[16..])).collect();
    bars.iter().sum::<f32>() / bars.len().max(1) as f32
}

/// Where every beat falls, in hops: from the grid, leaning to what is struck near each so that a player's drift and
/// the rounding of the tempo do not add up.
fn beats(env: &[f32], first: f64, period: f64) -> Vec<f64> {
    let reach = (period * 0.08).max(1.0) as i64;
    let level = high(env.iter().copied());
    let (mut at, mut step) = (first % period, period);
    // A song that starts on its first stroke may have that beat a hair before it.
    if at > period * 0.875 {
        at -= period;
    }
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

/// The middle one of `v` from the bottom, `share` of the way up; 0 of none.
fn from_low(mut v: Vec<f32>, share: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let k = ((v.len() - 1) as f32 * share) as usize;
    *v.select_nth_unstable_by(k, f32::total_cmp).1
}

/// Brings a kick out of silence down to what is usual for the song's, and takes out of the snare what the kick alone
/// leaves in its bands: about the least that is there under the strong ones.
fn unmixed(cells: &mut [Cell]) {
    let top = from_low(cells.iter().map(|c| c.0[KICK]).filter(|v| *v > 0.6).collect(), 0.9);
    let strong: Vec<&Cell> = cells.iter().filter(|c| c.0[KICK] > 0.35 * top.max(1.0)).collect();
    let usual = from_low(strong.iter().map(|c| c.0[KICK]).collect(), 0.5);
    if usual <= 0.0 {
        return;
    }
    let left = 1.15 * from_low(strong.iter().map(|c| c.0[SNARE]).collect(), 0.25);
    for c in cells {
        c.0[KICK] = c.0[KICK].min(1.3 * usual);
        // One kick's click differs from the next: what is little beside it is no snare.
        let click = left * (c.0[KICK] / usual).min(1.0);
        c.0[SNARE] = if c.0[SNARE] > 1.3 * click { c.0[SNARE] - click } else { 0.0 };
    }
}

fn alike(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    let dot = |a: &[[f32; 3]], b: &[[f32; 3]]| -> f32 {
        a.as_flattened().iter().zip(b.as_flattened()).map(|(x, y)| x * y).sum()
    };
    let size = (dot(a, a) * dot(b, b)).sqrt();
    if size > 1e-9 { dot(a, b) / size } else { 0.0 }
}

/// Whether two bars and two others are the same beat: by all the drums, and by the kick and the snare on their own, as
/// the hats of a song often go on the same through all of it.
fn one_beat(a: &[[f32; 3]], b: &[[f32; 3]]) -> bool {
    let only = |x: &[[f32; 3]], d: usize| -> Vec<[f32; 3]> { x.iter().map(|c| [c[d], 0.0, 0.0]).collect() };
    let alone = |d: usize| {
        let (x, y) = (only(a, d), only(b, d));
        let top = |v: &[[f32; 3]]| v.iter().fold(0.0f32, |m, c| m.max(c[0]));
        // Hardly there in either, it says nothing.
        top(&x).max(top(&y)) < THERE[d] || alike(&x, &y) > 0.75
    };
    alike(a, b) > 0.8 && alone(KICK) && alone(SNARE)
}

/// What each drum does on every sixteenth between the beats `at`: the strongest it gets near it. `air` is how loud the
/// hat's band is, and `tenth` the hops in a tenth of a second.
fn sixteenths(heard: &[[f32; 3]], air: &[f32], tenth: f64, at: &[f64]) -> Vec<Cell> {
    let cell = |(line, step): (f64, f64)| {
        let (from, to) = ((line - step * 0.45).ceil().max(0.0) as usize, (line + step * 0.45) as usize);
        let mut got = ([0.0f32; 3], [0.0f32; 3], 0.0);
        let mut hit = from;
        let near = heard.get(from..(to + 1).min(heard.len())).unwrap_or_default();
        for (i, h) in (from..).zip(near) {
            for d in 0..3 {
                if h[d] > got.0[d] {
                    (got.0[d], got.1[d]) = (h[d], ((i as f64 - line) / step) as f32);
                    hit = if d == HAT { i } else { hit };
                }
            }
        }
        // Over a kick that still rings the next one swells late: it falls where it starts to.
        if let Some(i) = near.iter().position(|h| h[KICK] >= 0.6 * got.0[KICK].max(1e-9)) {
            got.1[KICK] = (((from + i) as f64 - line) / step) as f32;
        }
        // Before the next one could be struck.
        let on = hit + tenth.min(step * 0.7) as usize;
        let top = air.get(hit..(hit + 4).min(air.len())).unwrap_or_default().iter().fold(1e-9f32, |m, v| m.max(*v));
        got.2 = air.get(on).map_or(0.0, |v| v / top);
        got
    };
    let steps = at.windows(2).flat_map(|w| {
        let step = (w[1] - w[0]) / 4.0;
        (0..4).map(move |k| (w[0] + f64::from(k) * step, step))
    });
    steps.map(cell).collect()
}

/// The beats a song's drums play, the one that stands for most of it first, then those of its other parts; none when
/// no tempo or no drum stands out.
pub fn hear(rate: u32, frames: &[[f32; 2]]) -> Vec<Beat> {
    listen(rate, frames).unwrap_or_default()
}

fn listen(rate: u32, frames: &[[f32; 2]]) -> Option<Vec<Beat>> {
    let grid = sugar_analysis::grid(rate, frames)?;
    let [low, noise, air, body, ring] = onsets(rate, frames);
    // What each band reaches about once a beat: a stroke's own strength, however few of them there are.
    let once = (low.len() as f64 * HOP as f64 / grid.beat_frames(rate)) as usize;
    let tops = [&low, &noise, &air, &body].map(|b| {
        let rank = |n: usize| from_low(b.clone(), 1.0 - n as f32 / b.len().max(1) as f32);
        // One struck once a bar is measured by its strokes too, not by the silence between them.
        let most = b.iter().fold(0.0f32, |m, v| m.max(*v));
        rank(once).max(0.5 * rank(once / 4)).max(0.1 * most).max(1e-9)
    });
    let own = |b: &[f32], k: usize, i: usize| b[i] / tops[k];
    // A kick is low and has an edge, which a bass line lacks; a snare has a body and as much air as rattle over it; a
    // hat is mostly air. A kick's click has a rattle too: what all of them share is taken out below.
    let heard: Vec<[f32; 3]> = (0..low.len())
        .map(|i| {
            let (l, b) = (own(&low, 0, i), own(&body, 3, i));
            let edge = b.max(own(&noise, 1, i)).min(1.0);
            let rattle = noise[i].min(air[i]) - 0.6 * (air[i] - noise[i]).max(0.0);
            // A clap is all rattle, with less air than a snare.
            let clap = 1.3 * (noise[i] - air[i]);
            let snare = rattle.max(clap).max(0.0) / tops[1] * (5.0 * b).min(1.0);
            [l * (0.4 + 0.6 * edge), snare, (air[i] - 0.6 * noise[i]).max(0.0) / tops[2]]
        })
        .collect();
    let all: Vec<f32> = heard.iter().map(|h| h.iter().sum()).collect();
    // Kicks and snares say where the beats are, hats only where the sixteenths are.
    let struck: Vec<f32> = heard.iter().map(|h| h[KICK] + h[SNARE] + 0.3 * h[HAT]).collect();
    // A tempo heard two to three or three to two off puts what is struck a third of a step beside the line.
    let own = grid.beat_frames(rate) / HOP as f64;
    let read = |by: f64| {
        let (near, period) = (grid.first_beat / HOP as f64, own / by);
        let follow = |(first, period): (f64, f64)| {
            let at = beats(&all, first, period);
            let cells = sixteenths(&heard, &ring, f64::from(rate) * 0.1 / HOP as f64, &at);
            let each = (at[at.len() - 1] - at[0]) / (at.len() - 1).max(1) as f64;
            (repeats(&cells), cells, each)
        };
        // A band's tempo wanders, and is better followed from where it was heard.
        let (lined, plain) = (follow(lined_up(&struck, near, period)), follow((near, period)));
        let (_, cells, period) = if plain.0 > lined.0 + 0.03 { plain } else { lined };
        let (off, sum) =
            cells.iter().flat_map(|c| (0..3).map(move |d| (c.0[d], c.1[d]))).fold((0.0, 0.0), |a, (v, by)| {
                let v = if v > 0.4 { v } else { 0.0 };
                (a.0 + v * by.abs(), a.1 + v)
            });
        (cells, off / f32::max(sum, 1e-9), 60.0 * f64::from(rate) / HOP as f64 / period)
    };
    // How much of what is struck a reading catches in a second: one too slow has room for one of two strokes only.
    let caught = |r: &(Vec<Cell>, f32, f64)| {
        let strokes = r.0.iter().flat_map(|c| c.0).filter(|v| *v > 0.25).map(|v| v.min(1.5));
        f64::from(strokes.sum::<f32>()) / r.0.len().max(1) as f64 * r.2
    };
    let mut found = read(1.0);
    for by in [1.5, 2.0 / 3.0] {
        if (60.0..=190.0).contains(&(grid.bpm * by)) {
            let other = read(by);
            // Its bars repeat, too: a swing in triplets lies on such a line, but not in such bars.
            if other.1 < found.1 * 0.6 && repeats(&other.0) > repeats(&found.0) {
                found = other;
            }
        }
    }
    let now = found.2 / grid.bpm;
    if found.2 <= 85.0 {
        let twice = read(2.0 * now);
        if caught(&twice) > 1.15 * caught(&found) {
            found = twice;
        }
    } else if found.2 >= 130.0 {
        // Heard at twice its speed, its bars are halves of bars; at half of it nothing is lost.
        let half = read(0.5 * now);
        if repeats(&half.0) > repeats(&found.0) + 0.2 && caught(&half) > 0.95 * caught(&found) {
            found = half;
        }
    }
    let (mut cells, _, bpm) = found;
    // The beat may have been heard a sixteenth or two off: it is where most falls, if that is plainly more.
    let falls =
        |k: usize| cells.iter().skip(k).step_by(4).map(|c| c.0[KICK].min(1.5) + c.0[SNARE].min(1.5)).sum::<f32>();
    let here = (1.15 * falls(0), 0);
    let (_, off) = (1..4).map(|k| (falls(k), k)).fold(here, |b, x| if x.0 > b.0 { x } else { b });
    cells.drain(..off.min(cells.len()));
    if cells.len() < 32 {
        return None;
    }
    unmixed(&mut cells);
    // The bar starts where the kick is strongest and the snare is not.
    let accents: Vec<f32> =
        cells.as_chunks::<4>().0.iter().map(|c| (c[0].0[KICK] - 0.8 * c[0].0[SNARE]).max(0.0)).collect();
    let heard = sugar_analysis::meter(&accents);
    // A bar of three is one that three beats later is much the same, more than four beats later.
    let whole: Vec<[f32; 3]> = cells.iter().map(|c| c.0).collect();
    let again = |n: usize| {
        let bars: Vec<f32> = whole.windows(2 * n).step_by(4).map(|w| alike(&w[..n], &w[n..])).collect();
        bars.iter().sum::<f32>() / bars.len().max(1) as f32
    };
    // Four beats, or three where they are plain: longer bars are more often a bass line's doing than the song's.
    let four = |n: usize| accents.iter().skip(n).step_by(4).sum::<f32>();
    let (count, down) = match heard.beats {
        3 if again(12) > again(16) + 0.05 => (3, heard.downbeat),
        // Of two that say the same, the one the song starts on.
        _ => {
            let most = (0..4).map(four).fold(0.0, f32::max);
            let first = accents.iter().position(|a| *a > 0.3).unwrap_or(0);
            (4, (0..4).map(|k| (first + k) % 4).find(|&k| four(k) >= 0.85 * most).unwrap_or(0))
        }
    };
    let bar = usize::from(count) * 4;
    let cells = cells.get(down * 4..)?;
    let whole: Vec<[f32; 3]> = cells.iter().map(|c| c.0).collect();
    // The two bars most like the others two bars apart: the song's own beat, not its breaks and fills. Then the same
    // of what is left, for what its other parts play.
    let pairs: Vec<&[[f32; 3]]> = whole.chunks_exact(2 * bar).collect();
    let mut left: Vec<usize> = (0..pairs.len()).collect();
    let mut found: Vec<Beat> = Vec::new();
    while found.len() < MOST {
        let like = |i: usize| left.iter().map(|&k| alike(pairs[i], pairs[k])).sum::<f32>();
        let Some(best) = left.iter().copied().max_by(|&a, &b| like(a).total_cmp(&like(b)).then(b.cmp(&a))) else {
            break;
        };
        let (same, other): (Vec<usize>, Vec<usize>) =
            left.iter().partition(|&&k| k == best || one_beat(pairs[best], pairs[k]));
        left = other;
        // A fill or a break heard once is none.
        if same.len() < TWICE && !found.is_empty() {
            continue;
        }
        let all: Vec<&[Cell]> = same.iter().map(|&k| &cells[k * 2 * bar..][..2 * bar]).collect();
        let beat = Beat { bpm: bpm as f32, beats: count, rows: strokes(&all, f64::from(rate), bpm) };
        // A stroke or two more or fewer in a bar is no beat of its own.
        let steps = |b: &Beat| -> Vec<bool> {
            let long = b.rows[0].len();
            b.rows.iter().flat_map(|r| (0..2 * bar).map(move |k| r[k % long].vel > 0)).collect()
        };
        let mine = steps(&beat);
        let new = found.iter().all(|b| steps(b).iter().zip(&mine).filter(|(x, y)| x != y).count() > 4);
        if new && mine.contains(&true) {
            found.push(beat);
        }
    }
    Some(found)
}

/// The steps of the two bars played by each of `all`, averaged so that a voice over one of them does not count; one
/// bar when the second is the first again.
fn strokes(all: &[&[Cell]], rate: f64, bpm: f64) -> [Vec<Stroke>; 4] {
    let mut long = all.first().map_or(0, |c| c.len());
    let bar = long / 2;
    let mut sum: Vec<Cell> = vec![([0.0; 3], [0.0; 3], 0.0); long];
    for pair in all {
        for (s, c) in sum.iter_mut().zip(*pair) {
            for d in 0..3 {
                s.0[d] += c.0[d];
                s.1[d] += c.0[d] * c.1[d];
            }
            s.2 += c.0[HAT] * c.2;
        }
    }
    let mean: Vec<[f32; 3]> = sum.iter().map(|s| s.0.map(|v| v / all.len().max(1) as f32)).collect();
    if alike(&mean[..bar], &mean[bar..]) > SAME {
        long = bar;
    }
    let kick = mean.iter().fold(0.0f32, |m, c| m.max(c[KICK]));
    let kicked = |c: &[f32; 3]| c[KICK] >= LEAST[KICK] * kick;
    // What the hats between the kicks usually are.
    let hat = mean.iter().fold(0.0f32, |m, c| m.max(c[HAT]));
    let mut between: Vec<f32> = mean.iter().filter(|c| !kicked(c)).map(|c| c[HAT]).collect();
    between.retain(|&h| h >= LEAST[HAT] * hat);
    between.sort_unstable_by(f32::total_cmp);
    let click = between.get(between.len() / 2).map_or(0.0, |usual| usual * UNDER_KICK);
    // A snare has some low of its own, so a kick under one has to be more than that.
    let rattle = mean.iter().fold(0.0f32, |m, c| m.max(c[SNARE]));
    let snared = |c: &[f32; 3]| rattle > THERE[SNARE] && c[SNARE] > 0.5 * rattle;
    let row = |d: usize| -> Vec<Stroke> {
        let most = mean.iter().fold(0.0f32, |m, c| m.max(c[d]));
        let there = most > THERE[d];
        // A kick is measured by what is usual: one out of silence is heard far stronger than one while the last rings.
        let alone = || mean.iter().filter(|c| !snared(c)).map(|c| c[d]).filter(|v| *v > most * 0.35);
        let usual = alone().sum::<f32>() / alone().count().max(1) as f32;
        let top = if d == KICK && usual > 0.0 { usual } else { most };
        let stroke = |k: usize| {
            let share = (mean[k][d] / top.max(1e-9)).min(1.0);
            // The beater's click is heard among the hats.
            let struck = d == HAT && kicked(&mean[k]);
            let least = match d {
                KICK if snared(&mean[k]) => UNDER_SNARE,
                _ if struck => 0.37,
                _ => LEAST[d],
            };
            if !there || share < least || struck && mean[k][HAT] < click {
                return Stroke::default();
            }
            let late = sum[k].1[d] / sum[k].0[d].max(1e-9);
            // Closer than a hop and a half cannot be told from being in time.
            let near = (f64::from(late) * 15.0 / bpm * rate).abs() < 1.5 * HOP as f64;
            let ticks = if near { 0.0 } else { late * STEP as f32 };
            Stroke { vel: (30.0 + 85.0 * share).round() as u8, shift: ticks.round().clamp(-11.0, 11.0) as i8 }
        };
        (0..long).map(stroke).collect()
    };
    let (kick, snare, mut hat) = (row(KICK), row(SNARE), row(HAT));
    // A snare rattles where the hat is too: one there is the hat's own only when it plays the beats around it as well.
    let struck: Vec<bool> = hat.iter().map(|s| s.vel > 0).collect();
    for (k, h) in hat.iter_mut().enumerate().filter(|(k, _)| snare[*k].vel > 0) {
        if !struck[(k + 4) % long] && !struck[(k + long - 4) % long] {
            *h = Stroke::default();
        }
    }
    // Open where it rings on beside the short ones; a cymbal that always does is one sound. A snare's rattle and a
    // kick's click over it say nothing.
    let rings = |k: usize| sum[k].2 / sum[k].0[HAT].max(1e-9);
    let mut short: Vec<f32> = (0..long).filter(|&k| hat[k].vel > 0).map(rings).collect();
    short.sort_by(f32::total_cmp);
    let short = short.get(short.len() / 5).copied().unwrap_or(1.0);
    let open = hat
        .iter_mut()
        .enumerate()
        .map(|(k, h)| {
            let on = h.vel > 0 && snare[k].vel == 0 && kick[k].vel == 0 && rings(k) > RINGS.max(short * LONGER);
            if on { std::mem::take(h) } else { Stroke::default() }
        })
        .collect();
    [kick, snare, hat, open]
}

impl Beat {
    /// Puts the beat in a new pattern of `p` named `name`, on the kick, snare and hats it has or new ones; the pattern.
    pub fn put(&self, p: &mut Project, name: &str) -> usize {
        let mut channel = |d: u8| {
            let word = super::DRUMS[usize::from(d)];
            let plays = |c: &Channel| matches!(c.sound, Sound::Drum(k) if k == d);
            let named = |c: &Channel| c.name.to_lowercase().starts_with(&word.to_lowercase());
            let found = p.channels.iter().position(plays).or_else(|| p.channels.iter().position(named));
            found.unwrap_or_else(|| p.add_channel(word, Sound::Drum(d)))
        };
        let played = self.rows.iter().zip(PLAYED).filter(|(row, _)| row.iter().any(|s| s.vel > 0));
        let on: Vec<(&Vec<Stroke>, usize)> = played.map(|(row, d)| (row, channel(d))).collect();
        let n = p.add_pattern();
        let pat = &mut p.patterns[n];
        pat.name = name.to_owned();
        pat.resize(self.rows[0].len() as u32);
        for (row, c) in on {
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
    use super::super::{Clip, Kind};
    use super::*;

    /// Beat `which` for sixteen bars at `bpm`, as sound.
    fn song(which: usize, bpm: f32) -> (Project, Vec<[f32; 2]>) {
        let mut p = Project { bpm, ..Project::default() };
        for (steps, row) in p.patterns[0].steps.iter_mut().zip(BEATS[which].1) {
            steps.copy_from_slice(&row);
        }
        p.patterns[0].steps[3].fill(0);
        p.clips = vec![Clip::new(0, 0, 16 * 16, Kind::Pattern(0))];
        let sound = render(&p, What::Song, RATE).as_chunks::<2>().0.to_vec();
        (p, sound)
    }

    fn check(which: usize, bpm: f32) {
        let (p, sound) = song(which, bpm);
        let name = BEATS[which].0;
        let beats = hear(RATE, &sound);
        assert_eq!(beats.len(), 1, "{name}: one beat all through: {beats:?}");
        let beat = &beats[0];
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
            assert!(more == 0, "{name}, drum {c}: nothing else in {heard:?}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn the_beat_of_a_song_is_taken_as_it_is_played() {
        check(0, 124.0);
        check(2, 96.0);
        check(3, 130.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn late_strokes_stay_late_and_silence_has_no_beat() {
        let mut p = Project { bpm: 100.0, ..Project::default() };
        for k in (2..16).step_by(4) {
            p.patterns[0].hit_mut(2, k).shift = 6;
        }
        p.clips = vec![Clip::new(0, 0, 16 * 12, Kind::Pattern(0))];
        let sound = render(&p, What::Song, RATE);
        let beats = hear(RATE, sound.as_chunks::<2>().0);
        let beat = &beats[0];
        let late = beat.rows[HAT].iter().filter(|s| s.vel > 0).map(|s| s.shift).collect::<Vec<_>>();
        assert!(!late.is_empty() && late.iter().all(|s| (4..=8).contains(s)), "{late:?}");
        assert!(beat.rows[KICK].iter().all(|s| s.shift.abs() <= 2), "{:?}", beat.rows[KICK]);
        assert_eq!(hear(RATE, &vec![[0.0; 2]; RATE as usize * 20]), []);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn a_songs_other_beat_and_its_open_hats_are_taken_too() {
        let mut p = Project { bpm: 120.0, ..Project::default() };
        let open = p.add_channel("Open hat", Sound::Drum(4));
        // The verse: hats on the eighths, the last of the bar open. The chorus: twice the kicks and no open hat.
        for k in (0..16).step_by(2) {
            p.patterns[0].steps[2][k] = 90;
        }
        p.patterns[0].steps[2][14] = 0;
        p.patterns[0].steps[open][14] = 100;
        let chorus = p.clone_pattern(0);
        let steps = &mut p.patterns[chorus].steps;
        for k in [3, 6, 10] {
            steps[0][k] = 110;
        }
        (steps[open][14], steps[2][14]) = (0, 90);
        p.clips = vec![
            Clip::new(0, 0, 16 * 16, Kind::Pattern(0)),
            Clip::new(0, 16 * 16, 16 * 8, Kind::Pattern(chorus)),
            Clip::new(0, 16 * 24, 16 * 4, Kind::Pattern(0)),
        ];
        let sound = render(&p, What::Song, RATE);
        let beats = hear(RATE, sound.as_chunks::<2>().0);
        let on = |b: &Beat, d: usize| (0..16).filter(|&k| b.rows[d][k].vel > 0).collect::<Vec<_>>();
        assert_eq!(beats.len(), 2, "{beats:?}");
        assert_eq!((on(&beats[0], KICK), on(&beats[0], 3)), (vec![0, 4, 8, 12], vec![14]));
        assert_eq!(on(&beats[1], KICK), [0, 3, 4, 6, 8, 10, 12]);
        assert!(on(&beats[1], 3).is_empty() && on(&beats[1], HAT).contains(&14), "{:?}", beats[1]);
        // On the project's own open hat, and no channel for a drum that does not play.
        let mut to = Project::default();
        let n = to.channels.len();
        let got = beats[0].put(&mut to, "Verse");
        assert_eq!((to.channels.len(), to.channels[n].name.as_str()), (n + 1, "Open hat"));
        assert_eq!(to.patterns[got].steps[n].iter().filter(|v| **v > 0).count(), 1);
        beats[1].put(&mut to, "Chorus");
        assert_eq!(to.channels.len(), n + 1);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn a_beat_starts_where_the_song_does_after_silence_and_with_a_clap_for_a_snare() {
        // Kicks on the first and the eleventh step say little of where the bar is.
        let mut p = Project { bpm: 105.0, ..Project::default() };
        let steps = &mut p.patterns[0].steps;
        steps.iter_mut().for_each(|r| r.fill(0));
        (steps[0][0], steps[0][10], steps[3][4], steps[3][12]) = (115, 110, 110, 110);
        for k in [2, 6, 10, 14] {
            (steps[2][k], steps[2][k + 1]) = (85, 70);
        }
        p.channels[3].volume = 1.0;
        p.clips = vec![Clip::new(0, 0, 16 * 16, Kind::Pattern(0))];
        let sound = render(&p, What::Song, RATE);
        let lead = vec![[0.0; 2]; RATE as usize * 3 / 4];
        let beats = hear(RATE, &[&lead, sound.as_chunks::<2>().0].concat());
        let on = |d: usize| (0..16).filter(|&k| beats[0].rows[d][k].vel > 0).collect::<Vec<_>>();
        assert!((beats[0].bpm - 105.0).abs() < 0.2, "{}", beats[0].bpm);
        assert_eq!((on(KICK), on(SNARE)), (vec![0, 10], vec![4, 12]));
        assert_eq!(on(HAT), [2, 3, 6, 7, 10, 11, 14, 15]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn a_drum_struck_once_a_bar_hides_nothing_of_the_others() {
        // Half time over two bars: a kick a bar, the snare on three, and one more at the very end.
        let mut p = Project { bpm: 90.0, ..Project::default() };
        p.patterns[0].resize(32);
        let steps = &mut p.patterns[0].steps;
        steps.iter_mut().for_each(|r| r.fill(0));
        for k in [0, 16] {
            (steps[0][k], steps[1][k + 8]) = (115, 110);
        }
        steps[1][30] = 110;
        (0..32).step_by(2).for_each(|k| steps[2][k] = 80);
        p.clips = vec![Clip::new(0, 0, 32 * 8, Kind::Pattern(0))];
        let sound = render(&p, What::Song, RATE);
        let beats = hear(RATE, sound.as_chunks::<2>().0);
        let on = |d: usize| (0..beats[0].rows[d].len()).filter(|&k| beats[0].rows[d][k].vel > 0).collect::<Vec<_>>();
        assert_eq!((on(KICK), on(SNARE)), (vec![0, 16], vec![8, 24, 30]), "{:.1} BPM", beats[0].bpm);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn a_slow_swung_beat_keeps_its_tempo_and_its_swing() {
        let mut p = Project { bpm: 80.0, ..Project::default() };
        let pat = &mut p.patterns[0];
        for k in 0..16 {
            pat.steps[2][k] = 85;
            if k % 2 == 1 {
                pat.hit_mut(2, k).shift = 8;
            }
        }
        p.clips = vec![Clip::new(0, 0, 16 * 12, Kind::Pattern(0))];
        let sound = render(&p, What::Song, RATE);
        let beat = &hear(RATE, sound.as_chunks::<2>().0)[0];
        assert!((beat.bpm - 80.0).abs() < 0.5, "{}", beat.bpm);
        let late: Vec<i8> = beat.rows[HAT].iter().skip(1).step_by(2).map(|s| s.shift).collect();
        assert!(late.iter().all(|s| (5..=10).contains(s)), "swung as it is played: {late:?}");
    }
}
