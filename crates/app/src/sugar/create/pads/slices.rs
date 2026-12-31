//! The slices page: a loop's wave with its cuts to pull at, cut anew by its hits, its beats, evenly or at its
//! markers, looked at closely, and played into the pattern in its own order or another.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::super::kit::{self, S1, S2};
use super::super::style_icons::Icon;
use super::super::{Cr, Create, Note, SMALL, STEP, fade, hit, say};
use super::menu::{BEAT_CUTS, EVEN, GROUPS, Menu, source_name};
use super::{Edge, NEAR, Pd, SLICES, TOOL, aside, stem, tools};
use crate::create::look;
use crate::create::pads::{self, Look, Played, Source, Turn};
use crate::state::{State, Target};

/// Points within which a cut let along by hand goes to a hit, or to where the sound is still.
const SNAP: f32 = 7.0;
/// The least of the sound the wave shows, as a share of what is cut.
const CLOSEST: f32 = 0.002;

impl Create {
    /// The look of the loop the open kit is cut from, once it is made.
    pub(super) fn loop_look(&self) -> Option<&Look> {
        self.pads.look(&Source::File(self.kit()?.cut.clone()?))
    }

    /// How long the part cut into slices is.
    pub(super) fn loop_seconds(&self) -> Option<f64> {
        let (a, b) = self.kit()?.span()?;
        Some(self.loop_look()?.seconds * f64::from(b - a))
    }

    /// The open loop cut as `how` says from its look, the part of it cut now, and how many slices there is room for.
    pub(super) fn recut(&mut self, s: &mut State, how: impl FnOnce(&Look, (f32, f32), usize) -> Vec<(f32, f32)>) {
        let Some((span, room)) = self.kit().and_then(|k| Some((k.span()?, k.room()))) else { return };
        let Some(parts) = self.loop_look().map(|l| how(l, span, room)) else { return };
        if parts.len() > room {
            return say(s, format!("That is {} slices, and {room} pads are free", parts.len()));
        }
        self.edit();
        let i = self.pads.chosen;
        let Some(k) = self.kit_mut() else { return };
        k.recut(&parts);
        // On a slice still, where the chosen one is gone.
        let last = (0..k.pads.len()).rev().find(|&n| k.slice(n).is_some());
        let to = if k.slice(i).is_some() { i } else { last.unwrap_or(i) };
        self.choose_pad(to);
        let n = parts.len();
        say(s, format!("{n} slice{}", if n == 1 { "" } else { "s" }));
    }

    /// The loop, or `span` of it, cut at its hits as many of them as are taken now.
    pub(super) fn cut_at_hits(&mut self, s: &mut State, span: Option<(f32, f32)>) {
        let sense = self.pads.sense;
        self.recut(s, |l, now, room| l.at_hits(span.unwrap_or(now), sense, room));
    }

    /// The loop cut as row `n` of [`Menu::Slice`] says.
    pub(super) fn slice_by(&mut self, s: &mut State, n: usize) {
        let song = self.project.bpm;
        let bpm = f64::from(self.kit().and_then(|k| k.bpm).unwrap_or(song));
        let bar = f64::from(self.project.bar_steps()) / 4.0;
        let evens = 2 + BEAT_CUTS.len();
        let marks = evens + EVEN.len();
        match n {
            0 => self.cut_at_hits(s, None),
            1 => self.recut(s, |l, span, _| l.every(span, bar, bpm)),
            n if n < evens => self.recut(s, |l, span, _| l.every(span, BEAT_CUTS[n - 2].1, bpm)),
            n if n < marks => self.recut(s, |l, span, _| l.equal(span, EVEN[n - evens])),
            n if n == marks => {
                if self.loop_look().is_none_or(|l| l.marks.is_empty()) {
                    return say(s, "There are no markers in this file: the audio editor puts them there".into());
                }
                self.recut(s, |l, span, _| l.at_marks(span));
            }
            n if n > marks + 1 => self.pads_press(s, Pd::ChopHere),
            _ => {
                self.pads.view = None;
                self.cut_at_hits(s, Some((0.0, 1.0)));
            }
        }
    }

