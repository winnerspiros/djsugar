//! Notes heard out of a sound: a bass line, a voice or a lead, one note at a time, written down in the song's beats.

use std::path::Path;

use crate::create::{Note, PPQ, STEP};

/// Pitch is looked for at this rate, every [`HOP`] samples over a window of [`WINDOW`].
const RATE: f32 = 16_000.0;
const HOP: usize = 160;
const WINDOW: usize = 640;
/// The longest and shortest periods looked for: from about 40 Hz to 1200 Hz.
const LONG: usize = 400;
const SHORT: usize = 13;
/// A frame is a note's when its waves repeat this well.
const CLEAR: f32 = 0.75;
/// Frames another pitch, or none, must last to end a note, and the least frames a note has.
const SETTLE: usize = 4;
const LEAST: usize = 6;
/// Bars written down at most.
const BARS: u32 = 32;

/// A frame as heard: its pitch in semitones (69 is A4) when it has one, and its loudness.
#[derive(Clone, Copy, Debug, Default)]
struct Frame {
    key: Option<f32>,
    loud: f32,
}

/// A note heard, from frame `from` to `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Heard {
    from: usize,
    to: usize,
    key: u8,
    loud: f32,
}

/// The mean of `block` frames at a time brought to [`RATE`]: enough of a filter for pitches this low.
fn mono(rate: f32, frames: &[[f32; 2]]) -> Vec<f32> {
    let step = f64::from(rate / RATE);
    let n = (frames.len() as f64 / step) as usize;
    (0..n)
        .map(|i| {
            let from = (i as f64 * step) as usize;
            let to = (((i + 1) as f64 * step) as usize).clamp(from + 1, frames.len());
            frames[from..to].iter().map(|f| f[0] + f[1]).sum::<f32>() * 0.5 / (to - from) as f32
        })
        .collect()
}

/// Products of `a` and `b` added up, eight at a time so it runs on the processor's wide registers.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = [0.0f32; 8];
    for (x, y) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for k in 0..8 {
            sum[k] += x[k] * y[k];
        }
    }
    sum.iter().sum()
}

/// The pitch of `x`, `WINDOW + LONG` samples: the first period after which it repeats nearly as well as it ever
/// does, so an octave under is not taken for it.
fn pitch(x: &[f32], like: &mut [f32]) -> Option<f32> {
    let head = &x[..WINDOW];
    let own = dot(head, head);
    if own < 1e-6 {
        return None;
    }
    let mut late = own;
    for (lag, l) in like.iter_mut().enumerate() {
        *l = 2.0 * dot(head, &x[lag..lag + WINDOW]) / (own + late).max(1e-9);
        if lag < LONG {
            late += x[lag + WINDOW] * x[lag + WINDOW] - x[lag] * x[lag];
        }
    }
    // Past the slope that every sound falls away from itself with.
    let fell = like.iter().position(|&l| l < 0.0).unwrap_or(0).max(SHORT);
    let peak = |i: &usize| like[*i] > like[i - 1] && like[*i] >= like[i + 1];
    let best = (fell..like.len() - 1).filter(peak).map(|i| like[i]).fold(0.0, f32::max);
    if best < CLEAR {
        return None;
    }
    let i = (fell..like.len() - 1).filter(peak).find(|&i| like[i] >= best * 0.92)?;
    // Between samples, where the peak's curve is highest.
    let (a, b, c) = (like[i - 1], like[i], like[i + 1]);
    let period = i as f32 + 0.5 * (a - c) / (a - 2.0 * b + c).min(-1e-9);
    Some(69.0 + 12.0 * (RATE / period / 440.0).log2())
}

