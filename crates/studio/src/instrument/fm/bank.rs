//! Sounds of the six-operator keyboards of the eighties, from the files (`.syx`) their owners share: a bank of
//! thirty-two packed sounds, or one sound at full length. What a keyboard kept as rates and levels becomes this
//! synth's times and shares, so a sound read this way is turned like any other.

use super::patch::{FM_PARAMS, OPS, pushing, ratio};
use super::routing::{CLASSIC, ROUTINGS};
use super::{at, bent};

/// A sound of a bank: its name and every knob.
#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    pub name: String,
    pub knobs: Vec<f32>,
}

/// Bytes a sound takes in a bank, and by itself.
const PACKED: usize = 128;
const WHOLE: usize = 155;
/// Where a bank's sounds start after its header, and how many there are.
const HEAD: usize = 6;
const IN_BANK: usize = 32;
/// The biggest file read: many banks one after the other.
const MOST: usize = 1 << 20;

/// The sounds in `data`: every bank and single sound found in it, or the bare 4096 bytes of one bank.
pub fn read(data: &[u8]) -> Vec<Voice> {
    let data = &data[..data.len().min(MOST)];
    let mut out = Vec::new();
    let mut rest = data;
    while let Some(start) = rest.iter().position(|b| *b == 0xF0) {
        rest = &rest[start..];
        let (len, packed) = match rest {
            [_, 0x43, _, 9, 0x20, 0, ..] => (IN_BANK * PACKED, true),
            [_, 0x43, _, 0, 1, 0x1B, ..] => (WHOLE, false),
            _ => {
                rest = &rest[1..];
                continue;
            }
        };
        let Some(body) = rest.get(HEAD..HEAD + len) else { break };
        if packed {
            out.extend(body.as_chunks::<PACKED>().0.iter().map(|v| voice(&unpack(v))));
        } else {
            out.push(voice(body));
        }
        rest = &rest[HEAD + len..];
    }
    if out.is_empty() && data.len() == IN_BANK * PACKED && data.iter().all(|b| *b < 0x80) {
        out.extend(data.as_chunks::<PACKED>().0.iter().map(|v| voice(&unpack(v))));
    }
    out
}

/// A bank's sound at full length, one value a byte.
fn unpack(v: &[u8]) -> [u8; WHOLE] {
    let mut out = [0; WHOLE];
    for (o, to) in v[..OPS * 17].as_chunks::<17>().0.iter().zip(out.as_chunks_mut::<21>().0) {
        to[..11].copy_from_slice(&o[..11]);
        (to[11], to[12]) = (o[11] & 3, o[11] >> 2 & 3);
        (to[13], to[20]) = (o[12] & 7, o[12] >> 3 & 15);
        (to[14], to[15]) = (o[13] & 3, o[13] >> 2 & 7);
        to[16] = o[14];
        (to[17], to[18]) = (o[15] & 1, o[15] >> 1 & 31);
        to[19] = o[16];
    }
    let v = &v[OPS * 17..];
    out[126..134].copy_from_slice(&v[..8]);
    out[134] = v[8] & 31;
    (out[135], out[136]) = (v[9] & 7, v[9] >> 3 & 1);
    out[137..141].copy_from_slice(&v[10..14]);
    (out[141], out[142], out[143]) = (v[14] & 1, v[14] >> 1 & 7, v[14] >> 4 & 7);
    out[144..].copy_from_slice(&v[15..26]);
    out
}

/// Decibels between a level of nought and one.
const SPAN: f32 = 72.0;

/// A keyboard's level of 0 to 99, from 0 to 1 in even steps to the ear: three quarters of a decibel a step, the
/// lowest twenty falling away faster.
fn level(v: u8) -> f32 {
    const LOW: [u8; 20] = [0, 5, 9, 13, 17, 20, 23, 25, 27, 29, 31, 33, 35, 37, 39, 41, 42, 43, 45, 46];
    let steps = LOW.get(usize::from(v)).copied().unwrap_or_else(|| 28 + v.min(99));
    if v == 0 { 0.0 } else { (1.0 - f32::from(127 - steps) * 0.75 / SPAN).max(0.0) }
}

