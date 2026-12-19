//! Which of the videos a search finds is a catalogue's track: each is scored by artist, title and length.

use sugar_net::Hit;

/// The least score a find needs to be taken for the track.
pub(crate) const ENOUGH: i32 = 60;
/// Seconds a find may run longer or shorter than the track and still be it.
const SLACK: u32 = 10;

/// A letter as Latin letters: accents dropped, Greek spelled out.
fn latin(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'α' | 'ά' => "a",
        'ç' | 'ć' | 'č' => "c",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ε' | 'έ' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'ι' | 'ί' | 'ϊ' | 'ΐ' | 'η' | 'ή' => "i",
        'ñ' | 'ń' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ο' | 'ό' | 'ω' | 'ώ' => "o",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' => "u",
        'ý' | 'ÿ' | 'υ' | 'ύ' | 'ϋ' | 'ΰ' => "y",
        'š' | 'ś' | 'σ' | 'ς' => "s",
        'ž' | 'ź' | 'ż' | 'ζ' => "z",
        'ß' => "ss",
        'β' => "v",
        'γ' => "g",
        'δ' => "d",
        'θ' => "th",
        'κ' => "k",
        'λ' => "l",
        'μ' => "m",
        'ν' => "n",
        'ξ' => "x",
        'π' => "p",
        'ρ' => "r",
        'τ' => "t",
        'φ' => "f",
        // Written "h" in the Latin names catalogues give (Horisame, Ohi), as "ch" is below.
        'χ' => "h",
        'ψ' => "ps",
        _ => return None,
    })
}

