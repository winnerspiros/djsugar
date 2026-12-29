//! The Games tab: the games to pick from, and the one open.

pub mod karaoke;

use sugar_layout::Rect;
use sugar_ui::{Painter, Weight, rgb};

use crate::listen::glass::{self, Mark};
use crate::listen::motion::{self, BOUNCE, GLIDE, Springs};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};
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

/// A game on the list: its name, a short line on it, its mark and its colour.
pub struct Game {
    pub name: &'static str,
    pub line: &'static str,
    pub mark: Mark,
    pub colour: u32,
}

/// The games, with a line on each.
pub const GAMES: [Game; 1] =
    [Game { name: "Karaoke", line: "Sing along with the voice taken out", mark: Mark::Karaoke, colour: rgb(0xff4fa8) }];

#[derive(Default)]
pub struct Games {
    pub open: Option<u8>,
    pub karaoke: karaoke::Karaoke,
    /// The list's springs: tiles rising in as the tab opens and giving under a finger.
    pub springs: Springs,
}

/// The list's grid: the gap between tiles and a tile's height, in points.
pub const GAP: f32 = 14.0;
pub const TILE_H: f32 = 116.0;
/// The widest the list grows to, and the narrowest a tile is before the grid drops a column.
pub const MAX_W: f32 = 980.0;
const TILE_MIN: f32 = 300.0;

const K_ENTER: u32 = 1;
const K_PRESS: u32 = 2;

/// The side margin, as the player's page takes it.
fn pad(r: Rect) -> f32 {
    (r.w * 0.06).clamp(16.0, 30.0)
}

/// The tiles' places in `r`: as many columns as fit, centred, under the header.
pub fn tiles(r: Rect) -> Vec<Rect> {
    let cw = (r.w - pad(r) * 2.0).min(MAX_W);
    let x0 = r.x + (r.w - cw) * 0.5;
    let cols = (((cw + GAP) / (TILE_MIN + GAP)).floor() as usize).clamp(1, 3);
    let tw = (cw - GAP * (cols - 1) as f32) / cols as f32;
    let top = r.y + if r.w < 600.0 { 112.0 } else { 136.0 };
    (0..GAMES.len())
        .map(|n| {
            let (c, row) = (n % cols, n / cols);
            Rect::new(x0 + c as f32 * (tw + GAP), top + row as f32 * (TILE_H + GAP), tw, TILE_H)
        })
        .collect()
}

/// The Games tab in `r`: the open game under a bar with the way back, or the games as tiles of glass.
pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, theme::BACKDROP);
    if s.games.open.is_some() {
        return karaoke::draw(p, s, r);
    }
    s.games.springs.begin();
    // A soft light behind the header, in the first game's colour.
    p.glow(r.x + r.w * 0.1, r.y - 140.0, r.w * 0.8, 240.0, 120.0, 110.0, fade(GAMES[0].colour, 0x12));
    let cw = (r.w - pad(r) * 2.0).min(MAX_W);
    let x0 = r.x + (r.w - cw) * 0.5;
    let rise = s.games.springs.from(motion::key(K_ENTER, 0), 0.0, 1.0, GLIDE, 0.001);
    let lift = motion::snap((1.0 - rise) * 14.0, p.scale());
    let a = (rise.clamp(0.0, 1.0) * 255.0) as u32;
    let big = if r.w < 600.0 { 30.0 } else { 36.0 };
    p.text(x0, r.y + 22.0 + big + lift, theme::style(big, Weight::Bold, fade(TEXT, a)), "Games");
    p.text(
        x0,
        r.y + 50.0 + big + lift,
        theme::style(14.0, Weight::Regular, fade(DIM, a)),
        "Play along with your music",
    );
    for (n, c) in tiles(r).into_iter().enumerate() {
        let g = &GAMES[n];
        let t = Target::Games(Tap::Open(n as u8));
        // Each tile rises in a beat after the one before it, and gives under a finger with a spring.
        let k = s.games.springs.from(motion::key(K_ENTER, 1 + n as u32), 0.0, 1.0, GLIDE, 0.001);
        let k = (k - n as f32 * 0.08).clamp(0.0, 1.0);
        let size = s.games.springs.press(motion::key(K_PRESS, n as u32), s.pressed(t), 0.96, BOUNCE);
        let lit = s.lit(t);
        let mut d = glass::scaled(c, size);
        d.y += motion::snap((1.0 - k) * 24.0, p.scale());
        glass::pane(p, d, 20.0, g.colour, k);
        p.gradient(d.x, d.y, d.w, d.h, 20.0, fade(g.colour, if lit { 0x2a } else { 0x14 }), fade(g.colour, 0), 0.0, 0);
        let side = 64.0;
        let ic = Rect::new(d.x + 18.0, d.y + (d.h - side) * 0.5, side, side);
        glass::icon(p, ic, g.colour, g.mark);
        let tx = ic.x + side + 16.0;
        let tw = (d.x + d.w - 40.0 - tx).max(0.0);
        let alpha = (k * 255.0) as u32;
        p.text(tx, d.y + 40.0, theme::style(20.0, Weight::Bold, fade(TEXT, alpha)), g.name);
        p.text_in(tx, d.y + 62.0, tw, theme::style(13.0, Weight::Regular, fade(DIM, alpha)), g.line);
        let stat = stat_of(s, n);
        p.text(tx, d.y + d.h - 16.0, theme::style(12.0, Weight::Semibold, fade(g.colour, alpha)), &stat);
        // A chevron on the right says the tile opens.
        let (vx, vy) = (d.x + d.w - 22.0, d.y + d.h * 0.5);
        p.line((vx - 4.0, vy - 6.0), (vx + 2.0, vy), 2.0, fade(DIM, alpha));
        p.line((vx + 2.0, vy), (vx - 4.0, vy + 6.0), 2.0, fade(DIM, alpha));
        hit(s, c, t);
    }
}

