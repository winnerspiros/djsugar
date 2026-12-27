//! The Games tab: the games to pick from, and the one open.

pub mod karaoke;

use sugar_layout::Rect;
use sugar_ui::{Painter, Weight};

use crate::state::{State, Target};
use crate::sugar::hit;
use crate::theme::{self, DIM, TEXT};

/// What a tap in the Games tab does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    /// Opens a game by its place in [`GAMES`].
    Open(u8),
    /// Back to the games from the one open.
    Back,
    Karaoke(karaoke::Tap),
}

/// The games, with a line on each.
pub const GAMES: [(&str, &str); 1] = [("Karaoke", "Sing the songs with their voices taken out, scored by pitch")];

#[derive(Default)]
pub struct Games {
    pub open: Option<u8>,
    pub karaoke: karaoke::Karaoke,
}

/// The Games tab in `r`: the open game under a bar with the way back, or the games as cards.
pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, theme::BACKDROP);
    if let Some(g) = s.games.open {
        let bar = 52.0;
        let back = Rect::new(r.x + 8.0, r.y + 2.0, 96.0, 48.0);
        let down = s.pressed(Target::Games(Tap::Back));
        theme::labelled(p, back, "< Games", 15.0, false, down, theme::ACCENT);
        hit(s, back, Target::Games(Tap::Back));
        let name = GAMES.get(usize::from(g)).map_or("", |g| g.0);
        p.text(back.x + back.w + 14.0, r.y + 33.0, theme::style(19.0, Weight::Bold, TEXT), name);
        let body = Rect::new(r.x, r.y + bar, r.w, r.h - bar);
        return karaoke::draw(p, s, body);
    }
    let pad = 16.0;
    p.text(r.x + pad, r.y + 40.0, theme::style(26.0, Weight::Bold, TEXT), "Games");
    let cw = (r.w - pad * 2.0).min(420.0);
    for (n, (name, line)) in GAMES.iter().enumerate() {
        let c = Rect::new(r.x + pad, r.y + 60.0 + n as f32 * 104.0, cw, 92.0);
        let t = Target::Games(Tap::Open(n as u8));
        theme::control(p, c, 14.0, false, s.pressed(t), theme::ACCENT);
        p.text(c.x + 18.0, c.y + 38.0, theme::style(19.0, Weight::Bold, TEXT), name);
        p.text_in(c.x + 18.0, c.y + 64.0, c.w - 36.0, theme::style(13.0, Weight::Regular, DIM), line);
        hit(s, c, t);
    }
}
