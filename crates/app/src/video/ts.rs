//! The H.264 frames in the short transport streams a video is streamed as, read from wherever the song is: a
//! phone's own reader of such streams must read all that comes before, so they are taken apart here instead.

use std::collections::VecDeque;
use std::sync::Arc;

const PACKET: usize = 188;
/// The kinds of part a frame is made of that matter here.
const KEY: u8 = 5;
const NOTE: u8 = 6;
const SIZES: u8 = 7;
const SETUP: u8 = 8;
/// A note's kind that says the picture is whole again from this frame on, as open-GOP streams mark their
/// key frames instead of with a part of kind `KEY`.
const RECOVERY: usize = 6;
/// The program table's kind for an H.264 stream.
const H264: u8 = 0x1b;

/// A frame as it lies in the stream: when it is shown, in seconds, whether a decoder can start at it, and its
/// bytes, each part of it led by a start code.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub pts: f64,
    pub key: bool,
    pub bytes: Vec<u8>,
}

/// The parts of a frame, each without its start code.
fn parts(frame: &[u8]) -> impl Iterator<Item = &[u8]> {
    let starts: Vec<usize> = frame.windows(3).enumerate().filter(|(_, w)| *w == [0, 0, 1]).map(|(i, _)| i).collect();
    let ends: Vec<usize> = starts.iter().skip(1).copied().chain([frame.len()]).collect();
    starts.into_iter().zip(ends).map(|(from, to)| {
        let part = &frame[from + 3..to];
        // The zeros before the next start code are not this part's.
        &part[..part.iter().rposition(|&b| b != 0).map_or(0, |last| last + 1)]
    })
}

fn kind(part: &[u8]) -> Option<u8> {
    part.first().map(|b| b & 0x1f)
}

/// Whether a note's first message says the picture recovers here.
fn recovers(part: &[u8]) -> bool {
    let lead = part.iter().skip(1).take_while(|&&b| b == 0xff).count();
    part.get(1 + lead).is_some_and(|&b| lead * 255 + usize::from(b) == RECOVERY)
}

/// Whether a decoder can start at a frame of these bytes: an IDR picture, the sizes it is set up by, or a
/// note that the picture is whole from here.
fn starts(bytes: &[u8]) -> bool {
    parts(bytes).any(|p| match kind(p) {
        Some(KEY | SIZES) => true,
        Some(NOTE) => recovers(p),
        _ => false,
    })
}

/// What a decoder is set up by before its first frame, when `frame` holds them: the picture's sizes and how it
/// is packed, each led by a start code.
pub fn setup(frame: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let led = |of: u8| parts(frame).find(|p| kind(p) == Some(of)).map(|p| [&[0, 0, 0, 1], p].concat());
    Some((led(SIZES)?, led(SETUP)?))
}

/// The seconds in a time stamp of five bytes, counted 90000 to the second.
fn stamp(b: &[u8]) -> f64 {
    let ticks = u64::from(b[0] >> 1 & 7) << 30
        | u64::from(b[1]) << 22
        | u64::from(b[2] >> 1) << 15
        | u64::from(b[3]) << 7
        | u64::from(b[4] >> 1);
    ticks as f64 / 90_000.0
}

/// A piece read through: its frames, and what was seen on the way, to tell why when it has no picture.
#[derive(Debug, Default)]
pub struct Scan {
    pub frames: Vec<Frame>,
    packets: usize,
    /// The kinds of stream the program table names.
    types: Vec<u8>,
    /// How many parts of each kind the picture's frames hold.
    kinds: [u32; 32],
    first: Vec<u8>,
}

