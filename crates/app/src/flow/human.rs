//! Human DJ habits over the recipe odds: the bass swap on the 1 between close tempos, A's voice alone over B's
//! instrumental intro, a double drop when both drops land together, a key change made on a cut, the echo last.
//! Every lean is scaled by the move prior's rates, so the data sets how strong each habit is.

use super::craft::Recipe;
use super::move_prior::MovePrior;
use super::{Aura, Plan, gap};

/// Tempo gap a bass swap blend is the default under (rides stay within the 8% limit far below it).
pub const CLOSE: f64 = 0.03;
/// Key steps from which two keys clash over a blend and are changed on a cut instead.
pub const CLASH: f32 = 3.0;
/// A's stem heard alone over B's intro by this place: its voice.
pub const VOCAL: u8 = 3;

/// The habits a pair at this seam calls for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Habits {
    pub bass_swap: bool,
    pub acapella: bool,
    pub double_drop: bool,
    pub key_change: bool,
}

/// Whether a drop lands at `t`: a loud bar after two quieter ones.
fn drop_at(s: &Aura, t: f64) -> bool {
    let i = ((t - s.first) / s.bar.max(1e-3)).round();
    let e = |k: f64| if k >= 0.0 { s.bars.get(k as usize).map(|b| b.energy) } else { None };
    match (e(i), e(i - 1.0), e(i - 2.0)) {
        (Some(x), Some(p), Some(q)) => x >= 0.7 && p.max(q) < 0.6 * x,
        _ => false,
    }
}

/// Bars into the window at which both songs drop together, if any (on 4-bar lines).
pub fn drops_align(a: &Aura, b: &Aura, p: &Plan) -> Option<f64> {
    [4.0, 8.0, 16.0].into_iter().find(|&k| drop_at(a, p.out_at + k * a.bar) && drop_at(b, p.in_at + k * b.bar))
}

/// Whether A sings out its window over B's instrumental intro, with both songs' stems ready.
pub fn acapella_intro(a: &Aura, b: &Aura, p: &Plan) -> bool {
    a.stems && b.stems && a.vocals(p.out_at, 4.0).0 > 0.5 && b.vocals(p.in_at, 8.0).0 < 0.2
}

/// The habits for the pair at this seam; `together` is a shared beat.
pub fn habits(a: &Aura, b: &Aura, p: &Plan, together: bool) -> Habits {
    let keyed = a.key.is_some() && b.key.is_some();
    Habits {
        bass_swap: together && a.bpm > 0.0 && b.bpm > 0.0 && gap(a.bpm, b.bpm).abs() <= CLOSE,
        acapella: together && acapella_intro(a, b, p),
        double_drop: together && drops_align(a, b, p).is_some(),
        key_change: keyed && p.shift == 0 && crate::automix::key_steps(a.key, b.key) >= CLASH,
    }
}

/// A rate's share of the mixing moves the prior counts, even shares where it has none.
fn share(m: &MovePrior, of: &[&str]) -> f32 {
    let all = m.rate(&["fader", "eq", "eq_kill", "filter", "stem_mute", "echo", "loop"]);
    if all <= 0.0 { m.innovation as f32 } else { (m.rate(of) / all) as f32 }
}

/// Leans the recipe odds by the habits; the echo keeps only its prior share while anything else can play.
pub fn lean(h: Habits, m: &MovePrior, odds: &mut [(Recipe, f32)]) {
    let top = odds.iter().filter(|x| x.0 != Recipe::EchoThrow).map(|x| x.1).fold(0.0, f32::max);
    let eq = share(m, &["eq", "eq_kill"]);
    let cut = share(m, &["fader"]);
    let voice = m.stem_mute[3] as f32 / m.stem_mute.iter().sum::<f64>().max(1e-6) as f32;
    for (r, w) in odds.iter_mut() {
        match r {
            Recipe::BassSwap if h.bass_swap || h.double_drop => *w = w.max(top * (1.0 + eq.max(0.05))),
            Recipe::Acapella if h.acapella => *w = w.max(top * (1.0 + voice)),
            Recipe::EchoThrow if top > 0.0 => *w = (*w * share(m, &["echo"]).max(1e-3)).max(1e-4),
            _ => {}
        }
        if h.key_change {
            match r {
                Recipe::QuickCut => *w = w.max(top * (1.0 + cut)),
                r if r.kind().0.blend() => *w *= 1.0 - cut.min(0.9),
                _ => {}
            }
        }
    }
}

