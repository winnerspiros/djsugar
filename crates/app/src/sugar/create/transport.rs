//! What the transport opens and shows beside its buttons: playing held in place, the clock in bars or in minutes, the
//! tempo to a hundredth, any time signature, the metronome's sound, how recording starts and what it takes, and how
//! hard the engine works.

use std::time::{Duration, Instant};

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit::{self, Icon, Look, S1, S2, S3, S4, SUGAR, TEXT, TOUCH};
use super::midi_panel::Md;
use super::*;
use crate::create::TEMPO as TEMPO_ID;
use crate::create::look;
use crate::create::pulse::{self, CLICK_DB, CLICKS, Click, SPLITS};

/// The sheets the transport opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheet {
    Tempo,
    Metre,
    Click,
    Record,
    Engine,
}

/// What a press in the transport touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tp {
    /// Playing held where it is, and on again.
    Pause,
    /// The song played, or the open pattern.
    Mode(bool),
    /// Back to the start, playing or not.
    Start,
    /// The clock: a tap shows bars or minutes, a drag moves through the music.
    Clock,
    Open(Sheet),
    Shut,
    /// The tempo's number: dragged up or down by whole beats a minute, across by hundredths; tapped for its sheet.
    Bpm,
    /// The tempo by hundredths, doubled or halved, as the decks play it, or typed.
    By(i16),
    Times(bool),
    Deck,
    Type,
    /// The time signature: its beats by one, their unit, both at once, and whether it is set from the cursor's bar on.
    Beats(i8),
    Unit(u8),
    Sig(u8, u8),
    Here(bool),
    /// The metronome's sound, clicks to a beat, level, louder first beat, and whether only recording is heard with it.
    Sound(u8),
    Split(u8),
    Level,
    Accent,
    Only,
    /// Bars counted in, 0 for none; before every play; playing started by the first key; what recording takes.
    Bars(u8),
    Every,
    Wait,
    Notes,
    Knobs,
    /// The buffers that came late forgotten.
    Forget,
}

/// The bars that can be counted in.
const BARS: [u8; 4] = [0, 1, 2, 4];
const UNITS: [u8; 4] = [2, 4, 8, 16];
const MOST_BEATS: u8 = 16;
/// A drag's points to a beat a minute, and to a hundredth.
const PULL: f32 = 4.0;
/// How far a drag goes before it is up and down or across.
const AXIS: f32 = 6.0;
/// Points of a drag for the metronome's whole range of levels.
const TRAVEL: f32 = 240.0;
/// Just started, the engine has not said yet that it plays.
const STARTING: Duration = Duration::from_millis(400);
/// A press that stopped the music and is held this long at most makes it a pause.
const HELD: Duration = Duration::from_millis(1500);
/// The strips and channels the engine's sheet names.
const HEAVIEST: usize = 5;

/// The transport's own state, one field of [`Create`].
#[derive(Debug, Default)]
pub struct Transport {
    /// Held in place: what played, and where playing would start then. Either changed, it is held no more.
    paused: Option<(What, u32)>,
    /// Play waits for the first key.
    waiting: bool,
    started: Option<Instant>,
    /// When and where it was stopped last, for a press held on to make a pause of it.
    stopped: Option<Instant>,
    stopped_at: f32,
    /// The sheet open, what it was opened from, and when.
    sheet: Option<(Sheet, Rect, Instant)>,
    /// The step the clock is being dragged to.
    scrub: Option<f32>,
    /// The tempo or level as a drag took it, and whether it goes across once that is known.
    held: f32,
    across: Option<bool>,
    /// The metre is set from the cursor's bar on.
    here: bool,
    /// The load shown, following the engine's slowly enough to read, and its highest since play.
    load: f32,
    peak: f32,
    pub ways: Ways,
}

/// How the transport works, kept from one time to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ways {
    pub click: Click,
    /// The metronome is only heard while recording.
    pub only: bool,
    pub bars: u8,
    /// The count-in comes before every play, not only a take.
    pub every: bool,
    pub wait: bool,
    pub notes: bool,
    pub knobs: bool,
    /// The clock shows minutes and seconds.
    pub minutes: bool,
}

impl Default for Ways {
    fn default() -> Self {
        let click = Click::default();
        Ways { click, only: false, bars: 1, every: false, wait: false, notes: true, knobs: true, minutes: false }
    }
}

impl Ways {
    fn words(&self) -> String {
        let mut out = format!("{} count-bars={}", self.click.words(), self.bars);
        for (on, word) in [
            (self.only, "click-recording"),
            (self.every, "count-every"),
            (self.wait, "wait"),
            (!self.notes, "no-notes"),
            (!self.knobs, "no-knobs"),
            (self.minutes, "minutes"),
        ] {
            if on {
                out.push(' ');
                out.push_str(word);
            }
        }
        out
    }

    fn read(text: &str) -> Ways {
        let has = |w: &str| text.split_whitespace().any(|x| x == w);
        let bars = text.split_whitespace().find_map(|w| w.strip_prefix("count-bars=")?.parse().ok());
        Ways {
            click: Click::read(text),
            only: has("click-recording"),
            bars: bars.filter(|b| *b > 0 && BARS.contains(b)).unwrap_or(1),
            every: has("count-every"),
            wait: has("wait"),
            notes: !has("no-notes"),
            knobs: !has("no-knobs"),
            minutes: has("minutes"),
        }
    }
}

fn ways_file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-transport.txt")).filter(|_| !cfg!(test))
}

impl Transport {
    pub fn kept() -> Transport {
        let text = ways_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        Transport { ways: Ways::read(&text), ..Transport::default() }
    }

    fn keep(&self) {
        if let Some(f) = ways_file() {
            let _ = std::fs::write(f, self.ways.words());
        }
    }
}

/// `bpm` in as few digits as say it to a hundredth.
pub(super) fn bpm_text(line: &mut String, bpm: f32) {
    line.clear();
    let _ = write!(line, "{bpm:.2}");
    let len = line.trim_end_matches('0').trim_end_matches('.').len();
    line.truncate(len);
}

impl Create {
    /// Whether the transport moves by itself: a sheet easing in, or the meters coming to rest after playing.
    pub(super) fn transport_moves(&self) -> bool {
        let t = &self.transport;
        t.sheet.is_some_and(|x| crate::clock::elapsed(x.2) < kit::OPEN)
            || t.waiting
            || self.live.as_ref().is_some_and(|l| {
                l.telemetry().voices() > 0
                    || self.desk.meters.first().is_some_and(|m| m.level() > 1e-3)
                    || t.load > 0.01
            })
    }

    /// The load shown follows the engine's, and goes to nothing once nothing sounds: at every screen, so that it
    /// comes to rest where the meter is not drawn too.
    pub(super) fn transport_tick(&mut self) {
        let sounds = |l: &&Live| l.playing() || l.telemetry().voices() > 0;
        let now = self.live.as_ref().filter(sounds).map_or(0.0, |l| l.telemetry().load().clamp(0.0, 9.99));
        let t = &mut self.transport;
        t.load += (now.min(1.0) - t.load) * 0.1;
        t.peak = t.peak.max(now);
    }

    /// Steps counted in before playing, when counting in is on.
    pub(super) fn count_steps(&self) -> u32 {
        if self.count_in { self.project.bar_steps() * u32::from(self.transport.ways.bars) } else { 0 }
    }

    /// Whether a take is on: of keys, or of an input onto the song.
    fn taking(&self) -> bool {
        self.recording || self.rec.span().is_some()
    }

    /// Whether a play counts in first.
    pub(super) fn counts(&self) -> bool {
        self.count_in && (self.taking() || self.transport.ways.every)
    }

    /// Whether the metronome is heard along with the music now.
    pub(super) fn clicks(&self) -> bool {
        self.click && (!self.transport.ways.only || self.taking())
    }

    /// Recording takes the keys played, and the knobs turned.
    pub(super) fn takes_notes(&self) -> bool {
        self.recording && self.transport.ways.notes
    }

    pub(super) fn takes_knobs(&self) -> bool {
        self.recording && self.transport.ways.knobs
    }

