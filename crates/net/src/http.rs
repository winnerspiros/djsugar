//! A shared HTTP agent and a parallel ranged downloader.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::{Error, Result};

/// One agent for the whole app: its connection pool is reused by every call.
pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| built(true))
}

/// An agent that keeps no connection: an ask that stalled on a kept one, gone dead while the phone slept, is
/// asked again on a new one.
pub fn fresh_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| built(false))
}

fn built(keep: bool) -> ureq::Agent {
    let tls = Arc::new(rustls_rustcrypto::provider());
    let config = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(tls)
                .root_certs(ureq::tls::RootCerts::new_with_certs(&roots()))
                .build(),
        )
        // A phone connects in well under a second; a server that takes longer is down or blocked.
        .timeout_connect(Some(Duration::from_secs(3)))
        .http_status_as_error(false)
        // A download asks one host on up to eight threads and a search asks many hosts at once: kept
        // connections save a TLS handshake each, which costs a phone hundreds of ms.
        .max_idle_connections(if keep { 32 } else { 0 })
        .max_idle_connections_per_host(if keep { 8 } else { 0 })
        .max_idle_age(Duration::from_secs(30))
        .middleware(crate::gate::Gate)
        .build();
    ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::new(), FourFirst::default())
}

/// Resolves as the system does, its IPv4 addresses first and IPv6 only behind them: YouTube refuses asks and file
/// links from IPv6 far more often (yt-dlp #18226, #11868), and a phone on mobile data is often given IPv6 first.
/// The player and its files are then reached by the same family.
#[derive(Debug, Default)]
struct FourFirst(ureq::unversioned::resolver::DefaultResolver);

impl ureq::unversioned::resolver::Resolver for FourFirst {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> std::result::Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut addrs = self.0.resolve(uri, config, timeout)?;
        addrs.sort_by_key(std::net::SocketAddr::is_ipv6);
        let host = uri.host().unwrap_or_default();
        static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if (host.ends_with("youtube.com") || host.ends_with("googlevideo.com"))
            && !TOLD.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            let six = addrs.iter().any(std::net::SocketAddr::is_ipv6);
            let family =
                if addrs.first().is_some_and(std::net::SocketAddr::is_ipv4) { "IPv4" } else { "IPv6, no IPv4 given" };
            crate::note(&format!("net: {host} is asked over {family}{}", if six { ", IPv6 behind it" } else { "" }));
        }
        Ok(addrs)
    }
}

/// Mozilla's root certificates, built in so no platform store is needed.
fn roots() -> Vec<ureq::tls::Certificate<'static>> {
    webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().map(|c| ureq::tls::Certificate::from_der(c.as_ref())).collect()
}

pub(crate) fn net(e: impl std::fmt::Display) -> Error {
    Error::Network(e.to_string())
}

/// Status and body of a reply, the body as JSON when it parses.
pub(crate) fn read(resp: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<(u16, String)> {
    let mut resp = resp.map_err(net)?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().with_config().limit(32 << 20).read_to_string().map_err(net)?;
    Ok((status, body))
}

static LIMIT: std::sync::Mutex<Option<(Option<u64>, Option<u64>)>> = std::sync::Mutex::new(None);

/// The limit the last [`get_if`] was turned down by (403 or 429), once: its `retry-after` seconds and its
/// `x-ratelimit-reset` time, either as the server sent them.
pub fn limited() -> Option<(Option<u64>, Option<u64>)> {
    LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
}

/// Asks for `url` unless it is still what `etag` named: None when the server says so (304), else the body and its
/// new ETag. GitHub's API counts a 304 against no limit.
pub fn get_if(url: &str, etag: Option<&str>, headers: &[(&str, &str)]) -> Result<Option<(String, Option<String>)>> {
    let mut req = agent().get(url);
    if let Some(tag) = etag.filter(|t| !t.is_empty()) {
        req = req.header("If-None-Match", tag);
    }
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut resp = req.config().timeout_global(Some(SENDING)).build().call().map_err(net)?;
    let status = resp.status().as_u16();
    if status == 304 {
        return Ok(None);
    }
    if status == 403 || status == 429 {
        let num = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
        let limit = (num("retry-after"), num("x-ratelimit-reset"));
        *LIMIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(limit);
    }
    if status >= 400 {
        return Err(Error::Status(status));
    }
    let tag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).map(str::to_owned);
    let body = resp.body_mut().with_config().limit(8 << 20).read_to_string().map_err(net)?;
    Ok(Some((body, tag)))
}

/// Downloads `url` into `part` on one connection, going on from the bytes already there (a download broken off,
/// even in an earlier run); a server that ignores the range starts it over. Its whole length when done.
pub fn resume(url: &str, part: &Path, progress: crate::Progress<'_>) -> Result<u64> {
    let had = std::fs::metadata(part).map_or(0, |m| m.len());
    let mut req = agent().get(url);
    if had > 0 {
        req = req.header("Range", &format!("bytes={had}-"));
    }
    let timed = req.config().timeout_recv_response(Some(ANSWER)).timeout_recv_body(Some(Duration::from_secs(3600)));
    let mut resp = timed.build().call().map_err(net)?;
    let status = resp.status().as_u16();
    if status == 416 {
        return Ok(had);
    }
    if status >= 400 {
        return Err(Error::Status(status));
    }
    let from = if status == 206 { had } else { 0 };
    let total = whole_length(status, resp.headers()).unwrap_or(0);
    let mut file = std::fs::OpenOptions::new().create(true).write(true).truncate(from == 0).open(part).map_err(net)?;
    file.seek(SeekFrom::Start(from)).map_err(net)?;
    let mut body = resp.body_mut().with_config().limit(u64::MAX).reader();
    let (mut done, mut buf) = (from, vec![0u8; 1 << 16]);
    loop {
        let n = body.read(&mut buf).map_err(net)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(net)?;
        done += n as u64;
        if !progress(done, total) {
            return Err(Error::Network("stopped".into()));
        }
    }
    file.sync_all().map_err(net)?;
    if total > 0 && done < total {
        return Err(Error::Network(format!("short: {done} of {total}")));
    }
    Ok(done)
}

