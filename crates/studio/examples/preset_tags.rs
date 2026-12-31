//! Listens to every preset and writes down what it is like, as the table the browser's tags are read from:
//! `cargo run --release -p djsugar-studio --example preset_tags > crates/studio/src/instrument/presets/heard.rs`.

use djsugar_studio::Bank;
use djsugar_studio::instrument::presets::tags::Tag;
use djsugar_studio::instrument::presets::{Family, PRESETS};
use realfft::RealFftPlanner;

const RATE: f32 = 48_000.0;
/// How long a key is held, and how long it is listened to after, in seconds.
const HELD: f32 = 2.0;
const AFTER: f32 = 2.0;
/// Frames to a look at its level, and to a look at its spectrum.
const HOP: usize = 480;
const WINDOW: usize = 8192;

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// The power in each bin of the window at `from`.
fn spectrum(x: &[f32], from: usize) -> Vec<f32> {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
    let shape = |i: usize| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos();
    let mut buf: Vec<f32> = (0..WINDOW).map(|i| x.get(from + i).copied().unwrap_or(0.0) * shape(i)).collect();
    let mut out = fft.make_output_vec();
    fft.process(&mut buf, &mut out).expect("the sizes are the plan's own");
    out.iter().map(|c| c.norm_sqr()).collect()
}

/// The middle of a spectrum by loudness, in octaves over 1 Hz.
fn middle(s: &[f32]) -> f32 {
    let hz = |i: usize| (i as f32 * RATE / WINDOW as f32).max(1.0).log2();
    let all: f32 = s.iter().skip(1).map(|p| p.sqrt()).sum();
    s.iter().enumerate().skip(1).map(|(i, p)| hz(i) * p.sqrt()).sum::<f32>() / all.max(1e-9)
}

fn main() {
    println!(
        "//! What each preset was heard to be like, written by `examples/preset_tags.rs`: run it again when presets"
    );
    println!("//! are added. One that is not here has only the tags it is given by hand.\n");
    println!("use super::tags::Tag::{{self, *}};\n");
    println!("#[rustfmt::skip]\npub(super) const HEARD: &[(&str, &[Tag])] = &[");
    for p in &PRESETS {
        let mut inst = p.spec().build(&Bank::default(), RATE);
        let (held, all) = ((HELD * RATE) as usize, ((HELD + AFTER) * RATE) as usize);
        let (mut l, mut r) = (vec![0.0; all], vec![0.0; all]);
        inst.note_on(p.audition_key(), 0.8);
        for (i, (l, r)) in l.chunks_mut(HOP).zip(r.chunks_mut(HOP)).enumerate() {
            if i == held / HOP {
                inst.note_off(p.audition_key());
            }
            inst.render(l, r);
        }
        let mid: Vec<f32> = l.iter().zip(&r).map(|(a, b)| (a + b) * 0.5).collect();
        let side: Vec<f32> = l.iter().zip(&r).map(|(a, b)| (a - b) * 0.5).collect();
        let level: Vec<f32> = mid.chunks(HOP).zip(side.chunks(HOP)).map(|(m, s)| rms(m).hypot(rms(s))).collect();
        let peak = level.iter().copied().fold(1e-9, f32::max);
        let rise = level.iter().position(|v| *v > peak * 0.5).unwrap_or(0) as f32 * HOP as f32 / RATE;
        let last = level.iter().rposition(|v| *v > peak * 0.05).unwrap_or(0) as f32 * HOP as f32 / RATE;
        // Heard as a whole, then a window at a time while the key is held.
        let looks: Vec<Vec<f32>> =
            (0..held.saturating_sub(WINDOW)).step_by(WINDOW / 2).map(|f| spectrum(&mid, f)).collect();
        let power: Vec<f32> = looks.iter().map(|s| s.iter().sum()).collect();
        let most = power.iter().copied().fold(1e-12, f32::max);
        let mut whole = vec![0.0; WINDOW / 2 + 1];
        looks.iter().for_each(|s| whole.iter_mut().zip(s).for_each(|(a, b)| *a += b));
        let tone = middle(&whole);
        let heard: Vec<f32> =
            looks.iter().zip(&power).filter(|(_, p)| **p > most * 0.02).map(|(s, _)| middle(s)).collect();
        let turns = heard.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / heard.len().max(1) as f32;
        let low: f32 = whole.iter().take((75.0 * WINDOW as f32 / RATE) as usize).sum::<f32>()
            / whole.iter().sum::<f32>().max(1e-9);
        let width = rms(&side) / rms(&mid).max(1e-9);
        // Drums as they are; the rest by how far over the key they reach, so a bass can be bright.
        let over = tone - 6.03 - (f32::from(p.audition_key()) - 36.0) / 12.0;
        let (dark, bright) = match p.family {
            Family::Drum | Family::Kit => (tone < 8.0, tone > 11.2),
            _ => (over < 0.9 && tone < 9.0, over > 1.95 && tone > 8.5),
        };
        let is = [
            (dark, Tag::Dark),
            (bright, Tag::Bright),
            (last < 0.6, Tag::Short),
            (last > HELD + 0.6, Tag::Long),
            (rise > 0.18, Tag::Slow),
            (width > 0.3, Tag::Wide),
            (turns > 0.12 && last > 1.0, Tag::Moving),
            (low > 0.6, Tag::Sub),
        ];
        let tags: Vec<String> = is.iter().filter(|t| t.0).map(|t| format!("{:?}", t.1)).collect();
        println!("    ({:?}, &[{}]),", p.name, tags.join(", "));
        eprintln!(
            "{:24} {:>5.2} oct rise {rise:.2} last {last:.2} low {low:.2} width {width:.2} turns {turns:.2}  {}",
            p.name,
            tone,
            tags.join(" ")
        );
    }
    println!("];");
}