impl Scan {
    /// What the piece held, in a few words for the log.
    pub fn told(&self) -> String {
        let types: Vec<String> = self.types.iter().map(|t| format!("0x{t:02x}")).collect();
        let kinds: Vec<String> =
            self.kinds.iter().enumerate().filter(|(_, n)| **n > 0).map(|(k, n)| format!("{k}:{n}")).collect();
        let bytes: Vec<String> = self.first.iter().map(|b| format!("{b:02x}")).collect();
        let what = match self.first.get(4..8) {
            Some(b"ftyp" | b"styp" | b"moof" | b"sidx") => ", an MP4 piece, not a transport stream",
            _ if self.packets == 0 => ", not a transport stream",
            _ => "",
        };
        let keys = self.frames.iter().filter(|f| f.key).count();
        format!(
            "{} packets, program table [{}], {} frames, {keys} to start at, picture parts by kind [{}], \
             first bytes {}{what}",
            self.packets,
            types.join(" "),
            self.frames.len(),
            kinds.join(" "),
            bytes.join(" ")
        )
    }
}

/// The video frames in a transport stream, in the order a decoder takes them.
#[cfg(test)]
pub fn frames(ts: &[u8]) -> Vec<Frame> {
    scan(ts).frames
}

/// Reads a transport stream: its H.264 picture's frames, and what else it holds.
pub fn scan(ts: &[u8]) -> Scan {
    let mut seen = Scan { first: ts.iter().take(12).copied().collect(), ..Scan::default() };
    let close = |now: Option<(f64, Vec<u8>)>, seen: &mut Scan| {
        if let Some((pts, bytes)) = now.filter(|(_, b)| !b.is_empty()) {
            for k in parts(&bytes).filter_map(kind) {
                seen.kinds[usize::from(k)] += 1;
            }
            let key = starts(&bytes);
            seen.frames.push(Frame { pts, key, bytes });
        }
    };
    // A stream may start mid-packet: read from the first place two packets' marks line up.
    let lined = |i: &usize| ts[*i] == 0x47 && ts.get(i + PACKET).is_none_or(|&b| b == 0x47);
    let Some(first) = (0..ts.len().min(PACKET)).find(lined) else { return seen };
    let (mut table, mut named, mut video, mut now) = (None, None, None, None::<(f64, Vec<u8>)>);
    for p in ts[first..].as_chunks::<PACKET>().0.iter().filter(|p| p[0] == 0x47) {
        seen.packets += 1;
        let id = u16::from(p[1] & 0x1f) << 8 | u16::from(p[2]);
        let begins = p[1] & 0x40 != 0;
        let body = match p[3] >> 4 & 3 {
            1 => &p[4..],
            3 => p.get(5 + usize::from(p[4])..).unwrap_or_default(),
            _ => continue,
        };
        if begins && (id == 0 || Some(id) == table) {
            // The tables, read for the picture's stream: a second picture or a stream of data is passed over.
            let skip = body.first().map_or(0, |&b| usize::from(b));
            let Some(t) = body.get(1 + skip..).filter(|t| t.len() >= 12) else { continue };
            let end = (3 + (usize::from(t[1] & 0x0f) << 8 | usize::from(t[2]))).saturating_sub(4).min(t.len());
            if id == 0 {
                let programs = t.get(8..end).unwrap_or_default().as_chunks::<4>().0.iter();
                table = programs
                    .filter(|e| e[0] != 0 || e[1] != 0)
                    .map(|e| u16::from(e[2] & 0x1f) << 8 | u16::from(e[3]))
                    .next();
            } else if seen.types.is_empty() {
                let mut i = 12 + (usize::from(t[10] & 0x0f) << 8 | usize::from(t[11]));
                while i + 5 <= end {
                    seen.types.push(t[i]);
                    let pid = u16::from(t[i + 1] & 0x1f) << 8 | u16::from(t[i + 2]);
                    if t[i] == H264 && named.is_none() {
                        named = Some(pid);
                    }
                    i += 5 + (usize::from(t[i + 3] & 0x0f) << 8 | usize::from(t[i + 4]));
                }
            }
            continue;
        }
        let headed = begins && body.len() >= 9 && body[..3] == [0, 0, 1];
        // The picture is the stream the table names H.264, else the first that says it is a picture.
        if video.is_none() && named.is_none_or(|n| n == id) && headed && (0xe0..=0xef).contains(&body[3]) {
            video = Some(id);
        }
        if video != Some(id) {
            continue;
        }
        if !headed {
            if let Some((_, bytes)) = &mut now {
                bytes.extend_from_slice(body);
            }
            continue;
        }
        let rest = body.get(9 + usize::from(body[8])..).unwrap_or_default();
        match (body[7] & 0x80 != 0 && body.len() >= 14, &mut now) {
            (true, _) => {
                close(now.take(), &mut seen);
                now = Some((stamp(&body[9..14]), rest.to_vec()));
            }
            // No time of its own: more of the frame before.
            (false, Some((_, bytes))) => bytes.extend_from_slice(rest),
            (false, None) => {}
        }
    }
    close(now, &mut seen);
    seen
}

