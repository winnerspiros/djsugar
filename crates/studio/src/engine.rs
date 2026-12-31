//! The audio-thread [`Engine`] and the [`Studio`] handle the app keeps. Commands travel through a bounded queue;
//! a new graph is built on the caller's thread and swapped in whole, and the old one comes back to be freed there.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};

use crate::Setup;
use crate::graph::Graph;
use crate::loudness::Meter;
use crate::meters::Meters;
use crate::mixer::SUB;
use crate::param::ParamId;
use crate::project::Project;
use crate::sample::Bank;
use crate::tempo::Tick;

/// What the app asks of the engine.
#[derive(Debug)]
pub enum Command {
    Play,
    Stop,
    Locate(Tick),
    /// Repeat the project's loop span.
    Looping(bool),
    Param(ParamId, f32),
    /// A live note on a track (velocity 0 lets it go), heard at the next step.
    Note {
        track: u16,
        key: u8,
        velocity: f32,
    },
    /// How a sounding note is played now (MPE): `bend` in semitones, `pressure` and `slide` 0 to 1.
    Expression {
        track: u16,
        key: u8,
        bend: f32,
        pressure: f32,
        slide: f32,
    },
    /// Every note let go.
    Panic,
    Graph(Box<Graph>),
}

/// What the engine reports, read from any thread.
#[derive(Debug)]
pub struct Telemetry {
    playing: AtomicBool,
    sample: AtomicU64,
    tick: AtomicU64,
    pub meters: Meters,
}

impl Telemetry {
    fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            sample: AtomicU64::new(0),
            tick: AtomicU64::new(0),
            meters: Meters::default(),
        }
    }

    pub fn playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    pub fn sample(&self) -> u64 {
        self.sample.load(Ordering::Relaxed)
    }

    pub fn tick(&self) -> f64 {
        f64::from_bits(self.tick.load(Ordering::Relaxed))
    }

    /// The strip's loudest sample since the last read (1 is full scale).
    pub fn take_peak(&self, strip: u16) -> f32 {
        let [l, r] = self.meters.take(strip).peak;
        l.max(r)
    }
}

/// The audio thread's half.
#[derive(Debug)]
pub struct Engine {
    graph: Box<Graph>,
    commands: Receiver<Command>,
    trash: SyncSender<Box<Graph>>,
    telemetry: Arc<Telemetry>,
    pos: u64,
    playing: bool,
    looping: bool,
    /// The master's loudness; none when rendering to a file.
    loudness: Option<Meter>,
    left: Vec<f32>,
    right: Vec<f32>,
}

/// The app's half.
#[derive(Debug)]
pub struct Studio {
    commands: SyncSender<Command>,
    trash: Receiver<Box<Graph>>,
    telemetry: Arc<Telemetry>,
    setup: Setup,
}

/// Live notes sent from any thread, with the playhead they were played at.
#[derive(Clone, Debug)]
pub struct Notes {
    commands: SyncSender<Command>,
    telemetry: Arc<Telemetry>,
}

impl Notes {
    /// A note on `track` (velocity 0 lets it go); false when the queue is full.
    pub fn note(&self, track: u16, key: u8, velocity: f32) -> bool {
        self.commands.try_send(Command::Note { track, key, velocity }).is_ok()
    }

    /// A sounding note bent, pressed or slid; false when the queue is full.
    pub fn expression(&self, track: u16, key: u8, bend: f32, pressure: f32, slide: f32) -> bool {
        self.commands.try_send(Command::Expression { track, key, bend, pressure, slide }).is_ok()
    }

    pub fn telemetry(&self) -> &Arc<Telemetry> {
        &self.telemetry
    }
}

/// A studio playing `project`: the handle, and the engine to give the audio callback.
pub fn connect(project: &Project, bank: &Bank, setup: Setup) -> (Studio, Engine) {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let setup = Setup { plugins: Arc::default(), ..setup };
    let (tx, rx) = sync_channel(1024);
    let (trash_tx, trash_rx) = sync_channel(16);
    let telemetry = Arc::new(Telemetry::new());
    let engine = Engine {
        graph: Box::new(Graph::build(project, bank, &setup)),
        commands: rx,
        trash: trash_tx,
        telemetry: telemetry.clone(),
        pos: 0,
        playing: false,
        looping: false,
        loudness: (!setup.offline).then(|| Meter::new(setup.sample_rate)),
        left: vec![0.0; SUB],
        right: vec![0.0; SUB],
    };
    (Studio { commands: tx, trash: trash_rx, telemetry, setup }, engine)
}