/// A word as it sounds, so that one spelled in Greek or in either Latin way reads the same.
fn sound(word: &str) -> String {
    let mut w = word.to_owned();
    // Greek letter pairs said as one sound are spelled either way in Latin names: Despoina and Despina.
    let pairs = [("oi", "i"), ("ei", "i"), ("ai", "e"), ("ch", "h")];
    for (from, to) in pairs.into_iter().chain([
        ("ph", "f"),
        ("oy", "u"),
        ("ou", "u"),
        ("mp", "b"),
        ("nt", "d"),
        ("gk", "g"),
        ("ck", "k"),
        ("c", "k"),
    ]) {
        w = w.replace(from, to);
    }
    let w: String = w
        .chars()
        .filter(|&c| c != 'h')
        .map(|c| {
            if c == 'y' {
                'i'
            } else if c == 'w' {
                'o'
            } else {
                c
            }
        })
        .collect();
    let mut out = String::with_capacity(w.len());
    for c in w.chars() {
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

/// A name's words as they sound, in small Latin letters where it can be written so.
pub(crate) fn words(name: &str) -> Vec<String> {
    let mut flat = String::with_capacity(name.len());
    for c in name.chars().flat_map(char::to_lowercase) {
        match latin(c) {
            Some(s) => flat.push_str(s),
            None if c.is_alphanumeric() => flat.push(c),
            None => flat.push(' '),
        }
    }
    flat.split_whitespace().map(sound).collect()
}

fn joined(name: &str) -> String {
    words(name).concat()
}

/// Whether letters other than Latin ones are left in a name once Greek is spelled out.
fn unread(name: &str) -> bool {
    words(name).iter().any(|w| w.chars().any(|c| c.is_alphabetic() && !c.is_ascii()))
}

/// The artists a catalogue names for a track, the one it is by first.
fn artists(artist: &str) -> Vec<String> {
    let mut all = artist.to_lowercase();
    for sep in [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " x ", " & ", " and ", " with ", " vs. ", " vs "] {
        all = all.replace(sep, ",");
    }
    all.split([',', ';', '/', '+']).map(joined).filter(|a| a.len() >= 2).collect()
}

/// The title without what a catalogue adds in brackets or after a dash: a featured artist, a remaster.
pub(crate) fn core(title: &str) -> &str {
    let cut = title.find(['(', '[']).unwrap_or(title.len());
    let cut = title.find(" - ").map_or(cut, |d| d.min(cut));
    let core = title[..cut].trim();
    if core.is_empty() { title } else { core }
}

/// Words that say a find is another take of a song, never the song, unless its title says the same.
const TAKES: [&str; 26] = [
    "remix",
    "live",
    "cover",
    "karaoke",
    "instrumental",
    "sped",
    "spedup",
    "slowed",
    "nightcore",
    "8d",
    "mashup",
    "reverb",
    "bassboosted",
    "acoustic",
    "unplugged",
    "rehearsal",
    "unreleased",
    "snippet",
    "preview",
    "teaser",
    "trailer",
    "leak",
    "leaked",
    "shorts",
    "ζωντανά",
    "ακυκλοφόρητο",
];
const MORE_TAKES: [&str; 4] = ["απόσπασμα", "προσεχώς", "ζωντανή", "διασκευή"];
/// Words a video's title carries that say nothing of which song it is.
const FILLER: [&str; 22] = [
    "official",
    "video",
    "audio",
    "music",
    "musik",
    "clip",
    "videoclip",
    "mv",
    "hd",
    "hq",
    "4k",
    "lyrics",
    "lyric",
    "visualizer",
    "remastered",
    "remaster",
    "feat",
    "ft",
    "x",
    "topic",
    "the",
    "στιχοι",
];

/// Whether a find calls itself another take of the song than the track is.
pub(crate) fn another_take(found: &str, title: &str) -> bool {
    let (theirs, ours) = (words(found), words(title));
    TAKES.iter().chain(&MORE_TAKES).map(|m| words(m).concat()).any(|m| theirs.contains(&m) && !ours.contains(&m))
}

/// How sure it is that an artist made a find: the channel is theirs, or only the title names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Channel,
    Title,
    Nobody,
}

fn by(h: &Hit, track: &Hit) -> By {
    let names = artists(&track.artist);
    let channel = joined(&h.artist.to_lowercase().replace("- topic", "").replace("vevo", "").replace("official", ""));
    let ours = |a: &String| channel.contains(a.as_str()) || (channel.len() >= 4 && a.contains(&channel));
    if names.iter().any(ours) {
        return By::Channel;
    }
    let title = joined(&h.title);
    if names.iter().any(|a| title.contains(a.as_str())) { By::Title } else { By::Nobody }
}

/// Whether a find is by the track's artist, by its channel or its title; any is, when the track names none.
pub(crate) fn made(h: &Hit, track: &Hit) -> bool {
    track.artist.trim().is_empty() || by(h, track) != By::Nobody
}

/// How much of the track's title a find's title holds, from 0 to 1; None where the two cannot be compared.
fn named(h: &Hit, track: &Hit) -> Option<f32> {
    let ours = words(core(&track.title));
    if ours.is_empty() || unread(&h.title) != unread(&track.title) {
        return None;
    }
    let theirs = words(&h.title);
    let held = ours.iter().filter(|w| theirs.contains(w)).count();
    Some(held as f32 / ours.len() as f32)
}

/// Words a find's title has beyond the track's title, its artists and the usual words.
fn extra(h: &Hit, track: &Hit) -> usize {
    let known: Vec<String> = words(&track.title).into_iter().chain(words(&track.artist)).collect();
    let filler: Vec<String> = FILLER.iter().flat_map(|w| words(w)).collect();
    words(&h.title).iter().filter(|w| !known.contains(w) && !filler.contains(w) && w.len() > 1).count()
}

/// Seconds a find from another source may differ from the track's known length and still be it.
pub(crate) const SAME_LENGTH: u32 = 4;

/// The one judge of every source's find: the title's words and the main artist there in any script `words`
/// folds, the length within a few seconds where known, no other take unless asked. Ok is how sure; Err why not.
pub(crate) fn judge(h: &Hit, track: &Hit) -> Result<i32, String> {
    if another_take(&h.title, &track.title) {
        return Err("another take of the song".into());
    }
    let ours = words(core(&track.title));
    let theirs = words(&h.title);
    let (kind, beat) = (sound("type"), sound("beat"));
    let beat = |w: &[String]| w.windows(2).any(|p| p[0] == kind && p[1] == beat);
    if beat(&theirs) && !beat(&words(&track.title)) {
        return Err("a type beat, not the song".into());
    }
    if ours.is_empty() || !ours.iter().all(|w| theirs.contains(w)) {
        return Err(format!("another title, \"{}\"", h.title));
    }
    let mut sure = 50;
    if let Some(main) = artists(&track.artist).into_iter().next() {
        let channel = joined(&h.artist);
        if channel.contains(&main) || (channel.len() >= 4 && main.contains(&channel)) {
            sure += 20;
        } else if !joined(&h.title).contains(&main) {
            return Err(format!("by another artist, \"{}\"", h.artist));
        }
    }
    match (track.seconds, h.seconds) {
        (0, _) | (_, 0) => {}
        (ours, theirs) if ours.abs_diff(theirs) <= SAME_LENGTH => sure += 30,
        (ours, theirs) => return Err(format!("runs {theirs} s, not {ours} s")),
    }
    Ok(sure - 5 * extra(h, track).min(6) as i32)
}

/// How likely a find is the track: None where it surely is not. `song` says YouTube Music took it for a song,
/// its studio sound.
pub(crate) fn score(h: &Hit, track: &Hit, song: bool) -> Option<i32> {
    if another_take(&h.title, &track.title) {
        return None;
    }
    let mut score = 0;
    match by(h, track) {
        _ if track.artist.trim().is_empty() => {}
        By::Channel => score += 40,
        By::Title => score += 15,
        By::Nobody => return None,
    }
    let topic = h.artist.to_lowercase();
    if song || topic.ends_with("- topic") || topic.contains("vevo") {
        score += 15;
    }
    let gap = (track.seconds > 0 && h.seconds > 0).then(|| h.seconds.abs_diff(track.seconds));
    match named(h, track) {
        Some(part) if part >= 0.67 => score += (part * 40.0) as i32,
        Some(_) => return None,
        // Written in other letters: only an artist's own upload of the very length is taken.
        None if by(h, track) == By::Channel && gap.is_some_and(|g| g <= 3) => score += 15,
        None => return None,
    }
    score -= 3 * extra(h, track).min(5) as i32;
    match (track.seconds, h.seconds, gap) {
        (_, _, Some(g)) if g <= 3 => score += 30,
        (_, _, Some(g)) if g <= 5 => score += 20,
        (_, _, Some(g)) if g <= SLACK => {}
        (_, _, Some(_)) => return None,
        (0, theirs, None) if theirs > 0 && theirs < 60 => return None,
        _ => score -= 10,
    }
    let marks: Vec<String> = ["lyrics", "lyric", "στίχοι"].iter().flat_map(|w| words(w)).collect();
    let lyric = |t: &str| words(t).iter().any(|w| marks.contains(w));
    if lyric(&h.title) && !lyric(&track.title) {
        score -= 8;
    }
    Some(score)
}

/// A find with its score, for the log.
#[derive(Clone, Debug)]
pub(crate) struct Pick<'a> {
    pub hit: &'a Hit,
    pub score: i32,
    pub song: bool,
}

