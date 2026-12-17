//! What the player shows from outside the library: the songs and artists played most right now, what a search
//! finds in every service a page at a time, artists' and albums' own pages, and the artists followed. All of it is asked for on threads of its own and read
//! here as it comes; the pictures come last, each once.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use sugar_net::Hit;
use sugar_net::catalog::{self, Album, Artist, ArtistPage, Chart};

use crate::hub::{Search, Service};
use crate::state::Art;

/// How many pictures are fetched at once.
const HANDS: usize = 4;
/// The side of the pictures asked for, in pixels: the catalogue names its sizes in the address.
const SIDE: &str = "250x250";
/// The services a search asks, a page of each at a time, in the order their songs are dealt out.
const SOURCES: [Service; 4] = [Service::Deezer, Service::YouTube, Service::SoundCloud, Service::Audius];
/// Longer than this is a mix or a talk, not a song.
const LONGEST: u32 = 20 * 60;

#[derive(Debug)]
enum Got {
    Chart(Chart, Vec<Artist>),
    Local((String, Chart, Vec<Hit>)),
    /// Songs picked for one who plays the artists named.
    Picks(Vec<String>, Vec<Hit>),
    Artists(String, Vec<Artist>),
    Albums(String, Vec<Album>),
    /// For the words, a page from each source asked: which, and the page or nothing when it failed.
    Songs(String, Vec<(usize, Option<crate::hub::Page>)>),
    /// A page's songs and the rest, by the page's key.
    Page(String, Option<ArtistPage>),
    Picture(String, Option<Art>),
}

/// An artist's page, or an album's: who made it, the songs, what they put out, and those like them.
#[derive(Debug, Default)]
pub struct Page {
    pub who: Artist,
    /// The album it is the page of; none on an artist's.
    pub album: Option<Album>,
    pub top: Vec<Hit>,
    pub albums: Vec<Album>,
    pub near: Vec<Artist>,
    pub loading: bool,
    /// How far down it was scrolled when another was opened over it.
    pub at: f32,
    /// The account a page of one of its lists is of: its songs come from that service.
    pub service: Option<Service>,
    /// Its rows are the account's playlists, each opening its own page.
    pub playlists: bool,
}

impl Page {
    fn key(&self) -> String {
        self.album.as_ref().map_or_else(|| format!("a{}", self.who.id), |a| format!("r{}", a.id))
    }
}

/// What a search found: the songs from all sources dealt out in turn, which source each is from, the artists,
/// and where each source's next page starts.
#[derive(Debug, Default)]
pub struct Found {
    pub words: String,
    pub songs: Vec<Hit>,
    pub from: Vec<Service>,
    pub artists: Vec<Artist>,
    /// The albums, asked for only by [`Online::albums`].
    pub albums: Vec<Album>,
    /// Each source's next page: where it starts, or `None` once the source has no more.
    next: Vec<Option<Option<String>>>,
    seen: std::collections::HashSet<String>,
    /// Whether a page is on its way, and whether any has come.
    pub getting: bool,
    pub any: bool,
}

impl Found {
    pub fn more(&self) -> bool {
        self.next.iter().any(Option::is_some)
    }
}

pub struct Online {
    tx: Sender<Got>,
    rx: Receiver<Got>,
    /// The pictures wanted, for the threads that fetch them.
    wanted: Sender<String>,
    /// The pictures had, by address; nothing for one still on its way or not to be had.
    /// Each picture, none while on its way, and the frame it was last asked for.
    art: HashMap<String, (Option<Art>, u64)>,
    frame: u64,
    pub chart: (Chart, Vec<Artist>),
    charted: bool,
    /// Where the phone is, what is played most there, and what of that came out lately.
    pub local: (String, Chart, Vec<Hit>),
    local_asked: bool,
    /// Songs picked for the listener from what is streamed, and the artists they were picked for.
    pub picks: (Vec<String>, Vec<Hit>),
    pub found: Found,
    search: Option<Search>,
    /// The pages opened, the one shown last.
    pub pages: Vec<Page>,
    pub follows: Vec<Artist>,
    file: Option<PathBuf>,
    /// How many answers are still awaited.
    waiting: usize,
}