/// The gain of a level.
fn gain(level: f32) -> f32 {
    if level <= 0.0 { 0.0 } else { crate::dsp::db_to_gain((level - 1.0) * SPAN) }
}

/// How much faster a rate of 0 to 99 is than the slowest.
fn speed(rate: u8) -> f32 {
    let q = u32::from(rate.min(99)) * 41 / 64;
    (4 + (q & 3)) as f32 * (1u32 << (q >> 2)) as f32
}

/// The knob for a time of `seconds`.
fn time(seconds: f32) -> f32 {
    (seconds / 10.0).cbrt().clamp(0.0, 1.0)
}

/// Seconds to fall from one level to another at `rate`.
fn fall(from: f32, to: f32, rate: u8) -> f32 {
    (from - to).abs() * SPAN / (0.0633 * speed(rate))
}

/// Seconds to rise from nothing at `rate`.
fn rise(rate: u8) -> f32 {
    156.0 / speed(rate)
}

/// Cycles a second of a moving wave's speed, 0 to 99.
fn lfo_hz(v: u8) -> f32 {
    let s = (165 * u32::from(v.min(99)) / 64).max(1);
    (s * if s < 160 { 11 } else { 11 + (s - 160) / 16 }) as f32 * 0.005_864
}

/// Semitones a level of the pitch's own envelope stands for.
fn bend(v: u8) -> f32 {
    let x = (f32::from(v.min(99)) - 50.0) / 50.0;
    x * x.abs() * 48.0
}

/// A fall in two goes: past `(at, middle)` on its way from 1 to `end`, `at` a share of its time.
fn bow(at: f32, middle: f32, end: f32) -> f32 {
    let want = (1.0 - middle) / (1.0 - end).max(1e-4);
    let (mut low, mut high) = (0.0f32, 1.0f32);
    for _ in 0..16 {
        let half = (low + high) * 0.5;
        if bent(at, half) < want { low = half } else { high = half }
    }
    (low + high) * 0.5
}

/// Sets operator knobs through `set` to the envelope of rates and levels `o`, `top` its highest level.
fn envelope(set: &mut impl FnMut(usize, f32), o: &[u8; 21], [l1, l2, l3, l4]: [f32; 4], top: f32) {
    // It tops out at its first level or its second: what the others stand below it.
    let under = |l: f32| gain((1.0 - (top - l)).min(1.0));
    let (mut attack, mut first) = (rise(o[0]) * (1.0 - l4), fall(l1, l2, o[1]));
    if l2 > l1 {
        // Up in two goes: taken as one, then it falls.
        let share = l1 / l2.max(0.01);
        (attack, first) = (rise(o[0]) * share + rise(o[1]) * (1.0 - share), 0.0);
    }
    let (second, middle) = (fall(l2, l3, o[2]), under(l2));
    let ends = if l3 <= 0.0 { 0.0 } else { under(l3) };
    let slope = if ends < 0.003 && middle > 0.01 && second > 0.0 {
        // Down to its second level, then on into silence at an even pace.
        let gone = second * 20.0 / std::f32::consts::LN_10 / ((l2 - l3) * SPAN).max(1.0);
        set(at::DECAY, time(first));
        set(at::SUSTAIN, middle);
        set(at::FADE, ((gone / 20.0).ln() / 0.005f32.ln()).clamp(0.01, 1.0));
        (-middle.ln() / 6.0).clamp(0.0, 1.0)
    } else {
        set(at::DECAY, time(first + second));
        set(at::SUSTAIN, ends);
        let all = first + second;
        // In one go it falls by even decibels.
        let even = -ends.max(1e-3).ln() / 6.0;
        if first > 0.0 && second > 0.0 && l3 < l2 { bow(first / all, middle, ends) } else { even.clamp(0.0, 1.0) }
    };
    set(at::BEND, slope);
    set(at::ATTACK, time(attack));
    // As steep as theirs when it begins.
    set(at::RELEASE, time(fall(1.0, 0.0, o[3]) * (52.1 * slope.max(0.3) / SPAN).min(1.0)));
}

