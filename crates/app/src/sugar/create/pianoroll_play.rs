//! Playing from the piano roll: from the marker or a place touched, on to a place tapped while it plays, and round a
//! part of the pattern.

use super::Create;
use super::pianoroll::TWICE;
use crate::create::render::What;
use crate::create::{Kind, STEP};
use crate::state::State;

impl Create {
    /// The place notes would land on nearest to `tick`.
    pub(super) fn snapped(&self, tick: f32) -> u32 {
        let snap = self.snap_ticks() as f32;
        ((tick.max(0.0) / snap).round() * snap) as u32
    }

    /// Plays from `tick` of the open pattern: the pattern alone, or the song from there in the first clip of it.
    pub(super) fn roll_play(&mut self, s: &mut State, tick: u32) {
        // The launcher plays clips in time with each other: no one place of a pattern is where it starts.
        if self.what() == What::Launched {
            return super::say(s, "Clips are being launched. Turn Launch off to hear a place of the pattern".into());
        }
        // Past the part played round, all of the pattern is wanted again.
        if self.roll.part.is_some_and(|(a, b)| tick < a || tick >= b) {
            self.roll.part = None;
        }
        if self.what() == What::Song {
            let step = tick / STEP;
            let of = |c: &&crate::create::Clip| c.kind == Kind::Pattern(self.pattern) && !c.mute;
            let on = |c: &crate::create::Clip| step >= c.offset && step < c.offset + c.len;
            let Some(at) = self.project.clips.iter().filter(of).filter(|c| on(c)).map(|c| c.at + step - c.offset).min()
            else {
                return super::say(s, "The song does not play this place. Switch to Pattern to hear it".into());
            };
            // A loop elsewhere in the song would play that instead.
            if self.project.looped.is_some_and(|(a, b)| at < a || at >= b) {
                self.edit();
                self.project.looped = None;
            }
            self.cursor = at;
        }
        let plan = self.plan(false);
        let what = self.what();
        if !self.start(s) {
            return;
        }
        let Some(live) = &mut self.live else { return };
        live.plan(plan);
        live.sync(&self.project, what);
        if let What::Pattern(i) = what {
            let len = self.project.patterns.get(i).map_or(0, |p| p.ticks());
            live.play_at(if tick < len { tick } else { 0 });
        } else {
            live.play();
        }
    }

    /// The ruler tapped at `tick`: the marker goes there, and the sound with it while the pattern plays; tapped
    /// twice, it plays from there.
    pub(super) fn ruler_tapped(&mut self, tick: f32) {
        let now = crate::clock::now();
        let twice = self.roll.ruled.replace(now).is_some_and(|t| now - t < TWICE);
        self.roll.marker = self.snapped(tick);
        let plays = matches!(self.what(), What::Pattern(_)) && self.live.as_ref().is_some_and(|l| l.playing());
        if twice || plays {
            self.roll.cue = Some(self.roll.marker);
        } else {
            self.roll.part = None;
        }
    }

    /// The ruler dragged from one tick to another: that part is played round.
    pub(super) fn ruler_dragged(&mut self, from: f32, to: f32) {
        let (a, b) = (self.snapped(from.min(to)), self.snapped(from.max(to)));
        self.roll.part = (b > a).then_some((a, b));
        if b > a {
            self.roll.marker = a;
        }
    }

