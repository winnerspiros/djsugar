//! Spotify in the streaming hub: the account's lists as hits, and its tracks as files for the decks.

use std::path::{Path, PathBuf};

use serde_json::Value;
use sugar_net::youtube::YouTube;
use sugar_net::{Error, Hit, Result};

use crate::hub::Page;

/// Tracks asked for at a time.
const PAGE: usize = 50;
/// What a playlist's ID starts with among the hits, where a track's is bare.
pub const LIST: &str = "playlist:";
/// The account's liked songs, the list shown first.
pub const LIKED: &str = "liked";
pub const LISTS: &str = "playlists";

/// The request for a search.
pub fn search(query: &str) -> String {
    format!("search:{query}")
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

/// A track or playlist of a reply as a hit.
fn hit(v: &Value) -> Hit {
    match v["name"].as_str() {
        Some(name) => Hit {
            id: format!("{LIST}{}", text(&v["id"])),
            title: name.to_owned(),
            artist: format!("{} tracks", v["count"].as_i64().unwrap_or(0)),
            seconds: 0,
            art: text(&v["artwork"]),
            isrc: v["isrc"].as_str().filter(|c| !c.is_empty()).map(str::to_ascii_uppercase),
        },
        None => Hit {
            id: text(&v["id"]),
            title: text(&v["title"]),
            artist: text(&v["artist"]),
            seconds: v["durationSec"].as_u64().unwrap_or(0) as u32,
            art: text(&v["artwork"]),
            isrc: None,
        },
    }
}

/// A reply's hits and where its next page starts.
fn page(reply: &Value) -> Page {
    let hits = reply["items"].as_array().map(|a| a.iter().map(hit).collect()).unwrap_or_default();
    let more = reply["next"].as_i64().filter(|&n| n >= 0).map(|n| n.to_string());
    Page { hits, more }
}

/// One page of `request`, from the start or from where `more` says.
pub fn list(dir: &Path, request: &str, more: Option<&str>) -> Result<Page> {
    let offset = more.and_then(|m| m.parse().ok()).unwrap_or(0);
    djsugar_spotify::browse(dir, request, offset, PAGE).map(|v| page(&v)).map_err(Error::Refused)
}

/// The account's plays, saved tracks and top songs and artists, for Flow; nothing when Spotify says no.
pub fn history(dir: &Path) -> Vec<sugar_net::Played> {
    let rows = djsugar_spotify::history(dir).unwrap_or_default();
    rows.iter()
        .filter_map(|v| {
            let how = match v["how"].as_str()? {
                "played" => sugar_net::Heard::Played,
                "liked" => sugar_net::Heard::Liked,
                _ => sugar_net::Heard::Top,
            };
            Some(sugar_net::Played {
                artist: text(&v["artist"]),
                title: text(&v["title"]),
                isrc: text(&v["isrc"]),
                seconds: (v["ms"].as_u64().unwrap_or(0) / 1000) as u32,
                at: sugar_net::epoch(v["at"].as_str().unwrap_or_default()),
                how,
            })
        })
        .filter(|p| !p.artist.is_empty())
        .collect()
}

/// The account's name as Spotify shows it.
pub fn name(dir: &Path) -> Option<String> {
    let v = djsugar_spotify::browse(dir, "profile", 0, 1).ok()?;
    v["name"].as_str().map(str::to_owned)
}

/// Whether a hit runs as long as the track, give or take.
fn same_length(h: &Hit, seconds: u32) -> bool {
    seconds > 0 && h.seconds.abs_diff(seconds) <= 3
}

/// A name with only its letters and digits left, in small letters.
fn bare(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Whether a hit's name holds the track's.
fn named(h: &Hit, title: &str) -> bool {
    let title = bare(title);
    !title.is_empty() && bare(&h.title).contains(&title)
}

/// A name's words, in small letters.
fn parts(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// Whether a hit's name has one of `marks` among its words and the track's has not.
fn marked(h: &Hit, title: &str, marks: &[&str]) -> bool {
    let (theirs, ours) = (parts(&h.title), parts(title));
    marks.iter().any(|m| theirs.iter().any(|w| w == m) && !ours.iter().any(|w| w == m))
}

/// Whether a hit says it is another take of a song than the track is: a remix, a live one, a cover.
fn another_take(h: &Hit, title: &str) -> bool {
    const TAKES: [&str; 11] =
        ["remix", "live", "cover", "karaoke", "instrumental", "sped", "spedup", "slowed", "nightcore", "8d", "mashup"];
    marked(h, title, &TAKES) || a_cut(h, title)
}

/// Whether a hit says it is a piece of a song shown before the song is out, which is never the song: a snippet,
/// a preview, one not yet released.
fn a_cut(h: &Hit, title: &str) -> bool {
    const CUTS: [&str; 12] = [
        "unreleased",
        "snippet",
        "preview",
        "teaser",
        "trailer",
        "leak",
        "leaked",
        "shorts",
        "ακυκλοφόρητο",
        "ακυκλοφορητο",
        "απόσπασμα",
        "προσεχώς",
    ];
    marked(h, title, &CUTS)
}

/// Whether a name is written in letters other than Latin ones.
fn foreign(name: &str) -> bool {
    name.chars().any(|c| c.is_alphabetic() && !c.is_ascii())
}

/// Whether a hit may be the track: it carries its name, or is written in other letters, where a name cannot
/// be compared. One in the same letters under another name is another song.
fn may_be(h: &Hit, title: &str) -> bool {
    named(h, title) || foreign(&h.title) != foreign(title)
}

/// The YouTube hit that is the track: one that runs as long and may be it, by the track's name before any
/// other; never another take of it nor a cut of it, which are other sounds under its name. None when there is
/// none such.
pub(crate) fn closest<'a>(found: &'a [Hit], track: &Hit) -> Option<&'a Hit> {
    let same = || {
        let fits = |h: &&Hit| same_length(h, track.seconds) && may_be(h, &track.title) && crate::pick::made(h, track);
        found.iter().filter(fits).filter(|h| !another_take(h, &track.title))
    };
    same().find(|h| named(h, &track.title)).or_else(|| same().next())
}

static ACCOUNT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Tells where the account is kept, so lyrics can be asked for from anywhere.
pub fn kept_in(dir: &Path) {
    let _ = ACCOUNT.set(dir.to_path_buf());
}

/// Where the account signed in is kept; None while none is, or while Spotify is hidden: its own connection
/// bypasses the network gate, so this is its gate.
pub fn account() -> Option<&'static Path> {
    let shown = crate::services::shown(crate::hub::Service::Spotify);
    ACCOUNT.get().filter(|d| shown && djsugar_spotify::logged_in(d)).map(PathBuf::as_path)
}

