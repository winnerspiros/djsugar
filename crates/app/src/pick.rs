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
    let name = sugar_net::latin::other_scripts(name);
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

/// Whether letters other than Latin ones are left in a name once it is spelled out (hanzi without a reading are).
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

/// The song's own name in a title that may start with its artist, as a video's "Artist - Title (Official Video)"
/// does: the artist and its dash are passed over first, else [`core()`] would keep the artist and lose the song.
pub(crate) fn core_by<'a>(artist: &str, title: &'a str) -> &'a str {
    let t = title.trim_start();
    let a = artist.trim();
    if !a.is_empty()
        && let Some(head) = t.get(..a.len())
        && head.eq_ignore_ascii_case(a)
        && let Some(rest) = t[a.len()..].trim_start().strip_prefix(['-', '\u{2013}', '\u{2014}'])
        && !rest.trim().is_empty()
    {
        return core(rest.trim_start());
    }
    core(title)
}

/// The track as its title names it where an uploader put "Artist - Title" there under its own name: SoundCloud
/// reuploads, channels. Left as it is where the title starts with the uploader or has no dash.
pub(crate) fn as_named(hit: &Hit) -> Hit {
    let t = hit.title.trim();
    let split = [" - ", " \u{2013} ", " \u{2014} "].iter().find_map(|d| t.split_once(d));
    match split {
        Some((who, what))
            if !who.trim().is_empty() && !what.trim().is_empty() && !joined(who).contains(&joined(&hit.artist)) =>
        {
            Hit { artist: who.trim().to_owned(), title: what.trim().to_owned(), ..hit.clone() }
        }
        _ => hit.clone(),
    }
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
    // A kanji-only name in a find's romaji is read as Japanese too, which the pinyin of `words` misses.
    let romanized = |a: &str, b: &str| {
        let kanji = |s: &str| sugar_net::latin::readings(s).len() > 1;
        (kanji(a) || kanji(b)) && sugar_net::latin::same_name(a, b)
    };
    let same_title = !ours.is_empty() && ours.iter().all(|w| theirs.contains(w));
    if !same_title && !romanized(core(&track.title), &h.title) {
        return Err(format!("another title, \"{}\"", h.title));
    }
    // With neither an artist nor a length to check, any song of that title would pass as this one.
    if artists(&track.artist).is_empty() && (track.seconds == 0 || h.seconds == 0) {
        return Err("no artist or length to tell it by".into());
    }
    let mut sure = 50;
    if let Some(main) = artists(&track.artist).into_iter().next() {
        let channel = joined(&h.artist);
        if channel.contains(&main)
            || (channel.len() >= 4 && main.contains(&channel))
            || romanized(&track.artist, &h.artist)
        {
            sure += 20;
        } else if !in_words(&h.title, &main) {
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

/// Whether a name holds `artist` (as [`joined`]) as whole words, so "stanna" never stands for Stan.
fn in_words(name: &str, artist: &str) -> bool {
    let w = words(name);
    (0..w.len()).any(|i| (i + 1..=w.len()).any(|j| w[i..j].concat() == artist))
}

/// The lossless catalogue's track that is the very song, by name: the judge's title and length, and its
/// artist named by the catalogue itself (any credited one, feat. too), never only somewhere in its title.
pub(crate) fn lossless_twin<'a>(found: &'a [Hit], track: &Hit) -> Option<&'a Hit> {
    let ours = artists(&track.artist);
    let by_them = |h: &Hit| {
        let theirs = artists(&h.artist);
        ours.is_empty()
            || ours.iter().any(|a| theirs.contains(a))
            || sugar_net::latin::same_name(&track.artist, &h.artist)
    };
    let near = |h: &Hit| track.seconds == 0 || h.seconds.abs_diff(track.seconds) <= 3;
    found
        .iter()
        .filter(|h| near(h) && by_them(h))
        .filter_map(|h| Some((judge(h, track).ok()?, h)))
        .max_by_key(|(sure, _)| *sure)
        .map(|(_, h)| h)
}

/// [`lossless_twin`] for a fetch by name, whose file is saved as the song: with no length to check it by, only a
/// title with no words beyond the song's own (its artists and the usual words aside) is taken. Taken with any
/// title holding the song's words, two other IV DASI songs were saved for one and found out only at load.
pub(crate) fn named_twin<'a>(found: &'a [Hit], track: &Hit) -> Option<&'a Hit> {
    if track.seconds > 0 {
        return lossless_twin(found, track);
    }
    let same: Vec<Hit> = found.iter().filter(|h| extra(h, track) == 0).cloned().collect();
    let id = lossless_twin(&same, track)?.id.clone();
    found.iter().find(|h| h.id == id)
}

/// The most [`score`] gives: by the artist's own channel, a song or topic upload, the very name and length.
pub(crate) const BEST: i32 = 40 + 15 + 40 + 30;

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

#[cfg(test)]
mod tests {
    #[test]
    fn a_reupload_is_looked_for_by_the_artist_its_title_names() {
        let h = Hit { title: "Ioulia Kallimani \u{2013} 7/7".into(), artist: "LocoLatino".into(), ..Hit::default() };
        let n = super::as_named(&h);
        assert_eq!((n.artist.as_str(), n.title.as_str()), ("Ioulia Kallimani", "7/7"));
        let own = Hit { title: "LocoLatino - Song".into(), artist: "LocoLatino".into(), ..Hit::default() };
        assert_eq!(super::as_named(&own).artist, "LocoLatino");
        let plain = Hit { title: "7/7".into(), artist: "Ioulia Kallimani".into(), ..Hit::default() };
        assert_eq!(super::as_named(&plain).title, "7/7");
    }