impl Pick<'_> {
    /// How the log tells of it: its ID, channel, how far its length is off and its score.
    pub(crate) fn told(&self, track: &Hit) -> String {
        let gap = i64::from(self.hit.seconds) - i64::from(track.seconds);
        format!(
            "{} \"{}\" by \"{}\" ({}{gap:+} s, score {})",
            self.hit.id,
            self.hit.title,
            self.hit.artist,
            if self.song { "song, " } else { "" },
            self.score
        )
    }
}

/// Every find good enough to be the track, best first; `songs` are YouTube Music's songs, `videos` any.
pub(crate) fn ranked<'a>(songs: &'a [Hit], videos: &'a [Hit], track: &Hit) -> Vec<Pick<'a>> {
    let all = songs.iter().map(|h| (h, true)).chain(videos.iter().map(|h| (h, false)));
    let mut out: Vec<Pick<'a>> = Vec::new();
    for (hit, song) in all {
        let Some(score) = score(hit, track, song).filter(|&s| s >= ENOUGH) else { continue };
        match out.iter_mut().find(|p| p.hit.id == hit.id) {
            Some(p) if p.score < score => *p = Pick { hit, score, song },
            Some(_) => {}
            None => out.push(Pick { hit, score, song }),
        }
    }
    out.sort_by_key(|p| std::cmp::Reverse(p.score));
    out
}