    /// Takes hold of the cut nearest the touch; away from every cut the slice under it is chosen and heard.
    pub(super) fn take_cut(&mut self, s: &mut State) {
        let (w, seen, x) = (self.pads.wave, self.pads.seen, self.tap.0);
        let place = |share: f32| w.x + (share - seen.0) / (seen.1 - seen.0).max(1e-6) * w.w;
        let share = seen.0 + (x - w.x) / w.w.max(1.0) * (seen.1 - seen.0);
        let Some(k) = self.kit() else { return };
        let parts: Vec<(usize, (f32, f32))> = (0..k.pads.len()).filter_map(|n| Some((n, k.slice(n)?))).collect();
        let last = k.last_slice().unwrap_or(0);
        let ends = k.span().map(|l| (Edge::Tail, (place(l.1) - x).abs()));
        let starts = parts.iter().map(|(n, part)| (Edge::Cut(*n), (place(part.0) - x).abs()));
        let near = starts.chain(ends).filter(|c| c.1 < NEAR).min_by(|a, b| a.1.total_cmp(&b.1));
        let under = parts.iter().find(|(_, part)| (part.0..part.1).contains(&share)).copied();
        // Close cuts leave no room between them: there the middle of a slice still chooses it.
        let narrow = under.map_or(NEAR, |(_, part)| ((place(part.1) - place(part.0)) * 0.3).min(NEAR));
        if let Some((edge, _)) = near.filter(|c| c.1 < narrow) {
            self.choose_pad(if let Edge::Cut(n) = edge { n } else { last });
            self.hold_edge(edge);
        } else if let Some((n, _)) = under {
            self.choose_pad(n);
            self.sound_pad(s);
        }
    }

    /// Where a cut dragged to share `at` goes: onto the hit near it, else to where it makes no click; just there
    /// while it is dragged finely.
    pub(super) fn snapped(&self, at: f32) -> f32 {
        let reach = SNAP / self.pads.wave.w.max(1.0) * (self.pads.seen.1 - self.pads.seen.0);
        let Some(l) = self.loop_look().filter(|_| !self.fine_drag) else { return at };
        l.hit_near(at, reach).unwrap_or_else(|| l.calm(at))
    }

    /// The part of the sound the page shows: what is looked at closely, else all that is cut with a little about it.
    fn slices_view(&self, span: (f32, f32)) -> (f32, f32) {
        let room = (span.1 - span.0) * 0.02;
        let whole = ((span.0 - room).max(0.0), (span.1 + room).min(1.0));
        self.pads.view.unwrap_or(whole)
    }

    /// The wave seen `by` times as wide, share `about` staying where it is.
    pub(super) fn zoom_slices(&mut self, about: f32, by: f32) {
        let Some(span) = self.kit().and_then(|k| k.span()) else { return };
        let (a, b) = self.slices_view(span);
        let least = CLOSEST * (span.1 - span.0);
        let wide = ((b - a) * by).max(least);
        self.pads.view = None;
        let whole = self.slices_view(span);
        if wide < (whole.1 - whole.0) * 0.999 {
            let left = (about - (about - a) / (b - a).max(1e-9) * wide).clamp(whole.0, whole.1 - wide);
            self.pads.view = Some((left, left + wide));
        }
    }

    /// Closer to the chosen slice and those beside it, or back to them all.
    pub(super) fn zoom_press(&mut self) {
        let i = self.pads.chosen;
        if self.pads.view.take().is_some() {
            return;
        }
        let Some(part) = self.kit().and_then(|k| k.slice(i)) else { return };
        let room = (part.1 - part.0) * 0.5;
        self.pads.view = Some(((part.0 - room).max(0.0), (part.1 + room).min(1.0)));
    }

    /// Two fingers on the wave: what was under each stays under it.
    pub(in crate::sugar::create) fn pads_pinch(&mut self, a: (f32, f32), b: (f32, f32)) {
        // What the first finger pulled before the second came is as it was.
        let before = self.pads.before.take();
        if self.pads.edge.take().is_some() && self.kit() != before.as_deref() {
            self.history.undo(&mut self.project);
        }
        if self.pads.page != SLICES {
            return;
        }
        let (w, seen) = (self.pads.wave, self.pads.seen);
        let share = |x: f32| seen.0 + (x - w.x) / w.w.max(1.0) * (seen.1 - seen.0);
        let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
        let (from, to) = *self.pads.pinch.get_or_insert((share(lo), share(hi.max(lo + 1.0))));
        let per = (to - from).max(1e-9) / (hi - lo).max(24.0);
        let Some(span) = self.kit().and_then(|k| k.span()) else { return };
        self.pads.view = None;
        let whole = self.slices_view(span);
        let wide = (per * w.w).max(CLOSEST * (span.1 - span.0));
        if wide < (whole.1 - whole.0) * 0.999 {
            let left = (from - (lo - w.x) * per).clamp(whole.0, whole.1 - wide);
            self.pads.view = Some((left, left + wide));
        }
    }

