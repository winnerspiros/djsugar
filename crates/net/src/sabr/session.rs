//! One SABR playback as a state machine with no network in it: it writes each request's body, takes each
//! reply's parts, and puts the media where it goes in the file, so it is tested on bytes built by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Seek, SeekFrom, Write};

use super::proto::{Writer, fields};
use super::ump;

/// A format as SABR names it: its itag, when it was last changed, and its extra tags.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FormatId {
    pub itag: i32,
    pub lmt: u64,
    pub xtags: String,
}

impl FormatId {
    pub fn read(b: &[u8]) -> Self {
        let mut f = Self::default();
        for (n, v) in fields(b) {
            match n {
                1 => f.itag = v.int() as i32,
                2 => f.lmt = v.uint(),
                3 => f.xtags = v.string(),
                _ => {}
            }
        }
        f
    }

    pub fn write(&self) -> Writer {
        let mut w = Writer::new();
        w.uint(1, self.itag as u64).uint(2, self.lmt);
        if !self.xtags.is_empty() {
            w.str(3, &self.xtags);
        }
        w
    }
}

/// Who asks, as the player reply was asked: SABR checks the two agree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientInfo {
    /// The client's number, as `X-YouTube-Client-Name` sends it.
    pub name: u32,
    pub version: String,
    pub os: String,
    pub os_version: String,
    pub make: String,
    pub model: String,
}

impl ClientInfo {
    fn write(&self) -> Writer {
        let mut w = Writer::new();
        w.str(1, "en");
        for (n, s) in [(12, &self.make), (13, &self.model)] {
            if !s.is_empty() {
                w.str(n, s);
            }
        }
        w.uint(16, u64::from(self.name)).str(17, &self.version);
        for (n, s) in [(18, &self.os), (19, &self.os_version)] {
            if !s.is_empty() {
                w.str(n, s);
            }
        }
        w
    }
}

/// What a `MEDIA_HEADER` part says of the segment whose bytes follow under its id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaHeader {
    pub id: u32,
    pub video: String,
    pub format: FormatId,
    /// Where the segment starts in the whole file, when the server says.
    pub at: Option<u64>,
    pub init: bool,
    pub seq: i64,
    pub start_ms: i64,
    pub duration_ms: i64,
    pub length: Option<u64>,
}

impl MediaHeader {
    pub fn read(b: &[u8]) -> Self {
        let mut h = Self::default();
        let (mut itag, mut lmt, mut xtags) = (0, 0, String::new());
        for (n, v) in fields(b) {
            match n {
                1 => h.id = v.uint() as u32,
                2 => h.video = v.string(),
                3 => itag = v.int() as i32,
                4 => lmt = v.uint(),
                5 => xtags = v.string(),
                6 => h.at = Some(v.uint()),
                8 => h.init = v.uint() != 0,
                9 => h.seq = v.int(),
                11 => h.start_ms = v.int(),
                12 => h.duration_ms = v.int(),
                13 => h.format = FormatId::read(v.bytes()),
                14 => h.length = Some(v.uint()),
                _ => {}
            }
        }
        if h.format.itag == 0 {
            h.format = FormatId { itag, lmt, xtags };
        }
        h
    }
}

/// When and how to ask next, from `NEXT_REQUEST_POLICY`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NextRequestPolicy {
    /// How far ahead of the player the server would have the audio buffered (field 1).
    pub readahead_ms: u64,
    pub backoff_ms: u64,
    pub cookie: Option<Vec<u8>>,
}

impl NextRequestPolicy {
    pub fn read(b: &[u8]) -> Self {
        let mut p = Self::default();
        for (n, v) in fields(b) {
            match n {
                1 => p.readahead_ms = v.uint(),
                4 => p.backoff_ms = v.uint(),
                7 => p.cookie = Some(v.bytes().to_vec()),
                _ => {}
            }
        }
        p
    }
}

/// A format the reply carries, from `FORMAT_INITIALIZATION_METADATA`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormatInit {
    pub video: String,
    pub format: FormatId,
    pub end_ms: i64,
    pub end_seq: i64,
    pub mime: String,
}

