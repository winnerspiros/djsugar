//! Outside plugins (CLAP, VST3, Audio Units) as inserts and instruments, each in its own helper process so a crash
//! or a stall costs only that slot: a late block plays dry (or silent, for an instrument).

use std::time::Duration;

use djsugar_plugin_host::{Connection, Helper, Midi, Options, Plugin, Transport as HostTransport, spawn};

use crate::fx::{Block, Effect, PluginFormat, PluginRef, Transport};
use crate::instrument::Instrument;

const MAX_EVENTS: usize = 128;

/// A running plugin.
pub struct Hosted {
    conn: Connection,
    /// Kept so the helper lives as long as the slot; dropped off the audio thread with the graph.
    _helper: Helper,
    rate: f32,
    events: Vec<Midi>,
    out: [Vec<f32>; 2],
    silence: Vec<f32>,
    transport: Transport,
}

impl std::fmt::Debug for Hosted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hosted").field("rate", &self.rate).finish_non_exhaustive()
    }
}

impl Hosted {
    /// Starts `p` in a helper, or None when it can't run (no helper binary, or the plugin failed to load).
    pub fn start(p: &PluginRef, helper: &std::path::Path, rate: f32, max_frames: usize) -> Option<Self> {
        let plugin = match p.format {
            PluginFormat::Clap => Plugin::Clap { file: p.file.clone(), id: p.id.clone() },
            PluginFormat::Vst3 => Plugin::Vst3 { file: p.file.clone(), id: p.id.clone() },
            PluginFormat::AudioUnit => Plugin::Au { id: p.id.clone() },
        };
        let opts = Options {
            helper: helper.to_path_buf(),
            plugin,
            sample_rate: rate as u32,
            max_frames,
            title: None,
            state: p.state.clone(),
            picks: p.knobs.iter().copied().enumerate().collect(),
        };
        let (conn, helper) = spawn(&opts).ok()?;
        Some(Self {
            conn,
            _helper: helper,
            rate,
            events: Vec::with_capacity(MAX_EVENTS),
            out: [vec![0.0; max_frames], vec![0.0; max_frames]],
            silence: vec![0.0; max_frames],
            transport: Transport::default(),
        })
    }

    /// Half the block's own length: a helper that takes longer is late.
    fn deadline(&self, frames: usize) -> Duration {
        Duration::from_secs_f32(frames as f32 / self.rate * 0.5)
    }

    fn host_transport(&self) -> HostTransport {
        HostTransport { bpm: self.transport.bpm, beat: self.transport.beat, playing: self.transport.playing }
    }

    fn queue(&mut self, m: Midi) {
        if self.events.len() < MAX_EVENTS {
            self.events.push(m);
        }
    }
}

impl Effect for Hosted {
    fn set(&mut self, index: usize, value: f32) {
        self.conn.set_param(index, value);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        self.transport = b.transport;
        let (t, deadline) = (self.host_transport(), self.deadline(n));
        let [ol, or] = &mut self.out;
        self.conn.process([&*b.left, &*b.right], [&mut ol[..n], &mut or[..n]], t, deadline);
        b.left.copy_from_slice(&ol[..n]);
        b.right.copy_from_slice(&or[..n]);
    }
}

impl Instrument for Hosted {
    fn note_on(&mut self, key: u8, velocity: f32) {
        self.queue(Midi::note_on(0, 0, key, (velocity * 127.0).round().clamp(1.0, 127.0) as u8));
    }

    fn note_off(&mut self, key: u8) {
        self.queue(Midi::note_off(0, 0, key));
    }

    fn all_off(&mut self) {
        // All notes off on channel 1.
        self.queue(Midi { frame: 0, data: [0xB0, 123, 0] });
    }

    fn set(&mut self, index: usize, value: f32) {
        self.conn.set_param(index, value);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let (t, deadline) = (self.host_transport(), self.deadline(n));
        let [ol, or] = &mut self.out;
        let quiet = &self.silence[..n];
        let out = self.conn.process_events([quiet, quiet], [&mut ol[..n], &mut or[..n]], t, &self.events, deadline);
        self.events.clear();
        if out.is_wet() {
            for i in 0..n {
                left[i] += ol[i];
                right[i] += or[i];
            }
        }
    }
}
