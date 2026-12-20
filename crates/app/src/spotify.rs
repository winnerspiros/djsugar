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
        },
        None => Hit {
            id: text(&v["id"]),
            title: text(&v["title"]),
            artist: text(&v["artist"]),
            seconds: v["durationSec"].as_u64().unwrap_or(0) as u32,
            art: text(&v["artwork"]),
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

/// Where the account signed in is kept; None while none is.
pub fn account() -> Option<&'static Path> {
    ACCOUNT.get().filter(|d| djsugar_spotify::logged_in(d)).map(PathBuf::as_path)
}

/// Spotify's lyrics for a track of any origin: the track is looked up by name and must run as long, to the
/// few seconds. None without an account, a match or lyrics.
pub fn words(artist: &str, title: &str, seconds: f64) -> Option<String> {
    let dir = ACCOUNT.get().filter(|d| djsugar_spotify::logged_in(d))?;
    let found = list(dir, &search(&format!("{artist} {title}")), None).ok()?;
    let long = seconds.round() as u32;
    let same = found.hits.iter().find(|h| !h.id.starts_with(LIST) && long > 0 && h.seconds.abs_diff(long) <= 3)?;
    djsugar_spotify::lyrics(dir, &same.id).ok().flatten()
}

/// What Spotify knows of a song by name: its artist's genres, its tempo and key. None without an account or
/// a match.
pub fn about(artist: &str, title: &str) -> Option<djsugar_spotify::About> {
    let dir = ACCOUNT.get().filter(|d| djsugar_spotify::logged_in(d))?;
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
    let sound = matched(youtube, hit, cache, "spotify", &|_| Vec::new(), progress)?;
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

/// The sound of a track a catalogue names: its match on YouTube, looked for once and remembered under `service`.
pub fn matched(
    youtube: &YouTube,
    hit: &Hit,
    cache: &Path,
    service: &str,
    other: &(dyn Fn(&str) -> Vec<Hit> + Sync),
    progress: sugar_net::Progress<'_>,
) -> Result<PathBuf> {
    // Matches remembered before the one judge are under another name, and are left behind.
    let known = cache.join(judged_name(service, &hit.id));
    let video = match std::fs::read_to_string(&known) {
        Ok(video) => video,
        Err(_) => {
            let began = std::time::Instant::now();
            // A catalogue may spell a name as YouTube does not: nothing found that runs as long, YouTube Music
            // is asked, then the title alone; only then is a video of another length taken, by its name.
            let both = format!("{} {}", hit.artist, hit.title);
            let mut failed = Error::Refused("Nothing found".into());
            let mut ask = |words: &str| match youtube.search(words, None) {
                Ok(found) => found.hits,
                Err(e) => {
                    failed = e;
                    Vec::new()
                }
            };
            // Both are asked at once: the match takes as long as the slower of them, not as both.
            let (first, songs) = std::thread::scope(|scope| {
                let songs = scope.spawn(|| other(&both));
                (ask(&both), songs.join().unwrap_or_default())
            });
            let alone;
            let mut picks = judged(crate::pick::ranked(&songs, &first, hit), hit);
            if picks.is_empty() {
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
            let _ = std::fs::create_dir_all(cache);
            let _ = std::fs::write(&known, &best);
            best
        }
    };
    youtube.fetch(&video, cache, progress)
}

/// The ranked finds the one judge takes, every other source's finds being judged so too.
fn judged<'a>(picks: Vec<crate::pick::Pick<'a>>, track: &Hit) -> Vec<crate::pick::Pick<'a>> {
    picks.into_iter().filter(|p| crate::pick::judge(p.hit, track).is_ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
