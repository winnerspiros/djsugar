//! Segmented streams: the sound of a playlist of short pieces, joined into one file, and its picture, piece by piece.

use crate::http::{agent, net};
use crate::{Error, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

const ANSWER: Duration = Duration::from_secs(20);
const WORKERS: usize = 16;
const TRIES: usize = 4;
/// How long connecting to a server may take: where another holds the piece too, and where none does. One that
/// takes seconds to connect to is down from here, and not waited on for the whole answer.
const REACHING: Duration = Duration::from_millis(800);
const REACHING_LAST: Duration = Duration::from_secs(3);

/// What `url` holds, or with `first` only whether it is handed out, by a first byte asked of it.
fn ask(url: &str, headers: &[(&str, &str)], reaching: Duration, first: bool) -> Result<Vec<u8>> {
    let mut req = agent().get(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    if first {
        req = req.header("Range", "bytes=0-0");
    }
    let timed = req.config().timeout_connect(Some(reaching)).timeout_global(Some(ANSWER)).build();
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
    resp.body_mut().with_config().limit(64 << 20).read_to_vec().map_err(net)
}

/// [`ask`] of every server the link says holds it, the nearest first: one out of reach is left for the next,
/// told of once, and asked last by whatever follows.
fn any(url: &str, headers: &[(&str, &str)], first: bool) -> Result<Vec<u8>> {
    let others = crate::youtube::elsewhere(url);
    let links: Vec<&str> = std::iter::once(url).chain(others.iter().map(String::as_str)).collect();
    reached(links, |link, reaching| ask(link, headers, reaching, first))
}

/// What the first of `links`' servers within reach answers to `ask`, those out of reach lately asked last.
fn reached<T>(mut links: Vec<&str>, mut ask: impl FnMut(&str, Duration) -> Result<T>) -> Result<T> {
    links.sort_by_key(|u| crate::http::unreached(u));
    for (n, link) in links.iter().enumerate() {
        let reaching = if n + 1 < links.len() { REACHING } else { REACHING_LAST };
        match ask(link, reaching) {
            Err(Error::Unreachable) => {
                if !crate::http::unreached(link) {
                    let host = crate::http::host(link);
                    crate::note(&format!("{host} can't be reached: asked last from now on, the next server first"));
                }
                crate::http::note_unreached(link);
            }
            other => return other,
        }
    }
    Err(Error::Unreachable)
}

fn get(url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>> {
    any(url, headers, false)
}

fn attribute<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(at) = line[from..].find(key) {
        let at = from + at;
        let rest = &line[at + key.len()..];
        if (at == 0 || matches!(line.as_bytes()[at - 1], b',' | b':')) && rest.starts_with('=') {
            let rest = &rest[1..];
            return Some(match rest.strip_prefix('"') {
                Some(quoted) => quoted.split('"').next().unwrap_or_default(),
                None => rest.split(',').next().unwrap_or_default(),
            });
        }
        from = at + key.len();
    }
    None
}

fn joined(base: &str, link: &str) -> String {
    if link.contains("://") {
        return link.to_string();
    }
    let dir = base.split('?').next().unwrap_or(base);
    format!("{}/{link}", dir.rsplit_once('/').map_or(dir, |d| d.0))
}

/// The playlist to take the sound from: the fullest sound-only one when the list has any, else the smallest
/// stream whose sound is plain AAC, else the smallest.
pub fn sound(master: &str, base: &str) -> Option<String> {
    let only: Vec<&str> =
        master.lines().filter(|l| l.starts_with("#EXT-X-MEDIA:") && l.contains("TYPE=AUDIO")).collect();
    // The default is YouTube's thin HE-AAC (233, 22 kHz at heart); a group whose streams carry plain AAC is full.
    let plain = |l: &&&str| {
        let group = attribute(l, "GROUP-ID").unwrap_or_default();
        master.lines().any(|s| {
            s.starts_with("#EXT-X-STREAM-INF:")
                && attribute(s, "AUDIO") == Some(group)
                && attribute(s, "CODECS").is_some_and(|c| c.contains("mp4a.40.2"))
        }) || group == "234"
    };
    let first = only
        .iter()
        .find(plain)
        .or_else(|| only.iter().find(|l| attribute(l, "DEFAULT") == Some("YES")))
        .or(only.first());
    if let Some(link) = first.and_then(|l| attribute(l, "URI")) {
        return Some(joined(base, link));
    }
    let mut streams: Vec<(bool, u64, &str)> = Vec::new();
    let mut lines = master.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("#EXT-X-STREAM-INF:") {
            let link = lines.by_ref().find(|l| !l.starts_with('#') && !l.trim().is_empty())?;
            let plain = attribute(line, "CODECS").is_some_and(|c| c.contains("mp4a.40.2"));
            streams.push((!plain, attribute(line, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0), link.trim()));
        }
    }
    streams.sort();
    streams.first().map(|s| joined(base, s.2))
}

/// The start piece a playlist names, when it has one, and its pieces in order.
pub fn pieces(list: &str, base: &str) -> (Option<String>, Vec<String>) {
    let start =
        list.lines().find(|l| l.starts_with("#EXT-X-MAP:")).and_then(|l| attribute(l, "URI")).map(|l| joined(base, l));
    let all = list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| joined(base, l));
    (start, all.collect())
}

