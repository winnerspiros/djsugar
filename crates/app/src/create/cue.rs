//! Markers, named parts and the loop kept in the WAV file itself, as its cue points, their labels and its sampler
//! chunk: other audio programs read ours and we read theirs, and samplers play the loop.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// The most markers read from a file, and bytes of their names.
const MOST: usize = 10_000;
const WORDS: u64 = 1 << 20;
/// The longest name kept, in letters.
const NAME: usize = 200;
/// The most chunks looked through for one: a broken file may be made of millions.
const CHUNKS: usize = 4096;

/// Goes to the chunk `id` of a WAV file; its length, and how long the file says it is itself.
pub(super) fn find(f: &mut File, id: &[u8; 4]) -> io::Result<Option<(u32, u32)>> {
    let mut head = [0; 12];
    f.seek(SeekFrom::Start(0))?;
    f.read_exact(&mut head)?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return Ok(None);
    }
    let whole = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    let mut chunk = [0; 8];
    for _ in 0..CHUNKS {
        if f.read_exact(&mut chunk).is_err() {
            break;
        }
        let len = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        if &chunk[..4] == id {
            return Ok(Some((len, whole)));
        }
        f.seek(SeekFrom::Current(i64::from(len) + i64::from(len % 2)))?;
    }
    Ok(None)
}

/// A loop's first frame and the one after its last, and the key the sound is at its own pitch on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Looped {
    pub span: std::ops::Range<usize>,
    pub root: u8,
}

/// A stretch of a sound with a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub span: std::ops::Range<usize>,
    pub name: String,
}

/// All that is marked in a sound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cues {
    /// Frames, in order, each once.
    pub marks: Vec<usize>,
    /// The names of the marks that have one, by their frame.
    pub names: BTreeMap<usize, String>,
    /// In order of where they start.
    pub parts: Vec<Part>,
    pub looped: Option<Looped>,
}

/// A chunk of a WAV file: its id, its length and `body`, made even.
fn chunk(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
    out.extend(id);
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
}

fn words(all: impl IntoIterator<Item = u32>) -> Vec<u8> {
    all.into_iter().flat_map(u32::to_le_bytes).collect()
}

/// Adds what is marked to the end of a WAV file just written.
pub fn write(path: &Path, cues: &Cues) -> io::Result<()> {
    if cues.marks.is_empty() && cues.parts.is_empty() && cues.looped.is_none() {
        return Ok(());
    }
    let mut f = File::options().read(true).write(true).open(path)?;
    let Some((_, whole)) = find(&mut f, b"data")? else { return Err(io::ErrorKind::InvalidData.into()) };
    let mut out = Vec::new();
    if f.metadata()?.len() % 2 == 1 {
        out.push(0);
    }
    // Each point's frame, how long it is (nothing for a mark) and its name; numbered from 1.
    let marks = cues.marks.iter().map(|m| (*m, 0, cues.names.get(m).map_or("", String::as_str)));
    let parts = cues.parts.iter().map(|p| (p.span.start, p.span.len(), p.name.as_str()));
    let points: Vec<(usize, usize, &str)> = marks.chain(parts).collect();
    if !points.is_empty() {
        let data = u32::from_le_bytes(*b"data");
        let each = points.iter().zip(1..).flat_map(|(p, i)| [i, p.0 as u32, data, 0, 0, p.0 as u32]);
        chunk(&mut out, b"cue ", &words([points.len() as u32].into_iter().chain(each)));
        let mut told = b"adtl".to_vec();
        for (&(_, len, name), i) in points.iter().zip(1..) {
            if !name.is_empty() {
                let mut body = words([i]);
                body.extend(name.bytes().chain([0]));
                chunk(&mut told, b"labl", &body);
            }
            if len > 0 {
                // A region: its length, what it is for, and four halves of country and language left open.
                chunk(&mut told, b"ltxt", &words([i, len as u32, u32::from_le_bytes(*b"rgn "), 0, 0]));
            }
        }
        if told.len() > 4 {
            chunk(&mut out, b"LIST", &told);
        }
    }
    if let Some(l) = &cues.looped {
        // Seven words on the sampler (the third a frame's length, which readers take from the format), how many
        // loops and no more after, then the loop: forward, its last frame inside it, for ever.
        let (from, last) = (l.span.start as u32, l.span.end.saturating_sub(1) as u32);
        chunk(&mut out, b"smpl", &words([0, 0, 0, l.root.into(), 0, 0, 0, 1, 0, 0, 0, from, last, 0, 0]));
    }
    f.seek(SeekFrom::End(0))?;
    f.write_all(&out)?;
    f.seek(SeekFrom::Start(4))?;
    f.write_all(&whole.saturating_add(out.len() as u32).to_le_bytes())
}

