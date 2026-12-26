//! One CELT frame at a time: pre-emphasis, MDCT, band energies, the frame's symbols in
//! the order of RFC 6716 table 56, and a packet of a size chosen for the sound in it.

use crate::alloc::{self, BITRES, MAX_FINE_BITS, width};
use crate::bands::quant_all_bands;
use crate::mdct::Mdct;
use crate::range::Encoder;
use crate::tables::{
    BETA_COEF, BETA_INTRA, E_MEANS, E_PROB, EBANDS, NB_BANDS, PRED_COEF, SMALL_ENERGY_ICDF, SPREAD_ICDF, TRIM_ICDF,
};

pub const FRAME: usize = 960;
const OVERLAP: usize = 120;
const LM: i32 = 3;
const C: usize = 2;
const PREEMPH: f32 = 0.850_006_1;
const SPREAD_NORMAL: usize = 2;
const INTENSITY_THRESHOLDS: [i32; 21] = [1, 2, 3, 4, 5, 6, 7, 8, 16, 24, 36, 44, 50, 56, 62, 67, 72, 79, 88, 106, 134];

/// The CELT-only, fullband, stereo, 20 ms encoder state.
#[derive(Debug)]
pub struct CeltEncoder {
    bitrate: u32,
    long: Mdct,
    short: Mdct,
    in_mem: [[f32; OVERLAP]; C],
    preemph_mem: [f32; C],
    old_e: [f32; C * NB_BANDS],
    intra_next: bool,
    consec_transient: u32,
    last_coded: usize,
    hp_energy: f32,
}

impl CeltEncoder {
    /// An encoder that aims at `bitrate` bits per second on average for busy music.
    pub fn new(bitrate: u32) -> Self {
        CeltEncoder {
            bitrate,
            long: Mdct::new(FRAME),
            short: Mdct::new(FRAME / 8),
            in_mem: [[0.0; OVERLAP]; C],
            preemph_mem: [0.0; C],
            old_e: [0.0; C * NB_BANDS],
            intra_next: true,
            consec_transient: 0,
            last_coded: NB_BANDS,
            hp_energy: 0.0,
        }
    }

    /// Codes 960 samples per channel (`-1..1` at 48 kHz) into one Opus packet, TOC byte first.
    pub fn encode(&mut self, pcm: [&[f32]; C]) -> Vec<u8> {
        let mut input = [[0f32; FRAME + OVERLAP]; C];
        let mut peak = 0f32;
        for c in 0..C {
            input[c][..OVERLAP].copy_from_slice(&self.in_mem[c]);
            let mut m = self.preemph_mem[c];
            for (n, &x) in pcm[c][..FRAME].iter().enumerate() {
                peak = peak.max(x.abs());
                let s = x * 32768.0;
                input[c][OVERLAP + n] = s - m;
                m = PREEMPH * s;
            }
            self.preemph_mem[c] = m;
            self.in_mem[c].copy_from_slice(&input[c][FRAME..]);
        }
        let transient = self.transient(&input);
        let mut spec = [[0f32; FRAME]; C];
        for c in 0..C {
            if transient {
                for b in 0..8 {
                    self.short.forward(&input[c][b * 120..b * 120 + 240], &mut spec[c][b..], 8);
                }
            } else {
                self.long.forward(&input[c], &mut spec[c], 1);
            }
        }
        if peak < 1e-5 {
            return self.silence();
        }
        let m = 1usize << LM;
        let mut band_e = [0f32; C * NB_BANDS];
        let mut log_e = [0f32; C * NB_BANDS];
        for c in 0..C {
            for i in 0..NB_BANDS {
                let r = m * EBANDS[i]..m * EBANDS[i + 1];
                let e = (1e-27 + spec[c][r.clone()].iter().map(|v| v * v).sum::<f32>()).sqrt();
                band_e[c * NB_BANDS + i] = e;
                log_e[c * NB_BANDS + i] = e.log2() - E_MEANS[i];
                spec[c][r].iter_mut().for_each(|v| *v /= 1e-27 + e);
            }
        }
        let bytes = self.frame_bytes(&band_e, transient);
        let mut enc = Encoder::new(bytes);
        let frame = self.encode_frame(&mut enc, &mut spec, &band_e, &log_e, transient);
        let mut packet = Vec::with_capacity(bytes + 1);
        packet.push(0xFC);
        packet.extend_from_slice(&frame);
        packet
    }

