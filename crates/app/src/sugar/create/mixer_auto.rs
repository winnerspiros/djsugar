//! The mixer's auto mix: the parts of the song listened to off the screen's thread, then a sheet with what was done
//! to each and why. It is heard at once, against the mix before it, and any part's role or one of its three jobs can
//! be changed there; nothing stays unless it is used.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::mixer::{AUTO_PANE, Mx};
use super::pads::{Slot, aside};
use super::*;
use crate::create::balance::{self, Before, From, Jobs, Move, Part, Role, Watch};

/// What a press on the auto mix's sheet, or its tool, touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Am {
    /// Starts it, or shuts its sheet and leaves the mix as it was.
    Go,
    Stop,
    /// Levels, pan, room.
    Job(u8),
    /// The mix heard: before (0) or after.
    Hear(u8),
    /// A part's role touched, to pick another, and one picked.
    Ask(usize),
    Role(u8),
    Keep,
}

const JOBS: [(&str, Icon); 3] = [("Levels", Icon::Volume), ("Pan", Icon::Route), ("Room", Icon::Filter)];
const ROW_H: f32 = 52.0;
/// No wider than the eye can follow from a name to its numbers.
const ROW_MOST: f32 = 960.0;
const HEAD_H: f32 = 56.0;
const FOOT_H: f32 = 64.0;

/// The parts being listened to; None in it once stopped.
type Listening = Slot<Option<Vec<Part>>>;

/// The auto mix from its start until it is used or let go.
#[derive(Debug)]
pub(super) struct Auto {
    job: Option<(Arc<Watch>, Listening)>,
    parts: Vec<Part>,
    moves: Vec<Move>,
    /// What each move says in the list: its level, and what makes room.
    said: Vec<(String, String)>,
    jobs: Jobs,
    /// The mixer before it, and as this sheet last left it.
    before: Option<Before>,
    left: Before,
    after: bool,
    asking: Option<usize>,
}

impl Auto {
    pub(super) fn listening(&self) -> bool {
        self.job.is_some()
    }
}

/// A frequency as it is read: "315 Hz", "2.5 kHz".
fn hertz(f: f32) -> String {
    if f < 1000.0 { format!("{f:.0} Hz") } else { format!("{} kHz", (f / 100.0).round() / 10.0) }
}

/// What `m` does, in words.
fn words(m: &Move, parts: &[Part], jobs: Jobs) -> (String, String) {
    let level = if m.level == 0.0 { "0 dB".to_owned() } else { format!("{:+.1} dB", m.level) };
    let name = |i: usize| parts.get(i).map_or("", |x| x.name.as_str());
    let mut room: Vec<String> = m.duck.map(|k| format!("Dips under {}", name(k))).into_iter().collect();
    room.extend(m.low_cut.map(|f| format!("Low cut at {}", hertz(f))));
    room.extend(m.cuts.iter().map(|c| format!("{:.1} dB at {} for {}", c.gain, hertz(c.freq), name(c.to))));
    let room = match jobs.room {
        true if room.is_empty() => "Has its room".to_owned(),
        true => room.join(", "),
        false => "Its sound left as it was".to_owned(),
    };
    (level, room)
}

impl Create {
    pub(super) fn automix_press(&mut self, s: &mut State, t: Am) {
        if t == Am::Go && self.desk.auto.is_none() {
            return self.automix_start();
        }
        let Some(a) = &mut self.desk.auto else { return };
        match t {
            Am::Go | Am::Stop => {
                self.automix_end();
            }
            Am::Job(n) => {
                let j = &mut a.jobs;
                *[&mut j.levels, &mut j.pan, &mut j.room][usize::from(n.min(2))] ^= true;
                a.after = true;
                self.automix_plan();
            }
            Am::Hear(n) => {
                a.after = n > 0;
                self.automix_hear();
            }
            Am::Ask(i) => a.asking = (a.asking != Some(i)).then_some(i),
            Am::Role(n) => {
                let part = a.asking.take().and_then(|i| a.parts.get_mut(i));
                if let (Some(part), Some(role)) = (part, Role::ALL.get(usize::from(n))) {
                    part.role = *role;
                    a.after = true;
                    self.automix_plan();
                }
            }
            Am::Keep => {
                let Some(a) = self.desk.auto.take() else { return };
                if let Some(before) = &a.before {
                    before.put_back(&mut self.project);
                }
                let moved = a.moves.iter().filter(|m| !m.is_nothing()).count();
                let word = if a.after && moved > 0 {
                    // One step back is the mix before it.
                    self.edit();
                    balance::apply(&mut self.project, &a.parts, &a.moves);
                    format!("Mixed: {moved} of {} parts moved. Undo brings the old mix back", a.parts.len())
                } else {
                    self.dirty = true;
                    "The mix stays as it was".into()
                };
                say(s, word);
            }
        }
    }