impl FormatInit {
    pub fn read(b: &[u8]) -> Self {
        let mut f = Self::default();
        for (n, v) in fields(b) {
            match n {
                1 => f.video = v.string(),
                2 => f.format = FormatId::read(v.bytes()),
                3 => f.end_ms = v.int(),
                4 => f.end_seq = v.int(),
                5 => f.mime = v.string(),
                _ => {}
            }
        }
        f
    }
}

/// A context the server wants sent back, from `SABR_CONTEXT_UPDATE`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextUpdate {
    pub kind: i64,
    pub value: Vec<u8>,
    pub send_by_default: bool,
    pub keep_existing: bool,
}

impl ContextUpdate {
    pub fn read(b: &[u8]) -> Self {
        let mut c = Self::default();
        for (n, v) in fields(b) {
            match n {
                1 => c.kind = v.int(),
                3 => c.value = v.bytes().to_vec(),
                4 => c.send_by_default = v.uint() != 0,
                5 => c.keep_existing = v.uint() == 2,
                _ => {}
            }
        }
        c
    }
}

/// The first string field of a message, as `SABR_REDIRECT`'s link or `SABR_ERROR`'s type.
fn first_string(b: &[u8], field: u32) -> String {
    fields(b).find(|(n, _)| *n == field).map(|(_, v)| v.string()).unwrap_or_default()
}

/// What the driver is to do once a reply is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    /// Ask again, after this long.
    Again { wait_ms: u64 },
    /// The server wants a new player reply first, with this token in its ask when it gave one.
    Reload(String),
    /// The server wants a fresh PO token: this attestation was turned down.
    Attest,
    /// Every segment of the format is in.
    Done,
}

/// The kinds of track a request asks for, as `enabled_track_types_bitfield` has them.
const AUDIO_ONLY: u64 = 1;
/// A format not asked for is marked as had to the end, so the server stops sending it.
const ALL_OF_IT_MS: i64 = (1 << 53) - 1;
/// Replies in a row with nothing new before the session gives up.
pub const STALLS_MOST: u32 = 6;
/// Replies in a row with no media, while a token is in play, taken as the token turned down: the server sends
/// the first minute or so on a bad token and then only backoffs, and never so on a good one.
pub const TOKEN_STALLS: u32 = 5;
/// The bounds the server's readahead target is held to: for clients not its own it keeps raising it.
pub const READAHEAD_MS: (u64, u64) = (10_000, 120_000);

/// One playback of one format; seeks restart it at another time.
#[derive(Debug, Clone)]
pub struct Session {
    pub video: String,
    pub format: FormatId,
    pub ustreamer: Vec<u8>,
    pub client: ClientInfo,
    pub po_token: Vec<u8>,
    pub url: String,
    /// The `rn` of the next request.
    pub requests: u32,
    pub player_ms: i64,
    pub started_ms: i64,
    cookie: Option<Vec<u8>>,
    contexts: BTreeMap<i64, Vec<u8>>,
    sending: BTreeSet<i64>,
    /// Formats the server sent that were not asked for: marked as had so it sends them no more.
    others: BTreeSet<FormatId>,
    /// Segments had, by number, with their start and length in ms.
    had: BTreeMap<i64, (i64, i64)>,
    pub inited: bool,
    pub end_seq: Option<i64>,
    pub end_ms: i64,
    pub mime: String,
    headers: BTreeMap<u32, MediaHeader>,
    /// Replies in a row that brought no new segment.
    pub stalls: u32,
    pub protection: i64,
    /// The server's readahead target, held to [`READAHEAD_MS`]; 0 until it gives one.
    pub readahead_ms: u64,
    pub error: Option<String>,
    pub snackbar: bool,
}

impl Session {
    pub fn new(video: &str, format: FormatId, ustreamer: Vec<u8>, client: ClientInfo, url: &str) -> Self {
        Self {
            video: video.to_owned(),
            format,
            ustreamer,
            client,
            po_token: Vec::new(),
            url: url.to_owned(),
            requests: 0,
            player_ms: 0,
            started_ms: 0,
            cookie: None,
            contexts: BTreeMap::new(),
            sending: BTreeSet::new(),
            others: BTreeSet::new(),
            had: BTreeMap::new(),
            inited: false,
            end_seq: None,
            end_ms: 0,
            mime: String::new(),
            headers: BTreeMap::new(),
            stalls: 0,
            protection: 0,
            readahead_ms: 0,
            error: None,
            snackbar: false,
        }
    }

