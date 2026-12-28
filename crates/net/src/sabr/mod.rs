//! YouTube's Server ABR streaming: the player reply names one streaming link and a config, and every ask is a
//! protobuf POST answered in UMP parts. It serves the clients YouTube gives no plain file links, written to the
//! same growing file the plain downloads write, so the decks read it as any other.

pub mod proto;
pub mod session;
pub mod ump;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

pub use session::{ClientInfo, FormatId, Session, Turn};

use crate::http::{agent, net};
use crate::{Error, Result};

/// What marks a format's link as SABR's: the streaming link follows, and after `#` what the asks need.
const MARK: &str = "sabr+";

/// A format to be had by SABR, as its link carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub url: String,
    pub video: String,
    pub format: FormatId,
    pub duration_ms: u64,
    pub ustreamer: Vec<u8>,
    /// A streaming PO token put on the link, as [`crate::youtube`] puts one on every link of a client that takes it.
    pub pot: Option<String>,
}

/// Whether `url` is a SABR format's link.
pub fn is_sabr(url: &str) -> bool {
    url.starts_with(MARK)
}

/// The link of a SABR format `f` of player reply `v`: none when the reply names no streaming link or config.
pub fn link(v: &Value, f: &Value) -> Option<String> {
    let url = v["streamingData"]["serverAbrStreamingUrl"].as_str().filter(|u| u.starts_with("https://"))?;
    let config = v["playerConfig"]["mediaCommonConfig"]["mediaUstreamerRequestConfig"]["videoPlaybackUstreamerConfig"]
        .as_str()
        .filter(|c| !c.is_empty())?;
    let video = v["videoDetails"]["videoId"].as_str().unwrap_or_default();
    let itag = f["itag"].as_i64()?;
    let lmt = f["lastModified"].as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let xtags = f["xtags"].as_str().unwrap_or_default();
    let ms = f["approxDurationMs"].as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    // Every piece is digits, hex or URL-safe base64, none holding a dot: the dots part them.
    let clean = |s: &str| s.replace('+', "-").replace('/', "_").replace('=', "");
    let hex: String = xtags.bytes().map(|b| format!("{b:02x}")).collect();
    Some(format!("{MARK}{url}#{video}.{itag}.{lmt}.{ms}.{hex}.{}", clean(config)))
}

/// The plan a SABR link carries.
pub fn plan(link: &str) -> Option<Plan> {
    let (url, tail) = link.strip_prefix(MARK)?.split_once('#')?;
    // A streaming token put on the link lands after all this.
    let (tail, pot) = match tail.split_once("&pot=").or_else(|| tail.split_once("?pot=")) {
        Some((t, p)) => (t, Some(p.split('&').next().unwrap_or(p).to_owned())),
        None => (tail, None),
    };
    let mut p = tail.splitn(6, '.');
    let video = p.next()?.to_owned();
    let itag = p.next()?.parse().ok()?;
    let lmt = p.next()?.parse().ok()?;
    let duration_ms = p.next()?.parse().ok()?;
    let hex = p.next()?.as_bytes();
    let xtags = hex
        .chunks(2)
        .map(|h| std::str::from_utf8(h).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).map(char::from))
        .collect::<Option<String>>()?;
    let ustreamer = crate::botguard::b64_decode(p.next()?)?;
    let format = FormatId { itag, lmt, xtags };
    Some(Plan { url: url.to_owned(), video, format, duration_ms, ustreamer, pot })
}

/// Replaces the streaming link a SABR format's link carries: the `n` value unlocked, as a file's is.
pub fn with_url(link: &str, url: &str) -> String {
    match link.strip_prefix(MARK).and_then(|l| l.split_once('#')) {
        Some((_, tail)) => format!("{MARK}{url}#{tail}"),
        None => link.to_owned(),
    }
}

/// Mints a PO token as URL-safe base64, a fresh one when asked again; none where nothing mints them.
pub type Minter<'a> = &'a dyn Fn(bool) -> Option<String>;
/// Asks the player again with the reload token SABR gave: a new streaming link and config.
pub type Reloader<'a> = &'a dyn Fn(&str) -> Option<(String, Vec<u8>)>;

/// The most a backoff the server asks for is waited.
const BACKOFF_MOST: Duration = Duration::from_secs(10);
/// One ask's reply, read whole, is given this long.
const ASK_TIMEOUT: Duration = Duration::from_secs(60);
/// Fresh tokens asked for when attestation is turned down, and new player replies asked for.
const RETRIES: u32 = 3;
/// How long SABR is given for its first byte, every ask, fresh token and backoff before it counted: a token turned
/// down three times over held a song 27 s while another client's plain file was ready, so it gives way to that.
const FIRST_MOST: Duration = Duration::from_secs(6);

