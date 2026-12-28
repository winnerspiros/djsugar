//! What real DJs do between two songs: a prior over the technique and the overlap length, from real mixes. The
//! technique table is the class prior of the 872 decoded pilot changes (odj `tech_prior_export.py`): on DJ-held-out
//! changes the learned trees scored worse than it. The overlap table is learned (`technique_train.py`).
//! Safety rules stay in `brain::safe` and `brain::timed`.

use super::trees::Classes;
use super::{Aura, Kind, Plan, gap};
use std::sync::OnceLock;

/// The model's technique classes, in its output order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Cut,
    Fade,
    EqBlend,
    Filter,
    Echo,
}

const CLASSES: usize = 5;
/// Overlap buckets' upper edges in bars, the last open.
const EDGES: [f64; 5] = [2.0, 4.0, 8.0, 16.0, 32.0];
pub const NF: usize = 9;
const GROUPS: f32 = 6.0;

const TECHNIQUE: &[u8] = include_bytes!("../../../../res/models/flow_technique.trees");
const OVERLAP: &[u8] = include_bytes!("../../../../res/models/flow_overlap.trees");

fn tables() -> Option<&'static (Classes, Classes)> {
    static T: OnceLock<Option<(Classes, Classes)>> = OnceLock::new();
    T.get_or_init(|| {
        let t = Classes::parse(TECHNIQUE).filter(|c| c.len() == CLASSES && c.features() <= NF)?;
        let o = Classes::parse(OVERLAP).filter(|c| c.len() == EDGES.len() + 1 && c.features() <= NF + CLASSES)?;
        Some((t, o))
    })
    .as_ref()
}

/// A family's class, and its share of that class among the families the planner has: from the heard seams
/// (loop rolls ~1 in 12 seams, power cuts ~1 in 12 cuts, no spinback heard in 601 real seams).
pub fn class(k: Kind) -> (Class, f32) {
    match k {
        Kind::DropCut => (Class::Cut, 0.75),
        Kind::RollBuild => (Class::Cut, 0.1),
        Kind::PowerCut => (Class::Cut, 0.08),
        Kind::Brake => (Class::Cut, 0.04),
        Kind::Spinback => (Class::Cut, 0.03),
        Kind::Fade => (Class::Fade, 1.0),
        Kind::LongBlend => (Class::EqBlend, 0.6),
        Kind::VocalHandoff => (Class::EqBlend, 0.2),
        Kind::DrumBridge | Kind::LoopBridge => (Class::EqBlend, 0.1),
        Kind::FilterExit => (Class::Filter, 1.0),
        Kind::EchoOut => (Class::Echo, 1.0),
    }
}

/// The genre group as the model has it (`technique_train.py`'s `group`), over the group count.
fn group(genre: Option<&str>) -> f32 {
    let g = genre.unwrap_or("").to_lowercase();
    let has = |ws: &[&str]| ws.iter().any(|w| g.contains(w));
    let i = if has(&["greek", "laik", "ελλην", "λαϊκ", "λαικ", "bouzouk", "ζεϊμπ", "zeimp", "rebet"])
    {
        1.0
    } else if has(&["hip", "rap", "trap", "r&b", "rnb", "open format"]) {
        2.0
    } else if has(&["reggaeton", "latin", "bachata", "salsa"]) {
        4.0
    } else if has(&["pop", "80s", "90s", "megamix", "top40", "party", "disco", "funk"]) {
        3.0
    } else if has(&[
        "house",
        "techno",
        "trance",
        "drum",
        "dnb",
        "edm",
        "dubstep",
        "garage",
        "afro",
        "amapiano",
        "breaks",
        "electro",
        "minimal",
        "progressive",
    ]) {
        0.0
    } else {
        5.0
    };
    i / GROUPS
}

/// The pair as the model reads it at this plan's seam: tempo gap folded and signed, A's tempo, key distance,
/// vocals at A's end and B's start, loudness step, genre group (unknowns as the training's -1).
pub fn input(a: &Aura, b: &Aura, p: &Plan) -> [f32; NF] {
    let ok = a.bpm > 0.0 && b.bpm > 0.0;
    let voc = |s: &Aura, at: f64, bars: f64| {
        if s.bars.iter().all(|x| x.vocal == 0.0) { -1.0 } else { s.vocals(at, bars).0 }
    };
    let end = p.out_at + p.bars * a.bar;
    let steps = if a.key.is_some() && b.key.is_some() { crate::automix::key_steps(a.key, b.key) / 6.0 } else { -1.0 };
    let loud = match (a.lufs, b.lufs) {
        (Some(x), Some(y)) => ((y - x) / 10.0).clamp(-1.0, 1.0),
        _ => 0.0,
    };
    [
        if ok { gap(a.bpm, b.bpm).abs() as f32 } else { 0.0 },
        if ok { ((b.bpm / a.bpm).log2() as f32).clamp(-1.0, 1.0) } else { 0.0 },
        if ok { (a.bpm / 100.0) as f32 } else { 1.25 },
        steps,
        voc(a, (end - 8.0 * a.bar).max(0.0), 8.0),
        voc(b, p.in_at, 8.0),
        loud,
        group(a.genre.as_deref().or(b.genre.as_deref())),
        -1.0,
    ]
}

