//! The player's related songs by song, and Home's picks, kept across launches in one small file: written off
//! the screen's thread whenever they change, read on a thread at the first frame, so the first screen after a
//! launch has songs at once while new ones are asked behind it.

use std::sync::mpsc::{Receiver, channel};

use sugar_net::Hit;

/// What the file holds: songs like each song, the oldest first; and Home's picks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    pub related: Vec<(String, Vec<Hit>)>,
    pub picks: Vec<Hit>,
}

/// How many songs like each one are kept on the file: those past it are seldom reached.
const PER_SONG: usize = 20;

fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

fn hit_line(out: &mut String, h: &Hit) {
    let (id, title, artist, art) = (clean(&h.id), clean(&h.title), clean(&h.artist), clean(&h.art));
    out.push_str(&format!("\t{id}\t{title}\t{artist}\t{}\t{art}\n", h.seconds));
}

/// The lists as the file has them: a line for each song (`S`, artist, title) or for the picks (`P`), each
/// followed by its songs, one a line led by a tab.
pub fn written(l: &Lists) -> String {
    let mut out = String::new();
    for (key, hits) in l.related.iter().filter(|r| !r.1.is_empty()) {
        let (artist, title) = key.split_once('\n').unwrap_or(("", key));
        out.push_str(&format!("S\t{}\t{}\n", clean(artist), clean(title)));
        hits.iter().take(PER_SONG).for_each(|h| hit_line(&mut out, h));
    }
    out.push_str("P\n");
    l.picks.iter().for_each(|h| hit_line(&mut out, h));
    out
}

/// The lists from the file's text; lines it cannot read are passed over.
pub fn read(text: &str) -> Lists {
    let mut l = Lists::default();
    let mut picks = false;
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["S", artist, title] => {
                picks = false;
                l.related.push((format!("{artist}\n{title}"), Vec::new()));
            }
            ["P"] => picks = true,
            ["", id, title, artist, secs, art] => {
                let h = Hit {
                    id: (*id).into(),
                    title: (*title).into(),
                    artist: (*artist).into(),
                    seconds: secs.parse().unwrap_or(0),
                    art: (*art).into(),
                    isrc: None,
                };
                match l.related.last_mut() {
                    _ if picks => l.picks.push(h),
                    Some(r) => r.1.push(h),
                    None => {}
                }
            }
            _ => {}
        }
    }
    // Empty lists were failed asks written by older versions: dropped, so those songs are asked again.
    l.related.retain(|r| !r.1.is_empty());
    l
}

/// The file kept, read once and written as the lists change.
#[derive(Debug, Default)]
pub struct Kept {
    reading: Option<Receiver<Lists>>,
    asked: bool,
    /// What was last written, told by how many lists and the newest's song, so unchanged lists are not written.
    wrote: (usize, String, usize),
}

fn file() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("related"))
}

impl Kept {
    /// Starts reading the file on a thread, once; then hands over what it read, once.
    pub fn take(&mut self) -> Option<Lists> {
        if !std::mem::replace(&mut self.asked, true) {
            let path = file()?;
            let (tx, rx) = channel();
            self.reading = Some(rx);
            std::thread::spawn(move || {
                let began = std::time::Instant::now();
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let l = read(&text);
                crate::log::note(&format!(
                    "kept related songs read: {} songs and {} picks, {} bytes in {} ms",
                    l.related.len(),
                    l.picks.len(),
                    text.len(),
                    began.elapsed().as_millis()
                ));
                drop(tx.send(l));
            });
        }
        let got = self.reading.as_ref()?.try_recv().ok();
        if got.is_some() {
            self.reading = None;
        }
        got
    }

    /// Writes the lists on a thread if they changed since last written; not while the file is still being read.
    pub fn keep(&mut self, related: &[(String, Vec<Hit>)], picks: &[Hit]) {
        let last = related.last().map_or("", |r| r.0.as_str());
        let same = (self.wrote.0, self.wrote.1.as_str(), self.wrote.2) == (related.len(), last, picks.len());
        if self.reading.is_some() || !self.asked || same {
            return;
        }
        self.wrote = (related.len(), last.to_string(), picks.len());
        let Some(path) = file() else { return };
        let l = Lists { related: related.to_vec(), picks: picks.to_vec() };
        std::thread::spawn(move || {
            let text = written(&l);
            let tmp = path.with_extension("new");
            if let Err(e) = std::fs::write(&tmp, &text).and_then(|()| std::fs::rename(&tmp, &path)) {
                crate::log::note(&format!("kept related songs not written: {e}"));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_with_no_related_songs_is_neither_written_nor_read() {
        let hit = Hit { id: "x".into(), title: "T".into(), ..Default::default() };
        let l = Lists { related: vec![("A\nEmpty".into(), vec![]), ("B\nFull".into(), vec![hit])], picks: vec![] };
        assert!(!written(&l).contains("Empty"));
        let old = "S\tA\tEmpty\nS\tB\tFull\n\tx\tT\t\t0\t\nP\n";
        let back: Vec<String> = read(old).related.into_iter().map(|r| r.0).collect();
        assert_eq!(back, ["B\nFull"]);
    }

    #[test]
    fn the_lists_read_back_as_written_and_300_songs_are_a_small_file() {
        let hit = |n: usize| Hit {
            id: format!("dQw4w9WgX{n:02}"),
            title: format!("A Song With A Name Of Usual Length {n}"),
            artist: "An Artist Of Usual Name".into(),
            seconds: 200,
            art: format!("https://lh3.googleusercontent.com/{n:060}=w120-h120-l90-rj"),
            isrc: None,
        };
        let l = Lists {
            related: (0..300).map(|n| (format!("Artist {n}\nSong\t{n}"), (0..49).map(hit).collect())).collect(),
            picks: (0..36).map(hit).collect(),
        };
        let text = written(&l);
        let back = read(&text);
        assert_eq!(back.related.len(), 300);
        assert_eq!(back.related[7].0, "Artist 7\nSong 7");
        assert_eq!(back.related[7].1, l.related[7].1[..PER_SONG]);
        assert_eq!(back.picks, l.picks);
        assert!(text.len() < 1_300_000, "{} bytes", text.len());
        eprintln!("300 songs kept: {} bytes", text.len());
    }
}
