//! Lasers drawn point by point: ILDA files read into frames, made safe (blanked edges, a point rate cap, no
//! beam below the audience line unless allowed) and streamed to Ether Dream DACs found on UDP 7654.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

/// One point: position across -32768..=32767 and colour 0..=65535 a primary; a blank point moves dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    pub x: i16,
    pub y: i16,
    pub rgb: [u16; 3],
}

impl Point {
    pub fn blank(x: i16, y: i16) -> Self {
        Point { x, y, rgb: [0; 3] }
    }
}

pub type Frame = Vec<Point>;

fn be16(b: &[u8], at: usize) -> Option<i16> {
    Some(i16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]))
}

/// A palette colour of an indexed point: round the colour wheel, as files without their own palette assume.
fn wheel(i: u8) -> [u8; 3] {
    let h = f32::from(i % 64) / 64.0 * 6.0;
    let x = ((1.0 - (h % 2.0 - 1.0).abs()) * 255.0) as u8;
    match h as u8 {
        0 => [255, x, 0],
        1 => [x, 255, 0],
        2 => [0, 255, x],
        3 => [0, x, 255],
        4 => [x, 0, 255],
        _ => [255, 0, x],
    }
}

/// Reads an ILDA file's frames (formats 0, 1, 2, 4 and 5); a palette section colours the indexed frames after it.
pub fn read_ilda(b: &[u8]) -> Result<Vec<Frame>, String> {
    let mut frames = Vec::new();
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut at = 0;
    while at + 32 <= b.len() {
        if &b[at..at + 4] != b"ILDA" {
            return Err(format!("no ILDA header at byte {at}"));
        }
        let format = b[at + 7];
        let count = usize::from(u16::from_be_bytes([b[at + 24], b[at + 25]]));
        at += 32;
        if count == 0 {
            break;
        }
        let size = match format {
            0 => 8,
            1 => 6,
            2 => 3,
            4 => 10,
            5 => 8,
            f => return Err(format!("ILDA format {f} is not known")),
        };
        let body = b.get(at..at + count * size).ok_or("the file ends inside a section")?;
        at += count * size;
        if format == 2 {
            palette = body.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
            continue;
        }
        let z = usize::from(matches!(format, 0 | 4)) * 2;
        let frame = body
            .chunks(size)
            .map(|p| {
                let (x, y) = (be16(p, 0).unwrap_or(0), be16(p, 2).unwrap_or(0));
                let status = p[4 + z];
                let c = match format {
                    0 | 1 => {
                        let i = p[5 + z];
                        palette.get(usize::from(i)).copied().unwrap_or_else(|| wheel(i))
                    }
                    _ => [p[7 + z], p[6 + z], p[5 + z]],
                };
                let rgb = if status & 0x40 != 0 { [0; 3] } else { c.map(|v| u16::from(v) * 257) };
                Point { x, y, rgb }
            })
            .collect();
        frames.push(frame);
    }
    if frames.is_empty() { Err("the file holds no frames".into()) } else { Ok(frames) }
}

/// What a laser may do. Out of the box it scans only above the audience line, slower than most scanners can.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Safety {
    /// Points a second, held under what the DAC and the scanners take.
    pub rate: u32,
    /// Lowest y a lit point may reach, unless audience scanning is allowed.
    pub floor: i16,
    pub audience: bool,
    /// 0..=1, every colour scaled by it.
    pub power: f32,
    /// Dark points added at each end of a frame so the scanners settle before lighting.
    pub settle: usize,
}

impl Default for Safety {
    fn default() -> Self {
        Safety { rate: 20_000, floor: 0, audience: false, power: 0.5, settle: 8 }
    }
}

impl Safety {
    /// The frame as it may go out: dimmed, dark below the floor, blanked at both ends.
    pub fn apply(&self, frame: &[Point]) -> Frame {
        let k = self.power.clamp(0.0, 1.0);
        let mut out = Vec::with_capacity(frame.len() + 2 * self.settle);
        let (first, last) = match (frame.first(), frame.last()) {
            (Some(a), Some(b)) => (*a, *b),
            _ => return out,
        };
        out.extend(std::iter::repeat_n(Point::blank(first.x, first.y), self.settle));
        out.extend(frame.iter().map(|p| {
            let below = !self.audience && p.y < self.floor;
            let rgb = if below { [0; 3] } else { p.rgb.map(|c| (f32::from(c) * k) as u16) };
            Point { rgb, ..*p }
        }));
        out.extend(std::iter::repeat_n(Point::blank(last.x, last.y), self.settle));
        out
    }

