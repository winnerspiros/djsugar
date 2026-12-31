//! What narrows the SOUND page's presets: words searched for in their names, instruments and tags, the tags
//! themselves, and tags of the player's own put on any preset and kept from one launch to the next.

use std::collections::BTreeMap;
use std::path::PathBuf;

use djsugar_studio::instrument::presets::PRESETS;
use djsugar_studio::instrument::presets::tags::{self, Tag, Tags};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::sound::{Sp, preset_of};
use super::{Cr, Create, Named, SMALL, TOUCH, chip, kit, say};
use crate::state::{State, Target};

/// The most letters of a tag, and tags a preset is given.
const LETTERS: usize = 24;
const MOST: usize = 8;

/// What the presets are narrowed by, and the player's own tags.
#[derive(Debug, Default)]
pub struct Shelf {
    pub(super) open: bool,
    pub(super) words: String,
    asked: Tags,
    /// Tags of the player's own asked for.
    mine: Vec<String>,
    /// The player's own tags by preset, read from the store when first looked at.
    own: Option<BTreeMap<String, Vec<String>>>,
}

fn file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-tags.json"))
}

/// What preset `n` is, in words: its family, its instrument and its tags.
pub(super) fn says(n: usize) -> String {
    let Some(p) = PRESETS.get(n) else { return String::new() };
    let mut out = format!("{} {}", p.family.name(), p.engine.name());
    for t in tags::of(n).iter() {
        out.push(' ');
        out.push_str(t.name());
    }
    out
}

/// Each preset's name and [`says`], in lower case, to be searched.
fn searched(n: usize) -> &'static str {
    static ALL: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        PRESETS.iter().enumerate().map(|(n, p)| format!("{} {}", p.name, says(n)).to_lowercase()).collect()
    });
    ALL.get(n).map_or("", String::as_str)
}

impl Shelf {
    fn own(&mut self) -> &mut BTreeMap<String, Vec<String>> {
        self.own.get_or_insert_with(|| {
            let text = file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
            serde_json::from_str(&text).unwrap_or_default()
        })
    }

    /// The tags the player put on preset `n`.
    fn of(&self, n: usize) -> &[String] {
        let name = PRESETS.get(n).map_or("", |p| p.name);
        self.own.as_ref().and_then(|o| o.get(name)).map_or(&[], Vec::as_slice)
    }

    /// Every tag of the player's own, each once.
    fn all_own(&self) -> Vec<String> {
        let mut all: Vec<String> = self.own.iter().flat_map(|o| o.values()).flatten().cloned().collect();
        all.sort_by_key(|t| t.to_lowercase());
        all.dedup();
        all
    }

    /// Whether preset `n` is all that is asked for, with `words` in lower case.
    fn takes(&self, n: usize, words: &str) -> bool {
        let own = self.of(n);
        if !tags::of(n).all(self.asked) || !self.mine.iter().all(|t| own.contains(t)) {
            return false;
        }
        let said = searched(n);
        words.split_whitespace().all(|w| said.contains(w) || own.iter().any(|t| t.to_lowercase().contains(w)))
    }
}

impl Create {
    /// The words the presets are searched for, as typed so far.
    fn preset_words(&self) -> &str {
        match &self.naming {
            Some((Named::Presets, typed)) => typed,
            _ => &self.panel.shelf.words,
        }
    }

    /// Whether words or tags narrow the presets listed.
    pub(super) fn narrowed(&self) -> bool {
        let shelf = &self.panel.shelf;
        !shelf.asked.is_empty() || !shelf.mine.is_empty() || !self.preset_words().trim().is_empty()
    }

    /// The presets listed, by their places: of the family shown, those that are all that is asked for.
    pub(super) fn listed(&mut self) -> Vec<usize> {
        self.panel.shelf.own();
        let mut all = self.family_presets();
        if self.narrowed() {
            let words = self.preset_words().to_lowercase();
            all.retain(|n| self.panel.shelf.takes(*n, &words));
        }
        all
    }

    pub(super) fn search_presets(&mut self, words: &str) {
        words.clone_into(&mut self.panel.shelf.words);
        self.panel.scroll = 0.0;
    }

