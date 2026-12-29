//! Key lock and key shifting: playing a deck at any speed and in any key, with the phase-vocoder time-stretcher in `djsugar-stretch`. The
//! deck's play position stays the position being heard. The stretcher needs input ahead of that (its latency), so its read position runs
//! ahead by a fixed amount and is re-seeded whenever the deck jumps, with a short crossfade from the audio that would have played on.

use djsugar_stretch::Stretch;

use crate::engine::{DECLICK_SECONDS, Declick, Frames, Premix, Sinc, crossfade, read};

/// Most source frames fed per output frame (fast forward while stretching).
pub(crate) const MAX_RATE: f64 = 4.0;
/// How much faster or slower than the deck's speed the stretcher may be fed
/// to catch up with the play position, as a share of the speed.
const MAX_STEER: f64 = 0.5;
/// How many times its usual pace a start from rest runs the stretcher's first blocks at, a few each buffer: the
/// deck plays as a record a few tens of milliseconds meanwhile instead of one callback doing them all.
const WARM_PACE: usize = 3;
/// The stretcher's block interval in seconds (`presetDefault`'s).
const INTERVAL_SECONDS: f64 = 0.03;

pub(crate) struct KeyShifter {
    stretch: Stretch,
    /// Interleaved stereo scratch buffers, sized ahead of time.
    input: Vec<f32>,
    output: Vec<f32>,
    /// The frames mixed for the sinc reader on the lap being read and the one it fades from (see [`Wrap`]).
    mixed: [Premix; 2],
    /// Whether the stretcher holds audio continuing from the last buffer.
    active: bool,
    /// Where the next input frame is read, in source frames, unwrapped
    /// (it can run past a loop's end; reads wrap).
    read_pos: f64,
    /// Where the deck should be at the start of the next buffer if nothing jumps.
    expected_pos: f64,
    /// The stretcher's output carrying on from before a jump, faded out
    /// over the start of the audio after it.
    tail: Vec<f32>,
    /// Output frames a jump fades over.
    declick: usize,
    /// The loop the input in flight was read through.
    looping: Option<(f64, f64)>,
    /// Output frames per block. With split computation the first block
    /// after a seek has nothing to play yet, so a seek primes one ahead.
    interval: usize,
    /// The last buffer's speed, ratio and transpose, to carry on with in
    /// [`Self::render_on`].
    last: (f64, f64, f64),
    /// While [`Self::warm`]ing: the play position it starts at and the read position its input runs to.
    warming: Option<(f64, f64)>,
    /// While [`Self::warm`]ing: the seek's input still to read, a few buffers' worth at a time.
    seeding: Option<Seeding>,
}

/// A warming seek's input: `seed` frames from `start`, then `prime` from `prime_at`; `done` read so far.
#[derive(Clone, Copy)]
struct Seeding {
    start: f64,
    prime_at: f64,
    seed: usize,
    prime: usize,
    done: usize,
}

impl KeyShifter {
    pub(crate) fn new(sample_rate: f64) -> Self {
        let stretch = Stretch::preset_default_split(2, sample_rate as u32);
        Self {
            // Room for a jump's seed (see `render`) or a buffer at top speed.
            input: vec![0.0; 2 * (3 * stretch.input_latency()).max(MAX_RATE as usize * 4096)],
            output: vec![0.0; 2 * 4096],
            mixed: [Premix::new(), Premix::new()],
            active: false,
            read_pos: 0.0,
            expected_pos: 0.0,
            tail: vec![0.0; 2 * 4096],
            declick: (DECLICK_SECONDS * sample_rate).round().max(1.0) as usize,
            looping: None,
            interval: (sample_rate * INTERVAL_SECONDS) as usize,
            last: (1.0, 1.0, 1.0),
            warming: None,
            seeding: None,
            stretch,
        }
    }

    /// Frames of a warming seek's input read a buffer.
    fn seed_pace(frames: usize) -> usize {
        4 * frames
    }