/// Decibels operator `o` gains at `key`: straight slopes from the key it is scaled at as they are, curved ones as
/// steep as they are two octaves out.
fn scaled(o: &[u8; 21], key: f32) -> f32 {
    let far = key - (f32::from(o[8].min(99)) + 21.0);
    let (depth, curve) = if far < 0.0 { (o[9], o[11]) } else { (o[10], o[12]) };
    let steep = f32::from(depth.min(99)) / 99.0 * if matches!(curve, 0 | 3) { 2.0 } else { 0.25 };
    far.abs() * if curve < 2 { -steep } else { steep }
}

fn voice(v: &[u8]) -> Voice {
    let mut p = FM_PARAMS.map(|d| d.default);
    // The operators are kept from the sixth to the first.
    let (ops, v) = v.split_at(OPS * 21);
    let layout = &ROUTINGS[CLASSIC + usize::from(v[8] & 31)];
    p[..at::OP].fill(0.0);
    let deep = f32::from(v[14].min(99)) / 99.0;
    let (mut loud, mut hurry) = ([0.0f32; OPS], [0.0f32; 2]);
    for (n, o) in ops.as_chunks::<21>().0.iter().enumerate() {
        let me = OPS - 1 - n;
        let mut set = |k: usize, v: f32| p[at::op(me, k)] = v;
        let levels = [4, 5, 6, 7].map(|i| level(o[i]));
        let top = levels[0].max(levels[1]).max(levels[3]);
        envelope(&mut set, o, levels, top);
        if o[16] > 0 && top > 0.0 {
            loud[me] = (gain(level(o[16]) - (1.0 - top)) * crate::dsp::db_to_gain(scaled(o, 60.0))).min(1.5);
        }
        set(at::OUT, if layout.heard.contains(&me) { loud[me].min(1.0).sqrt() } else { 0.0 });
        set(at::KEY, ((scaled(o, 84.0) - scaled(o, 36.0)) / 48.0).clamp(-1.0, 1.0));
        if loud[me] > 0.0 {
            hurry = [hurry[0] + f32::from(o[13].min(7)) / 8.0, hurry[1] + 1.0];
        }
        // As far down as theirs for a key struck half as hard.
        let touch = crate::dsp::db_to_gain(-18.0 * f32::from(o[15].min(7)) / 7.0);
        set(at::VELOCITY, (2.0 * (1.0 - touch)).min(1.0));
        set(at::SWAY, deep * [0.0, 0.26, 0.43, 1.0][usize::from(o[14] & 3)]);
        let (coarse, fine) = (o[18].min(31), f32::from(o[19].min(99)) / 100.0);
        if o[17] & 1 == 1 {
            let hz = 10f32.powf(f32::from(coarse & 3) + fine);
            set(at::RATIO, 0.0);
            set(at::OFFSET, (hz / 5000.0).cbrt().min(1.0));
        } else {
            let (near, cents) = ratio(if coarse == 0 { 0.5 } else { f32::from(coarse) } * (1.0 + fine));
            set(at::RATIO, near as f32);
            set(at::FINE, (cents + (f32::from(o[20].min(14)) - 7.0) * 1.2).clamp(-250.0, 250.0));
        }
    }
    // At their loudest one pushes another by two turns.
    for &(to, from) in layout.links {
        p[at::depth(to, from)] = pushing(2.0 * loud[from], false);
    }
    if let (Some((to, from)), back @ 1..) = (layout.back, v[9] & 7) {
        // Each step pushes twice as far.
        p[at::depth(to, from)] = pushing(2.0 * (f32::from(back) - 8.0).exp2() * loud[from], to == from);
    }
    p[at::KEY_SPEED] = hurry[0] / hurry[1].max(1.0);
    // Their one moving wave is both of this synth's: the first in each operator's level, the second in the pitch.
    for lfo in [at::LFO1, at::LFO2] {
        // Triangle, fall, rise, square, sine and random, by their places among this synth's.
        p[lfo] = [1.0, 2.0, 3.0, 4.0, 0.0, 5.0][usize::from(v[16].min(5))];
        p[lfo + 1] = lfo_hz(v[11]).log2().clamp(-6.0, 5.5);
        p[lfo + 3] = time(f32::from(v[12].min(99)).powi(3) / 99f32.powi(3) * 3.0);
    }
    let sense = [0.0, 0.04, 0.08, 0.13, 0.215, 0.36, 0.6, 1.0][usize::from(v[17] & 7)];
    p[at::VIBRATO] = (f32::from(v[13].min(99)) / 99.0 * sense).sqrt();
    // The pitch's own envelope: where it starts from, on its way to where it stays.
    let (start, first, stays) = (bend(v[7]), bend(v[4]), bend(v[6]));
    let (from, rate) = if (start - stays).abs() > 0.05 { (start - stays, v[0]) } else { (first - stays, v[1]) };
    if from.abs() > 0.05 {
        p[at::DROP] = from.clamp(-48.0, 48.0);
        p[at::DROP_TIME] = time(rise(rate) * 0.5);
    }
    p[at::TUNE] = f32::from(v[18].min(48)) - 24.0;
    // Several heard at once add up.
    p[at::VOLUME] = -9.0 - 10.0 * (layout.heard.len() as f32).log10();
    let name: String = v[19..29].iter().map(|b| if (32..127).contains(b) { *b as char } else { ' ' }).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    Voice { name: if name.is_empty() { "No name".to_owned() } else { name }, knobs: p.to_vec() }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::Fm;
    use super::super::patch::RATIOS;
    use super::*;
    use crate::instrument::Instrument;

    /// A bank whose first sound is two stacks: operator 1 pushed by 2 at 14 times its pitch.
    pub fn made() -> Vec<u8> {
        let mut op = [0u8; 17];
        op[..8].copy_from_slice(&[96, 25, 25, 67, 99, 75, 0, 0]);
        (op[8], op[12], op[13], op[15]) = (39, 3 | 7 << 3, 2 << 2, 1 << 1);
        let mut v = [0u8; PACKED];
        for (n, o) in v[..OPS * 17].as_chunks_mut::<17>().0.iter_mut().enumerate() {
            o.copy_from_slice(&op);
            // Kept from the sixth to the first.
            match OPS - n {
                1 | 3 => o[14] = 99,
                2 => (o[14], o[15]) = (58, 14 << 1),
                _ => {}
            }
        }
        v[102..110].copy_from_slice(&[99, 99, 99, 99, 50, 50, 50, 50]);
        (v[110], v[111], v[112], v[117]) = (4, 6, 35, 24);
        v[118..].copy_from_slice(b"TINE   1  ");
        let mut out = vec![0xF0, 0x43, 0, 9, 0x20, 0];
        (0..IN_BANK).for_each(|_| out.extend(v));
        out.extend([0, 0xF7]);
        out
    }

    #[test]
    #[cfg_attr(miri, ignore = "miri rounds logs and powers a little differently each call, so two reads differ")]
    fn a_bank_reads_as_its_sounds() {
        let data = made();
        let bank = read(&data);
        assert_eq!(bank.len(), IN_BANK);
        let v = &bank[0];
        assert_eq!(v.name, "TINE 1");
        assert_eq!(v.knobs.len(), at::COUNT);
        assert_eq!(RATIOS[v.knobs[at::op(1, at::RATIO)] as usize].1, 14.0);
        assert!(v.knobs[at::op(1, at::FINE)].abs() < 0.01, "in tune");
        assert!(v.knobs[at::op(0, at::OUT)] > 0.99 && v.knobs[at::op(1, at::OUT)] == 0.0);
        assert_eq!(v.knobs[at::op(3, at::OUT)], 0.0);
        let on: Vec<_> = (0..OPS * OPS).filter(|k| v.knobs[at::depth(k / OPS, k % OPS)] != 0.0).collect();
        assert_eq!(on, [1], "of the fifth layout's three pairs one has its second operator up");
        assert_eq!((v.knobs[at::TUNE], v.knobs[at::DROP]), (0.0, 0.0));
        // Down to 75 and then to nothing: it fades out while held.
        assert!(v.knobs[at::op(0, at::FADE)] > 0.0 && v.knobs[at::op(0, at::SUSTAIN)] < 0.5);
        for (k, d) in v.knobs.iter().zip(&FM_PARAMS) {
            assert!((d.min..=d.max).contains(k), "{}: {k}", d.name);
        }
        // The same without its header, and two banks in one file.
        assert_eq!(read(&data[HEAD..HEAD + IN_BANK * PACKED]), bank);
        assert_eq!(read(&[data.clone(), data].concat()).len(), IN_BANK * 2);
    }

    #[test]
    #[cfg_attr(miri, ignore = "miri rounds logs and powers a little differently each call, so two reads differ")]
    fn a_single_sound_reads_as_the_same_one_in_a_bank() {
        let bank = made();
        let mut one = vec![0xF0, 0x43, 0, 0, 1, 0x1B];
        one.extend(unpack(&bank[HEAD..HEAD + PACKED]));
        one.extend([0, 0xF7]);
        assert_eq!(read(&one), read(&bank)[..1]);
    }

    #[test]
    fn broken_files_read_as_nothing_and_any_bytes_as_knobs_in_range() {
        let bank = made();
        assert!(read(&bank[..2000]).is_empty() && read(&[]).is_empty() && read(b"RIFF....").is_empty());
        let mut dice = crate::dsp::Noise::default();
        let mut wild = bank;
        wild[HEAD..HEAD + IN_BANK * PACKED].iter_mut().for_each(|b| *b = (dice.white().abs() * 255.0) as u8);
        for v in read(&wild) {
            for (k, d) in v.knobs.iter().zip(&FM_PARAMS) {
                assert!((d.min..=d.max).contains(k), "{}: {k}", d.name);
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_read_sound_rings_and_dies_away_under_a_held_key() {
        let mut inst = Fm::new(48_000.0);
        read(&made())[0].knobs.iter().enumerate().for_each(|(i, v)| inst.set(i, *v));
        inst.note_on(60, 0.8);
        let mut second = || {
            let (mut l, mut r) = (vec![0.0; 48_000], vec![0.0; 48_000]);
            inst.render(&mut l, &mut r);
            l.iter().fold(0.0f32, |m, v| m.max(v.abs()))
        };
        let loud: Vec<f32> = (0..6).map(|_| second()).collect();
        assert!((0.05..1.0).contains(&loud[0]), "{loud:?}");
        assert!(loud.windows(2).all(|w| w[1] < w[0]) && loud[5] < loud[0] * 0.5, "{loud:?}");
    }

    #[test]
    fn a_fall_in_two_goes_passes_its_middle() {
        for (at, middle, end) in [(0.3, 0.6, 0.4), (0.2, 0.6, 0.4), (0.5, 0.5, 0.25)] {
            let y = 1.0 + (end - 1.0) * bent(at, bow(at, middle, end));
            assert!((y - middle).abs() < 0.02, "{at} {middle} {end}: {y}");
        }
    }
}