    /// Lets go of the auto mix, listening or heard, and puts the mixer back as it was. False when there is none.
    pub(super) fn automix_end(&mut self) -> bool {
        let Some(a) = self.desk.auto.take() else { return false };
        if let Some((watch, _)) = &a.job {
            watch.stop.store(true, Ordering::Relaxed);
        }
        if let Some(before) = &a.before {
            before.put_back(&mut self.project);
            self.dirty = true;
        }
        true
    }

    /// `p`, a copy of the project, with the mixer as it is without an auto mix that is only being heard.
    pub(super) fn unmixed(&self, mut p: Project) -> Project {
        if let Some(before) = self.desk.auto.as_ref().and_then(|a| a.before.as_ref()) {
            before.put_back(&mut p);
        }
        p
    }

    /// The project to save: whole, and without an auto mix nobody has said yes to.
    pub(super) fn settled(&self) -> Project {
        self.unmixed(self.whole())
    }

    /// Keeps a step of undo, without an auto mix that is only being heard.
    pub(super) fn automix_step(&mut self) {
        match &self.desk.auto {
            Some(a) if a.before.is_some() => self.history.keep(&self.unmixed(self.project.clone())),
            _ => self.history.keep(&self.project),
        }
    }

    /// Its sheet's keys: the arrows go between before and after, Enter keeps the mix, Escape leaves it. The strips
    /// under it are out of reach.
    pub(super) fn automix_key(&mut self, s: &mut State, key: Key) -> bool {
        let there = self.desk.auto.as_ref().is_some_and(|a| !a.listening());
        match key {
            Key::Escape => self.automix_press(s, Am::Go),
            Key::Left | Key::Right if there => self.automix_press(s, Am::Hear(u8::from(key == Key::Right))),
            Key::Enter if there => self.automix_press(s, Am::Keep),
            Key::Char('1'..='5') => return false,
            _ => {}
        }
        true
    }

    fn automix_start(&mut self) {
        let watch = Arc::new(Watch::default());
        let (p, what, told) = (self.whole(), self.measured_part(), watch.clone());
        let slot = aside("create-automix", move || balance::listen(&p, what, &told));
        self.desk.auto = Some(Box::new(Auto {
            job: Some((watch, slot)),
            parts: Vec::new(),
            moves: Vec::new(),
            said: Vec::new(),
            jobs: Jobs { levels: true, pan: true, room: true },
            before: None,
            left: Before::of(&self.project),
            after: true,
            asking: None,
        }));
    }

    /// Takes the parts once heard and mixes them. A fader moved elsewhere, in the rack or on a surface, ends it.
    pub(super) fn automix_tick(&mut self, s: &mut State) {
        let Some(a) = &mut self.desk.auto else { return };
        if !a.left.holds(&self.project) {
            let word = match &a.before {
                Some(before) if before.holds(&self.project) => "Auto mix let go: the mix is as it was",
                Some(_) if a.after => "The auto mix is kept with your change. Undo brings the old mix back",
                Some(_) => "Auto mix let go: the mix was changed",
                None => "The mix changed while it was listened to. Start Auto mix again",
            };
            if let Some((watch, _)) = &a.job {
                watch.stop.store(true, Ordering::Relaxed);
            }
            // A knob of the gear makes no step of its own: back from here is the old mix, whatever moved.
            if a.after && a.before.is_some() {
                self.automix_step();
            }
            (self.desk.auto, self.dirty) = (None, true);
            return say(s, word.into());
        }
        let Some((_, slot)) = &a.job else { return };
        let Some(got) = slot.lock().ok().and_then(|mut g| g.take()) else { return };
        a.job = None;
        let parts = got.unwrap_or_default();
        if parts.len() < 2 {
            self.desk.auto = None;
            return say(s, "Auto mix needs at least two parts that play".into());
        }
        a.parts = parts;
        a.before = Some(Before::of(&self.project));
        self.automix_plan();
    }

    /// Works the mix out again, for other roles or jobs, and has it heard.
    fn automix_plan(&mut self) {
        let Some(a) = &mut self.desk.auto else { return };
        a.moves = balance::plan(&a.parts, a.jobs);
        a.said = a.moves.iter().map(|m| words(m, &a.parts, a.jobs)).collect();
        self.automix_hear();
    }

