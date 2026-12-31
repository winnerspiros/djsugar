//! SoundFont 2: presets made of instruments made of sampled zones, the presets' settings added to the instruments'.

use super::{parts, u32_at};
use crate::instrument::region::{Envelope, Looping, Pass, Region, Tone};
use crate::sample::Sample;

/// The generators read, by their numbers in the format.
mod generator {
    pub const START: usize = 0;
    pub const END: usize = 1;
    pub const LOOP_START: usize = 2;
    pub const LOOP_END: usize = 3;
    pub const START_COARSE: usize = 4;
    pub const CUTOFF: usize = 8;
    pub const RESONANCE: usize = 9;
    pub const END_COARSE: usize = 12;
    pub const PAN: usize = 17;
    pub const DELAY: usize = 33;
    pub const ATTACK: usize = 34;
    pub const HOLD: usize = 35;
    pub const DECAY: usize = 36;
    pub const SUSTAIN: usize = 37;
    pub const RELEASE: usize = 38;
    pub const INSTRUMENT: usize = 41;
    pub const KEYS: usize = 43;
    pub const VELOCITIES: usize = 44;
    pub const LOOP_START_COARSE: usize = 45;
    pub const ATTENUATION: usize = 48;
    pub const LOOP_END_COARSE: usize = 50;
    pub const COARSE_TUNE: usize = 51;
    pub const FINE_TUNE: usize = 52;
    pub const SAMPLE: usize = 53;
    pub const MODES: usize = 54;
    pub const SCALE: usize = 56;
    pub const CHOKE: usize = 57;
    pub const ROOT: usize = 58;
    pub const COUNT: usize = 61;
}
use generator as g;

type Zone = [Option<u16>; g::COUNT];

/// The bytes of a SoundFont and where its lists lie in it.
#[derive(Debug)]
pub struct SoundFont<'a> {
    audio: &'a [u8],
    presets: List<'a>,
    preset_zones: Zones<'a>,
    instruments: List<'a>,
    instrument_zones: Zones<'a>,
    samples: List<'a>,
}

/// Records of one length in a row, the last only marking the end.
#[derive(Clone, Copy, Debug)]
struct List<'a> {
    all: &'a [u8],
    each: usize,
}

impl<'a> List<'a> {
    fn len(&self) -> usize {
        (self.all.len() / self.each).saturating_sub(1)
    }

    fn get(&self, i: usize) -> Option<&'a [u8]> {
        self.all.get(i * self.each..(i + 1) * self.each)
    }

    fn word(&self, i: usize, at: usize) -> Option<usize> {
        self.get(i).map(|r| usize::from(word(r, at)))
    }
}

#[derive(Clone, Copy, Debug)]
struct Zones<'a> {
    bags: List<'a>,
    generators: List<'a>,
}

fn word(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn name(b: &[u8]) -> String {
    let end = b[..20].iter().position(|c| *c == 0).unwrap_or(20);
    String::from_utf8_lossy(&b[..end]).trim().to_owned()
}

impl Zones<'_> {
    /// The zones from bag `from` to `to`, each with what the first says for all when it names nothing of its own
    /// (`what` is the generator that would).
    fn read(&self, from: usize, to: usize, what: usize) -> Vec<Zone> {
        let mut all: Zone = [None; g::COUNT];
        let mut out = Vec::new();
        for bag in from..to.min(self.bags.len()) {
            let (Some(a), Some(b)) = (self.bags.word(bag, 0), self.bags.word(bag + 1, 0)) else { break };
            let mut z = all;
            for r in (a..b.min(self.generators.len())).filter_map(|i| self.generators.get(i)) {
                if let Some(v) = z.get_mut(usize::from(word(r, 0))) {
                    *v = Some(word(r, 2));
                }
            }
            match z[what] {
                Some(_) => out.push(z),
                None if bag == from => all = z,
                None => {}
            }
        }
        out
    }
}

fn signed(z: &Zone, k: usize) -> Option<i32> {
    z[k].map(|v| i32::from(v as i16))
}

