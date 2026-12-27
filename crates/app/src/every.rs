//! Every streaming service searched at once: one list with each song once, played from
//! the best source that has it, and the services that have it.

use crate::hub::Service;
use sugar_net::Hit;

/// The services asked: those signed in, and those that search with no account.
pub fn sources(signed: &[Service]) -> Vec<Service> {
    const OPEN: [Service; 5] =
        [Service::YouTube, Service::SoundCloud, Service::Deezer, Service::Bandcamp, Service::Audius];
    Service::ALL
        .into_iter()
        .filter(|sv| OPEN.contains(sv) || signed.contains(sv))
        .filter(|sv| !matches!(sv, Service::Instagram | Service::Mixcloud | Service::Archive | Service::Panik))
        .collect()
}

/// How good a service's sound is, the best lowest: lossless first, then by bit rate.
pub const fn rank(sv: Service) -> u8 {
    match sv {
        Service::Tidal => 0,
        Service::AmazonMusic => 1,
        Service::Deezer => 2,
        Service::Beatport => 3,
        Service::AppleMusic => 4,
        Service::Spotify => 5,
        Service::YouTube => 6,
        Service::SoundCloud => 7,
        Service::Bandcamp => 8,
        Service::Audius => 9,
        _ => 10,
    }
}

/// One song: as its best source has it, that source, and every service that has it.
#[derive(Clone, Debug)]
pub struct Row {
    pub hit: Hit,
    pub from: Service,
    pub on: Vec<Service>,
}

/// The rows so far, added to as each service answers.
#[derive(Debug, Default)]
pub struct Merged {
    pub rows: Vec<Row>,
}

impl Merged {
    /// Adds one service's answer; on a tie in sound the source that answered first stays. A row keeps the
    /// recording code any of its services gave, so a later answer is told by it.
    pub fn add(&mut self, sv: Service, hits: Vec<Hit>) {
        for h in hits {
            // The very recording goes before one alike by name.
            let coded = |r: &Row| r.hit.isrc.is_some() && r.hit.isrc == h.isrc;
            match self.rows.iter().position(coded).or_else(|| self.rows.iter().position(|r| same(&r.hit, &h))) {
                Some(i) => {
                    let r = &mut self.rows[i];
                    if !r.on.contains(&sv) {
                        r.on.push(sv);
                    }
                    let code = r.hit.isrc.clone().or_else(|| h.isrc.clone());
                    if rank(sv) < rank(r.from) {
                        (r.hit, r.from) = (h, sv);
                    }
                    r.hit.isrc = code;
                }
                None => self.rows.push(Row { hit: h, from: sv, on: vec![sv] }),
            }
        }
    }

    pub fn hits(&self) -> Vec<Hit> {
        self.rows.iter().map(|r| r.hit.clone()).collect()
    }
}

/// The same recording: by ISRC where both have one, else by name and a length within 3 s.
fn same(a: &Hit, b: &Hit) -> bool {
    if let (Some(x), Some(y)) = (&a.isrc, &b.isrc) {
        return x.eq_ignore_ascii_case(y);
    }
    let near = a.seconds == 0 || b.seconds == 0 || a.seconds.abs_diff(b.seconds) <= 3;
    near && plain(&title(a)) == plain(&title(b)) && plain(first_artist(&a.artist)) == plain(first_artist(&b.artist))
}

/// The title without the trimmings uploads add, such as "(Official Video)".
fn title(h: &Hit) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    let mut part = String::new();
    for c in h.title.chars() {
        match c {
            '(' | '[' => {
                if depth == 0 {
                    out.push_str(&part);
                    part.clear();
                }
                depth += 1;
                part.push(c);
            }
            ')' | ']' if depth > 0 => {
                depth -= 1;
                part.push(c);
                if depth == 0 {
                    let l = part.to_lowercase();
                    let fluff = ["official", "video", "audio", "lyric", "visualizer", "hd", "4k"];
                    if !fluff.iter().any(|f| l.contains(f)) {
                        out.push_str(&part);
                    }
                    part.clear();
                }
            }
            _ => part.push(c),
        }
    }
    out.push_str(&part);
    // An upload's title often holds its artist too: "Artist - Title".
    match out.split_once(" - ") {
        Some((who, what)) if plain(first_artist(who)) == plain(first_artist(&h.artist)) => what.to_owned(),
        _ => out,
    }
}

