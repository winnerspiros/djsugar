//! The hunt for a song's music video: a short ladder of searches that stops at the first sure match, each
//! find judged by the same strict rules, and what was decided kept so no song is hunted twice, across launches.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use sugar_net::Hit;

/// What a hunt asks of the net; each answer comes with the ms it took.
pub(crate) trait Net: Sync {
    /// The videos a search by `words` finds; an error where it was not answered.
    fn search(&self, words: &str) -> (Result<Vec<Hit>, String>, u64);
    /// Whether the video `id` moves, rather than being a still under its sound.
    fn moves(&self, id: &str) -> (Result<bool, String>, u64);
    /// The music video the service itself pairs the song's own upload `own` with, and its artists' channels.
    fn counterpart(&self, own: &str) -> (Result<sugar_net::ytmusic::Counterpart, String>, u64);
    /// The videos on the page of the artist whose channel is `artist`.
    fn uploads(&self, artist: &str) -> (Result<Vec<Hit>, String>, u64);
}

/// Of what one search finds, the likeliest this many are looked at for one that moves.
const LOOKED: usize = 6;
/// Seconds a video may run longer than the song it films: a title card, an intro, closing scenes. A stranger's
/// re-upload of the video keeps them too, but a far longer one is a live take or a mix.
const LONGER: i64 = 120;
const LONGER_STRANGER: i64 = 30;
/// Seconds a video may run shorter than the song: seldom, an edit made for the video by the artist themself.
const SHORTER: i64 = 30;
const SHORTER_STRANGER: i64 = 5;

/// One rung of the ladder: the words searched and what they try.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rung {
    pub words: String,
    pub what: &'static str,
}

/// The first artist a catalogue names: the others pushed into a search make it drift to their songs.
fn main_artist(artist: &str) -> &str {
    // ASCII lower case keeps every byte where it was, so a place found in it is a place in `artist`.
    let low = artist.to_ascii_lowercase();
    let seps = [",", ";", "/", " & ", " x ", " feat. ", " feat ", " ft. ", " ft ", " featuring ", " with ", " vs"];
    let cut = seps.iter().filter_map(|s| low.find(s)).min().unwrap_or(artist.len());
    let main = artist[..cut].trim();
    if main.is_empty() { artist.trim() } else { main }
}

/// The title without what a catalogue or an uploader adds: a featured artist, a remaster, the artist's name
/// before a dash, a second spelling after a bar.
fn core<'a>(title: &'a str, artist: &str) -> &'a str {
    let mut core = title.trim();
    if let Some((before, after)) = core.split_once(" - ") {
        let main = loose(main_artist(artist));
        let credits = [" ft", " feat", " x ", " & "].iter().any(|m| before.to_ascii_lowercase().contains(m));
        if credits || (!main.is_empty() && main.iter().all(|w| loose(before).contains(w))) {
            core = after.trim();
        }
    }
    let low = core.to_ascii_lowercase();
    let marks = ["(", "[", " - ", " | ", " feat. ", " feat ", " ft. ", " ft "];
    let cut = marks.iter().filter_map(|m| low.find(m)).min().unwrap_or(core.len());
    let cut = core[..cut].trim();
    if cut.is_empty() { core } else { cut }
}

/// The searches tried for a song, in order: main artist and title, the same in Latin letters where it is
/// written in another script, and the artist's uploads by the song's name alone.
pub(crate) fn ladder(artist: &str, title: &str) -> Vec<Rung> {
    let (main, core) = (main_artist(artist), core(title, artist));
    let named = format!("{main} {core}").trim().to_owned();
    let mut out = vec![Rung { words: format!("{named} official music video"), what: "main artist and title" }];
    if sugar_net::latin::non_latin(&named) {
        let latin = sugar_net::latin::latin(&named);
        out.push(Rung { words: format!("{latin} official video"), what: "the title in Latin letters" });
    }
    out.push(Rung { words: named, what: "the artist's uploads by the song's name" });
    out.dedup_by(|a, b| a.words == b.words);
    out
}

/// Marks in a title that say it is not the song's video, with what it is instead.
const NOT_IT: [(&[&str], &str); 9] = [
    (&["type beat", "typebeat"], "a type beat"),
    (&["sold", "beat for sale", "free beat", "for sale"], "a beat for sale"),
    (&["instrumental", "karaoke", "minus one", "backing track"], "an instrumental or karaoke"),
    (&["cover", "διασκευή", "tribute"], "a cover"),
    (&["reaction", "reacts", "reacting", "react", "αντίδραση"], "a reaction"),
    (&["lyrics", "lyric", "στίχοι", "letra"], "lyrics only"),
    (&["fan made", "fanmade", "fan video", "amv"], "a fan's video"),
    (&["tutorial", "how to", "remake", "drum kit"], "a lesson or remake"),
    (&["full album", "playlist", "megamix"], "more than the song"),
];

/// Why a title is not the song's video though it names it; None where it may be. Marks the song's own title
/// carries do not count.
pub(crate) fn refused(found: &str, title: &str) -> Option<&'static str> {
    if crate::pick::another_take(found, title) {
        return Some("another take of the song");
    }
    let (theirs, ours) = (crate::pick::words(found), crate::pick::words(title));
    let holds = |all: &[String], mark: &[String]| all.windows(mark.len().max(1)).any(|w| w == mark);
    NOT_IT.iter().find_map(|(marks, what)| {
        marks
            .iter()
            .map(|m| crate::pick::words(m))
            .any(|m| !m.is_empty() && holds(&theirs, &m) && !holds(&ours, &m))
            .then_some(*what)
    })
}

/// A name's words folded past the ways Greek is typed in Latin letters: X for both Xi and Chi, KS for Xi, 8 for
/// Theta. Chi folds to nothing already, so an X is let go too.
fn loose(name: &str) -> Vec<String> {
    let fold = |w: String| w.replace("ks", "x").replace('8', "t").replace('x', "");
    crate::pick::words(name).into_iter().map(fold).filter(|w| !w.is_empty()).collect()
}

