//! Sounds of the six-operator keyboards of the eighties, from the files (`.syx`) their owners share: a bank of
//! thirty-two packed sounds, or one sound at full length. What a keyboard kept as rates and levels becomes this
//! synth's times and shares, so a sound read this way is turned like any other.

use super::patch::{LAYOUTS, OPS, PARAMS, SPAN, at};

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

/// A keyboard's level of 0 to 99 as one of this synth's: three quarters of a decibel a step, the lowest twenty
/// falling away faster.
fn level(v: u8) -> f32 {
    const LOW: [u8; 20] = [0, 5, 9, 13, 17, 20, 23, 25, 27, 29, 31, 33, 35, 37, 39, 41, 42, 43, 45, 46];
    let steps = LOW.get(usize::from(v)).copied().unwrap_or_else(|| 28 + v.min(99));
    if v == 0 { 0.0 } else { (1.0 - f32::from(127 - steps) * 0.75 / SPAN).max(0.0) }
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

/// Seconds to fall from one of this synth's levels to another at `rate`.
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

/// Semitones an octave-wide level of the pitch's own envelope stands for.
fn bend(v: u8) -> f32 {
    let x = (f32::from(v.min(99)) - 50.0) / 50.0;
    x * x.abs() * 48.0
}

fn voice(v: &[u8]) -> Voice {
    let mut p = PARAMS.map(|d| d.default);
    // The operators are kept from the sixth to the first.
    let (ops, v) = v.split_at(OPS * 21);
    for (n, o) in ops.as_chunks::<21>().0.iter().enumerate() {
        let mut set = |k: usize, v: f32| p[at::op(OPS - 1 - n, k)] = v;
        let [l1, l2, l3, l4] = [4, 5, 6, 7].map(|i| level(o[i]));
        // Its envelope tops out at its first level: what the others stand below it.
        let top = l1.max(l2).max(l4);
        let under = |l: f32| (1.0 - (top - l)).clamp(0.0, 1.0);
        set(at::LEVEL, if o[16] == 0 || top == 0.0 { 0.0 } else { (level(o[16]) - (1.0 - top)).max(0.0) });
        if l2 > l1 {
            // Up in two goes: this synth takes them as one, then falls.
            let both = rise(o[0]) * l1 / l2.max(0.01) + rise(o[1]) * (1.0 - l1 / l2.max(0.01));
            set(at::ATTACK, time(both));
            set(at::DECAY, 0.0);
            set(at::BREAK, 1.0);
        } else {
            set(at::ATTACK, time(rise(o[0]) * (1.0 - l4)));
            set(at::DECAY, time(fall(l1, l2, o[1])));
            set(at::BREAK, under(l2));
        }
        set(at::FALL, time(fall(l2, l3, o[2])));
        set(at::SUSTAIN, under(l3));
        set(at::RELEASE, time(fall(1.0, 0.0, o[3])));
        // Below and above the key the level is scaled from: straight slopes are taken as they are, curved ones as
        // steep as they are two octaves out.
        let slope = |depth: u8, curve: u8| {
            let steep = f32::from(depth.min(99)) / 99.0;
            let k = if matches!(curve, 0 | 3) { steep } else { steep * 0.125 };
            if curve < 2 { -k } else { k }
        };
        set(at::MIDDLE, f32::from(o[8].min(99)) + 21.0);
        set(at::LOW_KEYS, slope(o[9], o[11]));
        set(at::HIGH_KEYS, slope(o[10], o[12]));
        set(at::FASTER, f32::from(o[13].min(7)) / 8.0);
        set(at::TOUCH, f32::from(o[15].min(7)) / 7.0);
        let (coarse, fine) = (o[18].min(31), f32::from(o[19].min(99)) / 100.0);
        if o[17] & 1 == 1 {
            let hz = 10f32.powf(f32::from(coarse & 3) + fine);
            set(at::TIE, 1.0);
            set(at::FIXED, (69.0 + 12.0 * (hz / 440.0).log2()).clamp(-48.0, 120.0));
        }
        set(at::TIMES, f32::from(coarse));
        set(at::FINE, fine);
        set(at::DETUNE, (f32::from(o[20].min(14)) - 7.0) * 1.2);
    }
    let layout = &LAYOUTS[usize::from(v[8] & 31)];
    let mut feels = [0.0f32; 2];
    for (n, o) in ops.as_chunks::<21>().0.iter().enumerate() {
        let pushes = usize::from(layout.heard >> (OPS - 1 - n) & 1 == 0);
        feels[pushes] = feels[pushes].max([0.0, 0.26, 0.43, 1.0][usize::from(o[14] & 3)]);
    }
    let back = v[9] & 7;
    // Each step pushes twice as far; the matrix's knob is square.
    layout.lay(&mut p, if back == 0 { 0.0 } else { (f32::from(back) - 8.0).exp2().sqrt() });
    p[at::LFO_RATE] = lfo_hz(v[11]).log2().clamp(-5.0, 5.0);
    p[at::LFO_RISE] = time(f32::from(v[12].min(99)).powi(3) / 99f32.powi(3) * 3.0);
    // Triangle, fall, rise, square, sine and random, by their places among this synth's.
    p[at::LFO_SHAPE] = [1.0, 2.0, 3.0, 4.0, 0.0, 5.0][usize::from(v[16].min(5))];
    let sense = [0.0, 0.04, 0.08, 0.13, 0.215, 0.36, 0.6, 1.0][usize::from(v[17] & 7)];
    p[at::LFO_PITCH] = (f32::from(v[13].min(99)) / 99.0 * sense).cbrt();
    // Each operator takes the moving wave in its own level: here the heard ones do as one, and the pushers.
    let deep = f32::from(v[14].min(99)) / 99.0;
    p[at::LFO_VOLUME] = deep * feels[0];
    p[at::LFO_BRIGHT] = deep * feels[1];
    // The pitch's own envelope: where it starts from, on its way to where it stays.
    let (start, first, stays) = (bend(v[7]), bend(v[4]), bend(v[6]));
    let (from, rate) = if (start - stays).abs() > 0.05 { (start - stays, v[0]) } else { (first - stays, v[1]) };
    if from.abs() > 0.05 {
        p[at::BEND] = from.clamp(-48.0, 48.0);
        p[at::BEND_TIME] = time(rise(rate) * 0.5);
    }
    p[at::TUNE] = f32::from(v[18].min(48)) - 24.0;
    // Several heard at once add up.
    p[at::VOLUME] = -9.0 - 10.0 * (layout.heard.count_ones() as f32).log10();
    let name: String = v[19..29].iter().map(|b| if (32..127).contains(b) { *b as char } else { ' ' }).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    Voice { name: if name.is_empty() { "No name".to_owned() } else { name }, knobs: p.to_vec() }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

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
    fn a_bank_reads_as_its_sounds() {
        let data = made();
        let bank = read(&data);
        assert_eq!(bank.len(), IN_BANK);
        let v = &bank[0];
        assert_eq!(v.name, "TINE 1");
        assert_eq!(v.knobs.len(), at::COUNT);
        assert_eq!(v.knobs[at::op(1, at::TIMES)], 14.0);
        assert_eq!(v.knobs[at::op(0, at::LEVEL)], 1.0);
        assert_eq!(v.knobs[at::op(3, at::LEVEL)], 0.0);
        assert_eq!(v.knobs[at::op(0, at::DETUNE)], 0.0);
        assert!(v.knobs[at::push(0, 1)] == 1.0 && v.knobs[at::push(5, 5)] == 0.5, "the fifth layout");
        assert_eq!((v.knobs[at::TUNE], v.knobs[at::BEND]), (0.0, 0.0));
        for (k, d) in v.knobs.iter().zip(&PARAMS) {
            assert!((d.min..=d.max).contains(k), "{}: {k}", d.name);
        }
        // The same without its header, and two banks in one file.
        assert_eq!(read(&data[HEAD..HEAD + IN_BANK * PACKED]), bank);
        assert_eq!(read(&[data.clone(), data].concat()).len(), IN_BANK * 2);
    }

    #[test]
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
            for (k, d) in v.knobs.iter().zip(&PARAMS) {
                assert!((d.min..=d.max).contains(k), "{}: {k}", d.name);
            }
        }
    }
}
