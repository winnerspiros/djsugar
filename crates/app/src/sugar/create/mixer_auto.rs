//! The mixer's auto mix: the parts of the song listened to off the screen's thread, then a sheet with what was done
//! to each and why. It is heard at once, against the mix before it, and any part's role or one of its three jobs can
//! be changed there. The project stays as it is meanwhile, whatever else is done to it: the engine plays a copy.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::mixer::{AUTO_PANE, Mx};
use super::pads::{Slot, aside};
use super::*;
use crate::create::balance::{self, From, Jobs, Move, Part, Role, Watch};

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
/// How long a knob rests before the mix is worked out for where it stands: too much work for every frame of a turn.
const REST: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 0 } else { 150 });
const ROW_H: f32 = 52.0;
/// No wider than the eye can follow from a name to its numbers.
const ROW_MOST: f32 = 960.0;
/// Room for the question and three rows of roles.
const ROLES_H: f32 = 180.0;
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
    /// What was to be played but not heard as it listened, where, by the pattern's name when it is one, and whether
    /// something else plays by now.
    cast: (Vec<From>, What, String),
    joined: bool,
    /// The mix heard is the one after it.
    after: bool,
    /// The song it is for, as the history tells them apart.
    song: u64,
    /// The project it was last worked out for, and that with it.
    seen: Option<Project>,
    mixed: Option<Project>,
    /// When the project last changed, until the mix is worked out for that.
    turned: Option<std::time::Instant>,
    asking: Option<usize>,
}

impl Auto {
    pub(super) fn listening(&self) -> bool {
        self.job.is_some()
    }

    /// Listening, or about to work the mix out again: the screen is drawn until it is done.
    pub(super) fn busy(&self) -> bool {
        self.listening() || self.turned.is_some()
    }

    /// Works the mix out, for other roles or jobs too.
    fn plan(&mut self) {
        self.moves = balance::plan(&self.parts, self.jobs);
        self.said = self.moves.iter().zip(&self.parts).map(|(m, x)| words(m, x, &self.parts, self.jobs)).collect();
        self.mixed = None;
    }

    /// Works it out again where the song's mixer has changed under it: once a knob rests, or `at_once`.
    fn follow(&mut self, p: &Project, at_once: bool) {
        if self.seen.as_ref() != Some(p) {
            (self.seen, self.mixed, self.turned) = (Some(p.clone()), None, Some(crate::clock::now()));
        }
        if self.turned.is_some_and(|at| at_once || crate::clock::elapsed(at) >= REST) {
            self.turned = None;
            let known = balance::found(&self.parts, p).unwrap_or_default();
            // A pattern may have another place by now, and is told by its name where only one has it.
            let is = |i: &usize| p.patterns.get(*i).is_some_and(|q| q.name == self.cast.2);
            let what = match self.cast.1 {
                What::Pattern(i) if !is(&i) => {
                    let mut named = (0..p.patterns.len()).filter(is);
                    named.next().filter(|_| named.next().is_none()).map(What::Pattern)
                }
                what => Some(what),
            };
            let now = what.map(|what| balance::cast(p, what)).unwrap_or_default();
            self.joined = now.iter().any(|x| !known.contains(x) && !self.cast.0.contains(x));
            // With the levels left alone, room is made for where the faders are.
            if balance::look_again(&mut self.parts, p) || !self.jobs.levels {
                self.plan();
            }
        }
    }
}

/// What the engine plays: the project, which is of `song`, or a copy of it with the auto mix that is being heard.
pub(super) fn played<'a>(auto: &'a mut Option<Box<Auto>>, p: &'a Project, song: u64) -> &'a Project {
    let Some(a) = auto.as_mut().filter(|a| a.after && a.song == song && !a.moves.is_empty()) else { return p };
    a.follow(p, false);
    let Auto { parts, moves, mixed, .. } = &mut **a;
    mixed.get_or_insert_with(|| {
        let mut mixed = p.clone();
        balance::apply(&mut mixed, parts, moves);
        mixed
    })
}