type Read = Box<dyn Fn(usize) -> Result<Arc<Vec<u8>>, String> + Send>;

/// Pieces in a row that may hold no picture before a reel gives up on its stream.
const BLANK: usize = 2;

/// A video's pieces read from wherever its song is: the piece holding that moment, then those after, their
/// frames' times counted from the video's start.
pub struct Reel {
    read: Read,
    /// When each piece starts, in seconds.
    starts: Vec<f64>,
    next: usize,
    queue: VecDeque<Frame>,
    /// What the stream's own clock shows at the video's start, as the piece gone to told.
    zero: Option<f64>,
    /// Where it was sent, until the piece there is read.
    sought: Option<f64>,
    /// What sets a decoder up, as the last piece that held it told.
    setup: Option<(Vec<u8>, Vec<u8>)>,
    /// What the last piece read held, for the log.
    pub told: String,
}

impl Reel {
    /// Pieces running `secs` each, the nth got by `read`.
    pub fn new(secs: &[f64], read: impl Fn(usize) -> Result<Arc<Vec<u8>>, String> + Send + 'static) -> Self {
        let starts = secs
            .iter()
            .scan(0.0, |at, s| {
                let from = *at;
                *at += s;
                Some(from)
            })
            .collect();
        Self {
            read: Box::new(read),
            starts,
            next: 0,
            queue: VecDeque::new(),
            zero: None,
            sought: None,
            setup: None,
            told: String::new(),
        }
    }

    /// Goes to the last frame a decoder can start at that is shown no later than `secs`.
    pub fn seek(&mut self, secs: f64) {
        self.next = self.starts.partition_point(|&s| s <= secs).saturating_sub(1);
        self.queue.clear();
        self.zero = None;
        self.sought = Some(secs);
    }

    fn fill(&mut self) -> Result<(), String> {
        let mut blank = Vec::new();
        while self.queue.is_empty() && self.next < self.starts.len() {
            let n = self.next;
            let seen = scan(&(self.read)(n)?);
            self.told = format!("piece {} of {}: {}", n + 1, self.starts.len(), seen.told());
            self.next += 1;
            let mut found = seen.frames;
            if let Some(s) = found.iter().find_map(|f| setup(&f.bytes)) {
                self.setup = Some(s);
            }
            let Some(least) = found.iter().map(|f| f.pts).reduce(f64::min) else {
                blank.push(self.told.clone());
                if blank.len() >= BLANK {
                    return Err(format!("no picture in {} pieces in a row; {}", blank.len(), blank.join("; ")));
                }
                continue;
            };
            let zero = *self.zero.get_or_insert(least - self.starts[n]);
            found.iter_mut().for_each(|f| f.pts -= zero);
            if let Some(to) = self.sought {
                // A decoder starts at a frame it can start at: the last before the place, else the first after,
                // else in the next piece.
                let from =
                    found.iter().rposition(|f| f.key && f.pts <= to).or_else(|| found.iter().position(|f| f.key));
                let Some(from) = from else {
                    blank.push(format!("{}, none to start at", self.told));
                    if blank.len() >= BLANK {
                        return Err(format!("no frame to start at in {} pieces; {}", blank.len(), blank.join("; ")));
                    }
                    continue;
                };
                self.sought = None;
                found.drain(..from);
            }
            self.queue.extend(found);
        }
        match (self.queue.is_empty(), blank.is_empty()) {
            (true, false) => Err(format!("no picture in {} pieces to the end; {}", blank.len(), blank.join("; "))),
            _ => Ok(()),
        }
    }