/// How long the next ask may take, `since` the fetch began with `first` ms to its first byte (0 none yet): the
/// whole [`ASK_TIMEOUT`] once bytes came, else what is left of [`FIRST_MOST`]; None once that is spent.
fn ask_within(first: u128, since: Duration) -> Option<Duration> {
    if first > 0 {
        return Some(ASK_TIMEOUT);
    }
    FIRST_MOST.checked_sub(since).filter(|left| !left.is_zero())
}

/// What a fetch with no byte within [`FIRST_MOST`] ends in.
fn too_slow() -> Error {
    Error::Network(format!("SABR gave no byte within {} s", FIRST_MOST.as_secs()))
}

/// Where and as whom [`fetch`] gets a plan.
pub struct Ask<'a> {
    pub client: ClientInfo,
    pub ua: &'a str,
    pub to: &'a Path,
    /// The file's length, when the listing says.
    pub size: Option<u64>,
    pub mint: Minter<'a>,
    pub reload: Reloader<'a>,
    pub progress: crate::Progress<'a>,
}

impl std::fmt::Debug for Ask<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ask").field("client", &self.client).field("to", &self.to).finish_non_exhaustive()
    }
}

/// What one reply's read came to.
enum Reply {
    Whole,
    Stopped,
    Cut(std::io::Error),
}

