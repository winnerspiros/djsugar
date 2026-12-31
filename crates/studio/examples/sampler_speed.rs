//! How much of one core the samplers take, in thousandths of real time a voice, and how long finding hits takes.
//! `cargo run --release -p djsugar-studio --example sampler_speed`

use std::time::Instant;

use djsugar_studio::instrument::sampler::knob;
use djsugar_studio::instrument::{InstrumentSpec, Kind, Region};
use djsugar_studio::onsets::Onsets;
use djsugar_studio::{Bank, Sample};

const RATE: f32 = 48_000.0;
const SECONDS: usize = 10;

fn time(name: &str, kind: Kind, knobs: &[(usize, f32)], step: u8, voices: u8) {
    let mut bank = Bank::default();
    let tone = |i: usize| (i as f32 * 0.03).sin() * 0.4 + (i as f32 * 0.31).sin() * 0.2;
    bank.insert(1, Sample::mono(RATE, (0..RATE as usize * 60).map(tone).collect()));
    let mut inst = InstrumentSpec::new(kind).build(&bank, RATE);
    knobs.iter().for_each(|&(k, v)| inst.set(k, v));
    let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
    let best = (0..5)
        .map(|_| {
            inst.all_off();
            for _ in 0..RATE as usize / 64 {
                inst.render(&mut l, &mut r);
            }
            (0..voices).for_each(|v| inst.note_on(60 + (v % 6) * step, 0.8));
            let t = Instant::now();
            for _ in 0..SECONDS * RATE as usize / 64 {
                l.fill(0.0);
                r.fill(0.0);
                inst.render(&mut l, &mut r);
                std::hint::black_box((&l, &r));
            }
            t.elapsed().as_secs_f64()
        })
        .fold(f64::INFINITY, f64::min);
    println!("{name:32} {:.3} thousandths a voice", best / SECONDS as f64 / f64::from(voices) * 1000.0);
}

fn main() {
    let one = || Kind::Sampler { sample: 1, slices: Vec::new() };
    time("at its own pitch", one(), &[], 0, 16);
    time("up to 5 semitones up", one(), &[], 1, 16);
    time("up to two octaves up", one(), &[], 5, 16);
    time("filter, both envelopes, LFO", one(), &[(knob::FILTER, 1.0), (knob::MOD_CUTOFF, 24.0)], 1, 16);
    time("looped, crossfaded", one(), &[(knob::LOOP, 1.0), (knob::LOOP_END, 0.01), (knob::LOOP_FADE, 50.0)], 1, 16);
    time("stretched", one(), &[(knob::STRETCH, 1.0), (knob::SPEED, 0.9)], 1, 16);
    time("eight layers a key", Kind::Zones { regions: vec![Region::new(1); 8] }, &[], 1, 4);
    let mut s = Sample::mono(RATE, (0..RATE as usize * 180).map(|i| (i as f32 * 0.03).sin() * 0.1).collect());
    for (i, x) in s.left.iter_mut().enumerate() {
        *x *= 1.0 + 5.0 * (-((i % 24_000) as f32) / 3000.0).exp();
    }
    let t = Instant::now();
    let hits = Onsets::find(&s).hits().len();
    println!("{:32} {:.0} ms, {hits} hits", "hits in three minutes", t.elapsed().as_secs_f64() * 1000.0);
    let t = Instant::now();
    std::hint::black_box(s.at_rate(44_100.0));
    println!("{:32} {:.0} ms", "three minutes to 44.1 kHz", t.elapsed().as_secs_f64() * 1000.0);
}
