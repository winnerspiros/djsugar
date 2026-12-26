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
    /// Asks for fresh links, when it has any to ask for, as pieces failing again and again may have gone stale.
    fn renew(&self) -> Result<(), String> {
        Err("it has no links to renew".into())
    }
    /// Turns to another picture of the same video, when there is one: how that one is cut.
    fn fall_back(&self) -> Result<Cut, String> {
        Err("it has no other picture".into())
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
    /// Turned to another picture than the one asked: fresh links, which are the one asked's, would not fit.
    fell: AtomicBool,
    renew: Box<dyn Fn() -> Result<sugar_net::hls::Pieces, String> + Send + Sync>,
}

impl Listed {
    pub fn new(
        pieces: sugar_net::hls::Pieces,
        renew: impl Fn() -> Result<sugar_net::hls::Pieces, String> + Send + Sync + 'static,
    ) -> Self {
        Self { pieces: Mutex::new(pieces), fell: AtomicBool::new(false), renew: Box::new(renew) }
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
        self.renew().map_err(|e| format!("HTTP 403, and {e}"))?;
        crate::log::note(&format!(
            "video stream: piece {} of {} refused, read on by fresh links",
            from + 1,
            had.links.len()
        ));
        self.now().read(from as usize).map_err(|e| e.to_string())
    }

    fn cut(&self) -> Option<Cut> {
        let p = self.now();
        Some(Cut { secs: p.links.iter().map(|l| l.1).collect(), width: p.width, height: p.height })
    }

    fn renew(&self) -> Result<(), String> {
        if self.fell.load(Relaxed) {
            return Err("no fresh links for a picture fallen back to".into());
        }
        let fresh = (self.renew)().map_err(|e| format!("no fresh links: {e}"))?;
        let count = self.now().links.len();
        if fresh.links.len() != count {
            return Err(format!(
                "the fresh links are of another video, {} pieces where {count} were",
                fresh.links.len()
            ));
        }
        *self.pieces.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = fresh;
        Ok(())
    }

