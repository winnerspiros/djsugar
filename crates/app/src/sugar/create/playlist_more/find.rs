//! Finding an action by its name: everything the song's lists do, on one list narrowed by the words typed.

use super::*;

/// The words typed to find an action, kept while its list is open, and Enter pressed on them.
#[derive(Debug, Default)]
pub struct Finder {
    pub(in super::super) query: String,
    run: bool,
}
/// The most actions found are listed: more words find fewer.
const FOUND: usize = 60;

impl Create {
    /// The rows of the finder's list: the words typed, then what they find.
    pub(super) fn finder_rows(&self, s: &State) -> Vec<Row> {
        let caret = if matches!(self.naming, Some((Named::Action, _))) { "|" } else { "" };
        let typed = format!("Find: {}{caret}", self.list.finder.query);
        let mut v = vec![row(typed, false, Sg::More(Mo::FindOn))];
        v.extend(self.found_rows(s));
        v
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
        self.list.finder = Finder { query: text, run: keep };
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
        if std::mem::take(&mut self.list.finder.run) && open {
            // Enter on no words at all asks for nothing.
            let asked = !self.list.finder.query.trim().is_empty();
            let first = self.found_rows(s).into_iter().next().filter(|_| asked);
            self.shut_menu();
            if let Some(row) = first {
                self.press(s, row.act);
            }
        }
    }

    /// Everything the song's lists do that has every word typed in its name, each called by the lists it is found
    /// through, in their order.
    fn found_rows(&self, s: &State) -> Vec<Row> {
        let words: Vec<String> = self.list.finder.query.to_lowercase().split_whitespace().map(str::to_owned).collect();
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
            self.gather(s, (name, menu, 0), &words, &mut out);
        }
        out
    }

    /// Adds to `out` the rows of list `menu`, reached by `path`, and of the lists it opens, that have all `words`.
    fn gather(&self, s: &State, (path, menu, depth): (&str, Menu, u8), words: &[String], out: &mut Vec<Row>) {
        for r in self.rows_of(s, menu) {
            if out.len() >= FOUND {
                return;
            }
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
                    let low = label.to_lowercase();
                    if words.iter().all(|w| low.contains(w.as_str())) {
                        out.push(Row { label, ..r });
                    }
                }
            }
        }
    }
}
