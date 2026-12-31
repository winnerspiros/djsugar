//! Finding an action by its name: everything the song's lists do, on one list narrowed by the words typed.

use super::*;

/// The words typed to find an action, kept while its list is open, and Enter pressed on them.
#[derive(Debug, Default)]
pub struct Finder {
    pub(in super::super) query: String,
    run: bool,
    /// What was last done from here, by its name: done again by Enter on no words.
    last: Option<Row>,
}
/// The most actions found are listed: more words find fewer.
const FOUND: usize = 60;

impl Create {
    /// The rows of the finder's list: the words typed, then what they find.
    pub(super) fn finder_rows(&self, s: &State) -> Vec<Row> {
        let caret = if matches!(self.naming, Some((Named::Action, _))) { "|" } else { "" };
        let typed = format!("Find: {}{caret}", self.list.finder.query);
        let mut v = vec![row(typed, false, Sg::More(Mo::FindOn))];
        // With no words yet, what was done last stands first, to be done again.
        if let Some(last) = self.again(s) {
            v.push(Row { label: format!("Again: {}", last.label), ..last });
        }
        v.extend(self.found_rows(s, &words_of(&self.list.finder.query)).into_iter().take(FOUND));
        v
    }

    /// What was last done from the finder, while no words are typed and the lists still offer it.
    fn again(&self, s: &State) -> Option<Row> {
        let last = self.list.finder.last.as_ref().filter(|_| self.list.finder.query.trim().is_empty())?;
        let offered = self.found_rows(s, &words_of(&last.label));
        offered.into_iter().find(|r| r.act == last.act && r.label == last.label)
    }

    /// What Enter does now: the first thing found by the words typed; with none typed, what was done last.
    fn first_found(&self, s: &State) -> Option<Row> {
        match self.list.finder.query.trim().is_empty() {
            true => self.again(s),
            false => self.found_rows(s, &words_of(&self.list.finder.query)).into_iter().next(),
        }
    }

    /// Row `n` of the finder's list was picked by a touch: remembered, to be done again.
    pub(in super::super) fn finder_picked(&mut self, n: usize) {
        if self.list.menu != Some(Menu::More(Page::Find)) {
            return;
        }
        let picked = self.list.rows.get(n).filter(|r| r.act != Cr::Song(Sg::More(Mo::FindOn)));
        if let Some(r) = picked {
            let label = r.label.strip_prefix("Again: ").unwrap_or(&r.label).to_owned();
            self.list.finder.last = Some(Row { label, ..r.clone() });
        }
    }

    /// Opens the list of everything the song's lists do, to be narrowed by typing; `on` keeps the words typed.
    pub(super) fn find_action(&mut self, s: &mut State, on: bool) {
        if !on {
            self.list.finder.query.clear();
        }
        let g = self.lanes.r;
        let at = if self.list.menu.is_some() { self.list.menu_at } else { (g.x + 24.0, g.y + 8.0) };
        self.open_menu(Menu::More(Page::Find), at);
        self.rename(s, Named::Action);
        s.caret = crate::edit::Caret::end(&self.list.finder.query);
    }

    /// Typing in the finder ended with `text`: by Enter when `keep`, which does the first thing found.
    pub(in super::super) fn found(&mut self, text: String, keep: bool) {
        (self.list.finder.query, self.list.finder.run) = (text, keep);
    }

    /// The finder each frame: its words as they are typed, typing ended when its list is shut, and Enter doing
    /// the first thing found.
    pub(super) fn finder_tick(&mut self, s: &mut State) {
        let open = self.list.menu == Some(Menu::More(Page::Find));
        match &self.naming {
            Some((Named::Action, _)) if !open => self.typed_end(false),
            Some((Named::Action, text)) if *text != self.list.finder.query => self.list.finder.query.clone_from(text),
            _ => {}
        }
        // Enter waits for a finger that holds clips by their places to lift; with the list shut it asks nothing.
        self.list.finder.run &= open;
        if self.list.finder.run && self.list.hold.is_none() {
            self.list.finder.run = false;
            let first = self.first_found(s);
            self.shut_menu();
            if let Some(row) = first {
                self.list.finder.last = Some(row.clone());
                self.press(s, row.act);
            }
        }
        // A touch that only moved the list ended the typing: with the list still open, it goes on.
        let open = self.list.menu == Some(Menu::More(Page::Find));
        if open && self.naming.is_none() && self.list.hold.is_none() && !self.list.finder.run {
            self.rename(s, Named::Action);
            s.caret = crate::edit::Caret::end(&self.list.finder.query);
        }
    }