/// Whether the words of `part` are all in `all`, but one where they are five or more.
fn held(part: &[String], all: &[String]) -> bool {
    let missing = part.iter().filter(|w| !all.contains(w)).count();
    !part.is_empty() && (missing == 0 || (part.len() >= 5 && missing == 1))
}

/// Whether the uploader is the artist, a label or a topic channel. The artist's channel is their name with at
/// most a word such channels add: "Lex Clips" or "Hawk Rob" is someone else.
fn owner(h: &Hit, track: &Hit) -> bool {
    artists_own(h, track) || label(h)
}

/// Whether the uploader is the artist themself.
fn artists_own(h: &Hit, track: &Hit) -> bool {
    let main = loose(main_artist(&track.artist)).concat();
    let extra: Vec<String> = ["official", "officiel", "youtube", "channel", "tv", "vevo", "music", "topic", "records"]
        .iter()
        .flat_map(|e| loose(e))
        .collect();
    let theirs = |part: &str| {
        let w = loose(part);
        let rest = |r: &str| r.is_empty() || extra.iter().any(|e| e == r);
        main.len() >= 2
            && ((1..=w.len()).any(|k| w[..k].concat() == main && w[k..].iter().all(|x| extra.contains(x)))
                || w.concat().strip_prefix(main.as_str()).is_some_and(rest))
    };
    let names = h.artist.replace(" and ", ",").replace(" & ", ",");
    names.split(',').any(theirs)
}

/// Whether the uploader is a label or a topic channel: their uploads may run on past the song, but they upload
/// many artists' songs, so the artist must be named in the title.
fn label(h: &Hit) -> bool {
    // A label's name runs into its other words ("PanikRecordsTube"); a plain "music" or "official" must stand alone.
    let labels: Vec<String> =
        ["topic", "records", "entertainment", "vevo", "recordings"].iter().flat_map(|l| loose(l)).collect();
    let alone: Vec<String> = ["music", "official", "label"].iter().flat_map(|l| loose(l)).collect();
    let channel = loose(&h.artist);
    channel.iter().any(|c| labels.iter().any(|l| c.contains(l.as_str())) || alone.contains(c))
}

/// What a search found, judged: the likely ones best first, those refused with why, and how many were not
/// about the song at all.
pub(crate) struct Judged<'a> {
    pub likely: Vec<&'a Hit>,
    pub refused: Vec<(&'a Hit, &'static str)>,
}

/// Judges what a search found for the song `track` whose own upload is `own`: likely only when it names the
/// whole title, is by the artist (channel, label or title), runs the song's length (the artist's own may run
/// on with scenes or be an edit) and is no other kind of upload.
pub(crate) fn judge<'a>(hits: &'a [Hit], track: &Hit, own: &str) -> Judged<'a> {
    let (title, main) = (loose(core(&track.title, &track.artist)), loose(main_artist(&track.artist)));
    let mut out = Judged { likely: Vec::new(), refused: Vec::new() };
    let mut ranked = Vec::new();
    let known: Vec<String> = loose(&track.title).into_iter().chain(loose(&track.artist)).collect();
    let filler: Vec<String> =
        ["official", "video", "music", "clip", "videoclip", "mv", "hd", "hq", "4k", "the", "feat"]
            .iter()
            .flat_map(|w| loose(w))
            .collect();
    for h in hits.iter().filter(|h| h.id != own) {
        let words = loose(&h.title);
        let by = artists_own(h, track) || held(&main, &words) || main.is_empty();
        if !by || !held(&title, &words) {
            continue;
        }
        let gap = (track.seconds > 0 && h.seconds > 0).then(|| i64::from(h.seconds) - i64::from(track.seconds));
        // A label uploads many artists' songs, so it counts as the song's own only when the artist is known.
        let theirs = owner(h, track) && (artists_own(h, track) || !main.is_empty());
        let stranger = !theirs;
        let more = words.iter().filter(|w| !known.contains(w) && !filler.contains(w) && w.len() > 1).count();
        let (shorter, longer) = if theirs { (SHORTER, LONGER) } else { (SHORTER_STRANGER, LONGER_STRANGER) };
        let why = refused(&h.title, &track.title).or(match gap {
            _ if (1..60).contains(&h.seconds) => Some("a short"),
            Some(g) if g < -shorter => Some("a cut shorter than the song"),
            Some(g) if g > longer && theirs => Some("far longer than the song"),
            Some(g) if g > longer => Some("a stranger's upload of another length"),
            None if stranger => Some("a stranger's upload whose length cannot be compared"),
            // "#brawlstars kleidia-Snik": a stranger's hashtags mark a fan's or a game's edit, not the video.
            _ if stranger && h.title.contains('#') && !track.title.contains('#') => Some("a stranger's tagged edit"),
            _ if stranger && more > 2 => Some("a stranger's upload naming more than the song"),
            _ => None,
        });
        match why {
            Some(why) => out.refused.push((h, why)),
            None => {
                let says = |marks: &[&str]| marks.iter().any(|m| words.iter().any(|w| w == m));
                let sound = says(&["audio", "visualizer", "visualiser", "static", "release", "releases", "ihos"]);
                let filmed = says(&["video", "clip", "mv", "officiel"]);
                ranked.push(((sound, !theirs, !filmed, gap.map_or(99, i64::unsigned_abs)), h));
            }
        }
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    out.likely = ranked.into_iter().map(|(_, h)| h).collect();
    out
}

/// What one rung of the ladder ended with.
#[derive(Clone, Debug, Default)]
struct Step {
    found: Option<String>,
    untested: Option<String>,
    failed: bool,
    ms: u64,
}

/// Asks one rung, once more where the search was not answered, and judges what it found; logs one line.
fn step(net: &dyn Net, rung: &Rung, track: &Hit, own: &str) -> Step {
    step_by(net, &|| net.search(&rung.words), rung, track, own)
}

type Asked = (Result<Vec<Hit>, String>, u64);

