//! The program written to a video file as it plays: each frame a JPEG in an AVI file (Motion JPEG), which every
//! common player and editor opens, at a steady rate whatever the screens' own rates are.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use super::Frame;
use super::jpeg::Encoder;

/// The most a plain AVI file holds; the recording stops there.
const MOST: u64 = 1 << 30;

#[derive(Debug)]
pub struct Recorder {
    out: BufWriter<File>,
    fps: u32,
    size: Option<(u32, u32)>,
    jpeg: Encoder,
    /// Each frame's place from the `movi` list's start and its length, for the index.
    index: Vec<(u32, u32)>,
    /// Bytes of frame chunks written, their headers and padding with them.
    bytes: u32,
    next: Option<Instant>,
    sized: Frame,
    /// The bytes of the last frame, written again where the program came late.
    last: Vec<u8>,
}

fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

impl Recorder {
    pub fn create(path: &Path, fps: u32) -> std::io::Result<Self> {
        let mut out = BufWriter::new(File::create(path)?);
        out.write_all(&[0; HEAD])?;
        Ok(Self {
            out,
            fps: fps.clamp(1, 60),
            size: None,
            jpeg: Encoder::new(85),
            index: Vec::new(),
            bytes: 0,
            next: None,
            sized: Frame::default(),
            last: Vec::new(),
        })
    }

    /// Frames written so far.
    pub fn frames(&self) -> usize {
        self.index.len()
    }

    /// Takes the program's picture at `now`: written once per frame of the file's rate, again for each frame
    /// missed, so the file keeps time with the music.
    pub fn add(&mut self, f: &Frame, now: Instant) {
        if f.w == 0 || u64::from(self.bytes) > MOST {
            return;
        }
        let every = Duration::from_secs(1) / self.fps;
        let due = *self.next.get_or_insert(now);
        if now < due {
            return;
        }
        let (w, h) = *self.size.get_or_insert((f.w & !1, f.h & !1));
        self.sized.fit(w.max(2), h.max(2));
        for y in 0..self.sized.h {
            for x in 0..self.sized.w {
                let c = f.get(x * f.w / self.sized.w, y * f.h / self.sized.h);
                self.sized.set(x, y, c);
            }
        }
        let missed = ((now - due).as_secs_f32() * self.fps as f32) as usize;
        for _ in 0..missed.min(self.fps as usize) {
            self.chunk(None);
        }
        self.chunk(Some(()));
        self.next = Some(due + every * (missed as u32 + 1));
    }

    /// Writes a frame chunk: the new picture, or the last again.
    fn chunk(&mut self, new: Option<()>) {
        if new.is_some() {
            let s = &self.sized;
            self.last = self.jpeg.encode(&s.px, s.w, s.h).to_vec();
        }
        if self.last.is_empty() {
            return;
        }
        let n = self.last.len() as u32;
        let pad = n % 2;
        let ok = self.out.write_all(b"00dc").and(self.out.write_all(&le32(n))).and(self.out.write_all(&self.last));
        if ok.and(self.out.write_all(&[0; 1][..pad as usize])).is_ok() {
            self.index.push((4 + self.bytes, n));
            self.bytes += 8 + n + pad;
        }
    }

    /// Writes the index and the headers now the frames are known: the file then plays.
    pub fn finish(mut self) -> std::io::Result<()> {
        self.out.write_all(b"idx1")?;
        self.out.write_all(&le32(16 * self.index.len() as u32))?;
        for &(at, n) in &self.index {
            self.out.write_all(b"00dc")?;
            self.out.write_all(&le32(0x10))?;
            self.out.write_all(&le32(at))?;
            self.out.write_all(&le32(n))?;
        }
        let end = self.out.stream_position()?;
        let (w, h) = self.size.unwrap_or((2, 2));
        let head = header(self.fps, (w, h), self.index.len() as u32, end as u32 - 8, 4 + self.bytes);
        self.out.seek(SeekFrom::Start(0))?;
        self.out.write_all(&head)?;
        self.out.flush()
    }
}

/// Bytes before the first frame: the RIFF and header lists and the `movi` list's own header.
const HEAD: usize = 12 + 8 + 4 + 64 + 12 + 64 + 48 + 12;

fn header(fps: u32, (w, h): (u32, u32), frames: u32, riff: u32, movi: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(HEAD);
    let mut put = |bytes: &[u8]| b.extend_from_slice(bytes);
    put(b"RIFF");
    put(&le32(riff));
    put(b"AVI LIST");
    put(&le32(4 + 64 + 12 + 64 + 48));
    put(b"hdrlavih");
    put(&le32(56));
    for v in [1_000_000 / fps, 0, 0, 0x10, frames, 0, 1, 0, w, h, 0, 0, 0, 0] {
        put(&le32(v));
    }
    put(b"LIST");
    put(&le32(4 + 64 + 48));
    put(b"strlstrh");
    put(&le32(56));
    put(b"vidsMJPG");
    for v in [0, 0, 0, 1, fps, 0, frames, 0, u32::MAX, 0, 0, (h << 16) | w] {
        put(&le32(v));
    }
    put(b"strf");
    put(&le32(40));
    for v in [40, w, h, 1 | (24 << 16)] {
        put(&le32(v));
    }
    put(b"MJPG");
    for v in [w * h * 3, 0, 0, 0, 0] {
        put(&le32(v));
    }
    put(b"LIST");
    put(&le32(movi));
    put(b"movi");
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], i: usize) -> u32 {
        u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
    }

    #[test]
    fn a_recording_is_a_whole_avi_file_with_each_frame_indexed() {
        let path = std::env::temp_dir().join(format!("djsugar-record-{}.avi", std::process::id()));
        let mut r = Recorder::create(&path, 10).expect("made");
        let mut f = Frame::new(32, 18);
        f.clear([200, 30, 30]);
        let t = Instant::now();
        r.add(&f, t);
        r.add(&f, t + Duration::from_millis(20));
        r.add(&f, t + Duration::from_millis(100));
        assert_eq!(r.frames(), 2, "the second came before its turn");
        r.finish().expect("finished");
        let b = std::fs::read(&path).expect("read");
        let _ = std::fs::remove_file(&path);
        assert_eq!((&b[..4], &b[8..12]), (&b"RIFF"[..], &b"AVI "[..]));
        assert_eq!(u32_at(&b, 4) as usize, b.len() - 8, "the RIFF size is the file's");
        assert_eq!(u32_at(&b, 12 + 8 + 4 + 8 + 16), 2, "two frames in the main header");
        assert_eq!(&b[HEAD - 4..HEAD], b"movi");
        let movi = u32_at(&b, HEAD - 8) as usize;
        assert_eq!(&b[HEAD - 4 + movi..HEAD + movi], b"idx1", "the index follows the frames");
        assert_eq!(&b[HEAD..HEAD + 4], b"00dc");
        assert_eq!(&b[HEAD + 8..HEAD + 10], [0xff, 0xd8], "each frame is a JPEG");
    }

    #[test]
    fn a_late_program_has_its_last_frame_written_again_to_keep_time() {
        let path = std::env::temp_dir().join(format!("djsugar-record-late-{}.avi", std::process::id()));
        let mut r = Recorder::create(&path, 10).expect("made");
        let f = Frame::new(8, 8);
        let t = Instant::now();
        r.add(&f, t);
        r.add(&f, t + Duration::from_millis(400));
        assert_eq!(r.frames(), 5, "0.4 s at ten a second is four frames after the first");
        r.finish().expect("finished");
        let _ = std::fs::remove_file(&path);
    }
}
