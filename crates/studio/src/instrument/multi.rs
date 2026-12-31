//! Multi-samples read from files: SFZ text, SoundFonts, and folders whose file names say each one's note. Each
//! becomes regions for the sampler; what they name is decoded by the app.

mod names;
mod sf2;
mod sfz;

pub use names::{from_names, key_in};
pub use sf2::SoundFont;
pub use sfz::from_sfz;

use super::region::Region;

/// A multi-sample whose sounds are files: each region's `sample` is a place in `files`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Multi {
    pub regions: Vec<Region>,
    /// As the regions' file names them, from its own folder.
    pub files: Vec<String>,
}

/// The key of a note's name: C4 is 60, sharps and flats either way, octaves from -1.
pub(crate) fn key_named(name: &str) -> Option<u8> {
    let mut c = name.chars();
    let step = match c.next()?.to_ascii_lowercase() {
        'c' => 0,
        'd' => 2,
        'e' => 4,
        'f' => 5,
        'g' => 7,
        'a' => 9,
        'b' => 11,
        _ => return None,
    };
    let rest = c.as_str();
    let (bend, rest) = match rest.chars().next()? {
        '#' | 's' => (1, &rest[1..]),
        'b' => (-1, &rest[1..]),
        _ => (0, rest),
    };
    if rest.is_empty() || rest.len() > 2 {
        return None;
    }
    let octave: i32 = rest.parse().ok().filter(|o| (-1..=9).contains(o))?;
    u8::try_from((octave + 1) * 12 + step + bend).ok().filter(|k| *k <= 127)
}

/// What a WAV file says of itself for samplers: the key it was played at and the frames it loops over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub root: Option<u8>,
    pub looped: Option<(usize, usize)>,
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The parts of a RIFF file or list: each one's name and what it holds.
fn parts(mut b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let (name, len) = (b.get(..4)?, u32_at(b, 4)? as usize);
        let body = &b[8..];
        let held = &body[..len.min(body.len())];
        b = body.get(len + len % 2..).unwrap_or(&[]);
        Some((name, held))
    })
}

/// The marks in a WAV file's bytes.
pub fn wav_marks(file: &[u8]) -> Marks {
    let wave = file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WAVE");
    let Some(body) = file.get(12..).filter(|_| wave) else { return Marks::default() };
    let Some((_, s)) = parts(body).find(|p| p.0 == b"smpl") else { return Marks::default() };
    let root = u32_at(s, 12).and_then(|k| u8::try_from(k).ok()).filter(|k| (1..=127).contains(k));
    let looped = u32_at(s, 28).filter(|n| *n > 0).and_then(|_| {
        let (a, b) = (u32_at(s, 44)? as usize, u32_at(s, 48)? as usize);
        // Its last frame is in the loop.
        (b > a).then_some((a, b + 1))
    });
    Marks { root, looped }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_read_from_their_names() {
        assert_eq!(
            [key_named("C4"), key_named("f#3"), key_named("Bb-1"), key_named("G9")],
            [Some(60), Some(54), Some(10), Some(127)]
        );
        assert_eq!([key_named("H2"), key_named("C"), key_named("Cb-1"), key_named("G#9"), key_named("")], [None; 5]);
    }

    #[test]
    fn a_wavs_loop_and_root_are_found() {
        let mut smpl = vec![0u8; 60];
        smpl[12] = 48;
        smpl[28] = 1;
        smpl[44..48].copy_from_slice(&100u32.to_le_bytes());
        smpl[48..52].copy_from_slice(&299u32.to_le_bytes());
        let mut file = b"RIFF\0\0\0\0WAVEdata\x03\0\0\0abc\0smpl".to_vec();
        file.extend((smpl.len() as u32).to_le_bytes());
        file.extend(&smpl);
        assert_eq!(wav_marks(&file), Marks { root: Some(48), looped: Some((100, 300)) });
        for cut in 0..file.len() {
            wav_marks(&file[..cut]);
        }
        assert_eq!(wav_marks(b"OggS"), Marks::default());
    }
}