/// Spotify's lyrics for a track of any origin, and whether its track is the very recording: looked up by its
/// ISRC first where the song's source gave one, else by name, where it must run as long and carry the name.
pub fn words(artist: &str, title: &str, seconds: f64) -> Option<(String, bool)> {
    let dir = account()?;
    let long = seconds.round() as u32;
    let tracks = |q: &str| list(dir, &search(q), None).map(|p| p.hits).unwrap_or_default();
    let isrc = crate::video::canvas::code_of(artist, title);
    let exact = isrc.as_ref().and_then(|code| {
        let near = |h: &&Hit| long == 0 || h.seconds == 0 || h.seconds.abs_diff(long) <= 10;
        tracks(&format!("isrc:{code}")).into_iter().filter(|h| !h.id.starts_with(LIST)).find(|h| near(&h))
    });
    let (same, how) = match exact {
        Some(h) => (h, format!("by its ISRC {}", isrc.unwrap_or_default())),
        None => {
            let found = tracks(&format!("{artist} {title}"));
            let fits = |h: &&Hit| !h.id.starts_with(LIST) && long > 0 && h.seconds.abs_diff(long) <= 3;
            (found.iter().filter(fits).find(|h| named(h, title))?.clone(), "by name and length".to_owned())
        }
    };
    let text = djsugar_spotify::lyrics(dir, &same.id).ok().flatten()?;
    crate::log::note(&format!("lyrics: Spotify's track {} \"{}\", matched {how}", same.id, same.title));
    Some((text, how.starts_with("by its ISRC")))
}

