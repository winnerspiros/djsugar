//! Spotify's Canvas, the few seconds of looping video it shows with a song, as the music video of a song that
//! has no real one: looked up by name and length on the account signed in, or as the web player does without
//! one, kept on disk once fetched, and shown looped as it is, never matched to the song's beats.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use sugar_net::Hit;

use super::{Ask, Got};

/// Canvases kept on disk, the newest first, before the oldest are deleted: each is a few hundred kB.
const KEEP: usize = 60;

/// What a song is shown with: a real music video always comes first, a canvas only where there is none.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Video(String),
    Canvas,
    Still,
}

/// What to show for a song whose hunt `decided` on a video or none: none asks for its canvas, unless the song
/// was left meanwhile.
pub fn choose(decided: Option<String>, off: bool) -> Shown {
    match decided {
        Some(id) => Shown::Video(id),
        None if off => Shown::Still,
        None => Shown::Canvas,
    }
}

/// The Spotify track that is the song among those `found`: a track, not a list, that runs as long and carries
/// its name, as the song's sound is matched.
pub fn track<'a>(found: &'a [Hit], song: &Hit) -> Option<&'a Hit> {
    let tracks: Vec<Hit> = found.iter().filter(|h| !h.id.starts_with(crate::spotify::LIST)).cloned().collect();
    let id = crate::spotify::closest(&tracks, song)?.id.clone();
    found.iter().find(|h| h.id == id)
}

/// Where canvases are kept between launches, by their track's id.
fn dir() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("canvas"))
}

fn file(dir: &Path, track: &str) -> PathBuf {
    let id: String = track.chars().filter(char::is_ascii_alphanumeric).collect();
    dir.join(format!("{id}.mp4"))
}

/// Deletes the canvases beyond the newest [`KEEP`].
fn trim(dir: &Path) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut all: Vec<_> = read
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(_, p)| p.extension().is_some_and(|x| x == "mp4"))
        .collect();
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, p) in all.into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(p);
    }
}

/// The canvases looked for this launch, by song: none where it has none, so it is not asked twice.
fn looked() -> &'static Mutex<HashMap<String, Option<PathBuf>>> {
    static LOOKED: OnceLock<Mutex<HashMap<String, Option<PathBuf>>>> = OnceLock::new();
    LOOKED.get_or_init(Mutex::default)
}

/// The songs whose canvas is being looked up now.
static LOOKING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A song's claim to be looked up by this lookup alone, let go when dropped.
struct Looking(String);

impl Looking {
    fn all() -> std::sync::MutexGuard<'static, Vec<String>> {
        LOOKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn claim(name: &str) -> Option<Self> {
        let mut all = Self::all();
        (!all.iter().any(|n| n == name)).then(|| {
            all.push(name.to_owned());
            Self(name.to_owned())
        })
    }

    fn busy(name: &str) -> bool {
        Self::all().iter().any(|n| n == name)
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        Self::all().retain(|n| *n != self.0);
    }
}

/// The recording codes (ISRC) of songs this launch, by artist and title, as the source of their sound gave them:
/// the Spotify track is asked by its code before by its name and length.
static CODES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn coded(artist: &str, title: &str) -> String {
    format!("{} - {}", artist.trim(), title.trim()).to_lowercase()
}

/// Says the song `title` by `artist` is the recording `isrc`.
pub fn code(artist: &str, title: &str, isrc: &str) {
    let mut codes = CODES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if codes.len() >= 512 {
        codes.drain(..128);
    }
    codes.push((coded(artist, title), isrc.to_owned()));
}

pub(crate) fn code_of(artist: &str, title: &str) -> Option<String> {
    let key = coded(artist, title);
    let codes = CODES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    codes.iter().rev().find(|(k, _)| *k == key).map(|(_, c)| c.clone())
}