/// P(each technique class) for the pair at this seam; None without the tables.
pub fn classes(x: &[f32; NF]) -> Option<Vec<f32>> {
    tables().map(|(t, _)| t.softmax(x))
}

/// P(each overlap bucket) for the pair done with `c`.
pub fn overlaps(x: &[f32; NF], c: Class) -> Option<Vec<f32>> {
    let mut y = [0.0f32; NF + CLASSES];
    y[..NF].copy_from_slice(x);
    y[NF + c as usize] = 1.0;
    tables().map(|(_, o)| o.softmax(&y))
}

/// The bucket a length in bars falls in.
fn bucket(bars: f64) -> usize {
    EDGES.iter().filter(|&&e| bars >= e).count()
}

/// The typical overlap in bars a DJ gives the pair with `c`: the median bucket's middle, None without the tables.
pub fn median_bars(x: &[f32; NF], c: Class) -> Option<f64> {
    let p = overlaps(x, c)?;
    let mut acc = 0.0;
    let i = p.iter().position(|&v| {
        acc += v;
        acc >= 0.5
    })?;
    let lo = if i == 0 { 1.0 } else { EDGES[i - 1] };
    let hi = EDGES.get(i).copied().unwrap_or(64.0);
    Some((lo * hi).sqrt().round())
}

/// Log prior of a plan's family and length for the pair: ln P(class) + ln share(family) + ln P(length | class),
/// each floored so one unseen case never vetoes a plan outright; 0 without the tables.
pub fn prior(a: &Aura, b: &Aura, p: &Plan) -> f32 {
    let x = input(a, b, p);
    let (c, share) = class(p.kind);
    let (Some(pc), Some(po)) = (classes(&x), overlaps(&x, c)) else { return 0.0 };
    let (Some(&pc), Some(&pb)) = (pc.get(c as usize), po.get(bucket(p.bars))) else { return 0.0 };
    pc.max(0.01).ln() + share.ln() + pb.max(0.02).ln()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_read_and_sum_to_one() {
        let (t, o) = tables().expect("built-in technique tables read");
        let x = [0.0, 0.0, 1.25, 0.2, 0.5, 0.5, 0.0, 0.0, -1.0];
        let p = t.softmax(&x);
        assert_eq!(p.len(), CLASSES);
        assert!((p.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        let mut y = [0.0; NF + CLASSES];
        y[..NF].copy_from_slice(&x);
        y[NF + Class::EqBlend as usize] = 1.0;
        assert_eq!(o.softmax(&y).len(), EDGES.len() + 1);
    }

    /// The shipped technique table is the pilot class prior (`tech_prior_export.py`): the learned trees scored
    /// log loss 1.599 on DJ-held-out pilot changes against 1.142 for this prior, so every pair now gets it.
    #[test]
    fn technique_is_the_pilot_class_prior() {
        let want = [0.1345, 0.4983, 0.3124, 0.0536, 0.0011];
        let near = [0.0, 0.0, 1.28, 0.17, -1.0, -1.0, 0.0, 0.0, -1.0];
        let far = [0.47, -0.47, 1.4, 0.5, 1.0, 0.0, 0.9, 0.5, -1.0];
        for x in [near, far] {
            let p = classes(&x).expect("tables");
            for (got, want) in p.iter().zip(want) {
                assert!((got - want).abs() < 1e-3, "{p:?}");
            }
        }
        // Its log loss on the 872 pilot changes (cut, fade, EQ blend, filter, echo counts) is the 1.142 measured.
        let n = [117.0, 436.0, 273.0, 46.0, 0.0];
        let p = classes(&[0.0; NF]).expect("tables");
        let ll = -n.iter().zip(&p).map(|(c, q)| c * q.ln()).sum::<f32>() / n.iter().sum::<f32>();
        assert!((1.10..1.15).contains(&ll), "{ll}");
    }

    #[test]
    fn buckets() {
        assert_eq!(bucket(1.0), 0);
        assert_eq!(bucket(2.0), 1);
        assert_eq!(bucket(16.0), 4);
        assert_eq!(bucket(40.0), 5);
    }
}