impl Studio {
    /// Queues a command; false when the queue is full (the engine has stopped taking them).
    pub fn send(&self, c: Command) -> bool {
        self.collect();
        !matches!(self.commands.try_send(c), Err(TrySendError::Full(_) | TrySendError::Disconnected(_)))
    }

    /// Frees graphs the engine has let go of and looks after the plugins. Called by every send; call it now and
    /// then when idle.
    pub fn collect(&self) {
        while self.trash.try_recv().is_ok() {}
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        self.setup.plugins.tend();
    }

    /// Rebuilds the graph for an edited project (here, not on the audio thread) and swaps it in.
    pub fn load(&self, project: &Project, bank: &Bank) -> bool {
        self.send(Command::Graph(Box::new(Graph::build(project, bank, &self.setup))))
    }

    pub fn play(&self) -> bool {
        self.send(Command::Play)
    }

    pub fn stop(&self) -> bool {
        self.send(Command::Stop)
    }

    pub fn locate(&self, tick: Tick) -> bool {
        self.send(Command::Locate(tick))
    }

    pub fn set_param(&self, id: ParamId, value: f32) -> bool {
        self.send(Command::Param(id, value))
    }

    pub fn note(&self, track: u16, key: u8, velocity: f32) -> bool {
        self.send(Command::Note { track, key, velocity })
    }

    pub fn telemetry(&self) -> &Arc<Telemetry> {
        &self.telemetry
    }

    /// A sender of live notes for another thread, such as a MIDI device's.
    pub fn notes(&self) -> Notes {
        Notes { commands: self.commands.clone(), telemetry: self.telemetry.clone() }
    }

    /// The plugins this studio runs: their windows, knobs, sounds and health.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn plugins(&self) -> &crate::plugin::Plugins {
        &self.setup.plugins
    }

    pub fn setup(&self) -> &Setup {
        &self.setup
    }
}

impl Engine {
    fn command(&mut self, c: Command) {
        match c {
            Command::Play => self.playing = true,
            Command::Stop => {
                self.playing = false;
                self.graph.all_off();
            }
            Command::Locate(t) => {
                self.pos = self.graph.tempo.sample_at(t.max(0) as f64).round() as u64;
                self.graph.seek(self.pos);
            }
            Command::Looping(on) => self.looping = on,
            Command::Param(id, v) => self.graph.set_param(id, v),
            Command::Note { track, key, velocity } => self.graph.note(track, key, velocity),
            Command::Expression { track, key, bend, pressure, slide } => {
                self.graph.expression(track, key, bend, pressure, slide)
            }
            Command::Panic => self.graph.all_off(),
            Command::Graph(mut g) => {
                // At the same beat: a new tempo moves where that beat falls.
                let tick = self.graph.tempo.tick_at(self.pos as f64);
                self.pos = g.tempo.sample_at(tick).round().max(0.0) as u64;
                g.seek(self.pos);
                g.adopt(&mut self.graph);
                std::mem::swap(&mut self.graph, &mut g);
                // A full return queue means the app stopped collecting; keeping the graph beats freeing it here.
                if let Err(TrySendError::Full(g) | TrySendError::Disconnected(g)) = self.trash.try_send(g) {
                    std::mem::forget(g);
                }
            }
        }
    }

    /// Fills `out` (interleaved, `channels` per frame; the first two get the mix). Allocates nothing.
    pub fn process(&mut self, out: &mut [f32], channels: usize) {
        let ch = channels.max(1);
        let mut done = 0;
        let frames = out.len() / ch;
        while done < frames {
            let n = self.step(frames - done);
            for i in 0..n {
                let f = &mut out[(done + i) * ch..(done + i + 1) * ch];
                f[0] = self.left[i];
                if ch > 1 {
                    f[1] = self.right[i];
                }
                f.iter_mut().skip(2).for_each(|v| *v = 0.0);
            }
            done += n;
        }
        self.graph.report(&self.telemetry.meters);
    }

