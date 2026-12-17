//! A video read as it plays rather than downloaded first: its bytes are fetched in pieces a little ahead of where
//! the decoder reads and dropped once behind it, so only a window of it is ever held, in memory. The decoder
//! reads it over HTTP from a server on this device alone, the same way on phones (the media extractor) and
//! computers (FFmpeg), its seeks asking for the ranges they need.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Where a stream's bytes come from.
pub trait Source: Send + Sync {
    fn size(&self) -> u64;
    /// What it is: "mp4" or "webm".
    fn kind(&self) -> &'static str;
    /// Bytes `from` to `end`, both kept.
    fn read(&self, from: u64, end: u64) -> Result<Vec<u8>, String>;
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

    /// The piece holding byte `at`, waited for until fetched.
    fn piece_at(&self, at: u64) -> Result<Arc<Vec<u8>>, String> {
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
                Ok(bytes) if bytes.len() as u64 == end + 1 - from => {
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
        let inner = Arc::new(Inner {
            src,
            piece: piece.max(1),
            held: Mutex::new(Held { pieces: BTreeMap::new(), at: 0, waited: None, failed: None }),
            moved: Condvar::new(),
            ahead: AtomicU64::new(ahead),
            fetched: AtomicU64::new(0),
            quit: AtomicBool::new(false),
        });
        let i = inner.clone();
        std::thread::spawn(move || i.fetch());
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
        let Ok(p) = inner.piece_at(at) else { return };
        let start = (at % inner.piece) as usize;
        let stop = (p.len()).min(start + (end + 1 - at) as usize);
        if c.write_all(&p[start..stop]).is_err() {
            return;
        }
        at += (stop - start) as u64;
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
}