    /// Whether what the studio holds is to stay as it was started: while it plays, is about to, or is held in place.
    pub(super) fn under_way(&mut self) -> bool {
        let now = (self.what(), self.cursor);
        if self.transport.paused.is_some_and(|p| p != now) {
            self.transport.paused = None;
        }
        self.transport.paused.is_some()
            || self.live.as_ref().is_some_and(Live::playing)
            || self.transport.started.is_some_and(|t| crate::clock::elapsed(t) < STARTING)
    }

    /// Whether playing is held in place.
    pub(super) fn held(&self) -> bool {
        self.transport.paused.is_some()
    }

    /// What is held in place is let go of: playing starts anew.
    pub(super) fn unpause(&mut self) {
        self.transport.paused = None;
    }

    pub(super) fn waiting(&self) -> bool {
        self.transport.waiting
    }

    /// Where the playhead is shown: where it plays, or where it is held.
    pub(super) fn head(&self) -> Option<f32> {
        let held = || self.live.as_ref().filter(|_| self.transport.paused.is_some()).map(Live::rests);
        self.playhead().or_else(held)
    }

    /// Plays or stops the studio in the main mix, beside whatever the decks play.
    pub(super) fn play(&mut self, s: &mut State) {
        self.steps_drop();
        let held = self.under_way() && self.transport.paused.is_some();
        (self.transport.paused, self.transport.peak) = (None, 0.0);
        if let Some(live) = &mut self.live {
            if live.playing() {
                let t = &mut self.transport;
                (t.started, t.stopped, t.stopped_at) = (None, Some(crate::clock::now()), live.rests());
                return live.stop();
            }
            if std::mem::take(&mut self.transport.waiting) {
                live.await_key(false);
                return self.strips_let_go();
            }
            if held {
                self.transport.started = Some(crate::clock::now());
                return live.resume();
            }
        }
        if self.arms_input() {
            return self.rec_begin(s, super::record::Dest::Song(None));
        }
        if self.takes_notes() && self.transport.ways.wait && !self.launch {
            return self.wait_for_key(s);
        }
        self.play_from(s, self.plan(true));
    }

    /// Everything stops: what plays, what is held, and a play that waits for a key.
    pub(super) fn stop(&mut self, s: &mut State) {
        if self.transport.waiting || self.live.as_ref().is_some_and(Live::playing) {
            self.play(s);
        }
        self.transport.paused = None;
    }

    /// [`Create::stop`] at once, as gear asks for it from any view.
    pub(super) fn stop_now(&mut self) {
        if let Some(live) = self.live.as_mut().filter(|l| l.playing() || self.transport.waiting) {
            live.await_key(false);
            live.stop();
            if self.transport.waiting {
                self.strips_let_go();
            }
        }
        (self.transport.waiting, self.transport.paused, self.transport.started) = (false, None, None);
    }

    /// Holds playing where it is, or goes on from there.
    pub(super) fn pause(&mut self, s: &mut State) {
        if self.under_way() && self.transport.paused.is_some() {
            return self.play(s);
        }
        self.hold_now();
    }

    /// What plays is held where it is.
    pub(super) fn hold_now(&mut self) {
        let now = (self.what(), self.cursor);
        // A take of an input or of armed strips ends with the music.
        let taking = self.rec.span().is_some() || self.rec.strips_roll();
        if let Some(live) = self.live.as_ref().filter(|l| l.playing()) {
            live.stop();
            (self.transport.paused, self.transport.started) = ((!taking).then_some(now), None);
        }
    }

    /// Gets all ready to play, and leaves starting to the first key.
    fn wait_for_key(&mut self, s: &mut State) {
        if !self.start(s) {
            return;
        }
        let (what, plan) = (self.what(), self.plan(false));
        self.strips_begin(s, &plan);
        if let Some(live) = &mut self.live {
            live.plan(plan);
            live.sync(&self.project, what);
            live.await_key(true);
            self.transport.waiting = true;
            say(s, "Play a key: it starts with you".into());
        }
    }

    /// The key waited for came: the music starts with it. The notes already let go of, for the take.
    pub(super) fn key_starts(&mut self) -> Vec<(usize, Note)> {
        let Some(live) = self.live.as_mut().filter(|l| self.transport.waiting && l.key_came()) else {
            return Vec::new();
        };
        (self.transport.waiting, self.transport.started) = (false, Some(crate::clock::now()));
        live.play_awaited()
    }

    pub(super) fn started(&mut self) {
        (self.transport.started, self.transport.paused) = (Some(crate::clock::now()), None);
    }

    /// Goes to `step` of what plays: the song from there, or inside the pattern.
    fn move_to(&mut self, s: &mut State, step: f32) {
        if self.what() == What::Song {
            let held = self.transport.paused.is_some();
            self.go(s, step as u32);
            // Held in place, it is held there instead.
            if held && let Some(live) = &mut self.live {
                self.transport.paused = Some((What::Song, self.cursor));
                live.plan(Plan { from: self.cursor, lead: 0, ..live.planned() });
                live.sync(&self.project, What::Song);
                live.seek(step);
            }
        } else if self.head().is_some()
            && let Some(live) = &self.live
        {
            live.seek(step);
        }
    }

    /// The steps the clock runs through: the song's, or the open pattern's.
    fn length(&self) -> f32 {
        match self.what() {
            What::Song => self.project.song_steps() as f32,
            What::Pattern(i) => self.project.patterns[i].ticks() as f32 / STEP as f32,
            What::Launched => 0.0,
        }
    }

    fn set_tempo(&mut self, bpm: f32) {
        self.project.bpm = pulse::tempo(bpm);
    }

    /// Opens sheet `k` beside what `t` is drawn as, or shuts it.
    pub(super) fn open_transport(&mut self, s: &State, k: Sheet, t: Cr) {
        let from = s.rect_of(Target::Create(t)).unwrap_or(Rect::new(self.tap.0, self.tap.1, 1.0, 1.0));
        let open = self.transport.sheet.is_some_and(|x| x.0 == k);
        self.transport.sheet = (!open).then(|| (k, from, crate::clock::now()));
        self.transport.here = self.song && self.cursor > 0 && !self.project.metre.is_empty();
    }

    pub(super) fn transport_shut(&mut self) -> bool {
        self.transport.sheet.take().is_some()
    }

    /// The metre the sheet shows and sets: the cursor's bar's, or the song's own.
    fn metre_shown(&self) -> (u8, u8) {
        if self.transport.here { self.project.sig_at(self.cursor) } else { self.project.sig }
    }

    fn put_sig(&mut self, sig: (u8, u8)) {
        self.edit();
        let at = self.transport.here.then_some(self.cursor);
        self.project.put_metre(at, sig);
    }

    pub(super) fn transport_press(&mut self, s: &mut State, t: Tp) {
        let was = self.transport.ways;
        let ways = &mut self.transport.ways;
        match t {
            Tp::Pause => self.pause(s),
            Tp::Mode(song) => self.song = song,
            Tp::Start => {
                self.cursor = 0;
                self.move_to(s, 0.0);
            }
            Tp::Clock => (self.transport.scrub, self.transport.held) = (None, 0.0),
            Tp::Open(k) => self.open_transport(s, k, Cr::Transport(t)),
            Tp::Shut => self.transport.sheet = None,
            Tp::Bpm => {
                self.edit();
                (self.transport.held, self.transport.across) = (self.project.bpm, None);
            }
            Tp::By(n) => {
                self.edit();
                self.set_tempo(self.project.bpm + f32::from(n) / 100.0);
            }
            Tp::Times(up) => {
                self.edit();
                self.set_tempo(self.project.bpm * if up { 2.0 } else { 0.5 });
            }
            Tp::Deck => {
                if let Some(bpm) = s.deck_tempo() {
                    self.edit();
                    self.set_tempo(bpm as f32);
                }
            }
            Tp::Type => self.rename(s, Named::Value(TEMPO_ID)),
            Tp::Beats(by) => {
                let (n, unit) = self.metre_shown();
                self.put_sig((n.saturating_add_signed(by).clamp(1, MOST_BEATS), unit));
            }
            Tp::Unit(unit) => self.put_sig((self.metre_shown().0, unit)),
            Tp::Sig(n, unit) => self.put_sig((n, unit)),
            Tp::Here(on) => self.transport.here = on,
            Tp::Sound(n) => ways.click.sound = n,
            Tp::Split(n) => ways.click.split = n,
            Tp::Level => self.transport.held = ways.click.db,
            Tp::Accent => ways.click.accent ^= true,
            Tp::Only => ways.only ^= true,
            Tp::Bars(0) => self.count_in = false,
            Tp::Bars(n) => (ways.bars, self.count_in) = (n, true),
            Tp::Every => ways.every ^= true,
            Tp::Wait => ways.wait ^= true,
            Tp::Notes => ways.notes ^= true,
            Tp::Knobs => ways.knobs ^= true,
            Tp::Forget => {
                if let Some(l) = &self.live {
                    l.telemetry().forget_late();
                }
                self.transport.peak = 0.0;
            }
        }
        if self.transport.ways != was {
            self.transport.keep();
        }
    }