/// As `step`, with what the rung finds asked by `asking`.
fn step_by(net: &dyn Net, asking: &(dyn Fn() -> Asked + Sync), rung: &Rung, track: &Hit, own: &str) -> Step {
    let (mut answer, mut ms) = asking();
    if let Err(e) = &answer {
        crate::log::note(&format!("video search \"{}\": not answered ({e}) in {ms} ms, asked once more", rung.words));
        let (again, more) = asking();
        (answer, ms) = (again, ms + more);
    }
    let hits = match answer {
        Ok(h) => h,
        Err(e) => {
            crate::log::note(&format!(
                "video search \"{}\" ({}): not answered twice ({e}), not taken for none, in {ms} ms",
                rung.words, rung.what
            ));
            return Step { failed: true, ms, ..Step::default() };
        }
    };
    let mut track = track.clone();
    if track.seconds == 0 {
        track.seconds = hits.iter().find(|h| h.id == own).map_or(0, |h| h.seconds);
    }
    let judged = judge(&hits, &track, own);
    let (mut stills, mut out) = (0, Step::default());
    for h in judged.likely.iter().take(LOOKED) {
        let (m, took) = net.moves(&h.id);
        ms += took;
        match m {
            Ok(true) => {
                out.found = Some(h.id.clone());
                break;
            }
            Ok(false) => stills += 1,
            Err(e) => {
                crate::log::note(&format!("video {}: whether it moves is not known: {e}", h.id));
                out.untested = out.untested.or_else(|| Some(h.id.clone()));
            }
        }
    }
    let refused = match judged.refused.first() {
        Some((h, why)) => format!(", first refused \"{}\" by \"{}\" as {why}", h.title, h.artist),
        None => String::new(),
    };
    let (n, looked, refusals) = (hits.len(), judged.likely.len().min(LOOKED), judged.refused.len());
    let took = out.found.as_ref().or(out.untested.as_ref()).and_then(|id| hits.iter().find(|h| &h.id == id));
    crate::log::note(&format!(
        "video search \"{}\" ({}): {}, of {n} found, {looked} looked like it, {refusals} refused, {stills} stills \
         passed over{refused}, in {ms} ms",
        rung.words,
        rung.what,
        match took {
            Some(h) if out.found.is_some() =>
                format!("took {} \"{}\" by \"{}\", {} s", h.id, h.title, h.artist, h.seconds),
            Some(h) => format!("took {} \"{}\" though whether it moves is not known", h.id, h.title),
            None => "none is it".to_owned(),
        }
    ));
    out.ms = ms;
    out
}

/// What a hunt ended with: the video taken, whether that is sure (a none is sure only when every rung was
/// answered), and its ms, the rungs run side by side counted once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub id: Option<String>,
    pub sure: bool,
    pub ms: u64,
    pub asks: usize,
}

/// Hunts the music video of `track`, whose own upload is `own`: the first rung alone, as it mostly finds it;
/// the others side by side, as each costs one ask whichever order they run in.
pub(crate) fn hunt(net: &dyn Net, track: &Hit, own: &str) -> Found {
    if !crate::services::allows(crate::hub::Service::YouTube, crate::services::can::VIDEO) {
        return Found { id: None, sure: false, ms: 0, asks: 0 };
    }
    // One hunt for a song at a time: a second asked while it runs waits for its answer, not the same searches.
    static RUNNING: Mutex<Vec<(String, Option<Found>, usize)>> = Mutex::new(Vec::new());
    static ENDED: std::sync::Condvar = std::sync::Condvar::new();
    let key = format!("{}\u{1}{}\u{1}{own}", track.artist, track.title);
    let lock = || RUNNING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut running = lock();
    let joined = match running.iter_mut().find(|r| r.0 == key) {
        Some(r) => {
            r.2 += 1;
            true
        }
        None => false,
    };
    if joined {
        crate::log::note(&format!("video hunt for \"{} - {}\": joins the one under way", track.artist, track.title));
        loop {
            let Some(at) = running.iter().position(|r| r.0 == key && r.1.is_some()) else {
                running = ENDED.wait(running).unwrap_or_else(std::sync::PoisonError::into_inner);
                continue;
            };
            running[at].2 -= 1;
            let found = running[at].1.clone().unwrap_or(Found { id: None, sure: false, ms: 0, asks: 0 });
            if running[at].2 == 0 {
                running.remove(at);
            }
            return Found { ms: 0, asks: 0, ..found };
        }
    }
    running.push((key.clone(), None, 0));
    drop(running);
    let found = hunt_alone(net, track, own);
    let mut running = lock();
    if let Some(at) = running.iter().position(|r| r.0 == key && r.1.is_none()) {
        if running[at].2 == 0 {
            running.remove(at);
        } else {
            running[at].1 = Some(found.clone());
        }
    }
    ENDED.notify_all();
    found
}