    /// Forgets the audio in flight; the next render starts afresh.
    pub(crate) fn stop(&mut self) {
        self.active = false;
    }

    /// Whether the stretcher holds audio continuing from the last buffer.
    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    /// Gapless playback: the audio fed in ran on past the end of a track
    /// `len` frames long into the next, which is `scale` times as many
    /// frames a second; carries on in the next track's frames.
    pub(crate) fn carry_over(&mut self, len: f64, scale: f64) {
        self.read_pos = (self.read_pos - len) * scale;
        self.expected_pos = (self.expected_pos - len) * scale;
    }

    /// Readies the stretcher to start from rest at `pos`, a few blocks a buffer (see [`WARM_PACE`]): true once it
    /// can [`Self::render`] this buffer on. Until then the deck plays as a record; a deck already rendering is ready.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn warm<F: Frames + ?Sized>(
        &mut self,
        audio: &F,
        pos: f64,
        speed: f64,
        ratio: f64,
        transpose: f64,
        looping: Option<(f64, f64)>,
        frames: usize,
    ) -> bool {
        if self.active {
            return true;
        }
        let step = speed * ratio;
        let tolerance = 4.0 * ratio + 1.0;
        let per_block = 6;
        let pace = (WARM_PACE * per_block * frames).div_ceil(self.interval).max(1);
        let on_course = self.warming.is_some() && (pos - self.expected_pos).abs() < tolerance;
        if !on_course {
            // Where the deck will be in the buffer the blocks are done in.
            let reads = (3 * self.stretch.input_latency() + MAX_RATE as usize * self.interval)
                .div_ceil(Self::seed_pace(frames));
            let calls = self.stretch.seek_warm_steps().div_ceil(pace) + reads + 1;
            let at = pos + step * (frames * (calls - 1)) as f64;
            let wrap = Wrap { looping: looping.filter(|(a, b)| b > a), fade: self.declick as f64 * ratio };
            self.stretch.set_transpose_factor(transpose as f32, None);
            let end = self.seek(audio, at, speed, ratio, &wrap, true);
            self.warming = Some((at, end));
            self.looping = looping;
        }
        self.expected_pos = pos + step * frames as f64;
        // Its input, read through every stem, all at once overran a phone's callback.
        if let Some(s) = self.seeding {
            let wrap = Wrap { looping: looping.filter(|(a, b)| b > a), fade: self.declick as f64 * ratio };
            let n = Self::seed_pace(frames).min(s.seed + s.prime - s.done);
            let sinc = Sinc::at(ratio);
            for (k, at) in (s.done..s.done + n).enumerate() {
                let x =
                    if at < s.seed { s.start + at as f64 * ratio } else { s.prime_at + (at - s.seed) as f64 * ratio };
                if k == 0 || at == s.seed {
                    audio.begin(x);
                    self.mixed.iter_mut().for_each(Premix::clear);
                }
                let f = wrap.read(audio, x, sinc, &mut self.mixed);
                self.input[2 * at] = f[0];
                self.input[2 * at + 1] = f[1];
            }
            self.seeding = Some(Seeding { done: s.done + n, ..s });
            if s.done + n == s.seed + s.prime {
                self.seeding = None;
                let (seeded, primed) = self.input.split_at(s.seed * 2);
                self.stretch.seek_warming(seeded, &primed[..s.prime * 2]);
            }
            return false;
        }
        if !self.stretch.warm(pace) {
            return false;
        }
        // Started where it was told to be (a nudge since is steered out as the stretcher plays).
        let (_, end) = self.warming.take().unwrap_or((pos, self.read_pos));
        self.read_pos = end;
        self.expected_pos = pos;
        self.active = true;
        true
    }

    /// Primes the stretcher so its output starts at `pos`, the input it was fed running to the read position
    /// returned: at once, or for [`Self::warm`] to run a few blocks at a time.
    fn seek<F: Frames + ?Sized>(
        &mut self,
        audio: &F,
        pos: f64,
        speed: f64,
        ratio: f64,
        wrap: &Wrap,
        warm: bool,
    ) -> f64 {
        let step = speed * ratio;
        let in_latency = self.stretch.input_latency() as f64;
        let out_latency = self.stretch.output_latency() as f64;
        // Seek wants a full analysis block (about twice the input
        // latency) and more: with less it starts on silence and the
        // audio cuts in a few tens of milliseconds late.
        let seed = 3 * in_latency as usize;
        let end = pos + out_latency * step + in_latency * ratio;
        // Split computation plays each block from the one before, so
        // the first block after a seek would be silent: seek one block
        // earlier and run that block now, throwing its output away.
        let prime = self.interval;
        let prime_in = ((prime as f64 * speed).round() as usize).min(MAX_RATE as usize * prime);
        let seek_end = end - prime_in as f64 * ratio;
        let start = seek_end - seed as f64 * ratio;
        if warm {
            if self.input.len() < (seed + prime_in) * 2 {
                self.input.resize((seed + prime_in) * 2, 0.0);
            }
            self.seeding = Some(Seeding { start, prime_at: seek_end, seed, prime: prime_in, done: 0 });
            return end;
        }
        self.fill_input(audio, start, ratio, seed, 0, wrap);
        self.stretch.seek(&self.input[..seed * 2], speed);
        self.fill_input(audio, seek_end, ratio, prime_in, 0, wrap);
        if self.output.len() < prime * 2 {
            self.output.resize(prime * 2, 0.0);
        }
        self.stretch.process(&self.input[..prime_in * 2], &mut self.output[..prime * 2]);
        end
    }

    /// Source frames per output frame in the last buffer.
    pub(crate) fn last_step(&self) -> f64 {
        self.last.0 * self.last.1
    }

    /// Renders what the stretcher would play next from `pos`, carrying on
    /// at the last buffer's speed and key, so a deck leaving the stretcher
    /// (a fast nudge, a scratch, reverse) can fade out of it.
    pub(crate) fn render_on<F: Frames + ?Sized>(
        &mut self,
        audio: &F,
        pos: f64,
        looping: Option<(f64, f64)>,
        out: &mut [[f32; 2]],
    ) {
        let (speed, ratio, transpose) = self.last;
        self.render(audio, pos, speed, ratio, transpose, looping, out);
    }

    /// Renders `out.len()` frames of a deck playing forwards from source frame `pos` at `speed` (multiples
    /// of normal speed), shifted by `transpose` (a frequency factor: 1 keeps the original key). `ratio` is
    /// source frames per output frame at normal speed; `looping` is the active loop in source frames.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render<F: Frames + ?Sized>(
        &mut self,
        audio: &F,
        pos: f64,
        speed: f64,
        ratio: f64,
        transpose: f64,
        looping: Option<(f64, f64)>,
        out: &mut [[f32; 2]],
    ) {
        let frames = out.len();
        let step = speed * ratio;
        let in_latency = self.stretch.input_latency() as f64;
        let out_latency = self.stretch.output_latency() as f64;
        // How far ahead of the heard position the next input frame is.
        let lead = (in_latency + out_latency * speed) * ratio;
        // Reads wrap at the loop's end, fading over it as the deck does.
        let wrap = Wrap { looping: looping.filter(|(a, b)| b > a), fade: self.declick as f64 * ratio };
        let tolerance = 4.0 * ratio + 1.0;
        // A loop that starts, ends or changes size leaves the input already
        // fed (which runs ahead of the play position) read the wrong way
        // round its end, so it is fed afresh, like a jump.
        let continuing = self.active
            && looping == self.looping
            && match looping {
                _ if (pos - self.expected_pos).abs() < tolerance => true,
                // The loop wrapped: carry the read position back with it.
                Some((a, b)) if (pos - (self.expected_pos - (b - a))).abs() < tolerance => {
                    self.read_pos -= b - a;
                    true
                }
                _ => false,
            };
        self.stretch.set_transpose_factor(transpose as f32, None);
        let mut fade = 0;
        if !continuing && self.active {
            // A jump: render what would have played next, to fade it out.
            fade = self.declick.min(frames);
            let n_in = ((fade as f64 * speed).round()).clamp(0.0, MAX_RATE * fade as f64) as usize;
            let start = self.read_pos;
            self.fill_input(audio, start, ratio, n_in, 0, &wrap);
            if self.tail.len() < fade * 2 {
                self.tail.resize(fade * 2, 0.0);
            }
            self.stretch.process(&self.input[..n_in * 2], &mut self.tail[..fade * 2]);
        }
        if !continuing {
            self.warming = None;
            self.seeding = None;
            self.read_pos = self.seek(audio, pos, speed, ratio, &wrap, false);
            self.active = true;
        }
        let end = pos + step * frames as f64;
        // Feed the input at the deck's speed, steering towards the read position that keeps the output on the play
        // position. The lead grows and shrinks with the speed, so a sudden nudge would otherwise feed nothing for a few
        // buffers (the stretcher freezes and glitches) or a burst; steering spreads that over a few tenths of a second.
        let natural = speed * frames as f64;
        let wanted = (end + lead - self.read_pos) / ratio;
        let steer = MAX_STEER * natural;
        let n_in =
            (natural + (wanted - natural).clamp(-steer, steer)).round().clamp(0.0, MAX_RATE * frames as f64) as usize;
        let start = self.read_pos;
        self.fill_input(audio, start, ratio, n_in, 0, &wrap);
        self.read_pos += n_in as f64 * ratio;
        if self.output.len() < frames * 2 {
            self.output.resize(frames * 2, 0.0);
        }
        self.stretch.process(&self.input[..n_in * 2], &mut self.output[..frames * 2]);
        for (f, o) in out.iter_mut().enumerate() {
            *o = [self.output[2 * f], self.output[2 * f + 1]];
        }
        let mut declick = Declick::frames(0.0, fade as u32);
        for (f, o) in out[..fade].iter_mut().enumerate() {
            *o = declick.mix(*o, [self.tail[2 * f], self.tail[2 * f + 1]]);
        }
        self.expected_pos = end;
        self.looping = looping;
        self.last = (speed, ratio, transpose);
    }

    /// Reads `n` frames from `start` into the input from frame `at` on.
    fn fill_input<F: Frames + ?Sized>(&mut self, audio: &F, start: f64, ratio: f64, n: usize, at: usize, wrap: &Wrap) {
        if self.input.len() < (at + n) * 2 {
            self.input.resize((at + n) * 2, 0.0);
        }
        audio.begin(start);
        self.mixed.iter_mut().for_each(Premix::clear);
        // Read as finely as a deck playing without the stretcher is, a track at another rate than the output's
        // most of all.
        let sinc = Sinc::at(ratio);
        for k in 0..n {
            let s = wrap.read(audio, start + k as f64 * ratio, sinc, &mut self.mixed);
            self.input[2 * (at + k)] = s[0];
            self.input[2 * (at + k) + 1] = s[1];
        }
    }
}