    use super::*;

    #[test]
    fn a_videos_title_gives_its_song_not_its_artist() {
        assert_eq!(super::core_by("Daft Punk", "Daft Punk - One More Time (Official Video)"), "One More Time");
        assert_eq!(super::core_by("Daft Punk", "One More Time - Radio Edit"), "One More Time");
        assert_eq!(super::core_by("Daft Punk", "Daft Punk"), "Daft Punk");
    }

    #[test]
    fn a_lossless_twin_needs_the_title_and_artist_not_a_word_like_them() {
        let want = hit("rBEqxHKLujg", "An Mou Ftanan Ta Lefta (feat. Nivo)", "Stan", 236);
        let swede = hit("474360779", "T\u{e4}nker inte stanna", "Andr\u{e9} Hendberg", 234);
        assert!(lossless_twin(std::slice::from_ref(&swede), &want).is_none(), "another song, 'stanna' is not Stan");
        let swede_by = hit("474360779", "T\u{e4}nker inte stanna", "Stanna", 234);
        assert!(lossless_twin(std::slice::from_ref(&swede_by), &want).is_none(), "another title");
        let greek = hit(
            "1",
            "\u{391}\u{3bd} \u{39c}\u{3bf}\u{3c5} \u{3a6}\u{3c4}\u{3ac}\u{3bd}\u{3b1}\u{3bd} \u{3a4}\u{3b1} \u{39b}\u{3b5}\u{3c6}\u{3c4}\u{3ac}",
            "Stan, Nivo",
            235,
        );
        assert_eq!(
            lossless_twin(&[swede, greek], &want).map(|h| h.id.as_str()),
            Some("1"),
            "Greek title, feat. artist"
        );
        let mialo = hit("P6PfuSuaXmM", "Sto Mialo Mou (feat. Stan)", "Josephine", 200);
        let tidal = hit("8126388", "Sto Mialo Mou (Feat. Stan)", "Josephine, Stan", 201);
        assert!(lossless_twin(std::slice::from_ref(&tidal), &mialo).is_some());
        let fili = hit("gaWd_YvyB5U", "Fili", "Stan", 210);
        assert!(lossless_twin(&[hit("110280841", "Fili", "Stan", 211)], &fili).is_some());
        assert!(lossless_twin(&[hit("9", "Fili", "Stan", 230)], &fili).is_none(), "runs longer");
        let giro = hit("j2Sc3tEmiZo", "Ola Giro Sou Girizoun", "Sakis Rouvas", 220);
        assert!(lossless_twin(&[hit("11181370", "Ola Giro Sou Girizoun", "Sakis Rouvas", 221)], &giro).is_some());
    }

    #[test]
    fn a_song_of_no_known_length_is_fetched_by_name_only_by_its_own_title() {
        let want = hit("x", "Simgera", "IV DASI", 0);
        let other = hit("427409920", "Simgera Shentvis", "IV DASI", 201);
        assert!(lossless_twin(std::slice::from_ref(&other), &want).is_some(), "the judge alone takes it");
        assert!(named_twin(std::slice::from_ref(&other), &want).is_none(), "another IV DASI song is not saved");
        let own = hit("385591238", "Simgera", "IV DASI", 188);
        assert_eq!(named_twin(&[other, own], &want).map(|h| h.id.as_str()), Some("385591238"));
        let fili = hit("gaWd_YvyB5U", "Fili", "Stan", 210);
        assert!(named_twin(&[hit("110280841", "Fili", "Stan", 211)], &fili).is_some(), "a known length decides");
    }

    fn hit(id: &str, title: &str, artist: &str, seconds: u32) -> Hit {
        Hit { id: id.into(), title: title.into(), artist: artist.into(), seconds, art: String::new(), isrc: None }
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
        assert!(!unread("Ώρες Μικρές") && !unread("月亮代表我的心"));
        assert_eq!(joined("月亮代表我的心"), joined("Yue Liang Dai Biao Wo De Xin"));
        assert_eq!(joined("Белые розы"), joined("Belye rozy"));
        assert_eq!(joined("Müller"), joined("Muller"));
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
    fn a_kanji_only_name_is_judged_by_its_japanese_reading_too() {
        let hit = |title: &str, artist: &str| Hit {
            title: title.into(),
            artist: artist.into(),
            seconds: 200,
            ..Hit::default()
        };
        assert!(judge(&hit("Utada", "Utada"), &hit("宇多田", "宇多田")).is_ok());
        assert!(judge(&hit("Yonezu", "Utada"), &hit("宇多田", "宇多田")).is_err());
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
            let likely = crate::video::hunt::judge(&hits, &track, own).likely;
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
        let russian = hit("d", "Хочешь?", "Земфира", 200);
        assert!(judge(&hit("r", "Khochesh", "Zemfira", 201), &russian).is_ok(), "the catalogue spelling");
        assert!(judge(&hit("r", "Iskala", "Zemfira", 201), &russian).is_err(), "another song");
        let korean = hit("d", "봄날", "방탄소년단", 200);
        assert!(judge(&hit("k", "Bomnal", "Bangtansonyeondan", 200), &korean).is_ok(), "Hangul spelled out");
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
        let bare = hit("d", "Hello", "", 0);
        assert!(judge(&hit("y", "Hello", "Some Singer", 0), &bare).is_err(), "nothing but the title to go on");
        assert!(judge(&hit("y", "Hello", "Some Singer", 201), &hit("d", "Hello", "", 200)).is_ok());
    }
}