/// The least score a find needs to be tried as the track's music video.
const SEEN: i32 = 50;

/// How likely a find is the track's music video: None where it surely is not. Looser than [`score`], for its
/// sound is matched to the song's after: a title spelled another way or a video that opens with a scene counts.
fn seen(h: &Hit, track: &Hit) -> Option<i32> {
    if another_take(&h.title, &track.title) || (1..60).contains(&h.seconds) {
        return None;
    }
    let mut score = match by(h, track) {
        By::Channel => 40,
        By::Title => 25,
        By::Nobody if track.artist.trim().is_empty() => 25,
        By::Nobody => 0,
    };
    // Of a title in the same letters, most of the song's name is to be there: the artist's other songs are not it.
    match named(h, track) {
        Some(part) if part < 0.67 => return None,
        part => score += part.map_or(0, |part| (part * 40.0) as i32),
    }
    score -= 3 * extra(h, track).min(5) as i32;
    match (track.seconds > 0 && h.seconds > 0).then(|| h.seconds.abs_diff(track.seconds)) {
        Some(g) if g <= 3 => score += 30,
        Some(g) if g <= SLACK => score += 20,
        Some(g) if g <= 45 => score += 10,
        Some(g) if g > 120 => return None,
        // A video runs on past the song with its scenes, but one far shorter is a cut of it.
        Some(g) if g > 45 && h.seconds < track.seconds => return None,
        _ => {}
    }
    let titled = words(&h.title);
    let says = |marks: &[&str]| marks.iter().flat_map(|m| words(m)).any(|m| titled.contains(&m));
    // What a title says it shows: its sound under a picture, or a filmed video.
    if says(&STILL_MARKS) {
        score -= 20;
    } else if says(&["video", "clip", "videoclip", "mv", "βίντεο"]) {
        score += 10;
    }
    // A label's or a collaboration's channel puts up the official video; a fan's rarely says it is one.
    let channel = words(&h.artist);
    if ["official", "records", "music", "entertainment", "vevo", "more"].iter().any(|w| channel.iter().any(|c| c == w))
    {
        score += 5;
    }
    Some(score)
}

/// Words in a title that say the upload is the song's sound under a picture, not a filmed video.
const STILL_MARKS: [&str; 9] =
    ["audio", "lyrics", "lyric", "visualizer", "visualiser", "static", "στίχοι", "release", "ήχος"];

/// The most any two of a video's three small frames differ, as the mean difference of their grey levels, 0 to
/// 255, on grids of a like size; below this it shows one picture throughout. Stills measured up to 1.2 and music
/// videos from 10.5.
pub(crate) const STILL: f32 = 4.0;

/// A frame's picture file as grey levels on a grid at most 40 wide, row by row; None where it cannot be read.
pub(crate) fn grey(file: &[u8]) -> Option<Vec<f32>> {
    let c = djsugar_engine::cover::decode(file, 40)?;
    let px = c
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]));
    Some(px.collect())
}

/// The most any two of `frames` differ, by [`grey`]'s levels; None where they are not of one size.
pub(crate) fn change(frames: &[Vec<f32>]) -> Option<f32> {
    let mut most = 0.0f32;
    for (i, a) in frames.iter().enumerate() {
        for b in &frames[i + 1..] {
            if a.len() != b.len() || a.is_empty() {
                return None;
            }
            let mean = a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len() as f32;
            most = most.max(mean);
        }
    }
    Some(most)
}