    pub fn rate(&self, dac_most: u32) -> u32 {
        self.rate.min(dac_most).clamp(1_000, 100_000)
    }
}

/// An Ether Dream heard announcing itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dac {
    pub ip: IpAddr,
    pub mac: [u8; 6],
    pub buffer: u16,
    pub most_rate: u32,
}

const ANNOUNCE: u16 = 7654;
const STREAM: u16 = 7765;

fn read_announce(ip: IpAddr, b: &[u8]) -> Option<Dac> {
    if b.len() < 36 {
        return None;
    }
    let mac = b[..6].try_into().ok()?;
    let buffer = u16::from_le_bytes([b[10], b[11]]);
    let most_rate = u32::from_le_bytes([b[12], b[13], b[14], b[15]]);
    Some(Dac { ip, mac, buffer, most_rate })
}

/// Listens for the announcements DACs send every second.
pub fn discover(wait: Duration) -> std::io::Result<Vec<Dac>> {
    let s = UdpSocket::bind(("0.0.0.0", ANNOUNCE))?;
    let mut found: Vec<Dac> = Vec::new();
    for (from, b) in crate::home::wire::heard(&s, wait) {
        if let Some(d) = read_announce(from.ip(), &b)
            && !found.iter().any(|f| f.mac == d.mac)
        {
            found.push(d);
        }
    }
    Ok(found)
}

/// The DAC's state after each command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub ack: bool,
    /// 0 idle, 1 prepared, 2 playing.
    pub playback: u8,
    /// Points waiting in its buffer.
    pub fullness: u16,
    /// Emergency stopped by its own input or a command.
    pub stopped: bool,
}

fn read_status(b: &[u8; 22]) -> Status {
    Status {
        ack: b[0] == b'a',
        playback: b[4],
        fullness: u16::from_le_bytes([b[12], b[13]]),
        stopped: b[3] == 3 || u16::from_le_bytes([b[6], b[7]]) & 0b111 != 0,
    }
}