/// Size of a file at `url`, from a one byte ranged request.
pub fn length(url: &str, headers: &[(&str, &str)]) -> Result<Option<u64>> {
    let mut req = agent().get(url).header("Range", "bytes=0-0");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = req.config().timeout_global(Some(ANSWER)).build().call().map_err(net)?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return Err(Error::Status(status));
    }
    let total = resp.headers().get("content-range").and_then(|v| v.to_str().ok()?.rsplit('/').next()?.parse().ok());
    Ok(total.or_else(|| resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok())))
}

/// Asks for the file's first [`SMALLEST`] bytes: its whole length, and the answer whose body brings them.
fn opening(url: &str, headers: &[(&str, &str)]) -> Result<(Option<u64>, ureq::http::Response<ureq::Body>)> {
    let mut req = agent().get(url).header("Range", &format!("bytes=0-{}", SMALLEST - 1));
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let timed = req.config().timeout_recv_response(Some(ANSWER)).timeout_recv_body(Some(SENDING)).build();
    let resp = timed.call().map_err(net)?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return Err(Error::Status(status));
    }
    Ok((whole_length(status, resp.headers()), resp))
}

/// The whole file's length from a ranged answer's headers: Content-Range names it; a server that ignored the
/// range sends the whole file, whose Content-Length it is.
fn whole_length(status: u16, headers: &ureq::http::HeaderMap) -> Option<u64> {
    let ranged = headers.get("content-range").and_then(|v| v.to_str().ok()?.rsplit('/').next()?.parse().ok());
    let whole = || headers.get("content-length").and_then(|v| v.to_str().ok()?.parse().ok());
    if status == 206 { ranged } else { ranged.or_else(whole) }
}

/// Writes the first bytes' answer into `part` from its start, up to byte `end`; where the piece goes on from. A
/// break in it is no failure: the rest is asked again from there.
fn kept_first(
    mut resp: ureq::http::Response<ureq::Body>,
    part: &Path,
    end: u64,
    buf: &mut [u8],
    wrote: &mut dyn FnMut(u64) -> bool,
) -> Result<u64> {
    let mut out = std::fs::OpenOptions::new().write(true).open(part).map_err(net)?;
    let mut body = resp.body_mut().with_config().limit(u64::MAX).reader();
    let mut at = 0u64;
    while at <= end {
        let want = buf.len().min((end + 1 - at) as usize);
        let Ok(n) = body.read(&mut buf[..want]) else { break };
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(net)?;
        at += n as u64;
        if !wrote(n as u64) {
            return Err(Error::Stopped);
        }
    }
    Ok(at)
}

/// Whether the file at `url` is handed out yet: one byte of it asked for, with little time to answer.
pub fn opens(url: &str, headers: &[(&str, &str)]) -> bool {
    let mut req = agent().get(url).header("Range", "bytes=0-0");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = req.config().timeout_global(Some(Duration::from_millis(1500))).build().call();
    resp.is_ok_and(|r| r.status().as_u16() < 300)
}

/// The links in the order their servers sent a first byte: each is asked at once, given `wait` to connect and
/// answer. Those that sent nothing in time follow in their order; the flag says whether any answered.
pub fn race(urls: &[&str], headers: &[(&str, &str)], wait: Duration) -> (Vec<usize>, bool) {
    let (tx, rx) = std::sync::mpsc::channel();
    for (i, url) in urls.iter().enumerate() {
        let (tx, url) = (tx.clone(), (*url).to_owned());
        let headers: Vec<(String, String)> = headers.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        std::thread::spawn(move || {
            let mut req = agent().get(&url).header("Range", "bytes=0-0");
            for (k, v) in &headers {
                req = req.header(k.as_str(), v.as_str());
            }
            let resp = req.config().timeout_connect(Some(wait)).timeout_global(Some(wait)).build().call();
            match resp {
                Ok(r) if r.status().as_u16() < 300 => {
                    let _ = tx.send(i);
                }
                Ok(_) => {}
                Err(_) => note_unreached(&url),
            }
        });
    }
    drop(tx);
    let mut order: Vec<usize> = rx.recv_timeout(wait).into_iter().collect();
    let answered = !order.is_empty();
    // The first is what counts: the rest are given a moment, not the whole wait.
    if answered {
        std::thread::sleep(Duration::from_millis(30));
        order.extend(rx.try_iter());
    }
    let rest: Vec<usize> = (0..urls.len()).filter(|i| !order.contains(i)).collect();
    order.extend(rest);
    (order, answered)
}

/// How long a server may take to answer a request for a piece, and to send the piece. A piece that runs out of
/// time is asked for again from where it stopped, so a slow line still gets there and a dead one gives up.
const ANSWER: Duration = Duration::from_secs(15);
const SENDING: Duration = Duration::from_secs(40);
/// How long connecting to the server holding a file may take: where another holds it too, and where none does.
/// How long a front asked ahead of a tap waits to connect.
const FRONT_REACH: Duration = Duration::from_millis(1500);
const REACHING: Duration = Duration::from_millis(800);
const REACHING_LAST: Duration = Duration::from_millis(2500);

/// The server a link names, for the log: never the link itself, which can carry a signature.
pub(crate) fn host(url: &str) -> &str {
    url.split("://").nth(1).unwrap_or(url).split(['/', '?', ':']).next().unwrap_or_default()
}

/// Servers that could not be connected to lately, with when: asked last by the downloads that follow.
/// Told of a file link refused part way, with the status: its source learns who gave it.
pub static LINK_REFUSED: OnceLock<fn(&str, u16)> = OnceLock::new();
static UNREACHED: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
const UNREACHED_FOR: Duration = Duration::from_secs(10 * 60);

/// The machine a link names: the part of its host after the front that picked it.
fn machine(url: &str) -> &str {
    let host = host(url);
    host.split_once("---").map_or(host, |(_, m)| m)
}

pub(crate) fn unreached(url: &str) -> bool {
    let mut seen = UNREACHED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    seen.retain(|(_, at)| at.elapsed() < UNREACHED_FOR);
    seen.iter().any(|(m, _)| m == machine(url))
}

pub(crate) fn note_unreached(url: &str) {
    UNREACHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((machine(url).to_owned(), std::time::Instant::now()));
}