/// What Spotify knows of a song by name: its artist's genres, its tempo and key. None without an account or
/// a match.
pub fn about(artist: &str, title: &str) -> Option<djsugar_spotify::About> {
    let dir = account()?;
    djsugar_spotify::about(dir, artist, title).ok().flatten()
}

/// The track as a file in `cache`. Spotify gives the name and the lyrics; the sound is its match on YouTube,
/// looked for once and remembered.
pub fn fetch(
    dir: &Path,
    youtube: &YouTube,
    hit: &Hit,
    cache: &Path,
    progress: sugar_net::Progress<'_>,
) -> Result<PathBuf> {
    let words = std::thread::spawn({
        let (d, id) = (dir.to_path_buf(), hit.id.clone());
        move || djsugar_spotify::lyrics(&d, &id).ok().flatten()
    });
    let none: Songs = std::sync::Arc::new(|_: &str| Vec::new());
    let sound = matched(youtube, hit, cache, "spotify", &none, progress)?;
    let lrc = sound.with_extension("lrc");
    // The words may take longer than the sound; the deck does not wait for them.
    if !lrc.exists() {
        std::thread::spawn(move || {
            if let Ok(Some(text)) = words.join() {
                let _ = std::fs::write(lrc, text);
            }
        });
    }
    Ok(sound)
}

/// The file a match is remembered in: the id comes from the net, so only its letters, digits, `-` and `_` go
/// into the name, and it can never reach outside the cache.
fn judged_name(service: &str, id: &str) -> String {
    let id: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    format!("{}-{id}.judged.txt", service.to_ascii_lowercase().replace(' ', ""))
}

/// The name, without its ending, of the file a catalogue's track is fetched into once its match is remembered in
/// `cache`: the video's id, or the label's own file. None while no match is remembered.
pub(crate) fn matched_stem(cache: &Path, service: &str, id: &str) -> Option<String> {
    let video = std::fs::read_to_string(cache.join(judged_name(service, id))).ok()?;
    let video = video.trim();
    Some(video.strip_prefix(LABEL).map_or_else(|| video.to_owned(), |id| format!("panik-{id}")))
}

/// The sound of a track a catalogue names: its match on YouTube, looked for once and remembered under `service`.
pub fn matched(
    youtube: &YouTube,
    hit: &Hit,
    cache: &Path,
    service: &str,
    other: &Songs,
    progress: sugar_net::Progress<'_>,
) -> Result<PathBuf> {
    let video = match_of(youtube, hit, cache, service, other)?;
    match video.strip_prefix(LABEL) {
        Some(id) => sugar_net::panik::Panik.fetch(id, cache, progress),
        None => youtube.fetch(&video, cache, progress),
    }
}

/// How long a match is looked for before the searches after the first are left: one took 54.7 s.
const MATCH_BUDGET: std::time::Duration = std::time::Duration::from_secs(12);

