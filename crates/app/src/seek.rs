//! What a search of every service asks for, and how well each row answers it: names matched through typos
//! and other scripts, the owner's taste, the country's charts and the services' own order, each part shown.

use sugar_net::Hit;
use sugar_net::latin::{bare, same_spelled};

/// What the words ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    Song,
    /// One artist's songs: a card for the artist, the best known songs first.
    Artist(String),
    /// "Artist - Title", or "Title by Artist".
    Pair {
        artist: String,
        title: String,
    },
    Album(String),
    Playlist(String),
    /// A genre or a mood, for songs that are it rather than named it.
    Mood(String),
}

/// Genres and moods asked for by name.
const MOODS: &[&str] = &[
    "chill",
    "happy",
    "sad",
    "party",
    "dance",
    "workout",
    "gym",
    "focus",
    "study",
    "sleep",
    "romantic",
    "love",
    "relax",
    "summer",
    "house",
    "deep house",
    "tech house",
    "techno",
    "trance",
    "hip hop",
    "rap",
    "trap",
    "rock",
    "pop",
    "jazz",
    "lounge",
    "edm",
    "laiko",
    "rebetiko",
    "entechno",
    "zeibekiko",
    "greek",
    "dnb",
    "drum and bass",
    "dubstep",
    "reggaeton",
    "latin",
    "classical",
    "ambient",
    "lofi",
    "lo fi",
    "metal",
    "indie",
    "soul",
    "funk",
    "disco",
    "rnb",
    "r b",
    "afro house",
    "melodic techno",
    "80s",
    "90s",
    "2000s",
    "christmas",
];

/// The words' intent: marked words first ("album", "playlist", a dash, "by"), then a mood by name, then one
/// of `artists` (names known from the library, the taste and the rows) named on its own.
pub fn intent(q: &str, artists: &[&str]) -> Intent {
    let q = q.trim();
    let low = q.to_lowercase();
    let words: Vec<&str> = low.split_whitespace().collect();
    let rest = |drop: &[&str]| words.iter().filter(|w| !drop.contains(w)).copied().collect::<Vec<_>>().join(" ");
    let marked = |set: &[&str]| words.len() > 1 && words.iter().any(|w| set.contains(w));
    if marked(&["album", "ep", "lp"]) {
        return Intent::Album(rest(&["album", "ep", "lp"]));
    }
    if marked(&["playlist", "mix", "radio", "mixtape"]) {
        return Intent::Playlist(rest(&["playlist", "mix", "radio", "mixtape"]));
    }
    for dash in [" - ", " \u{2013} ", " \u{2014} "] {
        if let Some((a, t)) = q.split_once(dash).filter(|(a, t)| !a.trim().is_empty() && !t.trim().is_empty()) {
            return Intent::Pair { artist: a.trim().to_owned(), title: t.trim().to_owned() };
        }
    }
    if let Some(i) = low.find(" by ").filter(|&i| i > 0 && i + 4 < low.len()) {
        return Intent::Pair { artist: q[i + 4..].trim().to_owned(), title: q[..i].trim().to_owned() };
    }
    let mood = rest(&["music", "songs", "hits", "best", "of", "the"]);
    let folded = plain_words(&mood);
    if MOODS.iter().any(|m| plain_words(m) == folded) {
        return Intent::Mood(mood);
    }
    match artists.iter().map(|a| (*a, like(q, a))).max_by(|x, y| x.1.total_cmp(&y.1)) {
        Some((a, l)) if l >= 0.85 => Intent::Artist(a.to_owned()),
        _ => Intent::Song,
    }
}

fn plain_words(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Letters changed, added, dropped or two side by side swapped to make `a` into `b` (Damerau-Levenshtein,
/// each letter edited once).
pub fn distance(a: &[char], b: &[char]) -> usize {
    let w = b.len() + 1;
    let mut d: Vec<usize> = vec![0; (a.len() + 1) * w];
    for (i, row) in d.chunks_mut(w).enumerate() {
        row[0] = i;
    }
    for (j, x) in d.iter_mut().take(w).enumerate() {
        *x = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[(i - 1) * w + j] + 1).min(d[i * w + j - 1] + 1).min(d[(i - 1) * w + j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[(i - 2) * w + j - 2] + 1);
            }
            d[i * w + j] = v;
        }
    }
    d[a.len() * w + b.len()]
}