    /// Whether holding `t` opens a sheet of it, or holds playing in place.
    pub(super) fn transport_holds(t: Cr) -> bool {
        matches!(t, Cr::Play | Cr::Record | Cr::Click | Cr::CountIn | Cr::Transport(Tp::Bpm))
    }

    pub(super) fn transport_hold(&mut self, s: &mut State, t: Cr) {
        // The press turned the switch already, unless it was a right click.
        let pressed = !s.right_clicked();
        let k = match t {
            // Pressed, it stopped or started already: held, it stays where it was.
            Cr::Play => return self.play_held(s),
            Cr::Click => {
                self.click ^= pressed;
                Sheet::Click
            }
            Cr::CountIn => {
                self.count_in ^= pressed;
                Sheet::Record
            }
            Cr::Record => {
                self.recording ^= pressed;
                Sheet::Record
            }
            _ => return self.knob_menu(s, t, TEMPO_ID),
        };
        self.transport.sheet = None;
        self.open_transport(s, k, t);
    }

    /// Play held down: what the press did is taken back, and playing is held in place, or goes on.
    fn play_held(&mut self, s: &mut State) {
        let Some(live) = &self.live else { return };
        if self.transport.stopped.take().is_some_and(|t| crate::clock::elapsed(t) < HELD) {
            live.seek(self.transport.stopped_at);
            self.transport.paused = Some((self.what(), self.cursor));
            say(s, "Paused: Play goes on from here".into());
        }
    }

    pub(super) fn transport_drag(&mut self, t: Tp, (dx, dy): (f32, f32)) {
        match t {
            Tp::Bpm => {
                let moved = dx.abs().max(dy.abs()) >= AXIS;
                if self.transport.across.is_none() && moved {
                    self.transport.across = Some(dx.abs() > dy.abs());
                }
                let from = self.transport.held;
                match self.transport.across {
                    Some(true) => self.set_tempo(from + (dx / PULL).trunc() / 100.0),
                    Some(false) if self.fine_drag => self.set_tempo(from - (dy / PULL).trunc() / 10.0),
                    Some(false) => self.set_tempo(from - (dy / PULL).trunc()),
                    None => {}
                }
            }
            Tp::Clock if dx.abs() >= AXIS || self.transport.scrub.is_some() => {
                let len = self.length();
                let from = self.head().unwrap_or(if self.song { self.cursor as f32 } else { 0.0 });
                let from = *self.transport.scrub.get_or_insert(from);
                // The held place goes with the finger: each move is from where the last left it.
                let to = from + (dx - self.transport.held) * len / 400.0;
                self.transport.held = dx;
                self.transport.scrub = Some(to.clamp(0.0, (len - 1.0).max(0.0)));
            }
            Tp::Clock => self.transport.held = dx,
            Tp::Level => {
                let (lo, hi) = CLICK_DB;
                let db = self.transport.held + dx / TRAVEL * (hi - lo);
                self.transport.ways.click.db = (db * 2.0).round().clamp(lo * 2.0, hi * 2.0) / 2.0;
            }
            _ => {}
        }
    }

    pub(super) fn transport_release(&mut self, s: &mut State, t: Tp, still: bool) {
        match t {
            Tp::Bpm if still => {
                // Nothing was turned, so there is nothing to undo.
                self.open_transport(s, Sheet::Tempo, Cr::Transport(Tp::Bpm));
            }
            Tp::Clock => match self.transport.scrub.take() {
                Some(to) => self.move_to(s, to),
                None => {
                    self.transport.ways.minutes ^= true;
                    self.transport.keep();
                }
            },
            Tp::Level => self.transport.keep(),
            _ => {}
        }
    }

    /// The tempo by a notch of the wheel: one, or a tenth with Shift.
    pub(super) fn tempo_wheel(&mut self, dy: f32, fine: bool) {
        self.wheel_edit(TEMPO_ID);
        self.set_tempo(self.project.bpm + dy.signum() * if fine { 0.1 } else { 1.0 });
    }

    /// Where the music is, large in `r`, in bars, beats and steps or in minutes: lit while it runs, waiting at the
    /// cursor when not, and the beats still to count before it starts. A line at its foot shows how far along it is.
    pub(super) fn position(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let rest = if self.song { self.cursor as f32 } else { 0.0 };
        let at = self.transport.scrub.or(self.head()).unwrap_or(rest);
        let t = Target::Create(Cr::Transport(Tp::Clock));
        let mut line = std::mem::take(&mut self.bars.line);
        line.clear();
        let counting = self.live.as_ref().and_then(Live::counting);
        let ink = if let Some(left) = counting {
            let beat = 16.0 / f32::from(self.project.sig.1.max(1));
            let _ = write!(line, "-{}", (left / beat).ceil());
            kit::REC
        } else {
            if self.transport.ways.minutes {
                let secs = self.project.seconds_at(at);
                let _ = write!(line, "{}:{:05.2}", (secs / 60.0) as u32, secs % 60.0);
            } else {
                let (bar, beat, step) = self.project.bar_beat(at);
                let _ = write!(line, "{bar}.{beat}.{step}");
            }
            if self.playhead().is_some() { kit::PLAY } else { look::mix(TEXT, SUGAR, kit::lift(s, t)) }
        };
        kit::digits(p, r.x + S3, r.y + 25.0, Style { colour: ink, ..kit::NUMBER }, &line);
        let under = match () {
            () if counting.is_some() => "Counting in",
            () if self.transport.waiting => "Play a key",
            () if self.transport.paused.is_some() => "Paused",
            () => &self.project.name,
        };
        // The name of a song with edits its file lacks has a dot after it.
        let w = p.text_in(r.x + S3, r.y + 38.0, r.w - S4 - S2, kit::CAPTION, under);
        if self.unsaved() {
            p.rect(r.x + S3 + w + 5.0, r.y + 32.0, 5.0, 5.0, 2.5, SUGAR);
        }
        let track = Rect::new(r.x + S3, r.y + r.h - 5.0, r.w - 2.0 * S3, 2.0);
        let len = self.length();
        if len > 0.0 {
            p.rect(track.x, track.y, track.w, track.h, 1.0, kit::INK3);
            p.rect(track.x, track.y, track.w * (at / len).clamp(0.0, 1.0), track.h, 1.0, ink);
        }
        self.bars.line = line;
        hit(s, r, t);
    }

    /// The beats still to count before the music starts, over the view where there is no clock to show them.
    pub(super) fn count_badge(&mut self, p: &mut Painter, r: Rect) {
        let Some(left) = self.live.as_ref().and_then(Live::counting) else { return };
        let beat = 16.0 / f32::from(self.project.sig.1.max(1));
        let b = Rect::new(r.x + r.w * 0.5 - 40.0, r.y + S4, 80.0, 80.0);
        p.layer();
        kit::sheet(p, b);
        let line = number(&mut self.bars.line, (left / beat).ceil() as usize);
        let st = Style { px: 38.0, colour: kit::REC, ..kit::NUMBER };
        kit::centred(p, Rect::new(b.x, b.y + S1, b.w, 52.0), st, line);
        kit::centred(p, Rect::new(b.x, b.y + 56.0, b.w, 14.0), kit::CAPTION, "Counting in");
    }