/// The finds that may be the track's music video, likeliest first; `own`, the track's own YouTube video, is
/// left out.
pub(crate) fn videos<'a>(hits: &'a [Hit], track: &Hit, own: &str) -> Vec<&'a Hit> {
    let mut all: Vec<(i32, &Hit)> =
        hits.iter().filter(|h| h.id != own).filter_map(|h| Some((seen(h, track).filter(|&s| s >= SEEN)?, h))).collect();
    all.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    all.into_iter().map(|(_, h)| h).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: &str, title: &str, artist: &str, seconds: u32) -> Hit {
        Hit { id: id.into(), title: title.into(), artist: artist.into(), seconds, art: String::new() }
    }

    fn best(songs: &[Hit], videos: &[Hit], track: &Hit) -> Option<String> {
        ranked(songs, videos, track).first().map(|p| p.hit.id.clone())
    }

    #[test]
    fn greek_reads_the_same_in_either_script() {
        assert_eq!(joined("Γιώργος Μαζωνάκης"), joined("Giorgos Mazonakis"));
        assert_eq!(joined("Ώρες Μικρές"), joined("Ores Mikres"));
        assert_eq!(joined("Beyoncé"), joined("Beyonce"));
        assert_ne!(joined("Oulalala"), joined("Oulala"));
        assert!(!unread("Ώρες Μικρές") && unread("Белые розы"));
    }

    #[test]
    fn another_artists_song_of_a_like_name_is_not_taken() {
        let track = hit("2138372857", "Oulala", "Mente Fuerte", 168);
        let videos = [
            hit("Hznkc5gQvs0", "Oulalala", "Tuta", 170),
            hit("tuta2", "Tuta - Oulalala (Official Video)", "Tuta Official", 168),
            hit("other", "Oulala", "Someone Else", 168),
        ];
        assert_eq!(best(&[], &videos, &track), None, "nothing by the artist: the next source is asked");
        let songs = [hit("mf", "Oulala", "Song • Mente Fuerte • Oulala • 2:49", 169)];
        assert_eq!(best(&songs, &videos, &track).as_deref(), Some("mf"));
        let fan = [hit("fan", "Mente Fuerte - Oulala", "musicfan99", 167)];
        assert_eq!(best(&[], &fan, &track).as_deref(), Some("fan"), "an upload naming the artist will do");
    }

    #[test]
    fn the_studio_song_beats_a_fan_upload_of_another_take() {
        for (title, artist) in [("Ώρες Μικρές", "Γιώργος Μαζωνάκης"), ("Ores Mikres", "Giorgos Mazonakis")]
        {
            let track = hit("1458712778", title, artist, 236);
            let videos = [
                hit("E7mqsyarAjg", "Ores Mikres - Giorgos Mazonakis", "sikobelas", 262),
                hit("live", "Γιώργος Μαζωνάκης - Ώρες Μικρές (Live)", "Giorgos Mazonakis", 240),
                hit("lyric", "Γιώργος Μαζωνάκης - Ώρες μικρές (Στίχοι)", "greeklyrics", 237),
                hit("other", "Γιώργος Μαζωνάκης - Τα Σύνορα", "Giorgos Mazonakis", 236),
            ];
            let songs = [hit("atv", "Ώρες Μικρές", "Γιώργος Μαζωνάκης - Topic", 236)];
            assert_eq!(best(&songs, &videos, &track).as_deref(), Some("atv"), "{title}");
            let picks = ranked(&[], &videos, &track);
            assert_eq!(picks.iter().map(|p| &*p.hit.id).collect::<Vec<_>>(), ["lyric"], "{title}");
        }
    }

    #[test]
    fn length_and_takes_rule_finds_out() {
        let track = hit("", "Leuko", "Ivan Greko", 200);
        let videos = [
            hit("remix", "Ivan Greko - Leuko (Remix by Someone)", "Someone", 201),
            hit("long", "Ivan Greko - Leuko", "Ivan Greko", 260),
            hit("clip", "Ivan Greko - Leuko (Official Music Video)", "Ivan Greko", 208),
            hit("audio", "Ivan Greko - Leuko (Official Audio)", "Ivan Greko", 201),
        ];
        assert_eq!(best(&[], &videos, &track).as_deref(), Some("audio"));
        assert_eq!(best(&[], &videos[..3], &track).as_deref(), Some("clip"), "eight seconds off will do");
        assert_eq!(best(&[], &videos[..2], &track), None, "a minute off never");
        let live = hit("", "Believe (Live at the Lyceum)", "Ivan Greko", 240);
        assert_eq!(
            best(&[], &[hit("l", "Ivan Greko - Believe (Live at the Lyceum)", "x", 240)], &live).as_deref(),
            Some("l")
        );
        assert!(!another_take("Alive and Delivered", "Alive and Delivered"));
        let feat = hit("", "Kako Duo (feat. Light)", "Ivan Greko, Light", 126);
        assert_eq!(best(&[], &[hit("f", "Light - Kako Duo", "Light", 127)], &feat).as_deref(), Some("f"));
    }

    #[test]
    fn a_songs_music_video_is_found_among_what_a_search_gives() {
        let ids = |hits: &[Hit], track: &Hit, own: &str| -> Vec<String> {
            videos(hits, track, own).iter().map(|h| h.id.clone()).collect()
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
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(!found.iter().any(|id| id == "u9sTHE3QKyw"));
        assert!(ids(&[hit("far", "Sin Boy - Colombiana", "Sin Boy", 400)], &track, "").is_empty(), "far too long");
    }

    #[test]
    fn greek_pairs_and_chi_read_as_latin_names_spell_them() {
        assert_eq!(joined("Αφού Χωρίσαμε"), joined("Afou Horisame"));
        assert_eq!(joined("Δέσποινα Βανδή"), joined("Despoina Vandi"));
        assert_eq!(joined("Despina Vandi"), joined("Despoina Vandi"));
        assert_eq!(joined("Οδός Γυναίκας"), joined("Odos Ginekas"));
        assert_eq!(joined("Όχι"), joined("Ohi"));
        assert_ne!(joined("Afou Horisame"), joined("Afou Gelasame"));
    }

    #[test]
    fn a_filmed_official_video_goes_before_an_upload_of_the_sound() {
        let ids = |hits: &[Hit], track: &Hit, own: &str| -> Vec<String> {
            videos(hits, track, own).iter().map(|h| h.id.clone()).collect()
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
    fn three_like_frames_are_a_still() {
        let flat = vec![100.0; 1200];
        let shifted: Vec<f32> = flat.iter().map(|v| v + 1.0).collect();
        assert_eq!(change(&[flat.clone(), flat.clone(), shifted.clone()]), Some(1.0));
        assert!(change(&[flat.clone(), shifted.clone(), flat.clone()]).unwrap() < STILL);
        let scene: Vec<f32> = (0..1200).map(|i| (i % 40 * 6) as f32).collect();
        assert!(change(&[flat.clone(), scene, shifted]).unwrap() > 10.0);
        assert_eq!(change(&[flat, vec![1.0; 900]]), None, "frames of two sizes are not compared");
        assert_eq!(grey(b"not a picture"), None);
    }

    /// Searches from here and tells, per song of the phone's log, which video is taken and what its frames show.
    #[test]
    #[ignore = "asks YouTube"]
    fn live_a_moving_video_is_picked_for_each_song() {
        let yt = sugar_net::youtube::YouTube::new("US", "");
        let songs = [
            ("Despina Vandi & Foivos", "Tha 'Thela", "m_HIW--SL18"),
            ("Despina Vandi & Foivos", "Ola Odigoun Se Sena", "TLT-cThzBSA"),
            ("Nikos Oikonomopoulos", "Eglima Kardias", "kQW8ZEsee1s"),
            ("Nikos Oikonomopoulos", "Afou Horisame", "CSTzZuuSW2g"),
            ("LILA, RACK & Sin Laurent", "9ARI", "PouQPUfSBf4"),
            ("Nikiforos", "Odos Ginekas", "B1vgMYuPk40"),
        ];
        let moves = |id: &str| {
            let files = sugar_net::youtube::frames(id).ok()?;
            change(&files.iter().map(|f| grey(f)).collect::<Option<Vec<_>>>()?)
        };
        for (artist, title, own) in songs {
            let hits = yt.search(&format!("{artist} {title} official music video"), None).unwrap().hits;
            let secs = hits.iter().find(|h| h.id == own).map_or(0, |h| h.seconds);
            let track = hit("", title, artist, secs);
            println!("{artist} - {title}: own {own} changes {:?}", moves(own));
            let likely = videos(&hits, &track, own);
            let taken = likely.iter().take(8).map(|h| (h, moves(&h.id))).find(|(h, m)| {
                println!("  {} \"{}\" by \"{}\", {} s: changes {m:?}", h.id, h.title, h.artist, h.seconds);
                m.is_some_and(|m| m >= STILL)
            });
            println!("  taken {:?}", taken.map(|(h, m)| (h.id.clone(), h.title.clone(), m)));
        }
    }

    #[test]
    fn one_judge_refuses_another_song_from_any_source() {
        let track = hit("d", "Wang Tha Edina Ta Panta", "WANG", 170);
        let judged = |h: &Hit| judge(h, &track);
        // The log's case: a fallback source's find with another name and length.
        assert!(judged(&hit("ht", "Посвящение奉献 (Vitas Version)", "someone", 266)).is_err());
        assert!(judged(&hit("ht", "Wang Tha Edina Ta Panta", "WANG", 266)).is_err(), "another length");
        assert!(judged(&hit("ig", "Wang Tha Edina Ta Panta", "WANG", 171)).is_ok());
        assert!(judged(&hit("ig", "WANG - Wang Tha Edina Ta Panta (Official Audio)", "wang official", 169)).is_ok());
        assert!(judged(&hit("sc", "Wang Tha Edina Ta Panta (sped up)", "WANG", 140)).is_err());
        assert!(judged(&hit("sc", "Wang Tha Edina Ta Panta", "WANG", 0)).is_ok(), "no length given: the file says");

        let greek = hit("d", "Δεν Έχει Να Πάει Πουθενά", "Κατερίνα Λιόλιου", 200);
        let cases = [
            (hit("a", "Den Ehei Na Paei Pouthena", "Katerina Lioliou", 201), true),
            (hit("b", "Δεν Έχει Να Πάει Πουθενά (Live)", "Κατερίνα Λιόλιου", 200), false),
            (hit("c", "Den Ehei Na Paei Pouthena", "Other Singer", 200), false),
            (hit("d", "Den Ehei Na Paei", "Katerina Lioliou", 200), false),
            (hit("e", "Δεν Έχει Να Πάει Πουθενά - Karaoke", "Karaoke Hits", 200), false),
            (hit("f", "Δεν Έχει Να Πάει Πουθενά", "Κατερίνα Λιόλιου", 230), false),
        ];
        for (found, right) in cases {
            assert_eq!(judge(&found, &greek).is_ok(), right, "{found:?}");
        }
        let feat = hit("d", "Blinding Lights (feat. Someone)", "Night Singer, Someone", 200);
        assert!(judge(&hit("y", "Blinding Lights", "Night Singer", 202), &feat).is_ok(), "featured artists apart");
        assert!(judge(&hit("y", "Blinding Lights type beat", "Prod Kid", 200), &feat).is_err());
        let remix = hit("d", "Blinding Lights (Remix)", "Night Singer", 200);
        assert!(judge(&hit("y", "Blinding Lights Remix", "Night Singer", 200), &remix).is_ok(), "asked for");
        let sure = |h| judge(&h, &greek).unwrap_or(0);
        assert!(
            sure(hit("a", "Den Ehei Na Paei Pouthena", "Katerina Lioliou", 201))
                > sure(hit("a", "Den Ehei Na Paei Pouthena", "Katerina Lioliou", 0)),
            "a known like length is surer"
        );
    }
}