fn first_artist(a: &str) -> &str {
    let a = a.strip_suffix(" - Topic").unwrap_or(a);
    let lower = a.to_lowercase();
    let cut = [",", " & ", " feat", " ft.", " x ", " and "].iter().filter_map(|s| lower.find(s)).min();
    cut.map_or(a, |i| &a[..i])
}

fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: &str, artist: &str, title: &str, seconds: u32) -> Hit {
        Hit { id: id.into(), artist: artist.into(), title: title.into(), seconds, art: String::new(), isrc: None }
    }

    #[test]
    fn the_same_song_on_two_services_is_one_row_from_the_lossless_one() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("y1", "Daft Punk - Topic", "One More Time (Official Video)", 321)]);
        m.add(
            Service::Tidal,
            vec![hit("t1", "Daft Punk", "One More Time", 320), hit("t2", "Daft Punk", "Aerodynamic", 212)],
        );
        assert_eq!(m.rows.len(), 2);
        assert_eq!((m.rows[0].hit.id.as_str(), m.rows[0].from), ("t1", Service::Tidal));
        assert_eq!(m.rows[0].on, [Service::YouTube, Service::Tidal]);
    }

    #[test]
    fn lengths_apart_by_more_than_3_s_are_other_songs() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("y1", "A", "Song", 200)]);
        m.add(Service::SoundCloud, vec![hit("s1", "A", "Song", 260)]);
        assert_eq!(m.rows.len(), 2);
    }

    fn coded(id: &str, artist: &str, title: &str, isrc: &str) -> Hit {
        Hit { isrc: Some(isrc.into()), ..hit(id, artist, title, 200) }
    }

    #[test]
    fn an_isrc_decides_over_the_names() {
        let mut m = Merged::default();
        m.add(Service::Deezer, vec![coded("d1", "A", "Song", "XX1"), coded("d2", "A", "Song", "XX2")]);
        m.add(Service::Tidal, vec![coded("t1", "Other", "Name", "xx1")]);
        assert_eq!(m.rows.len(), 2);
        assert_eq!(m.rows[0].from, Service::Tidal);
    }

    #[test]
    fn one_recording_on_every_service_is_one_row_by_its_isrc() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("y1", "A - Topic", "Song (Official Audio)", 200)]);
        m.add(Service::Spotify, vec![coded("s1", "A", "Song - Radio Edit", "XX1")]);
        m.add(Service::Deezer, vec![coded("d1", "A", "Song", "XX1")]);
        m.add(Service::AppleMusic, vec![coded("a1", "A feat. B", "Song (Radio Edit)", "XX1")]);
        assert_eq!(m.rows.len(), 2, "{:?}", m.rows);
        assert_eq!(m.rows[1].on, [Service::Spotify, Service::Deezer, Service::AppleMusic]);
        assert_eq!(m.rows[1].from, Service::Deezer);
        assert_eq!(m.rows[0].on, [Service::YouTube]);
    }

    #[test]
    fn a_row_alike_by_name_takes_the_code_and_is_told_by_it() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("y1", "A - Topic", "Song (Official Audio)", 200)]);
        m.add(Service::Deezer, vec![coded("d1", "A", "Song", "XX1")]);
        m.add(Service::Tidal, vec![coded("t1", "A", "Song (2011 Remaster)", "XX1")]);
        assert_eq!(m.rows.len(), 1);
        assert_eq!(m.rows[0].on, [Service::YouTube, Service::Deezer, Service::Tidal]);
        assert_eq!((m.rows[0].from, m.rows[0].hit.isrc.as_deref()), (Service::Tidal, Some("XX1")));
    }

    #[test]
    fn an_equal_source_that_answered_first_stays() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("a", "A", "Song", 200), hit("b", "A", "Song", 201)]);
        assert_eq!((m.rows.len(), m.rows[0].hit.id.as_str()), (1, "a"));
    }

    #[test]
    fn only_song_services_are_asked() {
        let asked = sources(&[Service::Tidal, Service::Instagram]);
        assert!(asked.contains(&Service::Tidal) && asked.contains(&Service::YouTube));
        assert!(!asked.contains(&Service::Instagram) && !asked.contains(&Service::Spotify));
    }
}