    /// Puts a tag of the player's own on preset `n`.
    pub(super) fn tag_preset(&mut self, n: usize, tag: &str) {
        let Some(p) = PRESETS.get(n) else { return };
        let mut tag: String = tag.chars().take(LETTERS).collect();
        // One there is already, whatever the case it was typed in, stays one tag.
        if let Some(same) = self.panel.shelf.all_own().into_iter().find(|t| t.to_lowercase() == tag.to_lowercase()) {
            tag = same;
        }
        let on = self.panel.shelf.own().entry(p.name.to_owned()).or_default();
        if !on.contains(&tag) && on.len() < MOST {
            on.push(tag);
        }
        self.keep_tags();
    }

    fn keep_tags(&mut self) {
        let text = serde_json::to_string(self.panel.shelf.own()).unwrap_or_default();
        if let Some(Err(e)) = file().map(|f| std::fs::write(f, text)) {
            crate::log::note(&format!("Create's own tags were not kept: {e}"));
        }
    }

    pub(super) fn shelf_press(&mut self, s: &mut State, t: Sp) {
        let open = preset_of(&self.project.channels[self.channel].sound);
        let shelf = &mut self.panel.shelf;
        match t {
            Sp::Tags => {
                shelf.open ^= true;
                return;
            }
            Sp::Tag(n) => shelf.asked = shelf.asked.turned(Tag::ALL[usize::from(n) % Tag::ALL.len()]),
            Sp::Mine(n) => {
                let Some(tag) = shelf.all_own().into_iter().nth(usize::from(n)) else { return };
                match shelf.mine.iter().position(|t| *t == tag) {
                    Some(k) => drop(shelf.mine.remove(k)),
                    None => shelf.mine.push(tag),
                }
            }
            Sp::Clear => {
                (shelf.asked, shelf.open) = (Tags::default(), false);
                shelf.mine.clear();
                shelf.words.clear();
            }
            Sp::Untag(k) => {
                let Some(p) = open.and_then(|n| PRESETS.get(n)) else { return };
                let on = shelf.own().entry(p.name.to_owned()).or_default();
                if usize::from(k) < on.len() {
                    let tag = on.remove(usize::from(k));
                    say(s, format!("{} is no longer {tag}", p.name));
                }
                if on.is_empty() {
                    shelf.own().remove(p.name);
                }
                // A tag no preset has any more narrows nothing.
                let left = shelf.all_own();
                shelf.mine.retain(|t| left.contains(t));
                self.keep_tags();
                return;
            }
            _ => return,
        }
        self.panel.scroll = 0.0;
    }

