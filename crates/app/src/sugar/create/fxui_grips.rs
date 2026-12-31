//! The picture of a designed kick, 808 or drum: how its pitch and its loudness fall, drawn over the note as it
//! sounds, and turned by hand; and of a string, where it is plucked and heard and how long it rings. Every grip stands where its knobs put it; dragged, its knobs are turned until it
//! stands under the finger.

use djsugar_studio::instrument::knobs::seconds;
use djsugar_studio::instrument::{InstrumentSpec, Kind, boom, drum, struck};
use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::Fx;
use super::fxui_pics::trace;
use super::kit::{self, S1, S2, S3, S4};
use super::mixer::TINY;
use super::{Cr, Create, fade, hit};
use crate::create::knobs::CHANNEL_KNOB;
use crate::create::look;
use crate::state::{State, Target};

/// Seconds across the picture, laid out so that the first hundredth has a seventh of it: a kick is made there.
pub(super) const SPAN: f32 = 4.0;
/// Semitones at the bottom and the top of the pitch.
const LOWEST: f32 = -12.0;
const HIGHEST: f32 = 84.0;
/// How near a finger has to come to a grip to take it.
const REACH: f32 = 40.0;
/// Halvings that find a knob's place.
const HALVINGS: usize = 18;

/// How far across the moment `t` stands, and the moment that stands there.
fn across(t: f32) -> f32 {
    (t / SPAN).clamp(0.0, 1.0).cbrt()
}

pub(super) fn moment(u: f32) -> f32 {
    SPAN * u * u * u
}

/// How far up `semitones` over the note stand.
fn up(semitones: f32) -> f32 {
    ((semitones - LOWEST) / (HIGHEST - LOWEST)).clamp(0.0, 1.0)
}

/// A finger is dragging, not tapping, once it is this far from where it came down.
const STILL: f32 = 6.0;

/// The grip a finger holds: which, where it stood and the finger with it, and whether it is dragged and has turned
/// a knob.
#[derive(Clone, Copy, Debug)]
pub(super) struct Held {
    n: usize,
    from: (f32, f32),
    tap: (f32, f32),
    dragged: bool,
    turned: bool,
}

/// What a finger takes on the picture: where it stands (0 to 1 across, and up its lane) and the knobs that move it.
#[derive(Clone, Copy, Debug)]
struct Grip {
    /// On the loudness, or on the pitch over it.
    loud: bool,
    at: (f32, f32),
    turns: (Option<usize>, Option<usize>),
}

fn grip(loud: bool, at: (f32, f32), x: Option<usize>, y: Option<usize>) -> Grip {
    Grip { loud, at, turns: (x, y) }
}

/// Whether an instrument has such a picture.
pub(super) fn drawn(kind: &Kind) -> bool {
    matches!(kind, Kind::Boom | Kind::Drum | Kind::Struck)
}

/// The key drawn: the one a note is played at to be heard for the picture.
pub(super) const KEY: u8 = 48;

/// What is left `t` seconds in of what is a thousandth as loud after `over`: half of it a tenth of the way.
fn faded(t: f32, over: f32) -> f32 {
    0.001f32.powf(t / over)
}

/// The pitch over the note, how loud it is, and for a drum its noise, `t` seconds in.
fn curves(spec: &InstrumentSpec) -> impl Fn(f32) -> (f32, f32, f32) + use<> {
    let boomed = (spec.kind == Kind::Boom).then(|| boom::Curves::new(|i| spec.value(i)));
    let knob = |i| spec.value(i);
    let (drop, drop_time) = (knob(drum::DROP), seconds(knob(drum::DROP_TIME)).max(1e-4));
    let (body, decay) = (knob(drum::BODY), seconds(knob(drum::DECAY)) + 0.003);
    let (noise, hiss) = (knob(drum::NOISE), seconds(knob(drum::NOISE_DECAY)) + 0.003);
    let rings = (spec.kind == Kind::Struck).then(|| struck::rings(knob, f32::from(KEY)));
    move |t| match (&boomed, rings) {
        (Some(c), _) => (c.pitch(t), c.level(t), 0.0),
        (_, Some(rings)) => (0.0, faded(t, rings), 0.0),
        _ => (drop * faded(t, drop_time), body * faded(t, decay), noise * faded(t, hiss)),
    }
}

