//! Create heard live: the project built for the studio engine, which plays in the main mix beside the decks.
//! An edit rebuilds the graph on this thread and swaps it in at the same place, so the beat plays on.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};

use djsugar_controllers::mpe::{Expression, Mpe};
use djsugar_studio as studio;
use studio::Command;

use super::Project;
use super::render::{self, Decoded, TICK, What};

/// The studio's engine as the main mix's voice.
struct Played(studio::Engine);

impl djsugar_engine::Voice for Played {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.0.process_planar(left, right);
    }
}

#[derive(Debug)]
pub struct Live {
    studio: studio::Studio,
    /// What the graph playing was built from.
    built: Option<(Project, What, Plan)>,
    /// How the next build plays: from where, with a click, after a count-in.
    plan: Plan,
    tracks: Vec<Option<u16>>,
    strips: Vec<u16>,
    decoded: Decoded,
    /// The loop's length in the engine's ticks.
    span: i64,
    /// The studio track keyboards play (above `u16::MAX`: none).
    aim: Arc<AtomicU32>,
    heard: Receiver<Heard>,
    hear: SyncSender<Heard>,
    /// Every message keyboards send, for MIDI learn.
    moved: Receiver<[u8; 3]>,
    move_to: SyncSender<[u8; 3]>,
}

/// A key pressed on a keyboard: pitch, velocity and the engine's tick then.
type Heard = (u8, u8, f64);

/// Where in the song playing starts and loops, the metronome, and the bars counted in first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plan {
    /// The song's steps looped; None for its whole length from `from`.
    pub region: Option<(u32, u32)>,
    pub from: u32,
    pub click: bool,
    /// Steps of clicks before the music, while counting in.
    pub lead: u32,
}

impl Live {
    /// A studio for `p` at `rate`, and the voice to hand the main mix.
    pub fn start(p: &Project, what: What, rate: f32) -> (Live, Box<dyn djsugar_engine::Voice>) {
        let mut decoded = Decoded::new();
        let plan = Plan::default();
        let (b, span) = build(p, what, plan, &mut decoded);
        let (studio, engine) = studio::connect(&b.project, &b.bank, studio::Setup::new(rate));
        studio.send(Command::Looping(true));
        let (hear, heard) = sync_channel(256);
        let (move_to, moved) = sync_channel(256);
        let aim = Arc::new(AtomicU32::new(u32::MAX));
        let (tracks, strips) = (b.tracks, b.strips);
        let live = Live {
            studio,
            built: Some((p.clone(), what, plan)),
            plan,
            tracks,
            strips,
            decoded,
            span,
            aim,
            heard,
            hear,
            moved,
            move_to,
        };
        (live, Box::new(Played(engine)))
    }

    /// Rebuilds the graph when the project or what is played changed since; true when it did.
    pub fn sync(&mut self, p: &Project, what: What) -> bool {
        self.studio.collect();
        let plan = self.plan;
        if self.built.as_ref().is_some_and(|(b, w, n)| b == p && *w == what && *n == plan) {
            return false;
        }
        let (b, span) = build(p, what, plan, &mut self.decoded);
        self.studio.load(&b.project, &b.bank);
        (self.tracks, self.strips, self.span) = (b.tracks, b.strips, span);
        self.built = Some((p.clone(), what, plan));
        true
    }

    /// How the next build plays; the click can change while playing, the rest takes hold at the next play.
    pub fn plan(&mut self, plan: Plan) {
        self.plan = plan;
    }

    pub fn planned(&self) -> Plan {
        self.plan
    }

    /// Plays from the plan's start, after its count-in.
    pub fn play(&self) {
        self.studio.locate(0);
        self.studio.play();
    }

    /// The count-in still to go, in steps, while it runs.
    pub fn counting(&self) -> Option<f32> {
        let t = self.studio.telemetry();
        let left = f64::from(self.plan.lead) - t.tick() / (TICK * i64::from(super::STEP)) as f64;
        (t.playing() && left > 0.0).then_some(left as f32)
    }

    pub fn stop(&self) {
        self.studio.stop();
        self.studio.send(Command::Panic);
    }

    pub fn playing(&self) -> bool {
        self.studio.telemetry().playing()
    }

    /// Keyboards play `channel`'s track from now on.
    pub fn aim(&self, channel: usize) {
        let t = self.tracks.get(channel).copied().flatten().map_or(u32::MAX, u32::from);
        self.aim.store(t, Ordering::Relaxed);
    }

    /// What MIDI keyboards send, played at once on the aimed track and kept for [`Live::heard`]; an MPE
    /// instrument's bend, pressure and slide move each note on its own.
    pub fn sink(&self) -> djsugar_controllers::NoteSink {
        let (notes, aim, hear, moved) =
            (self.studio.notes(), self.aim.clone(), self.hear.clone(), self.move_to.clone());
        let mpe = Mutex::new(Mpe::default());
        Arc::new(move |[status, key, vel]: [u8; 3]| {
            let _ = moved.try_send([status, key, vel]);
            let Ok(track) = u16::try_from(aim.load(Ordering::Relaxed)) else { return };
            let said = mpe.lock().ok().and_then(|mut m| m.message(&[status, key, vel]));
            if let Some(Expression::Move { note, pitch, pressure, slide, .. }) = said {
                notes.expression(track, note, pitch - f32::from(note), pressure, slide);
            }
            let on = match status & 0xF0 {
                0x90 => vel > 0,
                0x80 => false,
                _ => return,
            };
            notes.note(track, key, if on { f32::from(vel) / 127.0 } else { 0.0 });
            if on {
                let _ = hear.try_send((key, vel, notes.telemetry().tick()));
            }
        })
    }

