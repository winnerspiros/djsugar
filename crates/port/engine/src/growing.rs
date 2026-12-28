//! A file that is still being written, read as if it were whole: a read
//! past what has arrived waits for more. For hearing a download before it
//! finishes.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use symphonia::core::io::MediaSource;

/// How long a read waits for bytes that don't come before it calls it the
/// end of the file.
const STALL: Duration = Duration::from_secs(60);
/// How often a waiting read looks again.
const POLL: Duration = Duration::from_millis(50);

/// A file growing to `size` bytes, front to back.
pub struct GrowingFile {
    file: File,
    size: u64,
    pos: u64,
    /// Whether anyone still wants the bytes: once not, reads end at once.
    wanted: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Where the bytes in from a place on end, when the writer says; else the file's length.
    told: Option<Arc<dyn Fn(u64) -> u64 + Send + Sync>>,
    stall: Duration,
    /// Whether a reader may seek in it: see [`GrowingFile::front_only`].
    seekable: bool,
    /// A FLAC's head without its pictures and padding, read in place of the file's bytes before `skip`.
    head: Vec<u8>,
    skip: u64,
}

impl GrowingFile {
    /// Opens `path`, which will hold `size` bytes once it's whole. The file
    /// stays readable when the writer moves it once it's done.
    pub fn open(path: &Path, size: u64, wanted: Arc<dyn Fn() -> bool + Send + Sync>) -> io::Result<GrowingFile> {
        Ok(GrowingFile {
            file: File::open(path)?,
            size,
            pos: 0,
            wanted,
            told: None,
            stall: STALL,
            seekable: true,
            head: Vec::new(),
            skip: 0,
        })
    }

    /// As [`GrowingFile::open`], for a file written in pieces at once at full length from the start: `arrived` says
    /// where the bytes in from a place on end.
    pub fn open_told(
        path: &Path,
        size: u64,
        arrived: Arc<dyn Fn(u64) -> u64 + Send + Sync>,
        wanted: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> io::Result<GrowingFile> {
        Ok(GrowingFile {
            file: File::open(path)?,
            size,
            pos: 0,
            wanted,
            told: Some(arrived),
            stall: STALL,
            seekable: true,
            head: Vec::new(),
            skip: 0,
        })
    }

    /// Whether the file is WebM (Matroska), by its first bytes, waiting for them: read seekable, its reader
    /// follows the head's index to the cues at the very end before giving any sound, and a song read while it
    /// comes would wait for all of it.
    pub fn is_webm(&mut self) -> bool {
        let mut magic = [0; 4];
        let read = self.read_exact(&mut magic).is_ok();
        self.pos = 0;
        read && magic == [0x1a, 0x45, 0xdf, 0xa3]
    }

    /// Reads a FLAC as if its pictures and padding were not there, jumping past them: the sound's first frames
    /// are then asked for at once rather than after megabytes of cover. Leaves any other file as it is.
    pub fn skip_flac_art(&mut self) {
        let head = self.flac_head();
        self.pos = 0;
        if let Some((head, skip)) = head.filter(|(h, s)| (h.len() as u64) < *s) {
            (self.head, self.skip) = (head, skip);
        }
    }

    /// The head kept and where the frames begin, by the blocks' headers; None for no FLAC.
    fn flac_head(&mut self) -> Option<(Vec<u8>, u64)> {
        let mut at = 4;
        let mut head = b"fLaC".to_vec();
        let mut magic = [0; 4];
        self.read_exact(&mut magic).ok().filter(|_| &magic == b"fLaC")?;
        let mut last_kept = None;
        loop {
            let mut h = [0; 4];
            self.pos = at;
            self.read_exact(&mut h).ok()?;
            let len = u64::from(u32::from_be_bytes([0, h[1], h[2], h[3]]));
            // 1 is padding, 6 a picture; any other block but STREAMINFO and SEEKTABLE above 64 kB goes too.
            let kind = h[0] & 0x7f;
            if matches!(kind, 0 | 3) || !matches!(kind, 1 | 6) && len <= 1 << 16 {
                last_kept = Some(head.len());
                head.extend_from_slice(&[h[0] & 0x7f, h[1], h[2], h[3]]);
                let from = head.len();
                head.resize(from + len as usize, 0);
                self.read_exact(&mut head[from..]).ok()?;
            }
            at += 4 + len;
            if h[0] & 0x80 != 0 {
                head[last_kept?] |= 0x80;
                return Some((head, at));
            }
        }
    }

    /// Where in the file a place read lies.
    fn real(&self, pos: u64) -> u64 {
        if self.head.is_empty() {
            pos
        } else {
            pos - self.head.len() as u64 + self.skip
        }
    }

    /// The length read, less what is jumped.
    fn len(&self, size: u64) -> u64 {
        if self.head.is_empty() {
            size
        } else {
            size - self.skip + self.head.len() as u64
        }
    }

    /// Says it is read front to back only, as it comes.
    pub fn front_only(&mut self) {
        self.seekable = false;
    }

    /// How many bytes have arrived.
    fn arrived(&self) -> u64 {
        if let Some(told) = &self.told {
            return told(self.real(self.pos)).min(self.size);
        }
        self.file.metadata().map_or(0, |m| m.len())
    }
}

impl Read for GrowingFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if let Some(rest) = self.head.get(self.pos as usize..).filter(|r| !r.is_empty()) {
            let n = rest.len().min(buf.len());
            buf[..n].copy_from_slice(&rest[..n]);
            self.pos += n as u64;
            return Ok(n);
        }
        let mut since = Instant::now();
        let mut seen = self.arrived();
        loop {
            // A writer that wrote more than it said: read it all.
            let (end, at) = (self.size.max(seen), self.real(self.pos));
            if at >= end {
                return Ok(0);
            }
            if seen > at {
                self.file.seek(SeekFrom::Start(at))?;
                let room = (seen - at).min(buf.len() as u64) as usize;
                let n = self.file.read(&mut buf[..room])?;
                self.pos += n as u64;
                return Ok(n);
            }
            if !(self.wanted)() || since.elapsed() >= self.stall {
                return Ok(0);
            }
            std::thread::sleep(POLL);
            let now = self.arrived();
            if now > seen {
                seen = now;
                since = Instant::now();
            }
        }
    }
}