fn grips(spec: &InstrumentSpec) -> Vec<Grip> {
    let curve = curves(spec);
    let knob = |i| spec.value(i);
    let pitch = |t: f32| (across(t), up(curve(t).0));
    if spec.kind == Kind::Boom {
        let c = boom::Curves::new(knob);
        let (snapped, dropped) = (seconds(knob(boom::SNAP_TIME)), c.drops_until());
        let (held, ends) = (c.holds_until(), c.falls_until());
        let loud = |t: f32| (across(t), c.level(t));
        return vec![
            grip(false, pitch(0.0), None, Some(boom::SNAP)),
            grip(false, pitch(snapped), Some(boom::SNAP_TIME), Some(boom::DROP)),
            grip(false, pitch(dropped * 0.5), None, Some(boom::DROP_CURVE)),
            grip(false, pitch(dropped), Some(boom::DROP_TIME), None),
            grip(false, pitch(ends), None, Some(boom::SAG)),
            grip(true, (across(seconds(knob(boom::ATTACK))), 0.0), Some(boom::ATTACK), None),
            grip(true, loud(held), Some(boom::HOLD), None),
            grip(true, loud(held + (ends - held) * 0.5), None, Some(boom::DECAY_CURVE)),
            grip(true, loud(ends), Some(boom::DECAY), Some(boom::SUSTAIN)),
        ];
    }
    if spec.kind == Kind::Struck {
        // The string is drawn from its bridge to its middle. It rings half as loud a tenth of the way to its end.
        let place = |k: usize| knob(k) * 2.0;
        let half = struck::rings(knob, f32::from(KEY)) * 0.1;
        return vec![
            grip(false, (place(struck::PLACE), knob(struck::HARD)), Some(struck::PLACE), Some(struck::HARD)),
            grip(
                false,
                (place(struck::PICKUP_PLACE), knob(struck::PICKUP)),
                Some(struck::PICKUP_PLACE),
                Some(struck::PICKUP),
            ),
            grip(true, (across(half), curve(half).1), Some(struck::DECAY), None),
        ];
    }
    let (decay, hiss) = (seconds(knob(drum::DECAY)) + 0.003, seconds(knob(drum::NOISE_DECAY)) + 0.003);
    let half = |over: f32| (across(over * 0.1), over * 0.1);
    let ((x, t), (nx, nt)) = (half(decay), half(hiss));
    vec![
        grip(false, pitch(0.0), None, Some(drum::DROP)),
        grip(false, pitch(seconds(knob(drum::DROP_TIME)) * 0.3), Some(drum::DROP_TIME), None),
        grip(true, (0.0, curve(0.0).1), None, Some(drum::BODY)),
        grip(true, (x, curve(t).1), Some(drum::DECAY), None),
        grip(true, (nx, curve(nt).2), Some(drum::NOISE_DECAY), Some(drum::NOISE)),
    ]
}

/// The value knob `k` takes for grip `n` to stand at `to` across, or up when `tall`; none where it does not move it.
fn found(spec: &InstrumentSpec, n: usize, k: usize, tall: bool, to: f32) -> Option<f32> {
    let d = spec.descs().get(k)?;
    let mut tried = spec.clone();
    tried.params = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
    let mut stands = |u: f32| {
        tried.params[k] = d.from_unit(u);
        let at = grips(&tried)[n].at;
        if tall { at.1 } else { at.0 }
    };
    let now = stands(d.to_unit(spec.value(k)));
    // Where it stands already, or past the picture's edge with the finger there: what it is past that edge is kept.
    let edge = |at: f32| at <= 1e-4 || at >= 1.0 - 1e-4;
    if (now - to).abs() < if edge(now) && edge(to) { 1e-3 } else { 1e-5 } {
        return None;
    }
    let (first, last) = (stands(0.0), stands(1.0));
    if (first - last).abs() < 1e-3 {
        return None;
    }
    let (mut a, mut b) = (0.0, 1.0);
    for _ in 0..HALVINGS {
        let mid = (a + b) * 0.5;
        if (stands(mid) < to) == (first < last) { a = mid } else { b = mid }
    }
    Some(d.from_unit((a + b) * 0.5))
}

