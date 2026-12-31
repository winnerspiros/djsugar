//! Markers kept in the WAV file itself, as its cue points: other audio programs read ours and we read theirs.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// The most markers read from a file.
const MOST: usize = 10_000;

/// Goes to the chunk `id` of a WAV file; its length, and how long the file says it is itself.
fn find(f: &mut File, id: &[u8; 4]) -> io::Result<Option<(u32, u32)>> {
    let mut head = [0; 12];
    f.seek(SeekFrom::Start(0))?;
    f.read_exact(&mut head)?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return Ok(None);
    }
    let whole = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    let mut chunk = [0; 8];
    while f.read_exact(&mut chunk).is_ok() {
        let len = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        if &chunk[..4] == id {
            return Ok(Some((len, whole)));
        }
        f.seek(SeekFrom::Current(i64::from(len) + i64::from(len % 2)))?;
    }
    Ok(None)
}

/// Adds `marks` (frames, in order) to the end of a WAV file just written.
pub fn write(path: &Path, marks: &[usize]) -> io::Result<()> {
    if marks.is_empty() {
        return Ok(());
    }
    let mut f = File::options().read(true).write(true).open(path)?;
    let Some((_, whole)) = find(&mut f, b"data")? else { return Err(io::ErrorKind::InvalidData.into()) };
    let mut out = Vec::with_capacity(13 + marks.len() * 24);
    if f.metadata()?.len() % 2 == 1 {
        out.push(0);
    }
    out.extend(b"cue ");
    out.extend((4 + 24 * marks.len() as u32).to_le_bytes());
    out.extend((marks.len() as u32).to_le_bytes());
    for (i, &m) in marks.iter().enumerate() {
        let at = (m as u32).to_le_bytes();
        out.extend((i as u32 + 1).to_le_bytes());
        out.extend(at);
        out.extend(b"data");
        out.extend([0; 8]);
        out.extend(at);
    }
    f.seek(SeekFrom::End(0))?;
    f.write_all(&out)?;
    f.seek(SeekFrom::Start(4))?;
    f.write_all(&whole.saturating_add(out.len() as u32).to_le_bytes())
}

/// The markers in a WAV file, in order; none in any other file.
pub fn read(path: &Path) -> Vec<usize> {
    let got = || -> io::Result<Vec<usize>> {
        let mut f = File::open(path)?;
        let Some((len, _)) = find(&mut f, b"cue ")? else { return Ok(Vec::new()) };
        let mut body = Vec::new();
        f.take(u64::from(len).min(4 + 24 * MOST as u64)).read_to_end(&mut body)?;
        let points = body.get(4..).unwrap_or_default().as_chunks::<24>().0;
        Ok(points.iter().map(|p| u32::from_le_bytes([p[20], p[21], p[22], p[23]]) as usize).collect())
    };
    let mut marks = got().unwrap_or_default();
    marks.sort_unstable();
    marks.dedup();
    marks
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
            assert!(read(&path).is_empty());
            write(&path, &[10, 700, 2_000]).unwrap();
            assert_eq!(read(&path), [10, 700, 2_000]);
            let back = sugar_decode::file(&path).unwrap();
            assert_eq!((back.rate, back.frames.len()), (48_000, 2_001));
            let size = std::fs::metadata(&path).unwrap().len();
            let mut head = [0; 8];
            File::open(&path).unwrap().read_exact(&mut head).unwrap();
            assert_eq!(u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]])), size - 8);
        }
        std::fs::write(&path, b"RIFFnot a wave").unwrap();
        assert!(read(&path).is_empty());
        let _ = std::fs::remove_file(&path);
    }
}