    /// The frame that comes next, left where it is; none past the end.
    pub fn peek(&mut self) -> Result<Option<&Frame>, String> {
        self.fill()?;
        Ok(self.queue.front())
    }

    /// What sets a decoder up for the frames to come: as the pieces read so far held it, else as the video's
    /// first piece does, which streams that do not repeat it in every piece hold it in.
    pub fn setup(&mut self) -> Result<(Vec<u8>, Vec<u8>), String> {
        self.fill()?;
        if let Some(s) = &self.setup {
            return Ok(s.clone());
        }
        let first = scan(&(self.read)(0)?);
        let found = first.frames.iter().find_map(|f| setup(&f.bytes));
        found.ok_or_else(|| format!("no picture sizes in the pieces read; {}; piece 1: {}", self.told, first.told()))
    }

    /// The next frame; none past the end.
    pub fn take(&mut self) -> Result<Option<Frame>, String> {
        self.fill()?;
        Ok(self.queue.pop_front())
    }
}

/// Transport streams made by hand, for the tests here and of the stream that serves them.
#[cfg(test)]
pub(crate) mod made {
    use super::PACKET;

    /// One packet's worth of a stream `id`, padded to size before its bytes.
    fn packet(id: u16, begins: bool, count: u8, body: &[u8]) -> Vec<u8> {
        let pad = PACKET - 4 - body.len();
        let mut p = vec![0x47, u8::from(begins) << 6 | (id >> 8) as u8, id as u8];
        match pad {
            0 => p.push(0x10 | count & 15),
            _ => {
                p.push(0x30 | count & 15);
                p.push((pad - 1) as u8);
                if pad > 1 {
                    p.push(0);
                    p.resize(4 + pad, 0xff);
                }
            }
        }
        p.extend_from_slice(body);
        p
    }

    /// A frame (or sound, by `kind`) shown at `ticks` as packets of stream `id`.
    pub(crate) fn packets(id: u16, kind: u8, ticks: Option<u64>, bytes: &[u8]) -> Vec<u8> {
        let mut pes = vec![0, 0, 1, kind, 0, 0, 0x80];
        match ticks {
            Some(t) => {
                let b = |shift: u32, mask: u64| (t >> shift & mask) as u8;
                pes.extend([
                    0x80,
                    5,
                    0x21 | b(30, 7) << 1,
                    b(22, 255),
                    1 | b(15, 127) << 1,
                    b(7, 255),
                    1 | b(0, 127) << 1,
                ]);
            }
            None => pes.extend([0, 0]),
        }
        pes.extend_from_slice(bytes);
        let mut out = Vec::new();
        for (n, body) in pes.chunks(PACKET - 4).enumerate() {
            out.extend(packet(id, n == 0, n as u8, body));
        }
        out
    }

    /// A frame's bytes: a key frame's set-up parts and picture, or a plain picture, `fill` long.
    pub(crate) fn frame(key: bool, fill: usize, mark: u8) -> Vec<u8> {
        let mut f = vec![0, 0, 0, 1, 9, 0xf0];
        if key {
            f.extend([0, 0, 0, 1, 0x67, 0x4d, 0x40, 0x1e, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80]);
        }
        f.extend([0, 0, 1, if key { 0x65 } else { 0x41 }]);
        f.extend(std::iter::repeat_n(mark | 0x80, fill));
        f
    }