    /// The tempo's own place in the display: its number, dragged, typed or tapped for its sheet.
    pub(super) fn tempo_number(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let t = Target::Create(Cr::Transport(Tp::Bpm));
        let mut line = String::with_capacity(8);
        bpm_text(&mut line, self.project.bpm);
        let st = Style { colour: look::mix(TEXT, SUGAR, kit::lift(s, t)), ..kit::TITLE };
        kit::centred(p, Rect::new(r.x, r.y + 4.0, r.w, 24.0), st, &line);
        kit::centred(p, Rect::new(r.x, r.y + 28.0, r.w, 12.0), kit::CAPTION, "BPM");
        hit(s, r, t);
    }

    /// How hard the engine works and how many voices sound, in `r`: tapped, what makes it work.
    pub(super) fn engine_well(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let t = Target::Create(Cr::Transport(Tp::Open(Sheet::Engine)));
        kit::well(p, r);
        let (voices, late) = self.live.as_ref().map_or((0, 0), |l| (l.telemetry().voices(), l.telemetry().late()));
        let load = self.transport.load;
        let ink = kit::LEVELS[if load < 0.6 { 0 } else { usize::from(load >= 0.85) + 1 }];
        let mut line = std::mem::take(&mut self.bars.line);
        line.clear();
        let _ = write!(line, "{:.0}%", load * 100.0);
        let name = Style { colour: look::mix(kit::TEXT3, TEXT, kit::lift(s, t)), ..kit::CAPTION };
        p.text(r.x + S2, r.y + 16.0, name, "CPU");
        let w = p.text_width(kit::LABEL, &line);
        p.text(r.x + r.w - S2 - w, r.y + 16.0, Style { colour: TEXT, ..kit::LABEL }, &line);
        let bar = Rect::new(r.x + S2, r.y + 22.0, r.w - 2.0 * S2, 4.0);
        p.rect(bar.x, bar.y, bar.w, bar.h, 2.0, kit::INK3);
        if load > 0.004 {
            p.rect(bar.x, bar.y, (bar.w * load).max(4.0), bar.h, 2.0, ink);
        }
        line.clear();
        // Sound that broke up is told of until it is looked at.
        let st = if late > 0 {
            let _ = write!(line, "{late} late");
            Style { colour: kit::REC, ..kit::CAPTION }
        } else {
            let _ = write!(line, "{voices} {}", if voices == 1 { "voice" } else { "voices" });
            kit::CAPTION
        };
        p.text_in(r.x + S2, r.y + 40.0, r.w - S3, st, &line);
        self.bars.line = line;
        hit(s, r, t);
    }

