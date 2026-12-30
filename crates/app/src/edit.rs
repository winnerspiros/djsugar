//! Editing typed words: a caret, the stretch chosen, and the keys that move and change them. Places are
//! counted in characters, not bytes.

use crate::state::{Key, Mods};

/// Where the caret is, and where the stretch chosen began: the same place when nothing is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    pub at: usize,
    pub anchor: usize,
}

impl Caret {
    /// The caret after the last character.
    pub fn end(text: &str) -> Self {
        let n = text.chars().count();
        Self { at: n, anchor: n }
    }

    /// The stretch chosen, its start first.
    pub fn range(self) -> (usize, usize) {
        (self.at.min(self.anchor), self.at.max(self.anchor))
    }

    pub fn chosen(self) -> bool {
        self.at != self.anchor
    }

    /// Kept within `text`.
    pub fn clamp(&mut self, text: &str) {
        let n = text.chars().count();
        self.at = self.at.min(n);
        self.anchor = self.anchor.min(n);
    }
}

fn byte(text: &str, i: usize) -> usize {
    text.char_indices().nth(i).map_or(text.len(), |(b, _)| b)
}

/// Puts `s` in place of the stretch chosen, or at the caret, the caret after it.
pub fn insert(text: &mut String, c: &mut Caret, s: &str) {
    c.clamp(text);
    let (a, b) = c.range();
    text.replace_range(byte(text, a)..byte(text, b), s);
    *c = Caret { at: a + s.chars().count(), anchor: a + s.chars().count() };
}

/// Where the word before `i` starts, spaces before it passed over.
fn word_start(text: &str, i: usize) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut j = i.min(chars.len());
    while j > 0 && !chars[j - 1].is_alphanumeric() {
        j -= 1;
    }
    while j > 0 && chars[j - 1].is_alphanumeric() {
        j -= 1;
    }
    j
}

/// Where the word after `i` ends.
fn word_end(text: &str, i: usize) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut j = i.min(chars.len());
    while j < chars.len() && !chars[j].is_alphanumeric() {
        j += 1;
    }
    while j < chars.len() && chars[j].is_alphanumeric() {
        j += 1;
    }
    j
}

/// The word around `i` chosen, the one just before it when `i` ends one; the spaces there when between words.
pub fn word_around(text: &str, i: usize) -> Caret {
    let chars: Vec<char> = text.chars().collect();
    let i = i.min(chars.len());
    let kind = |j: usize| chars.get(j).map(|c| c.is_alphanumeric());
    let before = i.checked_sub(1).and_then(kind);
    let here = if before == Some(true) { before } else { kind(i).or(before) };
    let (mut a, mut b) = (i, i);
    while a > 0 && kind(a - 1) == here {
        a -= 1;
    }
    while b < chars.len() && kind(b) == here {
        b += 1;
    }
    Caret { at: b, anchor: a }
}

/// What an editing key does to `text`: `None` for a key that is not one, else whether the words changed.
pub fn key(text: &mut String, c: &mut Caret, key: Key, m: Mods) -> Option<bool> {
    c.clamp(text);
    let n = text.chars().count();
    let to = |c: &mut Caret, at: usize| {
        c.at = at;
        if !m.shift {
            c.anchor = at;
        }
    };
    match key {
        Key::Backspace | Key::Delete => {
            if !c.chosen() {
                let back = key == Key::Backspace;
                c.anchor = match (back, m.ctrl) {
                    (true, true) => word_start(text, c.at),
                    (true, false) => c.at.saturating_sub(1),
                    (false, true) => word_end(text, c.at),
                    (false, false) => (c.at + 1).min(n),
                };
            }
            let was = text.len();
            insert(text, c, "");
            return Some(text.len() != was);
        }
        Key::Left if c.chosen() && !m.shift => to(c, c.range().0),
        Key::Right if c.chosen() && !m.shift => to(c, c.range().1),
        Key::Left if m.ctrl => to(c, word_start(text, c.at)),
        Key::Right if m.ctrl => to(c, word_end(text, c.at)),
        Key::Left => to(c, c.at.saturating_sub(1)),
        Key::Right => to(c, (c.at + 1).min(n)),
        Key::Home => to(c, 0),
        Key::End => to(c, n),
        Key::Char('a' | 'A') if m.ctrl => *c = Caret { at: n, anchor: 0 },
        _ => return None,
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, meta: false };

    #[test]
    fn typing_goes_in_at_the_caret_and_replaces_what_is_chosen() {
        let mut t = "σε θέλω".to_owned();
        let mut c = Caret { at: 2, anchor: 2 };
        insert(&mut t, &mut c, "!");
        assert_eq!((t.as_str(), c.at), ("σε! θέλω", 3));
        c = Caret { at: 8, anchor: 4 };
        insert(&mut t, &mut c, "εσύ");
        assert_eq!((t.as_str(), c), ("σε! εσύ", Caret { at: 7, anchor: 7 }));
    }

    #[test]
    fn keys_move_delete_and_choose() {
        let mut t = "laiko hits".to_owned();
        let mut c = Caret::end(&t);
        assert_eq!(key(&mut t, &mut c, Key::Backspace, Mods { ctrl: true, ..NONE }), Some(true));
        assert_eq!(t, "laiko ");
        key(&mut t, &mut c, Key::Home, NONE);
        key(&mut t, &mut c, Key::Right, Mods { shift: true, ..NONE });
        assert_eq!(c.range(), (0, 1));
        key(&mut t, &mut c, Key::Delete, NONE);
        assert_eq!(t, "aiko ");
        assert_eq!(key(&mut t, &mut c, Key::Up, NONE), None);
    }

    #[test]
    fn a_held_word_is_chosen_whole() {
        assert_eq!(word_around("greek drill", 8).range(), (6, 11));
        assert_eq!(word_around("greek drill", 5).range(), (0, 5));
    }
}