    /// The loop's slices written into the open pattern in the order `turn`, over what the channel had there. In
    /// another order than the loop's, they cut each other off as they are played.
    pub(super) fn loop_to_notes(&mut self, s: &mut State, turn: Turn) {
        let bpm = f64::from(self.project.bpm);
        let Some(played) = self.kit().and_then(|k| Some(k.played(self.loop_look()?.seconds, bpm))) else {
            return say(s, "Only a loop cut into slices has notes to give".into());
        };
        self.pads.seed = self.pads.seed.wrapping_add(1);
        let notes = turn.of(played, self.pads.seed);
        self.edit();
        if turn != Turn::AsPlayed
            && let Some(k) = self.kit_mut()
        {
            // In a group no other pad is in.
            let slices: Vec<usize> = (0..k.pads.len()).filter(|&i| k.slice(i).is_some()).collect();
            let others = |g: u8| (0..k.pads.len()).any(|i| k.pads[i].choke == g && !slices.contains(&i));
            let own = (1..=GROUPS).rev().find(|&g| !others(g)).unwrap_or(GROUPS);
            for i in slices {
                if k.pads[i].choke == 0 {
                    k.pads[i].choke = own;
                }
            }
        }
        // The rack's steps play the first pad: they go only where that is one of the slices.
        let first = self.project.channels[self.channel].step_key();
        let others = self.kit().map(|k| k.other_keys()).unwrap_or_default();
        let (pattern, channel) = (self.pattern, self.channel);
        let Some(pat) = self.project.patterns.get_mut(pattern) else { return };
        let ticks = |beats: f64| (beats * f64::from(super::super::PPQ)).round() as u32;
        let of = |n: &Played| Note::new(ticks(n.beat), ticks(n.beats).max(1), n.key, 100);
        // Drums and other loops on the pads keep their notes.
        let row = &mut pat.notes[channel];
        row.retain(|n| others.contains(&n.pitch));
        row.extend(notes.iter().map(of));
        if !others.contains(&first) {
            pat.steps[channel].fill(0);
            pat.hits[channel].clear();
        }
        let end = pat.notes[channel].iter().map(|n| n.at + n.len).max().unwrap_or(0);
        // A channel that goes round fewer steps would leave the rest out.
        if pat.loops[channel] * STEP < end {
            pat.loops[channel] = 0;
        }
        // Room for the whole loop, in bars.
        let bars = end.saturating_sub(STEP / 2).div_ceil(STEP * 16).max(1);
        if bars * 16 > pat.len {
            pat.resize(bars * 16);
        }
        say(s, format!("{} notes are in {}", notes.len(), self.project.patterns[pattern].name));
    }

    /// Every slice turned up to peak as the loudest does, as far as a pad's level goes.
    pub(super) fn level_slices(&mut self, s: &mut State) {
        let Some(k) = self.kit() else { return };
        let Some(l) = self.loop_look() else { return };
        let peaks: Vec<(usize, f32)> =
            (0..k.pads.len()).filter_map(|i| k.slice(i).map(|p| (i, l.peak(p.0, p.1)))).collect();
        let top = peaks.iter().map(|p| p.1).fold(0.0, f32::max);
        if top < 1e-4 {
            return say(s, "There is nothing to hear in it".into());
        }
        self.edit();
        let Some(k) = self.kit_mut() else { return };
        // What is all but silent stays so.
        for (i, peak) in peaks.into_iter().filter(|p| p.1 > top * 0.02) {
            // A layer's own level is over its pad's.
            let own = k.pads[i].layers[0].gain;
            k.pads[i].gain = (20.0 * (top / peak).log10() - own).clamp(-36.0, 12.0);
        }
        say(s, "Every slice is as loud as the loudest".into());
        self.sound_pad(s);
    }

    /// Every slice written as a WAV of its own, beside the screen.
    pub(super) fn slices_to_files(&mut self, s: &mut State) {
        let Some((kit, file)) = self.kit().and_then(|k| Some((k.clone(), k.cut.clone()?))) else { return };
        let Some(dir) = super::super::sound::own_dir("slices") else {
            return say(s, "No room to keep them".into());
        };
        if self.pads.writing.is_none() {
            say(s, format!("Writing the slices of {}", stem(&file)));
            self.pads.writing = Some(aside("create-slices", move || pads::slices_to_files(&kit, &dir)));
        }
    }