    /// Fills two channel buffers of the same length.
    pub fn process_planar(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut done = 0;
        while done < left.len() {
            let n = self.step(left.len() - done);
            left[done..done + n].copy_from_slice(&self.left[..n]);
            right[done..done + n].copy_from_slice(&self.right[..n]);
            done += n;
        }
        self.graph.report(&self.telemetry.meters);
    }

    /// Runs one step of at most `want` frames into the scratch buffers and returns its length.
    fn step(&mut self, want: usize) -> usize {
        while let Ok(c) = self.commands.try_recv() {
            self.command(c);
        }
        let mut n = want.min(SUB);
        let span = if self.looping { self.graph.looped } else { None };
        if let Some((a, b)) = span.filter(|_| self.playing)
            && self.pos < b
            && self.pos >= a
        {
            n = n.min((b - self.pos) as usize);
        }
        self.graph.run(self.pos, self.playing, &mut self.left[..n], &mut self.right[..n]);
        if self.playing {
            self.pos += n as u64;
            if let Some((a, b)) = span
                && self.pos == b
            {
                self.pos = a;
                self.graph.seek(a);
            }
        }
        let t = &self.telemetry;
        t.playing.store(self.playing, Ordering::Relaxed);
        t.sample.store(self.pos, Ordering::Relaxed);
        t.tick.store(self.graph.tempo.tick_at(self.pos as f64).to_bits(), Ordering::Relaxed);
        if let Some(live) = &mut self.loudness {
            if t.meters.asked_to_reset() {
                live.reset();
            }
            let (left, right) = (&self.left[..n], &self.right[..n]);
            if let Some(now) = live.push(left, right) {
                t.meters.put_loudness(now);
            }
            match t.meters.watched() {
                0 => t.meters.put_scope(left, right),
                id => {
                    if let Some((l, r)) = self.graph.heard(id) {
                        t.meters.put_scope(&l[..n], &r[..n]);
                    }
                }
            }
        }
        n
    }

    /// Where the engine is, in samples.
    pub fn position(&self) -> u64 {
        self.pos
    }

