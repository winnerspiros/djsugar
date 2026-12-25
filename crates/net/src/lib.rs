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