    /// A piece of `count` frames a 25th of a second apart from `ticks` on, the first a key frame, with a
    /// table and a stream of sound between them to be passed over.
    pub(crate) fn piece(ticks: u64, count: u64, mark: u8) -> Vec<u8> {
        let mut ts = packet(0, true, 0, &[0, 0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0, 0, 0, 0, 0]);
        for n in 0..count {
            ts.extend(packets(0x101, 0xc0, Some(ticks + n * 3600), &[0xff, 0xf1, 0x50, 0x80]));
            ts.extend(packets(0x100, 0xe0, Some(ticks + n * 3600), &frame(n == 0, 300 + n as usize, mark)));
        }
        ts
    }
}

#[cfg(test)]
mod tests {
    use super::made::{frame, packets, piece};
    use super::*;

    #[test]
    fn takes_the_frames_out_of_a_stream() {
        let ts = piece(900_000, 5, 7);
        assert_eq!(ts.len() % PACKET, 0);
        let got = frames(&ts);
        assert_eq!(got.len(), 5);
        assert_eq!(got.iter().map(|f| f.key).collect::<Vec<_>>(), [true, false, false, false, false]);
        assert!((got[0].pts - 10.0).abs() < 1e-9 && (got[4].pts - 10.16).abs() < 1e-9, "{:?}", got[4].pts);
        // Each frame whole across its packets, with no padding taken for it.
        assert_eq!(got[0].bytes, frame(true, 300, 7));
        assert_eq!(got[3].bytes, frame(false, 303, 7));
        // Read the same from a stream that starts mid-packet.
        assert_eq!(frames(&[&[0x47, 1, 2][..], &ts].concat()), got);
        assert!(frames(&packets(0x101, 0xc0, Some(0), &[1, 2, 3])).is_empty());
    }

