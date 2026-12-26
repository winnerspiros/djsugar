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
    /// The running mean of [`CeltEncoder::frame_bytes`]'s weight, so sizes average out to the bitrate.
    mean_weight: f32,
    /// Bytes under (positive) or over the bitrate so far, which the next frames give back.
    reservoir: f32,
    /// The spreading measure of past frames, for the decision's hysteresis.
    spread_avg: i32,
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
            mean_weight: 0.0,
            reservoir: 0.0,
            spread_avg: 256,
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
        let dual = dual_stereo(&spec);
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
        let frame = self.encode_frame(&mut enc, &mut spec, &band_e, &log_e, transient, dual);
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
            if e > 8.0 * prev && e > 1e5 {
                hit = true;
            }
            prev = 0.6 * prev + 0.4 * e;
        }
        self.hp_energy = prev;
        hit
    }

    /// The frame's size. Busier frames (more of the band range sounding, attacks) get more than the mean, but
    /// the weight is divided by its running mean and a reservoir pays back what went over or under, so the
    /// stream lands on the bitrate; even the sparsest sounding frame gets about 70% of the mean, so tones are not starved.
    fn frame_bytes(&mut self, band_e: &[f32; C * NB_BANDS], transient: bool) -> usize {
        // The Ogg page and the TOC byte take about 2.5 bytes a frame of the bitrate.
        let base = self.bitrate as f32 / 400.0 - 2.5;
        let m = 8f32;
        let rms = |k: usize| band_e[k] / (width(k % NB_BANDS) as f32 * m).sqrt();
        let loudest = (0..C * NB_BANDS).map(rms).fold(0f32, f32::max);
        if loudest < 0.5 {
            // Near silence: a small frame, kept out of the averages.
            return ((base * 0.25) as usize).clamp(24, 1275);
        }
        let floor = (loudest * 3e-3).max(1.0);
        let mut active = 0f32;
        for i in 0..NB_BANDS {
            if (0..C).any(|c| rms(c * NB_BANDS + i) > floor) {
                active += width(i) as f32;
            }
        }
        let share = active / EBANDS[NB_BANDS] as f32;
        let mut w = 0.6 + 0.6 * share;
        if transient {
            w *= 1.3;
        }
        if self.mean_weight == 0.0 {
            self.mean_weight = w;
        }
        self.mean_weight += 0.02 * (w - self.mean_weight);
        let rel = (w / self.mean_weight).clamp(0.7, 1.8);
        let pay = (self.reservoir / 8.0).clamp(-0.5 * base, 0.5 * base);
        let bytes = ((base * rel + pay).round() as usize).clamp(24, 1275);
        self.reservoir += base - bytes as f32;
        bytes
    }

    fn encode_frame(
        &mut self,
        enc: &mut Encoder,
        spec: &mut [[f32; FRAME]; C],
        band_e: &[f32; C * NB_BANDS],
        log_e: &[f32; C * NB_BANDS],
        transient: bool,
        dual: bool,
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

        let mut tf_res = tf_analysis(spec, transient);
        tf_encode(enc, transient, &mut tf_res);
        // Light spreading at most: more measured worse on drums and voice, even on noisy and transient frames.
        let spread = self.spreading(spec).min(1);
        // Unsignalled for want of room, the decoder takes normal spreading.
        let spread = if enc.tell() + 4 <= total_bits {
            enc.icdf(spread, &SPREAD_ICDF, 5);
            spread
        } else {
            SPREAD_NORMAL
        };
        let cap = alloc::caps(LM as usize, C);
        let total8 = total_bits << BITRES;
        let want = dynalloc(log_e, total8);
        let mut offsets = [0i32; NB_BANDS];
        let mut total_boost = 0;
        let mut logp = 6;
        for i in 0..NB_BANDS {
            let w = C as i32 * width(i) << LM;
            let quanta = (w << BITRES).min((6 << BITRES).max(w));
            let mut loop_logp = logp;
            let mut boost = 0;
            let mut j = 0;
            while enc.tell_frac() + (loop_logp << BITRES) < total8 - total_boost && boost < cap[i] {
                let flag = j < want[i];
                enc.bit_logp(flag, loop_logp as u32);
                if !flag {
                    break;
                }
                boost += quanta;
                total_boost += quanta;
                loop_logp = 1;
                j += 1;
            }
            if j > 0 {
                logp = (logp - 1).max(2);
            }
            offsets[i] = boost;
        }
        let trim = alloc_trim(log_e);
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
            dual,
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
            spread,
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

    /// How much the decoder should spread the pulses: by how peaky the bands' shapes are (RFC 6716 4.3.4.3).
    fn spreading(&mut self, spec: &[[f32; FRAME]; C]) -> usize {
        let m = 1usize << LM;
        let (mut sum, mut nb) = (0i32, 0i32);
        for ch in spec {
            for i in 0..NB_BANDS {
                let n = m * (EBANDS[i + 1] - EBANDS[i]);
                if n <= 8 {
                    continue;
                }
                let mut t = [0usize; 3];
                for &x in &ch[m * EBANDS[i]..m * EBANDS[i + 1]] {
                    let x2n = x * x * n as f32;
                    t[0] += usize::from(x2n < 0.25);
                    t[1] += usize::from(x2n < 0.0625);
                    t[2] += usize::from(x2n < 0.015625);
                }
                sum += t.iter().map(|&c| i32::from(2 * c >= n)).sum::<i32>() * 256;
                nb += 1;
            }
        }
        if nb == 0 {
            return SPREAD_NORMAL;
        }
        sum /= nb;
        self.spread_avg = (sum + self.spread_avg) / 2;
        let v = self.spread_avg;
        if v < 80 {
            3
        } else if v < 256 {
            2
        } else if v < 384 {
            1
        } else {
            0
        }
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

/// Whether the two channels are coded apart: when left and right are less alike than their mid and side.
fn dual_stereo(spec: &[[f32; FRAME]; C]) -> bool {
    let m = 1usize << LM;
    let (mut lr, mut ms) = (1e-15f32, 1e-15f32);
    for j in 0..m * EBANDS[13] {
        let (l, r) = (spec[0][j], spec[1][j]);
        lr += l.abs() + r.abs();
        ms += (l + r).abs() + (l - r).abs();
    }
    let ms = std::f32::consts::FRAC_1_SQRT_2 * ms;
    let n = (EBANDS[13] << (LM + 1)) as f32;
    (n + 13.0) * ms > n * lr
}

/// Boosts for bands that stand above the smooth envelope of their neighbours (tonal peaks), in quanta,
/// all of them together within a fifth of the frame.
fn dynalloc(log_e: &[f32; C * NB_BANDS], total8: i32) -> [i32; NB_BANDS] {
    let e: [f32; NB_BANDS] = std::array::from_fn(|i| (0..C).map(|c| log_e[c * NB_BANDS + i]).fold(f32::MIN, f32::max));
    let mut env = e;
    for i in 1..NB_BANDS {
        env[i] = env[i].min(env[i - 1] + 1.5);
    }
    for i in (0..NB_BANDS - 1).rev() {
        env[i] = env[i].min(env[i + 1] + 2.0);
    }
    let mut out = [0i32; NB_BANDS];
    let mut spent = 0;
    for i in 0..NB_BANDS {
        let over = e[i] - env[i].max(e.iter().copied().fold(f32::MIN, f32::max) - 12.0);
        if over <= 1.0 {
            continue;
        }
        let w = C as i32 * width(i) << LM;
        let quanta = (w << BITRES).min((6 << BITRES).max(w));
        let n = ((over - 1.0) as i32 + 1).min(4);
        if spent + n * quanta > total8 / 5 {
            break;
        }
        spent += n * quanta;
        out[i] = n;
    }
    out
}

/// The allocation trim (0..10, 5 neutral) from the spectral tilt: a spectrum that falls steeply gets more of
/// its bits low.
fn alloc_trim(log_e: &[f32; C * NB_BANDS]) -> usize {
    let mut diff = 0f32;
    for c in 0..C {
        for i in 0..NB_BANDS - 1 {
            diff += log_e[c * NB_BANDS + i] * (2 + 2 * i as i32 - NB_BANDS as i32) as f32;
        }
    }
    diff /= (C * (NB_BANDS - 1)) as f32;
    let trim = 5.0 - ((diff + 1.0) / 6.0).clamp(-2.0, 2.0);
    (trim.round() as usize).clamp(0, 10)
}

/// Each band's time-frequency choice (`tf_res` 0 or 1): the one whose coefficients come out sparsest (least
/// L1 for their energy), with a small bias against changing from the block size.
fn tf_analysis(spec: &[[f32; FRAME]; C], transient: bool) -> [i32; NB_BANDS] {
    let m = 1usize << LM;
    let t = &crate::tables::TF_SELECT[LM as usize][usize::from(transient)][0];
    let mut res = [i32::from(transient); NB_BANDS];
    let mut tmp = Vec::with_capacity(176);
    for i in 0..NB_BANDS {
        let n = m * (EBANDS[i + 1] - EBANDS[i]);
        if n < 2 * m && !transient {
            res[i] = 0;
            continue;
        }
        let mut cost = [0f32; 2];
        for (r, cost) in cost.iter_mut().enumerate() {
            for ch in spec {
                tmp.clear();
                tmp.extend_from_slice(&ch[m * EBANDS[i]..m * EBANDS[i + 1]]);
                crate::bands::apply_tf(&mut tmp, t[r], if transient { m } else { 1 });
                let l1: f32 = tmp.iter().map(|v| v.abs()).sum();
                // Finer time steps cost a little more, as in the reference encoder.
                let steps = (-t[r]).max(0) as f32 + if transient { (3 - t[r]).max(0) as f32 } else { 0.0 };
                *cost += l1 * (1.0 + 0.04 * steps);
            }
        }
        res[i] = i32::from(cost[1] < cost[0]);
    }
    res
}
