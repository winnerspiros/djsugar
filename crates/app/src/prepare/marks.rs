//! The DJ's own marks on songs (tags, an energy of their own, ready), the shortlist of songs held for later,
//! and every batch change to either kept so it can be undone and done again. Both are kept in `notes::Notes`.

use super::notes::{Note, Notes};

/// How many batch changes can be undone.
const KEPT: usize = 60;

/// The DJ's marks on one song.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    pub tags: Vec<Box<str>>,
    /// 1 to 10, over the energy the map measured.
    pub energy: Option<u8>,
    pub ready: bool,
    /// Stars, 1 to 5; None for not rated.
    pub rating: Option<u8>,
}

impl Mark {
    pub(super) fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.energy.is_none() && !self.ready && self.rating.is_none()
    }
}

/// A change to many songs at once; a field left None stays as each song has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    /// Some(None) gives the songs back the energy their maps measured.
    pub energy: Option<Option<u8>>,
    pub ready: Option<bool>,
    /// Some(None) takes the stars off.
    pub rating: Option<Option<u8>>,
    pub add: Vec<Box<str>>,
    pub drop: Vec<Box<str>>,
}

impl Edit {
    pub fn is_empty(&self) -> bool {
        self.energy.is_none()
            && self.ready.is_none()
            && self.rating.is_none()
            && self.add.is_empty()
            && self.drop.is_empty()
    }

    fn apply(&self, m: &Mark) -> Mark {
        let mut m = m.clone();
        if let Some(e) = self.energy {
            m.energy = e;
        }
        if let Some(r) = self.ready {
            m.ready = r;
        }
        if let Some(r) = self.rating {
            m.rating = r;
        }
        m.tags.retain(|t| !self.drop.contains(t));
        for t in &self.add {
            if !m.tags.contains(t) {
                m.tags.push(t.clone());
            }
        }
        m
    }

    /// What a tag will be after the edit: added, dropped, or as each song has it.
    pub fn tag(&self, t: &str) -> Option<bool> {
        if self.add.iter().any(|x| &**x == t) {
            Some(true)
        } else if self.drop.iter().any(|x| &**x == t) {
            Some(false)
        } else {
            None
        }
    }

    /// Steps a tag on: as is, then added to all, then taken off all.
    pub fn cycle_tag(&mut self, t: &str) {
        let next = match self.tag(t) {
            None => Some(true),
            Some(true) => Some(false),
            Some(false) => None,
        };
        self.add.retain(|x| &**x != t);
        self.drop.retain(|x| &**x != t);
        match next {
            Some(true) => self.add.push(t.into()),
            Some(false) => self.drop.push(t.into()),
            None => {}
        }
    }
}

/// One value across the songs chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Across<T> {
    Same(T),
    Mixed,
}

impl<T: PartialEq + Copy> Across<T> {
    fn of(mut it: impl Iterator<Item = T>, none: T) -> Self {
        let Some(first) = it.next() else { return Across::Same(none) };
        if it.all(|x| x == first) { Across::Same(first) } else { Across::Mixed }
    }
}

/// How the songs chosen stand now: their energy, ready, and how many carry each tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub songs: usize,
    pub energy: Across<Option<u8>>,
    pub ready: Across<bool>,
    pub rating: Across<Option<u8>>,
    pub tags: Vec<(Box<str>, usize)>,
}

#[derive(Clone, Debug)]
struct Step {
    said: String,
    marks: Vec<(String, Mark, Mark)>,
    list: Option<(Vec<String>, Vec<String>)>,
}

/// Every song's prep notes (the marks among them), the shortlist, and the history of batch changes.
#[derive(Debug, Default)]
pub struct Marks {
    store: Notes,
    done: Vec<Step>,
    undone: Vec<Step>,
    loaded: bool,
}

/// A tag as kept: trimmed, lower case, words joined by dashes so a query reads it as one word.
pub fn tag_word(s: &str) -> Box<str> {
    let w: Vec<String> = s
        .split(|c: char| c.is_whitespace() || c == ',' || c == '"')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    w.join("-").into()
}