/// The share of letter triples two names have in common, padded at the ends (0 to 1).
pub fn trigrams(a: &str, b: &str) -> f32 {
    let grams = |s: &str| {
        let c: Vec<char> = format!("  {s} ").chars().collect();
        let mut g: Vec<[char; 3]> = c.windows(3).map(|w| [w[0], w[1], w[2]]).collect();
        g.sort_unstable();
        g.dedup();
        g
    };
    let (x, y) = (grams(a), grams(b));
    let both = x.iter().filter(|g| y.binary_search(g).is_ok()).count();
    let either = x.len() + y.len() - both;
    if either == 0 { 0.0 } else { both as f32 / either as f32 }
}

/// How alike two names are, 0 to 1, in Latin letters whatever their script: 1 the same, 0.9 one spelling of the
/// other (Greeklish, Georgian's Latin forms), else the better of edits and shared triples.
pub fn like(a: &str, b: &str) -> f32 {
    let (x, y) = (bare(a), bare(b));
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    if x == y {
        return 1.0;
    }
    let (cx, cy): (Vec<char>, Vec<char>) = (x.chars().collect(), y.chars().collect());
    let (short, long) = (cx.len().min(cy.len()), cx.len().max(cy.len()));
    let spelled: f32 = if short * 10 >= long * 7 && same_spelled(a, b) { 0.9 } else { 0.0 };
    let edits = 1.0 - distance(&cx, &cy) as f32 / long as f32;
    spelled.max(edits).max(trigrams(&x, &y))
}

/// How well each of the words is met by some word of `name`, on average.
fn words_met(q: &str, name: &str) -> f32 {
    let theirs: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let ours: Vec<&str> = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if ours.is_empty() || theirs.is_empty() {
        return 0.0;
    }
    let met = |w: &str| theirs.iter().map(|t| like(w, t)).fold(0.0, f32::max);
    ours.iter().map(|w| met(w)).sum::<f32>() / ours.len() as f32
}

/// How well a row answers the words, as the intent reads them.
pub fn fit(q: &str, intent: &Intent, h: &Hit) -> f32 {
    let artist = crate::every::first_artist(&h.artist);
    let title = crate::every::title(h);
    match intent {
        Intent::Pair { artist: a, title: t } => {
            (like(a, artist).max(words_met(a, &h.artist)) + like(t, &title).max(words_met(t, &title))) * 0.5
        }
        Intent::Artist(a) => like(a, artist).max(like(q, artist)),
        _ => {
            let whole = format!("{artist} {title}");
            like(q, &title).max(like(q, artist)).max(like(q, &whole)).max(words_met(q, &whole))
        }
    }
}

/// What the owner's listening says of one row: each 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    /// Liked or kept as a favourite on a signed-in service.
    pub liked: f32,
    /// Played here or on a service, faded by age.
    pub played: f32,
    /// Among Flow's picks to come.
    pub flow: f32,
    /// How much its artist is heard.
    pub artist: f32,
    /// Its place in the country's charts.
    pub local: f32,
}

/// How far a row answers the words: a better tier always goes first, whatever the taste says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// Named neither in its title nor its artist: the services' filler.
    #[default]
    Other,
    /// Goes with the best match: its artist, its radio.
    Related,
    Partial,
    /// Its title or artist is the words, give or take typos and script.
    Near,
}

impl Tier {
    /// The tier a fit earns; a row that fits little is still related when `related`.
    pub fn of(fit: f32, related: bool) -> Self {
        match fit {
            f if f >= 0.85 => Tier::Near,
            f if f >= 0.5 => Tier::Partial,
            _ if related => Tier::Related,
            _ => Tier::Other,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Tier::Near => "near",
            Tier::Partial => "partial",
            Tier::Related => "related",
            Tier::Other => "other",
        }
    }
}

/// One row's score, by part, for showing why it stands where it does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Why {
    /// How far it answers the words, above all else: see [`Tier`].
    pub tier: Tier,
    pub fit: f32,
    pub heard: Heard,
    /// The services' own order: 1 for a first answer, less further down.
    pub order: f32,
}

impl Why {
    /// The weights: the words first, then taste, the country, the services.
    const PARTS: [(&str, f32); 7] = [
        ("match", 4.0),
        ("liked", 2.0),
        ("played", 1.5),
        ("flow", 1.0),
        ("artist", 0.8),
        ("charts", 1.0),
        ("order", 1.2),
    ];