/// Looks the song's canvas up and fetches it to disk before it is shown, as its video's hunt begins: the hunt
/// that finds no video then hands it over at once, not after its own search and the canvas's fetch.
pub fn ahead(ask: &Ask) {
    let ask = ask.clone();
    let _ = std::thread::Builder::new().name("canvas ahead".into()).spawn(move || {
        let name = format!("{} - {}", ask.artist, ask.title);
        let said = |what: &str| crate::log::note(&format!("canvas for {name}, ahead: {what}"));
        let _ = remembered(looked(), &name, &said, || look(&ask, &said));
    });
}

/// The file `name`'s canvas is in, looked up once a launch: `look` says Some(None) when there surely is none, and
/// None when that is not known, which is not kept so it is asked again.
fn remembered(
    kept: &Mutex<HashMap<String, Option<PathBuf>>>,
    name: &str,
    said: &dyn Fn(&str),
    look: impl FnOnce() -> Option<Option<PathBuf>>,
) -> Option<PathBuf> {
    let memo = || kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // A lookup begun ahead of the song's turn is waited on, not made twice.
    let Some(_looking) = Looking::claim(name) else {
        while Looking::busy(name) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        return remembered(kept, name, said, look);
    };
    // Taken out first: a guard in the match's head would live through its arms, and the insert below would wait on
    // it forever.
    let had = memo().get(name).cloned();
    match had {
        Some(had) => {
            said(if had.is_some() { "found earlier this launch" } else { "none, as found earlier this launch" });
            had
        }
        None => {
            let file = look()?;
            memo().insert(name.to_owned(), file.clone());
            file
        }
    }
}

/// The song's canvas as a video to show looped, when Spotify has one for it; each step says what it found.
pub fn fetch(ask: &Ask) -> Option<Got> {
    let name = format!("{} - {}", ask.artist, ask.title);
    let at = std::time::Instant::now();
    let said = |what: &str| crate::log::note(&format!("canvas for {name}: {what}"));
    let file = remembered(looked(), &name, &said, || look(ask, &said))?;
    let probed = std::time::Instant::now();
    let secs = std::fs::File::open(&file).ok().and_then(|mut f| runs(&mut f)).or_else(|| super::length(&file));
    let Some(secs) = secs.filter(|s| *s > 0.5) else {
        said(&format!("refused, {} is no video that plays", file.display()));
        let _ = std::fs::remove_file(&file);
        looked().lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&name);
        return None;
    };
    if ask.off.load(std::sync::atomic::Ordering::Relaxed) {
        said("not shown, its song was left before it was had");
        return None;
    }
    said(&format!(
        "had, {secs:.1} s long (read in {} ms), handed to the video player after {} ms",
        probed.elapsed().as_millis(),
        at.elapsed().as_millis()
    ));
    let id = file.file_stem().map(|s| format!("canvas {}", s.to_string_lossy())).unwrap_or_default();
    Some(Got { file, id, secs: Some(secs), canvas: true, ..Got::default() })
}

/// How long an MP4 runs, from its movie header: read by hand, so a canvas waits on no decoder of the phone's.
fn runs(f: &mut (impl std::io::Read + std::io::Seek)) -> Option<f64> {
    use std::io::SeekFrom;
    // The end of the box `name` among those from here to `end`, read up to its body.
    fn find(f: &mut (impl std::io::Read + std::io::Seek), name: &[u8; 4], end: u64) -> Option<u64> {
        loop {
            let at = f.stream_position().ok()?;
            if at + 8 > end {
                return None;
            }
            let mut head = [0u8; 8];
            f.read_exact(&mut head).ok()?;
            let mut size = u64::from(u32::from_be_bytes(head[..4].try_into().ok()?));
            if size == 1 {
                let mut big = [0u8; 8];
                f.read_exact(&mut big).ok()?;
                size = u64::from_be_bytes(big);
            } else if size == 0 {
                size = end - at;
            }
            if &head[4..] == name {
                return Some(at + size);
            }
            if size < 8 {
                return None;
            }
            f.seek(SeekFrom::Start(at + size)).ok()?;
        }
    }
    let end = f.seek(SeekFrom::End(0)).ok()?;
    f.seek(SeekFrom::Start(0)).ok()?;
    let moov = find(f, b"moov", end)?;
    find(f, b"mvhd", moov)?;
    let mut v = [0u8; 4];
    f.read_exact(&mut v).ok()?;
    let (scale, length) = if v[0] == 1 {
        let mut b = [0u8; 28];
        f.read_exact(&mut b).ok()?;
        (u32::from_be_bytes(b[16..20].try_into().ok()?), u64::from_be_bytes(b[20..28].try_into().ok()?))
    } else {
        let mut b = [0u8; 16];
        f.read_exact(&mut b).ok()?;
        (u32::from_be_bytes(b[8..12].try_into().ok()?), u64::from(u32::from_be_bytes(b[12..16].try_into().ok()?)))
    };
    (scale > 0).then(|| length as f64 / f64::from(scale))
}