/// Two ends packed in a word; the wrong way round it holds nothing.
fn range(z: &Zone, k: usize) -> (u8, u8) {
    z[k].map_or((0, 127), |v| ((v & 0xFF).min(127) as u8, (v >> 8).min(127) as u8))
}

impl<'a> SoundFont<'a> {
    pub fn open(file: &'a [u8]) -> Result<Self, String> {
        let not = || "This is not a SoundFont".to_owned();
        if !file.starts_with(b"RIFF") || file.get(8..12) != Some(b"sfbk") {
            return Err(not());
        }
        let list = |kind: &[u8]| {
            parts(&file[12..]).find(|p| p.0 == b"LIST" && p.1.starts_with(kind)).map(|p| &p.1[4..]).ok_or_else(not)
        };
        let (sound, tables) = (list(b"sdta")?, list(b"pdta")?);
        let audio = parts(sound).find(|p| p.0 == b"smpl").ok_or("The SoundFont has no sound in it")?.1;
        let table = |name: &[u8], each: usize| {
            let all = parts(tables).find(|p| p.0 == name).ok_or("The SoundFont is damaged")?.1;
            Ok::<_, String>(List { all, each })
        };
        Ok(Self {
            audio,
            presets: table(b"phdr", 38)?,
            preset_zones: Zones { bags: table(b"pbag", 4)?, generators: table(b"pgen", 4)? },
            instruments: table(b"inst", 22)?,
            instrument_zones: Zones { bags: table(b"ibag", 4)?, generators: table(b"igen", 4)? },
            samples: table(b"shdr", 46)?,
        })
    }

    /// Its presets by bank and number: the place [`SoundFont::load`] takes, and the name.
    pub fn presets(&self) -> Vec<(usize, String)> {
        let mut all: Vec<(u16, u16, usize, String)> = (0..self.presets.len())
            .filter_map(|i| self.presets.get(i).map(|r| (word(r, 22), word(r, 20), i, name(r))))
            .collect();
        all.sort();
        all.into_iter().map(|p| (p.2, p.3)).collect()
    }

    /// Preset `n`'s regions, and the sounds they name by place.
    pub fn load(&self, n: usize) -> (Vec<Region>, Vec<Sample>) {
        let (mut regions, mut sounds) = (Vec::new(), Vec::new());
        let mut taken: Vec<usize> = Vec::new();
        let bags = |l: &List, i: usize, at: usize| l.word(i, at).zip(l.word(i + 1, at)).unwrap_or((0, 0));
        let (from, to) = if n < self.presets.len() { bags(&self.presets, n, 24) } else { (0, 0) };
        for over in self.preset_zones.read(from, to, g::INSTRUMENT) {
            let i = usize::from(over[g::INSTRUMENT].unwrap_or(0));
            if i >= self.instruments.len() {
                continue;
            }
            let (from, to) = bags(&self.instruments, i, 20);
            for z in self.instrument_zones.read(from, to, g::SAMPLE) {
                let s = usize::from(z[g::SAMPLE].unwrap_or(0));
                let Some((r, sound)) = self.region(&z, &over, s) else { continue };
                let place = taken.iter().position(|t| *t == s).unwrap_or_else(|| {
                    taken.push(s);
                    sounds.push(sound());
                    taken.len() - 1
                });
                regions.push(Region { sample: place as u32, ..r });
            }
        }
        (regions, sounds)
    }