/// A short line of how far a game has come: songs ready and songs sung.
fn stat_of(s: &State, n: usize) -> String {
    match n {
        0 => {
            let k = &s.games.karaoke;
            match (k.files.len(), k.recent.len()) {
                (0, 0) => "Any song in your library".into(),
                (f, 0) => format!("{f} songs ready"),
                (0, r) => format!("{r} sung lately"),
                (f, r) => format!("{f} songs ready \u{b7} {r} sung lately"),
            }
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::View;

    fn painter() -> Painter {
        Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")))
    }

    /// Games stands on a phone at the very scale the player does, and its tiles, header and words fit the screen.
    #[test]
    fn games_on_an_upright_phone_share_the_players_scale_and_fit() {
        let mut s = State::new(None, |_| None, None, 48_000);
        let (pixels, device, boost) = ((1080, 2316), 2.6 * 0.45, 0.9 / 0.45);
        s.view = View::Lib;
        let player = crate::page_device(&s, device, boost, pixels);
        s.view = View::Games;
        let games = crate::page_device(&s, device, boost, pixels);
        assert_eq!(player, games, "Games is drawn at the player's scale");
        assert!(games > device, "the upright pages are drawn larger than the decks");
        s.view = View::Dj;
        assert_eq!(crate::page_device(&s, device, boost, pixels), device);
        s.view = View::Games;
        // A desktop keeps its own scale.
        assert_eq!(crate::page_device(&s, 1.0, boost, (1920, 1080)), 1.0);

        let mut p = painter();
        let (w, h) = (pixels.0 as f32 / games, pixels.1 as f32 / games);
        for _ in 0..3 {
            s.tick();
            p.begin(games);
            crate::sugar::paint(&mut p, &mut s, w, h);
        }
        let shown: Vec<Rect> =
            s.hits.iter().filter(|h| matches!(h.target, Target::Games(Tap::Open(_)))).map(|h| h.rect).collect();
        assert_eq!(shown.len(), GAMES.len());
        let title = p.text_width(theme::style(20.0, Weight::Bold, TEXT), GAMES[0].name);
        for c in &shown {
            assert!(c.x >= 0.0 && c.x + c.w <= w + 0.01 && c.y >= 0.0 && c.y + c.h <= h, "{c:?} off a {w}x{h} screen");
            assert!(c.h >= 44.0 && c.w >= 200.0, "a thumb's tile: {c:?}");
            assert!(18.0 + 64.0 + 16.0 + title + 40.0 <= c.w, "the name fits its tile");
        }
        for (i, a) in shown.iter().enumerate() {
            for b in &shown[i + 1..] {
                let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "tiles overlap: {a:?} {b:?}");
            }
        }
    }

    /// The grid lays out on a desktop too: centred, within its widest.
    #[test]
    fn the_grid_keeps_within_the_screen_on_a_desktop() {
        for (w, h) in [(1920.0, 1080.0), (1280.0, 800.0), (380.0, 820.0)] {
            for c in tiles(Rect::new(0.0, 0.0, w, h)) {
                assert!(c.x >= 0.0 && c.x + c.w <= w && c.w <= MAX_W, "{w}x{h}: {c:?}");
            }
        }
    }

    /// Karaoke's tile carries its own drawn mark.
    #[test]
    fn karaoke_draws_its_icon() {
        let mut p = painter();
        p.begin(2.0);
        let before = p.quads().len();
        glass::mark(&mut p, Mark::Karaoke, (50.0, 50.0), 20.0, TEXT);
        assert!(p.quads().len() >= before + 6, "a microphone and two rings of sound");
        assert!(GAMES.iter().any(|g| g.name == "Karaoke" && g.mark == Mark::Karaoke));
    }

    /// A frame of the list costs little, and the list rests once it has risen in.
    #[test]
    fn the_list_is_cheap_and_comes_to_rest() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Games;
        s.games.springs.step = Some(1.0 / 60.0);
        let mut p = painter();
        let mut moving = true;
        let t = std::time::Instant::now();
        for _ in 0..120 {
            p.begin(2.36);
            draw(&mut p, &mut s, Rect::new(0.0, 0.0, 458.0, 981.0));
            moving = s.games.springs.moving();
        }
        let each = t.elapsed() / 120;
        assert!(!moving, "the tiles came to rest within two seconds");
        assert!(each < std::time::Duration::from_millis(8), "a frame of the list took {each:?}");
    }
}