    /// Puts the mixer as the sheet's switch says: before or after.
    fn automix_hear(&mut self) {
        let Some(a) = &mut self.desk.auto else { return };
        let Some(before) = &a.before else { return };
        before.put_back(&mut self.project);
        if a.after {
            balance::apply(&mut self.project, &a.parts, &a.moves);
        }
        a.left = Before::of(&self.project);
        self.dirty = true;
    }

    /// A part's colour in the rack or the song.
    fn part_hue(&self, from: From) -> u32 {
        match from {
            From::Channel(id) => self.tint(self.project.channels.iter().position(|c| c.id == id).unwrap_or(0)),
            From::Track(t) => match self.project.tracks.get(t).map_or(0, |t| t.colour) {
                0 => kit::AUDIO,
                n => rgb(COLOURS[usize::from(n) % COLOURS.len()]),
            },
        }
    }

    pub(super) fn automix_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect, a: &Auto) {
        let t = |x: Am| Target::Create(Cr::Mix(Mx::Auto(x)));
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        if let Some((watch, _)) = &a.job {
            let k = watch.done.load(Ordering::Relaxed) as f32 / 1000.0;
            let w = (r.w - 2.0 * kit::S5).min(420.0);
            let (x, y) = (r.x + (r.w - w) * 0.5, r.y + r.h * 0.5 - 40.0);
            p.text(x, y, kit::TITLE, "Listening to each part");
            p.rect(x, y + kit::S4, w, 8.0, 4.0, kit::INK0);
            p.rect(x, y + kit::S4, (w * k).max(8.0), 8.0, 4.0, SUGAR);
            let b = Rect::new(x + w - 96.0, y + kit::S4 + kit::S5, 96.0, TOUCH);
            return kit::button(p, s, b, "Stop", Look::Plain, t(Am::Stop));
        }
        let body = Rect::new(r.x + kit::S2, r.y + HEAD_H, (r.w - 2.0 * kit::S2).min(ROW_MOST), r.h - HEAD_H - FOOT_H);
        match a.asking.and_then(|i| a.parts.get(i)) {
            Some(part) => {
                let ask = format!("What does {} do in the song?", part.name);
                let roles =
                    Role::ALL.iter().enumerate().map(|(n, x)| (x.name(), *x == part.role, t(Am::Role(n as u8))));
                kit::choices(
                    p,
                    s,
                    (Rect::new(body.x + kit::S2, body.y + kit::S2, body.w, body.h), body),
                    &ask,
                    TOUCH,
                    roles,
                );
            }
            None => self.automix_rows(p, s, body, a),
        }
        // The bars over what scrolls under them.
        p.layer();
        self.automix_head(p, s, Rect::new(r.x, r.y, r.w, HEAD_H), a);
        let foot = Rect::new(r.x, r.y + r.h - FOOT_H, r.w, FOOT_H);
        p.rect(foot.x, foot.y, foot.w, foot.h, 0.0, kit::INK2);
        p.rect(foot.x, foot.y, foot.w, 1.0, 0.0, kit::INK0);
        let keep = Rect::new(foot.x + foot.w - 140.0 - kit::S3, foot.y + kit::S2, 140.0, TOUCH);
        let drop = Rect::new(keep.x - 88.0 - kit::S2, keep.y, 88.0, TOUCH);
        let room = drop.x - foot.x - 2.0 * kit::S3;
        p.text_in(foot.x + kit::S3, foot.y + 28.0, room, BODY, "Play, and switch Before and After to hear it");
        p.text_in(foot.x + kit::S3, foot.y + 46.0, room, SMALL, "A part heard wrong? Touch its role to change it");
        kit::button(p, s, drop, "Cancel", Look::Plain, t(Am::Go));
        kit::tool(p, s, keep, (Some(Icon::Check), "Use this mix"), Look::Main(SUGAR), t(Am::Keep));
    }

    /// The switch between the two mixes, and the three jobs.
    fn automix_head(&mut self, p: &mut Painter, s: &mut State, r: Rect, a: &Auto) {
        let t = |x: Am| Target::Create(Cr::Mix(Mx::Auto(x)));
        let roomy = r.w >= 620.0;
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        let mut x = r.x + kit::S3;
        if roomy {
            x += p.text(x, r.y + r.h * 0.5 + 5.0, kit::TITLE, "Auto mix") + kit::S4;
        }
        let rest = r.x + r.w - kit::S3 - x;
        let w = if roomy { 180.0 } else { rest * 0.42 };
        let on = usize::from(a.after);
        let tabs = Rect::new(x, r.y + kit::S1, w, TOUCH);
        kit::tabs(p, s, tabs, &["Before", "After"], (on, on as f32), |i| t(Am::Hear(i as u8)));
        let w = ((rest - w - kit::S3) / 3.0 - kit::S1).min(112.0);
        x = r.x + r.w.min(ROW_MOST + 2.0 * kit::S2) - kit::S3 - 3.0 * w - 2.0 * kit::S1;
        for (n, on) in [a.jobs.levels, a.jobs.pan, a.jobs.room].into_iter().enumerate() {
            let look = if on { Look::On(SUGAR) } else { Look::Quiet };
            let b = Rect::new(x + n as f32 * (w + kit::S1), r.y + kit::S1, w, TOUCH);
            kit::small_tool(p, s, b, (Some(JOBS[n].1), JOBS[n].0), look, t(Am::Job(n as u8)));
        }
    }

    /// A row a part: its colour, its name over what makes room, its level's change, its place, its role.
    fn automix_rows(&mut self, p: &mut Painter, s: &mut State, body: Rect, a: &Auto) {
        let pane = usize::from(AUTO_PANE);
        self.desk.panes[pane] = body;
        hit(s, body, Target::Create(Cr::Mix(Mx::Ground(AUTO_PANE))));
        let most = (a.parts.len() as f32 * ROW_H - body.h).max(0.0);
        let at = &mut self.desk.at[pane].1;
        *at = at.min(most);
        let at = *at;
        for (i, ((part, m), (level, room))) in a.parts.iter().zip(&a.moves).zip(&a.said).enumerate() {
            let r = Rect::new(body.x, body.y + i as f32 * ROW_H - at, body.w, ROW_H);
            if r.y + r.h <= body.y || r.y >= body.y + body.h {
                continue;
            }
            let hue = self.part_hue(part.from);
            p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, kit::LINE_SOFT);
            p.rect(r.x + kit::S1, r.y + kit::S3, 4.0, r.h - 2.0 * kit::S3, 2.0, hue);
            let role = Rect::new(r.x + r.w - 104.0, r.y + 2.0, 100.0, TOUCH);
            let place = Rect::new(role.x - 64.0, r.y, 56.0, r.h);
            let lx = place.x - 68.0;
            let x = r.x + kit::S4;
            p.text_in(x, r.y + 22.0, lx - x - kit::S2, BODY, &part.name);
            p.text_in(x, r.y + 39.0, lx - x - kit::S2, SMALL, room);
            let ink = if m.level == 0.0 { kit::TEXT3 } else { TEXT };
            p.text(lx, r.y + 30.0, Style { colour: ink, ..LABEL }, level);
            // Where it stands: a groove from left to right with a light on it.
            let (gy, half) = (place.y + r.h * 0.5, place.w * 0.5 - 4.0);
            let cx = place.x + place.w * 0.5;
            p.rect(place.x, gy - 1.5, place.w, 3.0, 1.5, kit::INK3);
            p.rect(cx - 0.5, gy - 5.0, 1.0, 10.0, 0.0, kit::LINE);
            let dot = if m.pan.is_some() { hue } else { kit::TEXT3 };
            p.rect(cx + m.pan.unwrap_or(0.0) * half - 4.0, gy - 4.0, 8.0, 8.0, 4.0, dot);
            if let Some(b) = super::mixer::cut(role, body) {
                let t = Target::Create(Cr::Mix(Mx::Auto(Am::Ask(i))));
                kit::tool_face(p, s, role, (None, part.role.name()), Look::Plain, t);
                hit(s, b, t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{paint_at, tap};
    use super::*;

    fn mixed() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = MIXER;
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Mix(Mx::Auto(Am::Go)));
        for _ in 0..1200 {
            paint_at(&mut s, 890.0, 411.0);
            if !s.create.desk.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(s.create.desk.auto.as_ref().is_some_and(|a| !a.listening()), "the sheet is up");
        s
    }

    fn parts(s: &State) -> &[Part] {
        &s.create.desk.auto.as_ref().expect("the sheet").parts
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn the_mix_is_heard_against_the_one_before_and_kept_or_let_go() {
        let mut s = mixed();
        let am = |t: Am| Cr::Mix(Mx::Auto(t));
        let was = Before::of(&Project::default());
        assert_eq!(parts(&s).len(), 3, "the clap and the bass play nothing");
        assert!(!was.holds(&s.create.project), "it is mixed as the sheet comes up");
        tap(&mut s, am(Am::Hear(0)));
        assert!(was.holds(&s.create.project));
        // Another role is another mix; nothing to do is the mix as it was.
        let hats = parts(&s).iter().position(|x| x.role == Role::Hat).expect("a hat");
        tap(&mut s, am(Am::Ask(hats)));
        paint_at(&mut s, 890.0, 411.0);
        let lead = Role::ALL.iter().position(|r| *r == Role::Lead).unwrap();
        let quiet = s.create.desk.auto.as_ref().unwrap().moves[hats].level;
        tap(&mut s, am(Am::Role(lead as u8)));
        let a = s.create.desk.auto.as_ref().unwrap();
        assert!(a.after && a.moves[hats].level > quiet + 5.0, "{quiet} dB as a hat, {:?} as a lead", a.moves[hats]);
        paint_at(&mut s, 890.0, 411.0);
        for n in 0..3 {
            tap(&mut s, am(Am::Job(n)));
        }
        assert!(was.holds(&s.create.project));
        tap(&mut s, am(Am::Job(0)));
        tap(&mut s, am(Am::Keep));
        assert!(s.create.desk.auto.is_none() && !was.holds(&s.create.project));
        tap(&mut s, Cr::Undo);
        assert!(was.holds(&s.create.project), "one step back");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn the_sheet_fits_every_screen_and_goes_with_an_undo() {
        let mut s = mixed();
        for (w, h) in [(890.0, 411.0), (412.0, 915.0), (1920.0, 1080.0)] {
            for asking in [None, Some(0)] {
                s.create.desk.auto.as_mut().unwrap().asking = asking;
                paint_at(&mut s, w, h);
                let mine: Vec<_> =
                    s.hits.iter().filter(|x| matches!(x.target, Target::Create(Cr::Mix(Mx::Auto(_))))).collect();
                assert!(mine.len() >= 9, "{w}: {}", mine.len());
                for x in mine {
                    let r = x.rect;
                    assert!(r.x >= 0.0 && r.x + r.w <= w + 1.0 && r.y + r.h <= h + 1.0, "{w}: {x:?}");
                    assert!(r.w >= TOUCH - 0.5 && r.h >= TOUCH - 0.5, "{w}: {x:?}");
                }
            }
        }
        s.create.desk.auto.as_mut().unwrap().asking = None;
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Undo);
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.desk.auto.is_none(), "undone, there is nothing to keep");
        assert!(Before::of(&Project::default()).holds(&s.create.project));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn a_mix_only_heard_is_in_no_undo_step_and_never_lands_on_another_song() {
        let mut s = mixed();
        let am = |t: Am| Cr::Mix(Mx::Auto(t));
        let was = Before::of(&Project::default());
        // A step set in the rack while it is heard: undone after a cancel, the old mix is still there.
        s.with_create(|c, _| {
            c.edit();
            c.project.patterns[0].steps[0][1] = 90;
        });
        tap(&mut s, am(Am::Go));
        assert!(was.holds(&s.create.project) && s.create.dirty, "and the autosave takes the old mix again");
        tap(&mut s, Cr::Undo);
        assert!(was.holds(&s.create.project) && s.create.project.patterns[0].steps[0][1] == 0);
        // A channel turned elsewhere ends it with one step back to the old mix.
        let mut s = mixed();
        s.with_create(|c, _| {
            c.edit();
            c.project.channels[4].volume = 0.1;
        });
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.desk.auto.is_none() && !was.holds(&s.create.project));
        tap(&mut s, Cr::Undo);
        assert!(was.holds(&s.create.project));
        // So does a knob of the gear, which makes no step itself; and what is saved meanwhile is the old mix.
        let mut s = mixed();
        assert!(!was.holds(&s.create.project) && was.holds(&s.create.settled()));
        s.create.project.strips[1].volume = 0.33;
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.desk.auto.is_none() && !was.holds(&s.create.project));
        tap(&mut s, Cr::Undo);
        assert!(was.holds(&s.create.project));
        // Another song opened while the first is listened to is left alone.
        tap(&mut s, am(Am::Go));
        s.with_create(|c, _| c.put_project(Project::default(), None));
        assert!(s.create.desk.auto.is_none());
        paint_at(&mut s, 890.0, 411.0);
        assert!(was.holds(&s.create.project));
    }
}
