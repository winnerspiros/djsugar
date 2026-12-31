//! Ideas in the piano roll: what a suggesting tool hears of the other channels, the chords that go well next, the key
//! found from the notes, and a whole tune over channels of its own.

use djsugar_studio::instrument::presets::PRESETS;

use super::pianoroll_chords as chords;
use super::pianoroll_tools::{Around, Tool, fitted, suggested};
use super::*;
use crate::create::suggest::{self, Changes, Chord, Home};

/// Chords offered to go on with.
const NEXT: usize = 8;
/// The parts of a whole tune, in the order they are made: each hears those before it. A part's name and sound, the
/// words by which a channel is known to be one already, and what makes its notes.
const PARTS: [(&str, &str, &[&str], Tool); 3] = [
    ("Chords", "Suitcase", &["chord", "keys", "piano", "pad", "organ", "string"], Tool::Chords),
    ("Bass", "Finger bass", &["bass", "808", "sub"], Tool::Bass),
    ("Melody", "Future pluck", &["melody", "lead", "pluck", "bell"], Tool::Melody),
];

impl Create {
    /// What the pattern's channels but `but` play that has a pitch and is heard, and when the kick falls.
    pub(super) fn roll_around(&self, but: usize) -> Around {
        let mut out = Around::default();
        let Some(pat) = self.project.patterns.get(self.pattern) else { return out };
        out.round = pat.ticks();
        for (c, ch) in self.project.channels.iter().enumerate().filter(|(c, ch)| *c != but && !ch.mute) {
            let own = pat.loop_of(c) * STEP;
            let (key, pitched) = (ch.step_key(), ch.pitched());
            let kick = matches!(ch.sound, Sound::Drum(0)) || ch.name.to_lowercase().contains("kick");
            if !pitched && !kick {
                continue;
            }
            let part: Vec<Note> = pat.step_notes(c, key, pitched).chain(pat.notes[c].iter().copied()).collect();
            // One that comes round sooner than the pattern does is heard as often as it plays.
            for at in (0..out.round).step_by(own.max(STEP) as usize) {
                let round = part.iter().filter(|n| !n.mute && n.at < own).map(|n| Note { at: n.at + at, ..*n });
                if kick {
                    out.kicks.extend(round.map(|n| n.at));
                } else {
                    let by = ch.pitch.round() as i8;
                    out.notes.extend(round.map(|n| Note { pitch: n.pitch.saturating_add_signed(by).min(127), ..n }));
                }
            }
        }
        out.kicks.sort_unstable();
        out
    }

    /// The other channels' notes and the open one's.
    fn roll_all(&self) -> Vec<Note> {
        let mut all = self.roll_around(self.channel).notes;
        all.extend(self.roll_notes().iter().filter(|n| !n.mute));
        all
    }

    fn home(&self) -> Home {
        Home::new(self.project.root, self.project.scale)
    }

    /// How many bars a suggestion starts with: the pattern's own, or four where nothing sets a length yet.
    pub(super) fn idea_bars(&self) -> i32 {
        let bar = (self.project.bar_steps() * STEP).max(1);
        let bars = self.project.patterns.get(self.pattern).map_or(1, |p| p.ticks().div_ceil(bar));
        let tune = !self.roll_all().is_empty();
        if bars <= 1 && !tune { 4 } else { bars.clamp(1, 16) as i32 }
    }

    /// The chord before the marker, when one plays there, and those that go well after it, over what other channels
    /// play from there on.
    pub(super) fn roll_next(&self) -> (Option<Chord>, Vec<Chord>) {
        let (at, bar) = (self.roll.marker, (self.project.bar_steps() * STEP).max(1));
        let (all, home) = (self.roll_all(), self.home());
        let cut = |from: u32, to: u32| -> Vec<Note> {
            let part = |n: &Note| {
                let (start, end) = (n.at.max(from), (n.at + n.len).min(to));
                (end > start).then(|| Note { at: start - from, len: end - start, ..*n })
            };
            all.iter().filter_map(part).collect()
        };
        // The last bars tell what the chord is as well as the whole song does.
        let start = at.next_multiple_of(bar).saturating_sub(4 * bar);
        let near = |n: &Note| n.at < at && n.at + n.len + bar > at;
        let before =
            all.iter().any(near).then(|| Changes::hear(&cut(start, at), &home, bar, at - start).at(at - 1 - start));
        let heard = suggest::listen(&cut(at, at + bar), bar, 1)[0];
        (before, suggest::next(before, &heard, &home, NEXT))
    }