    fn fall_back(&self) -> Result<Cut, String> {
        let next = self.now().fall_back().map_err(|e| e.to_string())?;
        *self.pieces.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = next;
        self.fell.store(true, Relaxed);
        self.cut().ok_or_else(|| "no cut".into())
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
            sugar_net::youtube::note_files_refused(agent, had.links.first().map_or("", String::as_str));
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
/// Tries for one piece before it is given up, the wait before each try after the first doubling from `RETRY`;
/// the links are renewed before the last.
const TRIES: u32 = 5;
const RETRY: Duration = Duration::from_millis(300);

struct Held {
    pieces: BTreeMap<u64, Arc<Vec<u8>>>,
    /// The piece the decoder read last.
    at: u64,
    /// A piece a reader waits for.
    waited: Option<u64>,
    /// Whether a reader has asked yet: a stream in pieces of its own starts where it is first asked, not at 0.
    asked: bool,
    /// The piece given up on, and why.
    failed: Option<(u64, String)>,
    /// Pieces being fetched now, by the fetcher or by a reader that would not wait behind it.
    inflight: Vec<u64>,
}

struct Inner {
    src: Box<dyn Source>,
    cut: Mutex<Option<Cut>>,
    piece: u64,
    held: Mutex<Held>,
    moved: Condvar,
    /// Bytes to hold ahead of the decoder.
    ahead: AtomicU64,
    /// Bytes fetched in all, counting those fetched again.
    fetched: AtomicU64,
    quit: AtomicBool,
    /// Off the screen: nothing more is fetched ahead, what is held is kept.
    paused: AtomicBool,
}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn cut(&self) -> Option<Cut> {
        self.cut.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    fn pieces(&self) -> u64 {
        self.src.size().div_ceil(self.piece)
    }

    /// The piece holding byte `at`, waited for until fetched, or until `wait` has passed.
    fn piece_at(self: &Arc<Self>, at: u64, wait: Option<Duration>) -> Result<Arc<Vec<u8>>, String> {
        let deadline = wait.map(|w| Instant::now() + w);
        let n = at / self.piece;
        let mut h = self.lock();
        h.at = n;
        h.asked = true;
        let mut tried = false;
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
            if let Some((_, why)) = h.failed.as_ref().filter(|f| f.0 == n) {
                return Err(why.clone());
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err("timed out".into());
            }
            // The fetcher busy with another (the file's start while its index is asked at its end, or the reach
            // ahead), the piece is fetched at once, beside it, once, on its own thread so this read keeps its
            // deadline; given up, it is left to the fetcher.
            if !tried && !h.inflight.is_empty() && !h.inflight.contains(&n) {
                tried = true;
                h.inflight.push(n);
                let me = Arc::clone(self);
                std::thread::spawn(move || me.fetch_beside(n));
            }
            h.waited = Some(n);
            self.moved.notify_all();
            let nap = deadline.map_or(Duration::from_millis(200), |d| {
                d.saturating_duration_since(Instant::now()).clamp(Duration::from_millis(1), Duration::from_millis(200))
            });
            h = self.moved.wait_timeout(h, nap).map_or_else(|e| e.into_inner().0, |r| r.0);
        }
    }

    /// Fetches piece `n` beside the fetcher and wakes whoever waits for it.
    fn fetch_beside(&self, n: u64) {
        let from = n * self.piece;
        let end = (from + self.piece).min(self.src.size()).saturating_sub(1);
        let cut = self.cut.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some();
        let got = self.src.read(from, end).ok().filter(|b| b.len() as u64 == end + 1 - from || cut && !b.is_empty());
        let mut h = self.lock();
        h.inflight.retain(|&k| k != n);
        if let Some(b) = got {
            self.fetched.fetch_add(b.len() as u64, Relaxed);
            h.pieces.insert(n, Arc::new(b));
        }
        drop(h);
        self.moved.notify_all();
    }

    /// The next piece to fetch: one a reader waits for, else the first missing within reach ahead.
    fn next(&self, h: &Held) -> Option<u64> {
        let failed = |n: &u64| h.failed.as_ref().is_some_and(|f| f.0 == *n) || h.inflight.contains(n);
        if let Some(n) = h.waited.filter(|n| !h.pieces.contains_key(n) && !failed(n)) {
            return Some(n);
        }
        if self.paused.load(Relaxed) {
            return None;
        }
        // Not yet asked, a stream in pieces fetches only its first, for a video that starts from its start.
        let ahead = match self.cut.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some() && !h.asked {
            true => 1,
            false => self.ahead.load(Relaxed).div_ceil(self.piece).max(1),
        };
        (h.at..(h.at + ahead).min(self.pieces())).find(|n| !h.pieces.contains_key(n) && !failed(n))
    }

    /// Fetches pieces as they are wanted, dropping those left behind, until the stream is let go.
    fn fetch(&self) {
        while !self.quit.load(Relaxed) {
            let n = {
                let mut h = self.lock();
                // Behind the decoder: dropped, all but the very first, where a file says what it holds.
                let keep = h.at.saturating_sub(BEHIND);
                let ahead = self.ahead.load(Relaxed).div_ceil(self.piece).max(1);
                let at = h.at;
                h.pieces.retain(|&k, _| k == 0 || (keep..=at + ahead).contains(&k));
                match self.next(&h) {
                    Some(n) => {
                        h.inflight.push(n);
                        n
                    }
                    None => {
                        let _ = self.moved.wait_timeout(h, Duration::from_millis(200));
                        continue;
                    }
                }
            };
            let from = n * self.piece;
            let end = (from + self.piece).min(self.src.size()) - 1;
            let cut = self.cut.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some();
            let (name, count) = (if cut { n + 1 } else { from }, self.src.size());
            let began = Instant::now();
            let mut tries = 0;
            let got = loop {
                tries += 1;
                let why = match self.src.read(from, end) {
                    Ok(bytes) if bytes.len() as u64 == end + 1 - from || (cut && !bytes.is_empty()) => break Ok(bytes),
                    Ok(b) => format!("{} bytes where {} were asked", b.len(), end + 1 - from),
                    Err(e) => e,
                };
                if tries >= TRIES || self.quit.load(Relaxed) {
                    break Err(why);
                }
                let wait = RETRY * 2u32.pow(tries - 1);
                crate::log::note(&format!(
                    "video stream: piece {name} of {count} failed on try {tries} of {TRIES} ({why}), again in {} ms",
                    wait.as_millis()
                ));
                std::thread::sleep(wait);
                if tries == TRIES - 1 {
                    match self.src.renew() {
                        Ok(()) => crate::log::note(&format!("video stream: piece {name} of {count}: links renewed")),
                        Err(e) => crate::log::note(&format!("video stream: piece {name} of {count}: not renewed, {e}")),
                    }
                }
            };
            let ms = began.elapsed().as_millis();
            match got {
                Ok(bytes) => {
                    if tries > 1 {
                        crate::log::note(&format!(
                            "video stream: piece {name} of {count} read on try {tries} after {ms} ms"
                        ));
                    }
                    self.fetched.fetch_add(bytes.len() as u64, Relaxed);
                    let mut h = self.lock();
                    h.pieces.insert(n, Arc::new(bytes));
                    h.inflight.retain(|&k| k != n);
                }
                Err(why) => {
                    let why = format!("{why}, given up after {tries} tries in {ms} ms");
                    let mut h = self.lock();
                    h.failed = Some((n, why));
                    h.inflight.retain(|&k| k != n);
                }
            }
            self.moved.notify_all();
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
        let cut = Mutex::new(cut);
        let inner = Arc::new(Inner {
            src,
            cut,
            piece: piece.max(1),
            held: Mutex::new(Held {
                pieces: BTreeMap::new(),
                at: 0,
                waited: None,
                asked: false,
                failed: None,
                inflight: Vec::new(),
            }),
            moved: Condvar::new(),
            ahead: AtomicU64::new(ahead),
            fetched: AtomicU64::new(0),
            quit: AtomicBool::new(false),
            paused: AtomicBool::new(false),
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

    /// Stops or starts fetching ahead, as its video leaves the screen or comes back; what is held is kept.
    pub fn pause(&self, paused: bool) {
        if self.inner.paused.swap(paused, Relaxed) != paused {
            let held = self.inner.lock().pieces.len();
            let how = if paused { "paused, off the screen" } else { "goes on" };
            crate::log::note(&format!("video stream {}: {how}, {held} pieces held", self.url));
            self.inner.moved.notify_all();
        }
    }

    /// The lines of its picture, when it comes in pieces of its own.
    pub fn lines(&self) -> Option<u32> {
        self.inner.cut().map(|c| c.height)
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

/// A wait for a piece this long, in milliseconds, is told: the picture stood still for it.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "phones read streams by it"))]
const STALLED: u128 = 250;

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
    pub fn cut(&self) -> Option<Cut> {
        self.inner.cut()
    }

    /// Turns to another picture of the same video, its pieces read afresh: how that one is cut.
    pub fn fall_back(&self) -> Result<Cut, String> {
        let cut = self.inner.src.fall_back()?;
        *self.inner.cut.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(cut.clone());
        let mut h = self.inner.lock();
        (h.pieces, h.failed, h.waited, h.asked) = (BTreeMap::new(), None, None, false);
        drop(h);
        self.told.store(false, Relaxed);
        self.inner.moved.notify_all();
        Ok(cut)
    }

    /// Piece `n` of a stream cut in pieces of its own, waited for until it has come.
    pub fn piece(&self, n: u64) -> Result<Arc<Vec<u8>>, String> {
        let began = Instant::now();
        let got = self.inner.piece_at(n, Some(self.wait));
        let ms = began.elapsed().as_millis();
        if got.is_ok() && ms >= STALLED {
            crate::log::note(&format!("video stream: piece {} of {} waited for, {ms} ms", n + 1, self.size()));
        }
        got.inspect_err(|why| {
            if !self.told.swap(true, Relaxed) {
                crate::log::note(&format!("video stream: piece {} of {} failed: {why}", n + 1, self.size()));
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
fn serve(inner: &Arc<Inner>, mut c: TcpStream) {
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
    if let Some(cut) = &inner.cut() {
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
fn serve_cut(inner: &Arc<Inner>, cut: &Cut, path: &str, only_head: bool, mut c: TcpStream) {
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

    /// Pieces of which some fail a few times, as a phone's line drops them, and one that never comes.
    struct Flaky {
        fails: Mutex<Vec<u32>>,
        asked: Arc<Mutex<Vec<u64>>>,
        renewed: Arc<AtomicU64>,
    }

    impl Source for Flaky {
        fn size(&self) -> u64 {
            4
        }

        fn kind(&self) -> &'static str {
            "m3u8"
        }

        fn read(&self, from: u64, _: u64) -> Result<Vec<u8>, String> {
            self.asked.lock().expect("asked").push(from);
            let mut fails = self.fails.lock().expect("fails");
            let left = &mut fails[from as usize];
            if *left > 0 {
                *left -= 1;
                return Err("the server can't be reached on this connection".into());
            }
            Ok(vec![from as u8; 10])
        }

        fn cut(&self) -> Option<Cut> {
            Some(Cut { secs: vec![2.0; 4], width: 640, height: 266 })
        }

        fn renew(&self) -> Result<(), String> {
            self.renewed.fetch_add(1, Relaxed);
            Ok(())
        }
    }

    #[test]
    fn a_piece_that_fails_for_the_line_is_tried_again() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let renewed = Arc::new(AtomicU64::new(0));
        let src = Flaky { fails: Mutex::new(vec![0, 2, 99, 0]), asked: asked.clone(), renewed: renewed.clone() };
        let s = Stream::new(Box::new(src), PIECE, 1).expect("stream");
        // Not yet asked, only the first piece is fetched, and nothing past it.
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(*asked.lock().expect("asked"), [0]);
        let r = reader(s.url()).expect("reader");
        assert_eq!(*r.piece(1).expect("read on its third try"), vec![1u8; 10]);
        assert_eq!(asked.lock().expect("asked").iter().filter(|&&n| n == 1).count(), 3);
        // One that never comes is given up after its tries, links renewed before the last, and the rest go on.
        assert!(r.piece(2).expect_err("never comes").contains("given up after 5 tries"));
        assert_eq!(renewed.load(Relaxed), 1);
        assert_eq!(*r.piece(3).expect("the one after"), vec![3u8; 10]);
        // Paused, nothing more is fetched ahead.
        s.pause(true);
        let before = asked.lock().expect("asked").len();
        s.hold(8.0, 8.0);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(asked.lock().expect("asked").len(), before);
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
