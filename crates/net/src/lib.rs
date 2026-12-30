//! Streaming services: search them and fetch their audio for the decks.
//! Calls block, so the app runs them on worker threads. Pure Rust down to TLS.

pub mod ahead;
pub mod amazon;
pub mod apple;
pub mod archive;
pub mod audiomack;
pub mod audius;
pub mod bandcamp;
pub mod beatport;
pub mod botguard;
pub mod catalog;
pub mod cipher;
pub mod deezer;
pub mod flight;
pub mod gate;
pub mod gauth;
pub mod genius;
pub mod genre;
pub mod growing;
mod han;
pub mod hearthis;
pub mod hls;
pub mod http;
pub mod instagram;
pub mod kugou;
pub mod latin;
pub mod lrclib;
pub mod lrcred;
pub mod lyricsovh;
pub mod mixcloud;
pub mod netease;
pub mod pages;
pub mod panik;
pub mod preview;
pub mod qq;
pub mod sabr;
pub mod said;
pub mod soundcloud;
pub mod sponsorblock;
pub mod spotweb;
pub mod tidal;
pub mod vk;
mod worded;
pub mod youtube;
pub mod ytmusic;

/// How long a lyrics service is given to take the connection: one that is down costs this, not the shared wait,
/// while all are asked at once and the answer waits on the slowest.
pub const REACH_LYRICS: std::time::Duration = std::time::Duration::from_millis(1200);

/// How a song came up in an account's history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Played,
    Liked,
    /// Among the account's most played, or a mix the service made of them.
    Top,
}

/// A song (or, with no title, an artist) from an account's history; `at` when, in seconds since the epoch, 0
/// when the service does not say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Played {
    pub artist: String,
    pub title: String,
    pub isrc: String,
    pub seconds: u32,
    pub at: u64,
    pub how: Heard,
}

/// Seconds since the epoch of a time as "2026-12-25T10:11:12.345Z" (or with an offset); 0 if it is not one.
pub fn epoch(s: &str) -> u64 {
    let num = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d), Some(h), Some(mi), Some(sec)) =
        (num(0, 4), num(5, 7), num(8, 10), num(11, 13), num(14, 16), num(17, 19))
    else {
        return 0;
    };
    // Days from the civil date, as in Howard Hinnant's algorithm.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let rest = s.get(19..).unwrap_or_default().trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let off = match rest.as_bytes().first() {
        Some(b'+' | b'-') if rest.len() >= 6 => {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            let n = |a: usize, b: usize| rest.get(a..b).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            sign * (n(1, 3) * 3600 + n(4, 6) * 60)
        }
        _ => 0,
    };
    u64::try_from(days * 86_400 + h * 3600 + mi * 60 + sec - off).unwrap_or(0)
}

/// One search result.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    /// The service's own ID, enough to fetch the audio later.
    pub id: String,
    pub title: String,
    pub artist: String,
    pub seconds: u32,
    /// The artwork's address, when the service has one.
    pub art: String,
    /// The recording's code (ISRC), when the service gives one: the same song told across services.
    pub isrc: Option<String>,
}

/// A recording code as a reply gave it: none when missing or empty.
pub(crate) fn code(v: Option<&str>) -> Option<String> {
    v.map(str::trim).filter(|c| !c.is_empty()).map(str::to_ascii_uppercase)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No connection, timeout, TLS failure.
    Network(String),
    /// The service answered with an HTTP error.
    Status(u16),
    /// The reply was not what the service normally sends.
    Parse(&'static str),
    /// The service turned the request down; the message is for the DJ.
    Refused(String),
    /// The DJ called the download off.
    Stopped,
    /// The server holding the file doesn't answer from this connection.
    Unreachable,
}

/// Told how much of a download has arrived, of how much; answers false to call it off.
pub type Progress<'a> = &'a (dyn Fn(u64, u64) -> bool + Sync);

static NOTES: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

/// Where the notes of what the services answered go: the app's log, when it keeps one.
pub fn notes_to(sink: fn(&str)) {
    let _ = NOTES.set(sink);
}

pub(crate) fn note(text: &str) {
    if let Some(sink) = NOTES.get() {
        sink(text);
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(e) => write!(f, "network: {e}"),
            Self::Status(s) => write!(f, "HTTP {s}"),
            Self::Parse(what) => write!(f, "unexpected reply: {what}"),
            Self::Refused(why) => f.write_str(why),
            Self::Stopped => f.write_str("stopped"),
            Self::Unreachable => f.write_str("the server can't be reached on this connection"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    #[test]
    fn times_read_as_seconds_since_the_epoch() {
        assert_eq!(super::epoch("1970-01-01T00:00:00Z"), 0);
        assert_eq!(super::epoch("2024-02-29T12:00:00.123Z"), 1_709_208_000);
        assert_eq!(super::epoch("2024-02-29T13:00:00+01:00"), 1_709_208_000);
        assert_eq!(super::epoch("soon"), 0);
    }
}