    fn values(&self) -> [f32; 7] {
        let h = self.heard;
        // A row far from the words gains little from taste: a liked song is not a typo's answer.
        let near = self.fit.clamp(0.0, 1.0).powi(2);
        let t = |v: f32| v.clamp(0.0, 1.0) * near;
        [self.fit, t(h.liked), t(h.played), t(h.flow), t(h.artist), t(h.local), self.order]
    }

    pub fn score(&self) -> f32 {
        self.values().iter().zip(Self::PARTS).map(|(v, (_, w))| v * w).sum()
    }

    /// The parts that count, as "match 3.6 + liked 2.0 = 5.6".
    pub fn explain(&self) -> String {
        let parts: Vec<String> = (self.values().iter().zip(Self::PARTS))
            .filter(|(v, _)| **v > 0.005)
            .map(|(v, (n, w))| format!("{n} {:.1}", v * w))
            .collect();
        format!("{}: {} = {:.1}", self.tier.name(), parts.join(" + "), self.score())
    }
}

/// A name close to the words but not them, from `names` (the services' rows, the library, the taste), when no
/// row answers the words well: "Did you mean".
pub fn meant<'a>(q: &str, names: impl IntoIterator<Item = &'a str>, best_fit: f32) -> Option<String> {
    let q = q.trim();
    if best_fit >= 0.95 || bare(q).chars().count() < 3 {
        return None;
    }
    let (name, l) = names
        .into_iter()
        .filter(|n| bare(n) != bare(q) && !n.trim().is_empty())
        .map(|n| (n, like(q, n)))
        .max_by(|x, y| x.1.total_cmp(&y.1))?;
    (l >= 0.7 && l > best_fit).then(|| name.trim().to_owned())
}

/// A shelf of the page shown before anything is typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shelf {
    Favourites,
    Recent,
    ForYou,
}

impl Shelf {
    pub const fn title(self) -> &'static str {
        match self {
            Shelf::Favourites => "FAVOURITES",
            Shelf::Recent => "PLAYED LATELY",
            Shelf::ForYou => "FOR YOU",
        }
    }
}

