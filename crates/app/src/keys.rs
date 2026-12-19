//! Where a key sits, for the deck keys to stay in the same places on a Greek, German or French layout.

/// The keys a US layout has, in rows as the X server numbers them from its first key, Escape.
const X11_ROWS: [(u8, &str); 4] =
    [(10, "1234567890-="), (24, "qwertyuiop[]"), (38, "asdfghjkl;'`"), (52, "zxcvbnm,./")];

/// The US character on the key with X keycode `code`.
pub fn x11(code: u8) -> Option<char> {
    if code == 51 {
        return Some('\\');
    }
    X11_ROWS.iter().find_map(|&(from, row)| row.chars().nth(usize::from(code.checked_sub(from)?)))
}

/// The US character on the key with Android key code `code`.
pub fn android(code: u32) -> Option<char> {
    let at = |from: u32, row: &str| row.chars().nth(usize::try_from(code.checked_sub(from)?).ok()?);
    match code {
        7..=16 => at(7, "0123456789"),
        29..=56 => at(29, "abcdefghijklmnopqrstuvwxyz,."),
        68..=76 => at(68, "`-=[]\\;'/"),
        _ => None,
    }
}

/// The character a key press stands for: where it sits for the deck keys, so every layout plays the same
/// places, but what it reads for Ctrl shortcuts on a Latin layout, so Ctrl+Z undoes where Z is printed.
pub fn deck_char(typed: char, placed: Option<char>, ctrl: bool) -> char {
    match placed {
        Some(p) if !(ctrl && typed.is_ascii()) => p,
        _ => typed,
    }
}

#[cfg(test)]
mod tests {
    use crate::state::{Key, Mods, State};

    #[test]
    fn the_same_place_plays_the_same_deck_key_on_any_layout() {
        // D, X and Y where a US keyboard has them, as X numbers its keys.
        assert_eq!((super::x11(40), super::x11(53), super::x11(29)), (Some('d'), Some('x'), Some('y')));
        assert_eq!((super::android(32), super::android(52), super::android(74)), (Some('d'), Some('x'), Some(';')));
        // Greek types delta on D and chi on X; German puts Z where US has Y.
        assert_eq!(super::deck_char('δ', super::x11(40), false), 'd');
        assert_eq!(super::deck_char('z', super::x11(29), false), 'y');
        assert_eq!(super::deck_char('z', super::x11(29), true), 'z', "Ctrl+Z is where Z is printed");
        assert_eq!(super::deck_char('φ', super::x11(41), true), 'f', "Ctrl+F on Greek still searches");
        let mut s = State::new(None, |_| None, None, 48_000);
        let chi = Key::Char(super::deck_char('χ', super::x11(53), false));
        s.key(chi, Mods::default());
        s.key_up(chi);
        assert!(s.decks[0].pfl, "chi, where X is, turns deck A's headphones on as X does");
    }
}