    /// Starts again from `ms`: what is had stays had, and the server sends from the segment there.
    pub fn seek(&mut self, ms: i64) {
        self.player_ms = ms.max(0);
        self.headers.clear();
        self.stalls = 0;
    }

    /// The run of segments had that holds the player's time, as (first, last, start ms, end ms).
    fn run(&self) -> Option<(i64, i64, i64, i64)> {
        let p = self.player_ms;
        let (&first, &(start, len)) = self.had.iter().find(|(_, (s, l))| *s <= p && p <= s + l)?;
        let (mut last, mut end) = (first, start + len);
        while let Some(&(s, l)) = self.had.get(&(last + 1)) {
            last += 1;
            end = s + l;
        }
        // Back from the first as well: a seek back into what is had sends none of it again.
        let (mut first, mut start) = (first, start);
        while let Some(&(s, _)) = self.had.get(&(first - 1)) {
            first -= 1;
            start = s;
        }
        Some((first, last, start, end))
    }

    /// The body of the next request.
    pub fn request(&self, elapsed_ms: u64, bandwidth: u64) -> Vec<u8> {
        let mut state = Writer::new();
        state
            .uint(23, bandwidth)
            .int(28, self.player_ms)
            .uint(29, elapsed_ms)
            .uint(34, 1)
            .uint(36, elapsed_ms)
            .uint(39, elapsed_ms)
            .uint(40, AUDIO_ONLY)
            .bool(46, false)
            .bool(71, true);
        let mut w = Writer::new();
        w.msg(1, &state);
        if self.inited {
            w.msg(2, &self.format.write());
        }
        for f in &self.others {
            w.msg(2, &f.write());
        }
        let range = |f: &FormatId, first: i64, last: i64, start: i64, len: i64| {
            let mut time = Writer::new();
            time.int(1, start).int(2, len).uint(3, 1000);
            let mut r = Writer::new();
            r.msg(1, &f.write()).int(2, start).int(3, len).int(4, first).int(5, last).msg(6, &time);
            r
        };
        if let Some((first, last, start, end)) = self.run() {
            w.msg(3, &range(&self.format, first, last, start, end - start));
        }
        for f in &self.others {
            w.msg(3, &range(f, 0, i32::MAX.into(), 0, ALL_OF_IT_MS));
        }
        w.bytes(5, &self.ustreamer);
        w.msg(16, &self.format.write());
        let mut ctx = Writer::new();
        ctx.msg(1, &self.client.write());
        if !self.po_token.is_empty() {
            ctx.bytes(2, &self.po_token);
        }
        if let Some(c) = &self.cookie {
            ctx.bytes(3, c);
        }
        for (kind, value) in &self.contexts {
            if self.sending.contains(kind) {
                let mut c = Writer::new();
                c.int(1, *kind).bytes(2, value);
                ctx.msg(5, &c);
            }
        }
        for kind in self.contexts.keys().filter(|k| !self.sending.contains(k)) {
            ctx.int(6, *kind);
        }
        w.msg(19, &ctx);
        w.buf
    }