/// Reads a deck's source through its loop, if any.
struct Wrap {
    looping: Option<(f64, f64)>,
    /// Source frames each lap fades in over, from the audio past the end.
    fade: f64,
}

impl Wrap {
    /// Frame `x` through `sinc` where there is one (as a record where not), the lap read and the one faded from
    /// each mixed into its own of `mixed`.
    fn read<F: Frames + ?Sized>(&self, audio: &F, x: f64, sinc: Option<Sinc>, mixed: &mut [Premix; 2]) -> [f32; 2] {
        let [lap, past] = mixed;
        let at = |m: &mut Premix, x: f64| match sinc {
            Some(sinc) => sinc.read_mixed(audio, m, x),
            None => read(audio, x),
        };
        let Some((a, b)) = self.looping.filter(|&(_, b)| x >= b) else {
            return at(lap, x);
        };
        let len = b - a;
        let wrapped = a + (x - b).rem_euclid(len);
        let new = at(lap, wrapped);
        let into = wrapped - a;
        if into >= self.fade {
            return new;
        }
        crossfade(at(past, wrapped + len), new, (into / self.fade) as f32)
    }
}

/// The frequency factor for a deck: `semitones` of key shift, plus the
/// speed's own pitch change unless key lock holds the key.
pub(crate) fn transpose_factor(semitones: f64, speed: f64, keylock: bool) -> f64 {
    let shift = (semitones / 12.0).exp2();
    if keylock { shift } else { shift * speed }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::Audio;

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn key_lock_reads_a_track_at_another_rate_without_images() {
        // An 18 kHz tone in a 44.1 kHz track fed to the stretcher at 48 kHz: read as a record, its image at
        // 26.1 kHz folds back to 21.9 kHz.
        let tone: Vec<[f32; 2]> =
            (0..60_000).map(|k| [(k as f64 * std::f64::consts::TAU * 18_000.0 / 44_100.0).sin() as f32; 2]).collect();
        let audio = Audio::from_frames(44_100, tone);
        let ratio = 44_100.0 / 48_000.0;
        let mut shifter = KeyShifter::new(48_000.0);
        let wrap = Wrap { looping: None, fade: 1.0 };
        let n = 48_000;
        shifter.fill_input(&audio, 1000.3, ratio, n, 0, &wrap);
        let level = |x: &[f32], hz: f64| {
            let w = std::f64::consts::TAU * hz / 48_000.0;
            let (mut s, mut c) = (0.0, 0.0);
            for (k, &v) in x.iter().enumerate() {
                s += f64::from(v) * (w * k as f64).sin();
                c += f64::from(v) * (w * k as f64).cos();
            }
            20.0 * (2.0 * (s * s + c * c).sqrt() / x.len() as f64).log10()
        };
        let fed: Vec<f32> = shifter.input[..2 * n].iter().step_by(2).copied().collect();
        let record: Vec<f32> = (0..n).map(|k| read(&audio, 1000.3 + k as f64 * ratio)[0]).collect();
        let (tone, image, was) = (level(&fed, 18_000.0), level(&fed, 21_900.0), level(&record, 21_900.0));
        eprintln!("tone {tone:.2} dB, image {image:.1} dB, as a record {was:.1} dB");
        assert!(tone.abs() < 0.1, "{tone}");
        assert!(image < -90.0, "{image}");
        assert!(image < was - 40.0, "{image} against {was}");
    }

    /// The strongest frequency in `x` by a plain DFT scan.
    fn pitch(x: &[f32], sr: f64) -> f64 {
        (100..2000)
            .step_by(2)
            .map(|hz| {
                let w = 2.0 * std::f64::consts::PI * hz as f64 / sr;
                let (mut re, mut im) = (0.0, 0.0);
                for (i, &v) in x.iter().enumerate() {
                    re += v as f64 * (w * i as f64).cos();
                    im += v as f64 * (w * i as f64).sin();
                }
                (hz as f64, re * re + im * im)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
            .0
    }

    fn tone(hz: f64, sr: f64, seconds: f64) -> Audio {
        let n = (sr * seconds) as usize;
        let frames: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let v = (2.0 * std::f64::consts::PI * hz * i as f64 / sr).sin() as f32 * 0.5;
                [v, v]
            })
            .collect();
        Audio::from_frames(sr as u32, frames)
    }

    /// Plays `audio` for `seconds` and returns the last half second, mono.
    fn play(audio: &Audio, speed: f64, transpose: f64, sr: f64) -> Vec<f32> {
        let mut k = KeyShifter::new(sr);
        let mut pos = 0.0;
        let mut out = vec![[0.0f32; 2]; 512];
        let mut all = Vec::new();
        for _ in 0..(sr as usize * 2 / 512) {
            k.render(audio, pos, speed, 1.0, transpose, None, &mut out);
            pos += speed * 512.0;
            all.extend(out.iter().map(|s| s[0]));
        }
        all.split_off(all.len() - sr as usize / 2)
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn output_lines_up_with_the_play_position() {
        // A click one second in must be heard one second in, at any speed.
        let sr = 48_000.0;
        let mut frames = vec![[0.0f32; 2]; sr as usize * 3];
        for f in &mut frames[48_000..48_200] {
            *f = [0.8, 0.8];
        }
        let audio = Audio::from_frames(sr as u32, frames);
        for speed in [1.0, 1.1] {
            let mut k = KeyShifter::new(sr);
            let (mut pos, mut heard) = (0.0, Vec::new());
            let mut out = vec![[0.0f32; 2]; 256];
            while pos < 1.5 * sr {
                k.render(&audio, pos, speed, 1.0, 1.0, None, &mut out);
                for s in &out {
                    heard.push((pos, s[0].abs()));
                    pos += speed;
                }
            }
            let at = heard.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0;
            assert!((at - 48_100.0).abs() < 0.01 * sr, "speed {speed}: click heard at {at}");
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn output_catches_up_with_the_play_position_after_a_nudge() {
        // The speed jumps (a jog nudge) shortly before a click: the click
        // must still be heard where the deck says it is.
        let sr = 48_000.0;
        let mut frames = vec![[0.0f32; 2]; sr as usize * 3];
        for f in &mut frames[48_000..48_200] {
            *f = [0.8, 0.8];
        }
        let audio = Audio::from_frames(sr as u32, frames);
        for (before, after) in [(1.0, 1.3), (1.04, 0.5)] {
            let mut k = KeyShifter::new(sr);
            let (mut pos, mut heard) = (0.0, Vec::new());
            let mut out = vec![[0.0f32; 2]; 256];
            while pos < 1.5 * sr {
                let speed = if pos < 0.5 * sr { before } else { after };
                k.render(&audio, pos, speed, 1.0, 1.0, None, &mut out);
                for s in &out {
                    heard.push((pos, s[0].abs()));
                    pos += speed;
                }
            }
            let at = heard.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0;
            assert!((at - 48_100.0).abs() < 0.01 * sr, "{before} to {after}: click heard at {at}");
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn key_lock_keeps_the_pitch_and_shifts_move_it() {
        let sr = 48_000.0;
        let audio = tone(440.0, sr, 6.0);
        // Faster with key lock: same pitch.
        let p = pitch(&play(&audio, 1.08, transpose_factor(0.0, 1.08, true), sr), sr);
        assert!((p - 440.0).abs() < 8.0, "{p}");
        // Two semitones up: 494 Hz.
        let p = pitch(&play(&audio, 1.0, transpose_factor(2.0, 1.0, true), sr), sr);
        assert!((p - 494.0).abs() < 8.0, "{p}");
        // An octave either way, as far as the key shifts.
        let p = pitch(&play(&audio, 1.0, transpose_factor(12.0, 1.0, true), sr), sr);
        assert!((p - 880.0).abs() < 12.0, "{p}");
        let p = pitch(&play(&audio, 1.0, transpose_factor(-12.0, 1.0, true), sr), sr);
        assert!((p - 220.0).abs() < 6.0, "{p}");
        // Without key lock the speed raises the pitch too.
        let p = pitch(&play(&audio, 1.08, transpose_factor(0.0, 1.08, false), sr), sr);
        assert!((p - 475.0).abs() < 8.0, "{p}");
    }
}
