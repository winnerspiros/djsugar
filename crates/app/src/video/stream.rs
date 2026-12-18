//! A video read as it plays: pieces are fetched a little ahead of the decoder and dropped once behind it. FFmpeg
//! reads them over HTTP from a server on this computer; a phone's decoder, which can't, reads by [`Reader`].
//! The video is one file cut in pieces here, or comes as a list of short pieces of its own (see [`Cut`]).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// Where a stream's bytes come from.
pub trait Source: Send + Sync {
    fn size(&self) -> u64;
    /// What it is: "mp4" or "webm".
    fn kind(&self) -> &'static str;
    /// Bytes `from` to `end`, both kept.
    fn read(&self, from: u64, end: u64) -> Result<Vec<u8>, String>;
    /// How it is cut, when it is a list of pieces of its own.
    fn cut(&self) -> Option<Cut> {
        None
    }
}

/// A source that is a list of short transport streams and not one file: how long each runs, and the picture's
/// size. Its `size` is then how many there are, and `read(n, n)` gives the nth whole.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub secs: Vec<f64>,
    pub width: u32,
    pub height: u32,
}

/// A video's pieces read from YouTube; refused midway, their links having run out, fresh ones are asked for.
pub struct Listed {
    pieces: Mutex<sugar_net::hls::Pieces>,
    renew: Box<dyn Fn() -> Result<sugar_net::hls::Pieces, String> + Send + Sync>,
}

impl Listed {
    pub fn new(
        pieces: sugar_net::hls::Pieces,
        renew: impl Fn() -> Result<sugar_net::hls::Pieces, String> + Send + Sync + 'static,
    ) -> Self {
        Self { pieces: Mutex::new(pieces), renew: Box::new(renew) }
    }

    fn now(&self) -> sugar_net::hls::Pieces {
        self.pieces.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

impl Source for Listed {
    fn size(&self) -> u64 {
        self.now().links.len() as u64
    }

    fn kind(&self) -> &'static str {
        "m3u8"
    }

    fn read(&self, from: u64, _: u64) -> Result<Vec<u8>, String> {
        let had = self.now();
        match had.read(from as usize) {
            Err(sugar_net::Error::Status(403)) => {}
            got => return got.map_err(|e| e.to_string()),
        }
        let fresh = (self.renew)().map_err(|e| format!("HTTP 403, and no fresh links: {e}"))?;
        let count = had.links.len();
        if fresh.links.len() != count {
            return Err(format!("HTTP 403, and the fresh links are of another video, {} pieces", fresh.links.len()));
        }
        crate::log::note(&format!("video stream: piece {from} of {count} refused, read on by fresh links"));
        let got = fresh.read(from as usize).map_err(|e| e.to_string());
        *self.pieces.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = fresh;
        got
    }

    fn cut(&self) -> Option<Cut> {
        let p = self.now();
        Some(Cut { secs: p.links.iter().map(|l| l.1).collect(), width: p.width, height: p.height })
    }
}

impl Source for sugar_net::http::Remote {
    fn size(&self) -> u64 {
        self.size
    }

    fn kind(&self) -> &'static str {
        self.kind
    }

    fn read(&self, from: u64, end: u64) -> Result<Vec<u8>, String> {
        sugar_net::http::Remote::read(self, from, end).map_err(|e| e.to_string())
    }
}

/// A file read from YouTube whose link may be refused midway, its address having run out: on a refusal it asks
/// for a fresh link and reads on from where it was.
pub struct Renewing {
    remote: Mutex<sugar_net::http::Remote>,
    renew: Box<dyn Fn() -> Result<sugar_net::http::Remote, String> + Send + Sync>,
}

impl Renewing {
    pub fn new(
        remote: sugar_net::http::Remote,
        renew: impl Fn() -> Result<sugar_net::http::Remote, String> + Send + Sync + 'static,
    ) -> Self {
        Self { remote: Mutex::new(remote), renew: Box::new(renew) }
    }

