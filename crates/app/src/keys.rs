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
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        s.key(Key::Char(super::deck_char('φ', super::x11(41), true)), ctrl);
        assert!(s.search_focus, "Ctrl with phi, where F is, opens the search");
    }

    /// Opens the keyboard page with `action` waiting, then presses `key` with `m` and lets it go.
    fn bind(s: &mut State, action: char, key: Key, m: Mods) {
        s.prefs = Some(3);
        s.press(crate::state::Target::Bind(action), 0.0, 0.0);
        s.key(key, m);
        s.key_up(key);
    }

    #[test]
    fn a_combination_is_bound_with_each_modifier_and_plays() {
        use crate::chord::Chord;
        use crate::settings::key_of;
        let mut s = State::new(None, |_| None, None, 48_000);
        for (m, want) in [
            (Mods { ctrl: true, ..Mods::default() }, Chord::char('j').ctrl()),
            (Mods { shift: true, alt: true, ..Mods::default() }, Chord::char('j').shift().alt()),
            (Mods { meta: true, ..Mods::default() }, Chord { meta: true, ..Chord::char('j') }),
            (Mods::default(), Chord::on(Key::F(3))),
        ] {
            let key = if want.key == Key::F(3) { Key::F(3) } else { Key::Char('j') };
            bind(&mut s, 't', key, m);
            assert_eq!(key_of(&s.binds, 't'), Some(want), "{m:?}");
        }
        assert_eq!(s.binding, None, "each one ends the wait");
        s.prefs = None;
        s.key(Key::F(3), Mods::default());
        assert!(s.decks[0].pfl, "F3 now turns deck A's headphones on");
        bind(&mut s, 't', Key::Escape, Mods::default());
        assert_eq!(key_of(&s.binds, 't'), Some(Chord::on(Key::F(3))), "Escape gives up and keeps the key");
        bind(&mut s, 't', Key::Backspace, Mods::default());
        assert_eq!(key_of(&s.binds, 't'), None, "Backspace takes it away");
    }

    #[test]
    fn a_taken_chord_asks_and_a_system_one_is_refused() {
        use crate::chord::Chord;
        use crate::settings::{key_of, resolve};
        let mut s = State::new(None, |_| None, None, 48_000);
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        bind(&mut s, 'd', Key::Char('f'), ctrl);
        assert_eq!(s.capture.clash, Some(('d', Chord::char('f').ctrl(), 'F')), "Ctrl+F is the search's");
        assert_eq!(key_of(&s.binds, 'd'), Some(Chord::char('z')), "nothing moves before the answer");
        s.press(crate::state::Target::BindSwap, 0.0, 0.0);
        assert_eq!(resolve(&s.binds, Chord::char('f').ctrl()), Some('d'));
        assert_eq!(key_of(&s.binds, 'F'), Some(Chord::char('z')), "a swap gives search play's old key");
        bind(&mut s, 'l', Key::Char('z'), Mods::default());
        s.press(crate::state::Target::BindTake, 0.0, 0.0);
        assert_eq!(key_of(&s.binds, 'F'), None, "taking it leaves search without one");
        if !cfg!(target_os = "macos") {
            bind(&mut s, 'l', Key::F(4), Mods { alt: true, ..Mods::default() });
            assert_eq!(s.capture.refused, Some(Chord::on(Key::F(4)).alt()));
            assert_eq!(s.binding, Some('l'), "and it waits for another");
            assert_eq!(key_of(&s.binds, 'l'), Some(Chord::char('z')));
        }
    }

    #[test]
    fn ctrl_alt_and_a_digit_opens_the_page_at_that_place() {
        use crate::state::View;
        let mut s = State::new(None, |_| None, None, 48_000);
        let m = Mods { ctrl: true, alt: true, ..Mods::default() };
        for (c, want) in
            [('1', View::Dj), ('3', View::Lib), ('5', View::Stream), ('9', View::Create), ('0', View::Games)]
        {
            s.key(Key::Char(c), m);
            s.key_up(Key::Char(c));
            assert_eq!(s.view, want, "Ctrl+Alt+{c}");
        }
    }
}