    /// The names of [`Create::roll_next`]'s, for their buttons.
    pub(super) fn roll_next_names(&self) -> Vec<String> {
        let keys = |c: &Chord| [0, c.third, c.fifth].map(|t| 48 + c.root + t);
        self.roll_next().1.iter().filter_map(|c| chords::named(keys(c).into_iter())).collect()
    }

    /// The keys of offer `n`, near where the chord before it lies.
    pub(super) fn roll_next_keys(&self, n: usize) -> Option<Vec<u8>> {
        let (before, offers) = self.roll_next();
        let way: Vec<Chord> = before.into_iter().chain([*offers.get(n)?]).collect();
        suggest::voiced(&way, &self.home(), 3, 0, 60).pop()
    }

    /// Sets the song's key to the one its notes are in; what to say of it.
    pub(super) fn find_key(&mut self) -> String {
        match suggest::key_of(&self.roll_all()) {
            Some((root, scale)) => {
                (self.project.root, self.project.scale) = (root, scale);
                let mut name = String::new();
                self.roll_key_name(&mut name);
                format!("These notes are in {name}")
            }
            None => "Too few notes to tell the key: put some in first".into(),
        }
    }

    /// The other channels of the open pattern made to come round after `len` steps, when it has grown past that; so a
    /// bar of drums goes on under four bars of chords.
    pub(super) fn go_round(&mut self, len: u32) {
        let on = self.channel;
        let Some(pat) = self.project.patterns.get_mut(self.pattern) else { return };
        if pat.ticks() <= len * STEP {
            return;
        }
        for c in (0..pat.steps.len()).filter(|c| *c != on) {
            let within = pat.notes[c].iter().all(|n| n.at < len * STEP);
            if pat.loops[c] == 0 && within && !pat.is_empty(c) {
                pat.loops[c] = len;
            }
        }
    }

    /// Chords, a bass and a melody over the open pattern, each on a channel of its own that is there already or new;
    /// a part the song has notes for stays as it is, and is what the others follow. Pressed again, the next idea takes
    /// the place of the last. What to say of it.
    pub(super) fn whole_tune(&mut self) -> String {
        self.edit();
        self.clear_last();
        let (was, len) = (self.channel, self.project.patterns[self.pattern].ticks() / STEP);
        let bars = self.idea_bars();
        self.roll.tune_idea = self.roll.tune_idea % 99 + 1;
        let mut made = Vec::new();
        for (name, sound, words, tool) in PARTS {
            let known = |ch: &crate::create::Channel| {
                let name = ch.name.to_lowercase();
                ch.pitched() && words.iter().any(|w| name.contains(w))
            };
            let pat = &self.project.patterns[self.pattern];
            let there: Vec<usize> =
                (0..self.project.channels.len()).filter(|&c| known(&self.project.channels[c])).collect();
            if there.iter().any(|&c| !pat.is_empty(c)) {
                continue;
            }
            let c = there.first().copied().unwrap_or_else(|| {
                let of = PRESETS.iter().position(|p| p.name == sound).unwrap_or(0);
                self.project.add_channel(name, Sound::Preset(of as u16))
            });
            let mut k = tool.start();
            fitted(tool, &[], &[], bars, &mut k);
            k[0] = self.roll.tune_idea;
            let around = self.roll_around(c);
            let (notes, _) = suggested(tool, &[], &[], &k, &self.roll_ctx(), &around);
            self.roll.tune.push((self.project.channels[c].id, notes.clone()));
            self.project.patterns[self.pattern].notes[c] = notes;
            self.channel = c;
            self.go_round(len);
            made.push(name);
        }
        if made.is_empty() {
            self.channel = was;
        }
        self.roll.centre = true;
        match made.as_slice() {
            [] => "Chords, bass and melody are all there: take one away to hear another idea for it".into(),
            [one] => format!("{one} made to fit"),
            [first, rest @ ..] => {
                format!("{first} and {} made to fit: again for another idea", rest.join(" and ").to_lowercase())
            }
        }
    }

