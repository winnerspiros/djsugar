//! What the player shows from outside the library: the songs and artists played most right now, what a search
//! finds, an artist's own page, and the artists followed. All of it is asked for on threads of its own and read
//! here as it comes; the pictures come last, each once.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use sugar_net::Hit;
use sugar_net::catalog::{self, Artist, Which};

use crate::state::Art;

/// How many pictures are fetched at once.
const HANDS: usize = 4;
/// The side of the pictures asked for, in pixels: the catalogue names its sizes in the address.
const SIDE: &str = "250x250";

#[derive(Debug)]
enum Got {
    Chart(Vec<Hit>, Vec<Artist>),
    Found(String, Vec<Hit>, Vec<Artist>),
    Page(String, Option<(Artist, Vec<Hit>, Vec<Artist>)>),
    Picture(String, Option<Art>),
}

/// An artist's page: who, their songs most played, and the artists their listeners also hear.
#[derive(Debug, Default)]
pub struct Page {
    pub who: Artist,
    pub top: Vec<Hit>,
    pub near: Vec<Artist>,
    pub loading: bool,
}

#[derive(Debug)]
pub struct Online {
    tx: Sender<Got>,
    rx: Receiver<Got>,
    /// The pictures wanted, for the threads that fetch them.
    wanted: Sender<String>,
    /// The pictures had, by address; nothing for one still on its way or not to be had.
    art: HashMap<String, Option<Art>>,
    pub chart: (Vec<Hit>, Vec<Artist>),
    charted: bool,
    /// The words last searched for, the songs and the artists they found.
    pub found: (String, Vec<Hit>, Vec<Artist>),
    /// The words being searched for now.
    asked: String,
    pub page: Option<Page>,
    pub follows: Vec<Artist>,
    file: Option<PathBuf>,
    /// How many answers are still awaited.
    waiting: usize,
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
            chart: Default::default(),
            charted: false,
            found: Default::default(),
            asked: String::new(),
            page: None,
            follows,
            file,
            waiting: 0,
        }
    }
}

/// The artists followed, as their file keeps them: a line each of number, picture and name.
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
        while let Ok(got) = self.rx.try_recv() {
            self.waiting = self.waiting.saturating_sub(1);
            match got {
                Got::Chart(songs, artists) => {
                    // Nothing came: asked again the next time the page is shown.
                    self.charted = !songs.is_empty() || !artists.is_empty();
                    self.chart = (songs, artists);
                }
                Got::Found(words, songs, artists) if words == self.asked => self.found = (words, songs, artists),
                Got::Found(..) => {}
                Got::Page(id, page) => {
                    if let Some(open) = self.page.as_mut().filter(|p| p.who.id == id) {
                        open.loading = false;
                        if let Some((who, top, near)) = page {
                            (open.who, open.top, open.near) = (who, top, near);
                        }
                    }
                }
                Got::Picture(url, art) => {
                    self.art.insert(url, art);
                }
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
    }

    /// Searches for `words`, unless they are what was last searched for.
    pub fn find(&mut self, words: &str) {
        let words = words.trim().to_owned();
        if words.is_empty() || words == self.asked {
            return;
        }
        self.asked.clone_from(&words);
        self.ask(move || {
            let songs = catalog::search(Which::Deezer, &words, None).map(|p| p.hits).unwrap_or_default();
            let artists = catalog::artists(&words).unwrap_or_default();
            Got::Found(words, songs, artists)
        });
    }

    /// Whether the search for `words` has its answer.
    pub fn found_all(&self, words: &str) -> bool {
        self.found.0 == words.trim()
    }

    /// Opens an artist's page, with what is known of them until the rest comes.
    pub fn open(&mut self, who: Artist) {
        let id = who.id.clone();
        self.page = Some(Page { who, loading: true, ..Page::default() });
        self.ask(move || {
            let page = catalog::artist_page(&id).ok();
            Got::Page(id, page)
        });
    }

    /// The songs of a shelf of [`super::browse`]'s numbering; YouTube's are the hub's to give.
    pub fn songs(&self, shelf: u8) -> &[Hit] {
        match shelf {
            super::browse::CHART => &self.chart.0,
            super::browse::FOUND => &self.found.1,
            super::browse::PAGE => self.page.as_ref().map_or(&[], |p| &p.top),
            _ => &[],
        }
    }

    pub fn artists(&self, shelf: u8) -> &[Artist] {
        match shelf {
            super::browse::CHART => &self.chart.1,
            super::browse::FOUND => &self.found.2,
            super::browse::PAGE => self.page.as_ref().map_or(&[], |p| &p.near),
            _ => &self.follows,
        }
    }

    pub fn follows(&self, id: &str) -> bool {
        self.follows.iter().any(|a| a.id == id)
    }

    /// Follows the artist whose page is open, or stops following them.
    pub fn follow(&mut self) {
        let Some(who) = self.page.as_ref().map(|p| p.who.clone()) else { return };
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
        if let Some(had) = self.art.get(url) {
            return had.clone();
        }
        self.art.insert(url.to_owned(), None);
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