    #[test]
    fn a_frame_in_two_parts_is_one() {
        let whole = frame(true, 500, 3);
        let ts =
            [packets(0x100, 0xe0, Some(90_000), &whole[..200]), packets(0x100, 0xe0, None, &whole[200..])].concat();
        let got = frames(&ts);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].bytes, whole);
        assert_eq!(got[0].pts, 1.0);
    }

    #[test]
    fn finds_what_sets_a_decoder_up() {
        let (sizes, how) = setup(&frame(true, 40, 1)).expect("set-up");
        assert_eq!(sizes, [0, 0, 0, 1, 0x67, 0x4d, 0x40, 0x1e]);
        assert_eq!(how, [0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80]);
        assert_eq!(setup(&frame(false, 40, 1)), None);
    }

    /// Three pieces of two seconds, the stream's own clock starting at ten: sent to a moment, the piece holding
    /// it alone is read, and its frames come timed from the video's start.
    #[test]
    fn reads_on_from_where_the_song_is() {
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let a = asked.clone();
        let mut reel = Reel::new(&[2.0, 2.0, 2.0], move |n| {
            a.lock().expect("asked").push(n);
            // Two key frames in each piece, a second apart.
            let from = 900_000 + n as u64 * 180_000;
            Ok(Arc::new([piece(from, 25, n as u8), piece(from + 90_000, 25, n as u8)].concat()))
        });
        reel.seek(3.5);
        let first = reel.take().expect("read").expect("a frame");
        assert!(first.key && (first.pts - 3.0).abs() < 1e-6, "began at {}", first.pts);
        assert_eq!(*asked.lock().expect("asked"), [1]);
        let mut last = first.pts;
        let mut count = 1;
        while let Some(f) = reel.take().expect("read") {
            assert!(f.pts > last, "{} after {last}", f.pts);
            last = f.pts;
            count += 1;
        }
        assert_eq!(count, 25 + 50);
        assert!((last - 5.96).abs() < 1e-6, "ended at {last}");
        assert_eq!(*asked.lock().expect("asked"), [1, 2]);
        // Back to the start, and past the end.
        reel.seek(0.0);
        assert_eq!(reel.peek().expect("read").map(|f| f.pts), Some(0.0));
        reel.seek(99.0);
        assert!((reel.take().expect("read").expect("a frame").pts - 5.0).abs() < 1e-6);
    }

    #[test]
    fn a_piece_that_fails_or_holds_no_picture_is_told() {
        let mut reel = Reel::new(&[2.0], |_| Err("HTTP 403".into()));
        assert_eq!(reel.take(), Err("HTTP 403".into()));
        let mut reel = Reel::new(&[2.0], |_| Ok(Arc::new(vec![0u8; 1880])));
        let why = reel.take().expect_err("no picture");
        assert!(why.contains("no picture in 1 pieces") && why.contains("not a transport stream"), "{why}");
    }

    /// Pieces made by the encoder on this computer, when there is one, cut the ways streams online are.
    fn encoded(name: &str, how: &[&str], ending: &str) -> Option<Vec<Vec<u8>>> {
        let dir = std::env::temp_dir().join(format!("sugar-ts-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        let list = dir.join("list.m3u8");
        let each = dir.join(format!("p%d.{ending}"));
        let made = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1280x534:r=24", "-t", "6"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-f", "hls", "-hls_time", "2", "-hls_list_size", "0"])
            .args(how)
            .arg("-hls_segment_filename")
            .args([&each, &list])
            .status()
            .ok()?;
        let pieces = (0..3).map_while(|n| std::fs::read(dir.join(format!("p{n}.{ending}"))).ok()).collect();
        let _ = std::fs::remove_dir_all(&dir);
        made.success().then_some(pieces)
    }

    /// An open-GOP stream has its IDR picture and its sizes in its first piece alone; the pieces after start at
    /// a picture marked by a note as whole from there. A decoder is sent there, and set up by the first piece.
    #[test]
    fn an_open_gop_stream_starts_at_its_notes() {
        let how = ["-x264-params", "open-gop=1:bframes=3:keyint=48:min-keyint=48:scenecut=0"];
        let Some(pieces) = encoded("open", &how, "ts") else { return };
        assert_eq!(pieces.len(), 3);
        let second = scan(&pieces[1]);
        assert!(second.kinds[usize::from(KEY)] == 0 && second.kinds[usize::from(SIZES)] == 0, "{}", second.told());
        assert!(second.frames.first().is_some_and(|f| f.key), "{}", second.told());
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let a = asked.clone();
        let shared: Vec<Arc<Vec<u8>>> = pieces.into_iter().map(Arc::new).collect();
        let mut reel = Reel::new(&[2.0, 2.0, 2.0], move |n| {
            a.lock().expect("asked").push(n);
            Ok(shared[n].clone())
        });
        reel.seek(3.0);
        let first = reel.peek().expect("read").expect("a frame").clone();
        // Its key picture follows the frames shown before it that lean on the piece before.
        assert!(first.key && (2.0..2.5).contains(&first.pts), "began at {}", first.pts);
        let (sizes, _) = reel.setup().expect("set up by the first piece");
        assert_eq!(sizes[4] & 0x1f, SIZES);
        assert_eq!(*asked.lock().expect("asked"), [1, 0]);
    }

    /// Pieces that are MP4 and not transport streams give no picture, and the reel says so after two of them.
    #[test]
    fn mp4_pieces_are_told_as_such() {
        let Some(pieces) = encoded("mp4", &["-hls_segment_type", "fmp4"], "m4s") else { return };
        let shared: Vec<Arc<Vec<u8>>> = pieces.into_iter().map(Arc::new).collect();
        let count = shared.len();
        let mut reel = Reel::new(&vec![2.0; count], move |n| Ok(shared[n].clone()));
        reel.seek(0.0);
        let why = reel.peek().expect_err("no picture");
        assert!(why.contains("no picture in") && why.contains("MP4"), "{why}");
    }
}