/// The pitch's lane and the loudness's under it, in the picture's room.
fn lanes(g: Rect) -> [Rect; 2] {
    let h = (g.h - S3) * 0.5;
    [Rect::new(g.x, g.y, g.w, h), Rect::new(g.x, g.y + h + S3, g.w, h)]
}

fn point(g: Rect, x: &Grip) -> (f32, f32) {
    let r = lanes(g)[usize::from(x.loud)];
    (r.x + r.w * x.at.0, r.y + r.h * (1.0 - x.at.1))
}

impl Create {
    fn knob_of_sound(&self, k: usize) -> Option<ParamId> {
        Some(ParamId::new(self.channel as u16, Slot::Source, CHANNEL_KNOB.checked_add(u8::try_from(k).ok()?)?))
    }

    /// The picture touched: the nearest grip is taken, if one is near.
    pub(super) fn grip_press(&mut self) {
        let Some(spec) = self.project.channels[self.channel].spec().filter(|s| drawn(&s.kind)) else { return };
        let (g, tap) = (self.fx.graph, self.tap);
        let near = |x: &Grip| {
            let (x, y) = point(g, x);
            (x - tap.0).hypot(y - tap.1)
        };
        let all = grips(&spec);
        let n = (0..all.len()).min_by(|&a, &b| near(&all[a]).total_cmp(&near(&all[b])));
        let held = |n: usize| Held { n, from: point(g, &all[n]), tap, dragged: false, turned: false };
        self.fx.grip = n.filter(|&n| near(&all[n]) <= REACH).map(held);
    }

    /// The grip taken goes along with the finger.
    pub(super) fn grip_drag(&mut self, (x, y): (f32, f32)) {
        let Some(held) = &mut self.fx.grip else { return };
        held.dragged |= (x - held.tap.0).hypot(y - held.tap.1) > STILL;
        let Held { n, from, tap, dragged, .. } = *held;
        if !dragged {
            return;
        }
        let fine = self.fine();
        let Some(mut spec) = self.project.channels[self.channel].spec().filter(|s| drawn(&s.kind)) else { return };
        let Some(&Grip { loud, turns, .. }) = grips(&spec).get(n) else { return };
        let r = lanes(self.fx.graph)[usize::from(loud)];
        let to = (
            (from.0 + (x - tap.0) * fine - r.x) / r.w.max(1.0),
            1.0 - (from.1 + (y - tap.1) * fine - r.y) / r.h.max(1.0),
        );
        for (k, tall, to) in [(turns.0, false, to.0), (turns.1, true, to.1)] {
            let Some(k) = k else { continue };
            let Some(v) = found(&spec, n, k, tall, to.clamp(0.0, 1.0)) else { continue };
            if let Some((id, knob)) = self.knob_of_sound(k).and_then(|id| Some((id, self.project.knob(id)?))) {
                // A tap to hear it changes nothing: what was undone can still be put in again.
                if self.fx.grip.as_mut().is_some_and(|h| !std::mem::replace(&mut h.turned, true)) {
                    self.edit();
                }
                self.project.set_learned(id, knob.place(v));
            }
            // The other knob goes from where this one left the grip.
            spec.params = (0..spec.descs().len()).map(|i| if i == k { v } else { spec.value(i) }).collect();
        }
    }

    /// The finger lifted from the picture: what it made of the sound is heard, as is one only tapped.
    pub(super) fn grip_release(&mut self, s: &mut State) {
        self.fx.grip = None;
        self.sound_press(s, super::sound::Sp::Hear);
    }