    fn now(&self) -> sugar_net::http::Remote {
        self.remote.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

impl Source for Renewing {
    fn size(&self) -> u64 {
        self.now().size
    }

    fn kind(&self) -> &'static str {
        self.now().kind
    }

    fn read(&self, from: u64, end: u64) -> Result<Vec<u8>, String> {
        let had = self.now();
        match had.read(from, end) {
            Err(sugar_net::Error::Status(403)) => {}
            got => return got.map_err(|e| e.to_string()),
        }
        // Its client's files are not asked for pictures again: another's, or its pieces, are.
        if let Some((_, agent)) = had.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("user-agent")) {
            sugar_net::youtube::note_files_refused(agent);
        }
        let fresh = (self.renew)().map_err(|e| format!("HTTP 403, and no fresh link: {e}"))?;
        if fresh.size != had.size {
            return Err(format!("HTTP 403, and the fresh link is of another file, {} bytes", fresh.size));
        }
        crate::log::note(&format!("video stream: refused at {from} of {}, read on by a fresh link", had.size));
        let got = fresh.read(from, end).map_err(|e| e.to_string());
        *self.remote.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = fresh;
        got
    }
}

/// The size of a piece fetched at once.
pub const PIECE: u64 = 512 << 10;
/// Pieces kept behind where the decoder reads, for the little steps back a demuxer takes.
const BEHIND: u64 = 2;
/// Tries for one piece before the stream is given up.
const TRIES: u32 = 3;

struct Held {
    pieces: BTreeMap<u64, Arc<Vec<u8>>>,
    /// The piece the decoder read last.
    at: u64,
    /// A piece a reader waits for.
    waited: Option<u64>,
    failed: Option<String>,
}