    /// Everything the song's lists do that has every word typed in its name, each called by the lists it is found
    /// through, in their order.
    pub(super) fn found_rows(&self, s: &State, words: &[String]) -> Vec<Row> {
        let track = self.clip.and_then(|i| self.project.clips.get(i)).map_or(0, |c| c.track);
        let tops = [
            ("Clip", Menu::Clip),
            ("Time", Menu::Time),
            ("View", Menu::Look),
            ("Build", Menu::Build),
            ("Arrangement", Menu::Arrangement),
            ("Tool", Menu::Tool),
            ("Snap", Menu::Snap),
            ("Launch", Menu::Launch),
            ("Track", Menu::Track(track.min(usize::from(u16::MAX)) as u16)),
        ];
        let mut out = Vec::new();
        for (name, menu) in tops {
            self.gather(s, (name, menu, 0), words, &mut out);
        }
        // And what every view of Create has a button for, by the names a controller learns them by.
        for (name, act) in super::super::midi::ACTIONS {
            if words.iter().all(|w| format!("create: {name}").contains(w.as_str())) {
                let first = name.chars().next().map_or(String::new(), |c| c.to_uppercase().collect());
                out.push(Row {
                    label: format!("Create: {first}{}", &name[first.len().min(name.len())..]),
                    on: false,
                    tint: 0,
                    act,
                });
            }
        }
        out
    }

    /// Adds to `out` the rows of list `menu`, reached by `path`, and of the lists it opens, that have all `words`.
    fn gather(&self, s: &State, (path, menu, depth): (&str, Menu, u8), words: &[String], out: &mut Vec<Row>) {
        for r in self.rows_of(s, menu) {
            match r.act {
                // Every knob, pattern and sound has a list of its own: such a list is found, not what is in it.
                Cr::Song(Sg::Menu(sub))
                    if depth < 2
                        && !matches!(
                            sub,
                            Menu::Knobs(_)
                                | Menu::KnobsOf(..)
                                | Menu::Patterns
                                | Menu::More(Page::Sources | Page::Patterns)
                        ) =>
                {
                    // A clip's own lists go by their names alone: "Chop", "Place".
                    let name = r.label.trim_end_matches(" >");
                    let path = if path == "Clip" { name.to_owned() } else { format!("{path}: {name}") };
                    self.gather(s, (&path, sub, depth + 1), words, out);
                }
                Cr::Song(Sg::More(Mo::Find | Mo::FindOn)) => {}
                _ => {
                    // Without its key: the words are what is looked for here.
                    let label = format!("{path}: {}", r.label.split("  (").next().unwrap_or(&r.label));
                    let low = format!("{} {}", label.to_lowercase(), also(r.act));
                    if words.iter().all(|w| low.contains(w.as_str())) {
                        out.push(Row { label, ..r });
                    }
                }
            }
        }
    }
}

/// The words of `text` as they are looked for: apart at spaces, whatever their case.
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase().split_whitespace().map(str::to_owned).collect()
}

/// Other words an action is looked for by: what other programs and the trade call it.
fn also(act: Cr) -> &'static str {
    match act {
        Cr::Song(Sg::More(m)) => match m {
            Mo::Level => "normalise normalize gain peak",
            Mo::Close => "ripple",
            Mo::Strip => "strip silence trim quiet",
            Mo::Follow => "envelope sidechain duck automation volume",
            Mo::Snap(_) => "quantise quantize grid",
            Mo::Fill => "fill loop paint copy",
            Mo::Join => "glue heal merge",
            Mo::Row(Order::Mixed) => "random shuffle",
            Mo::Row(_) => "pack close gaps reverse order",
            Mo::Chop(Grid::Hits) => "transients slice onsets drums",
            Mo::Chop(_) | Mo::Stutter(_) => "slice cut split repeat",
            Mo::Only => "solo",
            Mo::Bars(_) => "tempo bpm fit stretch",
            Mo::Here => "move",
            Mo::Alike | Mo::Others | Mo::Muted | Mo::After | Mo::Source(_) => "select",
            Mo::Loop(_) => "loop sample",
            Mo::Marks => "sections structure",
            Mo::OnBar => "downbeat align phase grid beat",
            Mo::Lead => "project bpm set detect match follow",
            Mo::Chords(_) | Mo::PlayChords | Mo::PlayBass | Mo::ReadChords | Mo::NoChords => "harmony progression",
            _ => "",
        },
        Cr::Song(Sg::Clip(c)) => match c {
            Ct::All => "select",
            Ct::Double => "copy repeat",
            Ct::Unique => "unique",
            Ct::Merge => "glue consolidate",
            Ct::Bounce => "consolidate render freeze flatten",
            Ct::Split | Ct::SplitHere => "slice cut",
            Ct::Reverse => "reverse",
            Ct::Fit => "stretch warp tempo sync",
            Ct::Stems => "separate vocals drums",
            _ => "",
        },
        Cr::Song(Sg::Time(_)) => "space",
        _ => "",
    }
}