    /// The region of instrument zone `z` under preset zone `over`, playing sample `s`, and its sound to make.
    fn region(&self, z: &Zone, over: &Zone, s: usize) -> Option<(Region, impl FnOnce() -> Sample + use<'a>)> {
        let head = self.samples.get(s).filter(|_| s < self.samples.len())?;
        let field = |at: usize| u32_at(head, at).unwrap_or(0) as usize;
        let (start, end, rate) = (field(20), field(24).min(self.audio.len() / 2), field(36));
        if end <= start || !(400..=384_000).contains(&rate) {
            return None;
        }
        let both = |a: (u8, u8), b: (u8, u8)| Some((a.0.max(b.0), a.1.min(b.1))).filter(|r| r.0 <= r.1);
        let keys = both(range(z, g::KEYS), range(over, g::KEYS))?;
        let velocities = both(range(z, g::VELOCITIES), range(over, g::VELOCITIES))?;
        let own = |k: usize, plain: i32| signed(z, k).unwrap_or(plain);
        let sum = |k: usize, plain: i32| own(k, plain) + signed(over, k).unwrap_or(0);
        let ms = |k: usize| (((sum(k, -12_000) as f32) / 1200.0).exp2() * 1000.0).min(100_000.0);
        let moved = |fine: usize, coarse: usize| own(fine, 0) as i64 + 32_768 * own(coarse, 0) as i64;
        let len = (end - start) as i64;
        let place = |at: i64| at.clamp(0, len) as usize;
        let looped = |at: usize, by: i64| place(field(at) as i64 - start as i64 + by);
        let modes = z[g::MODES].unwrap_or(0) & 3;
        let cutoff = sum(g::CUTOFF, 13_500).clamp(1500, 13_500);
        let resonance = (sum(g::RESONANCE, 0) as f32 / 960.0).clamp(0.0, 1.0);
        let r = Region {
            sample: 0,
            from: place(moved(g::START, g::START_COARSE)),
            to: Some(place(len + moved(g::END, g::END_COARSE))),
            keys,
            velocities: (velocities.0.max(1), velocities.1),
            root: signed(z, g::ROOT).filter(|r| (0..=127).contains(r)).map(|r| r as u8).or(Some(head[40].min(127))),
            track: sum(g::SCALE, 100) as f32 / 100.0,
            tune: sum(g::COARSE_TUNE, 0) as f32 + (sum(g::FINE_TUNE, 0) + i32::from(head[41] as i8)) as f32 / 100.0,
            // The hardware the format was made for turns down by less than it says, and every font is made to that.
            gain_db: -0.04 * sum(g::ATTENUATION, 0).clamp(0, 1440) as f32,
            pan: (sum(g::PAN, 0) as f32 / 500.0).clamp(-1.0, 1.0),
            looping: Some([Looping::Off, Looping::Forward, Looping::Off, Looping::Held][usize::from(modes)]),
            loop_frames: Some((
                looped(28, moved(g::LOOP_START, g::LOOP_START_COARSE)),
                looped(32, moved(g::LOOP_END, g::LOOP_END_COARSE)),
            )),
            choke: z[g::CHOKE].unwrap_or(0).min(255) as u8,
            envelope: Some(Envelope {
                delay: if sum(g::DELAY, -12_000) <= -12_000 { 0.0 } else { ms(g::DELAY) },
                attack: ms(g::ATTACK),
                hold: ms(g::HOLD),
                decay: ms(g::DECAY),
                sustain: 10f32.powf(-0.005 * sum(g::SUSTAIN, 0).clamp(0, 1440) as f32),
                release: ms(g::RELEASE).max(5.0),
            }),
            tone: (cutoff < 13_500).then(|| Tone {
                pass: Pass::Low,
                cutoff: (8.176 * (cutoff as f32 / 1200.0).exp2()).min(20_000.0),
                resonance,
            }),
            ..Region::new(0)
        };
        let audio = &self.audio[2 * start..2 * end];
        let sound = move || {
            let (frames, _) = audio.as_chunks::<2>();
            let level = |b: &[u8; 2]| f32::from(i16::from_le_bytes(*b)) / 32_768.0;
            Sample::mono(rate as f32, frames.iter().map(level).collect())
        };
        Some((r, sound))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &[u8], body: &[u8]) -> Vec<u8> {
        let mut v = name.to_vec();
        v.extend((body.len() as u32).to_le_bytes());
        v.extend(body);
        v.resize(v.len() + body.len() % 2, 0);
        v
    }