/// A file held by one or more servers, read a range at a time as it is wanted rather than all at once.
#[derive(Clone, Debug)]
pub struct Remote {
    /// Its link on each server that holds it, the nearest first.
    pub links: Vec<String>,
    pub headers: Vec<(String, String)>,
    pub size: u64,
    /// What it is: "mp4" or "webm".
    pub kind: &'static str,
    /// Its range asked in the link, as `&range=a-b`, not in a header: YouTube's file servers refuse a stream
    /// read by header ranges from the TV and headset clients.
    pub ranged_link: bool,
}

/// A link asking for bytes `from` to `end`, both kept, in its query.
pub fn ranged(url: &str, from: u64, end: u64) -> String {
    format!("{url}{}range={from}-{end}", if url.contains('?') { '&' } else { '?' })
}

impl Remote {
    /// Bytes `from` to `end`, both kept, from the first server that answers: one out of reach is left for the next
    /// and remembered so, as [`download_any`] does.
    pub fn read(&self, from: u64, end: u64) -> Result<Vec<u8>> {
        let mut links: Vec<&str> = self.links.iter().map(String::as_str).filter(|u| !unreached(u)).collect();
        links.extend(self.links.iter().map(String::as_str).filter(|u| unreached(u)));
        let mut last = Error::Parse("no link");
        for (n, url) in links.iter().enumerate() {
            let reaching = if n + 1 < links.len() { REACHING } else { REACHING_LAST };
            let mut req = if self.ranged_link {
                agent().get(ranged(url, from, end))
            } else {
                agent().get(*url).header("Range", &format!("bytes={from}-{end}"))
            };
            for (k, v) in &self.headers {
                req = req.header(k.as_str(), v.as_str());
            }
            let timed = req
                .config()
                .timeout_connect(Some(reaching))
                .timeout_recv_response(Some(ANSWER))
                .timeout_recv_body(Some(SENDING))
                .build();
            let mut resp = match timed.call() {
                Ok(r) => r,
                Err(
                    ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve)
                    | ureq::Error::HostNotFound
                    | ureq::Error::ConnectionFailed,
                ) => {
                    note_unreached(url);
                    last = Error::Unreachable;
                    continue;
                }
                Err(e) => return Err(net(e)),
            };
            let status = resp.status().as_u16();
            if status >= 400 {
                return Err(Error::Status(status));
            }
            if status == 200 && from > 0 && !self.ranged_link {
                return Err(Error::Parse("the server ignored the range"));
            }
            let mut body = Vec::with_capacity((end + 1 - from) as usize);
            resp.body_mut()
                .with_config()
                .limit(end + 1 - from)
                .reader()
                .take(end + 1 - from)
                .read_to_end(&mut body)
                .map_err(net)?;
            return Ok(body);
        }
        Err(last)
    }
}

/// The most one request asks for; streaming hosts cut longer replies short.
pub const PIECE: u64 = 1 << 20;
/// A server is judged on its speed once it has had this long, in ms.
const SLOW_AFTER_MS: u64 = 3000;
/// Under this, in bytes a second over all connections, the next server holding the file is tried.
const SLOW_BELOW: u64 = 300_000;
/// And the least worth a connection of its own.
const SMALLEST: u64 = 1 << 18;

/// Downloads `url` to `to` in [`PIECE`] ranges on `workers` threads, each resumed
/// up to four times; `size` skips asking the length. A short file is an error.
pub fn download(
    url: &str,
    headers: &[(&str, &str)],
    to: &Path,
    size: Option<u64>,
    workers: u64,
    progress: crate::Progress<'_>,
) -> Result<u64> {
    download_any(&[url], headers, to, size, workers, progress)
}

/// [`download`] of a file several servers hold, `urls` its link on each: one that can't be connected to is
/// left for the next by every thread at once, in the middle of the file as well.
pub fn download_any(
    urls: &[&str],
    headers: &[(&str, &str)],
    to: &Path,
    size: Option<u64>,
    workers: u64,
    progress: crate::Progress<'_>,
) -> Result<u64> {
    download_carrying(urls, headers, to, size, workers, progress, None)
}

/// Where the front of a file of `total` bytes to be kept at `to` is kept when got ahead of a tap: by its length
/// too, so a front of another file of the song is never taken for it.
pub fn front_file(to: &Path, total: u64) -> PathBuf {
    to.with_extension(format!("{}.{total}.front", to.extension().and_then(|e| e.to_str()).unwrap_or("")))
}

/// Gets the first `n` bytes of the file of `total` bytes at `url` into [`front_file`] of `to`; their count.
pub fn get_front(url: &str, headers: &[(&str, &str)], to: &Path, total: u64, n: u64) -> Result<u64> {
    let keep = front_file(to, total);
    if let Ok(m) = std::fs::metadata(&keep) {
        return Ok(m.len());
    }
    let end = n.min(total) - 1;
    let mut req = if url.contains("googlevideo.com/") {
        agent().get(ranged(url, 0, end))
    } else {
        agent().get(url).header("Range", &format!("bytes=0-{end}"))
    };
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    // A front is got ahead, with other links to try: a host that does not connect in this is given up on.
    let timed = req.config().timeout_connect(Some(FRONT_REACH)).timeout_global(Some(ANSWER + SENDING)).build();
    let mut resp = timed.call().map_err(|e| match e {
        ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed => {
            note_unreached(url);
            Error::Unreachable
        }
        e => net(e),
    })?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return Err(Error::Status(status));
    }
    let mut got = Vec::new();
    resp.body_mut().with_config().limit(end + 1).reader().read_to_end(&mut got).map_err(net)?;
    let tmp = keep.with_extension("front.part");
    std::fs::write(&tmp, &got).map_err(net)?;
    std::fs::rename(&tmp, &keep).map_err(net)?;
    Ok(got.len() as u64)
}

/// Puts a front got ahead into `part`, at most `most` bytes: how many. The front is used once and let go.
fn seed_front(front: &Path, part: &Path, most: u64) -> u64 {
    let Ok(bytes) = std::fs::read(front) else { return 0 };
    let _ = std::fs::remove_file(front);
    let n = (bytes.len() as u64).min(most);
    let wrote = std::fs::OpenOptions::new().write(true).open(part).and_then(|mut f| f.write_all(&bytes[..n as usize]));
    if wrote.is_ok() { n } else { 0 }
}