struct Inner {
    src: Box<dyn Source>,
    cut: Option<Cut>,
    piece: u64,
    held: Mutex<Held>,
    moved: Condvar,
    /// Bytes to hold ahead of the decoder.
    ahead: AtomicU64,
    /// Bytes fetched in all, counting those fetched again.
    fetched: AtomicU64,
    quit: AtomicBool,
}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn pieces(&self) -> u64 {
        self.src.size().div_ceil(self.piece)
    }

    /// The piece holding byte `at`, waited for until fetched, or until `wait` has passed.
    fn piece_at(&self, at: u64, wait: Option<Duration>) -> Result<Arc<Vec<u8>>, String> {
        let deadline = wait.map(|w| Instant::now() + w);
        let n = at / self.piece;
        let mut h = self.lock();
        h.at = n;
        loop {
            if self.quit.load(Relaxed) {
                return Err("stopped".into());
            }
            if let Some(p) = h.pieces.get(&n) {
                let p = p.clone();
                if h.waited == Some(n) {
                    h.waited = None;
                }
                drop(h);
                self.moved.notify_all();
                return Ok(p);
            }
            if let Some(why) = &h.failed {
                return Err(why.clone());
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err("timed out".into());
            }
            h.waited = Some(n);
            self.moved.notify_all();
            h = self.moved.wait_timeout(h, Duration::from_millis(200)).map_or_else(|e| e.into_inner().0, |r| r.0);
        }
    }

    /// The next piece to fetch: one a reader waits for, else the first missing within reach ahead.
    fn next(&self, h: &Held) -> Option<u64> {
        if let Some(n) = h.waited.filter(|n| !h.pieces.contains_key(n)) {
            return Some(n);
        }
        let ahead = self.ahead.load(Relaxed).div_ceil(self.piece).max(1);
        (h.at..(h.at + ahead).min(self.pieces())).find(|n| !h.pieces.contains_key(n))
    }

    /// Fetches pieces as they are wanted, dropping those left behind, until the stream is let go.
    fn fetch(&self) {
        let mut tries = 0;
        while !self.quit.load(Relaxed) {
            let n = {
                let mut h = self.lock();
                // Behind the decoder: dropped, all but the very first, where a file says what it holds.
                let keep = h.at.saturating_sub(BEHIND);
                let ahead = self.ahead.load(Relaxed).div_ceil(self.piece).max(1);
                let at = h.at;
                h.pieces.retain(|&k, _| k == 0 || (keep..=at + ahead).contains(&k));
                match self.next(&h) {
                    Some(n) => n,
                    None => {
                        let _ = self.moved.wait_timeout(h, Duration::from_millis(200));
                        continue;
                    }
                }
            };
            let from = n * self.piece;
            let end = (from + self.piece).min(self.src.size()) - 1;
            match self.src.read(from, end) {
                Ok(bytes) if bytes.len() as u64 == end + 1 - from || (self.cut.is_some() && !bytes.is_empty()) => {
                    tries = 0;
                    self.fetched.fetch_add(bytes.len() as u64, Relaxed);
                    self.lock().pieces.insert(n, Arc::new(bytes));
                    self.moved.notify_all();
                }
                got => {
                    tries += 1;
                    if tries >= TRIES {
                        let why = match got {
                            Err(e) => e,
                            Ok(b) => format!("{} bytes where {} were asked", b.len(), end + 1 - from),
                        };
                        self.lock().failed = Some(why);
                        self.moved.notify_all();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        }
    }
}

/// A video being streamed, read by its decoder at [`Stream::url`]; let go, it stops.
pub struct Stream {
    inner: Arc<Inner>,
    url: String,
    port: u16,
}

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stream").field("url", &self.url).finish_non_exhaustive()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.inner.quit.store(true, Relaxed);
        self.inner.moved.notify_all();
        OPEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|(u, _)| *u != self.url);
        // The server waits for a caller: one last, to let it see it is done.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

impl Stream {
    /// Starts fetching `src` from its start, `piece` bytes at a time, to hold `ahead` bytes before the decoder.
    pub fn new(src: Box<dyn Source>, piece: u64, ahead: u64) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let url = format!("http://127.0.0.1:{port}/video.{}", src.kind());
        let cut = src.cut();
        // A source cut in pieces of its own is counted in them, not in bytes: `ahead` too.
        let piece = if cut.is_some() { 1 } else { piece };
        let inner = Arc::new(Inner {
            src,
            cut,
            piece: piece.max(1),
            held: Mutex::new(Held { pieces: BTreeMap::new(), at: 0, waited: None, failed: None }),
            moved: Condvar::new(),
            ahead: AtomicU64::new(ahead),
            fetched: AtomicU64::new(0),
            quit: AtomicBool::new(false),
        });
        let i = inner.clone();
        std::thread::spawn(move || i.fetch());
        let mut open = OPEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        open.push((url.clone(), Arc::downgrade(&inner)));
        drop(open);
        let i = inner.clone();
        std::thread::spawn(move || {
            for c in listener.incoming() {
                if i.quit.load(Relaxed) {
                    return;
                }
                let Ok(c) = c else { continue };
                let i = i.clone();
                std::thread::spawn(move || serve(&i, c));
            }
        });
        Ok(Self { inner, url, port })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn size(&self) -> u64 {
        self.inner.src.size()
    }

    /// How many seconds to hold ahead of the decoder, of a video `secs` long.
    pub fn hold(&self, ahead: f64, secs: f64) {
        let bytes = (self.size() as f64 * (ahead / secs.max(1.0))).max(self.inner.piece as f64) as u64;
        if self.inner.ahead.swap(bytes, Relaxed) != bytes {
            self.inner.moved.notify_all();
        }
    }

    /// Bytes fetched so far, counting any fetched again.
    pub fn fetched(&self) -> u64 {
        self.inner.fetched.load(Relaxed)
    }
}

/// The streams still open, by their links, so a decoder handed only a link can read one directly.
static OPEN: Mutex<Vec<(String, Weak<Inner>)>> = Mutex::new(Vec::new());

/// How long a read waits for its bytes before the decoder is told the stream failed.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "phones read streams by it"))]
const READ_WAIT: Duration = Duration::from_secs(20);

/// The reader of the stream at `url`, while it is open.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "phones read streams by it"))]
pub fn reader(url: &str) -> Option<Reader> {
    let open = OPEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let inner = open.iter().find(|(u, _)| u == url).and_then(|(_, w)| w.upgrade())?;
    Some(Reader { inner, wait: READ_WAIT, told: std::sync::atomic::AtomicBool::new(false) })
}

/// Reads a stream at any place, waiting for the pieces it needs, as a phone's media extractor asks.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "phones read streams by it"))]
pub struct Reader {
    inner: Arc<Inner>,
    wait: Duration,
    /// Whether a failed read was told to the log yet.
    told: std::sync::atomic::AtomicBool,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "phones read streams by it"))]
impl Reader {
    pub fn size(&self) -> u64 {
        self.inner.src.size()
    }

    /// How the stream is cut, when it is a list of pieces of its own.
    pub fn cut(&self) -> Option<&Cut> {
        self.inner.cut.as_ref()
    }

