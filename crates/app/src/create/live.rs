//! Create heard live: the project built for the studio engine, which plays in the main mix beside the decks.
//! An edit rebuilds the graph on this thread and swaps it in at the same place, so the beat plays on.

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
    built: Option<(Project, What)>,
    tracks: Vec<Option<u16>>,
    strips: Vec<u16>,
    decoded: Decoded,
    /// The loop's length in the engine's ticks.
    span: i64,
}

impl Live {
    /// A studio for `p` at `rate`, and the voice to hand the main mix.
    pub fn start(p: &Project, what: What, rate: f32) -> (Live, Box<dyn djsugar_engine::Voice>) {
        let mut decoded = Decoded::new();
        let (b, span) = build(p, what, &mut decoded);
        let (studio, engine) = studio::connect(&b.project, &b.bank, studio::Setup::new(rate));
        studio.send(Command::Looping(true));
        let live = Live { studio, built: Some((p.clone(), what)), tracks: b.tracks, strips: b.strips, decoded, span };
        (live, Box::new(Played(engine)))
    }

    /// Rebuilds the graph when the project or what is played changed since; true when it did.
    pub fn sync(&mut self, p: &Project, what: What) -> bool {
        self.studio.collect();
        if self.built.as_ref().is_some_and(|(b, w)| b == p && *w == what) {
            return false;
        }
        let (b, span) = build(p, what, &mut self.decoded);
        self.studio.load(&b.project, &b.bank);
        (self.tracks, self.strips, self.span) = (b.tracks, b.strips, span);
        self.built = Some((p.clone(), what));
        true
    }

    pub fn play(&self) {
        self.studio.locate(0);
        self.studio.play();
    }

    pub fn stop(&self) {
        self.studio.stop();
        self.studio.send(Command::Panic);
    }

    pub fn playing(&self) -> bool {
        self.studio.telemetry().playing()
    }

    /// The playhead in steps of the loop, while playing.
    pub fn step(&self) -> Option<f32> {
        let t = self.studio.telemetry();
        let at = t.tick().rem_euclid(self.span.max(1) as f64);
        t.playing().then_some((at / (TICK * i64::from(super::STEP)) as f64) as f32)
    }
}

/// The engine's project for `what`, looped over its length, and that length in its ticks.
fn build(p: &Project, what: What, decoded: &mut Decoded) -> (render::Built, i64) {
    let clips = render::clips(p, what);
    let mut b = render::to_studio(p, &clips, decoded);
    let steps = match what {
        What::Song => p.song_steps(),
        What::Pattern(i) => p.patterns[i.min(p.patterns.len() - 1)].ticks() / super::STEP,
    };
    let span = i64::from(steps * super::STEP) * TICK;
    b.project.looped = Some((0, span));
    (b, span)
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_engine::Voice;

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
}