    /// The search and the button of the tags along `r`, and one that lets all that narrows go. `alone` when the open
    /// tags leave no room for the presets: the button then says how many it brings back.
    pub(super) fn shelf_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect, alone: bool) {
        let count = if alone && self.panel.shelf.open { self.listed().len() } else { 0 };
        let shelf = &self.panel.shelf;
        let asked = shelf.asked.iter().count() + shelf.mine.len();
        let label = match asked {
            _ if count > 0 => format!("Show {count}"),
            0 => "Tags".to_owned(),
            n => format!("Tags {n}"),
        };
        let w = 72.0;
        let clear = if self.narrowed() { TOUCH + 6.0 } else { 0.0 };
        let field = Rect::new(r.x, r.y, (r.w - w - 6.0 - clear).min(420.0), r.h);
        let typing = matches!(self.naming, Some((Named::Presets, _)));
        let find = (self.preset_words(), "Search presets");
        kit::field(p, s, field, kit::Icon::Search, find, typing, Target::Create(Cr::Rename(Named::Presets)));
        let x = field.x + field.w + 6.0;
        chip(p, s, Rect::new(x, r.y, w, r.h), &label, shelf.open || asked > 0, Cr::Sound(Sp::Tags));
        if clear > 0.0 {
            let b = Rect::new(x + w + 6.0, r.y, TOUCH, r.h);
            kit::icon_button(p, s, b, kit::Icon::Close, kit::Look::Plain, Target::Create(Cr::Sound(Sp::Clear)));
        }
    }

    /// The tags to narrow the presets by, those that would leave none left out, and what the open preset is; where
    /// they end.
    pub(super) fn shelf_tags(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        let all = self.listed();
        let shelf = &self.panel.shelf;
        let mut items: Vec<(String, bool, Cr)> = Vec::with_capacity(Tag::ALL.len() + 8);
        for (k, t) in (0..).zip(shelf.all_own()) {
            let on = shelf.mine.contains(&t);
            if on || all.iter().any(|n| shelf.of(*n).contains(&t)) {
                items.push((t, on, Cr::Sound(Sp::Mine(k))));
            }
        }
        for (k, t) in (0..).zip(Tag::ALL) {
            let on = shelf.asked.has(t);
            if on || all.iter().any(|n| tags::of(*n).has(t)) {
                items.push((t.name().to_owned(), on, Cr::Sound(Sp::Tag(k))));
            }
        }
        let mut at = (r.x, r.y);
        // What the open preset is, its own tags to take off and one to add.
        if let Some(n) = preset_of(&self.project.channels[self.channel].sound).filter(|n| *n < PRESETS.len()) {
            let is: Vec<&str> = tags::of(n).iter().map(Tag::name).collect();
            let name = PRESETS[n].name;
            let line = if is.is_empty() { name.to_owned() } else { format!("{name}: {}", is.join(", ")) };
            let w = p.text_width(SMALL, &line).min(r.w * 0.5) + 2.0;
            if at.1 + TALL <= r.y + r.h {
                p.text_in(r.x, at.1 + 22.0, w, Style { colour: kit::TEXT2, ..SMALL }, &line);
            }
            at.0 = r.x + w + 12.0;
            for (k, t) in (0..).zip(self.panel.shelf.of(n)) {
                tag(p, s, r, &mut at, (Some(kit::Icon::Close), t), kit::Look::Plain, Cr::Sound(Sp::Untag(k)));
            }
            let add = self.named(Named::Tag(n), "Add your tag");
            tag(p, s, r, &mut at, (Some(kit::Icon::Plus), &add), kit::Look::Plain, Cr::Rename(Named::Tag(n)));
            at = (r.x, at.1 + LINE);
        }
        for (label, on, t) in &items {
            let look = if *on { kit::Look::On(kit::SUGAR) } else { kit::Look::Plain };
            tag(p, s, r, &mut at, (None, label), look, *t);
        }
        at.1 + LINE + 2.0
    }
}

/// How tall a tag is drawn, and from one row of them to the next.
const TALL: f32 = 36.0;
const LINE: f32 = 42.0;

/// A tag at `at`, or on the next row where this one has no room left; the next one's place goes into `at`. One that
/// would pass the foot of `r` is left out.
fn tag(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    at: &mut (f32, f32),
    face: (Option<kit::Icon>, &str),
    look: kit::Look,
    t: Cr,
) {
    let w = kit::tool_width(p, face.0, face.1, false).max(TOUCH).min(r.w);
    if at.0 + w > r.x + r.w && at.0 > r.x {
        *at = (r.x, at.1 + LINE);
    }
    if at.1 + TALL <= r.y + r.h {
        kit::tool(p, s, Rect::new(at.0, at.1, w, TALL), face, look, Target::Create(t));
    }
    at.0 += w + 6.0;
}

#[cfg(test)]
mod tests {
    use super::super::SOUND;
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::Sound;
    use crate::state::{Key, Mods, View};