    /// Piece `n` of a stream cut in pieces of its own, waited for until it has come.
    pub fn piece(&self, n: u64) -> Result<Arc<Vec<u8>>, String> {
        self.inner.piece_at(n, Some(self.wait)).inspect_err(|why| {
            if !self.told.swap(true, Relaxed) {
                crate::log::note(&format!("video stream: piece {n} of {} failed: {why}", self.size()));
            }
        })
    }

    /// Fills `buf` from byte `at` on, across pieces: the bytes read, 0 at the end, -1 when the stream failed,
    /// stopped or its bytes did not come in time.
    pub fn read_at(&self, at: u64, buf: &mut [u8]) -> isize {
        let size = self.size();
        if at >= size || buf.is_empty() {
            return 0;
        }
        let want = buf.len().min((size - at) as usize);
        let mut done = 0;
        while done < want {
            let pos = at + done as u64;
            let p = match self.inner.piece_at(pos, Some(self.wait)) {
                Ok(p) => p,
                Err(why) => {
                    if !self.told.swap(true, Relaxed) {
                        crate::log::note(&format!("video stream: read at {pos} of {size} failed: {why}"));
                    }
                    return if done > 0 { done as isize } else { -1 };
                }
            };
            let start = (pos % self.inner.piece) as usize;
            let n = (p.len() - start).min(want - done);
            buf[done..done + n].copy_from_slice(&p[start..start + n]);
            done += n;
        }
        done as isize
    }
}

/// Answers one request for a range of the stream, sending each piece as it comes.
fn serve(inner: &Inner, mut c: TcpStream) {
    let _ = c.set_read_timeout(Some(Duration::from_secs(10)));
    let mut head = Vec::new();
    {
        let mut r = BufReader::new(&c);
        let mut line = String::new();
        while r.read_line(&mut line).is_ok_and(|n| n > 0) {
            if line.trim().is_empty() {
                break;
            }
            head.push(std::mem::take(&mut line));
        }
    }
    let Some(first) = head.first() else { return };
    let only_head = first.starts_with("HEAD ");
    if let Some(cut) = &inner.cut {
        return serve_cut(inner, cut, first.split(' ').nth(1).unwrap_or_default(), only_head, c);
    }
    let size = inner.src.size();
    let range = head.iter().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if !k.trim().eq_ignore_ascii_case("range") {
            return None;
        }
        let (a, b) = v.trim().strip_prefix("bytes=")?.split_once('-')?;
        let a: u64 = a.trim().parse().ok()?;
        let b: u64 = b.trim().parse().unwrap_or(size - 1).min(size - 1);
        Some((a, b))
    });
    let kind = if inner.src.kind() == "webm" { "video/webm" } else { "video/mp4" };
    let (from, end, answer) = match range {
        Some((a, _)) if a >= size => {
            let _ = c.write_all(
                format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            );
            return;
        }
        Some((a, b)) => (a, b, format!("206 Partial Content\r\nContent-Range: bytes {a}-{b}/{size}")),
        None => (0, size - 1, "200 OK".to_owned()),
    };
    let head = format!(
        "HTTP/1.1 {answer}\r\nContent-Type: {kind}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        end + 1 - from
    );
    if c.write_all(head.as_bytes()).is_err() || only_head {
        return;
    }
    let mut at = from;
    while at <= end {
        let Ok(p) = inner.piece_at(at, None) else { return };
        let start = (at % inner.piece) as usize;
        let stop = (p.len()).min(start + (end + 1 - at) as usize);
        if c.write_all(&p[start..stop]).is_err() {
            return;
        }
        at += (stop - start) as u64;
    }
}