fn hunt_alone(net: &dyn Net, track: &Hit, own: &str) -> Found {
    let rungs = ladder(&track.artist, &track.title);
    let mut found = Found { id: None, sure: false, ms: 0, asks: 0 };
    // A song with no name has nothing to search by: the words alone would bring any video at all. With its own
    // upload, only the service's pairing of that is asked.
    let named = !format!("{} {}", main_artist(&track.artist), core(&track.title, &track.artist)).trim().is_empty();
    if own.is_empty() && !named {
        crate::log::note("no music video is looked for: the song has neither artist nor title");
        return found;
    }
    let mut steps = Vec::new();
    // The artists' channels the service names with its pairing: their pages are browsed beside the searches.
    let channels = Mutex::new(Vec::new());
    if !own.is_empty() {
        // The service's own pairing goes first: the one answer that is about this very song, still judged.
        let paired = Rung { words: format!("the service's pairing of {own}"), what: "the service's own counterpart" };
        let asking = || {
            let (answer, ms) = net.counterpart(own);
            let hits = answer.map(|c| {
                *channels.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = c.artists;
                c.video.into_iter().collect()
            });
            (hits, ms)
        };
        let first = step_by(net, &asking, &paired, track, own);
        (found.ms, found.asks) = (first.ms, 1);
        if let Some(id) = first.found.clone() {
            found.id = Some(id);
            found.sure = true;
            return said(found, track);
        }
        steps.push(first);
        if !named {
            crate::log::note(&format!(
                "video {own}: no search by name after the service's pairing: the song has neither artist nor title"
            ));
            return found;
        }
    }
    let first = step(net, &rungs[0], track, own);
    (found.ms, found.asks) = (found.ms + first.ms, found.asks + 1);
    if let Some(id) = first.found.clone() {
        found.id = Some(id);
        found.sure = true;
        return said(found, track);
    }
    // Not answered twice: the network is not answering, and the rest of the ladder would only stall as well.
    if first.failed {
        steps.push(first);
        return said(found, track);
    }
    steps.push(first);
    let channel = channels.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner).into_iter().next();
    let page = channel.map(|c| Rung { words: c, what: "the artist's page of videos" });
    let rest: Vec<Step> = std::thread::scope(|s| {
        let mut all: Vec<_> = rungs[1..].iter().map(|r| s.spawn(move || step(net, r, track, own))).collect();
        if let Some(page) = &page {
            all.push(s.spawn(move || step_by(net, &|| net.uploads(&page.words), page, track, own)));
        }
        all.into_iter().map(|h| h.join().unwrap_or(Step { failed: true, ..Step::default() })).collect()
    });
    found.asks += rest.len();
    found.ms += rest.iter().map(|s| s.ms).max().unwrap_or(0);
    steps.extend(rest);
    found.id = steps.iter().find_map(|s| s.found.clone()).or_else(|| steps.iter().find_map(|s| s.untested.clone()));
    found.sure = steps.iter().any(|s| s.found.is_some()) || steps.iter().all(|s| !s.failed && s.untested.is_none());
    said(found, track)
}

fn said(found: Found, track: &Hit) -> Found {
    crate::log::note(&format!(
        "video hunt for \"{} - {}\": {} after {} asks, in {} ms",
        track.artist,
        track.title,
        match (&found.id, found.sure) {
            (Some(id), true) => format!("took {id}"),
            (Some(id), false) => format!("took {id}, not sure"),
            (None, true) => "none there".to_owned(),
            (None, false) => "none, some not answered, to be asked again".to_owned(),
        },
        found.asks,
        found.ms
    ));
    found
}

/// Days a song found with no video is left before it is hunted again: videos come out after their songs.
const NONE_DAYS: u64 = 2;

/// The name a song's decision is kept under: its own upload, else its artist and title as they sound.
pub(crate) fn key(track: &Hit, own: &str) -> String {
    if own.is_empty() {
        format!("{}|{}", crate::pick::words(&track.artist).concat(), crate::pick::words(&track.title).concat())
    } else {
        own.to_owned()
    }
}

/// The decisions written in a kept file's `text`, as of `now` in seconds: a none older than a week is dropped.
fn read(text: &str, now: u64) -> HashMap<String, Option<String>> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split('\t');
        let (Some(key), Some(video), Some(at)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let Ok(at) = at.parse::<u64>() else { continue };
        let video = (video != "-").then(|| video.to_owned());
        if video.is_some() || now.saturating_sub(at) < NONE_DAYS * 86_400 {
            out.insert(key.to_owned(), video);
        } else {
            out.remove(key);
        }
    }
    out
}

fn line(key: &str, video: Option<&str>, now: u64) -> String {
    format!("{}\t{}\t{now}\n", key.replace(['\t', '\n'], " "), video.unwrap_or("-"))
}

fn file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("video_found.tsv"))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn kept_all() -> &'static Mutex<HashMap<String, Option<String>>> {
    static KEPT: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    KEPT.get_or_init(|| {
        let text = file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        Mutex::new(read(&text, now()))
    })
}

/// What was decided for a song in this launch or an earlier one: Some(None) where it has no video.
pub(crate) fn kept(key: &str) -> Option<Option<String>> {
    kept_all().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(key).cloned()
}