/// The video (or the label's own file, after [`LABEL`]) that is `hit`'s match, remembered in `cache` once judged.
pub fn match_of(youtube: &YouTube, hit: &Hit, cache: &Path, service: &str, other: &Songs) -> Result<String> {
    // The same track matched at once, the line's and a deck's: the second waits and reads the first's match.
    static MATCHING: sugar_net::flight::Flights = sugar_net::flight::Flights::new();
    let _matching = MATCHING.join(&format!("{service} {}", hit.id), std::time::Duration::from_secs(15));
    // Matches remembered before the one judge are under another name, and are left behind.
    let known = cache.join(judged_name(service, &hit.id));
    let video = match std::fs::read_to_string(&known) {
        Ok(video) => {
            sugar_net::youtube::note_match_known(&video);
            video
        }
        Err(_) => {
            let began = std::time::Instant::now();
            // The label's site is asked alongside, so a song its own channel uploaded costs no extra wait.
            let site = ask_label(hit);
            // A catalogue may spell a name as YouTube does not: nothing found that runs as long, YouTube Music
            // is asked, then the title alone; only then is a video of another length taken, by its name.
            let both = format!("{} {}", hit.artist, hit.title);
            // Both are asked at once; a find none could beat is taken from whichever answers first.
            let (first, songs) = {
                let (yt, words, other) = (youtube.clone(), both.clone(), other.clone());
                let videos = move || yt.search(&words, None).map(|p| p.hits);
                let words = both.clone();
                asked_at_once(videos, move || other(&words), hit)
            };
            let mut failed = Error::Refused("Nothing found".into());
            let first = first.unwrap_or_else(|e| {
                failed = e;
                Vec::new()
            });
            let mut ask = |words: &str| match youtube.search(words, None) {
                Ok(found) => found.hits,
                Err(e) => {
                    failed = e;
                    Vec::new()
                }
            };
            let alone;
            let mut picks = judged(crate::pick::ranked(&songs, &first, hit), hit);
            let spelled;
            // A name in another script that found nothing right is asked once more as the catalogues spell it.
            // Searches that went unanswered this long are not followed by more: the other sources are asked.
            let late = || began.elapsed() >= MATCH_BUDGET;
            if picks.is_empty()
                && !late()
                && let Some(latin) = spelled_out(&both)
            {
                crate::log::note(&format!("match: asked again as \"{latin}\""));
                spelled = ask(&latin);
                picks = judged(crate::pick::ranked(&[], &spelled, hit), hit);
            }
            if picks.is_empty() && !late() {
                alone = ask(&hit.title);
                picks = judged(crate::pick::ranked(&[], &alone, hit), hit);
            }
            let best = picks.first().map(|p| p.hit.id.clone());
            let took = began.elapsed().as_millis();
            let Some(best) = best else {
                // Named, so that a song no search finds can be looked into.
                crate::log::note(&format!(
                    "{service} {}: no find the judge takes for \"{both}\" in {took} ms; asking other sources",
                    hit.id
                ));
                return Err(failed);
            };
            let told = |p: Option<&crate::pick::Pick<'_>>| p.map_or_else(|| "none".into(), |p| p.told(hit));
            crate::log::note(&format!(
                "{service} {}: matched in {took} ms -> {}; runner-up {}",
                hit.id,
                told(picks.first()),
                told(picks.get(1))
            ));
            let best = picks.first().and_then(|p| from_label(p.hit, hit, &site, began)).unwrap_or(best);
            let _ = std::fs::create_dir_all(cache);
            let _ = std::fs::write(&known, &best);
            best
        }
    };
    Ok(video)
}

/// The YouTube video of a remembered match, none for the label's own file.
pub fn on_youtube(video: &str) -> Option<&str> {
    (!video.starts_with(LABEL)).then_some(video)
}

/// YouTube Music's songs by some words, asked on a thread of its own.
pub(crate) type Songs = std::sync::Arc<dyn Fn(&str) -> Vec<Hit> + Send + Sync>;

/// YouTube's videos and YouTube Music's songs for a track, asked at once. A find the judge takes with the best
/// score there is ([`crate::pick::BEST`]) is taken from whichever answers first, without waiting for the other: the
/// other could only tie it. Otherwise both are waited for, and the match takes as long as the slower of them.
fn asked_at_once(
    videos: impl FnOnce() -> Result<Vec<Hit>> + Send + 'static,
    songs: impl FnOnce() -> Vec<Hit> + Send + 'static,
    track: &Hit,
) -> (Result<Vec<Hit>>, Vec<Hit>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let to = tx.clone();
    std::thread::spawn(move || {
        let _ = to.send((Some(videos()), None));
    });
    std::thread::spawn(move || {
        let _ = tx.send((None, Some(songs())));
    });
    let (mut v, mut s): (Option<Result<Vec<Hit>>>, Option<Vec<Hit>>) = (None, None);
    while v.is_none() || s.is_none() {
        let Ok((videos, songs)) = rx.recv() else { break };
        v = videos.or(v);
        s = songs.or(s);
        let none = Vec::new();
        let found = v.as_ref().and_then(|r| r.as_ref().ok()).unwrap_or(&none);
        let picks = judged(crate::pick::ranked(s.as_deref().unwrap_or_default(), found, track), track);
        if picks.first().is_some_and(|p| p.score >= crate::pick::BEST) {
            break;
        }
    }
    (v.unwrap_or_else(|| Ok(Vec::new())), s.unwrap_or_default())
}