/// Answers a request of a stream cut in pieces of its own: the list of them, as FFmpeg reads one, or a piece.
fn serve_cut(inner: &Inner, cut: &Cut, path: &str, only_head: bool, mut c: TcpStream) {
    let name = path.trim_start_matches('/');
    let (kind, body) = if name.ends_with(".m3u8") {
        let longest = cut.secs.iter().fold(1.0_f64, |a, &s| a.max(s)).ceil();
        let mut list =
            format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{longest}\n#EXT-X-PLAYLIST-TYPE:VOD\n");
        for (n, secs) in cut.secs.iter().enumerate() {
            list.push_str(&format!("#EXTINF:{secs:.6},\n{n}.ts\n"));
        }
        list.push_str("#EXT-X-ENDLIST\n");
        ("application/vnd.apple.mpegurl", Arc::new(list.into_bytes()))
    } else {
        let piece = name.strip_suffix(".ts").and_then(|n| n.parse::<u64>().ok()).filter(|&n| n < inner.src.size());
        match piece.map(|n| inner.piece_at(n, None)) {
            Some(Ok(p)) => ("video/mp2t", p),
            Some(Err(_)) => return,
            None => {
                let _ = c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                return;
            }
        }
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if c.write_all(head.as_bytes()).is_ok() && !only_head {
        let _ = c.write_all(&body);
    }
}

#[cfg(test)]
/// Bytes from memory, `wait` long for each piece, as a slow line gives them.
pub(crate) struct Slow {
    pub(crate) bytes: Vec<u8>,
    pub(crate) wait: Duration,
}

#[cfg(test)]
impl Source for Slow {
    fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn kind(&self) -> &'static str {
        "mp4"
    }

    fn read(&self, from: u64, end: u64) -> Result<Vec<u8>, String> {
        std::thread::sleep(self.wait);
        Ok(self.bytes[from as usize..=end as usize].to_vec())
    }
}

#[cfg(test)]
/// Pieces from memory, each `secs` long, `wait` long in coming; which were asked for is kept.
pub(crate) struct Pieces {
    pub(crate) pieces: Vec<Vec<u8>>,
    pub(crate) secs: f64,
    pub(crate) size: (u32, u32),
    pub(crate) wait: Duration,
    pub(crate) asked: Arc<Mutex<Vec<u64>>>,
}

#[cfg(test)]
impl Source for Pieces {
    fn size(&self) -> u64 {
        self.pieces.len() as u64
    }