/// A playlist's pieces with the seconds each runs; none when it is one this does not read: locked with a
/// key, or cut out of one file by byte ranges.
pub fn timed(list: &str, base: &str) -> Option<Vec<(String, f64)>> {
    let locked = |l: &str| l.starts_with("#EXT-X-KEY:") && attribute(l, "METHOD").is_some_and(|m| m != "NONE");
    if list.lines().any(|l| locked(l) || l.contains("BYTERANGE")) {
        return None;
    }
    let (mut secs, mut all) = (0.0, Vec::new());
    for l in list.lines().map(str::trim) {
        if let Some(t) = l.strip_prefix("#EXTINF:") {
            secs = t.split(',').next().and_then(|t| t.trim().parse().ok()).unwrap_or(0.0);
        } else if !l.is_empty() && !l.starts_with('#') {
            all.push((joined(base, l), std::mem::take(&mut secs)));
        }
    }
    Some(all)
}

/// A playlist of a picture: its link, width, lines, codec, and whether it runs at more than 30 frames a second.
pub type Rung = (String, u32, u32, String, bool);

/// The playlists of the picture to show, best first: H.264 alone, which every phone decodes and comes in
/// transport streams; the least of at least the class of `lines`, else the best, and of those the one of 60 frames
/// a second when `smooth`, else of 30. A film wider than 16:9 is judged by its width too.
pub fn pictures(master: &str, base: &str, lines: u32, smooth: bool) -> Vec<Rung> {
    let mut found = Vec::new();
    let mut rows = master.lines();
    while let Some(row) = rows.next() {
        if !row.starts_with("#EXT-X-STREAM-INF:") {
            continue;
        }
        let Some(link) = rows.by_ref().find(|l| !l.starts_with('#') && !l.trim().is_empty()) else { break };
        let size = attribute(row, "RESOLUTION").and_then(|r| {
            let (w, h) = r.split_once('x')?;
            Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
        });
        let Some((width, height)) = size else { continue };
        let codecs = attribute(row, "CODECS").unwrap_or_default();
        let mut named = codecs.split(',').map(str::trim).filter(|c| !c.is_empty() && !c.starts_with("mp4a"));
        let codec = match named.next() {
            Some(c) if c.starts_with("avc") => c,
            // Not said: most such streams are H.264.
            None => "",
            Some(_) => continue,
        };
        let fast = attribute(row, "FRAME-RATE").and_then(|r| r.parse::<f64>().ok()).is_some_and(|r| r > 31.0);
        let bits = attribute(row, "BANDWIDTH").and_then(|b| b.parse::<u64>().ok()).unwrap_or(0);
        let class = height.max(width * 9 / 16);
        found.push((
            (class < lines, class.abs_diff(lines), fast != smooth, bits),
            link.trim(),
            width,
            height,
            codec,
            fast,
        ));
    }
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| (joined(base, f.1), f.2, f.3, f.4.to_owned(), f.5)).collect()
}

