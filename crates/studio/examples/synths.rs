//! How much of one core each synth takes with sixteen notes held, those whose name has the first argument in it:
//! `cargo run --release -p djsugar-studio --example synths -- FM`.

use std::time::Instant;

use djsugar_studio::instrument::deep::at;
use djsugar_studio::instrument::fm;
use djsugar_studio::instrument::{InstrumentSpec, Kind};
use djsugar_studio::{Bank, instrument::VOICES};

fn osc(o: usize, k: usize) -> usize {
    at::OSC + o * at::PER_OSC + k
}

fn main() {
    let rate = 48_000.0;
    let started = Instant::now();
    InstrumentSpec::new(Kind::Deep { table: None }).build(&Bank::default(), rate);
    println!("wavetables made in {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);

    let deep = Kind::Deep { table: None };
    let stack: Vec<(usize, f32)> = (0..3)
        .flat_map(|o| [(osc(o, at::TABLE), 1.0), (osc(o, at::UNISON), 7.0), (osc(o, at::LEVEL), 0.5)])
        .chain([(at::FILTER, 2.0), (at::FILTER + at::PER_FILTER, 9.0), (at::SERIES, 1.0)])
        .chain([(at::ROW, 4.0), (at::ROW + 2, 5.0), (at::ROW + 3, 0.5)])
        .collect();
    let fm = vec![(at::FM + 1, 2.0), (at::FM + 6, 2.0), (at::FM + 11, 1.0), (at::FM + 15, 0.5)];
    // Six operators one into the next, sounding and three copies wide; the same with a push all the way round.
    let chain = |copies: f32, round: f32| {
        let links = (0..5).map(|o| (fm::at::depth(o, o + 1), 0.4));
        links.chain([(fm::at::COPIES, copies), (fm::at::depth(5, 0), round)]).collect::<Vec<_>>()
    };
    let saws = (0..6).flat_map(|o| [(fm::at::op(o, fm::at::OUT), 0.4), (fm::at::op(o, fm::at::WAVE), 2.0)]);
    let ring = vec![(at::FM + 1, 2.0), (at::FM + 4, 2.0)];
    let cases = [
        ("Synth, two saws", Kind::Synth, vec![(2, 12.0)]),
        ("Synth, wavetable", Kind::Synth, vec![(0, 1.0)]),
        ("Synth, FM", Kind::Synth, vec![(0, 2.0)]),
        ("Deep, one saw", deep.clone(), Vec::new()),
        ("Deep, 3 x 7 copies, 2 filters, LFO", deep.clone(), stack),
        ("Deep, 4 operator FM", deep.clone(), fm),
        ("Deep, FM in a ring", deep, ring),
        ("Six operators, two in use", Kind::Fm, Vec::new()),
        ("Six operators in a chain", Kind::Fm, chain(1.0, 0.0)),
        ("Six operators in a chain, 9 copies", Kind::Fm, chain(9.0, 0.0)),
        ("Six operators in a ring", Kind::Fm, chain(1.0, 0.3)),
        ("Six operators, saws, ladder", Kind::Fm, saws.chain([(fm::at::FILTER, 9.0)]).collect()),
        ("Trio", Kind::Trio, Vec::new()),
        ("Trio, 3 x 4 copies", Kind::Trio, vec![(18, 4.0)]),
        ("Bass", Kind::Bass, vec![(2, 0.5), (4, 0.5)]),
        ("Struck, steel strings", Kind::Struck, vec![(0, 1.0), (6, 5.0)]),
        (
            "Struck, buzzing, endless, amplified",
            Kind::Struck,
            vec![(0, 1.0), (6, 5.0), (17, 1.0), (20, 0.5), (21, 1.0), (22, 0.5)],
        ),
        ("Struck, vibraphone", Kind::Struck, vec![(0, 6.0)]),
        ("Organ, three drawbars", Kind::Organ, Vec::new()),
        ("Electric piano, tines", Kind::Epiano, vec![(5, 1.0)]),
        ("Piano, sixteen keys from the bass up", Kind::Piano, vec![(3, 1.0)]),
        ("Electric piano, reeds, tremolo, chorus", Kind::Epiano, vec![(0, 1.0), (5, 1.0), (9, 0.5), (12, 0.5)]),
        ("Grains, eight deep", Kind::Grains { sample: Some(1) }, vec![(5, 1.0)]),
        ("Additive, a saw", Kind::Partials { image: None }, Vec::new()),
        (
            "Additive, all of it, three copies",
            Kind::Partials { image: None },
            (7..19).map(|k| (k, 0.5)).chain([(40, 3.0)]).collect(),
        ),
        (
            "Drum, a snare with metal, four ringing",
            Kind::Drum,
            vec![(10, 0.8), (15, 0.5), (21, 1.0), (5, 1.0), (11, 1.0)],
        ),
        (
            "Boom, folded, wide, with air",
            Kind::Boom,
            vec![(13, 1.0), (16, 0.5), (17, 0.5), (24, 0.5), (27, 3.0), (28, 0.5), (30, 3.0), (32, 1.0)],
        ),
        (
            "Organ, all out, chorus, fast speaker",
            Kind::Organ,
            (3..9).map(|b| (b, 8.0)).chain([(16, 6.0), (18, 3.0)]).collect(),
        ),
    ];
    let only = std::env::args().nth(1).unwrap_or_default();
    for (name, kind, knobs) in cases.into_iter().filter(|c| c.0.contains(&only)) {
        let mut bank = Bank::default();
        bank.insert(1, djsugar_studio::Sample::mono(rate, (0..96_000).map(|i| (i as f32 * 0.03).sin()).collect()));
        let mut inst = InstrumentSpec::new(kind).build(&bank, rate);
        for (i, v) in knobs {
            inst.set(i, v);
        }
        for k in 0..VOICES as u8 {
            inst.note_on(36 + k * 3, 0.8);
        }
        let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
        // The best of many short looks: the machine may be busy with other work.
        let blocks = rate as usize / 4 / 64;
        let mut best = f64::MAX;
        for _ in 0..40 {
            let t = Instant::now();
            for _ in 0..blocks {
                (l, r) = ([0.0; 64], [0.0; 64]);
                inst.render(&mut l, &mut r);
            }
            best = best.min(t.elapsed().as_secs_f64() * 4.0);
        }
        let sound = l.iter().chain(&r).fold(0.0f32, |m, v| m.max(v.abs()));
        println!("{name:36} {:6.2}% of a core (peak {sound:.2})", best * 100.0);
    }
}