    fn state() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SOUND;
        s
    }

    fn tap(s: &mut State, (w, h): (f32, f32), t: Cr) {
        paint_at(s, w, h);
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen at {w}"));
        assert!(r.x >= 0.0 && r.x + r.w <= w && r.y + r.h <= h && r.w >= TOUCH - 0.5, "{t:?}: {r:?}");
        s.pointer_down(1, r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.pointer_up(1, r.y + r.h * 0.5);
        paint_at(s, w, h);
    }

    fn names(s: &mut State) -> Vec<&'static str> {
        s.create.listed().into_iter().map(|n| PRESETS[n].name).collect()
    }

    fn at(t: Tag) -> Cr {
        Cr::Sound(Sp::Tag(Tag::ALL.iter().position(|x| *x == t).unwrap() as u8))
    }

    #[test]
    fn presets_are_narrowed_by_tags_and_words_across_the_families() {
        for size in [(772.0, 360.0), (1920.0, 1080.0)] {
            let mut s = state();
            // With nothing chosen yet every tag is offered, and the open preset can be given one.
            let was = std::mem::replace(&mut s.create.project.channels[s.create.channel].sound, Sound::Preset(17));
            tap(&mut s, size, Cr::Sound(Sp::Family(11)));
            tap(&mut s, size, Cr::Sound(Sp::Tags));
            let there = |s: &State, t: Cr| s.rect_of(Target::Create(t)).is_some();
            assert!(Tag::ALL.iter().all(|t| there(&s, at(*t))) && there(&s, Cr::Rename(Named::Tag(17))), "{size:?}");
            tap(&mut s, size, Cr::Sound(Sp::Tags));
            s.create.project.channels[s.create.channel].sound = was;
            tap(&mut s, size, Cr::Sound(Sp::Family(11)));
            assert_eq!(names(&mut s).len(), PRESETS.len(), "every family");
            tap(&mut s, size, Cr::Sound(Sp::Tags));
            tap(&mut s, size, at(Tag::Slow));
            tap(&mut s, size, at(Tag::Warm));
            let got = names(&mut s);
            assert!(got.contains(&"Warm pad") && got.contains(&"Velvet saws") && !got.contains(&"Grand piano"));
            // Only tags that leave something are offered.
            assert!(s.rect_of(Target::Create(at(Tag::Short))).is_none(), "nothing slow and warm is short");
            tap(&mut s, size, Cr::Sound(Sp::Tags));
            tap(&mut s, size, Cr::Rename(Named::Presets));
            s.type_text("Synth pad");
            let got = names(&mut s);
            assert!(!got.is_empty() && got.len() < PRESETS.len() / 10, "narrowed as it is typed: {got:?}");
            s.key(Key::Enter, Mods::default());
            assert_eq!(names(&mut s), got, "and stays so");
            // The steps go through what is listed, round from its end.
            for k in 0..=got.len() {
                tap(&mut s, size, Cr::Sound(Sp::Step(1)));
                let c = &s.create.project.channels[s.create.channel];
                assert_eq!(c.name, got[k % got.len()]);
            }
            tap(&mut s, size, Cr::Rename(Named::Presets));
            s.type_text("no such thing");
            s.key(Key::Enter, Mods::default());
            paint_at(&mut s, size.0, size.1);
            assert!(names(&mut s).is_empty());
            tap(&mut s, size, Cr::Sound(Sp::Clear));
            assert!(!s.create.narrowed() && s.rect_of(Target::Create(Cr::Sound(Sp::Clear))).is_none());
        }
    }

    #[test]
    fn a_tag_of_ones_own_is_kept_and_found_by() {
        let dir = std::env::temp_dir().join(format!("djsugar-tags-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let size = (890.0, 411.0);
        let mut s = state();
        let place = |name: &str| PRESETS.iter().position(|p| p.name == name).unwrap();
        for (name, typed) in [("Warm pad", "Sunday set"), ("Kick 808", "sunday Set")] {
            s.create.project.channels[s.create.channel].sound = Sound::Preset(place(name) as u16);
            s.create.panel.shelf.open = true;
            tap(&mut s, size, Cr::Rename(Named::Tag(place(name))));
            s.type_text(typed);
            s.key(Key::Enter, Mods::default());
        }
        // The next launch knows it, one tag however it was typed.
        let mut s = state();
        tap(&mut s, size, Cr::Sound(Sp::Family(11)));
        tap(&mut s, size, Cr::Sound(Sp::Tags));
        tap(&mut s, size, Cr::Sound(Sp::Mine(0)));
        assert_eq!(names(&mut s), ["Warm pad", "Kick 808"]);
        s.create.project.channels[s.create.channel].sound = Sound::Preset(place("Kick 808") as u16);
        tap(&mut s, size, Cr::Sound(Sp::Untag(0)));
        assert_eq!(names(&mut s), ["Warm pad"]);
        assert!(s.create.history_len() == 0, "none of it is a step of undo");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