/// Gets plan `p`'s audio into `a.to`, written to a growing `.part` first so the decks play its front while the
/// rest comes. Returns the bytes written and when the first came, in ms.
pub fn fetch(p: &Plan, a: &Ask<'_>) -> Result<(u64, u128)> {
    let began = Instant::now();
    let (to, size, progress) = (a.to, a.size, a.progress);
    let webm = to.extension().is_some_and(|e| e == "webm");
    let part = to.with_extension(format!("{}.part", to.extension().and_then(|e| e.to_str()).unwrap_or("")));
    let file = std::fs::File::create(&part).map_err(net)?;
    let total = size.unwrap_or(crate::growing::UNKNOWN);
    let growing =
        crate::growing::start(Arc::new(crate::growing::Growing::new(part.clone(), to.to_owned(), total, total)));
    let mut s = Session::new(&p.video, p.format.clone(), p.ustreamer.clone(), a.client.clone(), &p.url);
    let token = p.pot.clone().or_else(|| (a.mint)(false)).unwrap_or_default();
    s.po_token = crate::botguard::b64_decode(&token).unwrap_or_default();
    let mut out = session::Joiner::new(std::io::BufWriter::new(file), webm);
    let (mut told, mut first, mut attests, mut reloads, mut bandwidth) = (0u64, 0u128, 0, 0, 0u64);
    let outcome = loop {
        if !progress(told, size.unwrap_or(0)) {
            break Err(Error::Stopped);
        }
        let Some(within) = ask_within(first, began.elapsed()) else { break Err(too_slow()) };
        let body = s.request(began.elapsed().as_millis() as u64, bandwidth);
        let url = format!("{}{}rn={}", s.url, if s.url.contains('?') { '&' } else { '?' }, s.requests);
        let asked = Instant::now();
        let resp = agent()
            .post(&url)
            .config()
            .timeout_global(Some(within))
            .build()
            .header("Content-Type", "application/x-protobuf")
            .header("Accept", "application/vnd.yt-ump")
            .header("Accept-Encoding", "identity")
            .header("User-Agent", a.ua)
            .send(&body[..]);
        let mut resp = match resp {
            Ok(r) => r,
            Err(_) if ask_within(first, began.elapsed()).is_none() => break Err(too_slow()),
            Err(e) => break Err(net(e)),
        };
        let status = resp.status().as_u16();
        if status == 403 && reloads < RETRIES {
            // The link ran out or was turned down: a new player reply gives another.
            reloads += 1;
            match (a.reload)("") {
                Some((url, config)) => {
                    s.url = url;
                    s.ustreamer = config;
                    continue;
                }
                None => break Err(Error::Status(403)),
            }
        }
        if status != 200 {
            break Err(Error::Status(status));
        }
        out.fresh = 0;
        out.backoff_ms = 0;
        let mut turn = None;
        let mut parts = ump::Reader::new(resp.body_mut().with_config().limit(u64::MAX).reader());
        let read = loop {
            let (kind, b) = match parts.next_part() {
                Ok(Some(part)) => part,
                Ok(None) => break Reply::Whole,
                Err(e) => break Reply::Cut(e),
            };
            match s.part(kind, b, &mut out) {
                Ok(t) => turn = turn.or(t),
                Err(e) => break Reply::Cut(e),
            }
            if out.written > told {
                if let Err(e) = std::io::Write::flush(&mut out.out) {
                    break Reply::Cut(e);
                }
                growing.0.wrote(0, out.written - told);
                told = out.written;
                if first == 0 {
                    first = began.elapsed().as_millis().max(1);
                }
                if !progress(told, size.unwrap_or(0)) {
                    break Reply::Stopped;
                }
            }
        };
        match read {
            Reply::Whole => {}
            Reply::Stopped => break Err(Error::Stopped),
            // Cut off mid reply: what came is kept and the next ask goes on from there.
            Reply::Cut(e) => crate::note(&format!("youtube {}: SABR reply cut short: {e}", p.video)),
        }
        let secs = asked.elapsed().as_secs_f64().max(0.05);
        bandwidth = (out.fresh as f64 / secs) as u64;
        if let Some(e) = s.error.take() {
            break Err(Error::Refused(format!("YouTube SABR: {e}")));
        }
        let over = s.reply_over(out.backoff_ms, out.fresh > 0);
        let turn = if over == Turn::Done { over } else { turn.unwrap_or(over) };
        match turn {
            Turn::Done => break Ok(out.written),
            Turn::Attest => {
                attests += 1;
                let fresh = (a.mint)(true).and_then(|t| crate::botguard::b64_decode(&t));
                match fresh {
                    Some(t) if attests <= RETRIES => s.po_token = t,
                    _ => break Err(Error::Refused("YouTube SABR wants a PO token this device could not mint".into())),
                }
            }
            Turn::Reload(token) => {
                reloads += 1;
                match (reloads <= RETRIES).then(|| (a.reload)(&token)).flatten() {
                    Some((url, config)) => {
                        s.url = url;
                        s.ustreamer = config;
                    }
                    None => break Err(Error::Refused("YouTube SABR asked for a new player reply".into())),
                }
            }
            Turn::Again { wait_ms } => {
                if size.is_some_and(|n| out.written >= n) && s.end_seq.is_none() {
                    break Ok(out.written);
                }
                if s.stalls >= session::STALLS_MOST {
                    break Err(Error::Network(format!("SABR sent nothing new {} times", s.stalls)));
                }
                let until = Instant::now() + Duration::from_millis(wait_ms).min(BACKOFF_MOST);
                if first == 0
                    && ask_within(first, began.elapsed() + until.saturating_duration_since(Instant::now())).is_none()
                {
                    break Err(too_slow());
                }
                while Instant::now() < until && progress(told, size.unwrap_or(0)) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };
    let flushed = std::io::Write::flush(&mut out.out);
    drop(out);
    match outcome {
        Ok(n) if n > 0 && flushed.is_ok() => {
            std::fs::rename(&part, to).map_err(net)?;
            growing.0.finished(true);
            crate::note(&format!(
                "youtube {}: SABR gave {n} bytes in {} segments, {} asks, {attests} fresh tokens, readahead {} ms, \
                 first byte at {first} ms, all in {} ms",
                p.video,
                s.segments(),
                s.requests,
                s.readahead_ms,
                began.elapsed().as_millis()
            ));
            Ok((n, first))
        }
        Ok(_) => {
            let _ = std::fs::remove_file(&part);
            Err(Error::Parse("SABR gave no media"))
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sabr_with_no_byte_gives_way_within_its_first_byte_limit() {
        assert_eq!(ask_within(0, Duration::ZERO), Some(FIRST_MOST));
        assert_eq!(ask_within(0, Duration::from_secs(4)), Some(FIRST_MOST - Duration::from_secs(4)));
        assert_eq!(ask_within(0, FIRST_MOST), None);
        assert_eq!(ask_within(0, Duration::from_secs(27)), None);
        // Once bytes come it goes on as long as the song takes.
        assert_eq!(ask_within(900, Duration::from_secs(27)), Some(ASK_TIMEOUT));
    }

    #[test]
    fn a_sabr_format_link_carries_its_plan_and_its_token() {
        let v = json!({
            "videoDetails": {"videoId": "dQw4w9WgXcQ"},
            "streamingData": {"serverAbrStreamingUrl": "https://rr1.googlevideo.com/videoplayback?sabr=1&n=abc"},
            "playerConfig": {"mediaCommonConfig": {"mediaUstreamerRequestConfig": {
                "videoPlaybackUstreamerConfig": "CgQIARAC"}}}
        });
        let f = json!({"itag": 251, "lastModified": "1700000000000000", "approxDurationMs": "212000", "xtags": "Cg=="});
        let l = link(&v, &f).unwrap();
        assert!(is_sabr(&l));
        let p = plan(&format!("{l}&pot=TOKEN")).unwrap();
        assert_eq!(p.url, "https://rr1.googlevideo.com/videoplayback?sabr=1&n=abc");
        assert_eq!(
            (p.video.as_str(), p.format.itag, p.format.lmt, p.duration_ms),
            ("dQw4w9WgXcQ", 251, 1_700_000_000_000_000, 212_000)
        );
        assert_eq!(p.format.xtags, "Cg==");
        assert_eq!(p.ustreamer, [10, 4, 8, 1, 16, 2]);
        assert_eq!(p.pot.as_deref(), Some("TOKEN"));
        let moved = with_url(&l, "https://rr1.googlevideo.com/videoplayback?sabr=1&n=xyz");
        assert_eq!(plan(&moved).unwrap().url, "https://rr1.googlevideo.com/videoplayback?sabr=1&n=xyz");
        assert_eq!(link(&json!({}), &f), None);
    }
}