/// A stream's picture as a playlist of short transport streams, read one by one as it plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pieces {
    /// Each piece's link and the seconds it runs.
    pub links: Vec<(String, f64)>,
    pub headers: Vec<(String, String)>,
    pub width: u32,
    pub height: u32,
    /// Its codec as the playlist names it.
    pub codec: String,
    /// It runs at more than 30 frames a second.
    pub fast: bool,
    /// The other playlists of the same picture, best first, to fall back on.
    pub rest: Vec<Rung>,
}

impl Pieces {
    /// Every H.264 size the playlist offered, the one taken first, as `1280x720 of 1280x720 1920x1080 640x360`.
    pub fn offered(&self) -> String {
        let rest = self.rest.iter().map(|r| format!(" {}x{}", r.1, r.2)).collect::<String>();
        format!("{}x{} of {}x{}{rest}", self.width, self.height, self.width, self.height)
    }

    /// The bytes of piece `n`.
    pub fn read(&self, n: usize) -> Result<Vec<u8>> {
        let headers: Vec<(&str, &str)> = self.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        get(&self.links.get(n).ok_or(Error::Parse("no such piece"))?.0, &headers)
    }

    /// Whether its first piece is handed out by a server that can be reached: an error where not.
    pub fn opens(&self) -> Result<()> {
        let headers: Vec<(&str, &str)> = self.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        any(&self.links.first().ok_or(Error::Parse("no such piece"))?.0, &headers, true).map(drop)
    }
}

/// The pieces of the picture `lines` tall in the stream at `manifest`: the best of its playlists that is one of
/// plain transport streams.
pub fn picture_at(manifest: &str, headers: &[(&str, &str)], lines: u32, smooth: bool) -> Result<Pieces> {
    let master = String::from_utf8_lossy(&get(manifest, headers)?).into_owned();
    let headers = headers.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    first_plain(pictures(&master, manifest, lines, smooth), headers)
}

/// The first of `rungs` whose playlist is one of plain transport streams, the rest kept to fall back on.
fn first_plain(mut rungs: Vec<Rung>, headers: Vec<(String, String)>) -> Result<Pieces> {
    let borrowed: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut last = Error::Parse("no H.264 picture in the playlist");
    while !rungs.is_empty() {
        let (link, width, height, codec, fast) = rungs.remove(0);
        let list = match get(&link, &borrowed) {
            Ok(l) => String::from_utf8_lossy(&l).into_owned(),
            Err(e) => {
                last = e;
                continue;
            }
        };
        // A list that names a start piece is of MP4 pieces, which the reader of transport streams can't take.
        let plain = pieces(&list, &link).0.is_none();
        match timed(&list, &link).filter(|l| plain && !l.is_empty()) {
            Some(links) => return Ok(Pieces { links, headers, width, height, codec, fast, rest: rungs }),
            None => last = Error::Parse("a playlist of pieces that are not plain transport streams"),
        }
    }
    Err(last)
}

impl Pieces {
    /// The next best playlist of the same picture, for when this one shows nothing.
    pub fn fall_back(&self) -> Result<Pieces> {
        first_plain(self.rest.clone(), self.headers.clone())
    }
}

/// Takes the AAC sound out of transport stream packets, as it lies in them: frames with their own headers.
#[derive(Debug, Default)]
pub struct Sound {
    table: Option<u16>,
    sound: Option<u16>,
}