    fn silence(&mut self) -> Vec<u8> {
        let mut enc = Encoder::new(2);
        enc.bit_logp(true, 15);
        enc.done();
        self.old_e = [-28.0; C * NB_BANDS];
        self.intra_next = true;
        let mut packet = vec![0xFC];
        packet.extend_from_slice(&enc.buf);
        packet
    }

    /// A sudden rise of high-passed energy within the frame, which short blocks keep from
    /// smearing ahead of the attack.
    fn transient(&mut self, input: &[[f32; FRAME + OVERLAP]; C]) -> bool {
        let mut prev = self.hp_energy;
        let mut hit = false;
        for b in 0..8 {
            let s = OVERLAP + b * 120;
            let mut e = 0f32;
            for ch in input {
                for n in s..s + 120 {
                    let d = ch[n] - ch[n - 1];
                    e += d * d;
                }
            }
            if e > 16.0 * prev && e > 1e5 {
                hit = true;
            }
            prev = 0.6 * prev + 0.4 * e;
        }
        self.hp_energy = prev;
        hit
    }

    /// The frame's size: the average budget scaled by how much of the band range carries sound.
    fn frame_bytes(&self, band_e: &[f32; C * NB_BANDS], transient: bool) -> usize {
        let base = self.bitrate as f32 / 400.0;
        let m = 8f32;
        let rms = |k: usize| band_e[k] / (width(k % NB_BANDS) as f32 * m).sqrt();
        let loudest = (0..C * NB_BANDS).map(rms).fold(0f32, f32::max);
        let floor = (loudest * 3e-3).max(1.0);
        let mut active = 0f32;
        for i in 0..NB_BANDS {
            if (0..C).any(|c| rms(c * NB_BANDS + i) > floor) {
                active += width(i) as f32;
            }
        }
        let share = active / EBANDS[NB_BANDS] as f32;
        let mut f = 0.8 + 0.35 * share;
        if transient {
            f *= 1.25;
        }
        if loudest < 4.0 {
            f = f.min(0.25);
        }
        ((base * f) as usize).clamp(24, 1275)
    }