    /// Takes away the last whole tune's notes where nobody has changed them.
    fn clear_last(&mut self) {
        let last = std::mem::take(&mut self.roll.tune);
        for (id, notes) in last {
            let Some(c) = self.project.channels.iter().position(|ch| ch.id == id) else { continue };
            if let Some(n) = self.project.patterns[self.pattern].notes.get_mut(c).filter(|n| **n == notes) {
                n.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::pianoroll::{Menu, Pr};
    use super::super::tests::paint_at;
    use super::*;

    const PHONE: (f32, f32) = (891.0, 411.0);
    const BAR: u32 = 16 * STEP;

    /// A new project with its bass channel open in the piano roll.
    fn open((w, h): (f32, f32)) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        (s.create.section, s.create.channel) = (PIANO, 4);
        paint_at(&mut s, w, h);
        s
    }

    fn tap(s: &mut State, (w, h): (f32, f32), t: Pr) {
        paint_at(s, w, h);
        let t = Cr::Roll(t);
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        s.create_release(t, at);
        paint_at(s, w, h);
    }

    fn chord(at: u32, keys: [u8; 3]) -> [Note; 3] {
        keys.map(|k| Note::new(at, BAR, k, 100))
    }

    #[test]
    fn a_bass_is_suggested_with_the_kick_and_the_drums_go_on_under_it() {
        let mut s = open(PHONE);
        let keys = s.create.project.add_channel("Keys", Sound::Preset(0));
        s.create.project.patterns[0].notes[keys].extend([chord(0, [57, 60, 64]), chord(BAR, [53, 57, 60])].concat());
        let before = s.create.project.clone();
        tap(&mut s, PHONE, Pr::Menu(Menu::Ideas));
        tap(&mut s, PHONE, Pr::Tool(Tool::Bass));
        let pat = &s.create.project.patterns[0];
        // The kick's one bar is not said to come round, so it plays in the first alone, as the project stood.
        assert_eq!(pat.notes[4].iter().map(|n| (n.at / STEP, n.pitch % 12)).collect::<Vec<_>>()[0], (0, 9));
        assert!(!pat.notes[4].is_empty());
        s.create.roll_do(Pr::Done(false));
        assert_eq!(s.create.project, before, "let go, nothing has changed");
        tap(&mut s, PHONE, Pr::Menu(Menu::Ideas));
        tap(&mut s, PHONE, Pr::Tool(Tool::Bass));
        s.create.roll_do(Pr::Done(true));
        assert_ne!(s.create.project, before);
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(s.create.project, before, "one step of undo");
    }

    #[test]
    fn four_bars_of_chords_have_the_drums_go_round_under_them() {
        let mut s = open(PHONE);
        let before = s.create.project.clone();
        s.create.roll_do(Pr::Tool(Tool::Chords));
        let pat = &s.create.project.patterns[0];
        assert_eq!((pat.ticks(), &pat.loops[..5]), (4 * BAR, &[16, 16, 16, 0, 0][..]), "what plays goes round");
        let kicks = s.create.roll_around(4).kicks;
        assert_eq!(kicks.len(), 16, "four a bar: {kicks:?}");
        s.create.roll_do(Pr::Done(true));
        assert_eq!(s.create.project.patterns[0].loops[0], 16);
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(s.create.project, before);
    }

    #[test]
    fn the_next_chords_follow_the_last_and_go_in_at_the_marker() {
        let mut s = open(PHONE);
        assert_eq!(s.create.roll_next_names()[0], "Cm", "a song in C minor starts at home");
        // G, the fifth that leads there.
        s.create.project.patterns[0].notes[4].extend(chord(0, [55, 59, 62]));
        s.create.roll.marker = BAR;
        let names = s.create.roll_next_names();
        assert_eq!((names[0].as_str(), names.len()), ("Cm", NEXT));
        tap(&mut s, PHONE, Pr::Menu(Menu::Ideas));
        tap(&mut s, PHONE, Pr::Next(0));
        let new: Vec<Note> = s.create.roll_notes()[3..].to_vec();
        assert!(new.iter().all(|n| (n.at, n.len) == (BAR, BAR) && [0, 3, 7].contains(&(n.pitch % 12))), "{new:?}");
        assert_eq!((new.len(), s.create.roll.marker), (3, 2 * BAR));
        assert_eq!(s.create.roll.menu, Some(Menu::Ideas), "the list stays for the one after");
    }

    #[test]
    fn a_long_song_is_heard_for_its_last_bars() {
        let mut s = open(PHONE);
        let bars = 120;
        // C, F, G and A minor, round and round.
        let round = [[60u8, 64, 67], [60, 65, 69], [59, 62, 67], [57, 60, 64]];
        let song = (0..bars).flat_map(|b| chord(b * BAR, round[b as usize % 4]));
        s.create.project.patterns[0].notes[4].extend(song);
        (s.create.project.root, s.create.project.scale) = (0, 1);
        s.create.roll.marker = bars * BAR;
        let (before, offers) = s.create.roll_next();
        assert_eq!(before, Some(Chord { root: 9, third: 3, fifth: 7 }));
        assert_eq!(offers.len(), NEXT);
        s.create.roll.marker = 2 * BAR + BAR / 2;
        let (before, _) = s.create.roll_next();
        assert_eq!(before, Some(Chord { root: 7, third: 4, fifth: 7 }), "within G's bar");
    }

    #[test]
    fn the_key_is_set_from_the_notes_and_undone() {
        let mut s = open(PHONE);
        s.create.roll_do(Pr::FindKey);
        assert_eq!((s.create.project.root, s.create.project.scale), (0, 2), "too few notes change nothing");
        let v = [62u8, 64, 66, 67, 69, 71, 73, 74, 69, 62].iter().zip(0..).map(|(&k, i)| Note::new(i * 48, 48, k, 100));
        s.create.project.patterns[0].notes[4].extend(v);
        s.create.roll_do(Pr::FindKey);
        assert_eq!((s.create.project.root, s.create.project.scale), (2, 1), "D major");
        paint_at(&mut s, PHONE.0, PHONE.1);
        assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("D Major")));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!((s.create.project.root, s.create.project.scale), (0, 2));
    }