impl Sound {
    pub fn take(&mut self, packets: &[u8], out: &mut Vec<u8>) {
        for p in packets.as_chunks::<188>().0.iter().filter(|p| p[0] == 0x47) {
            let id = u16::from(p[1] & 0x1f) << 8 | u16::from(p[2]);
            let starts = p[1] & 0x40 != 0;
            let mut at = 4;
            if p[3] & 0x20 != 0 {
                at += 1 + usize::from(p[4]);
            }
            if p[3] & 0x10 == 0 || at >= 188 {
                continue;
            }
            let body = &p[at..];
            if id == 0 || Some(id) == self.table {
                // A table starts after a one byte skip count.
                let Some(t) = starts.then(|| body.get(1 + usize::from(body[0])..)).flatten() else { continue };
                if t.len() < 12 {
                    continue;
                }
                let end = (3 + (usize::from(t[1] & 0x0f) << 8 | usize::from(t[2]))).saturating_sub(4).min(t.len());
                if id == 0 {
                    let programs = t.get(8..end).unwrap_or_default().as_chunks::<4>().0.iter();
                    self.table = programs
                        .filter(|e| e[0] != 0 || e[1] != 0)
                        .map(|e| u16::from(e[2] & 0x1f) << 8 | u16::from(e[3]))
                        .next();
                } else {
                    let mut i = 12 + (usize::from(t[10] & 0x0f) << 8 | usize::from(t[11]));
                    while i + 5 <= end {
                        if t[i] == 0x0f {
                            self.sound = Some(u16::from(t[i + 1] & 0x1f) << 8 | u16::from(t[i + 2]));
                            break;
                        }
                        i += 5 + (usize::from(t[i + 3] & 0x0f) << 8 | usize::from(t[i + 4]));
                    }
                }
            } else if Some(id) == self.sound {
                if starts {
                    if body.len() > 9 && body[..3] == [0, 0, 1] {
                        out.extend_from_slice(body.get(9 + usize::from(body[8])..).unwrap_or_default());
                    }
                } else {
                    out.extend_from_slice(body);
                }
            }
        }
    }
}

/// Downloads the sound of the stream at `manifest` to `stem` with the ending its kind takes; returns the file.
/// Pieces are written front first as each next one is in; sound alone (written out as AAC) is told as a download
/// under way from its first piece, so a deck plays it while the rest comes.
pub fn fetch(manifest: &str, headers: &[(&str, &str)], stem: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
    let text = |url: &str| get(url, headers).map(|b| String::from_utf8_lossy(&b).into_owned());
    let first = text(manifest)?;
    let (list, base) = if first.contains("#EXTINF") {
        (first, manifest.to_string())
    } else {
        let link = sound(&first, manifest).ok_or(Error::Parse("no stream in the playlist"))?;
        (text(&link)?, link)
    };
    let (start, links) = pieces(&list, &base);
    if links.is_empty() {
        return Err(Error::Parse("an empty playlist"));
    }
    let start = start.map(|link| get(&link, headers)).transpose()?;
    let got: Vec<Mutex<Option<Vec<u8>>>> = links.iter().map(|_| Mutex::default()).collect();
    let (next, done, bytes) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicU64::new(0));
    let failed: Mutex<Option<Error>> = Mutex::default();
    let joined = Mutex::new(Joiner::default());
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(links.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Relaxed);
                    if i >= links.len() || failed.lock().is_ok_and(|f| f.is_some()) {
                        return;
                    }
                    let mut tries = 0;
                    let piece = loop {
                        // The whole size is a guess from the pieces so far.
                        let n = done.load(Relaxed).max(1) as u64;
                        let so_far = bytes.load(Relaxed);
                        if !progress(so_far, (so_far / n * links.len() as u64).max(so_far + 1)) {
                            break Err(Error::Stopped);
                        }
                        match get(&links[i], headers) {
                            Err(Error::Network(_)) if tries < TRIES => tries += 1,
                            other => break other,
                        }
                    };
                    let piece = piece.and_then(|b| {
                        bytes.fetch_add(b.len() as u64, Relaxed);
                        done.fetch_add(1, Relaxed);
                        if let Ok(mut slot) = got[i].lock() {
                            *slot = Some(b);
                        }
                        let mut j = joined.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        j.write(&got, start.as_deref(), stem).map_err(net)
                    });
                    if let Err(e) = piece {
                        if let Ok(mut f) = failed.lock() {
                            f.get_or_insert(e);
                        }
                        return;
                    }
                }
            });
        }
    });
    let j = joined.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some((file, to, part)) = j.file else {
        return Err(failed.into_inner().ok().flatten().unwrap_or(Error::Parse("no sound in the stream")));
    };
    drop(file);
    if let Some(e) = failed.into_inner().ok().flatten() {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if j.count == 0 || j.next < links.len() {
        let _ = std::fs::remove_file(&part);
        return Err(Error::Parse("no sound in the stream"));
    }
    std::fs::rename(&part, &to).map_err(net)?;
    if let Some(g) = &j.growing {
        g.0.finished(true);
    }
    Ok(to)
}