/// What a remembered match starts with when it is the label's own file rather than a video.
const LABEL: &str = "panik:";
/// The channels Panik Records uploads its own songs to, as YouTube names them under a video.
/// The main one is PanikRecordsTube, channel UCE2a9E3B2EjO0_rg2mgVmlg.
const LABEL_CHANNELS: [&str; 2] = ["panikrecordstube", "panikrecords"];
/// How long after the match began the label's site may still answer; past it YouTube is kept.
const LABEL_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);
/// The least the label's site is waited for once the match is known, so a site that answers at once is heard.
const LABEL_GRACE: std::time::Duration = std::time::Duration::from_millis(150);

/// The label's songs named like the track, asked on a thread of its own and handed back when they come.
fn ask_label(track: &Hit) -> std::sync::mpsc::Receiver<Vec<Hit>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let q = format!("{} {}", track.artist, track.title);
    std::thread::spawn(move || {
        let found = crate::hub::panik_search(&sugar_net::panik::Panik, &q, None).map(|p| p.hits);
        let _ = tx.send(found.unwrap_or_default());
    });
    rx
}

/// Whether a video was uploaded by the label's own channel.
fn by_label(video: &Hit) -> bool {
    LABEL_CHANNELS.contains(&bare(&video.artist).as_str())
}

/// The label's own file to take in place of `video`, remembered as such, when the label uploaded the video and its
/// site answered in time with the same song. Says why not when the video is the label's.
fn from_label(
    video: &Hit,
    track: &Hit,
    site: &std::sync::mpsc::Receiver<Vec<Hit>>,
    began: std::time::Instant,
) -> Option<String> {
    if !by_label(video) {
        return None;
    }
    let wait = LABEL_WAIT.saturating_sub(began.elapsed()).max(LABEL_GRACE);
    let asked = std::time::Instant::now();
    let Ok(found) = site.recv_timeout(wait) else {
        crate::log::note(&format!(
            "PANIK: {} kept as its YouTube upload {}: the label's site gave no answer in {} ms",
            track.title,
            video.id,
            asked.elapsed().as_millis()
        ));
        return None;
    };
    match label_copy(video, track, &found) {
        Ok(song) => {
            crate::log::note(&format!(
                "PANIK: {} taken from the label's site in place of its YouTube upload {} (song {}, {} s, answered \
                 {} ms after the match began)",
                track.title,
                video.id,
                song.id,
                song.seconds,
                began.elapsed().as_millis()
            ));
            Some(format!("{LABEL}{}", song.id))
        }
        Err(why) => {
            crate::log::note(&format!("PANIK: {} kept as its YouTube upload {}: {why}", track.title, video.id));
            None
        }
    }
}

/// A song name as matched against the label's: what it says in brackets or after a "feat" left off, then spelled
/// alike however its Greek is written ("Mia Zografia (o kosmos mas)" reads as "Μια Ζωγραφιά" does).
fn label_key(name: &str) -> String {
    let lower = name.to_lowercase();
    let cut = ["(", "[", " feat", " ft.", " ft ", " featuring", " με τ"]
        .iter()
        .filter_map(|m| lower.find(m))
        .min()
        .unwrap_or(lower.len());
    sugar_net::panik::spelled(&lower[..cut])
}

/// Whether two keyed names are one: the same, or one holding the other when it is long enough not to be chance.
fn one_name(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (a == b || (a.len().min(b.len()) >= 4 && (a.contains(b) || b.contains(a))))
}

/// Whether the site's artist is the track's: any of either's names (split at "&", ",", "feat" and the like) is the
/// other's, or the upload's own title names the site's artist.
fn one_artist(site: &str, track: &str, upload: &str) -> bool {
    let names = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(['&', ',', '/', '+', ';'])
            .flat_map(|p| p.split(" feat").flat_map(|p| p.split(" ft.")).flat_map(|p| p.split(" x ")))
            .flat_map(|p| p.split(" και "))
            .map(sugar_net::panik::spelled)
            .filter(|n| n.len() >= 3)
            .collect()
    };
    let (ours, theirs) = (names(track), names(site));
    let upload = sugar_net::panik::spelled(upload);
    ours.iter().any(|o| theirs.iter().any(|t| one_name(o, t))) || theirs.iter().any(|t| upload.contains(t.as_str()))
}