/// The loop in a WAV file; none in any other file, or one with only the sampler's own words.
pub fn looped(path: &Path) -> Option<Looped> {
    let mut f = File::open(path).ok()?;
    find(&mut f, b"smpl").ok()??;
    let mut b = [0; 60];
    f.read_exact(&mut b).ok()?;
    let word = |i: usize| u32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
    let (from, last) = (word(11) as usize, word(12) as usize);
    let root = u8::try_from(word(3)).ok().filter(|k| (1..128).contains(k)).unwrap_or(60);
    (word(7) > 0 && last > from).then(|| Looped { span: from..last.saturating_add(1), root })
}

/// The markers in a WAV file, in order, for a sound to be cut at: where its parts start when it has only those.
/// None in any other file.
pub fn read(path: &Path) -> Vec<usize> {
    let mut all = cues(path);
    // One on the very start parts nothing.
    all.marks.retain(|m| *m > 0);
    if all.marks.is_empty() {
        all.marks = all.parts.iter().map(|p| p.span.start).filter(|m| *m > 0).collect();
        all.marks.dedup();
    }
    all.marks
}

/// All that is marked in a WAV file; nothing in any other file.
pub fn cues(path: &Path) -> Cues {
    let mut all = marked(path).unwrap_or_default();
    all.looped = looped(path);
    all
}