impl Marks {
    /// Reads the kept notes the first time it is asked.
    pub fn ready_up(&mut self) {
        if !std::mem::replace(&mut self.loaded, true) && !cfg!(test) {
            self.store = Notes::open();
        }
    }

    /// The whole store, read first if it was not yet.
    pub fn notes(&mut self) -> &mut Notes {
        self.ready_up();
        &mut self.store
    }

    pub fn note(&mut self, path: &str) -> Note {
        self.notes().get(path)
    }

    /// Changes one song's notes outside the batch history.
    pub fn set_note(&mut self, path: &str, f: impl FnOnce(&mut Note)) {
        let mut n = self.note(path);
        f(&mut n);
        self.store.put(path, n);
    }

    /// Counts every change, for whoever lists songs by their marks.
    pub fn rev(&self) -> u64 {
        self.store.rev
    }

    pub fn get(&self, path: &str) -> Option<&Mark> {
        self.store.tracks.get(path).map(|n| &n.mark).filter(|m| !m.is_empty())
    }

    pub fn shortlist(&self) -> &[String] {
        &self.store.shortlist
    }

    pub fn listed(&self, path: &str) -> bool {
        self.store.shortlist.iter().any(|x| x == path)
    }

    /// How many songs are marked ready, and how many have stars.
    pub fn glance(&self) -> (usize, usize) {
        let all = self.store.tracks.values();
        all.fold((0, 0), |(r, s), n| (r + usize::from(n.mark.ready), s + usize::from(n.mark.rating.is_some())))
    }