    fn encode_frame(
        &mut self,
        enc: &mut Encoder,
        spec: &mut [[f32; FRAME]; C],
        band_e: &[f32; C * NB_BANDS],
        log_e: &[f32; C * NB_BANDS],
        transient: bool,
    ) -> Vec<u8> {
        let bytes = enc.storage() as i32;
        let total_bits = bytes * 8;
        enc.bit_logp(false, 15);
        if enc.tell() + 16 <= total_bits {
            enc.bit_logp(false, 1);
        }
        let transient = if enc.tell() + 3 <= total_bits {
            enc.bit_logp(transient, 3);
            transient
        } else {
            false
        };
        let mut error = [0f32; C * NB_BANDS];
        self.coarse_energy(enc, log_e, &mut error, total_bits, bytes);

        let mut tf_res = [i32::from(transient); NB_BANDS];
        tf_encode(enc, transient, &mut tf_res);
        if enc.tell() + 4 <= total_bits {
            enc.icdf(SPREAD_NORMAL, &SPREAD_ICDF, 5);
        }
        let cap = alloc::caps(LM as usize, C);
        let offsets = [0i32; NB_BANDS];
        let total8 = total_bits << BITRES;
        // No band is boosted: each gets the one 'no' its budget allows.
        let total_boost = 0;
        for &c in &cap {
            if enc.tell_frac() + (6 << BITRES) < total8 - total_boost && 0 < c {
                enc.bit_logp(false, 6);
            }
        }
        let trim = 5;
        if enc.tell_frac() + (6 << BITRES) <= total8 - total_boost {
            enc.icdf(trim, &TRIM_ICDF, 7);
        }
        let mut bits = total8 - enc.tell_frac() - 1;
        let anti_collapse_rsv = if transient && bits >= (LM + 2) << BITRES { 1 << BITRES } else { 0 };
        bits -= anti_collapse_rsv;
        let kbps = (self.bitrate / 1000) as i32;
        let intensity = INTENSITY_THRESHOLDS.iter().filter(|&&t| kbps > t).count();
        let a = alloc::compute(
            NB_BANDS,
            &offsets,
            &cap,
            trim as i32,
            intensity,
            false,
            bits,
            C as i32,
            LM,
            self.last_coded,
            enc,
        );
        self.last_coded = a.coded_bands;
        self.fine_energy(enc, &a.fine, &mut error);
        let [x, y] = spec;
        quant_all_bands(
            enc,
            x,
            y,
            band_e,
            &a.pulses,
            transient,
            SPREAD_NORMAL,
            a.dual_stereo,
            a.intensity,
            &tf_res.map(|r| crate::tables::TF_SELECT[LM as usize][usize::from(transient)][0][r as usize]),
            total8 - anti_collapse_rsv,
            a.balance,
            LM,
            a.coded_bands,
        );
        if anti_collapse_rsv > 0 {
            enc.bits(u32::from(self.consec_transient < 2), 1);
        }
        self.consec_transient = if transient { self.consec_transient + 1 } else { 0 };
        let left = total_bits - enc.tell();
        self.energy_finalise(enc, &a.fine, &a.fine_priority, &mut error, left);
        enc.done();
        std::mem::take(&mut enc.buf)
    }

    fn coarse_energy(
        &mut self,
        enc: &mut Encoder,
        log_e: &[f32; C * NB_BANDS],
        error: &mut [f32; C * NB_BANDS],
        budget: i32,
        bytes: i32,
    ) {
        let mut intra = self.intra_next;
        if enc.tell() + 3 <= budget {
            enc.bit_logp(intra, 3);
        } else {
            intra = false;
        }
        self.intra_next = false;
        let (coef, beta) = if intra { (0.0, BETA_INTRA) } else { (PRED_COEF[LM as usize], BETA_COEF[LM as usize]) };
        let max_decay = if intra { 16.0 } else { 16f32.min(0.125 * bytes as f32) };
        let model = &E_PROB[LM as usize][usize::from(intra)];
        let mut prev = [0f32; C];
        for i in 0..NB_BANDS {
            for c in 0..C {
                let k = i + c * NB_BANDS;
                let x = log_e[k];
                let old = self.old_e[k].max(-9.0);
                let f = x - coef * old - prev[c];
                let mut qi = (0.5 + f).floor() as i32;
                let decay_bound = self.old_e[k].max(-28.0) - max_decay;
                if qi < 0 && x < decay_bound {
                    qi += (decay_bound - x) as i32;
                    qi = qi.min(0);
                }
                let tell = enc.tell();
                let bits_left = budget - tell - 3 * C as i32 * (NB_BANDS - i) as i32;
                if i != 0 && bits_left < 30 {
                    if bits_left < 24 {
                        qi = qi.min(1);
                    }
                    if bits_left < 16 {
                        qi = qi.max(-1);
                    }
                }
                if budget - tell >= 15 {
                    laplace_encode(enc, &mut qi, model[i.min(20)].0 << 7, model[i.min(20)].1 << 6);
                } else if budget - tell >= 2 {
                    qi = qi.clamp(-1, 1);
                    enc.icdf((2 * qi ^ -i32::from(qi < 0)) as usize, &SMALL_ENERGY_ICDF, 2);
                } else if budget - tell >= 1 {
                    qi = qi.min(0);
                    enc.bit_logp(qi != 0, 1);
                } else {
                    qi = -1;
                }
                let q = qi as f32;
                error[k] = f - q;
                self.old_e[k] = coef * old + prev[c] + q;
                prev[c] = prev[c] + q - beta * q;
            }
        }
    }

