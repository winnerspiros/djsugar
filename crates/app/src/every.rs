//! Every streaming service searched at once: one list with each song once, played from
//! the best source that has it, and the services that have it.

use crate::hub::Service;
use sugar_net::Hit;
use sugar_net::tidal::Tier;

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

/// How good the sound a row of `sv` plays with is, the best lowest: TIDAL's own file as the account's tier
/// streams it, then the catalogues that name the recording and play its match, then the uploads by bit rate.
pub const fn rank(sv: Service, tidal: Tier) -> u8 {
    match sv {
        Service::Tidal => match tidal {
            Tier::Lossless => 0,
            Tier::High => 1,
            Tier::Matched => 2,
        },
        Service::Deezer | Service::AmazonMusic | Service::Beatport | Service::AppleMusic | Service::Spotify => 2,
        Service::YouTube => 3,
        Service::SoundCloud => 4,
        Service::Bandcamp => 5,
        Service::Audius => 6,
        _ => 7,
    }
}

/// One song: as its best source has it, that source, and every service that has it.
#[derive(Clone, Debug)]
pub struct Row {
    pub hit: Hit,
    pub from: Service,
    pub on: Vec<Service>,
}

/// The rows so far, added to as each service answers, and where each service's next page starts.
#[derive(Debug, Default)]
pub struct Merged {
    pub rows: Vec<Row>,
    next: Vec<(Service, String)>,
    readied: Vec<String>,
}

impl Merged {
    /// Adds one service's answer; on a tie in sound the source that answered first stays. A row keeps the
    /// recording code any of its services gave, so a later answer is told by it.
    pub fn add(&mut self, sv: Service, hits: Vec<Hit>, tidal: Tier) {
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
                    if rank(sv, tidal) < rank(r.from, tidal) {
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

    /// Keeps where `sv`'s next page starts; none ends its pages.
    pub fn more_from(&mut self, sv: Service, token: Option<String>) {
        self.next.retain(|(s, _)| *s != sv);
        self.next.extend(token.map(|t| (sv, t)));
    }

    /// Each service's next page to ask, taken: a page that fails gives its token back by `more_from`.
    pub fn next_pages(&mut self) -> Vec<(Service, String)> {
        std::mem::take(&mut self.next)
    }

    /// The top `n` rows by hit and source not handed out before: each is got ready once, whatever comes above.
    pub fn unreadied(&mut self, n: usize) -> Vec<(Hit, Service)> {
        let fresh: Vec<(Hit, Service)> = (self.rows.iter().take(n))
            .filter(|r| !self.readied.contains(&r.hit.id))
            .map(|r| (r.hit.clone(), r.from))
            .collect();
        self.readied.extend(fresh.iter().map(|(h, _)| h.id.clone()));
        fresh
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

    const L: Tier = Tier::Lossless;

    fn hit(id: &str, artist: &str, title: &str, seconds: u32) -> Hit {
        Hit { id: id.into(), artist: artist.into(), title: title.into(), seconds, art: String::new(), isrc: None }
    }

    #[test]
    fn the_same_song_on_two_services_is_one_row_from_the_lossless_one() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("y1", "Daft Punk - Topic", "One More Time (Official Video)", 321)], L);
        m.add(
            Service::Tidal,
            vec![hit("t1", "Daft Punk", "One More Time", 320), hit("t2", "Daft Punk", "Aerodynamic", 212)],
            L,
        );
        assert_eq!(m.rows.len(), 2);
        assert_eq!((m.rows[0].hit.id.as_str(), m.rows[0].from), ("t1", Service::Tidal));
        assert_eq!(m.rows[0].on, [Service::YouTube, Service::Tidal]);
    }