    /// The span of the chosen notes, out to the snap, played round; asked again, or with none chosen, all is.
    pub(super) fn roll_round(&mut self) {
        let notes = self.roll_notes();
        let sel = || self.roll.sel.iter().filter_map(|&i| notes.get(i));
        let span = sel().map(|n| n.at).min().zip(sel().map(|n| n.at + n.len).max());
        let snap = self.snap_ticks();
        let part = span.map(|(a, b)| (a / snap * snap, b.next_multiple_of(snap)));
        self.roll.part = part.filter(|_| self.roll.part.is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::super::Cr;
    use super::super::pianoroll::Pr;
    use super::super::pianoroll::tests::{DESK, at, mode, open, shift, swipe};
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::live::Live;
    use crate::state::Key;

    /// A pattern of a bar with the studio ready, and what runs it `n` frames on, giving the steps played at.
    fn playing() -> (State, impl FnMut(&mut State, usize) -> Vec<f32>) {
        let mut s = open(DESK, &[(0, 1, 60), (4, 2, 62), (8, 1, 64)]);
        s.create.project.patterns[0].resize(16);
        let (live, mut voice) = Live::start(&s.create.project, s.create.what(), 48_000.0);
        s.create.live = Some(live);
        let run = move |s: &mut State, n: usize| {
            let mut out = Vec::new();
            for _ in 0..n {
                paint_at(s, DESK.0, DESK.1);
                let (mut l, mut r) = (vec![0.0f32; 480], vec![0.0f32; 480]);
                voice.render(&mut l, &mut r);
                out.extend(s.create.playhead());
            }
            out
        };
        (s, run)
    }

    fn ruler(s: &mut State, path: &[f32]) {
        let path: Vec<_> = path.iter().map(|&step| (at(s, step, 60).0, s.create.roll.grid.r.y - 5.0)).collect();
        swipe(s, Pr::Ruler, &path);
    }

    #[test]
    fn it_plays_from_the_marker_and_a_tap_on_the_ruler_moves_what_plays() {
        let (mut s, mut run) = playing();
        ruler(&mut s, &[8.0]);
        assert!(run(&mut s, 3).is_empty(), "one tap only puts the marker there");
        s.create_key(Key::Space, shift());
        let at = run(&mut s, 5);
        assert!(at.last().is_some_and(|x| (8.0..9.5).contains(x)), "{at:?}");
        s.create.roll.ruled = None;
        ruler(&mut s, &[4.0]);
        let at = run(&mut s, 5);
        assert!(at.last().is_some_and(|x| (4.0..5.5).contains(x)), "{at:?}");
        assert_eq!(s.create.roll.marker, 4 * STEP);
    }

    #[test]
    fn a_second_tap_on_the_ruler_plays_and_so_does_a_tap_with_hear() {
        let (mut s, mut run) = playing();
        ruler(&mut s, &[8.0]);
        ruler(&mut s, &[8.0]);
        let from = run(&mut s, 5);
        assert!(from.last().is_some_and(|x| (8.0..9.5).contains(x)), "{from:?}");
        mode(&mut s, super::super::pianoroll::Mode::Hear);
        let to = at(&s, 12.0, 60);
        swipe(&mut s, Pr::Grid, &[to]);
        let from = run(&mut s, 5);
        assert!(from.last().is_some_and(|x| (12.0..13.5).contains(x)), "{from:?}");
    }

    #[test]
    fn a_part_dragged_on_the_ruler_plays_round_until_the_ruler_is_tapped() {
        let (mut s, mut run) = playing();
        ruler(&mut s, &[4.1, 6.0, 7.9]);
        assert_eq!(s.create.roll.part, Some((4 * STEP, 8 * STEP)));
        s.create.roll.sel.clear();
        s.create_press(Cr::Play, (0.0, 0.0));
        // Four steps are half a second at 120: this goes round more than once.
        let at = run(&mut s, 150);
        assert!(at.iter().all(|x| (3.9..8.1).contains(x)), "{at:?}");
        assert!(at.windows(2).filter(|w| w[1] < w[0]).count() >= 2, "it comes round");
        s.create.roll.part = None;
        let on = run(&mut s, 120);
        assert!(on.iter().any(|x| *x > 9.0), "then the whole pattern plays on: {on:?}");
        // Another pattern has none of it.
        s.create.roll.part = Some((0, STEP));
        s.create.pattern = s.create.project.add_pattern();
        s.create.roll_clamp();
        assert_eq!(s.create.roll.part, None);
    }

    #[test]
    fn the_chosen_notes_play_round_out_to_the_snap() {
        let (mut s, _) = playing();
        s.create.roll.sel = vec![1];
        s.create.roll_do(Pr::Round);
        assert_eq!(s.create.roll.part, Some((4 * STEP, 6 * STEP)));
        s.create.roll_do(Pr::Round);
        assert_eq!(s.create.roll.part, None);
    }

    #[test]
    fn a_tap_on_the_ruler_leaves_launched_clips_playing() {
        let (mut s, mut run) = playing();
        s.create.launch = true;
        s.create.project.clips = vec![crate::create::Clip::new(0, 0, 16, Kind::Pattern(0))];
        s.create.project.clips[0].launched = true;
        assert_eq!(s.create.what(), What::Launched);
        s.create_press(Cr::Play, (0.0, 0.0));
        let was = run(&mut s, 30);
        ruler(&mut s, &[2.0]);
        assert!(s.create.roll.cue.is_none());
        s.create.roll_do(Pr::FromMarker);
        let on = run(&mut s, 5);
        assert!(on.first() > was.last(), "it plays on: {was:?} {on:?}");
    }

    #[test]
    fn in_the_song_it_plays_the_clip_of_the_pattern() {
        let (mut s, mut run) = playing();
        s.create.song = true;
        s.create.project.clips = vec![crate::create::Clip::new(0, 32, 16, Kind::Pattern(0))];
        s.create.roll.cue = Some(4 * STEP);
        let at = run(&mut s, 5);
        assert!(at.last().is_some_and(|x| (36.0..37.5).contains(x)), "{at:?}");
        assert!(s.create.roll_head().is_some_and(|x| (4.0..5.5).contains(&x)));
    }
}