    /// Keys pressed since the last call: pitch, velocity and where in the loop (in Create's ticks) while playing.
    pub fn heard(&self) -> Vec<(u8, u8, Option<u32>)> {
        let playing = self.playing();
        let (span, lead) = (self.span.max(1) as f64, self.lead_ticks());
        let from = f64::from(self.start_step() * super::STEP);
        self.heard
            .try_iter()
            .map(|(k, v, t)| {
                (k, v, playing.then(|| ((t - lead).max(0.0).rem_euclid(span) / TICK as f64 + from) as u32))
            })
            .collect()
    }

    fn lead_ticks(&self) -> f64 {
        f64::from(self.plan.lead * super::STEP) * TICK as f64
    }

    /// The song's step the build starts at.
    fn start_step(&self) -> u32 {
        self.built.as_ref().map_or(0, |(_, w, n)| if *w == What::Song { n.region.map_or(n.from, |r| r.0) } else { 0 })
    }

    /// Messages keyboards sent since the last call.
    pub fn moved(&self) -> Vec<[u8; 3]> {
        self.moved.try_iter().collect()
    }

    /// The playhead in steps of the loop, while playing.
    pub fn step(&self) -> Option<f32> {
        let t = self.studio.telemetry();
        let at = (t.tick() - self.lead_ticks()).max(0.0).rem_euclid(self.span.max(1) as f64);
        let from = self.start_step() as f32;
        t.playing().then_some((at / (TICK * i64::from(super::STEP)) as f64) as f32 + from)
    }
}

/// The engine's project for `what` played by `plan`: the music from its start moved to after the count-in and
/// looped over its length there. Also that length in the engine's ticks.
fn build(p: &Project, what: What, plan: Plan, decoded: &mut Decoded) -> (render::Built, i64) {
    let (from, to) = match what {
        What::Song => plan.region.unwrap_or((plan.from.min(p.song_steps().saturating_sub(1)), p.song_steps())),
        What::Pattern(i) => (0, p.patterns[i.min(p.patterns.len() - 1)].ticks() / super::STEP),
        What::Launched => (0, render::launch_steps(p)),
    };
    let lead = plan.lead;
    // Clips cut where playing starts, then moved so that start falls after the count-in.
    let clips: Vec<_> = render::clips(p, what)
        .into_iter()
        .filter(|c| c.at + c.len > from && c.at < to)
        .map(|c| if c.at < from { c.cut_front(from - c.at) } else { c })
        .map(|c| super::Clip { at: c.at - from + lead, ..c })
        .collect();
    let mut b = render::to_studio(p, &clips, decoded);
    let steps = to.saturating_sub(from).max(1);
    match (plan.click, lead) {
        (true, _) => render::click(&mut b.project, p, 0, lead + steps),
        (false, 1..) => render::click(&mut b.project, p, 0, lead),
        _ => {}
    }
    let span = i64::from(steps * super::STEP) * TICK;
    let start = i64::from(lead * super::STEP) * TICK;
    b.project.looped = Some((start, start + span));
    (b, span)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_beat_plays_live_and_an_edit_keeps_it_playing() {
        let p = Project::default();
        let (mut live, mut voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        live.play();
        let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
        let mut peak = 0.0f32;
        for _ in 0..20 {
            voice.render(&mut l, &mut r);
            peak = l.iter().fold(peak, |m, s| m.max(s.abs()));
        }
        assert!(live.playing() && peak > 0.01, "the kick is heard live: {peak}");
        let before = live.step().unwrap();
        let mut q = p.clone();
        q.bpm = 130.0;
        assert!(live.sync(&q, What::Pattern(0)) && !live.sync(&q, What::Pattern(0)));
        voice.render(&mut l, &mut r);
        assert!(live.step().unwrap() >= before, "the playhead goes on from where it was");
        live.stop();
        voice.render(&mut l, &mut r);
        assert!(!live.playing());
    }

    #[test]
    fn a_keyboard_plays_the_aimed_channel_and_is_heard_for_recording() {
        let p = Project::default();
        let (live, mut voice) = Live::start(&p, What::Pattern(0), 48_000.0);
        let sink = live.sink();
        sink([0x90, 60, 100]);
        assert!(live.heard().is_empty(), "nothing aimed, nothing played");
        let c = p.channels.len() - 1;
        live.aim(c);
        live.play();
        let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
        voice.render(&mut l, &mut r);
        sink([0x90, 64, 127]);
        sink([0x80, 64, 0]);
        sink([0xB0, 1, 9]);
        let heard = live.heard();
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!((heard[0].0, heard[0].1), (64, 127));
        assert!(heard[0].2.is_some(), "played while the loop runs");
        assert_eq!(live.moved().last(), Some(&[0xB0, 1, 9]), "a knob turned reaches MIDI learn");
    }
}