fn track(x: &[f32]) -> Vec<Frame> {
    let mut like = vec![0.0; LONG + 1];
    let last = x.len().saturating_sub(WINDOW + LONG);
    let mut out: Vec<Frame> = (0..last)
        .step_by(HOP)
        .map(|i| {
            // Over the whole window: a low note's own waves are slower than a hop.
            let loud = (dot(&x[i..i + WINDOW], &x[i..i + WINDOW]) / WINDOW as f32).sqrt();
            Frame { key: pitch(&x[i..i + WINDOW + LONG], &mut like), loud }
        })
        .collect();
    // What is far under the loudest is the room, not a note.
    let floor = out.iter().map(|f| f.loud).fold(0.0, f32::max) * 0.03;
    out.iter_mut().filter(|f| f.loud < floor).for_each(|f| f.key = None);
    out
}

/// Frames gathered into notes: one ends where the pitch leaves it or falls silent, or where it is struck again.
fn gather(frames: &[Frame]) -> Vec<Heard> {
    let mut out: Vec<Heard> = Vec::new();
    let mut keys: Vec<f32> = Vec::new();
    let (mut from, mut away) = (0, 0);
    let mut close = |from: usize, to: usize, keys: &mut Vec<f32>| {
        if keys.len() >= LEAST {
            keys.sort_by(f32::total_cmp);
            let key = keys[keys.len() / 2].round().clamp(0.0, 127.0) as u8;
            let loud = frames[from..to].iter().map(|f| f.loud).fold(0.0, f32::max);
            out.push(Heard { from, to, key, loud });
        }
        keys.clear();
    };
    for (i, f) in frames.iter().enumerate() {
        let mean = keys.iter().rev().take(12).sum::<f32>() / keys.len().clamp(1, 12) as f32;
        let held = f.key.filter(|k| keys.is_empty() || (k - mean).abs() < 0.7);
        // Struck again: louder by half than a moment ago, once the note has settled.
        let quiet = frames[i.saturating_sub(5)..i].iter().map(|f| f.loud).fold(f32::MAX, f32::min);
        if keys.len() > LEAST + SETTLE && f.loud > quiet * 1.6 && held.is_some() {
            close(from, i, &mut keys);
        }
        match held {
            Some(k) => {
                if keys.is_empty() {
                    from = i;
                }
                keys.push(k);
                away = 0;
            }
            None if keys.is_empty() => {}
            None => {
                away += 1;
                if away == SETTLE {
                    close(from, i + 1 - SETTLE, &mut keys);
                    away = 0;
                    // The frames that ended it may be the next note's first.
                    let next = &frames[i + 1 - SETTLE..=i];
                    if let Some(k) = f.key.filter(|k| next.iter().all(|n| n.key.is_some_and(|n| (n - k).abs() < 0.7))) {
                        from = i + 1 - SETTLE;
                        keys = vec![k; SETTLE];
                    }
                }
            }
        }
    }
    close(from, frames.len(), &mut keys);
    out
}

/// The notes of the sound at `path`, a line sung or played one note at a time, on sixteenths from the bar
/// (`bar` ticks) its first note is in. Beats are the sound's own when it has a pulse, else the song's at `bpm`.
pub fn listen(path: &Path, bpm: f64, bar: u32) -> Result<Vec<Note>, String> {
    let t = sugar_decode::file(path).map_err(|e| e.to_string())?;
    // A line alone may have no clear pulse: one far from the song's is taken as misheard.
    let grid = sugar_analysis::grid(t.rate, &t.frames).filter(|g| (g.bpm / bpm).log2().abs() < 0.1);
    let (bpm, first) = grid.map_or((bpm, 0.0), |g| (g.bpm, g.first_beat / f64::from(t.rate)));
    write(&gather(&track(&mono(t.rate as f32, &t.frames))), bpm, first, bar)
        .ok_or_else(|| "No single line of notes was heard in it".into())
}

