//! Whole-engine callback cost and output hash for a few common deck setups. Ignored by default; in release:
//! cargo test --release -p djsugar-engine engine_bench -- --ignored --nocapture

use std::time::Instant;

use super::*;
use crate::loader::prepare;
use crate::synth;

const SR: f64 = 48_000.0;
const BUFFER: usize = 256;

fn track(id: usize, seconds: f64) -> Arc<Track> {
    let mut t = (*synth::sample_library()[id]).clone();
    t.duration = seconds;
    Arc::new(prepare(&t).unwrap())
}

/// Plays `seconds` after `configure`, returning ns per callback and a hash of the output's bits.
fn scenario(configure: impl Fn(&ControlRegistry)) -> (f64, u64) {
    let reg = ControlRegistry::new();
    let (engine, mut input) = Engine::new(&reg, SR);
    crate::kits::coming(SR).wait();
    let mut engine = Box::new(engine);
    for (deck, id) in [(0, 0), (1, 1)] {
        input.send(Command::Load { deck, track: track(id, 30.0) }).ok().unwrap();
    }
    let mut buf = vec![0.0f32; BUFFER * 2];
    for _ in 0..20 {
        engine.process(&mut buf, 2);
    }
    configure(&reg);
    for g in ["[Channel1]", "[Channel2]"] {
        reg.get(g, "play").unwrap().set_bool(true);
    }
    let (mut hash, mut ns) = (0xcbf2_9ce4_8422_2325u64, 0u128);
    let buffers = (20.0 * SR / BUFFER as f64) as usize;
    for _ in 0..buffers {
        let start = Instant::now();
        engine.process(&mut buf, 2);
        ns += start.elapsed().as_nanos();
        for v in &buf {
            hash = (hash ^ v.to_bits() as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    input.collect_garbage();
    (ns as f64 / buffers as f64, hash)
}

/// What a case turns before its decks play.
type Setup<'a> = dyn Fn(&ControlRegistry) + 'a;

#[ignore = "a benchmark: run in release with --ignored --nocapture"]
#[test]
fn engine_bench() {
    let plain = |_: &ControlRegistry| {};
    let pitched = |reg: &ControlRegistry| reg.get("[Channel2]", "rate").unwrap().set(0.3);
    let keylock = |reg: &ControlRegistry| {
        pitched(reg);
        for g in ["[Channel1]", "[Channel2]"] {
            reg.get(g, "keylock").unwrap().set_bool(true);
        }
        reg.get("[Channel1]", "rate").unwrap().set(-0.2);
    };
    // A hand holding one record at 2.5x, between two of the scratch reader's bands.
    let scratched = |reg: &ControlRegistry| {
        reg.get("[Channel1]", "scratch2").unwrap().set(2.5);
        reg.get("[Channel1]", "scratch2_enable").unwrap().set_bool(true);
    };
    let cases: [(&str, &Setup<'_>); 4] =
        [("plain", &plain), ("pitched", &pitched), ("keylock", &keylock), ("scratched", &scratched)];
    for (name, f) in cases {
        let (ns, hash) = scenario(f);
        println!("engine_bench {name}: {ns:.0} ns/callback of {BUFFER} frames, hash {hash:016x}");
    }
}