/// The song among the label's site's finds that is the same as its upload `video` of `track`: named the same
/// however its Greek is spelled and whatever it adds in brackets, by the same artist, running as long to the few
/// seconds (the nearest when more do). Why none is, when none is.
fn label_copy<'a>(video: &Hit, track: &Hit, found: &'a [Hit]) -> std::result::Result<&'a Hit, String> {
    if found.is_empty() {
        return Err("the label's site has no song by that name".into());
    }
    let title = label_key(&track.title);
    let upload = sugar_net::panik::spelled(&video.title);
    let same = |h: &&Hit| {
        let name = label_key(&h.title);
        let named = one_name(&name, &title) || (name.len() >= 4 && upload.contains(&name));
        named && one_artist(&h.artist, &track.artist, &video.title)
    };
    let alike: Vec<&Hit> = found.iter().filter(same).collect();
    let Some(first) = alike.first() else {
        return Err(format!("none of the site's {} songs is the same title by the same artist", found.len()));
    };
    let lengths = [video.seconds, track.seconds];
    alike
        .iter()
        .copied()
        .filter(|h| lengths.iter().any(|&s| same_length(h, s)))
        .min_by_key(|h| lengths.iter().filter(|&&s| s > 0).map(|&s| h.seconds.abs_diff(s)).min().unwrap_or(u32::MAX))
        .ok_or_else(|| format!("the site's {} runs {} s, the upload {} s", first.title, first.seconds, video.seconds))
}

/// The ranked finds the one judge takes, every other source's finds being judged so too.
/// `words` in Latin letters when they are written in another script; None for words in Latin, asked once only.
fn spelled_out(words: &str) -> Option<String> {
    let latin = sugar_net::latin::latin(words);
    (sugar_net::latin::non_latin(words) && !latin.trim().is_empty()).then_some(latin)
}