fn write(heard: &[Heard], bpm: f64, first: f64, bar: u32) -> Option<Vec<Note>> {
    let tick = |frame: usize| {
        let secs = (frame * HOP + WINDOW / 2) as f64 / f64::from(RATE) - first;
        (secs * bpm / 60.0 * f64::from(PPQ)).round()
    };
    let snap = f64::from(STEP);
    let bar = f64::from(bar.max(1));
    let start = (tick(heard.first()?.from) / snap).round() * snap;
    let from = (start / bar).floor() * bar;
    let loudest = heard.iter().map(|h| h.loud).fold(1e-9, f32::max);
    let mut out: Vec<Note> = Vec::with_capacity(heard.len());
    for h in heard {
        let at = ((tick(h.from) / snap).round() * snap - from).max(0.0);
        if at >= bar * f64::from(BARS) {
            break;
        }
        let len = (((tick(h.to) - tick(h.from)) / snap).round() * snap).max(snap);
        let vel = (127.0 * (h.loud / loudest).sqrt()).clamp(1.0, 127.0) as u8;
        // Two on one sixteenth are the first one's; a note ends where the next starts.
        match out.last_mut() {
            Some(l) if l.at == at as u32 => continue,
            Some(l) => l.len = l.len.min(at as u32 - l.at),
            None => {}
        }
        out.push(Note::new(at as u32, len as u32, h.key, vel));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bright tone at each (key, seconds), falling away as a string does; key 0 is silence.
    fn line(notes: &[(u8, f32)]) -> Vec<[f32; 2]> {
        let rate = 44_100.0;
        let mut out = Vec::new();
        for &(key, secs) in notes {
            let hz = 440.0 * 2.0f32.powf((f32::from(key) - 69.0) / 12.0);
            for i in 0..(secs * rate) as usize {
                let t = i as f32 / rate;
                let w = (1..6).map(|h| (t * hz * h as f32 * std::f32::consts::TAU).sin() / h as f32).sum::<f32>();
                let v = if key == 0 { 0.0 } else { 0.3 * w * (-2.0 * t).exp() * (t * 300.0).min(1.0) };
                out.push([v, v]);
            }
        }
        out
    }

    fn heard(notes: &[(u8, f32)]) -> Vec<(u32, u32, u8)> {
        let found = gather(&track(&mono(44_100.0, &line(notes))));
        let v = write(&found, 120.0, 0.0, PPQ * 4).unwrap_or_default();
        v.iter().map(|n| (n.at / STEP, n.len / STEP, n.pitch)).collect()
    }

    #[test]
    fn a_played_line_is_written_down_on_the_beat() {
        // At 120 BPM a sixteenth is an eighth of a second.
        let v = heard(&[(48, 0.5), (51, 0.25), (55, 0.25), (0, 0.5), (67, 0.5), (0, 0.2)]);
        assert_eq!(v, [(0, 4, 48), (4, 2, 51), (6, 2, 55), (12, 4, 67)]);
    }

    #[test]
    fn low_high_and_struck_again_notes_are_told_apart() {
        let v = heard(&[(28, 0.5), (28, 0.5), (84, 0.5), (72, 0.5), (0, 0.2)]);
        assert_eq!(v, [(0, 4, 28), (4, 4, 28), (8, 4, 84), (12, 4, 72)]);
    }

    #[test]
    fn a_line_that_starts_late_starts_in_its_own_bar_and_noise_is_no_line() {
        let v = heard(&[(0, 2.5), (60, 0.5), (0, 0.2)]);
        assert_eq!(v, [(4, 4, 60)], "a bar of silence is left out");
        let mut x = 1u32;
        let noise: Vec<[f32; 2]> = (0..44_100)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [x as f32 / u32::MAX as f32 - 0.5; 2]
            })
            .collect();
        assert!(gather(&track(&mono(44_100.0, &noise))).is_empty());
        assert!(heard(&[]).is_empty());
    }

    #[test]
    #[ignore = "a measurement"]
    fn listen_speed() {
        let x = mono(44_100.0, &line(&[(48, 0.5); 120]));
        let from = std::time::Instant::now();
        std::hint::black_box(gather(&track(&x)));
        eprintln!("a minute of sound: {:.0} ms", from.elapsed().as_secs_f64() * 1e3);
    }
}
