//! The pattern's chords named along the ruler: what all its pitched channels sound in each beat, or in each bar
//! when beats are too narrow to write on, said where it changes.

use std::fmt::Write as _;

use sugar_ui::{Painter, Style, Weight};

use super::super::pianoroll::Roll;
use super::super::pianoroll_chords::named;
use super::{RULER, kit};
use crate::create::{Pattern, Project, STEP};
use crate::sugar::fade;

/// The least room, in pixels, a beat or a bar needs for its chord to be written in it.
const ROOM: f32 = 40.0;
const NAME: Style = Style::new(10.0, Weight::Semibold, kit::NOTE);

/// The keys that sound in each `unit` ticks of `pat` from unit `from` up to `to`, a bit each, into `out`: every
/// pitched channel's that is not muted.
pub fn sounding(pat: &Pattern, project: &Project, unit: u32, (from, to): (u32, u32), out: &mut Vec<u128>) {
    out.clear();
    out.resize(to.saturating_sub(from) as usize, 0);
    let heard = |c: usize| project.channels.get(c).is_some_and(|ch| ch.pitched() && !ch.mute);
    // Most notes of a long pattern are out of view: those are passed by two comparisons each.
    let (first, past) = (from.saturating_mul(unit), to.saturating_mul(unit));
    for (_, notes) in pat.notes.iter().enumerate().filter(|(c, _)| heard(*c)) {
        for n in notes.iter().filter(|n| n.at < past && n.at + n.len > first && !n.mute) {
            let (a, b) = ((n.at / unit).max(from), ((n.at + n.len - 1) / unit).min(to.saturating_sub(1)));
            for u in a..=b {
                if let Some(keys) = out.get_mut((u - from) as usize) {
                    *keys |= 1 << (n.pitch & 127);
                }
            }
        }
    }
}

/// Where the chord changes among `keys`, one set to a unit: the unit and the new chord's name. Keys that make
/// no chord say nothing, and the chord before them is said again when it comes back.
pub fn changes(keys: &[u128]) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let (mut was, mut last) = (0u128, None::<usize>);
    for (i, &now) in keys.iter().enumerate() {
        if now == was {
            continue;
        }
        was = now;
        match named((0..128u8).filter(|k| now >> k & 1 == 1)) {
            // The same chord with other notes of it sounding is not said twice.
            Some(name) if last.is_none_or(|k| out[k].1 != name) => {
                last = Some(out.len());
                out.push((i, name));
            }
            Some(_) => {}
            None => last = None,
        }
    }
    out
}

/// Writes the chords in the ruler over the notes, beside a bar's number where they start a numbered bar. One
/// that would run into the one before it is left out.
pub fn names(p: &mut Painter, roll: &mut Roll, project: &Project, pat: &Pattern) {
    let (g, r) = (roll.grid, roll.grid.r);
    let bar = project.bar_steps().max(1) * STEP;
    let beat = (16 * STEP / u32::from(project.sig.1.max(1))).max(1);
    let wide = |t: u32| t as f32 / STEP as f32 * g.px;
    let Some(unit) = [beat, bar].into_iter().find(|&u| wide(u) >= ROOM) else { return };
    let end = (g.tick_at(r.x + r.w).max(0.0) as u32).min(pat.ticks());
    let (from, to) = (g.tick_at(r.x).max(0.0) as u32 / unit, end.div_ceil(unit));
    let mut keys = std::mem::take(&mut roll.chord_keys);
    sounding(pat, project, unit, (from, to), &mut keys);
    // The bars that have their number written, as the ruler picks them.
    let mut every = bar;
    while wide(every) < 26.0 {
        every *= 2;
    }
    let mut free = r.x;
    for (i, name) in changes(&keys) {
        let tick = (from + i as u32) * unit;
        // A chord that began before the view is named at its edge; a bar's number is only written in view.
        let at = g.x_of(tick as f32);
        let mut x = at.max(r.x) + 5.0;
        if at >= r.x - 0.5 && tick.is_multiple_of(every) {
            roll.text.clear();
            let _ = write!(roll.text, "{}", tick / bar + 1);
            x += p.text_width(NAME, &roll.text) + 7.0;
        }
        let w = p.text_width(NAME, &name);
        if x >= free && x + w <= r.x + r.w {
            p.text(x, r.y - 7.0, NAME, &name);
            free = x + w + 8.0;
        }
    }
    roll.chord_keys = keys;
}