    fn fine_energy(&mut self, enc: &mut Encoder, fine: &[i32; NB_BANDS], error: &mut [f32; C * NB_BANDS]) {
        for i in 0..NB_BANDS {
            if fine[i] <= 0 {
                continue;
            }
            let frac = 1i32 << fine[i];
            for c in 0..C {
                let k = i + c * NB_BANDS;
                let q2 = (((error[k] + 0.5) * frac as f32).floor() as i32).clamp(0, frac - 1);
                enc.bits(q2 as u32, fine[i] as u32);
                let offset = (q2 as f32 + 0.5) * (1 << (14 - fine[i])) as f32 / 16384.0 - 0.5;
                self.old_e[k] += offset;
                error[k] -= offset;
            }
        }
    }

    fn energy_finalise(
        &mut self,
        enc: &mut Encoder,
        fine: &[i32; NB_BANDS],
        priority: &[i32; NB_BANDS],
        error: &mut [f32; C * NB_BANDS],
        mut left: i32,
    ) {
        for prio in 0..2 {
            for i in 0..NB_BANDS {
                if left < C as i32 {
                    break;
                }
                if fine[i] >= MAX_FINE_BITS || priority[i] != prio {
                    continue;
                }
                for c in 0..C {
                    let k = i + c * NB_BANDS;
                    let q2 = i32::from(error[k] >= 0.0);
                    enc.bits(q2 as u32, 1);
                    let offset = (q2 as f32 - 0.5) * (1 << (14 - fine[i] - 1)) as f32 / 16384.0;
                    self.old_e[k] += offset;
                    error[k] -= offset;
                    left -= 1;
                }
            }
        }
    }
}

fn tf_encode(enc: &mut Encoder, transient: bool, tf_res: &mut [i32; NB_BANDS]) {
    let mut budget = enc.storage() as i32 * 8;
    let mut tell = enc.tell();
    let mut logp = if transient { 2 } else { 4 };
    let rsv = tell + logp + 1 <= budget;
    budget -= i32::from(rsv);
    let mut curr = 0;
    let mut changed = 0;
    for r in tf_res.iter_mut() {
        if tell + logp <= budget {
            enc.bit_logp(*r ^ curr != 0, logp as u32);
            tell = enc.tell();
            curr = *r;
            changed |= curr;
        } else {
            *r = curr;
        }
        logp = if transient { 4 } else { 5 };
    }
    let t = &crate::tables::TF_SELECT[LM as usize][usize::from(transient)];
    if rsv && t[0][changed as usize] != t[1][changed as usize] {
        enc.bit_logp(false, 1);
    }
}

/// The Laplace-distributed coarse energy residual of RFC 6716 section 4.3.2.1; `value` is
/// clamped where the distribution runs out.
fn laplace_encode(enc: &mut Encoder, value: &mut i32, fs0: u32, decay: i32) {
    const MINP: u32 = 1;
    const NMIN: u32 = 16;
    let mut fl = 0u32;
    let mut fs = fs0;
    let mut val = *value;
    if val != 0 {
        let s = -i32::from(val < 0);
        val = (val + s) ^ s;
        fl = fs;
        fs = ((32768 - MINP * 2 * NMIN - fs0) * (16384 - decay as u32)) >> 15;
        let mut i = 1;
        while fs > 0 && i < val {
            fs *= 2;
            fl += fs + 2 * MINP;
            fs = (fs * decay as u32) >> 15;
            i += 1;
        }
        if fs == 0 {
            let ndi_max = ((32768 - fl + MINP - 1) as i32 - s) >> 1;
            let di = (val - i).min(ndi_max - 1);
            fl += ((2 * di + 1 + s) as u32) * MINP;
            fs = MINP.min(32768 - fl);
            *value = (i + di + s) ^ s;
        } else {
            fs += MINP;
            fl += fs & !(s as u32);
        }
    }
    enc.encode_bin(fl, fl + fs, 15);
}
