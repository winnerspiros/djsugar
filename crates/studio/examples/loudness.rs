//! How loud each preset is at the key it is auditioned on, and what its volume would be to match the rest:
//! `cargo run --release -p djsugar-studio --example loudness`.

use djsugar_studio::instrument::presets::{Family, PRESETS};
use djsugar_studio::{Bank, loudness};

fn main() {
    let rate = 48_000.0;
    for p in &PRESETS {
        let mut inst = p.spec().build(&Bank::default(), rate);
        let slow = matches!(p.family, Family::Pad | Family::Strings | Family::Fx);
        let (held, all) = if slow { (rate as usize * 3, rate as usize * 4) } else { (24_000, 48_000) };
        let (mut l, mut r) = (vec![0.0; all], vec![0.0; all]);
        inst.note_on(p.audition_key(), 0.8);
        for (i, (l, r)) in l.chunks_mut(64).zip(r.chunks_mut(64)).enumerate() {
            if i == held / 64 {
                inst.note_off(p.audition_key());
            }
            inst.render(l, r);
        }
        let peak = l.iter().chain(&r).fold(0.0f32, |m, v| m.max(v.abs()));
        let m = loudness::measure(&l, &r, rate);
        println!("{}\t{:?}\t{:.1}\t{:.2}\t{:?}", p.name, p.family, m.integrated, peak, p.volume);
    }
}