/// The page before anything is typed: up to `n` songs a shelf as "Artist - Title" to search, each song once,
/// on the first shelf that has it.
pub fn home(shelves: [(Shelf, Vec<(String, String)>); 3], n: usize) -> Vec<(Shelf, String)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (shelf, songs) in shelves {
        let fresh = songs.into_iter().filter(|(a, t)| !a.trim().is_empty() && !t.trim().is_empty());
        let fresh = fresh.filter(|(a, t)| seen.insert(crate::flow::audience::norm(a, t)));
        out.extend(fresh.take(n).map(|(a, t)| (shelf, format!("{} - {}", a.trim(), t.trim()))));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(artist: &str, title: &str) -> Hit {
        Hit { id: format!("{artist}/{title}"), artist: artist.into(), title: title.into(), ..Default::default() }
    }

    #[test]
    fn marked_words_and_dashes_tell_the_intent() {
        assert_eq!(
            intent("Fred again.. - Delilah", &[]),
            Intent::Pair { artist: "Fred again..".into(), title: "Delilah".into() }
        );
        assert_eq!(
            intent("Delilah by Fred again..", &[]),
            Intent::Pair { artist: "Fred again..".into(), title: "Delilah".into() }
        );
        assert_eq!(intent("Random Access Memories album", &[]), Intent::Album("random access memories".into()));
        assert_eq!(intent("summer playlist", &[]), Intent::Playlist("summer".into()));
        assert_eq!(intent("Deep House", &[]), Intent::Mood("deep house".into()));
        assert_eq!(intent("laiko songs", &[]), Intent::Mood("laiko".into()));
        assert_eq!(intent("Delilah", &[]), Intent::Song);
    }

    #[test]
    fn an_artist_named_alone_is_an_artist_even_misspelled_or_in_greek() {
        let known = ["Peggy Gou", "Αντώνης Ρέμος", "Daft Punk"];
        assert_eq!(intent("peggy gou", &known), Intent::Artist("Peggy Gou".into()));
        assert_eq!(intent("pegy gou", &known), Intent::Artist("Peggy Gou".into()));
        assert_eq!(intent("antonis remos", &known), Intent::Artist("Αντώνης Ρέμος".into()));
        assert_eq!(intent("one more time", &known), Intent::Song);
    }

    #[test]
    fn edits_count_a_swap_as_one() {
        let c = |s: &str| s.chars().collect::<Vec<_>>();
        assert_eq!(distance(&c("daft"), &c("dfat")), 1);
        assert_eq!(distance(&c("kitten"), &c("sitting")), 3);
        assert_eq!(distance(&c(""), &c("abc")), 3);
        assert!(trigrams("madonna", "madona") > 0.5);
        assert!(trigrams("madonna", "metallica") < 0.2);
    }

    #[test]
    fn names_meet_through_typos_and_scripts() {
        assert!((like("Daft Punk", "daft punk") - 1.0).abs() < 1e-6);
        assert!(like("dafr punk", "Daft Punk") > 0.8);
        assert!(like("Σάκης Ρουβάς", "Sakis Rouvas") > 0.85);
        assert!(like("Мумий Тролль", "Mumiy Troll") > 0.8);
        assert!(like("Kvelaperi", "ქველაფერი") > 0.8);
        assert!(like("Daft Punk", "Metallica") < 0.3);
    }

    #[test]
    fn a_row_fits_as_the_intent_reads_the_words() {
        let pair = intent("Daft Punk - One More Time", &[]);
        let right = fit("Daft Punk - One More Time", &pair, &hit("Daft Punk", "One More Time (Official Video)"));
        let wrong = fit("Daft Punk - One More Time", &pair, &hit("Daft Punk", "Get Lucky"));
        assert!(right > 0.95 && wrong < right - 0.3, "{right} {wrong}");
        let typo = fit(&"one more time".replace("or", "ro"), &Intent::Song, &hit("Daft Punk", "One More Time"));
        assert!(typo > 0.8, "{typo}");
    }

    #[test]
    fn tiers_go_by_fit_and_taste_only_orders_within_one() {
        assert_eq!(
            [0.9, 0.6, 0.1, 0.1].map(|f| Tier::of(f, f < 0.2 && f > 0.0)),
            [Tier::Near, Tier::Partial, Tier::Related, Tier::Related]
        );
        assert_eq!(Tier::of(0.1, false), Tier::Other);
        assert!(Tier::Near > Tier::Partial && Tier::Partial > Tier::Related && Tier::Related > Tier::Other);
        let liked = Heard { liked: 1.0, played: 1.0, ..Default::default() };
        let mine = Why { tier: Tier::Near, fit: 0.9, heard: liked, order: 0.5 };
        let first = Why { tier: Tier::Near, fit: 0.9, heard: Heard::default(), order: 1.0 };
        let off = Why { fit: 0.2, heard: liked, order: 0.5, ..Default::default() };
        assert!(mine.score() > first.score());
        assert!(off.score() < first.score());
        assert_eq!(first.explain(), "near: match 3.6 + order 1.2 = 4.8");
        assert!(mine.explain().contains("liked 1.6"), "{}", mine.explain());
    }

    #[test]
    fn did_you_mean_offers_a_near_name_when_no_row_is_close() {
        let names = ["Daft Punk", "Dua Lipa", "Disclosure"];
        assert_eq!(meant("dafr pnuk", names, 0.5), Some("Daft Punk".into()));
        assert_eq!(meant("daft punk", names, 1.0), None);
        assert_eq!(meant("zzzzzz", names, 0.1), None);
        assert_eq!(meant("Ρέμος", ["Remos"], 0.4), None, "a spelling of the same is not a correction");
    }

    #[test]
    fn home_shelves_hold_each_song_once() {
        let s = |a: &str, t: &str| (a.to_owned(), t.to_owned());
        let page = home(
            [
                (Shelf::Favourites, vec![s("Peggy Gou", "Nanana"), s("", "No artist")]),
                (Shelf::Recent, vec![s("Peggy Gou", "Nanana"), s("Bicep", "Glue")]),
                (Shelf::ForYou, vec![s("Bicep", "Glue"), s("Ross From Friends", "Talk To Me You'll Understand")]),
            ],
            5,
        );
        let want = [
            (Shelf::Favourites, "Peggy Gou - Nanana"),
            (Shelf::Recent, "Bicep - Glue"),
            (Shelf::ForYou, "Ross From Friends - Talk To Me You'll Understand"),
        ];
        assert_eq!(page, want.map(|(s, q)| (s, q.to_owned())));
    }
}
