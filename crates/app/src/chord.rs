//! A key with the modifiers held for it, as shortcuts are bound, saved and shown.

use crate::state::{Key, Mods, unshift};

/// A key and its modifiers. `ctrl` is the command key: Ctrl, or Cmd on a Mac; `meta` is the other one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub key: Key,
}

/// Binding a key on the keyboard page: what is pressed, what was refused or is taken, and the page's search.
#[derive(Debug, Default)]
pub struct Capture {
    /// The chord down now, put on the action when its key goes up.
    pub pending: Option<Chord>,
    /// A chord the system keeps, refused.
    pub refused: Option<Chord>,
    /// The action waiting, the chord asked for and the action that has it.
    pub clash: Option<(char, Chord, char)>,
    pub find: String,
    pub finding: bool,
    /// The sheet of every key in use, over the page.
    pub help: bool,
}

/// Whether the command key is called Cmd and shown as a sign.
const MAC: bool = cfg!(target_os = "macos");

impl Chord {
    /// The key alone.
    pub const fn on(key: Key) -> Self {
        Self { ctrl: false, shift: false, alt: false, meta: false, key }
    }

    /// A character key alone.
    pub const fn char(c: char) -> Self {
        Self::on(Key::Char(c))
    }

    pub const fn ctrl(self) -> Self {
        Self { ctrl: true, ..self }
    }

    pub const fn shift(self) -> Self {
        Self { shift: true, ..self }
    }

    pub const fn alt(self) -> Self {
        Self { alt: true, ..self }
    }

    /// What a press makes: a shifted symbol is its key with Shift, a letter is kept small.
    pub fn of(key: Key, m: Mods) -> Self {
        let (key, shifted) = match key {
            Key::Char(c) => (Key::Char(unshift(c).to_ascii_lowercase()), unshift(c) != c || c.is_ascii_uppercase()),
            k => (k, false),
        };
        Self { ctrl: m.ctrl, shift: m.shift || shifted, alt: m.alt, meta: m.meta, key }
    }

    /// The same key with no Shift or Alt, the layers a deck key has of its own.
    pub fn bare(self) -> Option<Self> {
        (!self.ctrl && !self.meta && (self.shift || self.alt)).then_some(Self::on(self.key))
    }

    /// Whether the system keeps this chord, so it can never be bound; `own` is the action shipped on it.
    pub fn reserved(self, own: bool) -> bool {
        let only = |c: Self| self == c;
        if MAC {
            only(Self::char('q').ctrl()) && !own
                || only(Self::on(Key::Tab).ctrl())
                || only(Self::on(Key::Space).ctrl())
                || only(Self::char('h').ctrl())
        } else {
            only(Self::on(Key::F(4)).alt())
                || only(Self::on(Key::Tab).alt())
                || only(Self::on(Key::Delete).ctrl().alt())
                || only(Self::on(Key::Backspace).ctrl().alt())
        }
    }

    /// The chord as saved: `ctrl+shift+f`, `f5`, `left`; a single character, as older saves have, reads too.
    pub fn save(self) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "ctrl"), (self.shift, "shift"), (self.alt, "alt"), (self.meta, "meta")] {
            if on {
                s.push_str(name);
                s.push('+');
            }
        }
        match self.key {
            Key::Char(c) => s.push(c),
            k => s.push_str(&key_name(k).to_ascii_lowercase()),
        }
        s
    }

    pub fn parse(text: &str) -> Option<Self> {
        let (mods, key) = match text.rsplit_once('+') {
            Some((m, k)) if !k.is_empty() => (m, k),
            // The key is the plus itself.
            Some((m, _)) if m.ends_with('+') => (m, "+"),
            _ => ("", text),
        };
        let mut chars = key.chars();
        let key = match (chars.next()?, chars.next()) {
            ('\0', None) => return None,
            (c, None) => Key::Char(c),
            _ => NAMED.iter().find(|k| key_name(**k).eq_ignore_ascii_case(key)).copied().or_else(|| {
                let n: u8 = key.strip_prefix(['f', 'F'])?.parse().ok()?;
                (1..=12).contains(&n).then_some(Key::F(n))
            })?,
        };
        let mut c = Self::on(key);
        for m in mods.split('+').filter(|m| !m.is_empty()) {
            match m {
                "ctrl" => c.ctrl = true,
                "shift" => c.shift = true,
                "alt" => c.alt = true,
                "meta" => c.meta = true,
                _ => return None,
            }
        }
        Some(c)
    }

    /// The chord as chips, modifiers first: `Ctrl`, `F`, or on a Mac the Cmd sign and `F`.
    pub fn chips(self) -> Vec<String> {
        let held = if MAC {
            [(self.meta, "\u{2303}"), (self.alt, "\u{2325}"), (self.shift, "\u{21e7}"), (self.ctrl, "\u{2318}")]
        } else {
            let win = if cfg!(windows) { "Win" } else { "Super" };
            [(self.ctrl, "Ctrl"), (self.alt, "Alt"), (self.shift, "Shift"), (self.meta, win)]
        };
        let mut v: Vec<String> = held.iter().filter(|h| h.0).map(|h| h.1.to_owned()).collect();
        v.push(match self.key {
            Key::Char(c) => c.to_uppercase().collect(),
            k => key_name(k).to_owned(),
        });
        v
    }

    /// The chord as one line: `Ctrl+F`, or on a Mac the Cmd sign before `F`.
    pub fn shown(self) -> String {
        self.chips().join(if MAC { "" } else { "+" })
    }
}