    fn words(w: &[u16]) -> Vec<u8> {
        w.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn named(name: &str, rest: &[u8]) -> Vec<u8> {
        let mut v = name.as_bytes().to_vec();
        v.resize(20, 0);
        v.extend(rest);
        v
    }

    /// One preset over one instrument of two zones, both on one 100-frame sound.
    fn font() -> Vec<u8> {
        let gens = |g: &[(usize, i16)]| g.iter().flat_map(|&(k, v)| words(&[k as u16, v as u16])).collect::<Vec<u8>>();
        let header = |name: &str, bag: u16| named(name, &[words(&[5, 0, bag]), vec![0; 12]].concat());
        let sound = |name: &str, at: [u32; 5]| {
            let mut v = named(name, &at.iter().flat_map(|a| a.to_le_bytes()).collect::<Vec<u8>>());
            v.extend([57, 10, 0, 0, 1, 0]);
            v
        };
        let tables = [
            part(b"phdr", &[header("Warm keys", 0), header("EOP", 1)].concat()),
            part(b"pbag", &words(&[0, 0, 3, 0])),
            part(b"pgen", &gens(&[(g::KEYS, 0x7F24), (g::COARSE_TUNE, -12), (g::INSTRUMENT, 0), (0, 0)])),
            part(b"inst", &[named("Keys", &words(&[0])), named("EOI", &words(&[3]))].concat()),
            part(b"ibag", &words(&[0, 0, 1, 0, 5, 0, 8, 0])),
            part(
                b"igen",
                &gens(&[
                    (g::RELEASE, 0),
                    (g::KEYS, 0x3B00),
                    (g::MODES, 1),
                    (g::ATTENUATION, 100),
                    (g::SAMPLE, 0),
                    (g::KEYS, 0x7F3C),
                    (g::ROOT, 72),
                    (g::SAMPLE, 0),
                    (0, 0),
                ]),
            ),
            part(b"shdr", &[sound("Tone", [10, 110, 30, 90, 32_000]), sound("EOS", [0; 5])].concat()),
        ];
        let audio: Vec<u8> = (0..160i16).flat_map(|i| (i * 100).to_le_bytes()).collect();
        let body = [
            b"sfbk".to_vec(),
            part(b"LIST", &[b"sdta".to_vec(), part(b"smpl", &audio)].concat()),
            part(b"LIST", &[b"pdta".to_vec(), tables.concat()].concat()),
        ];
        part(b"RIFF", &body.concat())
    }

    #[test]
    fn a_preset_becomes_regions_over_its_sounds() {
        let file = font();
        let f = SoundFont::open(&file).unwrap();
        assert_eq!(f.presets(), [(0, "Warm keys".to_owned())]);
        let (r, s) = f.load(0);
        assert_eq!((r.len(), s.len()), (2, 1), "one sound for both zones");
        assert_eq!((s[0].len(), s[0].rate, s[0].left[0]), (100, 32_000.0, 1000.0 / 32_768.0));
        assert_eq!((r[0].keys, r[1].keys), ((36, 59), (60, 127)), "within the preset's own keys");
        assert_eq!((r[0].root, r[1].root), (Some(57), Some(72)));
        assert_eq!((r[0].looping, r[0].loop_frames), (Some(Looping::Forward), Some((20, 80))));
        assert_eq!(r[1].looping, Some(Looping::Off));
        assert!((r[0].tune + 11.9).abs() < 1e-5 && (r[0].gain_db + 4.0).abs() < 1e-5);
        assert_eq!(r[0].envelope.unwrap().release, 1000.0, "said once for all its zones");
        assert!(f.load(1).0.is_empty() && f.load(99).0.is_empty());
    }

    #[test]
    fn a_damaged_font_never_reads_past_its_end() {
        let file = font();
        assert!(SoundFont::open(b"RIFF").is_err());
        for cut in (0..file.len()).step_by(3) {
            if let Ok(f) = SoundFont::open(&file[..cut]) {
                f.presets();
                f.load(0);
            }
        }
        for at in (12..file.len()).step_by(2) {
            let mut bad = file.clone();
            bad[at] = 0xFF;
            if let Ok(f) = SoundFont::open(&bad) {
                f.presets();
                f.load(0);
            }
        }
    }
}
