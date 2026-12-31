//! Takes chosen piece by piece: every take of a clip in a lane of its own under the song, in line with it, and a
//! drag along a lane plays that part from that take.

use std::path::{Path, PathBuf};

use crate::create::{Clip, Kind, Project};

/// The pieces of one recording: clips of a track that hold the same takes, each file starting at the same place.
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    /// By place in the project's clips, in the order they play.
    pub pieces: Vec<usize>,
    pub takes: Vec<PathBuf>,
    /// The ticks they cover, from the first's start to the last's end.
    pub span: (u32, u32),
}

/// Where a clip's file starts on the song, in ticks.
fn origin(c: &Clip) -> i64 {
    i64::from(c.at_ticks()) - i64::from(c.offset_ticks())
}

/// The stack clip `i` is a piece of; none for a clip with fewer than two takes, or one not played as recorded.
pub fn stack(p: &Project, i: usize) -> Option<Stack> {
    let own = p.clips.get(i).filter(|c| c.takes.len() > 1 && !c.reverse && !c.fit && c.speed == 1.0)?;
    let same = |c: &Clip| {
        matches!(c.kind, Kind::Audio(_)) && c.track == own.track && c.takes == own.takes && origin(c) == origin(own)
    };
    let mut pieces: Vec<usize> = (0..p.clips.len()).filter(|&k| same(&p.clips[k])).collect();
    pieces.sort_by_key(|&k| p.clips[k].at_ticks());
    let ends = pieces.iter().map(|&k| p.clips[k].end_ticks()).max()?;
    let span = (p.clips[*pieces.first()?].at_ticks(), ends);
    Some(Stack { pieces, takes: own.takes.clone(), span })
}

/// Plays `take` from tick `from` to `to` of the stack clip `i` is in: pieces are cut there, and those side by side
/// that play the same take are one again. Gives a piece that plays it.
pub fn choose(p: &mut Project, i: usize, take: &Path, (from, to): (u32, u32)) -> Option<usize> {
    let s = stack(p, i)?;
    let mut made: Vec<Clip> = Vec::new();
    for c in s.pieces.iter().map(|&k| p.clips[k].clone()) {
        let (a, b) = (from.max(c.at_ticks()), to.min(c.end_ticks()));
        if a >= b {
            made.push(c);
            continue;
        }
        let (before, rest) = c.halves(a - c.at_ticks()).map_or((None, c), |h| (Some(h.0), h.1));
        let (mut mid, after) = rest.halves(b - a).map_or((rest, None), |h| (h.0, Some(h.1)));
        mid.kind = Kind::Audio(take.to_owned());
        made.extend(before.into_iter().chain([mid]).chain(after));
    }
    let mut whole: Vec<Clip> = Vec::with_capacity(made.len());
    for c in made {
        match whole.last_mut() {
            Some(w) if w.kind == c.kind && w.end_ticks() == c.at_ticks() => {
                w.set_ticks(w.at_ticks(), w.len_ticks() + c.len_ticks(), w.offset_ticks());
                w.fades.1 = c.fades.1;
            }
            _ => whole.push(c),
        }
    }
    let plays = |c: &Clip| c.kind == Kind::Audio(take.to_owned()) && c.at_ticks() < to && c.end_ticks() > from;
    let mut chosen = None;
    let mut places = s.pieces.clone();
    // The pieces there keep their places in the list; more go at its end, and those left over leave it.
    for c in whole {
        let hit = plays(&c);
        let k = if places.is_empty() {
            p.clips.push(c);
            p.clips.len() - 1
        } else {
            let k = places.remove(0);
            p.clips[k] = c;
            k
        };
        chosen = chosen.or(hit.then_some(k));
    }
    places.sort_unstable();
    for k in places.into_iter().rev() {
        p.clips.remove(k);
        chosen = chosen.map(|c| if c > k { c - 1 } else { c });
    }
    chosen
}

/// Forgets the takes no piece of the stack plays; how many went.
pub fn keep_played(p: &mut Project, i: usize) -> usize {
    let Some(s) = stack(p, i) else { return 0 };
    let plays = |t: &PathBuf| s.pieces.iter().any(|&k| p.clips[k].kind == Kind::Audio(t.clone()));
    let kept: Vec<PathBuf> = s.takes.iter().filter(|t| plays(t)).cloned().collect();
    for &k in &s.pieces {
        p.clips[k].takes.clone_from(&kept);
    }
    s.takes.len() - kept.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::STEP;

    fn project() -> Project {
        let mut p = Project { clips: Vec::new(), ..Project::default() };
        let mut c = Clip::new(1, 16, 32, Kind::Audio("/c".into()));
        (c.offset, c.fades) = (4, (2, 3));
        c.takes = ["/a", "/b", "/c"].map(PathBuf::from).to_vec();
        p.clips.push(Clip::new(0, 0, 16, Kind::Pattern(0)));
        p.clips.push(c);
        p
    }

    fn pieces(p: &Project) -> Vec<(u32, u32, u32, String)> {
        let s = stack(p, p.clips.iter().position(|c| !c.takes.is_empty()).unwrap()).unwrap();
        let of = |k: &usize| {
            let c = &p.clips[*k];
            let Kind::Audio(t) = &c.kind else { panic!() };
            (c.at, c.len, c.offset, t.display().to_string())
        };
        s.pieces.iter().map(of).collect()
    }

    #[test]
    fn a_part_of_a_take_is_put_in_and_pieces_of_one_take_join_again() {
        let mut p = project();
        let at = |s: u32| s * STEP;
        let k = choose(&mut p, 1, Path::new("/a"), (at(24), at(32))).unwrap();
        let c = |at, len, off, t: &str| (at, len, off, t.to_owned());
        assert_eq!(pieces(&p), [c(16, 8, 4, "/c"), c(24, 8, 12, "/a"), c(32, 16, 20, "/c")]);
        assert_eq!((p.clips[k].at, p.clips[k].take_of()), (24, Some((1, 3))));
        // Over the seam of two pieces, then all of it from one take.
        choose(&mut p, k, Path::new("/b"), (at(28), at(40)));
        let want = [c(16, 8, 4, "/c"), c(24, 4, 12, "/a"), c(28, 12, 16, "/b"), c(40, 8, 28, "/c")];
        assert_eq!(pieces(&p), want);
        assert_eq!(stack(&p, k).unwrap().span, (at(16), at(48)));
        let k = choose(&mut p, k, Path::new("/c"), (0, at(99))).unwrap();
        assert_eq!((pieces(&p), p.clips.len()), (vec![c(16, 32, 4, "/c")], 2));
        assert_eq!(p.clips[k].fades, (2, 3), "its own fades are back at its ends");
        assert!(matches!(p.clips[0].kind, Kind::Pattern(0)), "other clips stay");
    }

    #[test]
    fn takes_no_piece_plays_are_forgotten() {
        let mut p = project();
        let k = choose(&mut p, 1, Path::new("/a"), (24 * STEP, 32 * STEP)).unwrap();
        assert_eq!(keep_played(&mut p, k), 1);
        assert_eq!(p.clips[k].takes, [PathBuf::from("/a"), PathBuf::from("/c")]);
        assert_eq!(stack(&p, 0), None);
        p.clips[k].reverse = true;
        assert_eq!(stack(&p, k), None, "played backwards the lanes would not line up");
    }
}
