//! A program as curve lanes: a header, [`CONTROLS`] controls sampled every sixteenth of a bar and its layers'
//! events. Kept beside each choice so programs can be logged, replayed and later drawn by a learned curve model
//! in place of the hand-made curves.

use super::Plan;
use super::compose::{self, Move};

/// Controls per step: the base mix (fader, EQ, filter, echo, stems, tempo, roll, loop) then the layers' use of
/// each space per deck, effects per deck, busyness, playhead moves, pads, scratches and the station.
pub const CONTROLS: usize = 40;
/// Steps a bar.
pub const STEPS: usize = 16;
/// The longest window kept, in bars.
const MOST_BARS: f64 = 64.0;

pub const NAMES: [&str; CONTROLS] = [
    "fade",
    "eq_a_lo",
    "eq_a_mid",
    "eq_a_hi",
    "eq_b_lo",
    "eq_b_mid",
    "eq_b_hi",
    "filter",
    "echo",
    "stem_a_drums",
    "stem_a_bass",
    "stem_a_rest",
    "stem_a_vox",
    "stem_b_drums",
    "stem_b_bass",
    "stem_b_rest",
    "stem_b_vox",
    "rate_a",
    "rate_b",
    "roll",
    "looping",
    "a_tail",
    "a_spectrum",
    "a_time",
    "a_sampler",
    "a_controls",
    "b_tail",
    "b_spectrum",
    "b_time",
    "b_sampler",
    "b_controls",
    "fx_a",
    "fx_b",
    "busy",
    "playhead_a",
    "playhead_b",
    "pad",
    "scratch_a",
    "scratch_b",
    "station",
];

/// What the program is played over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Header {
    pub id: u32,
    pub kind: &'static str,
    pub bars: f64,
    pub out_at: f64,
    pub in_at: f64,
    pub meter: [f64; 2],
    pub shift: i8,
}

/// A layer's move as an event: its deck, start and length in steps, and its name.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub side: u8,
    pub step: usize,
    pub len: usize,
    pub what: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lanes {
    pub header: Header,
    /// One row a step.
    pub rows: Vec<[f32; CONTROLS]>,
    pub events: Vec<Event>,
}

/// The plan's program as lanes; planning-time only, never on the audio thread.
pub fn of(p: &Plan) -> Lanes {
    let bars = p.bars.clamp(0.0, MOST_BARS);
    let n = (bars * STEPS as f64).ceil() as usize;
    let spans = compose::uses(p);
    let mut rows = Vec::with_capacity(n);
    for i in 0..n {
        let bar = i as f64 / STEPS as f64;
        let m = super::moves(p, bar);
        let mut r = [0.0f32; CONTROLS];
        r[0] = m.fade;
        for d in 0..2 {
            r[1 + d * 3..4 + d * 3].copy_from_slice(&m.eq[d]);
            r[9 + d * 4..13 + d * 4].copy_from_slice(&m.stems[d]);
        }
        r[7] = m.filter;
        r[8] = m.echo;
        r[17] = m.rate[0] as f32;
        r[18] = m.rate[1] as f32;
        r[19] = m.roll as f32;
        r[20] = f32::from(u8::from(m.looping));
        let beat = bar * 4.0;
        for u in spans.iter().filter(|u| u.from <= beat && beat < u.to) {
            let side = usize::from(u.side.min(1));
            r[21 + side * 5 + usize::from(u.space.min(4))] += 1.0;
            r[31 + side] += f32::from(u8::from(u.fx));
            r[33] += 1.0;
            r[34 + side] += f32::from(u8::from(u.playhead));
            r[36] += f32::from(u8::from(u.pad));
            r[37 + side] += f32::from(u8::from(u.scratch));
            r[39] += f32::from(u8::from(u.station));
        }
        rows.push(r);
    }
    let step = |beats: f64| (beats / 4.0 * STEPS as f64).round().max(0.0) as usize;
    let events = p
        .layers
        .iter()
        .flatten()
        .map(|l| {
            let (from, to) = l.span();
            let what = match l.mv {
                Move::Fx(_) => "fx",
                Move::Pattern(_) => "pattern",
                Move::Act(..) => "act",
            };
            Event { side: l.side, step: step(from), len: step(to - from).max(1), what: what.to_owned() }
        })
        .collect();
    let header = Header {
        id: p.id,
        kind: p.kind.name(),
        bars: p.bars,
        out_at: p.out_at,
        in_at: p.in_at,
        meter: p.meter,
        shift: p.shift,
    };
    Lanes { header, rows, events }
}

impl Lanes {
    /// One line: the header, the events, then each control's lane as two hex digits a step over -1..1 (rates
    /// over -0.1..0.1, counts over 0..4).
    pub fn line(&self) -> String {
        let h = &self.header;
        let mut out = format!(
            "{}\t{}\t{}\t{:.2}\t{:.2}\t{}/{}\t{}\t",
            h.id, h.kind, h.bars, h.out_at, h.in_at, h.meter[0], h.meter[1], h.shift
        );
        let ev: Vec<String> =
            self.events.iter().map(|e| format!("{}{}@{}+{}", e.what, e.side, e.step, e.len)).collect();
        out.push_str(&ev.join(","));
        for (c, name) in NAMES.iter().enumerate() {
            out.push('\t');
            out.push_str(name);
            out.push('=');
            let (lo, hi) = match c {
                17 | 18 => (-0.1, 0.1),
                21.. => (0.0, 4.0),
                _ => (-1.0, 1.0),
            };
            for r in &self.rows {
                let q = (((r[c] - lo) / (hi - lo)).clamp(0.0, 1.0) * 255.0).round() as u8;
                out.push_str(&format!("{q:02x}"));
            }
        }
        out
    }
}

/// Files of kept lanes grow to this, then start again.
const KEEP_BYTES: u64 = 4 << 20;

/// Keeps the chosen program's lanes on disk, one line each.
pub fn keep(p: &Plan) {
    use std::io::Write;
    let Some(dir) = crate::store::dir() else { return };
    let file = dir.join("flow_lanes.tsv");
    let full = std::fs::metadata(&file).is_ok_and(|m| m.len() > KEEP_BYTES);
    let _ = std::fs::create_dir_all(&dir);
    let opened = std::fs::OpenOptions::new().create(true).append(!full).write(true).truncate(full).open(&file);
    if let Ok(mut f) = opened {
        let _ = writeln!(f, "{}", of(p).line());
    }
}