    fn kind(&self) -> &'static str {
        "m3u8"
    }

    fn read(&self, from: u64, _: u64) -> Result<Vec<u8>, String> {
        std::thread::sleep(self.wait);
        self.asked.lock().expect("asked").push(from);
        Ok(self.pieces[from as usize].clone())
    }

    fn cut(&self) -> Option<Cut> {
        Some(Cut { secs: vec![self.secs; self.pieces.len()], width: self.size.0, height: self.size.1 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn get(url: &str, range: &str) -> Vec<u8> {
        let rest = url.strip_prefix("http://").expect("http");
        let (host, path) = rest.split_once('/').expect("path");
        let mut c = TcpStream::connect(host).expect("connect");
        write!(c, "GET /{path} HTTP/1.1\r\nHost: {host}\r\nRange: bytes={range}\r\n\r\n").expect("ask");
        let mut all = Vec::new();
        c.read_to_end(&mut all).expect("read");
        let at = all.windows(4).position(|w| w == b"\r\n\r\n").expect("head") + 4;
        all.split_off(at)
    }

    #[test]
    fn ranges_are_served_and_only_a_window_is_held() {
        let bytes: Vec<u8> = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let s = Stream::new(Box::new(Slow { bytes: bytes.clone(), wait: Duration::ZERO }), 1000, 3000).expect("stream");
        assert_eq!(get(s.url(), "0-9"), bytes[..10]);
        assert_eq!(get(s.url(), "54321-60000"), bytes[54321..=60000]);
        assert_eq!(get(s.url(), "99990-"), bytes[99990..]);
        std::thread::sleep(Duration::from_millis(300));
        let held = s.inner.lock().pieces.len() as u64;
        assert!(held <= 1 + BEHIND + 1 + 3, "{held} pieces held");
        assert!(s.fetched() < bytes.len() as u64, "the whole file was fetched");
    }

    fn reader_of(bytes: &[u8], piece: u64, ahead: u64) -> (Stream, Reader) {
        let src = Slow { bytes: bytes.to_vec(), wait: Duration::from_millis(5) };
        let s = Stream::new(Box::new(src), piece, ahead).expect("stream");
        let r = reader(s.url()).expect("open");
        (s, r)
    }

    #[test]
    fn reads_cross_pieces_and_seek_both_ways() {
        let bytes: Vec<u8> = (0..50_000u32).map(|i| (i * 13 % 251) as u8).collect();
        let (_s, r) = reader_of(&bytes, 1000, 2000);
        assert_eq!(r.size(), 50_000);
        let mut buf = vec![0u8; 3500];
        assert_eq!(r.read_at(700, &mut buf), 3500);
        assert_eq!(buf, bytes[700..4200]);
        assert_eq!(r.read_at(40_123, &mut buf), 3500);
        assert_eq!(buf, bytes[40_123..43_623]);
        assert_eq!(r.read_at(5, &mut buf[..10]), 10);
        assert_eq!(buf[..10], bytes[5..15]);
    }

    #[test]
    fn reads_stop_at_the_end() {
        let bytes: Vec<u8> = (0..2500u32).map(|i| i as u8).collect();
        let (_s, r) = reader_of(&bytes, 1000, 1000);
        let mut buf = vec![0u8; 800];
        assert_eq!(r.read_at(2000, &mut buf), 500);
        assert_eq!(buf[..500], bytes[2000..]);
        assert_eq!(r.read_at(2500, &mut buf), 0);
        assert_eq!(r.read_at(9999, &mut buf), 0);
    }

    #[test]
    fn a_failed_or_gone_stream_reads_as_an_error() {
        struct Broken;
        impl Source for Broken {
            fn size(&self) -> u64 {
                10_000
            }
            fn kind(&self) -> &'static str {
                "webm"
            }
            fn read(&self, _: u64, _: u64) -> Result<Vec<u8>, String> {
                Err("refused".into())
            }
        }
        let s = Stream::new(Box::new(Broken), 1000, 1000).expect("stream");
        let r = reader(s.url()).expect("open");
        let mut buf = [0u8; 10];
        assert_eq!(r.read_at(0, &mut buf), -1);
        let url = s.url().to_owned();
        drop(r);
        drop(s);
        assert!(reader(&url).is_none());
    }

    #[test]
    fn a_list_of_pieces_is_served_as_one_and_read_piece_by_piece() {
        let asked: Arc<Mutex<Vec<u64>>> = Arc::default();
        let pieces: Vec<Vec<u8>> = (0..20u8).map(|n| vec![n; 500 + usize::from(n)]).collect();
        let (wait, size) = (Duration::from_millis(5), (640, 360));
        let src = Pieces { pieces: pieces.clone(), secs: 2.0, size, wait, asked: asked.clone() };
        let s = Stream::new(Box::new(src), PIECE, 1).expect("stream");
        assert!(s.url().ends_with("/video.m3u8"), "{}", s.url());
        let list = String::from_utf8(get(s.url(), "0-")).expect("text");
        assert_eq!(list.matches("#EXTINF:2.000000,").count(), 20, "{list}");
        assert!(list.contains("\n19.ts\n#EXT-X-ENDLIST"), "{list}");
        let piece = |n: u32| get(&s.url().replace("video.m3u8", &format!("{n}.ts")), "0-");
        assert_eq!(piece(12), pieces[12]);
        assert!(piece(20).is_empty());
        let r = reader(s.url()).expect("open");
        assert_eq!(r.cut().map(|c| (c.secs.len(), c.width, c.height)), Some((20, 640, 360)));
        assert_eq!(*r.piece(13).expect("piece"), pieces[13]);
        // Six seconds of forty held ahead: three pieces from the one read, and none far from it.
        s.hold(6.0, 40.0);
        std::thread::sleep(Duration::from_millis(300));
        let asked = asked.lock().expect("asked").clone();
        assert!(asked.contains(&14) && asked.contains(&15), "{asked:?}");
        assert!(!asked.contains(&5) && !asked.contains(&19), "{asked:?}");
        assert_eq!(s.fetched(), asked.iter().map(|&n| 500 + n).sum::<u64>());
    }

    #[test]
    fn a_read_gives_up_when_its_bytes_do_not_come() {
        let src = Slow { bytes: vec![1; 4000], wait: Duration::from_secs(2) };
        let s = Stream::new(Box::new(src), 1000, 1000).expect("stream");
        let r = Reader { inner: s.inner.clone(), wait: Duration::from_millis(100), told: Default::default() };
        let mut buf = [0u8; 10];
        let t = Instant::now();
        assert_eq!(r.read_at(3500, &mut buf), -1);
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}