    /// The open sheet, over all but the knobs' menu.
    pub(super) fn transport_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some((k, from, at)) = self.transport.sheet else { return };
        let w = 344.0f32.min(r.w - S4);
        let h = match k {
            Sheet::Tempo => 212.0,
            Sheet::Metre => 244.0,
            Sheet::Click => 248.0,
            Sheet::Record => 312.0,
            Sheet::Engine => 76.0 + (HEAVIEST + 2) as f32 * LINE,
        };
        let x = (from.x + from.w * 0.5 - w * 0.5).clamp(r.x + S2, (r.x + r.w - w - S2).max(r.x + S2));
        let y = (from.y + from.h + S2).min(r.y + r.h - h - S2).max(r.y + S1);
        hit(s, r, Target::Create(Cr::Transport(Tp::Shut)));
        p.layer();
        let mark = p.mark();
        let b = Rect::new(x, y, w, h);
        kit::sheet(p, b);
        hit(s, b, Target::Create(Cr::Shield));
        let inside = Rect::new(x + S3, y, w - 2.0 * S3, h);
        match k {
            Sheet::Tempo => self.tempo_sheet(p, s, inside),
            Sheet::Metre => self.metre_sheet(p, s, inside),
            Sheet::Click => self.click_sheet(p, s, inside),
            Sheet::Record => self.record_sheet(p, s, inside),
            Sheet::Engine => self.engine_sheet(p, s, inside),
        }
        let k = kit::ease(at, kit::OPEN);
        p.fade_since(mark, (0.0, (1.0 - k) * -S4), k);
    }

    fn tempo_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.text(r.x, r.y + 28.0, kit::TITLE, "Tempo");
        let mut line = std::mem::take(&mut self.bars.line);
        let typed = matches!(self.naming, Some((Named::Value(id), _)) if id == TEMPO_ID);
        match &self.naming {
            Some((_, text)) if typed => line.clone_from(text),
            _ => bpm_text(&mut line, self.project.bpm),
        }
        let field = Rect::new(r.x + r.w - 140.0, r.y + S1, 140.0, 40.0);
        let t = Target::Create(Cr::Transport(Tp::Type));
        kit::field(p, s, field, Icon::Tempo, (&line, "120"), typed, t);
        let step = |n: i16, l: &'static str| (l, false, Tp::By(n));
        let steps = [
            step(-100, "-1"),
            step(-10, "-0.1"),
            step(-1, "-0.01"),
            step(1, "+0.01"),
            step(10, "+0.1"),
            step(100, "+1"),
        ];
        let y = choices(p, s, (r.x, r.y + 52.0, r.w), "By a little", &steps);
        let half = r.w - S1;
        let _ = choices(
            p,
            s,
            (r.x, y, half * 0.5),
            "Half or double",
            &[("Half", false, Tp::Times(false)), ("Double", false, Tp::Times(true))],
        );
        let x = r.x + half * 0.5 + S1;
        let tap = Rect::new(x, y + CAPTION_H, half * 0.25 - S1, BUTTON);
        p.text(x, y + 11.0, kit::CAPTION, "In time");
        kit::button(p, s, tap, "Tap", Look::Main(SUGAR), Target::Create(Cr::Shell(shell::Sh::Tap)));
        // The song on a deck, for a beat made to go with it.
        let deck = Rect::new(tap.x + tap.w + S1, tap.y, half * 0.25, BUTTON);
        p.text(deck.x, y + 11.0, kit::CAPTION, "As the deck");
        match s.deck_tempo() {
            Some(bpm) => {
                bpm_text(&mut line, bpm as f32);
                kit::button(p, s, deck, &line, Look::Plain, Target::Create(Cr::Transport(Tp::Deck)));
            }
            None => kit::centred(p, deck, Style { colour: kit::TEXT3, ..kit::SMALL }, "No song"),
        }
        p.text_in(r.x, r.y + r.h - S3, r.w, SMALL, "On the number: drag up or down, across for hundredths");
        self.bars.line = line;
    }

    fn metre_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let (n, unit) = self.metre_shown();
        p.text(r.x, r.y + 28.0, kit::TITLE, "Time signature");
        let mut line = std::mem::take(&mut self.bars.line);
        line.clear();
        let _ = write!(line, "{n}/{unit}");
        let w = p.text_width(kit::NUMBER, &line);
        p.text(r.x + r.w - w, r.y + 30.0, kit::NUMBER, &line);
        let y = r.y + 44.0;
        let half = (r.w - S2) * 0.5;
        p.text(r.x, y + 11.0, kit::CAPTION, "Beats to a bar");
        let side = Rect::new(r.x, y + CAPTION_H, TOUCH, BUTTON);
        kit::icon_button(p, s, side, Icon::Minus, Look::Plain, Target::Create(Cr::Transport(Tp::Beats(-1))));
        let up = Rect::new(r.x + half - TOUCH, side.y, TOUCH, BUTTON);
        kit::icon_button(p, s, up, Icon::Plus, Look::Plain, Target::Create(Cr::Transport(Tp::Beats(1))));
        let mid = Rect::new(side.x + TOUCH, side.y, half - 2.0 * TOUCH, BUTTON);
        kit::centred(p, mid, kit::TITLE, number(&mut line, usize::from(n)));
        self.bars.line = line;
        let units = UNITS.map(|u| (["2", "4", "8", "16"][u.trailing_zeros() as usize - 1], u == unit, Tp::Unit(u)));
        let y = choices(p, s, (r.x + half + S2, y, half), "A beat is a note of", &units);
        let ready =
            [("4/4", 4, 4), ("3/4", 3, 4), ("2/4", 2, 4), ("5/4", 5, 4), ("6/8", 6, 8), ("7/8", 7, 8), ("12/8", 12, 8)];
        let ready = ready.map(|(l, a, b)| (l, (a, b) == (n, unit), Tp::Sig(a, b)));
        let y = choices(p, s, (r.x, y, r.w), "Ready made", &ready);
        let bar = self.project.bar_beat(self.cursor as f32).0;
        let from = format!("From bar {bar} on");
        let here = self.transport.here;
        choices(
            p,
            s,
            (r.x, y, r.w),
            "It goes for",
            &[("The whole song", !here, Tp::Here(false)), (&from, here, Tp::Here(true))],
        );
    }

    fn click_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let ways = self.transport.ways;
        p.text(r.x, r.y + 28.0, kit::TITLE, "Metronome");
        let on = Rect::new(r.x + r.w - 72.0, r.y + S1, 72.0, BUTTON);
        let look = if self.click { Look::On(SUGAR) } else { Look::Plain };
        kit::button(p, s, on, if self.click { "On" } else { "Off" }, look, Target::Create(Cr::Click));
        let sounds: [_; CLICKS.len()] =
            std::array::from_fn(|i| (CLICKS[i], ways.click.sound == i as u8, Tp::Sound(i as u8)));
        let y = choices(p, s, (r.x, r.y + 48.0, r.w), "Sound", &sounds);
        let splits = SPLITS.map(|(l, n)| (l, ways.click.split == n, Tp::Split(n)));
        let y = choices(p, s, (r.x, y, r.w), "Clicks on", &splits);
        let half = (r.w - S2) * 0.5;
        p.text(r.x, y + 11.0, kit::CAPTION, "Level");
        let (lo, hi) = CLICK_DB;
        let level = Rect::new(r.x, y + CAPTION_H, half, BUTTON);
        let t = Target::Create(Cr::Transport(Tp::Level));
        slider(p, level, (ways.click.db - lo) / (hi - lo), kit::lift(s, t));
        let mut line = std::mem::take(&mut self.bars.line);
        line.clear();
        let _ = write!(line, "{:+.1} dB", ways.click.db);
        let w = p.text_width(kit::CAPTION, &line);
        p.text(level.x + half - w, y + 11.0, Style { colour: TEXT, ..kit::CAPTION }, &line);
        self.bars.line = line;
        hit(s, kit::touch(level), t);
        choices(
            p,
            s,
            (r.x + half + S2, y, half),
            "Heard",
            &[("Bar louder", ways.click.accent, Tp::Accent), ("Takes only", ways.only, Tp::Only)],
        );
    }

    fn record_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let ways = self.transport.ways;
        p.text(r.x, r.y + 28.0, kit::TITLE, "Recording");
        let on = Rect::new(r.x + r.w - 72.0, r.y + S1, 72.0, BUTTON);
        let look = if self.recording { Look::Main(kit::REC) } else { Look::Plain };
        kit::button(p, s, on, if self.recording { "Armed" } else { "Off" }, look, Target::Create(Cr::Record));
        let y = choices(
            p,
            s,
            (r.x, r.y + 48.0, r.w),
            "Takes",
            &[("Keys played", ways.notes, Tp::Notes), ("Knobs turned", ways.knobs, Tp::Knobs)],
        );
        let y = self.record_ways(p, s, Rect::new(r.x, y, r.w, 0.0));
        let bars = if self.count_in { ways.bars } else { 0 };
        let names = ["Off", "1 bar", "2 bars", "4 bars"];
        let counts: [_; BARS.len()] = std::array::from_fn(|i| (names[i], bars == BARS[i], Tp::Bars(BARS[i])));
        let y = choices(p, s, (r.x, y, r.w), "Count in", &counts);
        choices(
            p,
            s,
            (r.x, y, r.w),
            "Playing starts",
            &[("Every time counted in", ways.every, Tp::Every), ("With the first key", ways.wait, Tp::Wait)],
        );
    }

    /// How notes go into the pattern: the gear page's own switches, where a take is set up too. Where it ends.
    fn record_ways(&self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        let rec = self.midi.recording;
        let half = (r.w - S2) * 0.5;
        let of =
            |caption, items: [(&'static str, bool, Md); 2]| (caption, items.map(|(l, on, t)| (l, on, Cr::Midi(t))));
        let sets = [
            of(
                "Notes there already",
                [("Stay", !rec.replace, Md::Replace(false)), ("Make way", rec.replace, Md::Replace(true))],
            ),
            of(
                "Notes start",
                [("On the snap", rec.on_grid, Md::OnGrid(true)), ("As played", !rec.on_grid, Md::OnGrid(false))],
            ),
        ];
        let mut end = r.y;
        for (n, (caption, items)) in sets.iter().enumerate() {
            end = pressed(p, s, (r.x + n as f32 * (half + S2), r.y, half), caption, items);
        }
        end
    }

    fn engine_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.text(r.x, r.y + 28.0, kit::TITLE, "Engine");
        let clear = Rect::new(r.x + r.w - 72.0, r.y + S1, 72.0, BUTTON);
        kit::button(p, s, clear, "Clear", Look::Plain, Target::Create(Cr::Transport(Tp::Forget)));
        let Some(live) = &self.live else {
            let room = Rect::new(r.x, r.y + 48.0, r.w, r.h - 60.0);
            return kit::empty(p, room, Icon::Power, "At rest", "Play, and see what the sound costs");
        };
        let told = live.telemetry();
        let mut line = std::mem::take(&mut self.bars.line);
        let mut y = r.y + 64.0;
        let mut row = |p: &mut Painter, name: &str, value: &str, ink: u32| {
            p.text_in(r.x, y, r.w * 0.5, SMALL, name);
            let w = p.text_width(kit::LABEL, value);
            p.text(r.x + r.w - w, y, Style { colour: ink, ..kit::LABEL }, value);
            y += LINE;
        };
        line.clear();
        let _ = write!(line, "{:.0}% now, {:.0}% at most", self.transport.load * 100.0, self.transport.peak * 100.0);
        row(p, "Of the time there is", &line, TEXT);
        line.clear();
        let _ = write!(line, "{}, {:.1} kHz", told.late(), live.rate() / 1000.0);
        row(p, "Late buffers, rate", &line, if told.late() > 0 { kit::REC } else { TEXT });
        // Both channels and strips, the heaviest first.
        let channels = self.project.channels.iter().enumerate();
        let strips = self.project.strips.iter().enumerate();
        let mut all: Vec<(&str, f32, u32)> = channels
            .map(|(i, c)| (c.name.as_str(), live.channel_load(i), look::hue(i)))
            .chain(strips.map(|(i, x)| (x.name.as_str(), live.strip_load(i), kit::TEXT2)))
            .filter(|x| x.1 > 5e-4)
            .collect();
        all.sort_by(|a, b| b.1.total_cmp(&a.1));
        let most = all.first().map_or(1.0, |x| x.1);
        for &(name, share, hue) in all.iter().take(HEAVIEST) {
            p.text_in(r.x, y, 120.0, SMALL, name);
            let bar = Rect::new(r.x + 128.0, y - 6.0, r.w - 128.0 - 52.0, 4.0);
            p.rect(bar.x, bar.y, bar.w, bar.h, 2.0, kit::INK0);
            p.rect(bar.x, bar.y, (bar.w * share / most).max(3.0), bar.h, 2.0, hue);
            line.clear();
            let _ = write!(line, "{:.1}%", share * 100.0);
            let w = p.text_width(kit::CAPTION, &line);
            p.text(r.x + r.w - w, y, kit::CAPTION, &line);
            y += LINE;
        }
        self.bars.line = line;
    }
}

/// A row of a sheet: its caption's height, its buttons' and the whole.
const CAPTION_H: f32 = 17.0;
const BUTTON: f32 = 38.0;
const ROW_H: f32 = 64.0;
/// A line of the engine's sheet.
const LINE: f32 = 22.0;