impl Seek for GrowingFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.len(self.size.max(self.arrived())).checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        let pos = pos.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before 0"))?;
        self.pos = pos;
        Ok(pos)
    }
}

impl MediaSource for GrowingFile {
    fn is_seekable(&self) -> bool {
        self.seekable
    }
    /// None for a file whose length is not known while it comes (`u64::MAX`): a reader that knows a length
    /// samples the file at its quarters, which waits for the bytes there.
    fn byte_len(&self) -> Option<u64> {
        (self.size != u64::MAX).then(|| self.len(self.size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_webm_still_coming_is_read_front_to_back() {
        // As in the owner's log: read seekable, the WebM's reader went to its cues at the end, and the song was
        // heard only once all of it was in.
        let dir = std::env::temp_dir().join(format!("djsugar-growing-webm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (webm, wav) = (dir.join("a.webm.part"), dir.join("b.wav.part"));
        std::fs::write(&webm, [0x1a, 0x45, 0xdf, 0xa3, 1, 2]).unwrap();
        std::fs::write(&wav, b"RIFF..").unwrap();
        let mut file = GrowingFile::open(&webm, 6, Arc::new(|| true)).unwrap();
        assert!(file.is_webm());
        let mut all = Vec::new();
        file.read_to_end(&mut all).unwrap();
        assert_eq!(all.len(), 6, "read from its start after the look");
        file.front_only();
        assert!(!file.is_seekable());
        let mut other = GrowingFile::open(&wav, 6, Arc::new(|| true)).unwrap();
        assert!(!other.is_webm() && other.is_seekable());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn waits_for_bytes_to_arrive() {
        let dir = std::env::temp_dir().join(format!("djsugar-growing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("song.mp3");
        let mut writer = File::create(&path).unwrap();
        writer.write_all(b"abc").unwrap();
        let mut file = GrowingFile::open(&path, 6, Arc::new(|| true)).unwrap();
        assert_eq!(file.byte_len(), Some(6));
        let feeder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            writer.write_all(b"def").unwrap();
        });
        let mut all = Vec::new();
        file.read_to_end(&mut all).unwrap();
        feeder.join().unwrap();
        assert_eq!(all, b"abcdef");
        assert_eq!(file.seek(SeekFrom::End(-2)).unwrap(), 4);
        let mut two = [0; 2];
        file.read_exact(&mut two).unwrap();
        assert_eq!(&two, b"ef");

        // Nobody wants the rest: the read ends instead of waiting.
        let wanted = Arc::new(AtomicBool::new(true));
        let w = wanted.clone();
        let mut file = GrowingFile::open(&path, 100, Arc::new(move || w.load(Ordering::Relaxed))).unwrap();
        file.seek(SeekFrom::Start(6)).unwrap();
        wanted.store(false, Ordering::Relaxed);
        assert_eq!(file.read(&mut two).unwrap(), 0);

        // Bytes that stop coming end it too.
        let mut file = GrowingFile::open(&path, 100, Arc::new(|| true)).unwrap();
        file.stall = Duration::from_millis(120);
        file.seek(SeekFrom::Start(6)).unwrap();
        assert_eq!(file.read(&mut two).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