/// Keeps a sure decision for a song, for this launch and the next.
pub(crate) fn keep(key: &str, video: Option<&str>) {
    kept_all().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key.to_owned(), video.map(Into::into));
    if let Some(f) = file() {
        use std::io::Write;
        let wrote = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&f)
            .and_then(|mut o| o.write_all(line(key, video, now()).as_bytes()));
        if let Err(e) = wrote {
            crate::log::note(&format!("video found for {key} not kept for the next launch: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: &str, title: &str, artist: &str, seconds: u32) -> Hit {
        Hit { id: id.into(), title: title.into(), artist: artist.into(), seconds, art: String::new(), isrc: None }
    }

    /// A made-up net with answers per search words, slow by the ms given per ask; still ids do not move.
    struct Slow {
        answers: Vec<(String, Result<Vec<Hit>, String>)>,
        stills: Vec<&'static str>,
        paired: Option<Hit>,
        ms: u64,
        asked: Mutex<Vec<String>>,
    }

    impl Net for Slow {
        fn search(&self, words: &str) -> (Result<Vec<Hit>, String>, u64) {
            self.asked.lock().unwrap().push(words.to_owned());
            let a = self.answers.iter().find(|(w, _)| w == words).map_or(Ok(Vec::new()), |(_, a)| a.clone());
            (a, self.ms)
        }
        fn moves(&self, id: &str) -> (Result<bool, String>, u64) {
            (Ok(!self.stills.contains(&id)), self.ms / 4)
        }
        fn counterpart(&self, _: &str) -> (Result<sugar_net::ytmusic::Counterpart, String>, u64) {
            let video = self.paired.clone();
            (Ok(sugar_net::ytmusic::Counterpart { video, artists: vec!["UCartist".into()] }), self.ms)
        }
        fn uploads(&self, artist: &str) -> (Result<Vec<Hit>, String>, u64) {
            self.search(artist)
        }
    }

    fn slow(answers: Vec<(String, Result<Vec<Hit>, String>)>) -> Slow {
        Slow { answers, stills: vec!["own"], paired: None, ms: 800, asked: Mutex::default() }
    }

    #[test]
    fn the_ladder_names_the_main_artist_and_tries_the_other_spelling() {
        let rungs = ladder("Άρτεμις, Νίκος & Φίλη", "Νύχτα Μου (feat. Φίλη)");
        let words: Vec<&str> = rungs.iter().map(|r| r.words.as_str()).collect();
        assert_eq!(
            words,
            ["Άρτεμις Νύχτα Μου official music video", "Artemis Nyhta Mou official video", "Άρτεμις Νύχτα Μου"]
        );
        let rungs = ladder("Земфира", "Хочешь?");
        assert_eq!(rungs[1].words, "Zemfira Khochesh? official video", "Cyrillic is asked in Latin letters too");
        let track = hit("t", "Хочешь?", "Земфира", 200);
        let hits = [hit("v", "Zemfira - Khochesh? (Official Video)", "Zemfira", 201)];
        assert_eq!(judge(&hits, &track, "").likely.len(), 1, "the Latin upload is the song's video");
        let latin = ladder("Kosmas X Mira feat. Lola", "Pames");
        assert_eq!(latin.len(), 2, "no other spelling of a Latin title");
        assert_eq!(latin[0].words, "Kosmas Pames official music video");
    }

    #[test]
    fn a_label_with_a_title_word_is_not_the_video_of_a_song_with_no_artist() {
        let track = hit("", "greek", "", 0);
        let hits = [hit("other", "Only in Greece | Official Greek Summer Music Video 2026", "Kozaris Music", 228)];
        let judged = judge(&hits, &track, "");
        assert!(judged.likely.is_empty(), "a song with no artist took a label's other video");
    }

    #[test]
    fn a_type_beat_a_cover_or_a_reaction_is_never_the_song() {
        let track = hit("", "PLAKA", "ZEN & MORO", 170);
        let hits = [
            hit("beat", "[SOLD] ZEN x MORO type beat \"PLAKA\" | prod. someone", "QK BEATS", 170),
            hit("cover", "ZEN & MORO - PLAKA (cover by Lia)", "Lia Sings", 171),
            hit("react", "REACTING to ZEN & MORO - PLAKA", "Reacts GR", 600),
            hit("words", "ZEN & MORO - PLAKA (Lyrics)", "greek lyrics", 170),
            hit("fan", "ZEN & MORO - PLAKA", "someone99", 240),
            hit("real", "ZEN & MORO - PLAKA (Official Music Video)", "ZEN", 182),
        ];
        let judged = judge(&hits, &track, "");
        assert_eq!(judged.likely.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["real"]);
        let why: HashMap<&str, &str> = judged.refused.iter().map(|(h, w)| (h.id.as_str(), *w)).collect();
        assert_eq!(why.get("beat"), Some(&"a type beat"));
        assert_eq!(why.get("words"), Some(&"lyrics only"));
        assert!(why.contains_key("cover") && why.contains_key("fan"), "{why:?}");
        let tagged = [hit("tag", "#brawlstars ZEN & MORO - PLAKA", "someone99", 170)];
        assert_eq!(judge(&tagged, &track, "").refused.first().map(|r| r.1), Some("a stranger's tagged edit"));
        let same = [hit("up", "ZEN & MORO - PLAKA", "fan upload", 172)];
        assert_eq!(judge(&same, &track, "").likely.len(), 1, "a stranger's upload of the whole name and length is it");
    }

    #[test]
    fn a_songs_music_video_is_found_among_what_a_search_gives() {
        let ids = |hits: &[Hit], track: &Hit, own: &str| -> Vec<String> {
            judge(hits, track, own).likely.iter().map(|h| h.id.clone()).collect()
        };
        // What YouTube gave for each song of a phone's log, the song's own still among them.
        let bye = [
            hit("x1EhQx_0q2o", "ΕΠΙΘΕ x KINGS - BYE BYE | Official Music Video", "KingsBandTv", 216),
            hit("OgJBAd1sLdc", "ΕΠΙΘΕ - BYE BYE", "EPITHE", 254),
            hit("WXdwX0Myqho", "BYE BYE  ΕΠΙΘΕ ΣΤΙΧΟΙ", "MARILENA ST", 255),
            hit("bP1NOagwQZA", "EPITHE - FOTIA (Official Lyric Video)", "EPITHE", 196),
            hit("5Ky6cgVovcE", "Bye Bye", "EPITHE", 253),
        ];
        let track = hit("757639082", "Bye Bye", "EPITHE", 253);
        assert_eq!(ids(&bye, &track, "5Ky6cgVovcE")[0], "OgJBAd1sLdc");
        assert!(!ids(&bye, &track, "5Ky6cgVovcE").iter().any(|id| id == "5Ky6cgVovcE" || id == "bP1NOagwQZA"));
        // Its length not known yet, the artist's own upload still goes first.
        assert_eq!(ids(&bye, &hit("", "Bye Bye", "EPITHE", 0), "5Ky6cgVovcE")[0], "OgJBAd1sLdc");
        let odos = [
            hit("f-A9VF6i7po", "Νικηφόρος Βυθούλκας – Οδός Γυναίκας | Official Music Video (4K)", "Heaven Music", 203),
            hit(
                "70Hw8c3rwAk",
                "Νικηφόρος Βυθούλκας – Σ’ Αγαπάω Όπως Είσαι | Official Music Video (4K)",
                "Heaven Music",
                210,
            ),
            hit("WmJ-uK69JYI", "Νικηφόρος - Οδός γυναίκας (teaser) / Δ.Ρ.Τ. 91,5 - Πρώτη μετάδοση", "drt915 music", 22),
            hit("slX1eQ9wBTs", "Νικηφόρος - Οδός γυναίκας", "GreekMusic", 104),
        ];
        let track = hit("2843766612", "Odos Ginekas", "Nikiforos", 196);
        assert_eq!(ids(&odos, &track, "B1vgMYuPk40"), ["f-A9VF6i7po"], "a cut half as long is not it");
        let colombiana = [
            hit("oR4-z3Cy6rg", "Sin Boy x Skull - COLOMBIANA (Music Video)", "APop", 159),
            hit("-8tMavHGGws", "Sin boy -Colombiana- (Official Music Video)", "Akikloforhta GR", 157),
            hit("u9sTHE3QKyw", "Rina & Sin boy - Gigi", "ZzapnChriss Onrecords", 217),
            hit("W50Zf03JTxk", "Sin Boy, Skull - Colombiana (Official Music Video)", "Sin Βoy", 139),
        ];
        let track = hit("1114835782", "Colombiana", "Sin Boy", 158);
        let found = ids(&colombiana, &track, "H86nrr3V6wU");
        // The artist's own upload, cut 19 s shorter, comes from a channel that spells the name in Greek letters.
        assert_eq!(found, ["oR4-z3Cy6rg", "-8tMavHGGws"]);
        assert!(!found.iter().any(|id| id == "u9sTHE3QKyw"));
        assert!(ids(&[hit("far", "Sin Boy - Colombiana", "Sin Boy", 400)], &track, "").is_empty(), "far too long");
    }

    #[test]
    fn a_filmed_official_video_goes_before_an_upload_of_the_sound() {
        let ids = |hits: &[Hit], track: &Hit, own: &str| -> Vec<String> {
            judge(hits, track, own).likely.iter().map(|h| h.id.clone()).collect()
        };
        // What a search from here gave for songs of the phone's log.
        let eglima = [
            hit("kQW8ZEsee1s", "Eglima Kardias", "Νίκος Οικονομόπουλος Official YouTube Channel", 222),
            hit(
                "Hz4PbmOEkqI",
                "Νίκος Οικονομόπουλος - Έγκλημα Καρδιάς / Official Music Releases",
                "GREEK MUSIC SOUND",
                222,
            ),
            hit("Nju_3gmg_0o", "Νίκος Οικονομόπουλος/Έγκλημα Καρδιάς (official audio video) 4k", "yogurt music", 222),
            hit("LkR1hsb0ZNw", "Nikos Oikonomopoulos - Egklima Kardias", "NikOikonomopoulos", 225),
            hit(
                "nmxfPgH55u8",
                "Nikos Oikonomopoulos - Egklima Kardias  - 1-10-2010 - Monte Caputo",
                "Antonis Antoniou",
                68,
            ),
        ];
        let track = hit("", "Eglima Kardias", "Nikos Oikonomopoulos", 222);
        let found = ids(&eglima, &track, "kQW8ZEsee1s");
        assert_eq!(found[0], "LkR1hsb0ZNw", "{found:?}");
        let at = |id: &str| found.iter().position(|f| f == id);
        assert!(at("Nju_3gmg_0o") > at("LkR1hsb0ZNw") && at("Hz4PbmOEkqI") > at("LkR1hsb0ZNw"), "{found:?}");
        let nine = [
            hit("1NYPY4TibL8", "LILA, RACK - 9ARI (Official Music Video)", "Barcode Entertainment and 3 more", 207),
            hit(
                "ig4Av1bREHM",
                "RACK, LILA - THALASSA AKRIVI (Official Audio)",
                "Barcode Entertainment and 2 more",
                170,
            ),
            hit("WPljRCQBhpY", "Lila, Rack - 9ARI (Remix by Christaf & Chilli) | HITBOX STUDIO Gr", "Christaf", 145),
            hit("YVq35q3Ni-I", "Lila & Rack - 9ari (Vlassis Kounadis Remix)", "athenastudios", 193),
        ];
        let track = hit("", "9ARI (feat. Beyond)", "LILA, RACK & Sin Laurent", 206);
        assert_eq!(ids(&nine, &track, "PouQPUfSBf4"), ["1NYPY4TibL8"]);
        // A song with no filmed video but live ones and the artist's own uploads of the sound.
        let afou = [
            hit("CSTzZuuSW2g", "Afou Horisame", "Νίκος Οικονομόπουλος Official YouTube Channel", 176),
            hit("O3KBsHTtssk", "Afou Horisame", "Νίκος Οικονομόπουλος Official YouTube Channel", 176),
            hit("hmjDxHYMtic", "Nikos Oikonomopoulos Live Fever 25122012   Αφου Χωρίσαμε", "GoOut.gr", 87),
            hit(
                "AVWdBAREVdM",
                "Αφού χωρισαμε | Νικος Οικονομόπουλος live(4K) Κατρακειο 17/9/2024",
                "Kostas Rallis",
                112,
            ),
        ];
        let track = hit("", "Afou Horisame", "Nikos Oikonomopoulos", 176);
        assert_eq!(ids(&afou, &track, "CSTzZuuSW2g"), ["O3KBsHTtssk"], "the frames tell whether it moves");
        let others = [
            hit("nEFgf3dPbME", "Isihia", "Νίκος Οικονομόπουλος Official YouTube Channel", 169),
            hit("dEAL4LveDyQ", "Nikos Oikonomopoulos - Afou Xwrisame & Apsixologiti (Fever 25.12.2015)", "KingZ", 169),
        ];
        assert!(ids(&others, &track, "CSTzZuuSW2g").is_empty(), "another song of the artist, or a medley, is not it");
        let greek = [hit("g", "Νίκος Οικονομόπουλος - Αφού Χωρίσαμε (Official Video Clip)", "Heaven Music", 178)];
        assert_eq!(ids(&greek, &track, "CSTzZuuSW2g"), ["g"], "a title in Greek letters is read");
    }

    #[test]
    fn greeklish_matches_and_the_artists_other_song_does_not() {
        let track = hit("", "XORIS SIMFONIA", "Ethos & Lima", 200);
        let hits = [
            hit("other", "ΕΘΟΣ - ΚΑΘΡΕΦΤΗΣ (Official Music Video)", "Ethos Official", 200),
            hit("it", "ΕΘΟΣ - ΧΩΡΙΣ ΣΥΜΦΩΝΙΑ (Official Music Video)", "Ethos Official", 205),
        ];
        assert_eq!(judge(&hits, &track, "").likely.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["it"]);
        let track = hit("", "Ksexnas", "Mira", 180);
        let hits = [hit("v", "Μίρα - Ξεχνάς | Official Video", "Mira", 184)];
        assert_eq!(judge(&hits, &track, "").likely.len(), 1);
        let track = hit("", "0-100 nero- Kipos", "Some Music Lab", 280);
        let hits = [hit("w", "0-100 νερό, Mike - Δάσος (Official Music Video)", "Some Music Lab", 300)];
        assert!(judge(&hits, &track, "").likely.is_empty(), "the label's other song by part of the name");
    }

    #[test]
    fn a_greek_title_matches_its_latin_spelling() {
        let track = hit("", "Ores", "Saske", 190);
        let hits = [hit("v", "Σάσκε - Ώρες (Official Music Video)", "Saske Official", 196)];
        assert_eq!(judge(&hits, &track, "").likely.len(), 1);
    }

    #[test]
    fn the_first_rung_that_finds_it_ends_the_hunt() {
        let words = "Kosmas Pames official music video".to_owned();
        let net = slow(vec![(words, Ok(vec![hit("vid", "Kosmas - Pames (Official Video)", "Kosmas", 200)]))]);
        let found = hunt(&net, &hit("", "Pames", "Kosmas feat. Lola", 198), "own");
        assert_eq!((found.id.as_deref(), found.sure, found.asks), (Some("vid"), true, 2));
        assert_eq!(found.ms, 800 + 800 + 200, "the service's pairing, one search and one look at its frames");
        assert_eq!(net.asked.lock().unwrap().len(), 1);
    }

    #[test]
    fn the_services_own_pairing_goes_first_and_is_still_judged() {
        let mut net = slow(Vec::new());
        net.paired = Some(hit("mv", "Pames", "Kosmas", 203));
        let found = hunt(&net, &hit("", "Pames", "Kosmas", 198), "own");
        assert_eq!((found.id.as_deref(), found.asks, found.ms), (Some("mv"), 1, 800 + 200));
        assert!(net.asked.lock().unwrap().is_empty(), "no search once the service names it");
        net.paired = Some(hit("mv", "Pames (Lyric Video)", "Kosmas", 203));
        assert_eq!(hunt(&net, &hit("", "Pames", "Kosmas", 198), "own").id, None);
    }

    #[test]
    fn the_rest_of_the_ladder_runs_side_by_side_and_a_failed_search_is_not_none() {
        let net = slow(vec![(
            "Maria Fos official video".to_owned(),
            Ok(vec![hit("v2", "Maria - Fos (Official Video)", "Maria", 201)]),
        )]);
        let found = hunt(&net, &hit("", "Φως", "Μαρία", 200), "");
        assert_eq!(found.id.as_deref(), Some("v2"));
        assert!(found.sure);
        // The first rung, then the other two side by side count once, the slower of them.
        assert_eq!(found.ms, 800 + (800 + 200));
        assert_eq!(net.asked.lock().unwrap().len(), 3);
        // A first rung not answered twice ends the hunt: the rest would stall on the same network.
        let dead = slow(vec![("Μαρία Φως official music video".to_owned(), Err("timed out".into()))]);
        let found = hunt(&dead, &hit("", "Φως", "Μαρία", 200), "");
        assert_eq!((found.id, found.sure, dead.asked.lock().unwrap().len()), (None, false, 2));
        let none = slow(vec![("Lia Sun official music video".to_owned(), Err("timed out".into()))]);
        let found = hunt(&none, &hit("", "Sun", "Lia", 200), "");
        assert_eq!((found.id, found.sure), (None, false), "a search not answered never says there is none");
        let empty = slow(Vec::new());
        assert!(hunt(&empty, &hit("", "Sun", "Lia", 200), "").sure);
        let nameless = slow(Vec::new());
        let found = hunt(&nameless, &hit("", "", "", 200), "");
        assert_eq!((found.id, found.sure, nameless.asked.lock().unwrap().len()), (None, false, 0), "nothing asked");
        // With its own upload, a song with no name is not searched for by blank words either.
        let own = slow(Vec::new());
        let _ = hunt(&own, &hit("", "", "", 200), "own");
        let asked = own.asked.lock().unwrap();
        assert!(!asked.iter().any(|q| q.contains("official") || q.trim().is_empty()), "blank searches: {asked:?}");
    }

    #[test]
    fn decisions_are_kept_across_launches_and_a_none_only_two_days() {
        let day = 86_400;
        let text = [line("aaa", Some("v1"), 0), line("bbb", None, 10 * day), line("ccc", None, 0)].concat();
        let read = read(&text, 10 * day + 5);
        assert_eq!(read.get("aaa"), Some(&Some("v1".to_owned())));
        assert_eq!(read.get("bbb"), Some(&None));
        assert_eq!(read.get("ccc"), None, "a none of ten days ago is hunted again");
        assert_eq!(key(&hit("", "Ώρες", "Σάσκε", 0), ""), key(&hit("", "Ores", "Saske", 0), ""));
    }

    #[test]
    fn the_artists_page_of_videos_is_browsed_beside_the_searches() {
        let page = vec![hit("lil", "Pames", "Kosmas", 190), hit("mv", "Mira", "Kosmas", 201)];
        let net = slow(vec![("UCartist".to_owned(), Ok(page))]);
        let found = hunt(&net, &hit("", "Mira", "Kosmas", 198), "own");
        assert_eq!((found.id.as_deref(), found.sure, found.asks), (Some("mv"), true, 4));
        assert_eq!(found.ms, 800 + 800 + (800 + 200), "pairing, first search, then the page beside the last search");
    }

    #[test]
    fn a_video_may_run_on_past_the_song_but_seldom_short_of_it() {
        let track = hit("", "Napirebs", "Azo", 209);
        let ids = |hits: &[Hit]| judge(hits, &track, "").likely.iter().map(|h| h.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&[hit("a", "Azo - Napirebs", "WHY Z MUSIC", 214)]), ["a"], "a label's upload 5 s longer");
        assert_eq!(ids(&[hit("b", "Azo - Napirebs (Official Video)", "Azo", 209 + 75)]), ["b"], "an intro and outro");
        assert_eq!(ids(&[hit("c", "Azo - Napirebs", "napirebs fan 7", 209 + 25)]), ["c"], "a re-upload keeps the card");
        assert!(ids(&[hit("d", "Azo - Napirebs", "napirebs fan 7", 209 - 12)]).is_empty(), "a stranger's cut");
        assert!(ids(&[hit("e", "Azo - Napirebs (Official Video)", "Azo", 209 - 40)]).is_empty(), "far shorter");
        assert!(ids(&[hit("f", "Azo - Napirebs", "Azo", 209 + 200)]).is_empty(), "a live take");
    }

    #[test]
    fn a_channel_named_like_the_artist_is_not_theirs_and_the_name_before_a_dash_is_not_the_title() {
        let track = hit("", "GANGSTER", "LEX & Dof Twogee", 200);
        let clips = hit("x", "RZA: American Gangster - a podcast clip", "Lex Clips", 371);
        assert!(!owner(&clips, &track) && judge(&[clips], &track, "").likely.is_empty());
        assert!(owner(&hit("y", "", "Saske Official", 0), &hit("", "", "Saske", 0)));
        assert!(owner(&hit("y", "", "OffBeat Records and Saske", 0), &hit("", "", "Saske", 0)));
        assert_eq!(core("12os Pithikos - EFTHINI feat Taf Lathos | the same in Greek", "12os Pithikos"), "EFTHINI");
        assert_eq!(core("Napirebs (Remastered)", "Azo"), "Napirebs");
        assert_eq!(core("Azazel ft. Shelley - Chemtan", "Azo"), "Chemtan");
        let deja = hit("", "Deja Vu", "Hawk & Sapranov", 170);
        let other = hit("o", "LILA, RACK - DEJA VU (Official Music Video)", "Barcode Entertainment and 2 more", 163);
        assert!(judge(&[other], &deja, "").likely.is_empty(), "a label's upload of another artist's song");
        assert!(
            owner(&hit("y", "", "Ortiz & LEX", 0), &track)
                && owner(&hit("y", "", "StaventoTv", 0), &hit("", "", "Stavento", 0))
        );
        assert_eq!(core("0-100 seirene- Bonsai", "Pineline Music Lab"), "0-100 seirene- Bonsai");
    }

    /// The real net, for a hunt run by hand from a machine YouTube answers.
    struct Live(sugar_net::youtube::YouTube, Mutex<HashMap<String, Hit>>);

    impl Live {
        fn seen(&self, hits: &Result<Vec<Hit>, String>) {
            let mut seen = self.1.lock().unwrap();
            hits.iter().flatten().for_each(|h| drop(seen.insert(h.id.clone(), h.clone())));
        }
    }

    impl Net for Live {
        fn search(&self, words: &str) -> (Result<Vec<Hit>, String>, u64) {
            let at = std::time::Instant::now();
            let hits = self.0.search(words, None).map(|p| p.hits).map_err(|e| e.to_string());
            self.seen(&hits);
            (hits, at.elapsed().as_millis() as u64)
        }
        fn moves(&self, id: &str) -> (Result<bool, String>, u64) {
            let at = std::time::Instant::now();
            let files = sugar_net::youtube::frames(id).map_err(|e| e.to_string());
            let greys = files.map(|f| f.iter().map(|f| crate::pick::grey(f)).collect::<Option<Vec<_>>>());
            let change = greys.ok().flatten().and_then(|g| crate::pick::change(&g)).ok_or("frames not read".to_owned());
            (change.map(|c| c >= crate::pick::STILL), at.elapsed().as_millis() as u64)
        }
        fn counterpart(&self, own: &str) -> (Result<sugar_net::ytmusic::Counterpart, String>, u64) {
            let at = std::time::Instant::now();
            let paired = sugar_net::ytmusic::counterpart(own).map_err(|e| e.to_string());
            self.seen(&paired.as_ref().map(|c| c.video.iter().cloned().collect()).map_err(Clone::clone));
            (paired, at.elapsed().as_millis() as u64)
        }
        fn uploads(&self, artist: &str) -> (Result<Vec<Hit>, String>, u64) {
            let at = std::time::Instant::now();
            let hits = sugar_net::ytmusic::videos_of(artist).map_err(|e| e.to_string());
            self.seen(&hits);
            (hits, at.elapsed().as_millis() as u64)
        }
    }

    /// Hunts the songs whose own uploads are named, comma apart, in HUNT_SONGS, and prints what each ended with.
    #[test]
    #[ignore = "asks YouTube"]
    fn live_hunt() {
        let net = Live(sugar_net::youtube::YouTube::new("US", ""), Mutex::default());
        for own in std::env::var("HUNT_SONGS").unwrap_or_default().split(',').filter(|s| !s.is_empty()) {
            let song = sugar_net::ytmusic::song_of(own).unwrap_or_default();
            let track = hit("", &song.title, &song.artist, 0);
            let found = hunt(&net, &track, own);
            let took = found.id.as_ref().and_then(|id| net.1.lock().unwrap().get(id).cloned()).unwrap_or_default();
            let (artist, title, ms, sure) = (&song.artist, &song.title, found.ms, found.sure);
            let (id, name, by, s) = (&took.id, &took.title, &took.artist, took.seconds);
            let len = net.1.lock().unwrap().get(own).map_or(0, |h| h.seconds);
            println!(
                "HUNT {own} {len} s \"{artist} - {title}\": {id} \"{name}\" by \"{by}\" {s} s, sure {sure}, {ms} ms"
            );
        }
    }
}
