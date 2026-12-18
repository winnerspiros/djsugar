//! The H.264 frames in the short transport streams a video is streamed as, read from wherever the song is: a
//! phone's own reader of such streams must read all that comes before, so they are taken apart here instead.

use std::collections::VecDeque;
use std::sync::Arc;

const PACKET: usize = 188;
/// The kinds of part a frame is made of that matter here.
const KEY: u8 = 5;
const SIZES: u8 = 7;
const SETUP: u8 = 8;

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

/// The video frames in a transport stream, in the order a decoder takes them.
pub fn frames(ts: &[u8]) -> Vec<Frame> {
    let mut out: Vec<Frame> = Vec::new();
    let mut close = |now: Option<(f64, Vec<u8>)>| {
        if let Some((pts, bytes)) = now.filter(|(_, b)| !b.is_empty()) {
            let key = parts(&bytes).any(|p| matches!(kind(p), Some(KEY | SIZES)));
            out.push(Frame { pts, key, bytes });
        }
    };
    // A stream may start mid-packet: read from the first place two packets' marks line up.
    let lined = |i: &usize| ts[*i] == 0x47 && ts.get(i + PACKET).is_none_or(|&b| b == 0x47);
    let first = (0..ts.len().min(PACKET)).find(lined).unwrap_or(0);
    let (mut video, mut now) = (None, None::<(f64, Vec<u8>)>);
    for p in ts[first..].as_chunks::<PACKET>().0.iter().filter(|p| p[0] == 0x47) {
        let id = u16::from(p[1] & 0x1f) << 8 | u16::from(p[2]);
        let begins = p[1] & 0x40 != 0;
        let body = match p[3] >> 4 & 3 {
            1 => &p[4..],
            3 => p.get(5 + usize::from(p[4])..).unwrap_or_default(),
            _ => continue,
        };
        let headed = begins && body.len() >= 9 && body[..3] == [0, 0, 1];
        // The picture is the first stream found that says it is one.
        if video.is_none() && headed && (0xe0..=0xef).contains(&body[3]) {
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
                close(now.take());
                now = Some((stamp(&body[9..14]), rest.to_vec()));
            }
            // No time of its own: more of the frame before.
            (false, Some((_, bytes))) => bytes.extend_from_slice(rest),
            (false, None) => {}
        }
    }
    close(now);
    out
}

type Read = Box<dyn Fn(usize) -> Result<Arc<Vec<u8>>, String> + Send>;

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
        Self { read: Box::new(read), starts, next: 0, queue: VecDeque::new(), zero: None, sought: None }
    }

    /// Goes to the last frame a decoder can start at that is shown no later than `secs`.
    pub fn seek(&mut self, secs: f64) {
        self.next = self.starts.partition_point(|&s| s <= secs).saturating_sub(1);
        self.queue.clear();
        self.zero = None;
        self.sought = Some(secs);
    }

    fn fill(&mut self) -> Result<(), String> {
        while self.queue.is_empty() && self.next < self.starts.len() {
            let n = self.next;
            let mut found = frames(&(self.read)(n)?);
            let Some(least) = found.iter().map(|f| f.pts).reduce(f64::min) else {
                return Err(format!("no H.264 frames in piece {n}"));
            };
            let zero = *self.zero.get_or_insert(least - self.starts[n]);
            found.iter_mut().for_each(|f| f.pts -= zero);
            if let Some(to) = self.sought.take() {
                let from = found.iter().rposition(|f| f.key && f.pts <= to).unwrap_or(0);
                found.drain(..from);
            }
            self.queue.extend(found);
            self.next += 1;
        }
        Ok(())
    }

    /// The frame that comes next, left where it is; none past the end.
    pub fn peek(&mut self) -> Result<Option<&Frame>, String> {
        self.fill()?;
        Ok(self.queue.front())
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
        assert_eq!(reel.take(), Err("no H.264 frames in piece 0".into()));
    }
}