    #[test]
    fn a_whole_tune_fills_what_is_missing_and_each_press_is_another() {
        let mut s = open(PHONE);
        tap(&mut s, PHONE, Pr::Menu(Menu::Ideas));
        tap(&mut s, PHONE, Pr::WholeTune);
        let part = |s: &State, name: &str| {
            let p = &s.create.project;
            let c = p.channels.iter().position(|c| c.name == name).unwrap_or_else(|| panic!("no {name}"));
            p.patterns[0].notes[c].clone()
        };
        let first = ["Chords", "Bass", "Melody"].map(|n| part(&s, n));
        assert!(first.iter().all(|v| !v.is_empty()));
        assert_eq!(s.create.project.channels.len(), 7, "the bass there was is used");
        assert_eq!(s.create.project.patterns[0].ticks(), 4 * BAR);
        assert_eq!(s.create.project.patterns[0].loops[0], 16, "the drums go on under it");
        s.create.roll_do(Pr::WholeTune);
        let second = ["Chords", "Bass", "Melody"].map(|n| part(&s, n));
        assert_eq!(s.create.project.channels.len(), 7);
        assert_ne!(first, second);
        // A part changed by hand is the player's: it stays, and the others follow it.
        let c = s.create.project.channels.iter().position(|c| c.name == "Chords").unwrap();
        s.create.project.patterns[0].notes[c].truncate(6);
        let mine = part(&s, "Chords");
        s.create.roll_do(Pr::WholeTune);
        assert_eq!(part(&s, "Chords"), mine);
        assert_ne!(part(&s, "Melody"), second[2]);
    }

    #[test]
    fn the_dice_give_another_idea_and_come_round() {
        let mut s = open(PHONE);
        for t in [Tool::Chords, Tool::Melody, Tool::Bass, Tool::Riff] {
            s.create.roll_do(Pr::Tool(t));
            let k = t.idea_knob().expect("it has many");
            let first = s.create.roll_notes().to_vec();
            let mut seen = vec![first.clone()];
            for _ in 0..4 {
                tap(&mut s, PHONE, Pr::Another);
                seen.push(s.create.roll_notes().to_vec());
            }
            assert!(seen[1..].iter().any(|v| *v != first), "{t:?}");
            assert_eq!(s.create.roll.knobs[t as usize][k], 5);
            s.create.roll.knobs[t as usize][k] = t.knobs()[k].hi;
            tap(&mut s, PHONE, Pr::Another);
            assert_eq!((s.create.roll.knobs[t as usize][k], s.create.roll_notes()), (1, first.as_slice()), "{t:?}");
            s.create.roll_do(Pr::Done(false));
        }
    }

    #[test]
    fn the_suggesting_tools_fit_every_screen() {
        for size in [PHONE, (411.0, 891.0), (1920.0, 1080.0)] {
            for t in Tool::ALL.into_iter().filter(|t| t.suggests()) {
                let mut s = open(size);
                s.create.project.patterns[0].notes[4].extend(chord(0, [57, 60, 64]));
                s.create.roll_do(Pr::Tool(t));
                paint_at(&mut s, size.0, size.1);
                for k in 0..t.knobs().len() {
                    let r = s.rect_of(Target::Create(Cr::Roll(Pr::Knob(k as u8))));
                    let r = r.unwrap_or_else(|| panic!("{t:?} knob {k} at {size:?}"));
                    assert!(r.y + r.h <= size.1 + 0.5 && r.x + r.w <= size.0 + 0.5 && r.h >= TOUCH, "{t:?} {k}: {r:?}");
                }
            }
        }
    }
}