/// Buttons of one width along `(x, y, w)` under `caption`, those that are on washed; each is touched as tall as
/// a finger needs. Where the row ends.
fn choices(p: &mut Painter, s: &mut State, at: (f32, f32, f32), caption: &str, items: &[(&str, bool, Tp)]) -> f32 {
    let items: Vec<_> = items.iter().map(|&(l, on, t)| (l, on, Cr::Transport(t))).collect();
    pressed(p, s, at, caption, &items)
}

fn pressed(
    p: &mut Painter,
    s: &mut State,
    (x, y, w): (f32, f32, f32),
    caption: &str,
    items: &[(&str, bool, Cr)],
) -> f32 {
    p.text_in(x, y + 11.0, w, kit::CAPTION, caption);
    let cell = (w + S1) / items.len().max(1) as f32;
    for (n, &(label, on, t)) in items.iter().enumerate() {
        let b = Rect::new(x + n as f32 * cell, y + CAPTION_H, cell - S1, BUTTON);
        let (d, ink) = kit::face(p, s, b, if on { Look::On(SUGAR) } else { Look::Plain }, Target::Create(t));
        kit::centred(p, d, Style { colour: ink, ..LABEL }, label);
        hit(s, Rect::new(b.x, b.y - 5.0, cell, TOUCH), Target::Create(t));
    }
    y + ROW_H
}