impl std::fmt::Debug for Online {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Online").field("found", &self.found).field("pages", &self.pages.len()).finish_non_exhaustive()
    }
}

impl Default for Online {
    fn default() -> Self {
        let (tx, rx) = channel();
        let (wanted, wants) = channel::<String>();
        let wants = Arc::new(Mutex::new(wants));
        for _ in 0..HANDS {
            let (wants, tx) = (wants.clone(), tx.clone());
            let fetch = move || {
                loop {
                    let Ok(url) = wants.lock().map_err(drop).and_then(|w| w.recv().map_err(drop)) else { return };
                    let art = sugar_net::http::picture(&url.replace("500x500", SIDE))
                        .ok()
                        .and_then(|bytes| djsugar_engine::cover::decode(&bytes, sugar_ui::CELL as u32))
                        .and_then(|c| Art::square(&url, &c, sugar_ui::CELL));
                    if tx.send(Got::Picture(url, art)).is_err() {
                        return;
                    }
                }
            };
            let _ = std::thread::Builder::new().name("pictures".into()).spawn(fetch);
        }
        let file = crate::store::dir().map(|d| d.join("follows"));
        let follows = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| read(&t)).unwrap_or_default();
        Self {
            tx,
            rx,
            wanted,
            art: HashMap::new(),
            frame: 0,
            chart: Default::default(),
            charted: false,
            local: Default::default(),
            local_asked: false,
            picks: Default::default(),
            found: Found::default(),
            search: None,
            pages: Vec::new(),
            follows,
            file,
            waiting: 0,
        }
    }
}

/// The artists followed, as their file keeps them: a line each of number, picture and name.
/// A song by its title and who made it, as one name to tell it by.
pub fn named(title: &str, artist: &str) -> String {
    let first = crate::library::credits(artist).next().unwrap_or_default();
    format!("{}\n{}", crate::library::fold(title), crate::library::fold(first))
}

fn read(text: &str) -> Vec<Artist> {
    text.lines()
        .filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            let (id, art, name) = (parts.next()?, parts.next()?, parts.next()?);
            Some(Artist { id: id.into(), name: name.into(), art: art.into(), fans: 0 })
        })
        .collect()
}

fn written(follows: &[Artist]) -> String {
    follows.iter().map(|a| format!("{}\t{}\t{}\n", a.id, a.art, a.name)).collect()
}

impl Online {
    fn ask(&mut self, what: impl FnOnce() -> Got + Send + 'static) {
        self.waiting += 1;
        let tx = self.tx.clone();
        std::thread::spawn(move || drop(tx.send(what())));
    }

    /// Whether anything asked for has yet to come.
    pub fn waiting(&self) -> bool {
        self.waiting > 0
    }

    /// Takes in what has come since last asked.
    pub fn poll(&mut self) {
        self.frame += 1;
        while let Ok(got) = self.rx.try_recv() {
            self.waiting = self.waiting.saturating_sub(1);
            match got {
                Got::Chart(songs, artists) => {
                    // Nothing came: asked again the next time the page is shown.
                    self.charted = !songs.songs.is_empty() || !artists.is_empty();
                    self.chart = (songs, artists);
                }
                Got::Local(local) => {
                    self.local_asked = !local.1.songs.is_empty();
                    self.local = local;
                }
                // Nothing came: what was picked before stays.
                Got::Picks(_, songs) if songs.is_empty() => {}
                Got::Picks(seeds, songs) => self.picks = (seeds, songs),
                Got::Artists(words, artists) if words == self.found.words => self.found.artists = artists,
                Got::Songs(words, pages) if words == self.found.words => self.dealt(pages),
                Got::Albums(words, albums) if words == self.found.words => self.found.albums = albums,
                Got::Artists(..) | Got::Albums(..) | Got::Songs(..) => {}
                Got::Page(key, got) => {
                    if let Some(open) = self.pages.iter_mut().find(|p| p.key() == key) {
                        open.loading = false;
                        if let Some(got) = got {
                            if open.album.is_none() {
                                open.who = got.who;
                            }
                            (open.top, open.albums, open.near) = (got.top, got.albums, got.near);
                        }
                    }
                }
                Got::Picture(url, art) => {
                    self.art.insert(url, (art, self.frame));
                }
            }
        }
    }