/// Looks the song up and fetches its canvas: Some(None) when it surely has none, None when that is not known
/// (a refused token, the network), so it is asked again with the next song's turn.
fn look(ask: &Ask, said: &dyn Fn(&str)) -> Option<Option<PathBuf>> {
    let account = crate::spotify::account();
    if account.is_none() {
        said("asked without an account, with the web player's anonymous token");
    }
    let Some(dir) = dir() else {
        said("refused, no folder to keep it in");
        return None;
    };
    let at = std::time::Instant::now();
    let search = |words: &str| match account {
        Some(a) => crate::spotify::list(a, &crate::spotify::search(words), None).map(|p| p.hits),
        None => sugar_net::spotweb::search(words),
    };
    // The very recording, by its code: a name in another script or a length a second off is no matter then.
    let by_code = code_of(&ask.artist, &ask.title).and_then(|isrc| {
        let hits = search(&format!("isrc:{isrc}")).ok()?;
        let near = |h: &&Hit| ask.secs == 0 || h.seconds == 0 || h.seconds.abs_diff(ask.secs) <= 10;
        let hit = hits.iter().filter(|h| !h.id.starts_with(crate::spotify::LIST)).find(near)?.clone();
        said(&format!("track {} found by its ISRC {isrc} in {} ms", hit.id, at.elapsed().as_millis()));
        Some(hit)
    });
    let found = match by_code.clone() {
        Some(hit) => Ok(vec![hit]),
        None => search(&format!("{} {}", ask.artist, ask.title)),
    };
    let found = match found {
        Ok(hits) => hits,
        Err(e) => {
            said(&format!("refused, Spotify's search failed: {e}"));
            return None;
        }
    };
    let song = Hit { artist: ask.artist.clone(), title: ask.title.clone(), seconds: ask.secs, ..Hit::default() };
    let Some(hit) = by_code.as_ref().or_else(|| track(&found, &song)) else {
        // Asked ahead before the song's length or code was known (a song TIDAL fetches ahead): not kept, so it is
        // asked again by its code and length when it plays.
        if ask.secs == 0 {
            said(&format!(
                "none yet, no track of {} found by name, its length not known: asked again later",
                found.len()
            ));
            return None;
        }
        said(&format!("none, no track of {} found runs {} s under that name", found.len(), ask.secs));
        return Some(None);
    };
    let to = file(&dir, &hit.id);
    if to.exists() {
        said(&format!("found as track {}, kept from an earlier launch", hit.id));
        return Some(Some(to));
    }
    let asked = match account {
        Some(a) => djsugar_spotify::canvas(a, &hit.id),
        None => sugar_net::spotweb::canvas(&hit.id).map_err(|e| e.to_string()),
    };
    let url = match asked {
        Ok(Some(url)) => url,
        Ok(None) if account.is_none() => {
            // Spotify gives anonymous tokens hardly any canvas, so this none is not kept: signed in, it may show.
            said(&format!("none for track {} without an account ({} ms)", hit.id, at.elapsed().as_millis()));
            return None;
        }
        Ok(None) => {
            said(&format!("none, track {} has no canvas ({} ms)", hit.id, at.elapsed().as_millis()));
            return Some(None);
        }
        Err(e) => {
            said(&format!("refused, Spotify did not say for track {}: {e}", hit.id));
            return None;
        }
    };
    let _ = std::fs::create_dir_all(&dir);
    let going = |_: u64, _: u64| !ask.off.load(std::sync::atomic::Ordering::Relaxed);
    // In ranges on four threads, kept whole only once all is in: one thread took 21 s over 8.5 MB.
    let got = sugar_net::http::download(&url, &[], &to, None, 4, &going).map_err(|e| e.to_string());
    match got {
        Ok(n) => {
            said(&format!("found for track {}, {} kB fetched in {} ms", hit.id, n / 1000, at.elapsed().as_millis()));
            trim(&dir);
            Some(Some(to))
        }
        Err(e) => {
            said(&format!("refused, its video was not fetched: {e}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: &str, artist: &str, title: &str, seconds: u32) -> Hit {
        Hit { id: id.into(), artist: artist.into(), title: title.into(), seconds, ..Hit::default() }
    }

    /// A canvas looked up for the first time is kept for the launch, and the lookup does not wait on itself.
    #[test]
    fn a_canvas_looked_up_is_kept_without_waiting_on_its_own_memo() {
        let memo: std::sync::Arc<Mutex<HashMap<String, Option<PathBuf>>>> = std::sync::Arc::default();
        let (done, back) = std::sync::mpsc::channel();
        let held = memo.clone();
        std::thread::spawn(move || {
            let first = remembered(&held, "a - t", &|_| (), || Some(Some(PathBuf::from("c.mp4"))));
            let again = remembered(&held, "a - t", &|_| (), || panic!("asked twice"));
            let _ = done.send((first, again));
        });
        let got = back.recv_timeout(std::time::Duration::from_secs(5)).expect("the lookup waited on its memo");
        assert_eq!(got, (Some(PathBuf::from("c.mp4")), Some(PathBuf::from("c.mp4"))));
    }

    #[test]
    fn a_real_video_comes_before_a_canvas_and_a_canvas_before_a_still() {
        assert_eq!(choose(Some("mv".into()), false), Shown::Video("mv".into()));
        assert_eq!(choose(Some("mv".into()), true), Shown::Video("mv".into()));
        assert_eq!(choose(None, false), Shown::Canvas);
        assert_eq!(choose(None, true), Shown::Still, "a song left meanwhile asks for nothing more");
    }

    #[test]
    fn the_track_runs_as_long_and_carries_the_name() {
        let found = [
            hit("playlist:p1", "Lia", "Sun", 0),
            hit("t1", "Lia", "Sun (Live)", 201),
            hit("t2", "Lia", "Sun", 330),
            hit("t3", "Lia", "Sun", 202),
        ];
        let song = hit("", "Lia", "Sun", 200);
        assert_eq!(track(&found, &song).map(|h| h.id.as_str()), Some("t3"));
        assert_eq!(track(&found[..3], &song), None, "no take of the same length");
    }

    #[test]
    fn a_canvas_length_is_read_from_its_movie_header() {
        let bx = |name: &[u8; 4], body: &[u8]| [&((body.len() + 8) as u32).to_be_bytes()[..], name, body].concat();
        let mvhd = [&[0u8; 4][..], &[0; 8], &600u32.to_be_bytes(), &4500u32.to_be_bytes(), &[0; 80]].concat();
        let moov = bx(b"moov", &[bx(b"udta", &[1, 2, 3]), bx(b"mvhd", &mvhd)].concat());
        let file = [bx(b"ftyp", b"isom"), bx(b"mdat", &[0; 64]), moov].concat();
        assert_eq!(runs(&mut std::io::Cursor::new(file)), Some(7.5));
        assert_eq!(runs(&mut std::io::Cursor::new(bx(b"ftyp", b"isom"))), None, "no movie header");
    }

    #[test]
    fn a_kept_canvas_is_named_by_its_track_alone() {
        assert_eq!(file(Path::new("/c"), "4uLU6h/../x"), PathBuf::from("/c/4uLU6hx.mp4"));
    }
}