    /// Takes one part of a reply; media goes to `out`. Returns the turn the reply ends on, when this part
    /// settles it.
    pub fn part<W: Write + Seek>(&mut self, kind: u32, b: &[u8], out: &mut Joiner<W>) -> std::io::Result<Option<Turn>> {
        match kind {
            ump::MEDIA_HEADER => {
                let h = MediaHeader::read(b);
                if h.video.is_empty() || h.video == self.video {
                    self.headers.insert(h.id, h);
                }
            }
            ump::MEDIA => {
                let Some((id, n)) = ump::varint(b) else { return Ok(None) };
                if let Some(h) = self.headers.get(&id).filter(|h| h.format.itag == self.format.itag)
                    && (h.init || !self.had.contains_key(&h.seq))
                {
                    out.put(h, &b[n..])?;
                }
            }
            ump::MEDIA_END => {
                let Some((id, _)) = ump::varint(b) else { return Ok(None) };
                if let Some(h) = self.headers.remove(&id).filter(|h| h.format.itag == self.format.itag) {
                    out.end();
                    if h.init {
                        self.inited = true;
                    } else if self.had.insert(h.seq, (h.start_ms, h.duration_ms)).is_none() {
                        self.stalls = 0;
                    }
                }
            }
            ump::NEXT_REQUEST_POLICY => {
                let p = NextRequestPolicy::read(b);
                if p.cookie.is_some() {
                    self.cookie = p.cookie;
                }
                out.backoff_ms = p.backoff_ms;
                if p.readahead_ms > 0 {
                    self.readahead_ms = p.readahead_ms.clamp(READAHEAD_MS.0, READAHEAD_MS.1);
                }
            }
            ump::FORMAT_INITIALIZATION_METADATA => {
                let f = FormatInit::read(b);
                if !f.video.is_empty() && f.video != self.video {
                    return Ok(None);
                }
                if f.format.itag == self.format.itag {
                    self.end_seq = (f.end_seq > 0).then_some(f.end_seq);
                    self.end_ms = f.end_ms;
                    self.mime = f.mime;
                } else {
                    self.others.insert(f.format);
                }
            }
            ump::SABR_REDIRECT => {
                let url = first_string(b, 1);
                if !url.is_empty() {
                    self.url = url;
                }
            }
            ump::SABR_ERROR => {
                let code = fields(b).find(|(n, _)| *n == 2).map_or(0, |(_, v)| v.int());
                self.error = Some(format!("{} {code}", first_string(b, 1)));
            }
            ump::STREAM_PROTECTION_STATUS => {
                self.protection = fields(b).find(|(n, _)| *n == 1).map_or(0, |(_, v)| v.int());
                if self.protection == 3 {
                    return Ok(Some(Turn::Attest));
                }
            }
            ump::SABR_CONTEXT_UPDATE => {
                let c = ContextUpdate::read(b);
                if c.value.is_empty() || (c.keep_existing && self.contexts.contains_key(&c.kind)) {
                    return Ok(None);
                }
                if c.send_by_default {
                    self.sending.insert(c.kind);
                }
                self.contexts.insert(c.kind, c.value);
            }
            ump::SABR_CONTEXT_SENDING_POLICY => {
                for (n, v) in fields(b) {
                    for kind in v.ints() {
                        match n {
                            1 => {
                                self.sending.insert(kind);
                            }
                            2 => {
                                self.sending.remove(&kind);
                            }
                            3 => {
                                self.contexts.remove(&kind);
                            }
                            _ => {}
                        }
                    }
                }
            }
            ump::RELOAD_PLAYER_RESPONSE => {
                let token =
                    fields(b).find(|(n, _)| *n == 1).map(|(_, v)| first_string(v.bytes(), 1)).unwrap_or_default();
                return Ok(Some(Turn::Reload(token)));
            }
            ump::SNACKBAR_MESSAGE => self.snackbar = true,
            _ => {}
        }
        Ok(None)
    }

    /// Whether every segment of the format is in.
    pub fn done(&self) -> bool {
        self.end_seq.is_some_and(|end| (1..=end).all(|s| self.had.contains_key(&s)))
    }

    /// Ends a reply: moves the player's time to the end of what is had, and says what comes next.
    pub fn reply_over(&mut self, backoff_ms: u64, new_media: bool) -> Turn {
        self.requests += 1;
        if self.done() {
            return Turn::Done;
        }
        if !new_media {
            self.stalls += 1;
        }
        if let Some((_, _, _, end)) = self.run() {
            self.player_ms = end;
        }
        let guarded = !self.po_token.is_empty() || self.protection != 0;
        if guarded && self.stalls >= TOKEN_STALLS {
            self.stalls = 0;
            return Turn::Attest;
        }
        Turn::Again { wait_ms: backoff_ms }
    }

    /// Segments had so far.
    pub fn segments(&self) -> usize {
        self.had.len()
    }
}

/// Writes each segment's bytes where they sit in the whole file, and fills what SABR never sends (the index
/// between the head and the first segment) with a padding element, so the file reads as YouTube's own.
#[derive(Debug)]
pub struct Joiner<W> {
    pub out: W,
    /// Bytes from the start written without a gap.
    pub written: u64,
    /// Where the next segment goes when the server does not say.
    next: u64,
    /// Where the segment being written stands in the file.
    at: Option<u64>,
    pub webm: bool,
    pub backoff_ms: u64,
    /// Bytes of media written in the reply being read.
    pub fresh: u64,
}