/// The log words for the habit a picked recipe plays, empty when none.
pub fn tag(h: Habits, r: Recipe) -> &'static str {
    match r {
        Recipe::BassSwap if h.double_drop => ", double drop",
        Recipe::BassSwap if h.bass_swap => ", bass swap on the 1",
        Recipe::Acapella if h.acapella => ", acapella over B's intro",
        Recipe::QuickCut if h.key_change => ", key change on the cut",
        Recipe::EchoThrow => ", echo as last resort",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{Bar, Kind};

    fn song(bpm: f64, vocal: impl Fn(usize) -> f32, energy: impl Fn(usize) -> f32) -> Aura {
        let bar = 240.0 / bpm;
        let at = |i| Bar { energy: energy(i), bass: 0.5, bright: 0.5, vocal: vocal(i) };
        Aura {
            bpm,
            bar,
            grid: true,
            stems: true,
            bars: (0..64).map(at).collect(),
            ..crate::flow::timing::tests::bare(64.0 * bar)
        }
    }

    fn odds() -> Vec<(Recipe, f32)> {
        Recipe::ALL.iter().map(|&r| (r, 0.1)).collect()
    }

    fn w(o: &[(Recipe, f32)], r: Recipe) -> f32 {
        o.iter().find(|x| x.0 == r).map_or(0.0, |x| x.1)
    }

    fn plan(a: &Aura, b: &Aura) -> Plan {
        Plan { out_at: 16.0 * a.bar, in_at: 0.0, bars: 8.0, ..crate::flow::shape(a, b, Kind::LongBlend, &mut 3) }
    }

    #[test]
    fn bass_swap_is_the_close_tempo_default() {
        let (a, b) = (song(124.0, |_| 0.0, |_| 0.5), song(126.0, |_| 0.0, |_| 0.5));
        let h = habits(&a, &b, &plan(&a, &b), true);
        assert!(h.bass_swap);
        let mut o = odds();
        lean(h, &MovePrior::parse(super::super::move_prior::DEFAULT), &mut o);
        let best = o.iter().max_by(|x, y| x.1.total_cmp(&y.1)).map(|x| x.0);
        assert_eq!(best, Some(Recipe::BassSwap), "{o:?}");
        assert_eq!(tag(h, Recipe::BassSwap), ", bass swap on the 1");
        let far = song(134.0, |_| 0.0, |_| 0.5);
        assert!(!habits(&a, &far, &plan(&a, &far), true).bass_swap);
    }

    #[test]
    fn acapella_over_instrumental_intro() {
        let a = song(124.0, |_| 0.9, |_| 0.5);
        let b = song(124.0, |i| if i < 16 { 0.0 } else { 0.9 }, |_| 0.5);
        let p = plan(&a, &b);
        assert!(habits(&a, &b, &p, true).acapella);
        let mut o = odds();
        lean(habits(&a, &b, &p, true), &MovePrior::parse(super::super::move_prior::DEFAULT), &mut o);
        assert!(w(&o, Recipe::Acapella) > 0.1, "{o:?}");
        // Without stems ready, the EQ blends carry it.
        let dry = Aura { stems: false, ..a.clone() };
        assert!(!habits(&dry, &b, &p, true).acapella);
        // A's voice alone over B's intro, gone by the swap.
        let q = Plan { kind: Kind::VocalHandoff, stems: true, ride: Some(VOCAL), swap: 4.0, ..p };
        let m = crate::flow::moves(&q, 2.5);
        assert!(m.stems[0][..3].iter().all(|&g| g == 0.0) && m.stems[0][3] == 1.0, "{m:?}");
        assert_eq!(crate::flow::moves(&q, 5.5).stems[0][3], 0.0);
    }

    #[test]
    fn double_drop_when_drops_align() {
        let drop = |i: usize| {
            if i == 24 {
                0.9
            } else if i > 24 {
                0.8
            } else {
                0.3
            }
        };
        let a = song(124.0, |_| 0.0, drop);
        let b = song(124.0, |_| 0.0, |i| drop(i + 16));
        let p = plan(&a, &b);
        assert_eq!(drops_align(&a, &b, &p), Some(8.0));
        let h = habits(&a, &b, &p, true);
        assert_eq!(tag(h, Recipe::BassSwap), ", double drop");
        let flat = song(124.0, |_| 0.0, |_| 0.5);
        assert_eq!(drops_align(&a, &flat, &plan(&a, &flat)), None);
    }

    #[test]
    fn clashing_keys_change_on_a_cut_and_echo_comes_last() {
        use sugar_analysis::Key;
        let a = Aura { key: Some(Key { tonic: 0, minor: false }), ..song(124.0, |_| 0.0, |_| 0.5) };
        let b = Aura { key: Some(Key { tonic: 6, minor: false }), ..a.clone() };
        let h = habits(&a, &b, &plan(&a, &b), true);
        assert!(h.key_change);
        let mut o = odds();
        lean(h, &MovePrior::parse(super::super::move_prior::DEFAULT), &mut o);
        assert!(w(&o, Recipe::QuickCut) > w(&o, Recipe::ShortEq), "{o:?}");
        assert!(o.iter().all(|x| x.0 == Recipe::EchoThrow || w(&o, Recipe::EchoThrow) < x.1), "{o:?}");
        // Alone, the echo stays as it was.
        let mut only = vec![(Recipe::EchoThrow, 0.2)];
        lean(Habits::default(), &MovePrior::parse(super::super::move_prior::DEFAULT), &mut only);
        assert_eq!(only[0].1, 0.2);
    }
}