/// The ticks of the pattern that go round while it plays, marked along the top of the ruler and lit a little
/// over the notes.
pub fn looped(p: &mut Painter, roll: &Roll, (from, to): (u32, u32)) {
    let (g, r) = (roll.grid, roll.grid.r);
    let (a, b) = (g.x_of(from as f32).max(r.x), g.x_of(to as f32).min(r.x + r.w));
    if b > a {
        p.rect(a, r.y - RULER, b - a, 3.0, 0.0, kit::PLAY);
        p.rect(a, r.y, b - a, r.h, 0.0, fade(kit::PLAY, 0x05));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::{Note, PPQ};

    fn project(chords: &[(u32, u32, &[u8])]) -> Project {
        let mut p = Project::default();
        let bass = p.channels.iter().position(|c| c.name == "Bass").expect("the bass");
        p.patterns.iter_mut().flat_map(|p| &mut p.notes).for_each(Vec::clear);
        let notes = chords.iter().flat_map(|&(at, len, keys)| keys.iter().map(move |&k| Note::new(at, len, k, 100)));
        p.patterns[0].notes[bass] = notes.collect();
        p
    }

    fn said(p: &Project, unit: u32, units: u32) -> Vec<(usize, String)> {
        let mut keys = Vec::new();
        sounding(&p.patterns[0], p, unit, (0, units), &mut keys);
        changes(&keys)
    }

    #[test]
    fn chords_are_named_where_they_change() {
        let c = [48, 52, 55];
        let p = project(&[(0, PPQ * 2, &c), (PPQ * 2, PPQ, &[53, 57, 60]), (PPQ * 3, PPQ, &[55, 59, 62, 65])]);
        let by_beat = [(0, "C".to_string()), (2, "F".to_string()), (3, "G7".to_string())];
        assert_eq!(said(&p, PPQ, 4), by_beat, "one name for the two beats of C");
        // A chord played one note after another within the beat is still that chord.
        let p = project(&[(0, 24, &[57]), (24, 24, &[60]), (48, 24, &[64]), (PPQ, PPQ, &[62])]);
        assert_eq!(said(&p, PPQ, 2), [(0, "Am".to_string())], "one note alone is no chord");
        // The same chord with fewer of its notes sounding, then nothing, then the chord again.
        let p = project(&[(0, PPQ, &c), (PPQ, PPQ, &[48, 55, 52, 60]), (PPQ * 3, PPQ, &c)]);
        assert_eq!(said(&p, PPQ, 4), [(0, "C".to_string()), (3, "C".to_string())]);
    }

    #[test]
    fn muted_notes_and_drums_are_not_of_the_chord_and_a_view_starts_anywhere() {
        let mut p = project(&[(0, PPQ * 4, &[48, 52, 55]), (PPQ * 4, PPQ * 4, &[50, 53, 57])]);
        let drum = p.channels.iter().position(|c| !c.pitched()).expect("a drum");
        p.patterns[0].notes[drum] = vec![Note::new(0, PPQ * 8, 49, 100)];
        let bass = p.channels.iter().position(|c| c.name == "Bass").unwrap();
        p.patterns[0].notes[bass].push(Note { mute: true, ..Note::new(0, PPQ * 8, 51, 100) });
        assert_eq!(said(&p, PPQ * 4, 2), [(0, "C".to_string()), (1, "Dm".to_string())]);
        let mut keys = Vec::new();
        sounding(&p.patterns[0], &p, PPQ, (6, 8), &mut keys);
        assert_eq!(changes(&keys), [(0, "Dm".to_string())], "from the seventh beat on");
        sounding(&p.patterns[0], &p, PPQ, (9, 3), &mut keys);
        assert!(keys.is_empty(), "nothing in view");
        p.channels[bass].mute = true;
        assert!(said(&p, PPQ * 4, 2).is_empty(), "a muted channel says nothing");
    }
}
