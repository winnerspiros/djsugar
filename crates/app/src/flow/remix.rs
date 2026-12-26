//! Live remix moments: with no mix due, Flow may play a short program over the playing song (a loop, an effect,
//! a sample...). Whether to, now, is a learned score over the moment (section, room, time since Flow's last move,
//! the listener's own hands), checked each bar with no schedule of its own.

use std::sync::Mutex;

use super::{Aura, PhraseKind};

pub const NF: usize = 8;
const NAMES: [&str; NF] =
    ["bias", "peak_section", "edge_section", "energy", "room", "since_move", "since_touch", "mix_near"];
/// Starting weights: rare by default (the bias), more in a chorus or drop of a lively room long after the last
/// move, never with the listener's hands on the decks or a mix near.
const PRIOR: [f32; NF] = [-8.0, 1.0, -0.8, 0.5, 0.8, 2.0, 0.6, -3.0];
const RATE: f32 = 0.15;

/// What the moment is: the song's section and energy at `secs`, the room's energy, minutes since Flow last moved
/// and since the listener touched anything, and seconds to the next planned mix.
pub fn features(a: &Aura, secs: f64, room: f32, since_move: f64, since_touch: f64, to_mix: Option<f64>) -> [f32; NF] {
    let phrase = a.phrases.iter().rev().find(|p| p.start <= secs);
    let peak = phrase.is_some_and(|p| matches!(p.kind, PhraseKind::Chorus | PhraseKind::Drop));
    let edge = phrase.is_none_or(|p| matches!(p.kind, PhraseKind::Intro | PhraseKind::Outro));
    let energy = a.bars.get(((secs - a.first) / a.bar).floor().max(0.0) as usize).map_or(0.5, |b| b.energy);
    let mins = |s: f64| ((s / 60.0).max(0.0) as f32).min(10.0).ln_1p();
    let near = to_mix.is_some_and(|s| s < 45.0);
    [
        1.0,
        f32::from(u8::from(peak)),
        f32::from(u8::from(edge)),
        energy,
        room.clamp(0.0, 1.0),
        mins(since_move),
        mins(since_touch),
        f32::from(u8::from(near)),
    ]
}

#[derive(Clone, Debug)]
struct Learner {
    w: [f32; NF],
    /// The moment of the remix under way, judged when it ends.
    pending: Option<[f32; NF]>,
}

fn learner() -> &'static Mutex<Learner> {
    static L: std::sync::OnceLock<Mutex<Learner>> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        let mut w = PRIOR;
        let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("flow_remix.tsv")).ok());
        for line in text.iter().flat_map(|t| t.lines()) {
            let mut f = line.split('\t');
            if let (Some(i), Some(v)) =
                (f.next().and_then(|n| NAMES.iter().position(|m| *m == n)), f.next().and_then(|v| v.parse().ok()))
            {
                w[i] = v;
            }
        }
        Mutex::new(Learner { w, pending: None })
    })
}

fn chance(w: &[f32; NF], x: &[f32; NF]) -> f32 {
    let z: f32 = w.iter().zip(x).map(|(w, x)| w * x).sum();
    1.0 / (1.0 + (-z).exp())
}

/// Whether to remix now: a draw against the learned chance, so it explores and has no timetable.
pub fn now(x: &[f32; NF], seed: &mut u64) -> bool {
    let Ok(mut l) = learner().lock() else { return false };
    if l.pending.is_some() {
        return false;
    }
    let go = super::next(seed) < chance(&l.w, x);
    if go {
        l.pending = Some(*x);
    }
    go
}

/// How the remix went: played out, or skipped or taken over.
pub fn judge(good: bool) {
    let Ok(mut l) = learner().lock() else { return };
    let Some(x) = l.pending.take() else { return };
    let err = f32::from(u8::from(good)) - chance(&l.w, &x);
    for (w, x) in l.w.iter_mut().zip(&x) {
        *w += RATE * err * x;
    }
    let text: String = NAMES.iter().zip(&l.w).map(|(n, w)| format!("{n}\t{w}\n")).collect();
    if let Some(d) = crate::store::dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("flow_remix.tsv"), text);
    }
}

/// The remix's length in bars, drawn: mostly a phrase's half or whole.
pub fn bars(seed: &mut u64) -> f64 {
    if super::next(seed) < 0.6 { 4.0 } else { 8.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remix_is_rare_with_a_mix_near_and_likelier_at_a_peak_long_after_a_move() {
        let quiet = [1.0, 0.0, 1.0, 0.3, 0.2, 0.0, 0.0, 1.0];
        let peak = [1.0, 1.0, 0.0, 0.9, 0.9, 1.8, 1.8, 0.0];
        assert!(chance(&PRIOR, &quiet) < 0.001);
        assert!(chance(&PRIOR, &peak) > 0.05);
    }
}
