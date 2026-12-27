//! Hot cues placed from a song's map and its lyrics: the start, each way into a drop or chorus, the break, the
//! build, the first verse and the outro, each on a bar line and never in the middle of a sung line.

use djsugar_engine::phrases::PhraseKind;
use djsugar_engine::songmap::SongMap;

/// A cue the plan would set: its pad, where in seconds, its name and colour (a place in the cue colours).
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    pub slot: usize,
    pub at: f64,
    pub name: String,
    pub colour: u8,
}

/// How far a cue may move off its section's first bar to leave a sung line, in bars.
const SHIFT: usize = 4;

fn colour(kind: PhraseKind) -> u8 {
    match kind {
        PhraseKind::Intro => 4,
        PhraseKind::Verse => 2,
        PhraseKind::Build => 3,
        PhraseKind::Drop => 0,
        PhraseKind::Chorus => 5,
        PhraseKind::Breakdown => 1,
        PhraseKind::Outro => 7,
    }
}

/// Whether `t` falls inside a sung line, not at its edges.
fn mid_line(t: f64, lines: &[(f64, f64)]) -> bool {
    lines.iter().any(|&(a, b)| t > a + 0.05 && t < b - 0.05)
}

/// The bar line nearest `bar` at which nobody is mid-line: back first (a cue before the words), then on.
fn clear_bar(m: &SongMap, bar: usize, lines: &[(f64, f64)]) -> Option<f64> {
    let at = |b: usize| m.bars.get(b).map(|x| x.start);
    let back = (0..=SHIFT.min(bar)).map(|k| bar - k);
    let on = (1..=SHIFT).map(|k| bar + k);
    back.chain(on).filter_map(at).find(|&t| !mid_line(t, lines))
}

/// The cues for the free pads (`taken` holds the set ones), in time order from the first free pad. `lines` are
/// the sung lines' (start, end) in seconds.
pub fn plan(m: &SongMap, lines: &[(f64, f64)], taken: &[Option<f64>; 8]) -> Vec<Planned> {
    let Some(first) = m.sections.first() else { return Vec::new() };
    // Each candidate: its rank (lower first in), bar, name, kind.
    let mut cands: Vec<(u8, usize, String, PhraseKind)> = vec![(
        0,
        first.bar as usize,
        if first.kind == PhraseKind::Intro { "Intro" } else { "Start" }.into(),
        first.kind,
    )];
    let mut counts = [0u8; 7];
    let (mut seen_break, mut seen_verse) = (false, false);
    for (k, sec) in m.sections.iter().enumerate().skip(1) {
        let before = m.sections[k - 1].kind;
        let n = &mut counts[sec.kind as usize];
        *n += 1;
        let named = |w: &str, n: u8| if n > 1 { format!("{w} {n}") } else { w.to_string() };
        let c = match sec.kind {
            PhraseKind::Drop | PhraseKind::Chorus if before != sec.kind => {
                Some((if *n == 1 { 1 } else { 2 }, named(sec.kind.name(), *n)))
            }
            PhraseKind::Breakdown if !seen_break => {
                seen_break = true;
                Some((3, "Break".into()))
            }
            PhraseKind::Build if m.sections.get(k + 1).is_some_and(|x| x.kind == PhraseKind::Drop) => {
                Some((4, named("Build", *n)))
            }
            PhraseKind::Verse if !seen_verse => {
                seen_verse = true;
                Some((5, "Verse".into()))
            }
            PhraseKind::Outro => Some((6, "Outro".into())),
            _ => None,
        };
        if let Some((rank, name)) = c {
            cands.push((rank, sec.bar as usize, name, sec.kind));
        }
    }
    let free: Vec<usize> = (0..8).filter(|&p| taken[p].is_none()).collect();
    cands.sort_by_key(|c| (c.0, c.1));
    let mut chosen: Vec<(f64, String, PhraseKind)> = Vec::new();
    for (_, bar, name, kind) in cands {
        if chosen.len() == free.len() {
            break;
        }
        let Some(t) = clear_bar(m, bar, lines) else { continue };
        let bar_s = 240.0 / f64::from(m.bpm.max(1.0));
        let near = |x: f64| (x - t).abs() < bar_s * 0.9;
        if chosen.iter().any(|c| near(c.0)) || taken.iter().flatten().any(|&x| near(x)) {
            continue;
        }
        chosen.push((t, name, kind));
    }
    chosen.sort_by(|a, b| a.0.total_cmp(&b.0));
    chosen
        .into_iter()
        .zip(free)
        .map(|((at, name, kind), slot)| Planned { slot, at, name, colour: colour(kind) })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sugar::prepare::made_map;

    #[test]
    fn cues_go_at_the_start_and_each_way_into_a_peak_in_time_order() {
        let m = made_map(1);
        let got = plan(&m, &[], &[None; 8]);
        let names: Vec<&str> = got.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Intro", "Verse", "Chorus", "Break", "Drop", "Chorus 2", "Outro"]);
        assert!(got.windows(2).all(|w| w[0].at < w[1].at && w[0].slot < w[1].slot));
        for p in &got {
            assert!(m.bars.iter().any(|b| (b.start - p.at).abs() < 1e-9), "{} on a bar line", p.name);
        }
    }

    #[test]
    fn a_cue_never_lands_mid_line_and_set_pads_are_kept() {
        let m = made_map(1);
        let chorus = m.sections[3].start;
        let bar = 240.0 / f64::from(m.bpm);
        // A line sung across the chorus' first bar line: the cue goes back to the bar before the line starts.
        let lines = [(chorus - bar * 0.5, chorus + bar)];
        let mut taken = [None; 8];
        taken[0] = Some(1.0);
        let got = plan(&m, &lines, &taken);
        assert!(got.iter().all(|p| p.slot != 0), "pad A is the DJ's");
        let c = got.iter().find(|p| p.name == "Chorus").expect("the chorus cued");
        assert!(!mid_line(c.at, &lines));
        assert!((c.at - (chorus - bar)).abs() < 1e-9, "one bar back, before the words: {}", c.at);
        assert!(got.iter().all(|p| p.at > bar), "none on top of pad A's cue");
    }

    #[test]
    fn a_full_bank_or_no_map_plans_nothing() {
        let m = made_map(2);
        assert!(plan(&m, &[], &[Some(0.0); 8]).is_empty());
        assert!(plan(&SongMap::guess(120.0, None, 100.0), &[], &[None; 8]).is_empty());
    }
}