    /// The string from its bridge to its middle, pulled where it is plucked as far as it is hard, over the pickup.
    fn string(&self, p: &mut Painter, r: Rect, spec: &InstrumentSpec, (tint, line): (u32, u32)) {
        let floor = r.y + r.h;
        let at = |x: f32, y: f32| (r.x + r.w * x, floor - r.h * y);
        let (place, hard) = (spec.value(struck::PLACE) * 2.0, spec.value(struck::HARD));
        // Past the middle it goes on to its other end, as far again.
        let half = hard * if place < 1.0 { 1.0 / (2.0 - place) } else { 1.0 };
        p.rect(r.x, floor, r.w, 1.0, 0.0, kit::LINE);
        let (px, py) = at(spec.value(struck::PICKUP_PLACE) * 2.0, spec.value(struck::PICKUP));
        p.rect(px - 6.0, py, 12.0, floor - py, kit::R1, fade(tint, 0x48));
        p.line(at(0.0, 0.0), at(place, hard), 2.0, line);
        p.line(at(place, hard), at(1.0, half), 2.0, line);
        let words = TINY;
        p.text(r.x + S2, floor - S1, words, "Bridge");
        p.text(r.x + r.w - p.text_width(words, "Middle"), floor - S1, words, "Middle");
        let named = |p: &mut Painter, (x, y): (f32, f32), name: &str| {
            let w = p.text_width(words, name);
            let left = if x + 12.0 + w > r.x + r.w { x - 12.0 - w } else { x + 12.0 };
            // Over its point, clear of the string that falls away from it.
            p.text(left, (y - S2).clamp(r.y + S2, floor - S4), words, name);
        };
        named(p, at(place, hard), "Pluck");
        named(p, (px, py), "Pickup");
    }