fn marked(path: &Path) -> io::Result<Cues> {
    let mut f = File::open(path)?;
    let Some((len, _)) = find(&mut f, b"cue ")? else { return Ok(Cues::default()) };
    let mut body = Vec::new();
    (&mut f).take(u64::from(len).min(4 + 24 * MOST as u64)).read_to_end(&mut body)?;
    let word = |b: &[u8], i: usize| b.get(i * 4..i * 4 + 4).map_or(0, |w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
    // Each point by its number: its frame, length and name.
    let points = body.get(4..).unwrap_or_default().as_chunks::<24>().0;
    let mut points: BTreeMap<u32, (usize, usize, String)> =
        points.iter().map(|p| (word(p, 0), (word(p, 5) as usize, 0, String::new()))).collect();
    if let Some(len) = find_list(&mut f)? {
        let mut told = Vec::new();
        f.take(u64::from(len).min(WORDS)).read_to_end(&mut told)?;
        let mut rest = told.as_slice();
        while let Some((head, after)) = rest.split_at_checked(8) {
            let len = word(head, 1) as usize;
            let own = &after[..len.min(after.len())];
            if let Some(p) = points.get_mut(&word(own, 0)) {
                match &head[..4] {
                    b"labl" => {
                        let text = own.get(4..).unwrap_or_default();
                        let text = text.split(|b| *b == 0).next().unwrap_or_default();
                        // Older Windows programs write one byte a letter; what is not UTF-8 is read as that.
                        let text = std::str::from_utf8(text)
                            .map_or_else(|_| text.iter().map(|b| char::from(*b)).collect(), str::to_owned);
                        p.2 = text.trim().chars().take(NAME).collect();
                    }
                    b"ltxt" => p.1 = word(own, 1) as usize,
                    _ => {}
                }
            }
            rest = after.get(len.saturating_add(len % 2)..).unwrap_or_default();
        }
    }
    let mut all = Cues::default();
    for (at, len, name) in points.into_values() {
        if len > 0 {
            all.parts.push(Part { span: at..at.saturating_add(len), name });
            continue;
        }
        all.marks.push(at);
        if !name.is_empty() {
            all.names.insert(at, name);
        }
    }
    all.marks.sort_unstable();
    all.marks.dedup();
    all.parts.sort_by_key(|p| (p.span.start, p.span.end));
    Ok(all)
}

/// Goes to the names in a WAV file, past the word that says that is what its list holds.
fn find_list(f: &mut File) -> io::Result<Option<u32>> {
    f.seek(SeekFrom::Start(12))?;
    let mut head = [0; 12];
    for _ in 0..CHUNKS {
        if f.read_exact(&mut head).is_err() {
            break;
        }
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        if &head[..4] == b"LIST" && &head[8..] == b"adtl" {
            return Ok(Some(len.saturating_sub(4)));
        }
        f.seek(SeekFrom::Current(i64::from(len) + i64::from(len % 2) - 4))?;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_engine::audio_out::{AudioFormat, write_file};

    #[test]
    fn markers_go_into_the_file_and_come_back_and_the_sound_still_plays() {
        let path = std::env::temp_dir().join(format!("create-cue-{}.wav", std::process::id()));
        for bits in [24, 32] {
            write_file(&path, AudioFormat::Wav(bits), 48_000, &[0.25; 2_001 * 2]).unwrap();
            assert!(read(&path).is_empty() && looped(&path).is_none());
            let l = Looped { span: 100..1_900, root: 57 };
            let part = |span, name: &str| Part { span, name: name.into() };
            let all = Cues {
                marks: vec![0, 10, 700, 2_000],
                names: BTreeMap::from([
                    (0, "In".into()),
                    (700, "Drop it".into()),
                    (2_000, "\u{39a}\u{3ad}\u{3bb}\u{3b1}".into()),
                ]),
                parts: vec![part(0..900, "Verse"), part(900..1_500, "")],
                looped: Some(l),
            };
            write(&path, &all).unwrap();
            assert_eq!(cues(&path), all);
            assert_eq!(read(&path), [10, 700, 2_000]);
            let back = sugar_decode::file(&path).unwrap();
            assert_eq!((back.rate, back.frames.len()), (48_000, 2_001));
            let size = std::fs::metadata(&path).unwrap().len();
            let mut head = [0; 8];
            File::open(&path).unwrap().read_exact(&mut head).unwrap();
            assert_eq!(u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]])), size - 8);
        }
        write_file(&path, AudioFormat::Wav(24), 48_000, &[0.25; 2_001 * 2]).unwrap();
        let parts = vec![Part { span: 5..90, name: "A".into() }, Part { span: 90..200, name: "B".into() }];
        write(&path, &Cues { parts, ..Cues::default() }).unwrap();
        assert_eq!(read(&path), [5, 90], "cut where its parts start");
        // A name as an older Windows program writes it.
        write_file(&path, AudioFormat::Wav(24), 48_000, &[0.25; 200]).unwrap();
        let names = BTreeMap::from([(5, "Refrao".into())]);
        write(&path, &Cues { marks: vec![5], names, ..Cues::default() }).unwrap();
        let mut b = std::fs::read(&path).unwrap();
        let at = b.windows(6).position(|w| w == b"Refrao").unwrap();
        b[at + 4] = 0xe3;
        std::fs::write(&path, b).unwrap();
        assert_eq!(cues(&path).names, BTreeMap::from([(5, "Refr\u{e3}o".into())]));
        std::fs::write(&path, b"RIFFnot a wave").unwrap();
        assert!(read(&path).is_empty() && cues(&path) == Cues::default());
        let _ = std::fs::remove_file(&path);
    }
}