/// A frequency as it is read: "315 Hz", "2.5 kHz".
fn hertz(f: f32) -> String {
    if f < 1000.0 { format!("{f:.0} Hz") } else { format!("{} kHz", (f / 100.0).round() / 10.0) }
}

/// What `m` does, in words.
fn words(m: &Move, of: &Part, parts: &[Part], jobs: Jobs) -> (String, String) {
    let level = if m.level == 0.0 { "0 dB".to_owned() } else { format!("{:+.1} dB", m.level) };
    let name = |i: usize| parts.get(i).map_or("", |x| x.name.as_str());
    let mut room: Vec<String> = m.duck.map(|k| format!("Dips under {}", name(k))).into_iter().collect();
    room.extend(m.low_cut.map(|f| format!("Low cut at {}", hertz(f))));
    room.extend(m.cuts.iter().map(|c| format!("{:.1} dB at {} for {}", c.gain, hertz(c.freq), name(c.to))));
    let room = match jobs.room {
        _ if let Some(why) = of.held => [why.to_owned()].into_iter().chain(room).collect::<Vec<_>>().join(", "),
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
            Am::Go | Am::Stop => self.automix_end(),
            Am::Job(n) => {
                let j = &mut a.jobs;
                *[&mut j.levels, &mut j.pan, &mut j.room][usize::from(n.min(2))] ^= true;
                a.after = true;
                a.plan();
            }
            Am::Hear(n) => {
                a.after = n > 0;
            }
            Am::Ask(i) => a.asking = (a.asking != Some(i)).then_some(i),
            Am::Role(n) => {
                let part = a.asking.take().and_then(|i| a.parts.get_mut(i));
                if let (Some(part), Some(role)) = (part, Role::ALL.get(usize::from(n))) {
                    part.role = *role;
                    a.after = true;
                    a.plan();
                }
            }
            Am::Keep => {
                let Some(mut a) = self.desk.auto.take() else { return };
                a.follow(&self.project, true);
                let mut mixed = self.project.clone();
                balance::apply(&mut mixed, &a.parts, &a.moves);
                let word = if mixed == self.project {
                    "The mix is right as it is".into()
                } else {
                    self.edit();
                    self.project = mixed;
                    format!("Mixed: {} parts set. Undo brings the old mix back", a.parts.len())
                };
                say(s, word);
            }
        }
    }

    /// Lets go of the auto mix, listening or heard.
    pub(super) fn automix_end(&mut self) {
        if let Some((watch, _)) = self.desk.auto.take().and_then(|a| a.job) {
            watch.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The mixer section's keys: the strips', or the sheet's while there is an auto mix.
    pub(super) fn mixer_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if self.desk.auto.is_some() { self.automix_key(s, key, m) } else { self.mix_key(s, key, m) }
    }

    /// Its sheet's keys: the arrows go between before and after, Enter uses the mix, Escape shuts the roles, then
    /// leaves the mix. The strips under it are out of reach of their own keys.
    fn automix_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        // The files over it have their own.
        let Some(a) = self.desk.auto.as_mut().filter(|_| !self.files) else { return false };
        let there = !a.listening();
        match key {
            Key::Escape | Key::Enter if a.asking.is_some() => a.asking = None,
            Key::Escape => self.automix_press(s, Am::Go),
            Key::Left | Key::Right if there && !m.alt => {
                self.automix_press(s, Am::Hear(u8::from(key == Key::Right)));
            }
            Key::Enter if there => self.automix_press(s, Am::Keep),
            Key::Left | Key::Right | Key::Up | Key::Down | Key::Enter | Key::Delete => {}
            Key::Char('m' | 's' | 'r') if !m.ctrl => {}
            Key::Char('c' | 'v' | 'd') if m.ctrl => {}
            _ => return false,
        }
        true
    }

    fn automix_start(&mut self) {
        let watch = Arc::new(Watch::default());
        let (p, what, told) = (self.whole(), self.measured_part(), watch.clone());
        let name = if let What::Pattern(i) = what { p.patterns[i].name.clone() } else { String::new() };
        let cast = (balance::cast(&p, what), what, name);
        let slot = aside("create-automix", move || balance::listen(&p, what, &told));
        self.desk.auto = Some(Box::new(Auto {
            job: Some((watch, slot)),
            parts: Vec::new(),
            moves: Vec::new(),
            said: Vec::new(),
            jobs: Jobs { levels: true, pan: true, room: true },
            cast,
            joined: false,
            after: true,
            song: self.history.song(),
            seen: None,
            mixed: None,
            turned: None,
            asking: None,
        }));
    }

    /// Takes the parts once heard and mixes them.
    pub(super) fn automix_tick(&mut self, s: &mut State) {
        let Some(a) = &self.desk.auto else { return };
        // Another song may be open by now, by undo too, and a part be gone or play something else.
        if a.song != self.history.song() {
            return self.automix_end();
        }
        if balance::found(&a.parts, &self.project).is_none() {
            self.automix_end();
            return say(s, "The song's parts changed. Start Auto mix again".into());
        }
        let Some(a) = &mut self.desk.auto else { return };
        let Some((_, slot)) = &a.job else { return a.follow(&self.project, false) };
        let Some(got) = slot.lock().ok().and_then(|mut g| g.take()) else { return };
        a.job = None;
        let parts = got.unwrap_or_default();
        if parts.len() < 2 {
            self.desk.auto = None;
            return say(s, "Auto mix needs at least two parts that play".into());
        }
        a.cast.0.retain(|x| parts.iter().all(|q| q.from != *x));
        a.parts = parts;
        a.plan();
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

    /// The mixer while there is an auto mix: its tool alone, as the sheet covers what the others work on, and the sheet.
    pub(super) fn automix_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(auto) = self.desk.auto.take() else { return };
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        let head = self.tool_row(p, s, r, &[("Auto mix", true, Cr::Mix(Mx::Auto(Am::Go)))]).1;
        self.automix_sheet(p, s, Rect::new(r.x, r.y + head, r.w, r.h - head), &auto);
        self.desk.auto = Some(auto);
    }

    fn automix_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect, a: &Auto) {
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
                // In half a screen the roles have all of it, and a tap or Back gives it up again.
                let low = body.h < ROLES_H;
                let body = if low { Rect::new(body.x, r.y, body.w, r.h) } else { body };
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
                if low {
                    return;
                }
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
        let (hint, ink) = match a.joined {
            true => ("A part joined since: start Auto mix again to mix it too", kit::AUTO),
            false => ("A part heard wrong? Touch its role to change it", kit::TEXT2),
        };
        p.text_in(foot.x + kit::S3, foot.y + 46.0, room, Style { colour: ink, ..SMALL }, hint);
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

    /// Whether what the engine plays is the project as it is.
    fn plain(s: &mut State) -> bool {
        let c = &mut s.create;
        *played(&mut c.desk.auto, &c.project, c.history.song()) == c.project
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn the_mix_is_heard_against_the_one_before_and_kept_or_let_go() {
        let mut s = mixed();
        let am = |t: Am| Cr::Mix(Mx::Auto(t));
        let was = Project::default();
        assert_eq!(parts(&s).len(), 3, "the clap and the bass play nothing");
        assert!(!plain(&mut s) && s.create.project == was, "it is heard, and the project left alone");
        tap(&mut s, am(Am::Hear(0)));
        assert!(plain(&mut s));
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
        assert!(plain(&mut s));
        tap(&mut s, am(Am::Job(0)));
        let heard = {
            let c = &mut s.create;
            played(&mut c.desk.auto, &c.project, c.history.song()).strips.clone()
        };
        // With the files open over it, no key goes to it.
        s.create.files = true;
        s.create_key(Key::Enter, Mods::default());
        s.create.files = false;
        // Back shuts the roles alone; the button uses the mix whichever side is heard.
        tap(&mut s, am(Am::Ask(0)));
        s.create_key(Key::Escape, Mods::default());
        assert!(s.create.desk.auto.as_ref().is_some_and(|a| a.asking.is_none()));
        tap(&mut s, am(Am::Ask(0)));
        s.create_key(Key::Enter, Mods::default());
        assert!(s.create.desk.auto.as_ref().is_some_and(|a| a.asking.is_none()));
        assert!(!s.create_key(Key::Char('q'), Mods { ctrl: true, ..Mods::default() }), "not ours to take");
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, am(Am::Hear(0)));
        tap(&mut s, am(Am::Keep));
        assert!(s.create.desk.auto.is_none() && s.create.project.strips == heard, "what was heard is what stays");
        tap(&mut s, Cr::Undo);
        assert!(s.create.project == was, "one step back");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn the_song_can_be_changed_while_its_mix_is_heard() {
        let mut s = mixed();
        let am = |t: Am| Cr::Mix(Mx::Auto(t));
        s.with_create(|c, _| {
            c.edit();
            c.project.patterns[0].steps[0][1] = 90;
            c.project.track_mut(4).name = "Later".into();
        });
        let c = &mut s.create;
        let now = played(&mut c.desk.auto, &c.project, c.history.song());
        assert!(now.patterns[0].steps[0][1] == 90 && now.strips != c.project.strips, "both are heard");
        // A ride drawn for the kick meanwhile is left to it, and the sheet says so.
        let knob = ParamId::new(0, djsugar_studio::param::Slot::Source, crate::create::CHANNEL_VOLUME);
        let points = vec![crate::create::Point::new(0.0, 0.5)];
        c.edit();
        c.project.clips.push(Clip::new(1, 0, 16, Kind::Automation { param: knob, points }));
        played(&mut c.desk.auto, &c.project, c.history.song());
        let a = c.desk.auto.as_ref().unwrap();
        assert!(a.moves[0].level == 0.0 && a.said[0].1.contains("automated"), "{:?}", a.said[0]);
        s.with_create(|c, _| c.history.undo(&mut c.project));
        tap(&mut s, Cr::Undo);
        assert!(s.create.desk.auto.is_some() && s.create.project == Project::default());
        tap(&mut s, am(Am::Go));
        assert!(s.create.desk.auto.is_none() && s.create.project == Project::default(), "let go without a trace");
        // One that starts to play meanwhile is told of, for as long as it does.
        let mut s = mixed();
        s.with_create(|c, _| c.project.patterns[0].steps[3][4] = 90);
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.desk.auto.as_ref().unwrap().joined, "the clap had no step before");
        s.with_create(|c, _| c.project.patterns[0].steps[3][4] = 0);
        paint_at(&mut s, 890.0, 411.0);
        assert!(!s.create.desk.auto.as_ref().unwrap().joined);
        // A part that plays something else by now needs hearing again.
        let mut s = mixed();
        s.with_create(|c, _| c.project.set_sound(0, Sound::Drum(5)));
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.desk.auto.is_none());
        // Another song opened while the first is listened to is left alone.
        tap(&mut s, am(Am::Go));
        s.with_create(|c, _| c.put_project(crate::create::template(3), None));
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.desk.auto.is_none() && s.create.project == crate::create::template(3));
        // Nor is one that Undo brings back, however like it is.
        s.with_create(|c, _| c.put_project(Project::default(), None));
        tap(&mut s, am(Am::Go));
        tap(&mut s, Cr::Undo);
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.desk.auto.is_none() && s.create.project == crate::create::template(3));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn the_sheet_fits_every_screen() {
        let mut s = mixed();
        // Every role can be picked in half a screen too.
        s.create.desk.auto.as_mut().unwrap().asking = Some(0);
        paint_at(&mut s, 890.0, 330.0);
        for n in 0..Role::ALL.len() as u8 {
            assert!(s.rect_of(Target::Create(Cr::Mix(Mx::Auto(Am::Role(n))))).is_some(), "role {n}");
        }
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
    }
}