    pub(super) fn pad_slices_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some((file, span, fit, bpm, n)) =
            self.kit().and_then(|k| Some((k.cut.clone()?, k.span()?, k.fit, k.bpm, k.sliced())))
        else {
            let why = match &self.picked {
                Some((name, _)) => format!("{name} is picked"),
                None => "Pick a loop, a song or a stem in Browse first".to_owned(),
            };
            kit::empty(p, r, Icon::Split, "No loop on these pads", &why);
            let label = if self.pads.chopping.is_some() { "Cutting" } else { "Cut onto pads" };
            let b = Rect::new(r.x + r.w * 0.5 - 70.0, (r.y + r.h * 0.5 + 40.0).min(r.y + r.h - 40.0), 140.0, 36.0);
            let look = if self.picked.is_some() { kit::Look::On(kit::SUGAR) } else { kit::Look::Plain };
            kit::tool(p, s, b, (Some(Icon::Split), label), look, Target::Create(Cr::Pads(Pd::ChopHere)));
            return;
        };
        let tempo = format!("{:.0}", bpm.unwrap_or(self.project.bpm));
        let items = [
            ("Hits", false, Pd::Menu(Menu::Hits)),
            ("Slice by", false, Pd::Menu(Menu::Slice)),
            ("Cut", false, Pd::CutHere),
            ("Join", false, Pd::Join),
            ("Zoom", self.pads.view.is_some(), Pd::Zoom),
            (&tempo, false, Pd::Menu(Menu::Tempo)),
            ("Follow", fit, Pd::Fit),
            ("To notes", false, Pd::Menu(Menu::Notes)),
        ];
        let y = r.y + tools(p, s, Rect::new(r.x, r.y, r.w, TOOL), &items) + 15.0;
        let line = format!("{}: {n} slice{}", source_name(&Source::File(file.clone())), if n == 1 { "" } else { "s" });
        p.text_in(r.x, y - 4.0, r.w, SMALL, &line);
        let wave = Rect::new(r.x, y, r.w, (r.y + r.h - y).clamp(48.0, 320.0));
        let seen = match self.pads.edge {
            Some(_) => self.pads.seen,
            None => self.slices_view(span),
        };
        let chosen = self.pads.chosen;
        let bright = self.kit().and_then(|k| k.slice(chosen)).unwrap_or(span);
        self.draw_wave(p, wave, &Source::File(file), seen, bright);
        let place = |share: f32| wave.x + (share - seen.0) / (seen.1 - seen.0).max(1e-6) * wave.w;
        let shown = |x: f32| (wave.x - 1.0..=wave.x + wave.w + 1.0).contains(&x);
        let Some(k) = self.kit() else { return };
        let mut last = f32::MIN;
        let slices = (0..k.pads.len()).filter_map(|i| Some((i, k.slice(i)?)));
        for (nth, (i, part)) in slices.enumerate() {
            let x = place(part.0);
            // What plays now is washed in light.
            let (a, b) = (x.max(wave.x), place(part.1).min(wave.x + wave.w));
            let lit = self.pad_struck(i);
            if lit > 0.0 && b > a {
                p.rect(a, wave.y, b - a, wave.h, 0.0, fade(look::HEAD, (lit * 14.0) as u32));
            }
            if !shown(x) {
                continue;
            }
            let ink = if i == chosen { look::HEAD } else { fade(look::HEAD, 0x90) };
            p.rect(x - 0.75, wave.y, 1.5, wave.h, 0.0, ink);
            p.tri([(x - 5.0, wave.y), (x + 5.0, wave.y), (x, wave.y + 7.0)], 0.5, ink);
            if x - last > 20.0 {
                p.text(x + 5.0, wave.y + wave.h - 6.0, kit::CAPTION, &(nth + 1).to_string());
                last = x;
            }
        }
        let x = place(span.1);
        if shown(x) {
            p.rect(x - 0.75, wave.y, 1.5, wave.h, 0.0, fade(look::HEAD, 0x90));
        }
        // Seen closely, where in the loop this is.
        if self.pads.view.is_some() {
            let (a, wide) = (span.0, (span.1 - span.0).max(1e-6));
            let u = |share: f32| ((share - a) / wide).clamp(0.0, 1.0) * (wave.w - 2.0 * S2);
            let y = wave.y + wave.h - 3.0;
            p.rect(wave.x + S2, y, wave.w - 2.0 * S2, 2.0, 1.0, kit::INK3);
            p.rect(wave.x + S2 + u(seen.0), y, (u(seen.1) - u(seen.0)).max(S1), 2.0, 1.0, look::HEAD);
        }
        hit(s, wave, Target::Create(Cr::Pads(Pd::Wave)));
    }
}
