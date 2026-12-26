//! Handing a song back after a Flow move: every control it touched (filter, EQ, stem gains) glides to the
//! song's own value over about a beat, never a step, so no song is left filtered or thinned.

/// The controls a move may leave off the song's own: the quick filter (0 to 1, the knob's value), the three EQ
/// gains and the four stem gains.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    pub filter: f64,
    pub eq: [f64; 3],
    pub stems: [f64; 4],
}

impl Controls {
    /// A song as it plays with its knobs at rest: filter open, EQ flat, all stems in.
    #[cfg(test)]
    pub const NEUTRAL: Self = Self { filter: 0.5, eq: [1.0; 3], stems: [1.0; 4] };
}

/// Shortest and longest glide home, in seconds.
pub const MIN_SECS: f64 = 0.3;
pub const MAX_SECS: f64 = 0.6;

/// The glide's length in the deck's beats: one beat when that is 0.3 to 0.6 s, else that span in beats; on an
/// unsteady grid (or none) the same by time, 0.45 s.
pub fn beats(bpm: f64, steady: bool) -> f64 {
    let beat = 60.0 / bpm.max(1.0);
    let secs = if steady { beat.clamp(MIN_SECS, MAX_SECS) } else { (MIN_SECS + MAX_SECS) / 2.0 };
    secs / beat
}

/// A control a glide moves; its engine group and item are [`target`]'s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Which {
    Filter,
    Eq(usize),
    Stem(usize),
}

/// The glides that take `now` to `own`: each control off by more than a hair, from where it is to its own.
pub fn glides(now: &Controls, own: &Controls) -> Vec<(Which, f64, f64)> {
    let off = |a: f64, b: f64| (a - b).abs() > 1e-3;
    let mut g = Vec::new();
    if off(now.filter, own.filter) {
        g.push((Which::Filter, now.filter, own.filter));
    }
    for k in 0..3 {
        if off(now.eq[k], own.eq[k]) {
            g.push((Which::Eq(k), now.eq[k], own.eq[k]));
        }
    }
    for k in 0..4 {
        if off(now.stems[k], own.stems[k]) {
            g.push((Which::Stem(k), now.stems[k], own.stems[k]));
        }
    }
    g
}

/// The engine group and item of a control on deck `d`.
pub fn target(d: usize, w: Which) -> (String, String) {
    match w {
        Which::Filter => (djsugar_engine::quick_effect_group(d), "super1".into()),
        Which::Eq(k) => (djsugar_engine::eq_group(d), format!("parameter{}", k + 1)),
        Which::Stem(k) => (djsugar_engine::stem_group(d, k), "volume".into()),
    }
}

/// Effect slots still loaded or switched on after their ring-out: (unit, slot) of each, from their read
/// `enabled` and `loaded_effect` values.
pub fn dirty(slots: &[((usize, usize), f64, f64)]) -> Vec<(usize, usize)> {
    slots.iter().filter(|(_, on, loaded)| *on != 0.0 || *loaded != 0.0).map(|s| s.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The controls after the glides ran: every one at its target.
    fn after(now: &Controls, glides: &[(Which, f64, f64)]) -> Controls {
        let mut c = *now;
        for &(w, _, to) in glides {
            match w {
                Which::Filter => c.filter = to,
                Which::Eq(k) => c.eq[k] = to,
                Which::Stem(k) => c.stems[k] = to,
            }
        }
        c
    }

    /// What each move family leaves behind at its end, before the glide.
    fn left_by(kind: &str) -> Controls {
        let n = Controls::NEUTRAL;
        match kind {
            "ride" | "riser" | "build_arc" => Controls { filter: 0.9, ..n },
            "accent" | "vocal_echo" => Controls { eq: [0.7, 1.0, 1.2], ..n },
            "breakdown" | "break_arc" | "drop_arc" => Controls { stems: [0.0, 0.0, 1.0, 1.0], ..n },
            "singalong" => Controls { stems: [0.0, 0.0, 0.0, 1.0], filter: 0.3, ..n },
            "solo" => Controls { stems: [1.0, 0.0, 0.0, 0.0], ..n },
            _ => Controls { filter: 0.1, eq: [0.0; 3], stems: [0.5; 4] },
        }
    }

    #[test]
    fn every_move_kind_glides_back_to_neutral() {
        for f in crate::flow::perform::FAMILIES {
            let now = left_by(f.name());
            let g = glides(&now, &Controls::NEUTRAL);
            assert_eq!(after(&now, &g), Controls::NEUTRAL, "{}", f.name());
            assert!(g.iter().all(|(_, from, to)| (from - to).abs() > 1e-3));
        }
        assert!(glides(&Controls::NEUTRAL, &Controls::NEUTRAL).is_empty());
        let own = Controls { filter: 0.6, ..Controls::NEUTRAL };
        assert_eq!(after(&left_by("ride"), &glides(&left_by("ride"), &own)), own);
    }

    #[test]
    fn the_glide_is_about_a_beat_and_by_time_on_a_bad_grid() {
        assert!((beats(120.0, true) - 1.0).abs() < 1e-9);
        let dnb = beats(174.0, true) * 60.0 / 174.0;
        assert!((dnb - 60.0 / 174.0).abs() < 1e-9 && (dnb - 0.345).abs() < 1e-3);
        let fast = beats(240.0, true) * 60.0 / 240.0;
        assert!((fast - MIN_SECS).abs() < 1e-9);
        let slow = beats(70.0, true) * 60.0 / 70.0;
        assert!((slow - MAX_SECS).abs() < 1e-9);
        assert!((beats(100.0, false) * 0.6 - 0.45).abs() < 1e-9);
    }

    #[test]
    fn slots_left_on_after_ring_out_are_found() {
        let slots = [((0, 1), 0.0, 0.0), ((0, 2), 1.0, 0.0), ((1, 1), 0.0, 5.0)];
        assert_eq!(dirty(&slots), vec![(0, 2), (1, 1)]);
    }
}