    /// Every tag in use, in order of name.
    pub fn tags(&self) -> Vec<Box<str>> {
        let mut v: Vec<Box<str>> = self.store.tracks.values().flat_map(|n| n.mark.tags.iter().cloned()).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    pub fn summary(&self, paths: &[String]) -> Summary {
        let mark = |p: &String| self.get(p);
        let mut tags: Vec<(Box<str>, usize)> = Vec::new();
        for m in paths.iter().filter_map(mark) {
            for t in &m.tags {
                match tags.iter_mut().find(|x| x.0 == *t) {
                    Some(x) => x.1 += 1,
                    None => tags.push((t.clone(), 1)),
                }
            }
        }
        tags.sort_by(|a, b| a.0.cmp(&b.0));
        Summary {
            songs: paths.len(),
            energy: Across::of(paths.iter().map(|p| mark(p).and_then(|m| m.energy)), None),
            ready: Across::of(paths.iter().map(|p| mark(p).is_some_and(|m| m.ready)), false),
            rating: Across::of(paths.iter().map(|p| mark(p).and_then(|m| m.rating)), None),
            tags,
        }
    }

    /// How many of the songs the edit would change.
    pub fn changes(&self, paths: &[String], e: &Edit) -> usize {
        paths
            .iter()
            .filter(|p| {
                let was = self.get(p).cloned().unwrap_or_default();
                e.apply(&was) != was
            })
            .count()
    }

    /// Makes the edit to every song, as one step to undo; returns how many changed.
    pub fn apply(&mut self, paths: &[String], e: &Edit, said: &str) -> usize {
        let mut marks = Vec::new();
        for p in paths {
            let was = self.get(p).cloned().unwrap_or_default();
            let now = e.apply(&was);
            if now != was && !marks.iter().any(|(x, ..): &(String, Mark, Mark)| x == p) {
                marks.push((p.clone(), was, now));
            }
        }
        let n = marks.len();
        if n > 0 {
            self.step(Step { said: said.into(), marks, list: None });
        }
        n
    }

    /// Puts the songs on the shortlist, or takes them all off when every one is on it already; one step.
    pub fn hold(&mut self, paths: &[String], said: &str) -> bool {
        let was = self.store.shortlist.clone();
        let all_in = paths.iter().all(|p| self.listed(p));
        let mut now = was.clone();
        if all_in {
            now.retain(|x| !paths.contains(x));
        } else {
            for p in paths {
                if !now.contains(p) {
                    now.push(p.clone());
                }
            }
        }
        if now != was {
            self.step(Step { said: said.into(), marks: Vec::new(), list: Some((was, now)) });
        }
        !all_in
    }

    pub fn clear_shortlist(&mut self) {
        if !self.store.shortlist.is_empty() {
            let was = self.store.shortlist.clone();
            self.step(Step { said: "Shortlist cleared".into(), marks: Vec::new(), list: Some((was, Vec::new())) });
        }
    }

    /// What the step to undo did, in words.
    pub fn last(&self) -> Option<&str> {
        self.done.last().map(|s| s.said.as_str())
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Undoes the last step; returns what it was.
    pub fn undo(&mut self) -> Option<String> {
        let s = self.done.pop()?;
        self.put(&s, false);
        let said = s.said.clone();
        self.undone.push(s);
        Some(said)
    }

    pub fn redo(&mut self) -> Option<String> {
        let s = self.undone.pop()?;
        self.put(&s, true);
        let said = s.said.clone();
        self.done.push(s);
        Some(said)
    }

    fn step(&mut self, s: Step) {
        self.put(&s, true);
        self.done.push(s);
        if self.done.len() > KEPT {
            self.done.remove(0);
        }
        self.undone.clear();
    }

    fn put(&mut self, s: &Step, forward: bool) {
        for (p, was, now) in &s.marks {
            self.store.set_mark(p, if forward { now } else { was }.clone());
        }
        if let Some((was, now)) = &s.list {
            self.store.shortlist = if forward { now } else { was }.clone();
        }
        self.store.saved();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("/m/{i}.mp3")).collect()
    }

    #[test]
    fn a_batch_edit_shows_mixed_values_counts_changes_and_undoes() {
        let mut m = Marks::default();
        let all = paths(4);
        let peak = Edit { energy: Some(Some(8)), add: vec!["peak".into()], ..Edit::default() };
        assert_eq!(m.apply(&all[..2], &peak, "two"), 2);
        let s = m.summary(&all);
        assert_eq!((s.energy, s.ready), (Across::Mixed, Across::Same(false)));
        assert_eq!(s.tags, vec![("peak".into(), 2)]);
        assert_eq!(m.changes(&all, &peak), 2, "only the two without it change");
        assert_eq!(m.apply(&all, &peak, "all"), 2);
        assert_eq!(m.summary(&all).energy, Across::Same(Some(8)));
        assert_eq!(m.undo().as_deref(), Some("all"));
        assert_eq!(m.summary(&all).energy, Across::Mixed);
        assert_eq!(m.undo().as_deref(), Some("two"));
        assert!(m.get(&all[0]).is_none(), "an undone song keeps no empty mark");
        assert_eq!(m.redo().as_deref(), Some("two"));
        assert_eq!(m.get(&all[1]).map(|x| x.energy), Some(Some(8)));
    }

    #[test]
    fn tags_cycle_and_the_shortlist_toggles_and_is_kept() {
        let mut e = Edit::default();
        e.cycle_tag("warm");
        assert_eq!(e.tag("warm"), Some(true));
        e.cycle_tag("warm");
        assert_eq!(e.tag("warm"), Some(false));
        e.cycle_tag("warm");
        assert!(e.is_empty());
        assert_eq!(&*tag_word("  Late  Night, "), "late-night");
        let mut m = Marks::default();
        let all = paths(3);
        assert!(m.hold(&all[..1], "one"));
        assert!(m.hold(&all, "all"));
        assert_eq!(m.shortlist().len(), 3);
        assert!(!m.hold(&all[..1], "off"), "all on already: taken off");
        assert_eq!(m.shortlist().len(), 2);
        m.apply(&all[2..], &Edit { ready: Some(true), add: vec!["x".into()], ..Edit::default() }, "r");
        let back = Marks { store: Notes::parse(&m.store.text()), ..Marks::default() };
        assert_eq!(back.shortlist(), m.shortlist());
        assert_eq!(back.get(&all[2]), m.get(&all[2]));
        m.clear_shortlist();
        assert!(m.shortlist().is_empty());
        m.undo();
        assert_eq!(m.shortlist().len(), 2);
    }
}