/// A data command carrying points, each 18 bytes: control, x, y, then red, green, blue and intensity.
fn data(points: &[Point]) -> Vec<u8> {
    let mut out = Vec::with_capacity(3 + points.len() * 18);
    out.push(b'd');
    out.extend_from_slice(&(points.len() as u16).to_le_bytes());
    for p in points {
        let i = p.rgb.iter().copied().max().unwrap_or(0);
        for v in [0u16, p.x as u16, p.y as u16, p.rgb[0], p.rgb[1], p.rgb[2], i, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// A stream to one DAC: frames are queued as the buffer empties; leaving stops the scanners.
#[derive(Debug)]
pub struct EtherDream {
    s: TcpStream,
    pub dac: Dac,
    pub last: Status,
    rate: u32,
    /// Where in the frame the next point queued comes from.
    at: usize,
}

impl EtherDream {
    pub fn open(dac: Dac, safety: &Safety) -> std::io::Result<Self> {
        let s = TcpStream::connect_timeout(&SocketAddr::from((dac.ip, STREAM)), Duration::from_secs(2))?;
        s.set_read_timeout(Some(Duration::from_secs(1)))?;
        s.set_nodelay(true)?;
        let rate = safety.rate(dac.most_rate);
        let mut d =
            EtherDream { s, dac, last: Status { ack: true, playback: 0, fullness: 0, stopped: false }, rate, at: 0 };
        d.reply()?;
        if d.last.stopped {
            d.command(b"c")?;
        }
        d.command(b"p")?;
        Ok(d)
    }

    fn reply(&mut self) -> std::io::Result<Status> {
        let mut b = [0u8; 22];
        self.s.read_exact(&mut b)?;
        self.last = read_status(&b);
        Ok(self.last)
    }

    fn command(&mut self, c: &[u8]) -> std::io::Result<Status> {
        self.s.write_all(c)?;
        self.reply()
    }

    /// Queues as much of `frame` as fits, going round it, and starts playback once points are waiting.
    pub fn feed(&mut self, frame: &[Point]) -> std::io::Result<usize> {
        if frame.is_empty() {
            return Ok(0);
        }
        if self.last.playback == 0 {
            self.command(b"p")?;
        }
        let room = usize::from(self.dac.buffer.saturating_sub(self.last.fullness)).saturating_sub(1);
        let n = frame.len().min(room);
        if n == 0 {
            self.command(b"?")?;
            return Ok(0);
        }
        let points: Vec<Point> = (0..n).map(|k| frame[(self.at + k) % frame.len()]).collect();
        self.at = (self.at + n) % frame.len();
        self.command(&data(&points))?;
        if self.last.playback == 1 && self.last.fullness > 0 {
            let mut begin = vec![b'b', 0, 0];
            begin.extend_from_slice(&self.rate.to_le_bytes());
            self.command(&begin)?;
        }
        Ok(n)
    }

    /// Stops output at once; the DAC stays dark until opened again.
    pub fn halt(&mut self) -> std::io::Result<()> {
        self.s.write_all(&[0xff]).map(drop)
    }
}

impl Drop for EtherDream {
    fn drop(&mut self) {
        let _ = self.s.write_all(b"s");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(format: u8, count: u16) -> Vec<u8> {
        let mut h = b"ILDA\0\0\0".to_vec();
        h.push(format);
        h.extend_from_slice(&[0; 16]);
        h.extend_from_slice(&count.to_be_bytes());
        h.extend_from_slice(&[0; 6]);
        h
    }

    #[test]
    fn a_true_colour_file_reads_with_blanked_points_dark() {
        let mut f = header(5, 2);
        f.extend_from_slice(&[0x10, 0, 0xf0, 0, 0, 1, 2, 255]);
        f.extend_from_slice(&[0, 0, 0, 0, 0xc0, 9, 9, 9]);
        f.extend(header(5, 0));
        let frames = read_ilda(&f).unwrap();
        assert_eq!(frames[0][0], Point { x: 0x1000, y: -0x1000, rgb: [255 * 257, 2 * 257, 257] });
        assert_eq!(frames[0][1].rgb, [0; 3]);
    }

    #[test]
    fn indexed_points_take_the_palette_before_them() {
        let mut f = header(2, 2);
        f.extend_from_slice(&[0, 0, 0, 10, 20, 30]);
        f.extend(header(1, 1));
        f.extend_from_slice(&[0, 0, 0, 0, 0, 1]);
        assert_eq!(read_ilda(&f).unwrap()[0][0].rgb, [10 * 257, 20 * 257, 30 * 257]);
        assert!(read_ilda(b"nope").is_err());
    }

    #[test]
    fn safety_blanks_the_ends_and_the_audience_by_default() {
        let lit = [Point { x: 5, y: 100, rgb: [60000; 3] }, Point { x: 5, y: -100, rgb: [60000; 3] }];
        let s = Safety { settle: 2, ..Safety::default() };
        let out = s.apply(&lit);
        assert_eq!(out.len(), 6);
        assert_eq!((out[0], out[5]), (Point::blank(5, 100), Point::blank(5, -100)));
        assert_eq!(out[2].rgb, [30000; 3]);
        assert_eq!(out[3].rgb, [0; 3]);
        assert_eq!(Safety { audience: true, ..s }.apply(&lit)[3].rgb, [30000; 3]);
        assert_eq!(s.rate(100_000), 20_000);
    }

    #[test]
    fn dac_messages_are_laid_out_as_the_protocol_says() {
        let mut a = [0u8; 36];
        a[..6].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        a[10..12].copy_from_slice(&1799u16.to_le_bytes());
        a[12..16].copy_from_slice(&100_000u32.to_le_bytes());
        let d = read_announce([10, 0, 0, 9].into(), &a).unwrap();
        assert_eq!((d.buffer, d.most_rate), (1799, 100_000));
        let m = data(&[Point { x: -1, y: 2, rgb: [3, 4, 5] }]);
        assert_eq!(&m[..3], &[b'd', 1, 0]);
        assert_eq!(&m[5..9], &[0xff, 0xff, 2, 0]);
        assert_eq!(&m[15..17], &[5, 0]);
        let mut r = [0u8; 22];
        (r[0], r[4], r[12]) = (b'a', 2, 40);
        assert_eq!(read_status(&r), Status { ack: true, playback: 2, fullness: 40, stopped: false });
    }
}
