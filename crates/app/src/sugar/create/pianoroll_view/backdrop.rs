//! A sound drawn behind the notes of the piano roll, from the pattern's start at the song's tempo: the one
//! picked in the browser. To write notes against a recording, a loop or a voice.

use std::sync::Arc;

use sugar_ui::Painter;

use super::super::Create;
use super::super::pianoroll::Roll;
use super::super::playlist_wave::Peaks;
use super::kit;
use crate::create::PPQ;
use crate::sugar::fade;

/// Points wide each drawn column is.
const COLUMN: f32 = 2.0;

impl Create {
    /// The waveform to draw behind the notes: the browser's picked sound, once it is read; none with the
    /// backdrop off or nothing picked.
    pub(in super::super) fn roll_backdrop(&mut self) -> Option<Arc<Peaks>> {
        let path = self.picked.as_ref().filter(|_| self.roll.backdrop).map(|p| p.1.clone())?;
        self.list.waves.collect();
        self.list.waves.get(&path, false).0
    }
}

/// Draws `peaks` across the notes: its first frame at the pattern's start, each column the lowest and highest
/// of the sound under it at `bpm`, faint enough to read the notes over.
pub fn backdrop(p: &mut Painter, roll: &Roll, peaks: &Peaks, bpm: f32) {
    let (g, r) = (roll.grid, roll.grid.r);
    let per_tick = peaks.rate() * 60.0 / (bpm.max(1.0) * PPQ as f32);
    let (mid, half) = (r.y + r.h * 0.5, r.h * 0.46);
    let ink = fade(kit::AUDIO, 0x38);
    let mut x = r.x;
    while x < r.x + r.w {
        let (a, b) = (g.tick_at(x).max(0.0) * per_tick, g.tick_at(x + COLUMN).max(0.0) * per_tick);
        if a as usize >= peaks.frames() {
            break;
        }
        if b > a {
            let [lo, hi] = peaks.span(a as usize, (b as usize).max(a as usize + 1));
            let (top, foot) = (mid - hi.max(0.0) * half, mid - lo.min(0.0) * half);
            p.rect(x, top, COLUMN - 0.5, (foot - top).max(1.0), 0.0, ink);
        }
        x += COLUMN;
    }
}