    /// The picture in `r`; `loud` is the note as it sounded, column by column from its start to [`SPAN`].
    pub(super) fn grips_picture(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        spec: &InstrumentSpec,
        loud: &[f32],
        tint: u32,
    ) {
        let g = Rect::new(r.x + S3, r.y + S4 + S1, r.w - S3 * 2.0, r.h - S4 * 2.0 - S1);
        self.fx.graph = g;
        hit(s, r, Target::Create(Cr::Fx(Fx::Grip)));
        let [high, low] = lanes(g);
        let words = Style { colour: kit::TEXT2, ..kit::CAPTION };
        let string = spec.kind == Kind::Struck;
        let top_of = if string { low.y } else { g.y };
        for (t, name) in [(0.001, "1 ms"), (0.01, "10 ms"), (0.1, "100 ms"), (1.0, "1 s")] {
            let x = g.x + g.w * across(t);
            p.rect(x, top_of, 1.0, g.y + g.h - top_of, 0.0, kit::LINE_SOFT);
            if t > 0.005 {
                p.text(x - p.text_width(TINY, name) * 0.5, r.y + r.h - S1, TINY, name);
            }
        }
        // The note itself, its floor and the level its pitch comes down to.
        let (floor, note) = (low.y + low.h, high.y + high.h * (1.0 - up(0.0)));
        if !string {
            p.rect(g.x, note, g.w, 1.0, 0.0, kit::LINE);
        }
        p.rect(g.x, floor, g.w, 1.0, 0.0, kit::LINE);
        let top = loud.iter().fold(1e-4f32, |m, v| m.max(*v));
        let w = g.w / loud.len().max(1) as f32;
        for (n, v) in loud.iter().enumerate().filter(|x| *x.1 > top * 0.004) {
            let h = v / top * low.h;
            p.rect(g.x + n as f32 * w, floor - h, (w - 0.6).max(1.0), h, 0.0, fade(tint, 0x38));
        }
        let curve = curves(spec);
        let n = (g.w / 5.0).max(8.0) as usize;
        let at = |k: usize| curve(moment(k as f32 / n as f32));
        let line = look::mix(tint, kit::TEXT, 0.55);
        if string {
            self.string(p, high, spec, (tint, line));
        } else {
            trace(p, high, n, |k| high.y + high.h * (1.0 - up(at(k).0)), line, note, 0);
        }
        if spec.kind == Kind::Drum && spec.value(drum::NOISE) > 0.0 {
            trace(p, low, n, |k| floor - low.h * at(k).2, kit::TEXT3, floor, 0);
        }
        trace(p, low, n, |k| floor - low.h * at(k).1, tint, floor, 0);
        let all = grips(spec);
        let held = self.fx.grip.map(|h| h.n).filter(|_| s.pressed(Target::Create(Cr::Fx(Fx::Grip))));
        for (n, x) in all.iter().enumerate() {
            let ((cx, cy), on) = (point(g, x), held == Some(n));
            if on {
                p.glow(cx - 9.0, cy - 9.0, 18.0, 18.0, 9.0, 10.0, fade(tint, 0x90));
            }
            let k = if on { 7.0 } else { 5.0 };
            p.rect(cx - k, cy - k, k * 2.0, k * 2.0, k, if on { look::HEAD } else { tint });
            p.rect(cx - k + 2.0, cy - k + 2.0, k * 2.0 - 4.0, k * 2.0 - 4.0, k - 2.0, kit::INK0);
        }
        p.text(high.x, r.y + S3 + 1.0, words, if string { "String" } else { "Pitch" });
        // Where the loudness is over, on the right, its name is in nothing's way.
        p.text(low.x + low.w - p.text_width(words, "Loudness"), low.y + S2, words, "Loudness");
        // What the held grip turns and where it stands; else what is to be done here.
        let said = match held.and_then(|n| all.get(n)) {
            Some(x) => {
                let knobs = [x.turns.0, x.turns.1].into_iter().flatten();
                knobs
                    .map(|k| format!("{} {}", spec.descs()[k].name, spec.text(k, spec.value(k))))
                    .collect::<Vec<_>>()
                    .join("   ")
            }
            None => "Drag a point, tap to hear it".to_owned(),
        };
        let room = high.w - 48.0;
        let wide = p.text_width(words, &said).min(room);
        p.text_in(high.x + high.w - wide, r.y + S3 + 1.0, room, words, &said);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::Sound;
    use crate::state::View;

    fn open(kind: Kind) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::SOUND;
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Studio(InstrumentSpec::new(kind)));
        s.create.fx.knobs = true;
        s
    }

    fn now(s: &State) -> InstrumentSpec {
        s.create.project.channels[s.create.channel].spec().unwrap()
    }

    #[test]
    fn a_tap_to_hear_it_changes_nothing() {
        let mut s = open(Kind::Boom);
        paint_at(&mut s, 1920.0, 1080.0);
        let (t, from) = (Cr::Fx(Fx::Grip), point(s.create.fx.graph, &grips(&now(&s))[1]));
        s.create_press(t, from);
        s.create_drag(t, from.0 + 30.0, from.1 - 30.0);
        s.create_release(t, from);
        let shaped = now(&s);
        s.with_create(|c, s| c.press(s, Cr::Undo));
        let (r, plain) = (point(s.create.fx.graph, &grips(&now(&s))[1]), now(&s));
        s.create_press(t, r);
        // A finger is never quite still, and another may be down elsewhere.
        s.create_drag(t, r.0 + 2.0, r.1 - 2.0);
        s.create.tap = (10.0, 10.0);
        s.create_drag(t, r.0 + 1.0, r.1);
        s.create_release(t, r);
        assert_eq!(now(&s), plain);
        s.with_create(|c, s| c.press(s, Cr::Redo));
        assert_eq!(now(&s), shaped, "what was undone comes back after a listen");
    }

    #[test]
    fn undone_while_it_is_held_a_point_is_let_go() {
        let mut s = open(Kind::Boom);
        paint_at(&mut s, 1920.0, 1080.0);
        let (t, from, plain) = (Cr::Fx(Fx::Grip), point(s.create.fx.graph, &grips(&now(&s))[1]), now(&s));
        s.create_press(t, from);
        s.create_drag(t, from.0 + 30.0, from.1 - 30.0);
        assert_ne!(now(&s), plain);
        s.with_create(|c, s| c.press(s, Cr::Undo));
        s.create_drag(t, from.0 + 60.0, from.1 - 60.0);
        assert_eq!(now(&s), plain, "nothing turns that could not be undone");
    }

    #[test]
    fn what_is_past_the_edge_stays_until_the_finger_leaves_it() {
        let mut s = open(Kind::Boom);
        let c = s.create.channel;
        s.create.project.channels[c].turn(boom::DECAY, 1.0);
        paint_at(&mut s, 1920.0, 1080.0);
        let (g, t) = (s.create.fx.graph, Cr::Fx(Fx::Grip));
        let from = point(g, grips(&now(&s)).last().unwrap());
        s.create_press(t, from);
        s.create_drag(t, from.0 + 6.0, from.1 - 40.0);
        assert_eq!(now(&s).value(boom::DECAY), 1.0, "ten seconds still");
        assert!(now(&s).value(boom::SUSTAIN) > 0.1, "up for the sustain");
        s.create_drag(t, from.0 - 40.0, from.1 - 40.0);
        assert!(now(&s).value(boom::DECAY) < 0.8, "then shorter with the finger");
    }

    #[test]
    fn every_grip_goes_where_the_finger_does_and_turns_only_its_own_knobs() {
        for kind in [Kind::Boom, Kind::Drum, Kind::Struck] {
            for (w, h) in [(890.0, 411.0), (1920.0, 1080.0)] {
                for n in 0..grips(&InstrumentSpec::new(kind.clone())).len() {
                    let mut s = open(kind.clone());
                    let c = s.create.channel;
                    if kind == Kind::Drum {
                        s.create.project.channels[c].turn(drum::NOISE, 0.6);
                    }
                    let (knob, v) = match kind {
                        Kind::Boom => (boom::SUSTAIN, 0.7),
                        Kind::Drum => (drum::BODY, 0.7),
                        _ => (struck::PICKUP, 0.8),
                    };
                    s.create.project.channels[c].turn(knob, v);
                    paint_at(&mut s, w, h);
                    let (g, before) = (s.create.fx.graph, now(&s));
                    let x = grips(&before)[n];
                    let from = point(g, &x);
                    let own = [x.turns.0, x.turns.1];
                    let name = before.descs()[own.into_iter().flatten().last().unwrap()].name;
                    let t = Cr::Fx(Fx::Grip);
                    // Towards where there is room; a curve about to be at its sharpest is bowed.
                    let down = x.at.1 > 0.5 && !name.ends_with("curve");
                    let by = (if from.0 > g.x + g.w * 0.5 { -9.0 } else { 9.0 }, if down { 7.0 } else { -7.0 });
                    s.create_press(t, from);
                    assert_eq!(s.create.fx.grip.map(|g| g.from), Some(from), "{} is the one taken", name);
                    s.create_drag(t, from.0 + by.0, from.1 + by.1);
                    let after = now(&s);
                    let there = point(g, &grips(&after)[n]);
                    if x.turns.0.is_some() {
                        assert!((there.0 - from.0 - by.0).abs() < 1.0, "{kind:?} {}: {from:?} to {there:?}", name);
                    }
                    if x.turns.1.is_some() {
                        assert!((there.1 - from.1 - by.1).abs() < 1.0, "{kind:?} {}: {from:?} to {there:?}", name);
                    }
                    for i in (0..before.descs().len()).filter(|&i| !own.contains(&Some(i))) {
                        assert_eq!(before.value(i), after.value(i), "{} left {} alone", name, before.descs()[i].name);
                    }
                    s.create_release(t, (from.0 + by.0, from.1 + by.1));
                    assert!(s.create.fx.grip.is_none() && s.create.panel.busy(), "let go, it is heard");
                    s.with_create(|c, s| c.press(s, Cr::Undo));
                    assert_eq!(now(&s), before, "one step to undo");
                }
            }
        }
    }
}