    pub(crate) fn graph_mut(&mut self) -> &mut Graph {
        &mut self.graph
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::{EffectKind, EffectSpec};
    use crate::instrument::{InstrumentSpec, Kind};
    use crate::param::Slot;
    use crate::project::{Clip, ClipBody, Note, Send, TrackSource};
    use crate::rt_guard::assert_no_alloc;
    use crate::{PPQ, Sample};

    /// A track whose instrument is a sampler of one full-scale sample, so every note start shows as a step.
    fn clicks(p: &mut Project, bank: &mut Bank, notes: Vec<Note>) -> u16 {
        bank.insert(1, Sample::mono(48_000.0, vec![1.0; 48]));
        let mut spec = InstrumentSpec::new(Kind::Sampler { sample: 1, slices: Vec::new() });
        spec.params = vec![0.0, 60.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let pat = p.add_pattern("P", PPQ * 4, notes);
        let t = p.add_track("Clicks", TrackSource::Instrument(spec));
        p.track_mut(t).unwrap().clips.push(Clip {
            start: 0,
            len: PPQ * 4,
            body: ClipBody::Pattern { id: pat, offset: 0 },
        });
        t
    }

    fn onsets(x: &[f32]) -> Vec<usize> {
        (0..x.len()).filter(|&i| x[i].abs() > 0.05 && (i == 0 || x[i - 1].abs() <= 0.05)).collect()
    }

    fn render(e: &mut Engine, frames: usize, block: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        assert_no_alloc(|| {
            for c in out.chunks_mut(block * 2) {
                e.process(c, 2);
            }
        });
        out.chunks(2).map(|f| f[0]).collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn notes_start_on_their_exact_sample_whatever_the_buffer() {
        let mut p = Project::new("T");
        let mut bank = Bank::default();
        let notes = (0..4).map(|i| Note::new(i * PPQ + i * 7, PPQ / 4, 60, 1.0)).collect();
        clicks(&mut p, &mut bank, notes);
        let want: Vec<usize> = (0..4).map(|i| p.tempo.sample_at((i * PPQ + i * 7) as f64).round() as usize).collect();
        for block in [37, 64, 256, 1000] {
            let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
            s.play();
            let got = onsets(&render(&mut e, 100_000, block));
            assert_eq!(got, want, "block {block}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_loop_repeats_on_the_sample() {
        let mut p = Project::new("L");
        let mut bank = Bank::default();
        clicks(&mut p, &mut bank, vec![Note::new(0, 100, 60, 1.0)]);
        p.looped = Some((0, PPQ));
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.send(Command::Looping(true));
        s.play();
        assert_eq!(onsets(&render(&mut e, 80_000, 333)), [0, 24_000, 48_000, 72_000]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn tempo_changes_move_later_notes() {
        let mut p = Project::new("Tempo");
        let mut bank = Bank::default();
        let notes = (0..4).map(|i| Note::new(i * PPQ, 100, 60, 1.0)).collect();
        clicks(&mut p, &mut bank, notes);
        p.tempo.set(2 * PPQ, 60.0);
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        assert_eq!(onsets(&render(&mut e, 160_000, 512)), [0, 24_000, 48_000, 96_000]);
    }

    #[test]
    fn faders_sends_and_buses_mix_as_set() {
        let mut p = Project::new("Mix");
        let mut bank = Bank::default();
        bank.insert(9, Sample::mono(48_000.0, vec![0.5; 48_000]));
        let bus = p.add_bus("Bus");
        let t = p.add_track("Audio", TrackSource::Audio);
        let tr = p.track_mut(t).unwrap();
        tr.clips.push(Clip { start: 0, len: PPQ * 2, body: ClipBody::Audio { sample: 9, offset: 0, gain_db: 0.0 } });
        tr.strip.gain_db = -6.0206;
        tr.strip.sends.push(Send { bus, level_db: 0.0, pre_fader: true });
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        let out = render(&mut e, 4096, 512);
        // Post-fader 0.25 straight to the master, plus 0.5 through the bus at unity.
        assert!((out[2000] - 0.75).abs() < 1e-3, "{}", out[2000]);
        s.set_param(ParamId::new(bus, Slot::Strip, 2), 1.0);
        let out = render(&mut e, 4096, 512);
        assert!((out[2000] - 0.25).abs() < 1e-3, "{}", out[2000]);
    }

    #[test]
    fn automation_moves_the_fader_while_playing() {
        let mut p = Project::new("Auto");
        let mut bank = Bank::default();
        bank.insert(9, Sample::mono(48_000.0, vec![1.0; 96_000]));
        let t = p.add_track("A", TrackSource::Audio);
        let tr = p.track_mut(t).unwrap();
        tr.clips.push(Clip { start: 0, len: PPQ * 4, body: ClipBody::Audio { sample: 9, offset: 0, gain_db: 0.0 } });
        let mut lane = crate::automation::Lane::new(ParamId::new(t, Slot::Strip, 0));
        lane.put(0, -60.0);
        lane.put(PPQ * 2, 0.0);
        tr.strip.automation.push(lane);
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        let out = render(&mut e, 60_000, 480);
        assert!(out[100] < 0.01);
        assert!((out[50_000] - 1.0).abs() < 1e-3);
        assert!(out[30_000] > out[20_000]);
    }

    #[test]
    fn swapping_graphs_and_live_notes_allocate_nothing() {
        let mut p = Project::new("Swap");
        let mut bank = Bank::default();
        let t = clicks(&mut p, &mut bank, vec![Note::new(0, 100, 60, 1.0)]);
        p.track_mut(t).unwrap().strip.inserts.push(EffectSpec::new(EffectKind::Reverb));
        let (s, mut e) = connect(&p, &bank, Setup::new(48_000.0));
        s.play();
        render(&mut e, 4096, 256);
        s.load(&p, &bank);
        s.note(t, 64, 1.0);
        render(&mut e, 4096, 256);
        assert!(e.telemetry.playing());
        s.collect();
    }
}