/// The named keys, for a saved chord to be read back.
const NAMED: [Key; 17] = [
    Key::Backspace,
    Key::Delete,
    Key::Escape,
    Key::Enter,
    Key::Tab,
    Key::Space,
    Key::Up,
    Key::Down,
    Key::Left,
    Key::Right,
    Key::PageUp,
    Key::PageDown,
    Key::Home,
    Key::End,
    Key::PlayPause,
    Key::NextTrack,
    Key::PrevTrack,
];

fn key_name(k: Key) -> &'static str {
    const F: [&str; 12] = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"];
    match k {
        Key::Backspace => "Backspace",
        Key::Delete => "Delete",
        Key::Escape => "Esc",
        Key::Enter => "Enter",
        Key::Tab => "Tab",
        Key::Space => "Space",
        Key::Up => "Up",
        Key::Down => "Down",
        Key::Left => "Left",
        Key::Right => "Right",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::Home => "Home",
        Key::End => "End",
        Key::PlayPause => "PlayPause",
        Key::NextTrack => "NextTrack",
        Key::PrevTrack => "PrevTrack",
        Key::F(n) => F.get(usize::from(n.max(1)) - 1).copied().unwrap_or("F12"),
        Key::Char(_) => "",
    }
}

#[cfg(test)]
mod tests {
    use super::Chord;
    use crate::state::{Key, Mods};

    #[test]
    fn a_chord_saves_and_reads_back_with_each_modifier() {
        let all = Mods { ctrl: true, shift: true, alt: true, meta: true };
        for m in [Mods::default(), Mods { ctrl: true, ..Mods::default() }, Mods { alt: true, ..Mods::default() }, all] {
            for k in [Key::Char('f'), Key::Char(','), Key::Char('+'), Key::F(11), Key::Left, Key::PageDown, Key::Space]
            {
                let c = Chord::of(k, m);
                assert_eq!(Chord::parse(&c.save()), Some(c), "{}", c.save());
            }
        }
        assert_eq!(Chord::of(Key::Char('?'), Mods::default()), Chord::char('/').shift(), "? is Shift with /");
        assert_eq!(Chord::of(Key::Char('F'), Mods::default()), Chord::char('f').shift());
        assert_eq!(Chord::parse("z"), Some(Chord::char('z')), "a key saved alone, as before, reads as itself");
        assert_eq!(Chord::parse("\0"), None, "and a key given up reads as none");
        assert_eq!(Chord::parse("ctrl+="), Some(Chord::char('=').ctrl()));
    }

    #[test]
    fn the_system_keys_are_refused() {
        if cfg!(target_os = "macos") {
            assert!(Chord::char('q').ctrl().reserved(false));
            assert!(!Chord::char('q').ctrl().reserved(true), "but Quit keeps Cmd+Q");
        } else {
            assert!(Chord::on(Key::F(4)).alt().reserved(false));
            assert!(Chord::on(Key::Delete).ctrl().alt().reserved(false));
            assert_eq!(Chord::char('f').ctrl().shown(), "Ctrl+F");
            assert_eq!(Chord::on(Key::Left).shift().alt().shown(), "Alt+Shift+Left");
        }
        assert!(!Chord::char('f').ctrl().reserved(false));
    }
}