/// The file a stream's pieces are joined into, written front first: each piece once all before it are.
#[derive(Default)]
struct Joiner {
    /// The piece to write next.
    next: usize,
    /// The file being written, where it goes once whole, and where it is while not.
    file: Option<(std::fs::File, PathBuf, PathBuf)>,
    packets: bool,
    sound: Sound,
    audio: Vec<u8>,
    count: u64,
    /// The download as others see it while it comes, for a stream of sound alone.
    growing: Option<crate::growing::Guard>,
}

impl Joiner {
    /// Writes every piece in `got` that is next in line, each let go once it is: the stream is never held twice.
    fn write(&mut self, got: &[Mutex<Option<Vec<u8>>>], start: Option<&[u8]>, stem: &Path) -> std::io::Result<()> {
        use std::io::Write;
        while let Some(piece) = got.get(self.next).and_then(|m| m.lock().ok()?.take()) {
            if self.file.is_none() {
                self.packets = start.is_none() && piece.first() == Some(&0x47);
                let to = stem.with_extension(if self.packets { "aac" } else { "m4a" });
                let part = to.with_extension("part");
                let mut file = std::fs::File::create(&part)?;
                if let Some(s) = start {
                    file.write_all(s)?;
                    self.count += s.len() as u64;
                }
                // Plain AAC frames read from their front; a fragmented MP4 is read once whole.
                if self.packets {
                    let unknown = crate::growing::UNKNOWN;
                    let g = crate::growing::Growing::new(part.clone(), to.clone(), unknown, unknown);
                    self.growing = Some(crate::growing::start(std::sync::Arc::new(g)));
                }
                self.file = Some((file, to, part));
            }
            let piece: &[u8] = if self.packets {
                self.audio.clear();
                self.sound.take(&piece, &mut self.audio);
                &self.audio
            } else {
                &piece
            };
            if let Some((file, ..)) = &mut self.file {
                file.write_all(piece)?;
            }
            self.count += piece.len() as u64;
            if let Some(g) = &self.growing {
                g.0.wrote(0, piece.len() as u64);
            }
            self.next += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_sound_of_a_list() {
        let both = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=75506,CODECS=\"mp4a.40.5,avc1.4D400C\"\nhttps://a/low\n\
                    #EXT-X-STREAM-INF:BANDWIDTH=572569,CODECS=\"mp4a.40.2,avc1.640028\"\nhttps://a/high\n\
                    #EXT-X-STREAM-INF:BANDWIDTH=195534,CODECS=\"mp4a.40.2,avc1.4D401E\"\nmid/list.m3u8\n";
        assert_eq!(sound(both, "https://a/b/master.m3u8?x=1/2").as_deref(), Some("https://a/b/mid/list.m3u8"));
        let only = format!(
            "#EXT-X-MEDIA:URI=\"https://a/233\",TYPE=AUDIO,GROUP-ID=\"233\",NAME=\"Default\",DEFAULT=YES\n{both}"
        );
        assert_eq!(sound(&only, "https://a/m").as_deref(), Some("https://a/233"));
        let two = format!(
            "#EXT-X-MEDIA:URI=\"https://a/233\",TYPE=AUDIO,GROUP-ID=\"233\",NAME=\"Default\",DEFAULT=YES\n\
             #EXT-X-MEDIA:URI=\"https://a/234\",TYPE=AUDIO,GROUP-ID=\"234\",NAME=\"Default\",DEFAULT=NO\n{both}"
        );
        assert_eq!(sound(&two, "https://a/m").as_deref(), Some("https://a/234"));
        let (start, all) =
            pieces("#EXTM3U\n#EXT-X-MAP:URI=\"init\"\n#EXTINF:5.0,\ns1\n#EXTINF:5.0,\nhttps://b/s2\n", "https://a/l");
        assert_eq!(start.as_deref(), Some("https://a/init"));
        assert_eq!(all, ["https://a/s1", "https://b/s2"]);
    }

    /// A film wider than 16:9 is judged by its class: the quick picture is the small one, the sharp one no more
    /// than asked, though their heights fall a little short of the lines asked.
    #[test]
    fn picks_a_wide_films_picture_by_its_class() {
        let sizes = ["426x178", "640x266", "854x356", "1280x534", "1920x800"];
        let master: String = sizes
            .iter()
            .enumerate()
            .map(|(n, s)| {
                format!("#EXT-X-STREAM-INF:BANDWIDTH={},CODECS=\"avc1.4D401E\",RESOLUTION={s}\nhttps://a/{n}\n", n + 1)
            })
            .collect();
        let lines = |want| pictures(&master, "", want, false).into_iter().map(|p| p.2).collect::<Vec<_>>();
        assert_eq!(lines(360), [266, 356, 534, 800, 178]);
        assert_eq!(lines(720), [534, 800, 356, 266, 178]);
        let plain: String = ["640x360", "1280x720", "854x480"]
            .iter()
            .map(|s| format!("#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"avc1.4D401E\",RESOLUTION={s}\nhttps://a/{s}\n"))
            .collect();
        assert_eq!(pictures(&plain, "", 360, false)[0].2, 360);
        assert_eq!(pictures(&plain, "", 720, false)[0].2, 720);
    }

    #[test]
    fn picks_the_picture_of_a_list() {
        let row = |bits: u32, codecs: &str, size: &str, rate: u32, link: &str| {
            format!(
                "#EXT-X-STREAM-INF:BANDWIDTH={bits},CODECS=\"{codecs}\",RESOLUTION={size},FRAME-RATE={rate}\n{link}\n"
            )
        };
        let master = [
            "#EXTM3U\n#EXT-X-MEDIA:URI=\"https://a/234\",TYPE=AUDIO,GROUP-ID=\"234\",NAME=\"Default\"\n".to_owned(),
            row(250_000, "vp09.00.21.08,mp4a.40.2", "640x360", 30, "https://a/605"),
            row(300_000, "avc1.4D401E,mp4a.40.2", "640x360", 30, "230/list.m3u8"),
            row(1_400_000, "avc1.4D4020,mp4a.40.2", "1280x720", 60, "https://a/311"),
            row(900_000, "avc1.4D401F,mp4a.40.2", "1280x720", 30, "https://a/232"),
            row(800_000, "av01.0.05M.08,mp4a.40.2", "1280x720", 30, "https://a/698"),
            row(2_000_000, "avc1.640028,mp4a.40.2", "1920x1080", 30, "https://a/270"),
            "#EXT-X-STREAM-INF:BANDWIDTH=130000,CODECS=\"mp4a.40.2\"\nhttps://a/sound\n".to_owned(),
        ]
        .concat();
        let pick = |lines| pictures(&master, "https://a/b/master.m3u8", lines, false).into_iter().next();
        // H.264 alone, whatever else is as tall.
        let small = ("https://a/b/230/list.m3u8".to_owned(), 640, 360, "avc1.4D401E".to_owned(), false);
        assert_eq!(pick(360), Some(small));
        // Of two as tall, the one of 30 frames a second, unless smooth is wanted; then the other.
        let tall = |smooth| pictures(&master, "", 720, smooth).into_iter().map(|p| p.0).take(2).collect::<Vec<_>>();
        assert_eq!(tall(false), ["https://a/232", "https://a/311"]);
        assert_eq!(tall(true), ["https://a/311", "https://a/232"]);
        // Smooth never takes a smaller or larger picture for its frames: 360 lines has none of 60.
        assert_eq!(pictures(&master, "", 360, true)[0].2, 360);
        // The least that is tall enough, else the tallest there is.
        assert_eq!(pick(480).map(|p| p.2), Some(720));
        assert_eq!(pick(2160).map(|p| p.2), Some(1080));
        assert!(
            pictures("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"mp4a.40.2\"\nhttps://a/s\n", "", 360, false)
                .is_empty()
        );
    }

    #[test]
    fn reads_the_pieces_with_their_lengths() {
        let list = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:5.005,\ns0.m4s\n\
                    #EXTINF:4.5,title\nhttps://b/s1.m4s\n#EXT-X-ENDLIST\n";
        let all = timed(list, "https://a/v/list.m3u8?x=1").expect("read");
        assert_eq!(all, [("https://a/v/s0.m4s".to_owned(), 5.005), ("https://b/s1.m4s".to_owned(), 4.5)]);
        assert_eq!(timed("#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:5,\ns0.ts\n", "https://a/l"), None);
        assert_eq!(timed("#EXT-X-KEY:METHOD=NONE\n#EXTINF:5,\ns0.ts\n", "https://a/l").map(|l| l.len()), Some(1));
        assert_eq!(timed("#EXTINF:5,\n#EXT-X-BYTERANGE:100@0\nall.ts\n", "https://a/l"), None);
    }

    fn packet(id: u16, starts: bool, body: &[u8]) -> Vec<u8> {
        let fill = 184 - body.len();
        let mut p = vec![0x47, u8::from(starts) << 6 | (id >> 8) as u8, id as u8, if fill > 0 { 0x30 } else { 0x10 }];
        if fill > 0 {
            p.push((fill - 1) as u8);
            p.resize(4 + fill, 0xff);
        }
        p.extend_from_slice(body);
        p
    }

    #[test]
    fn takes_the_sound_out_of_packets() {
        let programs = [0, 0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0x00, 0, 0, 0, 0];
        let streams = [
            0, 2, 0xb0, 23, 0, 1, 0xc1, 0, 0, 0xe1, 0, 0xf0, 0, 0x1b, 0xe1, 0, 0xf0, 0, 0x0f, 0xe1, 1, 0xf0, 0, 0, 0,
            0, 0,
        ];
        let mut ts = packet(0, true, &programs);
        ts.extend(packet(0x1000, true, &streams));
        ts.extend(packet(0x101, true, &[0, 0, 1, 0xc0, 0, 0, 0x80, 0x80, 5, 1, 2, 3, 4, 5, 0xff, 0xf1, 7]));
        ts.extend(packet(0x100, false, &[9; 184]));
        ts.extend(packet(0x101, false, &[8, 8]));
        let mut out = Vec::new();
        Sound::default().take(&ts, &mut out);
        assert_eq!(out, [0xff, 0xf1, 7, 8, 8]);
    }

    #[test]
    fn a_piece_comes_from_the_next_server_when_the_nearest_is_out_of_reach() {
        let links = vec!["https://rr1---sn-hls-dark.example.com/seg.ts", "https://rr1---sn-hls-lit.example.com/seg.ts"];
        let mut asked = Vec::new();
        let mut ask = |link: &str, reaching: Duration| {
            asked.push((crate::http::host(link).to_owned(), reaching));
            if link.contains("dark") { Err(Error::Unreachable) } else { Ok(7) }
        };
        assert_eq!(reached(links.clone(), &mut ask).unwrap(), 7);
        // The next piece goes straight to the server that answered.
        assert_eq!(reached(links.clone(), &mut ask).unwrap(), 7);
        let hosts: Vec<&str> = asked.iter().map(|a| a.0.as_str()).collect();
        let (dark, lit) = ("rr1---sn-hls-dark.example.com", "rr1---sn-hls-lit.example.com");
        assert_eq!(hosts, [dark, lit, lit]);
        assert_eq!((asked[0].1, asked[1].1), (REACHING, REACHING_LAST), "only the last is waited on long");
        // Refused is an answer: nobody else is asked.
        let refused = reached(links, |_, _| Err::<u8, _>(Error::Status(403)));
        assert!(matches!(refused, Err(Error::Status(403))), "{refused:?}");
        let gone = vec!["https://rr1---sn-hls-gone.example.com/seg.ts"];
        let none = reached(gone, |_, _| Err::<u8, _>(Error::Unreachable));
        assert!(matches!(none, Err(Error::Unreachable)), "{none:?}");
    }

    /// A stream of sound alone is told as a download under way once its first piece is in, its front written,
    /// while a later piece is still held back by the server: a deck can play it before the rest comes.
    #[test]
    #[cfg_attr(miri, ignore = "its local server's threads still accept when the test ends, which Miri reports")]
    fn a_stream_of_pieces_plays_from_its_first_piece() {
        use std::io::{BufRead, Read, Write};
        let programs = [0, 0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0x00, 0, 0, 0, 0];
        let streams = [
            0, 2, 0xb0, 23, 0, 1, 0xc1, 0, 0, 0xe1, 0, 0xf0, 0, 0x1b, 0xe1, 0, 0xf0, 0, 0x0f, 0xe1, 1, 0xf0, 0, 0, 0,
            0, 0,
        ];
        let piece = move |b: u8| {
            let mut ts = packet(0, true, &programs);
            ts.extend(packet(0x1000, true, &streams));
            ts.extend(packet(0x101, true, &[0, 0, 1, 0xc0, 0, 0, 0x80, 0x80, 5, 1, 2, 3, 4, 5, 0xff, 0xf1, b, b]));
            ts
        };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = std::sync::Arc::new(Mutex::new(held));
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let (held, piece) = (held.clone(), piece);
                std::thread::spawn(move || {
                    let mut reader = std::io::BufReader::new(conn.try_clone().unwrap());
                    let mut conn = conn;
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
                        while reader.read_line(&mut line).unwrap_or(0) > 0 && !line.ends_with("\r\n\r\n") {}
                        let body = match path.as_str() {
                            "/list.m3u8" => b"#EXTM3U\n#EXTINF:5,\na.ts\n#EXTINF:5,\nb.ts\n#EXT-X-ENDLIST\n".to_vec(),
                            "/a.ts" => piece(1),
                            _ => {
                                // The last piece comes only once the test has looked at the front.
                                let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(5));
                                piece(2)
                            }
                        };
                        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
                        let _ = conn.write_all(head.as_bytes()).and_then(|()| conn.write_all(&body));
                        line.clear();
                    }
                });
            }
        });
        let dir = std::env::temp_dir().join(format!("djsugar-hls-front-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stem = dir.join("song");
        let link = format!("http://127.0.0.1:{port}/list.m3u8");
        let fetching = std::thread::spawn({
            let stem = stem.clone();
            move || fetch(&link, &[], &stem, &|_, _| true)
        });
        let at = std::time::Instant::now();
        let mut front = None;
        while front.is_none() && at.elapsed() < Duration::from_secs(3) {
            front = crate::growing::named(&dir, "song").filter(|g| g.ready() >= 4).map(|g| g.ready());
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = release.send(());
        let whole = fetching.join().unwrap().expect("fetched");
        let mut bytes = Vec::new();
        std::fs::File::open(&whole).unwrap().read_to_end(&mut bytes).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(front, Some(4), "the first piece's sound was not told before the last piece came");
        assert_eq!(whole.extension().and_then(|e| e.to_str()), Some("aac"));
        assert_eq!(bytes, [0xff, 0xf1, 1, 1, 0xff, 0xf1, 2, 2]);
    }

    /// `DJSUGAR_HLS=<a playlist link> cargo test -p sugar-net -- reads_a_real_stream --ignored --nocapture`
    #[test]
    #[ignore = "network"]
    fn reads_a_real_stream() {
        let Ok(link) = std::env::var("DJSUGAR_HLS") else { return };
        let dir = std::env::temp_dir().join("djsugar-hls");
        std::fs::create_dir_all(&dir).unwrap();
        let to = fetch(link.trim(), &[], &dir.join("stream"), &|_, _| true).unwrap();
        println!("{} {} bytes", to.display(), std::fs::metadata(&to).unwrap().len());
    }
}
