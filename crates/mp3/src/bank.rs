//! From samples to lines: the 32 bands of the standard's filter, each taken through a transform of a granule's length
//! or, where something starts suddenly, three short ones.

use std::f32::consts::PI;
use std::sync::OnceLock;

use crate::quant::{Cut, LINES};
use crate::tables::WINDOW32;

/// Samples of each band in a granule.
const SLOTS: usize = 18;

/// The transforms with their windows laid over them.
struct Tables {
    /// By band and folded sample.
    bands: [[f32; 32]; 32],
    /// For a whole granule, one before a cut and one after, by line and sample of the last granule and this one.
    long: [[[f32; 2 * SLOTS]; SLOTS]; 3],
    short: [[f32; 12]; 6],
    /// How neighbouring bands' mirrored lines cancel.
    turn: [(f32, f32); 8],
}

fn tables() -> &'static Tables {
    static T: OnceLock<Box<Tables>> = OnceLock::new();
    T.get_or_init(|| {
        let wide = |i: usize| (PI / 36.0 * (i as f32 + 0.5)).sin();
        let steep = |i: usize| (PI / 12.0 * (i as f32 + 0.5)).sin();
        // Beside a cut granule one side is as steep as the short windows are, in the middle of its half.
        let edge = |i: usize| match i {
            0..6 => 0.0,
            6..12 => steep(i - 6),
            _ => 1.0,
        };
        let window = |kind: usize, i: usize| match (kind, i < SLOTS) {
            (1, false) => edge(35 - i),
            (2, true) => edge(i),
            _ => wide(i),
        };
        let line = |n: usize, k: usize, i: usize| {
            (PI / (4 * n) as f32 * (2 * i + 1 + n) as f32 * (2 * k + 1) as f32).cos() * 2.0 / n as f32
        };
        Box::new(Tables {
            bands: std::array::from_fn(|k| {
                std::array::from_fn(|i| (((2 * k + 1) * i) as f32 * PI / 64.0).cos() / 32.0)
            }),
            long: std::array::from_fn(|w| {
                std::array::from_fn(|k| std::array::from_fn(|i| window(w, i) * line(SLOTS, k, i)))
            }),
            short: std::array::from_fn(|k| std::array::from_fn(|i| steep(i) * line(6, k, i))),
            turn: [-0.6f32, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037].map(|c| {
                let n = (1.0 + c * c).sqrt();
                (1.0 / n, c / n)
            }),
        })
    })
}

/// One channel's way through the filter.
#[derive(Debug)]
pub(crate) struct Bank {
    fifo: [f32; 512],
    /// The last granule's bands, which the transform overlaps with this one's.
    last: Box<[[f32; SLOTS]; 32]>,
}

impl Default for Bank {
    fn default() -> Bank {
        Bank { fifo: [0.0; 512], last: Box::new([[0.0; SLOTS]; 32]) }
    }
}

fn dot<const N: usize>(a: &[f32; N], b: &[f32; N]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

impl Bank {
    /// The 32 bands' next samples for 32 of the sound's.
    fn split(&mut self, t: &Tables, x: &[f32]) -> [f32; 32] {
        self.fifo.copy_within(0..480, 32);
        self.fifo[..32].iter_mut().zip(x.iter().rev()).for_each(|(f, x)| *f = *x);
        let y: [f32; 64] = std::array::from_fn(|i| (0..8).map(|j| WINDOW32[i + 64 * j] * self.fifo[i + 64 * j]).sum());
        // The cosines are even about 16 and odd about 48, so 64 sums fold into 32.
        let folded: [f32; 32] = std::array::from_fn(|i| match i {
            0 => y[16],
            1..=16 => y[16 + i] + y[16 - i],
            _ => y[16 + i] - y[80 - i],
        });
        std::array::from_fn(|k| dot(&t.bands[k], &folded))
    }

    /// The lines of the next granule of sound, `x`, cut as `cut`, in the order they are told but for the short ones,
    /// which stand by band of the filter, window and line: see [`shuffle`].
    pub(crate) fn lines(&mut self, x: &[f32], cut: Cut) -> [f32; LINES] {
        let t = tables();
        let mut now = Box::new([[0.0f32; SLOTS]; 32]);
        for (slot, x) in x.as_chunks::<32>().0.iter().enumerate() {
            for (band, v) in self.split(t, x).into_iter().enumerate() {
                // Every other band comes out upside down.
                now[band][slot] = if band % 2 == 1 && slot % 2 == 1 { -v } else { v };
            }
        }
        let mut out = [0.0f32; LINES];
        for ((out, last), now) in out.as_chunks_mut::<SLOTS>().0.iter_mut().zip(self.last.iter()).zip(now.iter()) {
            let mut both = [0.0f32; 2 * SLOTS];
            both[..SLOTS].copy_from_slice(last);
            both[SLOTS..].copy_from_slice(now);
            if cut == Cut::Short {
                for w in 0..3 {
                    let from = 6 + 6 * w;
                    let part: [f32; 12] = std::array::from_fn(|i| both[from + i]);
                    (0..6).for_each(|k| out[6 * w + k] = dot(&t.short[k], &part));
                }
            } else {
                let kind = match cut {
                    Cut::Start => 1,
                    Cut::Stop => 2,
                    _ => 0,
                };
                (0..SLOTS).for_each(|k| out[k] = dot(&t.long[kind][k], &both));
            }
        }
        self.last = now;
        if cut != Cut::Short {
            for edge in (SLOTS..LINES).step_by(SLOTS) {
                for (i, (cs, ca)) in t.turn.iter().enumerate() {
                    let (lo, hi) = (out[edge - 1 - i], out[edge + i]);
                    (out[edge - 1 - i], out[edge + i]) = (lo * cs + hi * ca, hi * cs - lo * ca);
                }
            }
        }
        out
    }
}

/// Short lines in the order they are told: for each of the `bands`, all of its lines in one window after another.
pub(crate) fn shuffle(lines: &[f32; LINES], bands: &[usize; 14]) -> [f32; LINES] {
    let mut out = [0.0; LINES];
    let mut at = 0;
    for b in bands.windows(2) {
        for w in 0..3 {
            for f in b[0]..b[1] {
                out[at] = lines[f / 6 * SLOTS + 6 * w + f % 6];
                at += 1;
            }
        }
    }
    out
}