    /// Deals out the songs of a page from each source in turn, leaving out those already there.
    fn dealt(&mut self, pages: Vec<(usize, Option<crate::hub::Page>)>) {
        let f = &mut self.found;
        f.getting = false;
        f.any = true;
        let mut each: Vec<(usize, std::vec::IntoIter<Hit>)> = Vec::new();
        for (n, page) in pages {
            let page = page.unwrap_or_default();
            f.next[n] = page.more.filter(|_| !page.hits.is_empty()).map(Some);
            each.push((n, page.hits.into_iter()));
        }
        loop {
            let mut dealt = false;
            for (n, hits) in &mut each {
                let Some(h) = hits.next() else { continue };
                dealt = true;
                let name = format!("{}\n{}", h.title.to_lowercase(), h.artist.to_lowercase());
                if h.seconds <= LONGEST && f.seen.insert(name) {
                    f.songs.push(h);
                    f.from.push(SOURCES[*n]);
                }
            }
            if !dealt {
                break;
            }
        }
    }

    /// Asks for what is played most right now, once.
    pub fn chart(&mut self) {
        if !std::mem::replace(&mut self.charted, true) {
            self.ask(|| {
                let (songs, artists) = catalog::chart().unwrap_or_default();
                Got::Chart(songs, artists)
            });
        }
        if !std::mem::replace(&mut self.local_asked, true) {
            self.ask(|| Got::Local(catalog::local_chart().unwrap_or_default()));
        }
    }

    /// Asks for songs picked for one who plays `artists`, unless those shown were picked for them; `owned` gives
    /// the songs the library has, each as [`named`], which are not ones to pick.
    pub fn pick(&mut self, artists: Vec<String>, owned: impl FnOnce() -> std::collections::HashSet<String>) {
        if artists.is_empty() || self.picks.0 == artists {
            return;
        }
        let owned = owned();
        self.ask(move || {
            let mut songs = catalog::picks(&artists, 36);
            songs.retain(|h| !owned.contains(&named(&h.title, &h.artist)));
            Got::Picks(artists, songs)
        });
    }

    /// The albums of a shelf of [`super::browse`]'s numbering: those played most in the country, or anywhere.
    pub fn records(&self, shelf: u8) -> &[Album] {
        match shelf {
            super::browse::LOCAL => &self.local.1.albums,
            super::browse::CHART => &self.chart.0.albums,
            super::browse::FOUND => &self.found.albums,
            _ => &[],
        }
    }

    /// Opens the page of the album `n` of a shelf's.
    pub fn open_record(&mut self, shelf: u8, n: usize, from: f32) {
        let Some(album) = self.records(shelf).get(n).cloned() else { return };
        let who = Artist { name: album.artist.clone(), ..Artist::default() };
        let service = catalog::of_apple(&album.id).then_some(Service::AppleMusic);
        let page = Page { who, album: Some(album), loading: true, service, ..Page::default() };
        let key = page.key();
        let (id, art) = page.album.as_ref().map(|a| (a.id.clone(), a.art.clone())).unwrap_or_default();
        self.over(page, from);
        self.ask(move || {
            let top = catalog::album_songs(&id, &art).ok();
            Got::Page(key, top.map(|top| ArtistPage { top, ..ArtistPage::default() }))
        });
    }