/// Links to the same file from elsewhere, each with the user agent it is asked with, asked for when the one in
/// use is refused part way.
pub type Relink<'a> = &'a (dyn Fn() -> Vec<(String, String)> + Sync);

/// `headers` with the user agent `ua` in place of theirs, where one is given.
fn with_agent<'a>(headers: &[(&'a str, &'a str)], ua: Option<&'a str>) -> Vec<(&'a str, &'a str)> {
    let Some(ua) = ua.filter(|u| !u.is_empty()) else { return headers.to_vec() };
    let mut out: Vec<(&str, &str)> =
        headers.iter().copied().filter(|(k, _)| !k.eq_ignore_ascii_case("User-Agent")).collect();
    out.push(("User-Agent", ua));
    out
}

/// The first `n` bytes of a file, for comparing with another link's: None while they are not all in yet.
fn front_of(part: &Path, n: usize) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(part).ok()?;
    let mut buf = vec![0; n];
    f.read_exact(&mut buf).ok()?;
    buf.iter().any(|&b| b != 0).then_some(buf)
}

/// Whether `url` holds the very file of `total` bytes whose `front` is in: same length and same first bytes. With
/// no front in yet, the length alone says, by the server's word or the link's own `clen`.
fn same_file(url: &str, headers: &[(&str, &str)], total: u64, front: Option<&[u8]>) -> bool {
    let end = front.map_or(0, |f| f.len() as u64 - 1);
    let mut req = if url.contains("googlevideo.com/") {
        agent().get(ranged(url, 0, end))
    } else {
        agent().get(url).header("Range", &format!("bytes=0-{end}"))
    };
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let Ok(mut resp) = req.config().timeout_global(Some(ANSWER + SENDING)).build().call() else { return false };
    let length = resp
        .headers()
        .get("Content-Range")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit_once('/').and_then(|(_, n)| n.parse::<u64>().ok()));
    let length = length.or_else(|| clen(url));
    let Some(front) = front else { return resp.status().as_u16() < 400 && length.is_none_or(|n| n == total) };
    let mut got = Vec::new();
    let read = resp.body_mut().with_config().limit(front.len() as u64).reader().read_to_end(&mut got);
    // A link with the range in its query answers 200 with no Content-Range: its length is told by the client.
    read.is_ok() && got == front && length.is_none_or(|n| n == total)
}

/// The length a YouTube link says its file is, in its query.
fn clen(url: &str) -> Option<u64> {
    url.split_once('?')?.1.split('&').find_map(|p| p.strip_prefix("clen="))?.parse().ok()
}