fn judged<'a>(picks: Vec<crate::pick::Pick<'a>>, track: &Hit) -> Vec<crate::pick::Pick<'a>> {
    picks.into_iter().filter(|p| crate::pick::judge(p.hit, track).is_ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_another_script_is_asked_again_in_latin_letters() {
        assert_eq!(spelled_out("Земфира Искала").as_deref(), Some("Zemfira Iskala"));
        assert_eq!(spelled_out("Zemfira Iskala"), None);
        let track = Hit {
            id: "t".into(),
            title: "Искала".into(),
            artist: "Земфира".into(),
            seconds: 220,
            ..Default::default()
        };
        let video = Hit {
            id: "v".into(),
            title: "Zemfira - Iskala".into(),
            artist: "Zemfira".into(),
            seconds: 221,
            ..Default::default()
        };
        assert!(crate::pick::judge(&video, &track).is_ok(), "the judge reads both sides in Latin letters");
    }

    #[test]
    fn the_labels_own_upload_is_taken_from_its_site_when_it_is_the_same_song() {
        let hit = |id: &str, title: &str, artist: &str, seconds| Hit {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            seconds,
            ..Default::default()
        };
        let track = hit("t", "Pao", "Marina Satti", 200);
        let upload = hit("yt1", "Marina Satti - Pao - Official Music Video", "PanikRecordsTube", 201);
        let stranger = hit("yt2", "Marina Satti - Pao", "Some Fan", 201);
        assert!(by_label(&upload) && by_label(&hit("", "", "Panik Records", 0)));
        assert!(!by_label(&stranger));
        let site = [hit("901", "Other", "Marina Satti", 201), hit("902", "Pao", "Marina Satti", 202)];
        assert_eq!(label_copy(&upload, &track, &site).map(|h| h.id.as_str()), Ok("902"));
        let longer = [hit("903", "Pao", "Marina Satti", 240)];
        assert!(label_copy(&upload, &track, &longer).unwrap_err().contains("runs 240 s"), "another length: YouTube");
        assert!(label_copy(&upload, &track, &[hit("904", "Pao", "Someone Else", 201)]).is_err());
        assert!(label_copy(&upload, &track, &[]).is_err());
    }

    #[test]
    fn the_labels_copy_is_found_however_its_greek_is_spelled() {
        let hit = |id: &str, title: &str, artist: &str, seconds| Hit {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            seconds,
            ..Default::default()
        };
        let track = hit("t", "Mia Zografia (o kosmos mas)", "Midenistis", 237);
        let upload = hit("yt", "Μηδενιστής - Μια Ζωγραφιά (Ο Κόσμος Μας) feat. Demy", "PanikRecordsTube", 236);
        let site = [hit("1", "Μια Ζωγραφιά", "Μηδενιστής & Demy", 238), hit("2", "Άλλο", "Μηδενιστής", 237)];
        assert_eq!(label_copy(&upload, &track, &site).map(|h| h.id.as_str()), Ok("1"));
        let greeklish = [hit("3", "Mia Zwgrafia", "Midenistis feat. Demy", 237)];
        assert_eq!(label_copy(&upload, &track, &greeklish).map(|h| h.id.as_str()), Ok("3"));
        let nearest = [hit("4", "Mia Zografia", "Midenistis", 239), hit("5", "Mia Zografia", "Midenistis", 236)];
        assert_eq!(label_copy(&upload, &track, &nearest).map(|h| h.id.as_str()), Ok("5"));
        assert!(label_copy(&upload, &track, &[hit("6", "Μια Ζωγραφιά", "Άλλος Τραγουδιστής", 237)]).is_err());
    }

    #[test]
    fn a_slow_label_site_leaves_the_youtube_match() {
        let upload = Hit {
            id: "yt1".into(),
            title: "Pao".into(),
            artist: "PanikRecordsTube".into(),
            seconds: 200,
            ..Default::default()
        };
        let track = Hit { title: "Pao".into(), artist: "Marina Satti".into(), seconds: 200, ..Default::default() };
        let (_tx, rx) = std::sync::mpsc::channel();
        let long_ago = std::time::Instant::now() - LABEL_WAIT;
        assert_eq!(from_label(&upload, &track, &rx, long_ago), None);
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(vec![Hit { id: "902".into(), ..track.clone() }]);
        assert_eq!(from_label(&upload, &track, &rx, long_ago).as_deref(), Some("panik:902"));
    }

    #[test]
    fn a_sure_find_from_the_first_search_to_answer_does_not_wait_for_the_other() {
        fn hit(id: &str, title: &str, artist: &str) -> Hit {
            Hit { id: id.into(), title: title.into(), artist: artist.into(), seconds: 200, ..Default::default() }
        }
        let track = hit("t", "Pao", "Marina Satti");
        let slow = || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            Ok(vec![hit("v", "Marina Satti - Pao", "Some Fan")])
        };
        let at = std::time::Instant::now();
        let (videos, songs) = asked_at_once(slow, || vec![hit("s", "Pao", "Marina Satti")], &track);
        assert!(at.elapsed() < std::time::Duration::from_secs(1), "waited {:?} for the slower search", at.elapsed());
        assert_eq!(songs.first().map(|h| h.id.as_str()), Some("s"));
        assert!(videos.is_ok_and(|v| v.is_empty()));
        // A find short of the best waits for the other search, which may have better.
        let (videos, _) = asked_at_once(
            || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                Ok(vec![hit("v", "Pao", "Marina Satti - Topic")])
            },
            || vec![hit("s", "Marina Satti - Pao (Live)", "Marina Satti")],
            &track,
        );
        assert_eq!(videos.unwrap().first().map(|h| h.id.as_str()), Some("v"));
    }

    #[test]
    fn a_match_is_remembered_inside_the_cache_whatever_the_id() {
        assert_eq!(judged_name("Spotify", "4uLU6hMCjMI75M1A2tKUQC"), "spotify-4uLU6hMCjMI75M1A2tKUQC.judged.txt");
        assert_eq!(judged_name("Apple Music", "../../etc/x"), "applemusic-etcx.judged.txt");
    }

    #[test]
    fn a_match_the_judge_refuses_is_not_taken() {
        let hit = |title: &str, artist: &str, seconds| Hit {
            id: title.into(),
            title: title.into(),
            artist: artist.into(),
            seconds,
            ..Default::default()
        };
        let track = hit("Wang Tha Edina Ta Panta", "Night Singer", 170);
        let found = [
            hit("Night Singer - Wang Tha Edina Ta Panta (Sped Up)", "Night Singer", 140),
            hit("Other Song", "Night Singer", 170),
            hit("Wang Tha Edina Ta Panta", "Night Singer", 171),
        ];
        let picks = judged(crate::pick::ranked(&[], &found, &track), &track);
        assert_eq!(picks.iter().map(|p| p.hit.title.as_str()).collect::<Vec<_>>(), ["Wang Tha Edina Ta Panta"]);
        let wrong = [hit("Посвящение奉献 (Vitas Version)", "Vitas", 266)];
        assert!(judged(crate::pick::ranked(&[], &wrong, &track), &track).is_empty());
    }

    #[test]
    fn replies_become_hits() {
        let tracks = serde_json::json!({ "items": [{ "id": "abc", "title": "One", "artist": "A, B",
            "durationSec": 201, "artwork": "https://i.scdn.co/image/ff" }], "next": 50 });
        let p = page(&tracks);
        assert_eq!(p.more.as_deref(), Some("50"));
        assert_eq!((p.hits[0].id.as_str(), p.hits[0].artist.as_str(), p.hits[0].seconds), ("abc", "A, B", 201));
        let lists = serde_json::json!({ "items": [{ "id": "xyz", "name": "Warm up", "count": 12, "artwork": "" }],
            "next": -1 });
        let p = page(&lists);
        assert_eq!(p.more, None);
        assert_eq!((p.hits[0].id.as_str(), p.hits[0].artist.as_str()), ("playlist:xyz", "12 tracks"));
    }

    #[test]
    fn the_match_is_the_hit_of_the_same_length() {
        let hit = |id: &str, title: &str, seconds| Hit {
            id: id.into(),
            title: title.into(),
            artist: String::new(),
            seconds,
            art: String::new(),
            isrc: None,
        };
        let found = [
            hit("other", "Stan, Ivan Greko - Isws (Official Music Video)", 251),
            hit("remix", "Leuko (Remix by Someone)", 201),
            hit("audio", "LEUKO", 201),
            hit("clip", "Ivan Greko - Leuko (Official Music Video)", 215),
        ];
        let id = |h: Option<&Hit>| h.map(|h| h.id.clone());
        let track = |seconds| hit("", "Leuko", seconds);
        assert_eq!(id(closest(&found, &track(200))).as_deref(), Some("audio"), "as long, by its name, no remix");
        assert!(closest(&found, &track(250)).is_none(), "as long, but another song by its name");
        assert!(closest(&found, &track(90)).is_none(), "none runs as long");
        assert!(closest(&found, &track(0)).is_none());
        let greek = [hit("greek", "Λευκό", 201)];
        assert_eq!(id(closest(&greek, &track(200))).as_deref(), Some("greek"), "other letters: its length tells");
        assert!(closest(&found[1..2], &track(201)).is_none());
    }

    #[test]
    fn a_piece_shown_before_a_song_is_out_is_not_the_song() {
        let hit =
            |id: &str, title: &str, seconds| Hit { id: id.into(), title: title.into(), seconds, ..Hit::default() };
        // What YouTube had two days after the song came out: two pieces of it and another's remix.
        let found = [
            hit("a", "Ivan Greko x Light - kako duo (unreleased)", 26),
            hit("b", "KAKO DUO - Ivan Greko X Light (Remix by Capimo)", 126),
            hit("c", "Light X Ivan Greko - Kako Duo (Ακυκλοφόρητο)", 26),
        ];
        for seconds in [126, 0] {
            let track = hit("", "KAKO DUO", seconds);
            assert!(closest(&found, &track).is_none(), "{seconds}");
        }
        // The song itself, once it is there, is taken; so is one named for what it is.
        let whole = [hit("d", "Ivan Greko & Light - KAKO DUO (Official Audio)", 127)];
        assert_eq!(closest(&whole, &hit("", "KAKO DUO", 126)).map(|h| &*h.id), Some("d"));
        let live = [hit("e", "Believe (Live at the Lyceum)", 240), hit("f", "Alive and Delivered", 200)];
        assert_eq!(closest(&live, &hit("", "Believe (Live at the Lyceum)", 240)).map(|h| &*h.id), Some("e"));
        assert!(!another_take(&live[1], "Alive and Delivered"));
    }
}