impl<W: Write + Seek> Joiner<W> {
    pub fn new(out: W, webm: bool) -> Self {
        Self { out, written: 0, next: 0, at: None, webm, backoff_ms: 0, fresh: 0 }
    }

    fn put(&mut self, h: &MediaHeader, b: &[u8]) -> std::io::Result<()> {
        let at = match self.at {
            Some(a) => a,
            None => {
                let start = if h.init { 0 } else { h.at.unwrap_or(self.next).max(self.next) };
                if start > self.next {
                    self.out.seek(SeekFrom::Start(self.next))?;
                    let pad = filler(self.webm, start - self.next).ok_or_else(|| {
                        std::io::Error::new(std::io::ErrorKind::InvalidData, "a gap too small to pad")
                    })?;
                    self.out.write_all(&pad)?;
                    self.next = start;
                }
                start
            }
        };
        self.out.seek(SeekFrom::Start(at))?;
        self.out.write_all(b)?;
        let end = at + b.len() as u64;
        self.at = Some(end);
        self.next = self.next.max(end);
        self.written = self.written.max(self.next);
        self.fresh += b.len() as u64;
        Ok(())
    }

    fn end(&mut self) {
        self.at = None;
    }
}

/// A padding element `n` bytes long: an EBML Void in WebM, a `free` box in MP4; none where `n` is too short.
pub fn filler(webm: bool, n: u64) -> Option<Vec<u8>> {
    let mut b = Vec::with_capacity(n as usize);
    if webm {
        b.push(0xec);
        match n {
            0..2 => return None,
            2..=128 => b.push(0x80 | (n - 2) as u8),
            129.. => {
                b.push(0x01);
                b.extend_from_slice(&(n - 9).to_be_bytes()[1..]);
            }
        }
    } else {
        let size = u32::try_from(n).ok().filter(|&s| s >= 8)?;
        b.extend_from_slice(&size.to_be_bytes());
        b.extend_from_slice(b"free");
    }
    b.resize(n as usize, 0);
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn header(id: u32, itag: i32, init: bool, seq: i64, at: Option<u64>, start_ms: i64) -> Vec<u8> {
        let mut w = Writer::new();
        w.uint(1, u64::from(id)).str(2, "dQw4w9WgXcQ").int(3, itag.into()).uint(4, 17);
        if let Some(a) = at {
            w.uint(6, a);
        }
        w.bool(8, init).int(9, seq).int(11, start_ms).int(12, 5000);
        w.msg(13, &FormatId { itag, lmt: 17, xtags: String::new() }.write());
        w.buf
    }

    fn media(id: u32, data: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        ump::put_varint(&mut b, id);
        b.extend_from_slice(data);
        b
    }

    fn init(itag: i32, end_seq: i64) -> Vec<u8> {
        let mut w = Writer::new();
        w.str(1, "dQw4w9WgXcQ").msg(2, &FormatId { itag, lmt: 17, xtags: String::new() }.write());
        w.int(3, 10_000).int(4, end_seq).str(5, "audio/webm; codecs=\"opus\"");
        w.buf
    }

    fn session() -> Session {
        let client = ClientInfo { name: 28, version: "1.73.21".into(), ..ClientInfo::default() };
        let f = FormatId { itag: 251, lmt: 17, xtags: String::new() };
        Session::new("dQw4w9WgXcQ", f, vec![9, 9], client, "https://rr1.googlevideo.com/videoplayback?sabr=1")
    }

    /// A reply as the server shapes one: the format's metadata, the head, then two segments at their places
    /// past an index SABR leaves out, a video format nobody asked for, and the policy for the next ask.
    fn reply() -> Vec<u8> {
        let mut b = Vec::new();
        ump::put_part(&mut b, ump::FORMAT_INITIALIZATION_METADATA, &init(251, 2));
        ump::put_part(&mut b, ump::FORMAT_INITIALIZATION_METADATA, &init(248, 2));
        ump::put_part(&mut b, ump::MEDIA_HEADER, &header(0, 251, true, 0, Some(0), 0));
        ump::put_part(&mut b, ump::MEDIA, &media(0, b"HEAD"));
        ump::put_part(&mut b, ump::MEDIA_END, &[0]);
        ump::put_part(&mut b, ump::MEDIA_HEADER, &header(1, 251, false, 1, Some(20), 0));
        ump::put_part(&mut b, ump::MEDIA, &media(1, b"one-"));
        ump::put_part(&mut b, ump::MEDIA, &media(1, b"1111"));
        ump::put_part(&mut b, ump::MEDIA_END, &[1]);
        ump::put_part(&mut b, ump::MEDIA_HEADER, &header(2, 248, false, 1, Some(0), 0));
        ump::put_part(&mut b, ump::MEDIA, &media(2, b"VIDEO"));
        ump::put_part(&mut b, ump::MEDIA_END, &[2]);
        let mut policy = Writer::new();
        policy.uint(4, 250).bytes(7, b"cookie");
        ump::put_part(&mut b, ump::NEXT_REQUEST_POLICY, &policy.buf);
        b
    }

    #[test]
    fn a_reply_lands_at_the_files_own_offsets_with_the_index_padded() {
        let (mut s, mut j) = (session(), Joiner::new(Cursor::new(Vec::new()), true));
        let b = reply();
        let mut turn = None;
        let mut r = ump::Reader::new(&b[..]);
        while let Some((kind, p)) = r.next_part().unwrap() {
            turn = turn.or(s.part(kind, p, &mut j).unwrap());
        }
        assert_eq!(turn, None);
        let file = j.out.get_ref();
        assert_eq!(&file[..4], b"HEAD");
        assert_eq!(file[4], 0xec);
        assert_eq!(file[5], 0x80 | 14);
        assert_eq!(&file[20..], b"one-1111");
        assert_eq!(j.written, 28);
        assert_eq!(j.backoff_ms, 250);
        assert!(s.inited);
        assert_eq!(s.end_seq, Some(2));
        assert_eq!(s.reply_over(j.backoff_ms, j.fresh > 0), Turn::Again { wait_ms: 250 });
        assert_eq!(s.player_ms, 5000);
        // The next ask carries the cookie, names the head as had, marks the video as had to its end, and asks
        // from the second segment.
        let req = s.request(10, 0);
        let top: Vec<_> = fields(&req).collect();
        assert_eq!(top.iter().filter(|(n, _)| *n == 2).count(), 2);
        let ranges: Vec<_> = top.iter().filter(|(n, _)| *n == 3).map(|(_, v)| v.bytes()).collect();
        assert_eq!(ranges.len(), 2);
        let ours: Vec<_> = fields(ranges[0]).collect();
        assert_eq!(FormatId::read(ours[0].1.bytes()).itag, 251);
        assert_eq!((ours[1].1.int(), ours[2].1.int(), ours[3].1.int(), ours[4].1.int()), (0, 5000, 1, 1));
        let state: Vec<_> = fields(top[0].1.bytes()).collect();
        assert!(state.contains(&(28, crate::sabr::proto::Value::Varint(5000))));
        assert!(state.contains(&(40, crate::sabr::proto::Value::Varint(1))));
        let ctx = top.iter().find(|(n, _)| *n == 19).unwrap().1.bytes();
        assert!(fields(ctx).any(|(n, v)| n == 3 && v.bytes() == b"cookie"));
    }

    #[test]
    fn the_last_segment_ends_it_and_a_repeat_is_not_written_twice() {
        let (mut s, mut j) = (session(), Joiner::new(Cursor::new(Vec::new()), true));
        for (kind, p) in ump::parts(&reply()).0 {
            s.part(kind, p, &mut j).unwrap();
        }
        s.reply_over(0, true);
        let mut b = Vec::new();
        ump::put_part(&mut b, ump::MEDIA_HEADER, &header(3, 251, false, 1, Some(20), 0));
        ump::put_part(&mut b, ump::MEDIA, &media(3, b"ZZZZZZZZ"));
        ump::put_part(&mut b, ump::MEDIA_END, &[3]);
        ump::put_part(&mut b, ump::MEDIA_HEADER, &header(4, 251, false, 2, Some(28), 5000));
        ump::put_part(&mut b, ump::MEDIA, &media(4, b"two"));
        ump::put_part(&mut b, ump::MEDIA_END, &[4]);
        for (kind, p) in ump::parts(&b).0 {
            s.part(kind, p, &mut j).unwrap();
        }
        assert_eq!(&j.out.get_ref()[20..], b"one-1111two");
        assert_eq!(s.reply_over(0, true), Turn::Done);
    }

    #[test]
    fn empty_replies_on_a_token_ask_for_a_fresh_one_and_the_readahead_is_held() {
        let (mut s, mut j) = (session(), Joiner::new(Cursor::new(Vec::new()), true));
        for _ in 0..TOKEN_STALLS + 1 {
            assert_eq!(s.reply_over(500, false), Turn::Again { wait_ms: 500 }, "no token, no attesting");
        }
        let mut s = session();
        s.po_token = b"pot".to_vec();
        for _ in 1..TOKEN_STALLS {
            assert_eq!(s.reply_over(500, false), Turn::Again { wait_ms: 500 });
        }
        assert_eq!(s.reply_over(500, false), Turn::Attest);
        assert_eq!(s.stalls, 0);
        for (ahead, held) in [(900_000, READAHEAD_MS.1), (2_000, READAHEAD_MS.0), (30_000, 30_000)] {
            let mut policy = Writer::new();
            policy.uint(1, ahead).uint(4, 100);
            s.part(ump::NEXT_REQUEST_POLICY, &policy.buf, &mut j).unwrap();
            assert_eq!(s.readahead_ms, held);
        }
    }

    #[test]
    fn protection_reload_redirect_and_contexts_are_heeded() {
        let (mut s, mut j) = (session(), Joiner::new(Cursor::new(Vec::new()), false));
        let mut w = Writer::new();
        w.str(1, "https://rr2.googlevideo.com/videoplayback?sabr=1");
        assert_eq!(s.part(ump::SABR_REDIRECT, &w.buf, &mut j).unwrap(), None);
        assert!(s.url.contains("rr2"));
        let mut w = Writer::new();
        w.uint(1, 3).uint(2, 5);
        assert_eq!(s.part(ump::STREAM_PROTECTION_STATUS, &w.buf, &mut j).unwrap(), Some(Turn::Attest));
        let mut p = Writer::new();
        p.str(1, "tok");
        let mut w = Writer::new();
        w.msg(1, &p);
        assert_eq!(s.part(ump::RELOAD_PLAYER_RESPONSE, &w.buf, &mut j).unwrap(), Some(Turn::Reload("tok".into())));
        let mut w = Writer::new();
        w.uint(1, 5).uint(2, 1).bytes(3, b"ad").bool(4, false);
        s.part(ump::SABR_CONTEXT_UPDATE, &w.buf, &mut j).unwrap();
        let ctx = |s: &Session| {
            let req = s.request(0, 0);
            let c = fields(&req).find(|(n, _)| *n == 19).unwrap().1.bytes().to_vec();
            fields(&c).map(|(n, v)| (n, v.bytes().to_vec(), v.uint())).filter(|(n, ..)| *n >= 5).collect::<Vec<_>>()
        };
        assert_eq!(ctx(&s), [(6, vec![], 5)]);
        let mut w = Writer::new();
        w.bytes(1, &[5]);
        s.part(ump::SABR_CONTEXT_SENDING_POLICY, &w.buf, &mut j).unwrap();
        assert_eq!(ctx(&s).len(), 1);
        assert_eq!(ctx(&s)[0].0, 5);
        let mut w = Writer::new();
        w.str(1, "sabr.malformed_config").uint(2, 1);
        s.part(ump::SABR_ERROR, &w.buf, &mut j).unwrap();
        assert_eq!(s.error.as_deref(), Some("sabr.malformed_config 1"));
    }

    #[test]
    fn padding_fits_every_gap_it_can() {
        for n in [2u64, 3, 100, 128, 129, 136, 137, 5000] {
            let b = filler(true, n).unwrap();
            assert_eq!(b.len() as u64, n);
            assert_eq!(b[0], 0xec);
        }
        assert_eq!(filler(true, 1), None);
        assert_eq!(&filler(false, 12).unwrap()[..8], &[0, 0, 0, 12, b'f', b'r', b'e', b'e']);
        assert_eq!(filler(false, 7), None);
    }
}