    /// Searches every service for `words`, unless they are what was last searched for.
    pub fn find(&mut self, words: &str, search: Search) {
        let words = words.trim().to_owned();
        if words.is_empty() || words == self.found.words {
            return;
        }
        self.found = Found { words: words.clone(), next: vec![Some(None); SOURCES.len()], ..Found::default() };
        self.search = Some(search);
        self.ask(move || {
            let artists = catalog::artists(&words).unwrap_or_default();
            Got::Artists(words, artists)
        });
        self.more();
    }

    /// Asks for the albums the words last searched for name.
    pub fn albums(&mut self) {
        let words = self.found.words.clone();
        if !words.is_empty() {
            self.ask(move || {
                let albums = catalog::albums(&words).unwrap_or_default();
                Got::Albums(words, albums)
            });
        }
    }

    /// Forgets what was found, so the same words are asked for again.
    pub fn forget(&mut self) {
        self.found = Found::default();
    }

    /// Asks each service that has more for its next page of what was searched for.
    pub fn more(&mut self) {
        let Some(search) = self.search.clone() else { return };
        if self.found.getting || !self.found.more() {
            return;
        }
        self.found.getting = true;
        let words = self.found.words.clone();
        let asks: Vec<(usize, Option<String>)> =
            self.found.next.iter().enumerate().filter_map(|(n, at)| Some((n, at.clone()?))).collect();
        self.ask(move || {
            let pages = std::thread::scope(|scope| {
                let asking: Vec<_> = asks
                    .iter()
                    .map(|(n, at)| {
                        let (search, words) = (&search, &words);
                        (*n, scope.spawn(move || search(SOURCES[*n], words, at.as_deref())))
                    })
                    .collect();
                asking.into_iter().map(|(n, a)| (n, a.join().ok().and_then(Result::ok))).collect()
            });
            Got::Songs(words, pages)
        });
    }

    /// The page shown, if one is open.
    pub fn page(&self) -> Option<&Page> {
        self.pages.last()
    }

    /// Opens an artist's page over what is shown, with what is known of them until the rest comes.
    pub fn open(&mut self, who: Artist, from: f32) {
        let page = Page { who, loading: true, ..Page::default() };
        let (id, key) = (page.who.id.clone(), page.key());
        self.over(page, from);
        self.ask(move || Got::Page(key, catalog::artist_page(&id).ok()));
    }

    /// Opens the page of the artist called `name`, found by that name: theirs whose name it is whole, or
    /// failing that the first it finds.
    pub fn open_named(&mut self, name: String, from: f32) {
        let page = Page {
            who: Artist { id: format!("named {name}"), name, ..Artist::default() },
            loading: true,
            ..Page::default()
        };
        let (name, key) = (page.who.name.clone(), page.key());
        self.over(page, from);
        self.ask(move || {
            let found = catalog::artists(&name).unwrap_or_default();
            let whole = found.iter().find(|a| a.name.eq_ignore_ascii_case(&name));
            let who = whole.or(found.first()).map(|a| a.id.clone());
            Got::Page(key, who.and_then(|id| catalog::artist_page(&id).ok()))
        });
    }

    /// Opens the page of the album `n` of the page shown.
    pub fn open_album(&mut self, n: usize, from: f32) {
        let Some((who, album)) = self.page().and_then(|p| Some((p.who.clone(), p.albums.get(n)?.clone()))) else {
            return;
        };
        let page = Page { who, album: Some(album), loading: true, ..Page::default() };
        let key = page.key();
        let (id, art) = page.album.as_ref().map(|a| (a.id.clone(), a.art.clone())).unwrap_or_default();
        self.over(page, from);
        self.ask(move || {
            let top = catalog::album_songs(&id, &art).ok();
            Got::Page(key, top.map(|top| ArtistPage { top, ..ArtistPage::default() }))
        });
    }