/// [`download_any`] that, when its links are refused part way, asks `relink` for another link to the same file
/// and carries on at the bytes still missing, into the same part file, so a deck playing its front goes on.
pub fn download_carrying(
    urls: &[&str],
    headers: &[(&str, &str)],
    to: &Path,
    size: Option<u64>,
    workers: u64,
    progress: crate::Progress<'_>,
    relink: Option<Relink<'_>>,
) -> Result<u64> {
    // Two fetches of one file (one got ahead, one of a tap) shared its `.part`: the second truncated the first's
    // and its rename found nothing ("No such file or directory"). The second waits on the first and takes its file.
    // One given up on (a fetch ahead stopped for a tap) leaves the file to this one.
    let mut joined = false;
    loop {
        if let Some(_alone) = Fetching::claim(to) {
            if let Some(m) = std::fs::metadata(to).ok().filter(|_| joined) {
                return Ok(m.len());
            }
            return download_alone(urls, headers, to, size, workers, progress, relink);
        }
        crate::note(&format!("{}: joining the fetch of it already under way", to.display()));
        joined = true;
        while Fetching::busy(to) {
            if !progress(0, 0) {
                return Err(Error::Stopped);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// The files being downloaded now, each by one fetch only.
static FETCHING: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// A file's claim to be downloaded by this fetch alone, let go when dropped.
struct Fetching(PathBuf);

impl Fetching {
    fn all() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
        FETCHING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn claim(to: &Path) -> Option<Self> {
        let mut all = Self::all();
        if all.iter().any(|p| p == to) {
            return None;
        }
        all.push(to.to_owned());
        Some(Self(to.to_owned()))
    }

    fn busy(to: &Path) -> bool {
        Self::all().iter().any(|p| p == to)
    }
}

impl Drop for Fetching {
    fn drop(&mut self) {
        Self::all().retain(|p| *p != self.0);
    }
}

fn download_alone(
    urls: &[&str],
    headers: &[(&str, &str)],
    to: &Path,
    size: Option<u64>,
    workers: u64,
    progress: crate::Progress<'_>,
    relink: Option<Relink<'_>>,
) -> Result<u64> {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
    if urls.is_empty() {
        return Err(Error::Parse("no link"));
    }
    // Servers that could not be reached a moment ago are left for last.
    let mut ordered: Vec<&str> = urls.iter().copied().filter(|u| !unreached(u)).collect();
    ordered.extend(urls.iter().copied().filter(|u| unreached(u)));
    let urls = &ordered[..];
    let url = urls[0];
    let server = AtomicUsize::new(0);
    let part = to.with_extension(format!("{}.part", to.extension().and_then(|e| e.to_str()).unwrap_or("")));
    // Unknown, the length comes with the file's first bytes, which are kept: a probe of one byte cost the start a
    // whole round trip more before any of the file was asked.
    let (total, first) = match size {
        Some(n) => (n, None),
        None => {
            let (total, first) = opening(url, headers)?;
            (total.ok_or(Error::Parse("the server gave no length"))?, Some(first))
        }
    };
    let first = std::sync::Mutex::new(first);
    if total == 0 {
        return Err(Error::Parse("empty stream"));
    }
    let file = std::fs::File::create(&part).map_err(net)?;
    file.set_len(total).map_err(net)?;
    // A small file is cut finer, below; the pieces' sizes are known before any is asked.
    let piece = (total / workers.max(1)).clamp(SMALLEST, PIECE);
    let growing =
        crate::growing::start(Arc::new(crate::growing::Growing::new(part.clone(), to.to_owned(), total, piece)));
    let done = AtomicU64::new(0);
    // The front got ahead of the tap is in at once: the deck sounds before the first piece is asked.
    let seeded =
        if first.lock().is_ok_and(|f| f.is_none()) { seed_front(&front_file(to, total), &part, piece) } else { 0 };
    if seeded > 0 {
        growing.0.wrote(0, seeded);
        growing.0.front_ahead();
        done.store(seeded, Relaxed);
        crate::note(&format!("{seeded} bytes of the front were in before the tap"));
    }
    let next = AtomicU64::new(0);
    // Set by the first thread to find the last server out of reach: the rest stop with it, unsaid.
    let lost = std::sync::atomic::AtomicBool::new(false);
    // When the server in use last changed, in ms since `began`, and how much had come by then: its speed is its own.
    let began = Instant::now();
    let since = AtomicU64::new(0);
    let done_since = AtomicU64::new(0);
    // A server that holds the whole file under this after a few seconds is left for the next that has it.
    let too_slow = |asked: usize| {
        let ms = began.elapsed().as_millis() as u64;
        let (from, had) = (since.load(Relaxed), done_since.load(Relaxed));
        if asked + 1 >= urls.len() || ms < from + SLOW_AFTER_MS {
            return false;
        }
        let rate = (done.load(Relaxed) - had) * 1000 / (ms - from);
        if rate >= SLOW_BELOW || server.compare_exchange(asked, asked + 1, Relaxed, Relaxed).is_err() {
            return false;
        }
        since.store(ms, Relaxed);
        done_since.store(done.load(Relaxed), Relaxed);
        crate::note(&format!("{} sends {} kB/s: asking the next server", host(urls[asked]), rate / 1000));
        true
    };
    // A host that holds each connection to a set speed is faster over more of them: a small file is cut
    // finer, to keep every thread busy.
    let pieces = total.div_ceil(piece);
    // The link carried on with after a refusal part way, once one is had; asked for once a download.
    let fresh: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);
    let relinked = std::sync::atomic::AtomicBool::new(false);
    let carry_on = |failed: &str, status: u16| -> bool {
        if let Some(told) = LINK_REFUSED.get() {
            told(failed, status);
        }
        let mut got = fresh.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((u, _)) = got.as_ref() {
            return u != failed;
        }
        let Some(relink) = relink.filter(|_| !relinked.swap(true, Relaxed)) else { return false };
        let had = done.load(Relaxed);
        // Refused before the front was in, the download still goes on from another link of the same length: given
        // up, the deck waiting on its front had nothing until a whole other fetch came.
        let front = front_of(&part, 1024).filter(|_| had > 0);
        crate::note(&format!("HTTP {status} with {had} of {total} bytes in: asking for another link to carry on"));
        let asked = Instant::now();
        for (n, (link, ua)) in relink().into_iter().enumerate() {
            if same_file(&link, &with_agent(headers, Some(&ua)), total, front.as_deref()) {
                crate::note(&format!(
                    "carrying on with link {} after {} ms: same length{}",
                    n + 1,
                    asked.elapsed().as_millis(),
                    if front.is_some() { " and the same first 1024 bytes" } else { ", the front not in yet" }
                ));
                *got = Some((link, ua));
                return true;
            }
            crate::note(&format!("link {} is not the same file (length or first bytes differ)", n + 1));
        }
        crate::note(&format!("no other link to the same file in {} ms", asked.elapsed().as_millis()));
        false
    };
    let fetch = |from: u64, end: u64, buf: &mut [u8]| -> Result<()> {
        let mut at = from;
        let mut tries = 0;
        loop {
            // Asked between tries too: a server that can't be reached sends nothing to be stopped over.
            if !progress(done.load(Relaxed), total) {
                return Err(Error::Stopped);
            }
            if lost.load(Relaxed) {
                return Err(Error::Unreachable);
            }
            let asked = server.load(Relaxed);
            let carried = fresh.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            let url = carried.as_ref().map_or(urls[asked.min(urls.len() - 1)], |(u, _)| u.as_str());
            let headers = with_agent(headers, carried.as_ref().map(|(_, ua)| ua.as_str()));
            let reaching = if asked + 1 < urls.len() { REACHING } else { REACHING_LAST };
            // YouTube's file servers are asked by a range in the link, as its own players do: header ranges
            // are refused part way to some clients.
            let in_link = url.contains("googlevideo.com/");
            let mut req = if in_link {
                agent().get(ranged(url, at, end))
            } else {
                agent().get(url).header("Range", &format!("bytes={at}-{end}"))
            };
            for (k, v) in &headers {
                req = req.header(*k, *v);
            }
            let before = at;
            let run = |at: &mut u64| -> Result<()> {
                let timed = req
                    .config()
                    .timeout_connect(Some(reaching))
                    .timeout_recv_response(Some(ANSWER))
                    .timeout_recv_body(Some(SENDING))
                    .build();
                // A server that can't be connected to is not asked again: another may hold the file. One that
                // goes quiet midway is.
                let mut resp = timed.call().map_err(|e| match e {
                    ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve)
                    | ureq::Error::HostNotFound
                    | ureq::Error::ConnectionFailed => Error::Unreachable,
                    ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => Error::Unreachable,
                    e => net(e),
                })?;
                let status = resp.status().as_u16();
                if status >= 400 {
                    return Err(Error::Status(status));
                }
                // A server ignoring the range sends the whole file from byte 0.
                // A range in the link is answered 200; one ignored shows in a length that is not the range's.
                let length = resp.headers().get("Content-Length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
                let ignored = if in_link { length.is_some_and(|n| n != end + 1 - *at) } else { *at > 0 };
                if status == 200 && ignored {
                    return Err(Error::Parse("the server ignored the range"));
                }
                let mut body = resp.body_mut().with_config().limit(u64::MAX).reader();
                // A clone would share one position with the other threads.
                let mut out = std::fs::OpenOptions::new().write(true).open(&part).map_err(net)?;
                out.seek(SeekFrom::Start(*at)).map_err(net)?;
                while *at <= end {
                    let want = buf.len().min((end + 1 - *at) as usize);
                    let n = body.read(&mut buf[..want]).map_err(net)?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n]).map_err(net)?;
                    *at += n as u64;
                    growing.0.wrote(from / piece, n as u64);
                    if !progress(done.fetch_add(n as u64, Relaxed) + n as u64, total) {
                        return Err(Error::Stopped);
                    }
                    // The rest of this piece is asked of the next server, once one is moved to.
                    if too_slow(asked) || server.load(Relaxed) != asked {
                        return Err(Error::Parse("moved to a faster server"));
                    }
                }
                Ok(())
            };
            match run(&mut at) {
                _ if at > end => return Ok(()),
                Err(Error::Status(s @ (403 | 410))) if carry_on(url, s) => {}
                Err(Error::Status(s)) if s < 500 => return Err(Error::Status(s)),
                Err(Error::Stopped) => return Err(Error::Stopped),
                // Said once, by the thread that moves all of them on.
                Err(Error::Unreachable) if asked + 1 < urls.len() => {
                    if server.compare_exchange(asked, asked + 1, Relaxed, Relaxed).is_ok() {
                        crate::note(&format!("{} can't be reached", host(url)));
                        note_unreached(url);
                    }
                }
                // The last of them is given up on at once only where nothing has come: a line can drop midway.
                Err(Error::Unreachable) if done.load(Relaxed) == 0 || tries >= 4 => {
                    if !lost.swap(true, Relaxed) {
                        crate::note(&format!("{} can't be reached", host(url)));
                        note_unreached(url);
                    }
                    return Err(Error::Unreachable);
                }
                Err(Error::Unreachable) => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(500));
                }
                // A piece that moved on is not a failed try.
                _ if at > before => tries = 0,
                r if tries >= 4 => return r.and(Err(Error::Parse("download ended early"))),
                r => {
                    if let Err(e) = r {
                        crate::note(&format!("piece at {at} again: {e}"));
                    }
                    tries += 1;
                }
            }
        }
    };
    let result = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..workers.clamp(1, pieces))
            .map(|_| {
                s.spawn(|| {
                    // One for the thread, whatever the pieces and tries it goes through.
                    let mut buf = vec![0u8; 1 << 16];
                    loop {
                        // A reader that jumped ahead has its piece asked first; the rest go in order.
                        let i = match growing.0.wished() {
                            Some(i) => i,
                            None => next.fetch_add(1, Relaxed),
                        };
                        if i >= pieces {
                            return Ok(());
                        }
                        if !growing.0.claim(i) {
                            continue;
                        }
                        let (mut from, end) = (i * piece, ((i + 1) * piece).min(total) - 1);
                        // The first piece begins with the bytes that came with the length; the rest of it is asked.
                        let had = if i == 0 { first.lock().ok().and_then(|mut f| f.take()) } else { None };
                        if i == 0 && seeded > 0 {
                            from = seeded;
                            if from > end {
                                continue;
                            }
                        }
                        if let Some(resp) = had {
                            from = kept_first(resp, &part, end, &mut buf, &mut |n| {
                                growing.0.wrote(0, n);
                                progress(done.fetch_add(n, Relaxed) + n, total)
                            })?;
                            if from > end {
                                continue;
                            }
                        }
                        fetch(from, end, &mut buf)?;
                    }
                })
            })
            .collect();
        jobs.into_iter().try_for_each(|j| j.join().unwrap_or(Err(Error::Parse("download thread"))))
    });
    let result = result
        .and_then(|()| if done.load(Relaxed) < total { Err(Error::Parse("download ended early")) } else { Ok(()) });
    drop(file);
    match result {
        Ok(()) => {
            // Another fetch that put the whole file in first leaves nothing to fail over.
            if let Err(e) = std::fs::rename(&part, to)
                && !to.is_file()
            {
                return Err(net(e));
            }
            growing.0.finished(true);
            Ok(done.into_inner())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

/// Saves the artwork at `url` beside the audio file `track`, named after it, so it is found as its cover.
pub fn save_art(url: &str, track: &std::path::Path) -> Result<()> {
    let to = track.with_extension("jpg");
    if url.is_empty() || to.is_file() {
        return Ok(());
    }
    std::fs::write(&to, picture(url)?).map_err(net)
}

/// The address of the same picture as WebP, a third smaller, where the host is known to keep one.
fn lighter(url: &str) -> Option<String> {
    if url.contains("dzcdn.net/images/") {
        return url.strip_suffix(".jpg").map(|u| format!("{u}.webp"));
    }
    let rest = url.strip_prefix("https://i.ytimg.com/vi/")?;
    Some(format!("https://i.ytimg.com/vi_webp/{}.webp", rest.strip_suffix(".jpg")?))
}

/// The picture at `url`, as the file it is: the smaller WebP where there is one, else the file named.
/// Asked again while it is still coming, as when the song's own cover and its video's are looked for at once, the
/// later ask waits for the same fetch.
pub fn picture(url: &str) -> Result<Vec<u8>> {
    type Coming = Arc<OnceLock<Result<Vec<u8>>>>;
    static COMING: std::sync::Mutex<Option<std::collections::HashMap<String, Coming>>> = std::sync::Mutex::new(None);
    fn coming(
        c: &mut Option<std::collections::HashMap<String, Coming>>,
    ) -> &mut std::collections::HashMap<String, Coming> {
        c.get_or_insert_with(Default::default)
    }
    let lock = || COMING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let one = coming(&mut lock()).entry(url.to_owned()).or_default().clone();
    let got = one.get_or_init(|| lighter(url).and_then(|l| file(&l).ok()).map_or_else(|| file(url), Ok)).clone();
    // Done, it is let go: a later ask fetches afresh.
    let mut all = lock();
    if coming(&mut all).get(url).is_some_and(|c| Arc::ptr_eq(c, &one)) {
        coming(&mut all).remove(url);
    }
    got
}

fn file(url: &str) -> Result<Vec<u8>> {
    let mut resp = agent()
        .get(url)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .build()
        .call()
        .map_err(net)?;
    if resp.status().as_u16() != 200 {
        return Err(Error::Status(resp.status().as_u16()));
    }
    resp.body_mut().with_config().limit(8 << 20).read_to_vec().map_err(net)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dead_server_is_given_up_on_by_every_thread_at_once() {
        // Nothing listens on a port just let go of: each connection is refused at once.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}/f");
        let dir = std::env::temp_dir().join(format!("dead-{port}"));
        std::fs::create_dir_all(&dir).unwrap();
        let tries = std::sync::atomic::AtomicUsize::new(0);
        let got = download(&url, &[], &dir.join("f"), Some(16 * SMALLEST), 16, &|_, _| {
            tries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            true
        });
        assert!(matches!(got, Err(Error::Unreachable)), "{got:?}");
        // One try a thread, none asked again.
        assert!(tries.into_inner() <= 16);
        assert!(unreached(&url));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn asks_for_webp_where_it_is_kept() {
        assert_eq!(
            lighter("https://i.ytimg.com/vi/abc/mqdefault.jpg").as_deref(),
            Some("https://i.ytimg.com/vi_webp/abc/mqdefault.webp")
        );
        assert_eq!(
            lighter("https://cdn-images.dzcdn.net/images/cover/f/500x500-000000-80-0-0.jpg").as_deref(),
            Some("https://cdn-images.dzcdn.net/images/cover/f/500x500-000000-80-0-0.webp")
        );
        assert_eq!(lighter("https://x.example/cover.jpg"), None);
    }
    use std::io::{BufRead, BufReader};

    /// Serves `data` by range, but never more than `cut` bytes per reply.
    fn serve(data: Vec<u8>, cut: usize) -> String {
        serve_told(data, cut).0
    }

    /// The ranges a test server was asked for, in the order they came.
    type Told = Arc<std::sync::Mutex<Vec<(usize, usize)>>>;

    /// [`serve`], and the ranges asked.
    fn serve_told(data: Vec<u8>, cut: usize) -> (String, Told) {
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let told = asked.clone();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (data, told) = (data.clone(), told.clone());
                std::thread::spawn(move || {
                    let mut r = BufReader::new(c.try_clone().unwrap());
                    let mut range = (0, data.len() - 1);
                    let mut line = String::new();
                    while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                        if let Some(v) = line.to_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            range.0 = a.parse().unwrap();
                            range.1 = b.parse().unwrap_or(data.len() - 1).min(data.len() - 1);
                        }
                        line.clear();
                    }
                    let (a, b) = range;
                    told.lock().unwrap().push(range);
                    let head = format!(
                        "HTTP/1.1 206 Partial\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        b + 1 - a
                    );
                    let mut c = c;
                    let _ = c.write_all(head.as_bytes());
                    let _ = c.write_all(&data[a..=b.min(a + cut - 1)]);
                });
            }
        });
        (format!("http://{addr}/a"), asked)
    }

    /// A server holding `data` that refuses (403) every range starting at `from` or later, as a link YouTube
    /// takes back part way; and the ranges it was asked.
    fn serve_refusing(data: Vec<u8>, from: usize) -> (String, Told) {
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let told = asked.clone();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (data, told) = (data.clone(), told.clone());
                std::thread::spawn(move || {
                    let mut r = BufReader::new(c.try_clone().unwrap());
                    let mut range = (0, data.len() - 1);
                    let mut line = String::new();
                    while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                        if let Some(v) = line.to_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            range = (a.parse().unwrap(), b.parse().unwrap_or(data.len() - 1).min(data.len() - 1));
                        }
                        line.clear();
                    }
                    let (a, b) = range;
                    told.lock().unwrap().push(range);
                    let mut c = c;
                    if a >= from {
                        let _ =
                            c.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let head = format!(
                        "HTTP/1.1 206 Partial\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        b + 1 - a
                    );
                    let _ = c.write_all(head.as_bytes());
                    let _ = c.write_all(&data[a..=b]);
                });
            }
        });
        (format!("http://{addr}/a"), asked)
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_file_refused_part_way_is_carried_on_from_another_link_of_the_same_file() {
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i * 11 % 251) as u8 + 1).collect();
        let (dying, _) = serve_refusing(data.clone(), 1_000_000);
        let (whole, asked) = serve_told(data.clone(), data.len());
        let mut other = data.clone();
        other[10] ^= 1;
        let different = serve(other, data.len());
        let dir = std::env::temp_dir().join(format!("dl-carry-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("a.webm");
        let size = Some(data.len() as u64);
        // As before: the refusal ends the download.
        let before = download(&dying, &[], &to, size, 1, &|_, _| true);
        // A link to another file is not carried on with; one to the same file is, from the bytes missing.
        let wrong = || vec![(different.clone(), "ua".to_owned())];
        let refused = download_carrying(&[&dying], &[], &to, size, 1, &|_, _| true, Some(&wrong));
        let right = || vec![(different.clone(), "ua".to_owned()), (whole.clone(), "ua".to_owned())];
        let got = download_carrying(&[&dying], &[], &to, size, 1, &|_, _| true, Some(&right));
        let file = std::fs::read(&to).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(matches!(before, Err(Error::Status(403))), "{before:?}");
        assert!(matches!(refused, Err(Error::Status(403))), "{refused:?}");
        assert_eq!(got.ok(), Some(data.len() as u64));
        assert!(file == data);
        // The second link gave the overlap checked and the rest, never the front again.
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.first(), Some(&(0, 1023)), "{asked:?}");
        assert!(asked[1..].iter().all(|r| r.0 >= 1_000_000), "{asked:?}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "its local server's threads still accept when the test ends, which Miri reports")]
    fn a_front_got_ahead_of_the_tap_is_not_asked_again() {
        let data: Vec<u8> = (0..600_000u32).map(|i| (i * 13 % 251) as u8 + 1).collect();
        let (url, asked) = serve_told(data.clone(), data.len());
        let dir = std::env::temp_dir().join(format!("dl-front-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("v.webm");
        let total = data.len() as u64;
        assert_eq!(get_front(&url, &[], &to, total, 100_000).unwrap(), 100_000);
        assert!(front_file(&to, total).is_file());
        assert_eq!(front_file(&to, total), dir.join("v.webm.600000.front"));
        asked.lock().unwrap().clear();
        let got = download(&url, &[], &to, Some(total), 1, &|_, _| true);
        let file = std::fs::read(&to).unwrap_or_default();
        let gone = !front_file(&to, total).exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got.ok(), Some(total));
        assert!(file == data);
        assert!(gone, "a front is used once");
        let asked = asked.lock().unwrap().clone();
        assert!(asked.iter().all(|r| r.0 >= 100_000), "{asked:?}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "its local server's threads still accept when the test ends, which Miri reports")]
    fn a_file_refused_before_its_front_is_in_is_carried_on_all_the_same() {
        // As in the owner's log: the first link was refused at its first bytes, and the download was given up.
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8 + 1).collect();
        let (dying, _) = serve_refusing(data.clone(), 0);
        let (whole, _) = serve_told(data.clone(), data.len());
        let short = serve(data[..1000].to_vec(), 1000);
        let dir = std::env::temp_dir().join(format!("dl-carry-front-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("a.webm");
        let others = || vec![(short.clone(), "ua".to_owned()), (whole.clone(), "ua".to_owned())];
        let got = download_carrying(&[&dying], &[], &to, Some(data.len() as u64), 1, &|_, _| true, Some(&others));
        let file = std::fs::read(&to).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got.ok(), Some(data.len() as u64), "a link of another length is passed over");
        assert!(file == data);
        assert_eq!(clen("https://r1.googlevideo.com/videoplayback?itag=251&clen=2849926&x=1"), Some(2_849_926));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_file_of_unknown_length_starts_with_its_first_bytes_asked_once() {
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i * 13 % 251) as u8).collect();
        let (url, asked) = serve_told(data.clone(), 3_000_000);
        let dir = std::env::temp_dir().join(format!("dl1-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("a.bin");
        let n = download(&url, &[], &to, None, 4, &|_, _| true);
        assert!(n.is_ok(), "{n:?}");
        assert_eq!(std::fs::read(&to).unwrap(), data);
        let asked = asked.lock().unwrap().clone();
        let _ = std::fs::remove_dir_all(&dir);
        // The length came with the bytes the song starts with: no byte is asked twice, the front no more than once.
        assert_eq!(asked.iter().filter(|r| r.0 == 0).count(), 1, "{asked:?}");
        let sum: usize = asked.iter().map(|r| r.1 + 1 - r.0).sum();
        assert_eq!(sum, data.len(), "{asked:?}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn cut_replies_still_give_the_whole_file() {
        let data: Vec<u8> = (0..3_500_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let url = serve(data.clone(), 300_000);
        let dir = std::env::temp_dir().join(format!("dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("a.bin");
        for size in [Some(data.len() as u64), None] {
            let _ = std::fs::remove_file(&to);
            let n = download(&url, &[], &to, size, 4, &|_, _| true);
            assert!(n.is_ok(), "{n:?}");
            assert_eq!(std::fs::read(&to).unwrap(), data);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg_attr(miri, ignore = "its local server's threads still accept when the test ends, which Miri reports")]
    fn the_server_that_answers_first_wins_and_a_silent_one_costs_only_the_wait() {
        // Takes connections and never answers, as a host gone dark does.
        let quiet = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dark = format!("http://{}/a", quiet.local_addr().unwrap());
        let live = serve(vec![1, 2, 3], 3);
        let began = Instant::now();
        let (order, answered) = race(&[&dark, &live], &[], Duration::from_millis(1500));
        assert!(answered);
        assert_eq!(order, vec![1, 0]);
        assert!(began.elapsed() < Duration::from_millis(1000), "{:?}", began.elapsed());
        let began = Instant::now();
        let (order, answered) = race(&[&dark], &[], Duration::from_millis(400));
        assert!(!answered);
        assert_eq!(order, vec![0]);
        assert!(began.elapsed() < Duration::from_millis(1000));
        drop(quiet);
    }
}

/// The SHA-256 of a file, as lowercase hex.
pub fn sha256(path: &std::path::Path) -> std::io::Result<String> {
    use sha2::Digest;
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hash = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod digest {
    #[test]
    fn hashes_a_file() {
        let p = std::env::temp_dir().join(format!("sugar-sha-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        let got = super::sha256(&p).unwrap();
        let _ = std::fs::remove_file(&p);
        assert_eq!(got, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    #[cfg_attr(miri, ignore = "its local server's threads still accept when the test ends, which Miri reports")]
    fn a_kept_connection_the_server_closed_is_not_an_error() {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            // Each connection gets one answer and is then closed without saying so, as a server's idle limit does.
            for conn in listener.incoming().flatten() {
                let mut reader = std::io::BufReader::new(conn.try_clone().unwrap());
                let mut conn = conn;
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                    line.clear();
                }
                let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            }
        });
        let url = format!("http://127.0.0.1:{port}/x");
        for n in 0..3 {
            let got = super::read(super::agent().get(&url).call());
            assert!(got.is_ok(), "ask {n}: {:?}", got.err());
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "its local server's threads still accept when the test ends, which Miri reports")]
    fn side_by_side_asks_to_one_host_keep_their_connections() {
        use std::io::{BufRead, Write};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering::Relaxed},
        };
        use std::time::Duration;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = Arc::new(AtomicUsize::new(0));
        let counted = accepts.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                counted.fetch_add(1, Relaxed);
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(conn.try_clone().unwrap());
                    let mut conn = conn;
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        if line == "\r\n" {
                            // Held a moment so the asks of one round overlap.
                            std::thread::sleep(Duration::from_millis(20));
                            let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
                        }
                    }
                });
            }
        });
        let (rounds, side_by_side) = (5, 8);
        for _ in 0..rounds {
            std::thread::scope(|s| {
                for _ in 0..side_by_side {
                    s.spawn(|| super::read(super::agent().get(&format!("http://127.0.0.1:{port}/x")).call()).unwrap());
                }
            });
        }
        let opened = accepts.load(Relaxed);
        println!("{} asks in rounds of {side_by_side} opened {opened} connections", rounds * side_by_side);
        assert!(opened <= side_by_side + 2, "{opened} connections for {rounds} rounds of {side_by_side}");
    }
}