    #[test]
    fn lengths_apart_by_more_than_3_s_are_other_songs() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("y1", "A", "Song", 200)], L);
        m.add(Service::SoundCloud, vec![hit("s1", "A", "Song", 260)], L);
        assert_eq!(m.rows.len(), 2);
    }

    fn coded(id: &str, artist: &str, title: &str, isrc: &str) -> Hit {
        Hit { isrc: Some(isrc.into()), ..hit(id, artist, title, 200) }
    }

    #[test]
    fn an_isrc_decides_over_the_names() {
        let mut m = Merged::default();
        m.add(Service::Deezer, vec![coded("d1", "A", "Song", "XX1"), coded("d2", "A", "Song", "XX2")], L);
        m.add(Service::Tidal, vec![coded("t1", "Other", "Name", "xx1")], L);
        assert_eq!(m.rows.len(), 2);
        assert_eq!(m.rows[0].from, Service::Tidal);
    }

    #[test]
    fn one_recording_on_every_service_is_one_row_by_its_isrc() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("y1", "A - Topic", "Song (Official Audio)", 200)], L);
        m.add(Service::Spotify, vec![coded("s1", "A", "Song - Radio Edit", "XX1")], L);
        m.add(Service::Deezer, vec![coded("d1", "A", "Song", "XX1")], L);
        m.add(Service::AppleMusic, vec![coded("a1", "A feat. B", "Song (Radio Edit)", "XX1")], L);
        assert_eq!(m.rows.len(), 2, "{:?}", m.rows);
        assert_eq!(m.rows[1].on, [Service::Spotify, Service::Deezer, Service::AppleMusic]);
        // Each plays the recording's match: the first to answer stays its source.
        assert_eq!(m.rows[1].from, Service::Spotify);
        assert_eq!(m.rows[0].on, [Service::YouTube]);
    }

    #[test]
    fn a_row_alike_by_name_takes_the_code_and_is_told_by_it() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("y1", "A - Topic", "Song (Official Audio)", 200)], L);
        m.add(Service::Deezer, vec![coded("d1", "A", "Song", "XX1")], L);
        m.add(Service::Tidal, vec![coded("t1", "A", "Song (2011 Remaster)", "XX1")], L);
        assert_eq!(m.rows.len(), 1);
        assert_eq!(m.rows[0].on, [Service::YouTube, Service::Deezer, Service::Tidal]);
        assert_eq!((m.rows[0].from, m.rows[0].hit.isrc.as_deref()), (Service::Tidal, Some("XX1")));
    }

    #[test]
    fn an_equal_source_that_answered_first_stays() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("a", "A", "Song", 200), hit("b", "A", "Song", 201)], L);
        assert_eq!((m.rows.len(), m.rows[0].hit.id.as_str()), (1, "a"));
    }

    #[test]
    fn the_source_is_the_best_sound_the_account_gets() {
        let both = |tidal: Tier| {
            let mut m = Merged::default();
            m.add(Service::Deezer, vec![coded("d1", "A", "Song", "XX1")], tidal);
            m.add(Service::Tidal, vec![coded("t1", "A", "Song", "XX1")], tidal);
            m.add(Service::YouTube, vec![hit("y1", "A", "Song", 200)], tidal);
            m.rows[0].from
        };
        assert_eq!(both(Tier::Lossless), Service::Tidal);
        assert_eq!(both(Tier::High), Service::Tidal);
        // An account TIDAL streams nothing to plays its row as a match, as Deezer's: the first answer stays.
        assert_eq!(both(Tier::Matched), Service::Deezer);
        assert!(rank(Service::Tidal, Tier::High) < rank(Service::Spotify, Tier::High));
        assert!(rank(Service::AmazonMusic, L) < rank(Service::YouTube, L));
        assert!(rank(Service::YouTube, L) < rank(Service::SoundCloud, L));
    }

    #[test]
    fn next_pages_join_the_list_once_and_a_failed_one_keeps_its_token() {
        let mut m = Merged::default();
        m.add(Service::Deezer, vec![hit("d1", "A", "One", 200)], L);
        m.more_from(Service::Deezer, Some("25".into()));
        m.add(Service::YouTube, vec![hit("y1", "B", "Two", 180)], L);
        m.more_from(Service::YouTube, Some("tok".into()));
        m.add(Service::SoundCloud, vec![hit("s1", "C", "Three", 90)], L);
        m.more_from(Service::SoundCloud, None);
        let mut asked = m.next_pages();
        asked.sort_by_key(|(sv, _)| rank(*sv, L));
        assert_eq!(asked, [(Service::Deezer, "25".to_owned()), (Service::YouTube, "tok".to_owned())]);
        assert!(m.next_pages().is_empty(), "each page is asked once");
        // Deezer's second page holds YouTube's song again and one new; YouTube's page failed.
        m.add(Service::Deezer, vec![hit("d2", "B", "Two", 181), hit("d3", "D", "Four", 240)], L);
        m.more_from(Service::Deezer, None);
        m.more_from(Service::YouTube, Some("tok".into()));
        let ids: Vec<&str> = m.rows.iter().map(|r| r.hit.id.as_str()).collect();
        assert_eq!(ids, ["d1", "d2", "s1", "d3"]);
        assert_eq!(m.rows[1].on, [Service::YouTube, Service::Deezer]);
        assert_eq!(m.next_pages(), [(Service::YouTube, "tok".to_owned())]);
    }

    #[test]
    fn the_top_rows_are_got_ready_once_each() {
        let mut m = Merged::default();
        m.add(Service::YouTube, vec![hit("y1", "A", "One", 200), hit("y2", "B", "Two", 180)], L);
        assert_eq!(m.unreadied(1).len(), 1);
        // A better source of the top song is a new file to get ready; the second row, in reach now, too.
        m.add(Service::Tidal, vec![hit("t1", "A", "One", 200)], L);
        let ready: Vec<(String, Service)> = m.unreadied(2).into_iter().map(|(h, sv)| (h.id, sv)).collect();
        assert_eq!(ready, [("t1".to_owned(), Service::Tidal), ("y2".to_owned(), Service::YouTube)]);
        assert!(m.unreadied(2).is_empty());
    }

    #[test]
    fn only_song_services_are_asked() {
        let asked = sources(&[Service::Tidal, Service::Instagram]);
        assert!(asked.contains(&Service::Tidal) && asked.contains(&Service::YouTube));
        assert!(!asked.contains(&Service::Instagram) && !asked.contains(&Service::Spotify));
    }
}