/// A level along `r`, filled to `u`, its cap raised.
fn slider(p: &mut Painter, r: Rect, u: f32, push: f32) {
    let (mid, x) = (r.y + r.h * 0.5, r.x + S2 + (r.w - S4) * u.clamp(0.0, 1.0));
    p.rect(r.x, mid - 2.0, r.w, 4.0, 2.0, kit::INK0);
    p.rect(r.x, mid - 2.0, x - r.x, 4.0, 2.0, look::mix(kit::INK2, SUGAR, 0.6 + 0.4 * push));
    p.gradient(x - 7.0, mid - 11.0, 14.0, 22.0, kit::R1, look::HEAD, look::mix(kit::TEXT2, look::HEAD, push), 0.0, 0);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{paint_at, tap};
    use super::*;

    const DESK: (f32, f32) = (1920.0, 1080.0);
    const PHONE: (f32, f32) = (890.0, 411.0);

    fn open(size: (f32, f32)) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, size.0, size.1);
        s
    }

    /// Create with its studio running, a voice pulled by hand in place of the sound card.
    struct Studio {
        s: State,
        voice: Box<dyn djsugar_engine::Voice>,
        size: (f32, f32),
    }

    impl Studio {
        fn new(song: bool, size: (f32, f32)) -> Studio {
            let mut s = open(size);
            s.create.project = crate::create::template(1);
            s.create.song = song;
            let (live, voice) = Live::start(&s.create.project, s.create.what(), 48_000.0);
            s.create.live = Some(live);
            let mut of = Studio { s, voice, size };
            of.run(2);
            of
        }

        /// So many screens of sixty to a second, and the sound of each: the loudest of it.
        fn run(&mut self, screens: usize) -> f32 {
            let mut peak = 0.0f32;
            for _ in 0..screens {
                let (mut l, mut r) = (vec![0.0f32; 800], vec![0.0f32; 800]);
                self.voice.render(&mut l, &mut r);
                peak = l.iter().fold(peak, |m, x| m.max(x.abs()));
                paint_at(&mut self.s, self.size.0, self.size.1);
            }
            peak
        }

        fn head(&self) -> f32 {
            self.s.create.head().expect("it plays or is held")
        }

        fn plays(&self) -> bool {
            self.s.create.playhead().is_some()
        }
    }

    fn press(t: Tp) -> Cr {
        Cr::Transport(t)
    }

    /// `t` pressed at its middle, moved by `by` and let go.
    fn drag(s: &mut State, t: Cr, by: (f32, f32)) {
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        for k in 1..=10 {
            s.create_drag(t, at.0 + by.0 * k as f32 / 10.0, at.1 + by.1 * k as f32 / 10.0);
        }
        s.create_release(t, (at.0 + by.0, at.1 + by.1));
    }

    fn hold(s: &mut State, t: Cr) {
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        s.create_hold(t, at);
    }

    #[test]
    fn paused_it_goes_on_from_where_it_was_and_stopped_it_starts_over() {
        for song in [false, true] {
            let mut x = Studio::new(song, DESK);
            tap(&mut x.s, Cr::Play);
            x.run(40);
            assert!(x.plays());
            tap(&mut x.s, press(Tp::Pause));
            x.run(20);
            let at = x.head();
            assert!(!x.plays() && at > 2.0, "held at {at}");
            x.run(20);
            assert_eq!(x.head(), at, "it stays there");
            tap(&mut x.s, Cr::Play);
            x.run(3);
            assert!(x.plays() && x.head() > at && x.head() < at + 2.0, "on from {at}: {}", x.head());
            tap(&mut x.s, Cr::Play);
            x.run(2);
            assert!(!x.plays() && x.s.create.head().is_none(), "stopped");
            tap(&mut x.s, Cr::Play);
            x.run(3);
            assert!(x.head() < 1.5, "from the start: {}", x.head());
        }
    }

    #[test]
    fn held_in_place_the_song_is_worked_on_and_goes_on_from_there() {
        let mut x = Studio::new(true, DESK);
        tap(&mut x.s, Cr::Play);
        x.run(40);
        tap(&mut x.s, press(Tp::Pause));
        x.run(2);
        let at = x.head();
        // A step more, another metronome and an effect: the graph is made anew each time.
        x.s.create.project.patterns[0].steps[3][5] = 100;
        x.run(2);
        x.s.create.click = true;
        x.run(2);
        x.s.create.project.strips[1].inserts[0] = crate::create::Insert::new(4);
        x.run(2);
        assert!((x.head() - at).abs() < 0.01, "{at} became {}", x.head());
        tap(&mut x.s, press(Tp::Pause));
        x.run(3);
        assert!(x.plays() && x.head() > at && x.head() < at + 2.0, "on from {at}: {}", x.head());
    }

    #[test]
    fn play_held_down_pauses_and_a_moved_cursor_lets_go_of_it() {
        let mut x = Studio::new(true, DESK);
        tap(&mut x.s, Cr::Play);
        x.run(40);
        let was = x.head();
        hold(&mut x.s, Cr::Play);
        x.run(3);
        assert!(!x.plays() && (x.head() - was).abs() < 1.0, "held near {was}: {}", x.head());
        x.s.create.cursor = 16;
        x.run(2);
        assert!(x.s.create.head().is_none(), "elsewhere, nothing is held");
        tap(&mut x.s, Cr::Play);
        x.run(3);
        assert!((16.0..18.0).contains(&x.head()), "it plays from there: {}", x.head());
    }

    #[test]
    fn the_clock_turns_to_minutes_and_moves_through_the_song() {
        let mut x = Studio::new(true, DESK);
        tap(&mut x.s, press(Tp::Clock));
        assert!(x.s.create.transport.ways.minutes);
        tap(&mut x.s, press(Tp::Clock));
        assert!(!x.s.create.transport.ways.minutes);
        drag(&mut x.s, press(Tp::Clock), (200.0, 0.0));
        let half = x.s.create.project.song_steps() / 2;
        assert!(x.s.create.cursor.abs_diff(half) <= 16, "half way: {} of {half}", x.s.create.cursor);
        assert!(!x.s.create.transport.ways.minutes, "a drag is no tap");
        // While it plays it moves there and plays on.
        tap(&mut x.s, Cr::Play);
        x.run(5);
        drag(&mut x.s, press(Tp::Clock), (-400.0, 0.0));
        x.run(3);
        assert!(x.plays() && x.head() < 3.0, "{}", x.head());
        // Held, it is held there.
        tap(&mut x.s, press(Tp::Pause));
        x.run(2);
        drag(&mut x.s, press(Tp::Clock), (200.0, 0.0));
        x.run(2);
        assert!(!x.plays() && (x.head() - half as f32).abs() <= 17.0, "{} of {half}", x.head());
    }

    #[test]
    fn the_tempo_is_dragged_by_beats_and_across_by_hundredths_and_typed() {
        let mut s = open(DESK);
        s.create.project.bpm = 120.0;
        let t = press(Tp::Bpm);
        drag(&mut s, t, (0.0, -40.0));
        assert_eq!(s.create.project.bpm, 130.0);
        drag(&mut s, t, (28.0, 0.0));
        assert!((s.create.project.bpm - 130.07).abs() < 1e-3, "{}", s.create.project.bpm);
        drag(&mut s, t, (0.0, 9000.0));
        assert_eq!(s.create.project.bpm, pulse::TEMPOS.0);
        for want in [130.07, 130.0, 120.0] {
            s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
            assert!((s.create.project.bpm - want).abs() < 1e-3, "undone to {want}: {}", s.create.project.bpm);
        }
        // Tapped, its sheet: a hundredth, half and double.
        tap(&mut s, t);
        paint_at(&mut s, DESK.0, DESK.1);
        tap(&mut s, press(Tp::By(-1)));
        assert!((s.create.project.bpm - 119.99).abs() < 1e-3);
        tap(&mut s, press(Tp::Times(false)));
        assert!((s.create.project.bpm - 59.995).abs() < 1e-3);
        tap(&mut s, press(Tp::Type));
        s.create.naming = Some((Named::Value(TEMPO_ID), "174.5".into()));
        s.create_key(Key::Enter, Mods::default());
        assert_eq!(s.create.project.bpm, 174.5);
        assert!(s.create_key(Key::Escape, Mods::default()) && s.create.transport.sheet.is_none());
    }

    #[test]
    fn any_metre_is_set_for_the_song_or_from_the_cursors_bar_on() {
        let mut s = open(DESK);
        s.create.song = true;
        tap(&mut s, Cr::Sig);
        paint_at(&mut s, DESK.0, DESK.1);
        tap(&mut s, press(Tp::Sig(7, 8)));
        assert_eq!(s.create.project.sig, (7, 8));
        tap(&mut s, press(Tp::Beats(1)));
        tap(&mut s, press(Tp::Unit(16)));
        assert_eq!(s.create.project.sig, (8, 16));
        tap(&mut s, press(Tp::Sig(4, 4)));
        s.create.cursor = 32;
        tap(&mut s, press(Tp::Here(true)));
        tap(&mut s, press(Tp::Sig(3, 4)));
        let p = &s.create.project;
        assert_eq!((p.sig, p.sig_at(31), p.sig_at(32)), ((4, 4), (4, 4), (3, 4)));
        assert_eq!(p.bar_beat(44.0), (4, 1, 1), "bars of three from the third on");
    }

    #[test]
    fn how_it_works_is_kept_from_one_time_to_the_next() {
        let click = Click { sound: 3, db: -7.5, accent: false, split: 2 };
        let ways =
            Ways { click, only: true, bars: 4, every: true, wait: true, notes: false, knobs: false, minutes: true };
        assert_eq!(Ways::read(&ways.words()), ways);
        assert_eq!(Ways::read(&Ways::default().words()), Ways::default());
        assert_eq!(Ways::read("count-bars=77 what"), Ways::default());
    }

    #[test]
    fn it_counts_in_the_bars_asked_for_and_before_every_play_if_asked() {
        let mut x = Studio::new(false, DESK);
        x.s.create.count_in = true;
        x.s.create.transport.ways.bars = 2;
        assert_eq!(x.s.create.plan(true).lead, 0, "nothing is recorded, nothing counted");
        x.s.create.transport.ways.every = true;
        tap(&mut x.s, Cr::Play);
        x.run(3);
        let left = x.s.create.live.as_ref().and_then(Live::counting).expect("it counts in");
        assert!((29.0..=32.0).contains(&left), "two bars: {left}");
        x.s.create.count_in = false;
        x.run(2);
        assert!(x.s.create.live.as_ref().and_then(Live::counting).is_some(), "a count begun goes on");
        // Held while it counts, it goes on counting.
        tap(&mut x.s, press(Tp::Pause));
        x.run(2);
        tap(&mut x.s, press(Tp::Pause));
        x.run(2);
        assert!(x.s.create.live.as_ref().and_then(Live::counting).is_some_and(|l| l < left));
    }

    #[test]
    fn the_metronome_is_heard_alone_with_any_sound_and_only_in_takes_if_asked() {
        let mut x = Studio::new(false, DESK);
        x.s.create.project.patterns[0].steps.iter_mut().for_each(|s| s.fill(0));
        x.s.create.project.patterns[0].notes.iter_mut().for_each(Vec::clear);
        tap(&mut x.s, Cr::Play);
        assert!(x.run(30) < 1e-4, "an empty pattern is silent");
        x.s.create.click = true;
        for n in 0..CLICKS.len() as u8 {
            x.s.create.transport.ways.click.sound = n;
            x.run(2);
            assert!(x.run(40) > 0.01, "{} is heard", CLICKS[usize::from(n)]);
        }
        x.s.create.transport.ways.only = true;
        x.run(40);
        assert!(x.run(40) < 1e-3, "nothing is taken");
        x.s.create.recording = true;
        x.run(2);
        assert!(x.run(40) > 0.01, "a take is");
    }

    #[test]
    fn a_waiting_take_starts_with_the_first_key_and_has_it() {
        let mut x = Studio::new(false, DESK);
        let c = x.s.create.channel;
        x.s.create.project.patterns[0].notes[c].clear();
        x.s.create.recording = true;
        x.s.create.transport.ways.wait = true;
        tap(&mut x.s, Cr::Play);
        x.run(60);
        assert!(!x.plays() && x.s.create.waiting(), "it waits");
        let sink = x.s.create.live.as_ref().unwrap().sink(Default::default());
        sink("Keys", [0x90, 64, 100]);
        x.run(20);
        assert!(x.plays() && !x.s.create.waiting(), "the key started it");
        sink("Keys", [0x80, 64, 0]);
        x.run(3);
        let took = &x.s.create.project.patterns[0].notes[c];
        assert_eq!(took.len(), 1, "one note, once: {took:?}");
        assert_eq!((took[0].at, took[0].pitch), (0, 64), "at the very start");
        // Play pressed again while it waits calls it off.
        tap(&mut x.s, Cr::Play);
        x.run(3);
        tap(&mut x.s, Cr::Play);
        assert!(x.s.create.waiting());
        tap(&mut x.s, Cr::Play);
        x.run(2);
        assert!(!x.s.create.waiting() && !x.plays());
    }

    #[test]
    fn a_take_leaves_out_what_it_is_told_to() {
        let mut x = Studio::new(false, DESK);
        let c = x.s.create.channel;
        x.s.create.project.patterns[0].notes[c].clear();
        x.s.create.recording = true;
        x.s.create.transport.ways.notes = false;
        assert!(!x.s.create.takes_notes() && x.s.create.takes_knobs());
        tap(&mut x.s, Cr::Play);
        x.run(3);
        let sink = x.s.create.live.as_ref().unwrap().sink(Default::default());
        sink("Keys", [0x90, 64, 100]);
        x.run(10);
        sink("Keys", [0x80, 64, 0]);
        x.run(3);
        assert!(x.s.create.project.patterns[0].notes[c].is_empty());
    }

    #[test]
    fn a_switch_held_opens_its_sheet_and_stays_as_it_was() {
        let mut s = open(DESK);
        for (t, k) in [(Cr::Click, Sheet::Click), (Cr::CountIn, Sheet::Record), (Cr::Record, Sheet::Record)] {
            let was = (s.create.click, s.create.count_in, s.create.recording);
            hold(&mut s, t);
            assert_eq!(s.create.transport.sheet.map(|x| x.0), Some(k));
            assert_eq!((s.create.click, s.create.count_in, s.create.recording), was, "{t:?}");
            paint_at(&mut s, DESK.0, DESK.1);
            tap(&mut s, press(Tp::Shut));
            paint_at(&mut s, DESK.0, DESK.1);
        }
    }

    /// Every sheet lies on the screen with all that can be pressed in it, none over another.
    #[test]
    fn the_sheets_fit_a_phone_either_way_up_and_a_desktop() {
        for size in [PHONE, (412.0, 915.0), (800.0, 360.0), DESK] {
            let mut x = Studio::new(true, size);
            x.s.create.recording = true;
            tap(&mut x.s, Cr::Play);
            x.run(3);
            for k in [Sheet::Tempo, Sheet::Metre, Sheet::Click, Sheet::Record, Sheet::Engine] {
                x.s.create.transport.sheet = Some((k, Rect::new(size.0 * 0.5, 10.0, 48.0, 48.0), crate::clock::now()));
                x.run(1);
                let from = x.s.hits.iter().position(|h| h.target == Target::Create(press(Tp::Shut))).expect("open");
                let on: Vec<_> = x.s.hits[from + 2..].iter().map(|h| (h.rect, h.target)).collect();
                assert!(!on.is_empty());
                let sheet = x.s.hits[from + 1].rect;
                assert!(sheet.y >= 0.0 && sheet.y + sheet.h <= size.1 + 0.5, "{k:?} at {size:?}: {sheet:?}");
                for (i, (a, t)) in on.iter().enumerate() {
                    assert!(a.w >= 40.0 && a.h >= 38.0, "{t:?} can be touched: {a:?}");
                    assert!(a.x >= sheet.x - 6.0 && a.x + a.w <= sheet.x + sheet.w + 6.0, "{t:?} in {k:?}: {a:?}");
                    for (b, u) in &on[i + 1..] {
                        let apart = a.x + a.w <= b.x + 5.0
                            || b.x + b.w <= a.x + 5.0
                            || a.y + a.h <= b.y + 5.0
                            || b.y + b.h <= a.y + 5.0;
                        assert!(apart, "{k:?} at {size:?}: {t:?} {a:?} covers {u:?} {b:?}");
                    }
                }
            }
        }
    }

    /// From the narrowest desktop to the widest, the bar's parts stand beside each other, on the screen.
    #[test]
    fn the_bar_fits_every_width() {
        for w in [1000.0, 1100.0, 1280.0, 1366.0, 1536.0, 1700.0, 1839.0, 1840.0, 1920.0, 2560.0] {
            let s = open((w, 900.0));
            let level = Cr::Turn(ParamId::new(0, Slot::Strip, STRIP_GAIN));
            // The transport, and the second row where there is one.
            let rows =
                [Cr::Play, level].map(|t| s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} at {w}")));
            // The docked browser beside the second row has tabs of its own.
            let bar = s.hits.iter().filter(|h| !matches!(h.target, Target::Create(Cr::BrowseTab(_) | Cr::Find)));
            let row: Vec<_> = bar.map(|h| (h.rect, h.target)).collect();
            let on = |y: f32| row.iter().filter(move |h| h.0.y < y + 40.0 && h.0.y + h.0.h > y + 8.0 && h.0.h <= TOUCH);
            let row: Vec<_> = on(rows[0].y).chain(on(rows[1].y).filter(|_| rows[1].y > rows[0].y + 1.0)).collect();
            for (i, (a, t)) in row.iter().enumerate() {
                assert!(a.x >= 0.0 && a.x + a.w <= w + 0.5, "at {w}: {t:?} {a:?}");
                for (b, u) in &row[i + 1..] {
                    let beside = a.x + a.w <= b.x + 0.5 || b.x + b.w <= a.x + 0.5;
                    let apart = beside || a.y + a.h <= b.y + 0.5 || b.y + b.h <= a.y + 0.5;
                    assert!(apart, "at {w}: {t:?} {a:?} covers {u:?} {b:?}");
                }
            }
            let engine = press(Tp::Open(Sheet::Engine));
            for t in [press(Tp::Pause), press(Tp::Mode(true)), press(Tp::Bpm), Cr::Sig, engine] {
                assert!(s.rect_of(Target::Create(t)).is_some(), "{t:?} at {w}");
            }
        }
    }

    #[test]
    fn a_phone_has_all_of_it_under_more() {
        for size in [PHONE, (412.0, 915.0)] {
            let mut s = open(size);
            tap(&mut s, Cr::More);
            paint_at(&mut s, size.0, size.1);
            let engine = press(Tp::Open(Sheet::Engine));
            for t in [press(Tp::Pause), press(Tp::Start), press(Tp::Clock), press(Tp::Bpm), Cr::Sig, engine] {
                let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} at {size:?}"));
                assert!(r.x >= 0.0 && r.x + r.w <= size.0 && r.y + r.h <= size.1, "{t:?} at {size:?}: {r:?}");
            }
            assert!(!s.create.song);
            tap(&mut s, press(Tp::Mode(true)));
            assert!(s.create.song);
        }
    }

    #[test]
    fn the_engine_tells_its_voices_and_what_costs_most() {
        let mut x = Studio::new(false, DESK);
        tap(&mut x.s, Cr::Play);
        x.run(30);
        let live = x.s.create.live.as_ref().unwrap();
        assert!(live.telemetry().voices() > 0);
        let n = x.s.create.project.channels.len();
        assert!((0..n).any(|i| live.channel_load(i) > 0.0), "a channel costs something");
        assert!(x.s.create.transport.peak > 0.0);
        tap(&mut x.s, press(Tp::Open(Sheet::Engine)));
        x.run(2);
        tap(&mut x.s, press(Tp::Forget));
        assert_eq!(x.s.create.transport.peak, 0.0);
    }

    /// Stopped, the screen comes to rest, on a phone too where the meter is put away.
    #[test]
    fn stopped_nothing_moves_any_more() {
        for size in [PHONE, DESK] {
            let mut x = Studio::new(false, size);
            tap(&mut x.s, Cr::Play);
            x.run(30);
            x.s.create.transport.load = 0.6;
            tap(&mut x.s, Cr::Play);
            x.run(400);
            assert!(!x.s.create_moving(), "at {size:?}: load {}", x.s.create.transport.load);
        }
    }

    /// Each sheet and the bar at several widths, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn transport_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, w, h, scale) in [
            ("phone", 2316u32, 1080u32, 2.6f32),
            ("upright", 1080, 2316, 2.6),
            ("small", 1000, 700, 1.0),
            ("desk", 1920, 1080, 1.0),
        ] {
            let size = (w as f32 / scale, h as f32 / scale);
            let mut x = Studio::new(true, size);
            x.s.create.click = true;
            tap(&mut x.s, Cr::Play);
            x.run(90);
            let of = |k: Option<Sheet>| k.map_or("bar".to_owned(), |k| format!("{k:?}").to_lowercase());
            let sheets = [Sheet::Tempo, Sheet::Metre, Sheet::Click, Sheet::Record, Sheet::Engine];
            for k in std::iter::once(None).chain(sheets.map(Some)) {
                let t = match k {
                    Some(Sheet::Metre) => Cr::Sig,
                    Some(Sheet::Click) => Cr::Click,
                    Some(Sheet::Record) => Cr::Record,
                    Some(Sheet::Engine) => press(Tp::Open(Sheet::Engine)),
                    _ => press(Tp::Bpm),
                };
                x.run(1);
                let from = x.s.rect_of(Target::Create(t)).unwrap_or(Rect::new(size.0 * 0.6, 4.0, 48.0, 48.0));
                x.s.create.transport.sheet = k.map(|k| (k, from, crate::clock::now() - Duration::from_secs(1)));
                super::super::tests::shot(&mut x.s, (w, h, scale), &format!("{dir}/transport-{tag}-{}.ppm", of(k)));
            }
            x.s.create.transport.sheet = None;
            tap(&mut x.s, Cr::Play);
            (x.s.create.count_in, x.s.create.transport.ways.every) = (true, true);
            x.run(2);
            tap(&mut x.s, Cr::Play);
            x.run(20);
            super::super::tests::shot(&mut x.s, (w, h, scale), &format!("{dir}/transport-{tag}-count.ppm"));
            if size.0 < WIDE {
                tap(&mut x.s, Cr::More);
                x.s.create.bars.more_at = Some(crate::clock::now() - Duration::from_secs(1));
                super::super::tests::shot(&mut x.s, (w, h, scale), &format!("{dir}/transport-{tag}-more.ppm"));
            }
        }
    }
}