    /// Opens a page of an account's list: `title` over what `ask` brings.
    pub fn open_list(
        &mut self,
        title: &str,
        sv: Service,
        playlists: bool,
        ask: impl FnOnce() -> Option<Vec<Hit>> + Send + 'static,
        from: f32,
    ) {
        let album = Album { id: format!("{}:{title}", sv.name()), title: title.to_owned(), ..Album::default() };
        let who = Artist { name: sv.title().to_owned(), ..Artist::default() };
        let page = Page { who, album: Some(album), loading: true, service: Some(sv), playlists, ..Page::default() };
        let key = page.key();
        self.over(page, from);
        self.ask(move || Got::Page(key, ask().map(|top| ArtistPage { top, ..ArtistPage::default() })));
    }

    fn over(&mut self, page: Page, from: f32) {
        if let Some(shown) = self.pages.last_mut() {
            shown.at = from;
        }
        self.pages.push(page);
    }

    /// Goes back from the page shown; returns how far down the one under it was, if there is one.
    pub fn back(&mut self) -> Option<f32> {
        self.pages.pop();
        self.pages.last().map(|p| p.at)
    }

    /// The songs of a shelf of [`super::browse`]'s numbering.
    pub fn songs(&self, shelf: u8) -> &[Hit] {
        match shelf {
            super::browse::CHART => &self.chart.0.songs,
            super::browse::LOCAL => &self.local.1.songs,
            super::browse::PICKS => &self.picks.1,
            super::browse::NEW => &self.local.2,
            super::browse::FOUND => &self.found.songs,
            super::browse::PAGE => self.page().map_or(&[], |p| &p.top),
            _ => &[],
        }
    }

    /// Where a shelf's song `n` is to be got from.
    pub fn from(&self, shelf: u8, n: usize) -> Service {
        match shelf {
            super::browse::FOUND => self.found.from.get(n).copied().unwrap_or(Service::Deezer),
            super::browse::LOCAL | super::browse::NEW => Service::AppleMusic,
            super::browse::PAGE => self.page().and_then(|p| p.service).unwrap_or(Service::Deezer),
            _ => Service::Deezer,
        }
    }

    pub fn artists(&self, shelf: u8) -> &[Artist] {
        match shelf {
            super::browse::CHART => &self.chart.1,
            super::browse::FOUND => &self.found.artists,
            super::browse::PAGE => self.page().map_or(&[], |p| &p.near),
            _ => &self.follows,
        }
    }

    pub fn follows(&self, id: &str) -> bool {
        self.follows.iter().any(|a| a.id == id)
    }

    /// Follows the artist whose page is open, or stops following them.
    pub fn follow(&mut self) {
        let Some(who) = self.page().map(|p| p.who.clone()) else { return };
        match self.follows.iter().position(|a| a.id == who.id) {
            Some(n) => drop(self.follows.remove(n)),
            None => self.follows.insert(0, who),
        }
        if let Some(f) = &self.file {
            let _ = std::fs::write(f, written(&self.follows));
        }
    }

    /// The picture at `url`, once it has come; the first asking sends for it.
    pub fn art(&mut self, url: &str) -> Option<Art> {
        if url.is_empty() {
            return None;
        }
        if let Some(had) = self.art.get_mut(url) {
            had.1 = self.frame;
            return had.0.clone();
        }
        // More than a few screens of pictures are not kept: those out of sight go, to be fetched again if seen.
        const KEPT: usize = 128;
        if self.art.len() >= KEPT {
            let frame = self.frame;
            self.art.retain(|_, (a, seen)| a.is_none() || frame - *seen < 2);
        }
        self.art.insert(url.to_owned(), (None, self.frame));
        self.waiting += usize::from(self.wanted.send(url.to_owned()).is_ok());
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_are_kept_as_written() {
        let a = Artist { id: "27".into(), name: "Daft\tPunk".into(), art: "https://x/a.jpg".into(), fans: 9 };
        let b = Artist { id: "3".into(), name: "Air".into(), art: String::new(), fans: 0 };
        let back = read(&written(&[a.clone(), b.clone()]));
        assert_eq!(back, [Artist { fans: 0, ..a }, b]);
        assert!(read("no tabs here\n").is_empty());
    }
}
