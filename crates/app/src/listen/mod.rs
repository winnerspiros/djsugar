//! Listen: the app as a music player, on the same decks and Automix the DJ uses underneath. Pages of covers,
//! the library, songs found online and the lists lie under a bar of glass; the song playing is a strip above it
//! that opens into a page coloured by its cover. On its side, the song playing stays on the left.

pub(crate) mod alike;
pub(crate) mod browse;
pub(crate) mod cheer;
pub(crate) mod equalizer;
mod find;
pub(crate) mod glass;
mod history;
mod liquid;
pub(crate) mod motion;
pub(crate) mod now;
pub(crate) mod online;
pub(crate) mod pages;
pub(crate) mod pinch;
pub(crate) mod rating;
mod split;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use crate::library::{Entry, Source};
use crate::state::{Art, LISTEN_HOME, LISTEN_LIBRARY, LISTEN_LISTS, LISTEN_SEARCH, State, Target, View};
use crate::sugar::fade;
use glass::{BLACK, Mark, NIGHT, Palette, SOFT, TEXT, WHITE, dim, mark, mix};
use motion::{GLIDE, SETTLE, SNAP, Scroll, Springs, key};
pub use pages::LIKED;
pub(crate) use pages::ranked;

/// The glass bar of pages at the foot.
const NAV: f32 = 66.0;
/// The strip of the song playing, above it.
const MINI: f32 = 68.0;
/// The room between the bars, and under the lower one.
const GAP: f32 = 10.0;
/// A marks' ink on a light button.
const INK: u32 = sugar_ui::rgb(0x111114);

/// How songs come round again.
pub const REPEAT_ALL: u8 = 0;
pub const REPEAT_ONE: u8 = 1;
pub const REPEAT_OFF: u8 = 2;
/// The minutes a sleep timer can be set to.
pub const SLEEP: [u64; 3] = [15, 30, 60];

/// What a spring moves: half of its key.
const K_SHEET: u32 = 1;
const K_QUEUE: u32 = 2;
const K_NAV: u32 = 3;
const K_PAGE: u32 = 4;
const K_PRESS: u32 = 5;
const K_TILE: u32 = 6;
const K_CARD: u32 = 7;
const K_BAR: u32 = 8;
const K_ART: u32 = 9;
const K_HEART: u32 = 10;
const K_PALETTE: u32 = 11;
const K_ROW: u32 = 12;
const K_FOUND: u32 = 13;
const K_WHO: u32 = 14;
const K_WORDS: u32 = 15;
const K_HISTORY: u32 = 16;
const K_FILM: u32 = 17;
const K_ALIKE: u32 = 18;
const K_FIND: u32 = 19;
/// How long the full-screen video's controls stay after a touch.
pub const FILM_AWAKE: std::time::Duration = std::time::Duration::from_secs(3);
/// How long full screen waits for a video that stopped showing (a sharper one taking over, the song changing)
/// before it gives the page back.
const FILM_GONE: std::time::Duration = std::time::Duration::from_secs(1);

/// The lists that move under a finger: the home page, what plays next, and what the search found.
pub const SCROLL_HOME: usize = 0;
pub const SCROLL_QUEUE: usize = 1;
pub const SCROLL_SEARCH: usize = 2;
pub const SCROLL_ARTIST: usize = 3;
pub const SCROLL_LISTS: usize = 4;
/// The library's place, which the DJ's library keeps: this only carries a fling of it.
pub const SCROLL_LIBRARY: usize = 5;
pub const SCROLL_HISTORY: usize = 6;
/// The related songs beside the song playing.
pub const SCROLL_ALIKE: usize = 7;
/// How far a page of the player (Home, History) is pulled past its top to look again.
pub const PULL_TO_REFRESH: f32 = 56.0;

/// What the player keeps between frames.
#[derive(Debug)]
pub struct Player {
    springs: Springs,
    /// The listener's equalizer: its settings and its sheet.
    pub eq: equalizer::Equalizer,
    pub scroll: [Scroll; 8],
    /// Where each of those lists was last drawn, for the wheel.
    pub areas: [Rect; 8],
    /// The song playing has its page open over the rest.
    pub open: bool,
    /// What plays next is open.
    pub queue: bool,
    /// How far a finger has pulled the song's page down: open over the pages upright, or given the screen on
    /// its side.
    pub pull: f32,
    /// How far a finger has pulled the full-screen video down.
    pub film_pull: f32,
    /// How fast the finger pulling either went, in points a second, down being more than nothing; and when it
    /// last moved, so the speed is the same at any rate the screen reports it.
    pull_speed: f32,
    pull_last: Option<Instant>,
    /// Since when no video has shown while full screen was asked for: a moment's gap does not end it.
    film_lost: Option<Instant>,
    /// When the mouse last pressed on the music video, to tell a double click.
    pub film_click: Option<Instant>,
    /// Which song's words the log was told the width of, by where they are held and how many lines.
    pub words_told: (usize, usize),
    /// Where the floating player last drew the cover, and its title as left, baseline, width and size.
    pub mini_at: (Rect, Rect),
    /// Whether the song's page, on its way down, drew the cover and the title on their way to the floating
    /// player last frame: it leaves its own out meanwhile, or each would show twice.
    pub carried: (bool, bool),
    /// How far a finger has pulled what plays next down by its head.
    pub queue_pull: f32,
    /// Which way that finger was last going, down being more than nothing; and how tall the sheet it pulls is.
    pub queue_way: f32,
    pub queue_tall: f32,
    /// How far the cover has been slid sideways, by a finger or on its way back; and which way the finger on
    /// it is going, once it is clear: along for another song, or down to close.
    pub swipe: f32,
    pub across: Option<bool>,
    /// Songs come in a shuffled order: where in the list shown it starts, and its stride through it.
    pub shuffle: Option<(usize, usize)>,
    pub repeat: u8,
    /// When the music stops by itself, and which of [`SLEEP`] that was.
    pub sleep: Option<(Instant, usize)>,
    /// The cover the colours were taken from; those colours, the ones they are leaving, and the ones shown.
    palette: (u64, [Palette; 3]),
    covers: Covers,
    /// The artists with the most songs, each by one of its songs and their number, for the library as counted.
    artists: (usize, Vec<(u32, u8, u32)>),
    /// The songs picked for the listener, and what they were picked for: the library's size, the song last
    /// played, the day and how many.
    suggested: ((usize, u32, u64, usize), Vec<u32>),
    /// What songs were last asked to be picked from what is streamed for, and when: the library's size, the song
    /// last played and how many are followed.
    picked_for: Option<((usize, u32, usize), std::time::Instant)>,
    /// What the picks would be asked for, and since when it has not changed: launch fills the library, the
    /// history and the artists followed one after another, and the picks wait for them to settle.
    pick_settling: Option<((usize, u32, usize), std::time::Instant)>,
    bounds: Rect,
    /// The bubbles adrift behind the pages.
    pub liquid: liquid::Liquid,
    /// The bubbles and lights wander slowly by themselves: paced apart from what a finger moves.
    pub drift: bool,
    /// Where the lying phone's seam between the song playing and the pages sits.
    pub split: split::Split,
    /// The colour the bubbles lean to: the cover's, warmed or cooled by the song's temper.
    pub bubble_tint: u32,
    /// Something drawn last frame is smooth at sixty frames a second: bubbles adrift, words sung, the music's pictures.
    pub smooth: bool,
    /// The song's cover blurred to a haze for its page to lie on, and the cover it was made from.
    haze: Option<(u64, crate::state::Art)>,
    /// The haze it took the place of and when, fading out under it.
    haze_was: (Option<crate::state::Art>, Option<Instant>),
    /// The picture in the cover's place before, the one now, and when that one came.
    cover_slot: (Option<crate::state::Art>, Option<crate::state::Art>, Option<Instant>),
    /// Each song's temper as first seen, by its key's hash: what comes of it later must not move its words.
    tempers: std::cell::RefCell<Vec<(u64, now::Temper)>>,
    /// The words of the song as laid out, and what for.
    words_laid: Option<now::Words>,
    /// The sung lines over the video as last broken into rows, by deck, song, line, width and size.
    subs_laid: [Option<(now::SubKey, sugar_ui::Rows, f32)>; 2],
    /// Where the drop of the bar of pages was last frame, for how fast it goes.
    nav_was: Option<f32>,
    /// What is shown from outside the library.
    pub online: online::Online,
    /// What is typed goes to the search; its words, when they last changed, and the library's songs they find.
    pub typing: bool,
    pub words: String,
    typed: Option<Instant>,
    local: (String, usize, Vec<u32>),
    /// The song playing was picked by itself, so songs like it follow; the song they were last asked for, and
    /// the names of those heard this way.
    pub radio: bool,
    pub radio_for: Option<String>,
    pub heard: Vec<String>,
    /// The songs lined up to follow, in the order the radio of the first song gave them: kept to rather than
    /// asked again for each song, so a mix stays on one sound instead of wandering; topped up from the song
    /// playing as it runs low.
    pub station: Vec<sugar_net::Hit>,
    /// The songs the station was last topped up from.
    pub station_from: Option<String>,
    /// Songs like each song, as asked for it, kept so going back or on asks nothing again; and how many asks
    /// there have been.
    pub related: Vec<(String, Vec<sugar_net::Hit>)>,
    pub related_asks: u32,
    /// Songs whose ask for related songs came back empty, and when: asked again after a while, never kept.
    pub related_failed: Vec<(String, std::time::Instant)>,
    /// Which artists the owner lets play and which he passes over, for choosing the songs to line up.
    pub taste: crate::related::Taste,
    /// Next pressed again and again: only the song the presses end on is fetched.
    pub pressed: crate::related::Presses,
    /// The related songs and Home's picks as kept across launches.
    pub kept: crate::related_kept::Kept,
    /// Each deck's load that has been heard: a song that has played is never the next one again.
    pub spent: [u64; 2],
    /// The load of each deck that brought no song: the line passes over it.
    pub failed: [u64; 2],
    /// Loads that brought no song, one after another, and when the line may try again: offline, every song
    /// fails, and the line must not burn through all of them.
    pub failed_in_row: u32,
    pub retry_at: Option<std::time::Instant>,
    /// The songs asked for next by a swipe along their row, in the order asked: they come before the list's
    /// own and the station's.
    pub up_next: Vec<Up>,
    /// A row being swiped along to put its song on [`Self::up_next`].
    pub row_swipe: Option<RowSwipe>,
    /// A row of Next up held to be moved: which of [`crate::state::State::listen_movable`], and where the
    /// finger is.
    pub held: Option<(usize, f32)>,
    /// The menu held open over a song, and how far it has come open or gone.
    pub menu: Option<SongMenu>,
    /// The visualizer's two ways, offered over its button: the top of the button's middle.
    pub vis_pick: Option<(f32, f32)>,
    /// Where they were last offered, drawn while they fold away.
    pub vis_was: Option<(f32, f32)>,
    /// The full-screen video's two ways of showing the words, offered under its mic: the foot of the mic's
    /// middle; and where they were last offered, drawn while they fold away.
    pub words_pick: Option<(f32, f32)>,
    pub words_was: Option<(f32, f32)>,
    /// The menu last open, drawn while it goes.
    pub menu_was: Option<SongMenu>,
    /// How many rows of Next up come before those that can be moved, as last drawn.
    pub queued_lines: usize,
    /// A row swiped off Next up, sliding away: its title and artist, where it was and how far it had gone.
    pub leaving: Option<(String, String, f32, f32)>,
    /// The song last swiped off Next up, its place among those asked for, and when: put back by Undo.
    pub undo: Option<(Up, usize, std::time::Instant)>,
    /// The related songs' sheet drawn down by the finger, as Next up's is.
    pub alike_pull: Pull,
    /// How tall the related songs' sheet was drawn.
    pub alike_tall: f32,
    /// Songs of the list moved up into [`Self::up_next`]: passed over once when the list comes to them.
    pub passed: Vec<u32>,
    /// Where the queue's rows were last drawn: the top of the first that can be moved, scrolled.
    pub queued_top: f32,
    /// The History page's lines and what they were laid out from.
    history: history::Laid,
    /// The music video covers the whole window, nothing of the page under it drawn.
    pub film_whole: bool,
    /// When the full-screen video was last touched: its controls show for a while after.
    pub film_woke: Option<Instant>,
    /// The search over full screen: whether it is open or going, and since when.
    pub film_find: Option<(bool, Instant)>,
    /// Where the video last stood on the page, and its corners' radius: full screen grows from there.
    film_from: (Rect, f32),
    /// Two fingers on the song's page, pulling the video open or giving it back.
    pub pinch: Option<pinch::Pinch>,
    /// Where the music video shows this frame, on the page or over the window; none while it does not.
    pub film_spot: Option<Rect>,
    /// The tab of the bar of pages last pressed while it was shown, and when: a second press soon after is
    /// the quicker one that also looks again.
    tab_tap: Option<(u8, Instant)>,
    /// Rows sliding into line as they first come into sight, for every list.
    pub arrivals: motion::Arrivals,
    /// The answer to a thumb on Flow, while it shows.
    pub cheer: cheer::Cheer,
    /// The thumb the song playing holds on Flow and its level, shown on the buttons.
    pub rating: rating::Rating,
    /// Reduce motion as last drawn, so the frame clock knows whether a halo breathes.
    pub calm: bool,
    /// When a page last looked again, for the ring that turns until the answer is in to give up in time.
    pub looked: Option<Instant>,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            springs: Springs::default(),
            eq: equalizer::Equalizer::load(),
            scroll: [Scroll::default(); 8],
            areas: [Rect::default(); 8],
            open: false,
            queue: false,
            pull: 0.0,
            film_pull: 0.0,
            pull_speed: 0.0,
            pull_last: None,
            film_lost: None,
            film_click: None,
            words_told: (0, 0),
            mini_at: (Rect::default(), Rect::default()),
            carried: (false, false),
            queue_pull: 0.0,
            queue_way: 0.0,
            queue_tall: 0.0,
            swipe: 0.0,
            across: None,
            shuffle: None,
            repeat: REPEAT_ALL,
            sleep: None,
            palette: (u64::MAX, [Palette::default(); 3]),
            covers: Covers::default(),
            artists: (usize::MAX, Vec::new()),
            suggested: ((usize::MAX, 0, 0, 0), Vec::new()),
            picked_for: None,
            pick_settling: None,
            bounds: Rect::default(),
            liquid: liquid::Liquid::default(),
            drift: false,
            split: split::Split::default(),
            bubble_tint: WHITE,
            smooth: false,
            haze: None,
            words_laid: None,
            subs_laid: [None; 2],
            haze_was: (None, None),
            cover_slot: (None, None, None),
            tempers: std::cell::RefCell::new(Vec::new()),
            nav_was: None,
            online: online::Online::default(),
            typing: false,
            words: String::new(),
            typed: None,
            local: (String::new(), usize::MAX, Vec::new()),
            radio: false,
            radio_for: None,
            heard: Vec::new(),
            station: Vec::new(),
            station_from: None,
            spent: [0; 2],
            failed: [0; 2],
            failed_in_row: 0,
            retry_at: None,
            related: Vec::new(),
            taste: crate::related::Taste::default(),
            pressed: crate::related::Presses::default(),
            kept: crate::related_kept::Kept::default(),
            related_asks: 0,
            related_failed: Vec::new(),
            up_next: Vec::new(),
            held: None,
            passed: Vec::new(),
            queued_lines: 0,
            menu: None,
            vis_pick: None,
            vis_was: None,
            words_pick: None,
            words_was: None,
            menu_was: None,
            film_whole: false,
            film_woke: None,
            film_find: None,
            film_from: (Rect::default(), 0.0),
            pinch: None,
            film_spot: None,
            tab_tap: None,
            arrivals: motion::Arrivals::default(),
            cheer: cheer::Cheer::default(),
            rating: rating::Rating::default(),
            calm: false,
            looked: None,
            leaving: None,
            undo: None,
            alike_pull: Pull::default(),
            alike_tall: 0.0,
            queued_top: 0.0,
            row_swipe: None,
            history: history::Laid::default(),
        }
    }
}

/// The menu held open over a song of the player's pages: the song as it was touched, and where.
#[derive(Clone, Copy, Debug)]
pub struct SongMenu {
    pub what: Target,
    pub at: (f32, f32),
    /// Showing the playlists to put it on, rather than what can be done with it.
    pub lists: bool,
}

/// What the lines of a [`SongMenu`] do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuLine {
    Play,
    PlayNext,
    Queue,
    Like,
    Lists,
    /// One of the playlists, by place among them: on it the song comes off, else it goes on. Or a new one.
    List(usize),
    NewList,
    /// Off the playlist shown, by place among them.
    Unlist(usize),
    /// A fix for the song: 0 wrong lyrics, 1 retime, 2 earlier, 3 later, 4 wrong song.
    Fix(u8),
}

/// A row of Next up that can be moved: a song asked for next (its place in [`Player::up_next`]), one of the
/// list's or Automix's (the library's song), or one of the station's (its place in [`Player::station`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueRow {
    Up(usize),
    List(u32),
    Station(usize),
}

/// A song asked for next: one of the library's by its key, never by a row that a new sort or scan moves, or one
/// found online with the service it came from.
#[derive(Clone, Debug)]
pub enum Up {
    Track(String),
    Hit(sugar_net::Hit, crate::hub::Service),
}

/// A row swiped along: whose it is ([`Target::ListenSong`] for the library's, else the row's own), how far to
/// the right it is drawn, and whether the finger went along it (`Some(true)`) or down the list.
#[derive(Clone, Copy, Debug)]
pub struct RowSwipe {
    pub what: Target,
    pub dx: f32,
    pub across: Option<bool>,
}

/// How far a row is swiped for its song to go on the queue.
pub const QUEUE_SWIPE: f32 = 88.0;
/// The height of a row of the queue.
pub const QUEUE_ROW: f32 = 58.0;

/// How many songs heard are remembered so the player's line does not bring them again.
const HEARD: usize = 120;

impl Player {
    /// What eases goes by steps a test hands in, so its frames do not wait on the clock.
    #[cfg(test)]
    pub fn stepped(&mut self, dt: f32) {
        self.springs.step = Some(dt);
    }

    /// A song heard, by its key: remembered, the oldest forgotten past HEARD of them so a long session stays small.
    pub fn heard_one(&mut self, key: String) {
        self.heard.push(key);
        if self.heard.len() > HEARD {
            let over = self.heard.len() - HEARD;
            self.heard.drain(..over);
        }
    }
    /// Row `m` of those that can be moved, swiped `dx` along, has come off Next up: it slides on out, named
    /// `names`, and the rows below start where they were and rise into the gap.
    pub fn row_gone(&mut self, m: usize, dx: f32, names: Option<(String, String)>) {
        let n = self.queued_lines + m;
        if let Some((title, by)) = names {
            self.leaving = Some((title, by, self.queued_top + m as f32 * QUEUE_ROW, dx));
            self.springs.set(key(K_ROW, 40_000), dx);
        }
        for b in n..n + 60 {
            self.springs.set(key(K_ROW, 20_000 + b as u32), QUEUE_ROW);
            self.springs.set(key(K_ROW, 30_000 + b as u32), 0.0);
        }
    }

    /// Where among the `n` rows that can be moved a song held at `y` would go.
    pub fn held_slot(&self, y: f32, n: usize) -> usize {
        (((y - self.queued_top) / QUEUE_ROW - 0.5).round().max(0.0) as usize).min(n.saturating_sub(1))
    }
}

/// A sheet drawn down by the finger, Next up's or the related songs': how far, and the way it last went.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pull {
    pub by: f32,
    pub way: f32,
}

impl Pull {
    /// Drawn `dy` further, never above where it rests.
    pub fn drag(&mut self, dy: f32) {
        self.by = (self.by + dy).max(0.0);
        self.way = self.way * 0.6 + dy * 0.4;
    }

    /// Let go on a sheet `tall` high: whether it closes. It follows the way the finger was going; let go at rest,
    /// the nearer end has it.
    pub fn shut(&mut self, tall: f32) -> bool {
        let Pull { by, way } = std::mem::take(self);
        by > 0.0 && (way > 1.5 || (way > -1.5 && by > tall * 0.5))
    }
}

/// How far row `t` is swiped across, on a whole pixel at `scale`: the finger goes by fractions of one, and a
/// row's words standing half a pixel off its ground shake as it follows.
pub(crate) fn swiped(s: &State, t: Target, scale: f32) -> f32 {
    let dx = s.listen.row_swipe.filter(|w| w.what == t && w.across == Some(true)).map_or(0.0, |w| w.dx);
    motion::snap(dx, scale)
}

/// What a swiped row shows behind it, `dx` drawn aside in `r`: a lit strip with a plus, brighter once let go
/// would queue the song.
pub fn swiped_under(p: &mut Painter, r: Rect, dx: f32, lit: u32) {
    if dx <= 0.5 {
        return;
    }
    let armed = dx >= QUEUE_SWIPE;
    let strip = Rect::new(r.x + 4.0, r.y + 3.0, dx.min(r.w - 8.0), r.h - 6.0);
    glass::film(p, strip, 14.0, if armed { 0x3a } else { 0x1c }, 1.0);
    let c = if armed { glass::mix(lit, glass::WHITE, 0.35) } else { glass::SOFT };
    let size = (dx / QUEUE_SWIPE).min(1.0);
    glass::mark(p, glass::Mark::Plus, (strip.x + 26.0, r.y + r.h * 0.5), 7.0 * size, c);
}

/// What a row of Next up swiped to the left shows in the room it leaves, `dx` (negative) aside in `r`: a small
/// round of glass with a fine cross, growing in as the row goes, and blushing red once let go would take it off.
pub fn swiped_off(p: &mut Painter, r: Rect, dx: f32) {
    let k = (-dx / QUEUE_SWIPE).clamp(0.0, 1.0);
    if k <= 0.02 {
        return;
    }
    let armed = -dx >= QUEUE_SWIPE;
    // Centred in the room the row has left, until there is room enough to rest at the edge.
    let room = (-dx).min(r.w);
    let cx = r.x + r.w - (room * 0.5).min(30.0);
    let cy = r.y + r.h * 0.5;
    let rad = 15.0 * (0.6 + 0.4 * k);
    let tint = if armed { sugar_ui::rgb(0xff5d73) } else { WHITE };
    glass::button(p, (cx, cy), rad, tint, if armed { 0x50 } else { (0x20 as f32 * k) as u32 });
    let c = glass::dim(if armed { WHITE } else { SOFT }, k);
    mark(p, Mark::Close, (cx, cy), 4.5 + 1.0 * k, c);
}

/// A song's name as said, for telling one upload of it from another: lower case, without what is in brackets
/// (Official Video, prod. by, a year) or after a dash or bar the uploader added.
pub fn plain_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut depth = 0u32;
    for c in title.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '|' if depth == 0 => break,
            _ if depth == 0 => out.extend(c.to_lowercase()),
            _ => {}
        }
    }
    // "Artist - Song": the song.
    let out = out.rsplit_once(" - ").map_or(out.as_str(), |(_, song)| song);
    let mut plain = String::with_capacity(out.len());
    for word in out.split_whitespace() {
        if !plain.is_empty() {
            plain.push(' ');
        }
        plain.push_str(word);
    }
    // Greek in capitals turned small ends its words in the final sigma, as it is written.
    crate::lyrics::final_sigmas(&mut plain);
    plain
}

/// Uploads a radio offers that are not one song to mix: hours of a mix, a whole album, a live set.
pub fn not_a_song(title: &str) -> bool {
    let t = title.to_lowercase();
    ["full album", "nonstop", "non stop", "1 hour", "megamix", "live set", "playlist", "compilation"]
        .iter()
        .any(|w| t.contains(w))
}

impl Player {
    /// Whether something of the player's is still on its way, or a cover is being fetched.
    pub fn moving(&self) -> bool {
        self.springs.moving()
            || self.scroll.iter().any(|l| l.moving() || l.bar() > 0.0)
            || self.covers.waiting > 0
            || self.pressed.waiting()
            || self.smooth
            || self.online.waiting()
            || self.swipe != 0.0
            || self.typed.is_some()
            || self.arrivals.moving()
            || self.cheer.moving()
            || self.rating.moving(self.calm)
    }

    /// Whether what moves follows a finger or a fling, which wants every frame the screen has.
    pub fn quick(&self) -> bool {
        self.springs.moving()
            || self.scroll.iter().any(|l| l.moving() || l.bar() > 0.0)
            || self.swipe != 0.0
            || self.typed.is_some()
            || self.row_swipe.is_some()
    }

    /// What keeps the player drawing every frame, for the log: the first of its reasons.
    pub fn kept_by(&self) -> Option<String> {
        if self.springs.moving() {
            return Some("springs".into());
        }
        // Which list and how, so a log shows what never settles.
        if let Some((n, l)) = self.scroll.iter().enumerate().find(|(_, l)| l.moving() || l.bar() > 0.0) {
            return Some(format!("a list ({n}: {})", l.why()));
        }
        [
            (self.covers.waiting > 0, "covers"),
            (self.smooth, "bubbles or words"),
            (self.drift, "drifting bubbles"),
            (self.online.waiting(), "the catalogue"),
            (self.swipe != 0.0, "the cover slide"),
            (self.typed.is_some(), "typing"),
        ]
        .into_iter()
        .find_map(|(on, why)| on.then(|| why.to_string()))
    }

    /// Changes the words searched for, the list they find back at its top.
    pub fn type_words(&mut self, change: impl FnOnce(&mut String)) {
        change(&mut self.words);
        self.typed = Some(Instant::now());
        self.scroll[SCROLL_SEARCH] = Scroll::default();
    }

    /// Whether the words have been left alone long enough to ask online for them; true once for each change.
    pub fn words_rest(&mut self) -> bool {
        let rested = self.typed.is_some_and(|t| t.elapsed().as_millis() > 450);
        if rested {
            self.typed = None;
        }
        rested && self.words.trim().chars().count() >= 2
    }

    /// A finger comes down: gliding lists stop under it. Says whether one was gliding fast, so the touch only
    /// stopped it.
    pub fn catch(&mut self) -> bool {
        self.scroll.iter_mut().fold(false, |fast, l| l.catch() | fast)
    }

    /// The rows of the song's words as last laid out, each by its width.
    #[cfg(test)]
    pub fn words_widths(&self) -> Vec<f32> {
        self.words_laid.as_ref().map(now::Words::widths).unwrap_or_default()
    }

    /// Pulled down at its top, Home picks its songs for the listener anew.
    pub fn look_again(&mut self) {
        self.picked_for = None;
        self.suggested.0 = (usize::MAX, 0, 0, 0);
    }

    /// The fingers are off: lists keep their speed, and the song's page (`full` on its side) or the full-screen
    /// video (`film`) is left if pulled far or fast enough. Returns which way the cover was slid far enough for
    /// another song: -1 for the next, 1 for the one before.
    pub fn release(&mut self, full: &mut bool, film: &mut bool) -> i8 {
        for l in &mut self.scroll {
            l.release();
        }
        let width = self.bounds.w.max(1.0);
        let along = if self.across.take() == Some(true) && self.swipe.abs() > width * 0.22 {
            // The song after comes in from the other side.
            self.swipe = -self.swipe.signum() * width * 0.5;
            if self.swipe > 0.0 { -1 } else { 1 }
        } else {
            0
        };
        // Let go, it follows the way the finger was going; let go at rest, the nearer end has it.
        let mut queue = Pull { by: std::mem::take(&mut self.queue_pull), way: std::mem::take(&mut self.queue_way) };
        if queue.shut(self.queue_tall) {
            self.queue = false;
        }
        if self.alike_pull.shut(self.alike_tall) {
            self.online.alike.open = false;
        }
        // What was pulled goes on from where the finger left it, at its speed, out or back, with no jump.
        let (pulled, film_pulled) = (std::mem::take(&mut self.pull), std::mem::take(&mut self.film_pull));
        let speed = std::mem::take(&mut self.pull_speed);
        self.pull_last = None;
        if pulled > 0.0 {
            let side = self.side();
            let k = if side { key(K_SHEET, 7) } else { key(K_SHEET, 0) };
            if self.let_go(k, pulled, self.bounds.h, speed) {
                if side {
                    *full = false;
                } else {
                    self.open = false;
                    self.queue = false;
                }
            }
        }
        if film_pulled > 0.0 && self.let_go(key(K_FILM, 0), film_pulled, self.bounds.y + self.bounds.h, speed) {
            *film = false;
        }
        along
    }

    /// Lies on its side: the song playing beside the pages rather than over them.
    pub fn side(&self) -> bool {
        self.bounds.w > self.bounds.h * 1.05
    }

    /// A finger pulling the song's page, or the full-screen video if `film`, went `dy` down: the pull follows
    /// it, never above where it began, and its speed is eased in by the time between moves.
    pub fn pull_by(&mut self, film: bool, dy: f32) {
        let now = crate::clock::now();
        let dt = self.pull_last.replace(now).map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        let pull = if film { &mut self.film_pull } else { &mut self.pull };
        let was = *pull;
        *pull = (was + dy).max(0.0);
        if dt > 0.0 {
            let v = (*pull - was) / dt;
            self.pull_speed += (v - self.pull_speed) * (1.0 - (-dt / PULL_EASE).exp());
        }
    }

    /// A pull of `pulled` over `extent` let go at `speed`: spring `k`, 1 with nothing pulled, carries on from
    /// where and as fast as the finger left it. True when it was pulled far enough, or flung down, to close;
    /// flung back up it stays.
    fn let_go(&mut self, k: u64, pulled: f32, extent: f32, speed: f32) -> bool {
        let extent = extent.max(1.0);
        self.springs.throw(k, (1.0 - pulled / extent).clamp(0.0, 1.0), -speed / extent);
        speed > -FLING && (pulled > PULL_CLOSES || speed > FLING)
    }

    /// A finger on the cover went `d`: along it slides the cover, down it pulls the page.
    pub fn slide(&mut self, d: (f32, f32), went: (f32, f32)) {
        if self.across.is_none() && went.0.hypot(went.1) > 12.0 {
            self.across = Some(went.0.abs() > went.1.abs());
        }
        match self.across {
            Some(true) => self.swipe += d.0,
            Some(false) => self.pull = (self.pull + d.1).max(0.0),
            None => {}
        }
    }

    /// A stride through `len` songs that reaches each of them once, different each time it is asked for.
    pub fn stride(len: usize) -> usize {
        fn gcd(a: usize, b: usize) -> usize {
            if b == 0 { a } else { gcd(b, a % b) }
        }
        if len < 3 {
            return 1;
        }
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos());
        let mut step = 2 + (seed % (len as u128 - 2)) as usize;
        while gcd(step, len) != 1 {
            step = if step + 1 >= len { 1 } else { step + 1 };
        }
        step
    }
}

/// Paths waiting for their cover, newest last, and the bell that wakes the thread fetching them.
type Asked = Arc<(std::sync::Mutex<Vec<Arc<Path>>>, std::sync::Condvar)>;
/// The asks, and the way the covers come back.
type Lines = (Asked, Receiver<(Arc<Path>, Option<Art>)>);

/// The covers of songs not on a deck, fetched off the frame's thread and kept small.
#[derive(Debug, Default)]
struct Covers {
    /// Each cover known or on its way (`None` inside while it comes), with when it was last wanted.
    known: HashMap<Arc<Path>, (Option<Option<Art>>, u64)>,
    lines: Option<Lines>,
    waiting: usize,
    wanted: u64,
}

impl Covers {
    /// The most covers kept: more than a screen shows, fewer than the painter holds.
    const KEPT: usize = 96;
    const SIDE: usize = 128;
    /// Asks kept at most: a list flung past hundreds of songs fetches those it stops on, not those it passed.
    const ASKED: usize = 24;

    fn take_in(&mut self) {
        let Some((_, got)) = &self.lines else { return };
        while let Ok((path, art)) = got.try_recv() {
            if let Some(k) = self.known.get_mut(&path).filter(|k| k.0.is_none()) {
                self.waiting = self.waiting.saturating_sub(1);
                k.0 = Some(art);
            }
        }
    }

    /// The song's cover, once fetched; asked for the first time it is wanted.
    fn of(&mut self, e: &Entry) -> Option<&Art> {
        let Source::File(path) = &e.source else { return None };
        self.of_file(path)
    }

    /// The cover of the song file at `path`, as [`Covers::of`]: the newest asked is fetched first.
    fn of_file(&mut self, path: &Path) -> Option<&Art> {
        self.wanted += 1;
        let wanted = self.wanted;
        if let Some(k) = self.known.get_mut(path) {
            k.1 = wanted;
        } else {
            self.ask(path.into());
        }
        self.known.get(path).and_then(|k| k.0.as_ref()).and_then(Option::as_ref)
    }

    fn ask(&mut self, path: Arc<Path>) {
        if self.known.len() >= Self::KEPT {
            // The cover unwanted longest goes, never one on its way.
            let old = self.known.iter().filter(|(_, k)| k.0.is_some()).min_by_key(|(_, k)| k.1);
            if let Some(old) = old.map(|(p, _)| p.clone()) {
                self.known.remove(&old);
            }
        }
        let (asked, _) = self.lines.get_or_insert_with(|| {
            let asked: Asked = Default::default();
            let (give, got) = channel();
            let to = asked.clone();
            std::thread::spawn(move || {
                loop {
                    let path = {
                        let (list, bell) = &*to;
                        let Ok(mut list) = list.lock() else { return };
                        while list.is_empty() {
                            let Ok(l) = bell.wait(list) else { return };
                            list = l;
                        }
                        list.pop()
                    };
                    let Some(path) = path else { continue };
                    let art = djsugar_engine::cover::find_sized(&path, "", 2 * Self::SIDE as u32)
                        .and_then(|c| Art::square(&path.to_string_lossy(), &c, Self::SIDE));
                    if give.send((path, art)).is_err() {
                        return;
                    }
                }
            });
            (asked, got)
        });
        let dropped = {
            let (list, bell) = &**asked;
            let Ok(mut list) = list.lock() else { return };
            list.push(path.clone());
            bell.notify_one();
            let over = list.len().saturating_sub(Self::ASKED);
            list.drain(..over).collect::<Vec<_>>()
        };
        // Dropped asks are forgotten, to be asked again if they come back into sight.
        for d in &dropped {
            self.known.remove(d);
        }
        self.waiting = (self.waiting + 1).saturating_sub(dropped.len());
        self.known.insert(path, (None, self.wanted));
    }
}

/// How far the song's page or full screen is pulled down to close as it is let go, in points.
const PULL_CLOSES: f32 = 110.0;
/// How fast a pull let go must be going, in points a second, to close however short it was, or, going up,
/// to stay however long.
const FLING: f32 = 700.0;
/// Over how many seconds a pull's speed follows the finger's.
const PULL_EASE: f32 = 0.025;

/// The player in `r`, under the app's own bar.
pub fn listen(p: &mut Painter, s: &mut State, r: Rect) {
    s.listen.springs.begin();
    s.listen.arrivals.begin(s.listen.springs.frame());
    s.listen.covers.take_in();
    s.listen.bounds = r;
    let dt = s.listen.springs.dt;
    for l in &mut s.listen.scroll {
        l.step(dt);
    }
    if s.listen.across.is_none() && s.listen.swipe != 0.0 {
        s.listen.swipe *= (-dt * 12.0).exp();
        if s.listen.swipe.abs() < 0.5 {
            s.listen.swipe = 0.0;
        }
    }
    // Answers are taken in before anything is drawn: full screen draws no page, yet its search waits on them.
    s.listen.online.poll();
    let live = s.listen_live();
    let pal = palette(s, live);
    // The videos move on before anything is drawn, so that full screen knows whether one shows.
    let sheet = s.listen.springs.unit(key(K_SHEET, 0), if s.listen.open { 1.0 } else { 0.0 }, GLIDE).min(1.0);
    let side = s.listen.side();
    if s.listen_video && (side || sheet > 0.001) {
        now::step_videos(p, s);
    } else if s.listen_video {
        now::ask_videos(s);
    }
    // Upright, only from the song's own page: the library's pages are never covered by surprise.
    let video = s.listen_video && (side || s.listen.open) && s.videos.as_ref().is_some_and(|v| !v.layers(p).is_empty());
    // The visualizer chosen in the video's place has the same full screen, its moving light the picture.
    let vis = s.listen_vis && !s.listen_video && live.is_some() && (side || s.listen.open);
    // Full screen is held while it is asked for and a video is there to show: not by how far its picture has
    // grown, which dips under the whole window as it settles back from a pull, nor by a frame or two with no
    // picture, so neither Back nor the next pull ever finds it half left.
    let now = crate::clock::now();
    if video || vis || !s.listen_film {
        s.listen.film_lost = None;
    } else if s.listen.film_lost.is_none() {
        s.listen.film_lost = Some(now);
    }
    let lost = s.listen.film_lost.is_some_and(|t| now.saturating_duration_since(t) >= FILM_GONE);
    // Picked from the related songs beside it, a song with no video keeps the screen, its cover standing in.
    let held = s.listen.film_whole && s.listen.online.alike.open;
    let showing = s.listen_film && (video || vis || held || (s.listen.film_whole && !lost));
    s.listen.film_spot = None;
    // Under two fingers the video goes where they pull it, kept short of the whole window until they let go.
    let film = match s.listen.pinch.filter(|g| g.video && (video || showing)) {
        Some(g) => {
            let f = g.follow().min(0.998);
            s.listen.springs.set(key(K_FILM, 0), f);
            f
        }
        // Pulled down, full screen follows the finger, giving the page back as it goes.
        None if s.listen.film_pull > 0.0 && showing => {
            let f = (1.0 - s.listen.film_pull / (r.y + r.h).max(1.0)).clamp(0.0, 0.998);
            s.listen.springs.set(key(K_FILM, 0), f);
            f
        }
        None => s.listen.springs.unit(key(K_FILM, 0), if showing { 1.0 } else { 0.0 }, GLIDE).min(1.0),
    };
    // Full screen takes the window from its top, over any bar above the player.
    let window = Rect::new(r.x, 0.0, r.w, r.y + r.h);
    let whole = film >= 0.999;
    // Pulled or settling, full screen keeps its video's lines: a pull given back asks for nothing new.
    let kept = showing;
    // Full screen on a phone lying on its side suits 60 frames a second; upright, or in the small picture, 30.
    let smooth = match () {
        _ if !kept => (false, "the video is not full screen"),
        _ if window.w > window.h => (true, "full screen, the phone on its side"),
        _ => (false, "the phone stands upright"),
    };
    // A window resized or turned while in full screen asks for its new lines; only a change of them is acted on.
    if kept
        && s.listen.film_whole
        && let Some(v) = s.videos.as_mut()
    {
        v.want((window.w.min(window.h) * p.scale()).round() as u32, "full screen", smooth);
    }
    if kept != s.listen.film_whole {
        s.listen.film_whole = kept;
        // Full screen wants the screen's own lines (its short side, so a lying phone too); the small picture less.
        let lines = (window.w.min(window.h) * p.scale()).round() as u32;
        if let Some(v) = s.videos.as_mut() {
            if kept {
                v.want(lines, "full screen", smooth)
            } else {
                v.want(crate::video::SHARP, "the small picture", smooth)
            }
        }
        crate::log::note(&if kept {
            let size = s.videos.as_ref().and_then(|v| v.layers(p).last().and_then(|l| p.video_size(l.0)));
            let (w, h) = size.unwrap_or_default();
            let fit =
                if now::fitted((w as f32, h as f32), window).1 { "fitted on its blurred ground" } else { "filling it" };
            let what = if vis { "the visualizer" } else { "the music video" };
            format!("{what} covers the screen, {w}x{h} on {:.0}x{:.0}, {fit}", window.w, window.h)
        } else if s.listen_film {
            "the music video leaves full screen: no video shows for this song, it comes back with the next".into()
        } else {
            "the music video leaves full screen".into()
        });
    }
    if whole {
        // The related songs open beside the picture, which gives them room and goes on playing.
        let k = s.listen.springs.unit(key(K_ALIKE, 0), if s.listen.online.alike.open { 1.0 } else { 0.0 }, GLIDE);
        let (shown, panel) = film_split(window, k);
        s.listen.film_spot = Some(shown);
        // Nothing under it is drawn or moved: only the video, its controls and the words.
        p.rect(window.x, window.y, window.w, window.h, 0.0, fade(BLACK, 0xff));
        now::screen(p, s, shown, live, pal, 1.0);
        if k > 0.001 {
            p.layer();
            alike::panel(p, s, panel, pal, k, window.w > window.h);
        }
        find::bar(p, s, window, pal);
        song_menu(p, s, window);
        s.listen.smooth = live.is_some_and(|d| s.telemetry.decks[d].playing) && s.listen_words;
        return;
    }
    page(p, s, r, live, pal, sheet);
    if film > 0.001 {
        p.layer();
        now::screen(p, s, window, live, pal, film);
    }
}

/// The full-screen picture and the related songs' panel, `k` of the way open: on its side the panel takes a
/// column at the right, upright the lower part, and the picture the rest.
fn film_split(win: Rect, k: f32) -> (Rect, Rect) {
    if win.w > win.h {
        let w = alike::place(win, 1.0, true).w * k;
        (
            Rect::new(win.x, win.y, win.w - w, win.h),
            Rect::new(win.x + win.w - w, win.y, alike::place(win, 1.0, true).w, win.h),
        )
    } else {
        let h = win.h * 0.58 * k;
        (Rect::new(win.x, win.y, win.w, win.h - h), Rect::new(win.x, win.y + win.h - h, win.w, win.h * 0.58))
    }
}

/// The player's pages and the song playing, as laid out for the window's shape.
fn page(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, pal: Palette, sheet: f32) {
    let dt = s.listen.springs.dt;
    s.listen.liquid.lean = crate::tilt::lean(shown(s));
    s.listen.liquid.shake = crate::tilt::jolt();
    let lively = live.is_some_and(|d| s.telemetry.decks[d].playing);
    let side = s.listen.side();
    // Pulled down, the player on its side gives the pages back as far as the finger has gone.
    let full = s.listen.springs.unit(key(K_SHEET, 7), if s.listen_full { 1.0 } else { 0.0 }, SETTLE);
    let full = (full - if side { s.listen.pull / r.h.max(1.0) } else { 0.0 }).clamp(0.0, 1.0);
    // The pages, and the bubbles behind them, are drawn only while some of them shows.
    // Held and pulled down, the song's page shows the pages it leaves: they are drawn as soon as it moves.
    let under = if side { full < 0.999 } else { sheet < 0.999 || s.listen.pull > 0.5 };
    let (bass, beat, tint) = live.map_or((0.0, 0.0, pal.lit), |d| now::stir(s, d, pal));
    s.listen.liquid.music = (bass, beat);
    s.listen.bubble_tint = tint;
    // A hot phone lets them rest unless a finger or a turn stirs them: drawing them would only heat it more.
    let hot = djsugar_engine::background::heat() >= liquid::HOT;
    if under && (!hot || s.listen.liquid.moving()) {
        s.listen.liquid.step(dt, r, lively && !hot);
    }
    let song = side || sheet > 0.001;
    s.listen.smooth = (under && s.listen.liquid.moving()) || (song && lively && (s.listen_words || s.listen_vis));
    s.listen.drift = under && !hot && (lively || s.listen.liquid.drifting());
    if side {
        // On its side: the song playing on the left, the pages on the right; full screen, the player widens over
        // the pages, which slide away to the right.
        let half = s.listen.split.left(r);
        let left = half + (r.w - half) * full;
        let right = Rect::new(r.x + left, r.y, r.w - half, r.h);
        let near = s.listen.springs.unit(key(K_ALIKE, 0), if s.listen.online.alike.open { 1.0 } else { 0.0 }, GLIDE);
        if under {
            pages(p, s, right, live, pal, false);
            if near <= 0.001 {
                song_menu(p, s, r);
            }
        }
        let k = s.listen.springs.unit(key(K_QUEUE, 0), if s.listen.queue { 1.0 } else { 0.0 }, GLIDE);
        if k > 0.001 {
            p.layer();
            now::queue(p, s, right, live, pal, k);
        }
        // The related songs slide in over the pages from the right, the player staying on the left.
        if near > 0.001 {
            p.layer();
            let column = Rect::new(right.x + (1.0 - near) * right.w, right.y, right.w, right.h);
            alike::panel(p, s, column, pal, near, true);
        }
        p.layer();
        now::playing(p, s, Rect::new(r.x, r.y, left, r.h), live, pal, false);
        if under {
            split::seam(p, s, r, left, pal, 1.0 - full);
        }
        // Open, a touch anywhere off the related songs closes them and nothing under it.
        if s.listen.online.alike.open && near > 0.5 {
            touch(s, Rect::new(r.x, r.y, (right.x + (1.0 - near) * right.w - r.x).max(0.0), r.h), Target::ListenAlike);
        }
        if near > 0.001 {
            song_menu(p, s, r);
        }
        return;
    }
    if side || !song {
        s.listen.carried = (false, false);
    }
    let near = s.listen.springs.unit(key(K_ALIKE, 0), if s.listen.online.alike.open { 1.0 } else { 0.0 }, GLIDE);
    if under {
        pages(p, s, r, live, pal, true);
        if near <= 0.001 {
            song_menu(p, s, r);
        }
    }
    if song {
        let down = (1.0 - sheet) * r.h + s.listen.pull.max(0.0);
        if under {
            // The pages come out of the song's shade as it leaves them.
            let shade = (1.0 - down / r.h.max(1.0)).clamp(0.0, 1.0);
            p.layer();
            p.rect(r.x, 0.0, r.w, r.y + r.h, 0.0, crate::sugar::fade(0, (shade * 0xa0 as f32) as u32));
        }
        p.layer();
        now::playing(p, s, Rect::new(r.x, r.y + down, r.w, r.h), live, pal, true);
        let q = s.listen.springs.unit(key(K_QUEUE, 0), if s.listen.queue { 1.0 } else { 0.0 }, GLIDE);
        if q > 0.001 {
            p.layer();
            now::queue(p, s, r, live, pal, q);
        }
    }
    // Upright the related songs rise as a sheet over the player, as what plays next does; a touch above closes it.
    if near > 0.001 {
        p.layer();
        p.rect(r.x, r.y, r.w, r.h, 0.0, dim(fade(BLACK, 0x96), near));
        touch(s, r, Target::ListenAlike);
        let mut area = alike::place(r, near, false);
        area.y += s.listen.springs.px(key(K_ROW, 9001), s.listen.alike_pull.by, SNAP);
        s.listen.alike_tall = area.h;
        alike::panel(p, s, area, pal, near, false);
        song_menu(p, s, r);
    }
}

/// The lines of the menu held open over a song, each with its mark and words.
pub fn menu_lines(s: &State, m: &SongMenu) -> Vec<(MenuLine, Mark, String)> {
    let key = s.song_key_of(m.what);
    let on = |l: &(String, Vec<String>)| key.as_ref().is_some_and(|k| crate::state::on_list(&l.1, k));
    if m.lists {
        // The lists it is on have a tick; touched, it comes off them.
        let mut v: Vec<_> = s
            .playlists
            .iter()
            .enumerate()
            .filter(|(_, l)| l.0 != LIKED)
            .map(|(n, l)| (MenuLine::List(n), if on(l) { Mark::Check } else { Mark::Library }, l.0.clone()))
            .collect();
        v.push((MenuLine::NewList, Mark::Plus, "New playlist".into()));
        return v;
    }
    let mut v = vec![
        (MenuLine::Play, Mark::Play, "Play".into()),
        (MenuLine::PlayNext, Mark::Next, "Play next".into()),
        (MenuLine::Queue, Mark::Queue, "Add to queue".into()),
    ];
    if let Some(k) = &key {
        let liked = s.playlists.iter().any(|l| l.0 == LIKED && crate::state::on_list(&l.1, k));
        v.push((
            MenuLine::Like,
            if liked { Mark::HeartFull } else { Mark::Heart },
            if liked { "Remove from Liked" } else { "Add to Liked" }.into(),
        ));
        v.push((MenuLine::Lists, Mark::Plus, "Add to playlist".into()));
        // Shown a playlist it is on, it can come off it.
        if let crate::state::Shelf::Playlist(n) = s.shelf
            && let Some(l) = s.playlists.get(n).filter(|l| l.0 != LIKED && on(l))
        {
            v.push((MenuLine::Unlist(n), Mark::Close, format!("Remove from {}", l.0)));
        }
    }
    if let Target::ListenSong(i) | Target::ListenPick(i) = m.what
        && let Some(crate::library::Source::File(f)) = s.entries.get(i as usize).map(|e| &e.source)
    {
        if f.parent().is_some_and(|d| d.ends_with("youtube_cache")) {
            v.push((MenuLine::Fix(4), Mark::Close, "Wrong song".into()));
        }
        v.push((MenuLine::Fix(0), Mark::Note, "Wrong lyrics".into()));
        v.push((MenuLine::Fix(1), Mark::Clock, "Retime lyrics".into()));
        v.push((MenuLine::Fix(2), Mark::Clock, "Lyrics 0.25 s earlier".into()));
        v.push((MenuLine::Fix(3), Mark::Clock, "Lyrics 0.25 s later".into()));
    }
    v
}

/// The menu held open over a song: the player dimmed under it and a pane of glass at the finger, rising into
/// place; a touch anywhere off it closes it.
fn song_menu(p: &mut Painter, s: &mut State, r: Rect) {
    const LINE: f32 = 48.0;
    let open = s.listen.springs.unit(key(K_ROW, 50_000), if s.listen.menu.is_some() { 1.0 } else { 0.0 }, SNAP);
    let Some(m) = s.listen.menu.or(s.listen.menu_was) else { return };
    if open < 0.01 {
        s.listen.menu_was = None;
        return;
    }
    let lines = menu_lines(s, &m);
    let lists = s.listen.springs.unit(key(K_ROW, 50_001), if m.lists { 1.0 } else { 0.0 }, SNAP);
    p.layer();
    p.rect(r.x, r.y, r.w, r.h, 0.0, fade(BLACK, (open * 110.0) as u32));
    if s.listen.menu.is_some() {
        crate::sugar::hit(s, r, Target::ListenMenuOff);
    }
    let (name, by) = match m.what {
        Target::ListenSong(i) | Target::ListenPick(i) => s.entries.get(i as usize).map_or_else(Default::default, |e| {
            (e.title.to_string(), if e.artist.is_empty() { &e.folder } else { &e.artist }.to_string())
        }),
        Target::ListenOnline(shelf, n) => s
            .listen
            .online
            .songs(shelf)
            .get(usize::from(n))
            .map_or_else(Default::default, |h| (h.title.clone(), h.artist.clone())),
        Target::ListenNet(n) => s.net_songs.get(usize::from(n)).map_or_else(Default::default, |k| {
            let f = |n: usize| k.1.get(n).cloned().unwrap_or_default();
            (f(0), f(1))
        }),
        _ => Default::default(),
    };
    let w = (r.w - 32.0).min(300.0);
    let head = 64.0;
    let h = head + lines.len() as f32 * LINE + 10.0;
    let x = (m.at.0 - w * 0.5).clamp(r.x + 16.0, r.x + r.w - 16.0 - w);
    let y = (m.at.1 - 24.0).clamp(r.y + 16.0, (r.y + r.h - 16.0 - h).max(r.y + 16.0));
    // It grows from the finger and rises a little as it comes.
    let k = 0.9 + 0.1 * open;
    let pane = Rect::new(m.at.0 + (x - m.at.0) * k, m.at.1 + (y - m.at.1) * k + (1.0 - open) * 14.0, w * k, h * k);
    glass::pane(p, pane, 22.0, WHITE, open);
    p.rect(pane.x, pane.y, pane.w, pane.h, 22.0, dim(fade(BLACK, 0x90), open));
    glass::film(p, pane, 22.0, 0x18, open);
    let art = Rect::new(pane.x + 12.0, pane.y + 10.0, 44.0, 44.0);
    match m.what {
        Target::ListenSong(i) | Target::ListenPick(i) => cover(p, s, i, art, 9.0),
        _ => blank(p, art, 9.0, &name),
    }
    let tx = art.x + art.w + 12.0;
    let tw = pane.x + pane.w - tx - 12.0;
    p.text_in(tx, pane.y + 30.0, tw, Style::new(15.0, Weight::Semibold, dim(TEXT, open)), &name);
    p.text_in(tx, pane.y + 48.0, tw, Style::new(12.5, Weight::Regular, dim(SOFT, open)), &by);
    p.rect(pane.x + 12.0, pane.y + head - 0.5, pane.w - 24.0, 1.0, 0.0, dim(fade(WHITE, 0x20), open));
    // Turning to the playlists, the lines slide in from the right.
    let slide = if m.lists { (1.0 - lists) * 30.0 } else { 0.0 };
    for (n, (line, sign, words)) in lines.iter().enumerate() {
        let row = Rect::new(pane.x + 6.0, pane.y + head + 4.0 + n as f32 * LINE, pane.w - 12.0, LINE - 2.0);
        let t = Target::ListenMenu(n as u8);
        let held = s.lit(t);
        if held {
            glass::film(p, row, 14.0, 0x24, open);
        }
        let red = matches!(line, MenuLine::Unlist(_)) || (*line == MenuLine::Like && words.starts_with("Remove"));
        let ticked = *sign == Mark::Check;
        let c = dim(if red { pal_red() } else { TEXT }, open);
        let c = if ticked { dim(sugar_ui::rgb(0x6fe3a2), open) } else { c };
        mark(p, *sign, (row.x + 22.0 + slide, row.y + row.h * 0.5), 8.0, c);
        p.text_in(
            row.x + 46.0 + slide,
            row.y + row.h * 0.5 + 5.0,
            row.w - 56.0,
            Style::new(15.0, Weight::Regular, c),
            words,
        );
        if s.listen.menu.is_some() {
            crate::sugar::hit(s, row, t);
        }
    }
}

fn pal_red() -> u32 {
    sugar_ui::rgb(0xff5d73)
}

/// `a` as a haze: a few dozen pixels a side, blurred until no shape of the cover is left, only where its colours
/// lie. Drawn over a whole page it is as smooth as the screen, for the price of any small picture.
pub(crate) fn hazed(a: &Art) -> Art {
    const SIDE: usize = 48;
    const REACH: usize = 5;
    let from = a.side.max(1);
    let mut px = vec![[0f32; 3]; SIDE * SIDE];
    for (i, c) in px.iter_mut().enumerate() {
        let (x0, y0) = (i % SIDE * from / SIDE, i / SIDE * from / SIDE);
        let (x1, y1) = (((i % SIDE + 1) * from / SIDE).max(x0 + 1), ((i / SIDE + 1) * from / SIDE).max(y0 + 1));
        let mut n = 0.0;
        for y in y0..y1.min(from) {
            for rgb in &a.rgba[y * from * 4..].as_chunks::<4>().0[x0..x1.min(from)] {
                for k in 0..3 {
                    c[k] += f32::from(rgb[k]);
                }
                n += 1.0;
            }
        }
        *c = c.map(|v| v / f32::max(n, 1.0));
    }
    // A box run over it three times each way is as good as a bell.
    let mut out = px.clone();
    for pass in 0..6 {
        let along = pass % 2 == 0;
        for (i, o) in out.iter_mut().enumerate() {
            let (x, y) = (i % SIDE, i / SIDE);
            let at = if along { x } else { y };
            let (lo, hi) = (at.saturating_sub(REACH), (at + REACH).min(SIDE - 1));
            let mut sum = [0f32; 3];
            for j in lo..=hi {
                let c = if along { px[y * SIDE + j] } else { px[j * SIDE + x] };
                for k in 0..3 {
                    sum[k] += c[k];
                }
            }
            *o = sum.map(|v| v / (hi - lo + 1) as f32);
        }
        std::mem::swap(&mut px, &mut out);
    }
    // Held under half bright, bright covers too: words and buttons are read on it.
    let rgba: Vec<u8> = px
        .iter()
        .flat_map(|c| {
            let bright = (c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11).max(1.0);
            let k = (110.0 / bright).min(0.85);
            [(c[0] * k) as u8, (c[1] * k) as u8, (c[2] * k) as u8, 255]
        })
        .collect();
    Art { key: a.key.rotate_left(17) ^ 0x9e37_79b9_7f4a_7c15 | 1, side: SIDE, rgba: rgba.into() }
}

/// The colours of the song on `live`, each song's giving way to the next's.
fn palette(s: &mut State, live: Option<usize>) -> Palette {
    let (of, fresh) = match live.and_then(|d| s.decks[d].loaded.as_ref()) {
        Some(l) => match &l.art {
            Some(a) if a.key == s.listen.palette.0 => (a.key, None),
            Some(a) => (a.key, Some(Palette::from_pixels(&a.rgba, a.side))),
            None => {
                // A cover's key is odd; a colour's stands in as an even one.
                let c = glass::named(&l.entry.title);
                (u64::from(c) << 1, Some(Palette::tinted(c)))
            }
        },
        None => (0, Some(Palette::default())),
    };
    if of != s.listen.palette.0
        && let Some(fresh) = fresh
    {
        let [_, _, shown] = s.listen.palette.1;
        s.listen.palette = (of, [fresh, shown, shown]);
    }
    let k = s.listen.springs.from(key(K_PALETTE, of as u32), 0.0, 1.0, GLIDE, 0.001);
    let [to, from, shown] = &mut s.listen.palette.1;
    *shown = from.toward(*to, k);
    *shown
}

/// The page's colour at `y`: the cover's, deep, sinking into the dark by the foot of `full`.
fn page_colour(full: Rect, y: f32, pal: Palette) -> u32 {
    mix(mix(pal.deep, NIGHT, 0.3), NIGHT, ((y - full.y) / (full.h * 0.7).max(1.0)).clamp(0.0, 1.0))
}

/// The head of a page over its rows, to `edge`: frosted glass of the page's own colour, the rows blurring and
/// fading out softly as they pass under it instead of being cut.
pub(crate) fn head_over(p: &mut Painter, r: Rect, edge: f32, pal: Palette) {
    // Frost, not paint: the page's moving lights show through it blurred, so the head is no darker band over
    // them. The fade ends where it always did, so rows at rest are not dimmed.
    const BELOW: f32 = 14.0;
    p.frost(r.x, r.y, r.w, edge - r.y, fade(page_colour(r, r.y, pal), 0x90));
    let c = page_colour(r, edge, pal);
    p.gradient(r.x, r.y, r.w, edge + BELOW - r.y, 0.0, fade(c, 0x80), fade(c, 0), 0.0, 0);
}

/// The page's own colours over `part` of it: what a page starts from, and what covers rows gone under a head.
fn backdrop(p: &mut Painter, full: Rect, part: Rect, pal: Palette) {
    let (top, foot) = (page_colour(full, part.y, pal), page_colour(full, part.y + part.h, pal));
    p.gradient(part.x, part.y, part.w, part.h, 0.0, top, foot, 0.0, 0);
}

/// The pages behind the bar at the foot, the song playing in a strip above it when `strip`.
fn pages(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, pal: Palette, strip: bool) {
    backdrop(p, r, r, pal);
    // Light behind the page for the bubbles to bend, each drifting and swelling at its own slow pace.
    let (clock, bass) = (s.listen.liquid.clock, s.listen.liquid.music.0);
    // Beside the song playing, the lower light keeps off the seam: the song's pane would cut it there.
    let low = if strip { 0.1 } else { 0.32 };
    for (n, (x, y, size, colour)) in
        [(0.82, 0.2, 0.5, fade(pal.glow, 0x58)), (low, 0.62, 0.42, fade(pal.lit, 0x34))].into_iter().enumerate()
    {
        let ((dx, dy), swell) = liquid::sway(n, clock);
        let d = r.w.min(r.h) * size * (swell + bass * 0.06);
        let (cx, cy) = (r.x + r.w * (x + dx), r.y + r.h * (y + dy));
        p.glow(cx - d * 0.5, cy - d * 0.5, d, d, d * 0.5, d * 0.45, colour);
    }
    // The far ones shift less as the phone leans, which reads as depth.
    let lean = s.listen.liquid.lean;
    let (swell, tint) = (s.listen.liquid.music.0 * 0.04, s.listen.bubble_tint);
    for &(at, size, age) in &s.listen.liquid.pops {
        glass::pop(p, at, size, age / liquid::POP);
    }
    for b in s.listen.liquid.drawn() {
        let at = (b.at.0 + lean.0 * (b.z - 0.5) * 14.0, b.at.1 + lean.1 * (b.z - 0.5) * 14.0);
        // The bass sets them trembling, the near ones most.
        let shiver = swell * 30.0 * (0.4 + 0.6 * b.z);
        let at = (at.0 + (b.wob * 6.7).sin() * shiver, at.1 + (b.wob * 5.3).cos() * shiver);
        if at.0 + b.r > r.x && at.0 - b.r < r.x + r.w {
            // They breathe with the bass, the near ones most.
            let size = b.r * (1.0 + swell * (0.4 + 0.6 * b.z));
            glass::bubble(p, &glass::Bead { at, r: size, z: b.z, wob: b.wob, squash: b.squash }, lean, tint);
        }
    }
    let foot = NAV + GAP * 2.0 + if strip { MINI + GAP } else { 0.0 };
    let tab = match s.listen_tab {
        t @ (LISTEN_LIBRARY | LISTEN_SEARCH | LISTEN_LISTS) => t,
        _ => LISTEN_HOME,
    };
    // A page arrives from a little below where it rests, on whole pixels: words snap to them, and a rise between
    // pixels left a row's ground and pictures a fraction off its words, so the page shook as it came.
    let rise = (1.0 - s.listen.springs.from(key(K_PAGE, u32::from(tab)), 0.0, 1.0, GLIDE, 0.001)) * 18.0;
    let rise = motion::snap(rise, p.scale());
    let above = std::mem::take(&mut s.listen.online.above);
    if above > 0 {
        let rows = s.listen.online.page().map_or(0, |p| p.top.len());
        crate::log::note(&format!("list: {above} rows came above the one in sight; it stays under the finger"));
        let page = &mut s.listen.scroll[SCROLL_ARTIST];
        page.at += above as f32 * browse::ROW;
        page.max = page.max.max(rows as f32 * browse::ROW);
    }
    let search = s.listen.scroll[SCROLL_SEARCH];
    s.listen.online.found.hold(tab == LISTEN_SEARCH && (search.at > 0.0 || search.busy()));
    let list = match tab {
        _ if s.listen.online.page().is_some() => Some(SCROLL_ARTIST),
        LISTEN_LISTS if s.history_page() => Some(SCROLL_HISTORY),
        LISTEN_HOME => Some(SCROLL_HOME),
        LISTEN_SEARCH => Some(SCROLL_SEARCH),
        _ => None,
    };
    match tab {
        _ if list == Some(SCROLL_ARTIST) => browse::artist(p, s, r, foot, pal),
        LISTEN_LIBRARY => pages::library(p, s, r, foot, pal),
        LISTEN_HOME => pages::home(p, s, r, foot, rise),
        LISTEN_SEARCH => pages::search(p, s, r, foot, pal),
        _ if s.history_page() => history::page(p, s, r, foot, pal),
        _ if s.listen_list => pages::library(p, s, r, foot, pal),
        _ => pages::lists(p, s, r, foot, rise),
    }
    if let Some(n) = list {
        bar_of(p, s, n, foot);
    }
    p.layer();
    // The page sinks into the dark behind the bars.
    p.gradient(r.x, r.y + r.h - foot - 26.0, r.w, foot + 26.0, 0.0, fade(NIGHT, 0), fade(NIGHT, 0xf4), 0.0, 0);
    let width = (r.w - 24.0).min(500.0);
    let x = r.x + (r.w - width) * 0.5;
    let nav = Rect::new(x, r.y + r.h - GAP - NAV, width, NAV);
    let over = Rect::new(x, nav.y - GAP - MINI, width, MINI);
    // Both panes before what lies on them, so they share one look at the page behind.
    if strip {
        glass::pane(p, over, 22.0, pal.glow, 1.0);
    }
    glass::pane(p, nav, nav.h * 0.5, pal.deep, 1.0);
    // The strip first: its buttons are glass laid with the panes, and the bar's lens is looked through by itself.
    if strip {
        mini(p, s, over, live, pal);
    }
    bar(p, s, nav, tab, pal);
}

/// The bar at the side of list `n` that shows where in it the page is, while it moves and a little after; held,
/// it takes the list straight to wherever it is drawn to.
fn bar_of(p: &mut Painter, s: &mut State, n: usize, foot: f32) {
    let l = s.listen.scroll[n];
    let area = s.listen.areas[n];
    let shown = l.bar();
    if l.max <= area.h * 0.5 || shown <= 0.0 {
        return;
    }
    let (top, h) = (area.y + 70.0, area.h - foot - 82.0);
    let long = (h * area.h / (area.h + l.max)).max(44.0);
    let k = (l.at / l.max).clamp(0.0, 1.0);
    let y = top + (h - long) * k;
    let t = Target::ListenBar(n as u8);
    let wide = if s.pressed(t) { 7.0 } else { 4.5 };
    p.layer();
    p.rect(area.x + area.w - 5.0 - wide, y, wide, long, wide * 0.5, fade(WHITE, (shown * 150.0) as u32));
    touch(s, Rect::new(area.x + area.w - 34.0, top, 34.0, h), t);
}

/// The bar of pages: glass, the open page under a slip of it that is a lens while it is held or slides.
fn bar(p: &mut Painter, s: &mut State, r: Rect, tab: u8, pal: Palette) {
    const PAGES: [(&str, Mark, u8); 4] = [
        ("Home", Mark::Home, LISTEN_HOME),
        ("Library", Mark::Library, LISTEN_LIBRARY),
        ("Search", Mark::Search, LISTEN_SEARCH),
        ("Lists", Mark::Queue, LISTEN_LISTS),
    ];
    let w = (r.w - 12.0) / PAGES.len() as f32;
    let at = PAGES.iter().position(|pg| pg.2 == tab).unwrap_or(0);
    // Held, the lens follows the finger and lifts off the bar, larger than the bar is high; let go, it settles
    // over its page.
    let held = s.tab_held();
    let home = held.map_or(r.x + 6.0 + at as f32 * w, |f| (f - w * 0.5).clamp(r.x + 6.0, r.x + r.w - 6.0 - w));
    let x = s.listen.springs.px(key(K_NAV, 0), home, SETTLE);
    // The first frame has no step behind it: taken from nowhere, it read as a dash and lit the lens at rest.
    let was = s.listen.nav_was.replace(x).unwrap_or(x);
    let lift = s.listen.springs.unit(key(K_NAV, 1), if held.is_some() { 1.0 } else { 0.0 }, SETTLE).clamp(0.0, 1.2);
    // Under way it runs long, as a drop drawn along the bar does, and stands a little proud of it; held, it grows
    // into the lens.
    let speed = ((x - was) / (w * 0.18)).abs().min(1.0);
    let run = s.listen.springs.unit(key(K_NAV, 2), speed, SETTLE).clamp(0.0, 1.0);
    let go = run.max(lift.min(1.0));
    let (sw, sh) = (1.0 + run * 0.3 + lift * 0.12, 1.0 + go * 0.3);
    let (cx, cy) = (x + w * 0.5, r.y + r.h * 0.5 - lift * 3.0);
    let (dw, dh) = (w * sw, (r.h - 8.0) * sh);
    let drop = Rect::new(cx - dw * 0.5, cy - dh * 0.5, dw, dh);
    // At rest the open page lies under a slip of flat glass, told by its fine rim.
    let knob = Rect::new(x + 2.0, r.y + 5.0, w - 4.0, r.h - 10.0);
    glass::film(p, knob, knob.h * 0.5, 0x24, 1.0 - go);
    let lit = mix(pal.lit, WHITE, 0.45);
    for (n, (label, m, t)) in PAGES.into_iter().enumerate() {
        let b = Rect::new(r.x + 6.0 + n as f32 * w, r.y, w, r.h);
        // A page is lit by the drop over it, wherever the drop is on its way.
        let off = (b.x + b.w * 0.5 - cx).abs() / (dw * 0.5 + 6.0);
        let near = ((1.0 - off) * 2.0).clamp(0.0, 1.0);
        let k = press(s, key(K_PRESS, 100 + n as u32), Target::ListenTab(t));
        let ink = mix(SOFT, lit, near);
        mark(p, m, (b.x + b.w * 0.5, b.y + 24.0), 10.5 * k * (1.0 + 0.1 * near), ink);
        let st = Style::new(11.5, if near > 0.5 { Weight::Bold } else { Weight::Semibold }, ink);
        crate::theme::centred(p, Rect::new(b.x, b.y + 39.0, b.w, 17.0), st, label);
        touch(s, b, Target::ListenTab(t));
    }
    // Under a finger or under way, the slip is a lens of clear glass that bends the pages' marks and names, lit
    // at its rim and with the light on it as a spot.
    if go > 0.01 {
        let shade = fade(glass::BLACK, (go * 44.0) as u32);
        p.glass(drop.x, drop.y, drop.w, drop.h, drop.h * 0.5, fade(pal.lit, 0x10), shade, go);
        p.clear(go);
    }
}

/// The song playing in a strip of glass: its cover, its names, play and the next. Touched, its page opens.
fn mini(p: &mut Painter, s: &mut State, r: Rect, live: Option<usize>, pal: Palette) {
    let k = press(s, key(K_PRESS, 1), Target::ListenOpen);
    touch(s, r, Target::ListenOpen);
    let r = glass::scaled(r, 0.97 + 0.03 * k);
    let c = Rect::new(r.x + 8.0, r.y + 8.0, r.h - 16.0, r.h - 16.0);
    let loaded = live.and_then(|d| s.decks[d].loaded.as_ref().map(|l| (d, l)));
    let (title, artist, gone): (&str, &str, f32) = match loaded {
        Some((d, l)) => {
            let total = l.frames as f64;
            let gone = if total > 0.0 { (s.telemetry.decks[d].position / total).clamp(0.0, 1.0) } else { 0.0 };
            // In a mix the song playing is named, not the video.
            match s.decks[d].mix.segment() {
                Some(p) => (&p.title, if p.artist.is_empty() { &*l.entry.title } else { &p.artist }, gone as f32),
                None => (&l.entry.title, &l.entry.artist, gone as f32),
            }
        }
        None => ("Nothing playing", "Pick a song to start", 0.0),
    };
    // Next pressed: the song gone on to shows at once, before its sound.
    let pending = s.listen.pressed.song().map(|h| (h.title.clone(), h.artist.clone(), h.art.clone()));
    let mut art = loaded.and_then(|(_, l)| l.art.clone());
    let (title, artist, gone) = match &pending {
        Some((t, a, url)) => {
            art = s.listen.online.art(url);
            (t.as_str(), a.as_str(), 0.0)
        }
        None => (title, artist, gone),
    };
    // What the song's page is bringing down to here is left out until it has arrived.
    let (cover, name) = s.listen.carried;
    match &art {
        _ if cover => {}
        Some(a) => a.draw(p, c, 12.0),
        None => blank(p, c, 12.0, title),
    }
    let tx = c.x + c.w + 13.0;
    let tw = r.x + r.w - tx - 112.0;
    if !name {
        p.text_in(tx, r.y + r.h * 0.5 - 3.0, tw, Style::new(15.5, Weight::Bold, TEXT), title);
    }
    p.text_in(tx, r.y + r.h * 0.5 + 16.0, tw, Style::new(13.0, Weight::Regular, SOFT), artist);
    s.listen.mini_at = (c, Rect::new(tx, r.y + r.h * 0.5 - 3.0, tw, 15.5));
    // How far the song is, along the strip's foot.
    let line = Rect::new(r.x + 18.0, r.y + r.h - 3.5, r.w - 36.0, 2.0);
    p.rect(line.x, line.y, line.w, line.h, 1.0, fade(WHITE, 0x22));
    p.rect(line.x, line.y, line.w * gone, line.h, 1.0, pal.lit);
    let cy = r.y + r.h * 0.5 - 1.0;
    let on = live.is_some() && s.sounding();
    let play = (r.x + r.w - 84.0, cy);
    round(p, s, play, 23.0, 0x24, key(K_PRESS, 2), Target::ListenToggle);
    mark(p, if on { Mark::Pause } else { Mark::Play }, (play.0 + if on { 0.0 } else { 1.0 }, cy), 9.5, TEXT);
    let next = (r.x + r.w - 34.0, cy);
    round(p, s, next, 23.0, 0, key(K_PRESS, 3), Target::ListenNext);
    mark(p, Mark::Next, next, 9.5, TEXT);
}

/// A place to touch, unless it is off the player: a page on its way in is not yet under a finger.
fn touch(s: &mut State, r: Rect, t: Target) {
    let b = s.listen.bounds;
    if r.x >= b.x - 0.5 && r.y >= b.y - 0.5 && r.x + r.w <= b.x + b.w + 0.5 && r.y + r.h <= b.y + b.h + 0.5 {
        crate::sugar::hit(s, r, t);
    }
}

/// How much of its size a thing under a finger keeps: it gives when pressed and springs back.
fn press(s: &mut State, k: u64, t: Target) -> f32 {
    let down = s.pressed(t);
    s.listen.springs.press(k, down, 0.96, SNAP)
}

/// A round button, giving when pressed: flat glass with `strength` of white in it and more under a finger. With
/// no strength it is its mark alone, the glass there only while a finger is on it.
fn round(p: &mut Painter, s: &mut State, (cx, cy): (f32, f32), rad: f32, strength: u32, k: u64, t: Target) -> f32 {
    let size = press(s, k, t);
    let held = s.lit(t);
    if strength > 0 || held {
        glass::button(p, (cx, cy), rad * size, WHITE, strength / 2 + if held { 0x1c } else { 0x06 });
    }
    touch(s, Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0), t);
    size
}

/// A song with no cover: a colour of its own, and a note.
pub(crate) fn blank(p: &mut Painter, r: Rect, radius: f32, name: &str) {
    // Clear glass with only a breath of its own colour, lit at its rim, and the note etched faintly in it.
    let c = glass::named(name);
    p.gradient(r.x, r.y, r.w, r.h, radius, fade(c, 0x22), fade(c, 0x08), 1.0, 0);
    glass::film(p, r, radius, 0x14, 1.0);
    mark(p, Mark::Note, (r.x + r.w * 0.5, r.y + r.h * 0.5), r.w.min(r.h) * 0.2, fade(WHITE, 0x8c));
}

/// The cover of the library's song `i`, or its stand-in until there is one.
pub(crate) fn cover(p: &mut Painter, s: &mut State, i: u32, r: Rect, radius: f32) {
    let Some(e) = s.entries.get(i as usize) else { return };
    match s.listen.covers.of(e) {
        Some(a) => a.draw(p, r, radius),
        None => blank(p, r, radius, &e.title),
    }
}

/// The cover of the song file at `path` drawn in `r`, fetched off the frame's thread; false while there is none.
pub(crate) fn file_cover(p: &mut Painter, s: &mut State, path: &Path, r: Rect, radius: f32) -> bool {
    s.listen.covers.take_in();
    match s.listen.covers.of_file(path) {
        Some(a) => {
            a.draw(p, r, radius);
            true
        }
        None => false,
    }
}

/// Whether covers are still on their way, so the page keeps drawing for them.
pub(crate) fn covers_coming(s: &State) -> bool {
    s.listen.covers.waiting > 0
}

/// The window a list's or tag's new name is typed in, over the player: a pane of its glass with the field, the
/// way out and the way to keep it.
pub fn name_window(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    use crate::state::Shelf;
    let Some(what) = s
        .naming
        .filter(|_| {
            s.view == View::Lib
                || s.naming_mix.is_some()
                || s.naming_lastfm
                || s.naming_singer.is_some()
                || s.naming_key.is_some()
        })
    else {
        return;
    };
    p.layer();
    p.rect(0.0, 0.0, w, h, 0.0, fade(glass::BLACK, 0x80));
    // Under the screen the window takes the whole of, a touch is one on the field: only the buttons end it.
    crate::sugar::hit(s, Rect::new(0.0, 0.0, w, h), Target::NameField);
    let ww = (w - 40.0).min(360.0);
    let r = Rect::new((w - ww) * 0.5, (h * 0.28).max(60.0), ww, 196.0);
    p.glow(r.x, r.y + 12.0, r.w, r.h, 26.0, 30.0, fade(glass::BLACK, 0xa0));
    glass::pane(p, r, 26.0, WHITE, 1.0);
    p.rect(r.x, r.y, r.w, r.h, 26.0, fade(NIGHT, 0x9c));
    glass::film(p, r, 26.0, 0x10, 1.0);
    let pad = 22.0;
    use crate::mods::service::Login;
    let keyed = s.naming_key.and_then(|n| crate::mods::service::installed().get(usize::from(n)).cloned());
    let key_of = keyed.as_ref().map(|m| match &m.login {
        Login::Key { label, .. } if !label.is_empty() => label.clone(),
        _ => format!("{} key", m.name),
    });
    let title = match what {
        _ if key_of.is_some() => key_of.as_deref().unwrap_or_default(),
        _ if s.naming_artist => "Artist",
        _ if s.naming_lastfm => "Last.fm username (- to clear)",
        _ if s.naming_singer.is_some() => "Singer's name",
        _ if s.naming_note => "Mix notes",
        _ if s.naming_mix.is_some() => "Rename mix",
        Shelf::Tag(_) => "Rename tag",
        _ => "Rename playlist",
    };
    p.text(r.x + pad, r.y + 40.0, Style::new(19.0, Weight::Bold, TEXT), title);
    let field = Rect::new(r.x + pad, r.y + 60.0, r.w - pad * 2.0, 50.0);
    glass::film(p, field, 16.0, 0x22, 1.0);
    let ink = Style::new(16.0, Weight::Semibold, TEXT);
    let room = field.w - 32.0;
    let tw = p.text_width(ink, &s.name_buf).min(room);
    if s.name_buf.is_empty() {
        let free = keyed.as_ref().and_then(|m| match &m.login {
            Login::Key { url, .. } if !url.is_empty() => Some(format!("Free from {url}")),
            _ => None,
        });
        let hint = free.as_deref().unwrap_or(if keyed.is_some() { "Type or paste the key" } else { "Name" });
        p.text(field.x + 16.0, field.y + 31.0, Style::new(16.0, Weight::Regular, SOFT), hint);
    } else {
        p.text_in(field.x + 16.0, field.y + 31.0, room, ink, &s.name_buf);
    }
    // The caret breathes as the player's own fields' do.
    let on = (s.listen.springs.clock * 1.6).fract() < 0.6;
    if on {
        p.rect(field.x + 17.0 + tw, field.y + 14.0, 2.0, 22.0, 1.0, WHITE);
    }
    let bw = (r.w - pad * 2.0 - 12.0) * 0.5;
    let by = r.y + r.h - pad - 44.0;
    let done = if keyed.is_some() { "Keep" } else { "Rename" };
    for (n, (label, keep)) in [("Cancel", false), (done, true)].into_iter().enumerate() {
        let b = Rect::new(r.x + pad + n as f32 * (bw + 12.0), by, bw, 44.0);
        let t = Target::NameDone(keep);
        let held = s.lit(t);
        if keep {
            let ok = !s.name_buf.trim().is_empty();
            p.rect(
                b.x,
                b.y,
                b.w,
                b.h,
                22.0,
                if held {
                    SOFT
                } else if ok {
                    WHITE
                } else {
                    fade(WHITE, 0x60)
                },
            );
        } else {
            glass::film(p, b, 22.0, if held { 0x3a } else { 0x1e }, 1.0);
        }
        let st = Style::new(15.0, Weight::Bold, if keep { INK } else { TEXT });
        let lw = p.text_width(st, label);
        p.text(b.x + (b.w - lw) * 0.5, b.y + 27.0, st, label);
        crate::sugar::hit(s, b, t);
    }
}

/// Whether the player is shown, so the phone may be turned upright.
pub fn shown(s: &State) -> bool {
    s.view == View::Lib && !s.mini
}

/// How far right row `n` of the list `list`, holding `what`, stands: out of line only while it first slides into
/// sight, then in line wherever it lies. One function for every list of rows in the player. On a whole pixel at
/// `scale`, so a row's words, picture and ground slide as one.
pub(crate) fn arriving(s: &mut State, scale: f32, list: u32, what: u64, n: usize) -> f32 {
    let (frame, dt) = (s.listen.springs.frame(), s.listen.springs.dt);
    let x = motion::snap(s.listen.arrivals.offset(list, what, n, frame, dt), scale);
    if x > 0.0 {
        s.listen.smooth = true;
    }
    x
}

/// A cheap mark of what a list holds: its length and its first item, so new content slides in afresh.
pub(crate) fn what_of(len: usize, first: impl std::hash::Hash) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (len, first).hash(&mut h);
    h.finish()
}

/// How soon a second press of the tab shown counts as pressed twice.
const TWICE: std::time::Duration = std::time::Duration::from_millis(300);

impl State {
    /// The list of the page shown in the player, the one its tab in the bar of pages takes to the top.
    pub(crate) fn shown_list(&self) -> usize {
        if self.listen.online.page().is_some() {
            return SCROLL_ARTIST;
        }
        match self.listen_tab {
            LISTEN_SEARCH => SCROLL_SEARCH,
            LISTEN_LISTS if self.history_page() => SCROLL_HISTORY,
            LISTEN_LISTS if self.listen_list => SCROLL_LIBRARY,
            LISTEN_LISTS => SCROLL_LISTS,
            LISTEN_LIBRARY => SCROLL_LIBRARY,
            _ => SCROLL_HOME,
        }
    }

    /// The tab of the page shown pressed again at `now`. Once: the page glides to its top, or at its top a list
    /// opened in it goes back to the tab's own page. Twice quickly: a quicker glide, and the page looks again.
    /// The first press acts at once; a second only adds to it.
    pub(crate) fn tab_again(&mut self, now: Instant) {
        let tab = self.listen_tab;
        let twice = self.listen.tab_tap.is_some_and(|(n, t)| n == tab && now.saturating_duration_since(t) < TWICE);
        self.listen.tab_tap = if twice { None } else { Some((tab, now)) };
        let n = self.shown_list();
        // The library's place at rest is its own; the glide takes it from there.
        if n == SCROLL_LIBRARY && !self.listen.scroll[n].busy() {
            self.listen.scroll[n].at = self.scroll;
        }
        let l = &mut self.listen.scroll[n];
        let top = l.at_top();
        if twice {
            if !top {
                l.glide_up(0.15);
            }
            self.listen_refresh(n);
        } else if !top {
            l.glide_up(0.3);
        } else if !self.listen.online.pages.is_empty() {
            self.listen.online.pages.clear();
            self.listen.scroll[SCROLL_ARTIST] = Scroll::default();
        } else if tab == LISTEN_LISTS && self.listen_list {
            self.close_listen_list();
        }
    }
}

/// Pulled down past the top: a ring that fills as it is pulled and turns once it is far enough; after a look
/// again it says so as it fades.
pub fn refresher(p: &mut Painter, s: &mut State, (cx, cy): (f32, f32), at: f32) {
    // While the answer is still to come the ring turns on; it settles from when it is in. A look that never
    // answers lets it go after a while.
    // Timed from the look itself: timed from `refreshed`, which this moves on, it would never run out.
    let asked = s.refreshed.and(s.listen.looked).map_or(f32::MAX, |t| t.elapsed().as_secs_f32());
    if asked < 8.0 && (s.scanning() || s.listen.online.waiting()) {
        s.refreshed = Some(Instant::now());
    }
    let since = s.refreshed.map_or(f32::MAX, |t| t.elapsed().as_secs_f32());
    if at >= -2.0 && since > 1.2 {
        return;
    }
    let pulled = (-at / PULL_TO_REFRESH).clamp(0.0, 1.0);
    let ready = pulled >= 1.0;
    let (alpha, fill) = if since < 1.2 { (1.0 - since / 1.2, 1.0) } else { (pulled, pulled) };
    let a = (alpha * 255.0) as u32;
    glass::button(p, (cx, cy), 16.0, WHITE, (0x18 as f32 * alpha) as u32);
    let turn = if ready || since < 1.2 { (s.listen.springs.clock * 1.2).fract() } else { 0.0 };
    p.arc(cx, cy, 9.0, 2.5, turn, 0.8 * fill, fade(WHITE, a));
    if since < 1.2 {
        let st = Style::new(12.5, Weight::Semibold, fade(SOFT, a));
        let text = "Up to date";
        p.text(cx - p.text_width(st, text) * 0.5, cy + 34.0, st, text);
    }
    s.listen.smooth = true;
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_player_rests_within_its_springs_own_time() {
        // Steps of a 120 Hz screen, handed in: one second of them is more than any spring of the player needs.
        let mut s = crate::state::State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Lib;
        s.view_at = None;
        s.listen.springs.step = Some(1.0 / 120.0);
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut frames = 0;
        while frames < 120 {
            s.tick();
            p.begin(1.0);
            crate::sugar::paint(&mut p, &mut s, 1280.0, 800.0);
            if !s.animating() {
                break;
            }
            frames += 1;
        }
        println!("MEASURE Lib rests after {frames} frames of 8.3 ms");
        assert!(frames < 120, "the player kept asking for frames: {:?}", s.listen.kept_by());
    }

    #[test]
    fn the_songs_heard_are_remembered_up_to_a_bound() {
        let mut p = super::Player::default();
        (0..500).for_each(|n| p.heard_one(n.to_string()));
        assert_eq!((p.heard.len(), p.heard[0].as_str()), (super::HEARD, "380"));
    }
    use super::*;
    use std::time::Duration;

    #[test]
    fn covers_in_sight_stay_while_a_long_list_flies_past_and_asks_stay_few() {
        let mut c = Covers::default();
        let held = Path::new("/nowhere/held.mp3");
        let settle = |c: &mut Covers| {
            for _ in 0..2_000 {
                c.take_in();
                if c.waiting == 0 {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("{} covers never came", c.waiting);
        };
        c.of_file(held);
        settle(&mut c);
        for n in 0..1_000 {
            // A frame: what came taken in, the next song asked for and the one held in sight drawn again.
            c.take_in();
            c.of_file(Path::new(&format!("/nowhere/{n}.mp3")));
            c.of_file(held);
            assert!(c.known.len() <= Covers::KEPT + Covers::ASKED + 4, "{} kept", c.known.len());
            if n % 100 == 0 {
                settle(&mut c);
            }
        }
        settle(&mut c);
        assert!(c.known.get(held).is_some_and(|k| k.0.is_some()), "the cover in sight was never dropped");
        assert!(c.known.contains_key(Path::new("/nowhere/999.mp3")), "the last asked is fetched");
    }

    fn player() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Lib;
        s
    }

    /// Steps list `n` by `secs` in frames of a 120 Hz screen.
    fn run(s: &mut State, n: usize, secs: f32) {
        for _ in 0..(secs * 120.0).round() as usize {
            s.listen.scroll[n].step(1.0 / 120.0);
        }
    }

    fn down(s: &mut State, n: usize) {
        s.listen.scroll[n].max = 9000.0;
        s.listen.scroll[n].at = 2400.0;
    }

    #[test]
    fn the_tab_shown_pressed_once_glides_its_page_to_the_top_and_does_not_look_again() {
        for (tab, n) in [(LISTEN_HOME, SCROLL_HOME), (LISTEN_SEARCH, SCROLL_SEARCH), (LISTEN_LISTS, SCROLL_LISTS)] {
            let mut s = player();
            s.listen_tab = tab;
            down(&mut s, n);
            let t = Instant::now();
            s.tab_again(t);
            run(&mut s, n, 0.15);
            let half = s.listen.scroll[n].at;
            assert!(half > 0.0 && half < 1200.0, "tab {tab}: eased, past half way at half time: {half}");
            run(&mut s, n, 0.2);
            assert!(s.listen.scroll[n].at_top() && !s.listen.scroll[n].moving(), "tab {tab}: at rest on top");
            assert!(s.refreshed.is_none(), "tab {tab}: one press does not look again");
            // At the top, one more press later on does nothing.
            s.tab_again(t + Duration::from_secs(2));
            assert!(s.refreshed.is_none() && s.listen.scroll[n].at_top(), "tab {tab}");
            assert!(!s.listen.typing, "tab {tab}: no keyboard");
        }
    }

    #[test]
    fn the_tab_shown_pressed_twice_glides_quicker_and_looks_again() {
        for (tab, n) in [(LISTEN_HOME, SCROLL_HOME), (LISTEN_SEARCH, SCROLL_SEARCH), (LISTEN_LISTS, SCROLL_LISTS)] {
            let mut s = player();
            s.listen_tab = tab;
            down(&mut s, n);
            let t = Instant::now();
            s.tab_again(t);
            run(&mut s, n, 0.05);
            s.tab_again(t + Duration::from_millis(50));
            assert!(s.refreshed.is_some(), "tab {tab}: twice looks again at once");
            run(&mut s, n, 0.16);
            assert!(s.listen.scroll[n].at_top(), "tab {tab}: the quicker glide is over in about 150 ms");
            // Twice at the top only looks again.
            s.refreshed = None;
            s.tab_again(t + Duration::from_secs(3));
            s.tab_again(t + Duration::from_millis(3200));
            assert!(s.refreshed.is_some() && s.listen.scroll[n].at_top(), "tab {tab}");
            // Two presses farther apart than that are each a first.
            s.refreshed = None;
            s.tab_again(t + Duration::from_secs(5));
            s.tab_again(t + Duration::from_secs(6));
            assert!(s.refreshed.is_none(), "tab {tab}");
        }
    }

    #[test]
    fn the_library_glides_from_its_own_place_to_the_top() {
        let mut s = player();
        s.listen_tab = LISTEN_LIBRARY;
        s.listen.scroll[SCROLL_LIBRARY].max = 9000.0;
        s.scroll = 1800.0;
        s.tab_again(Instant::now());
        assert!(s.listen.scroll[SCROLL_LIBRARY].busy(), "the glide has the list, not its place at rest");
        assert_eq!(s.listen.scroll[SCROLL_LIBRARY].at, 1800.0);
        let mut frames = 0;
        while s.listen.scroll[SCROLL_LIBRARY].at > 0.0 {
            run(&mut s, SCROLL_LIBRARY, 1.0 / 120.0);
            frames += 1;
        }
        assert!((34..=38).contains(&frames), "about 300 ms: {frames} frames");
        assert!(s.listen.scroll[SCROLL_LIBRARY].moving(), "one frame more, for the page to take the top");
        run(&mut s, SCROLL_LIBRARY, 1.0 / 120.0);
        assert!(!s.listen.scroll[SCROLL_LIBRARY].moving(), "then at rest, costing nothing");
    }

    /// Every quad, picture and glyph painted, keyed by what it is and where across, with its height on screen.
    fn parts(p: &sugar_ui::Painter) -> std::collections::HashMap<String, Vec<f32>> {
        let mut m: std::collections::HashMap<String, Vec<f32>> = std::collections::HashMap::new();
        // A soft glow drifts on its own clock, a scroll bar's thumb goes at its own pace, and the dots of the ring
        // a pull past the top fills turn as it is pulled: none is a row.
        for q in p.quads().iter().filter(|q| q.soft == 0.0 && q.rect[3] < q.rect[2] * 8.0 && q.rect[2] > 6.0) {
            let [x, y, w, h] = q.rect;
            m.entry(format!("q{x:.2} {w:.2} {h:.2} {} {}", q.fill, q.radius)).or_default().push(y);
        }
        for q in p.pics() {
            let [x, y, w, h] = q.rect;
            m.entry(format!("p{x:.2} {w:.2} {h:.2} {:?}", q.uv)).or_default().push(y);
        }
        for g in p.glyphs() {
            m.entry(format!("g{:.2} {:?} {}", g.pos[0], g.uv, g.colour)).or_default().push(g.pos[1]);
        }
        m
    }

    /// Paints the list at each place in `at` and asks that every part that moves between two steps moves by the
    /// same whole number of device pixels as every other: a row's words stepping a pixel apart from its ground
    /// is the shake.
    fn moves_as_one(
        name: &str,
        s: &mut State,
        scale: f32,
        w: f32,
        h: f32,
        at: &mut dyn FnMut(&mut State, usize) -> bool,
    ) -> usize {
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut frames = Vec::new();
        while at(s, frames.len()) {
            p.begin(scale);
            crate::sugar::paint(&mut p, s, w / scale, h / scale);
            frames.push(parts(&p));
        }
        let k = frames.len();
        // Parts in every frame alike in shape and across: what grows or slides on its own clock is not a row.
        let kept: Vec<&String> = frames[0]
            .keys()
            .filter(|key| frames.iter().all(|f| f.get(*key).map(Vec::len) == frames[0].get(*key).map(Vec::len)))
            .collect();
        assert!(kept.len() > 20, "{name}: only {} parts painted alike in every frame", kept.len());
        // A lens of glass settling drifts by hundredths of a pixel a frame: a row steps a whole one, or a third
        // of one where it is not held to whole pixels.
        const DRIFT: f32 = 0.1;
        // How far each part went to its nearest like in the next frame: a row steps a pixel or two, a part more
        // than that from any like of its own came into sight, left, or is text that changed by the clock.
        let near = |pair: &[std::collections::HashMap<String, Vec<f32>>], key: &String, y: f32| {
            let now = pair[1].get(key).map_or(&[][..], Vec::as_slice);
            now.iter().map(|n| n - y).min_by(|a, b| a.abs().total_cmp(&b.abs())).filter(|d| d.abs() <= 2.5)
        };
        // The keys of the parts that scroll: what stays through every frame is the page around the list.
        let mut scrolls = std::collections::HashSet::new();
        for pair in frames.windows(2) {
            for (key, was) in &pair[0] {
                if was.iter().any(|&y| (0.0..h).contains(&y) && near(pair, key, y).is_some_and(|d| d.abs() > DRIFT)) {
                    scrolls.insert(key);
                }
            }
        }
        let mut rows = 0;
        for (step, pair) in frames.windows(2).enumerate() {
            let (mut by, mut moved, mut stayed) = (None, 0, None);
            for (key, was) in pair[0].iter().filter(|(key, _)| scrolls.contains(key)) {
                // Only what is in sight: a part painted past the screen's edge shakes for nobody.
                for &y in was.iter().filter(|y| (0.0..h).contains(*y)) {
                    let Some(d) = near(pair, key, y) else { continue };
                    if d.abs() <= DRIFT {
                        stayed.get_or_insert((key, y));
                        continue;
                    }
                    assert!(
                        (d - d.round()).abs() < 0.02,
                        "{name} at {scale} step {step}: {key} at {y} moved {d} pixels"
                    );
                    let first = *by.get_or_insert((d.round(), key, y));
                    assert!(
                        first.0 == d.round(),
                        "{name} at {scale} step {step}: {key} at {y} moved {d} pixels while {} at {} moved {}",
                        first.1,
                        first.2,
                        first.0
                    );
                    moved += 1;
                }
            }
            if let (Some(by), Some(stayed)) = (by, stayed) {
                panic!(
                    "{name} at {scale} step {step}: {} at {} stayed while {} moved {} pixels",
                    stayed.0, stayed.1, by.1, by.0
                );
            }
            rows = rows.max(moved);
        }
        assert!(k > 3, "{name}: the list was painted at {k} places");
        assert!(rows > 10, "{name} at {scale}: no rows moved, at most {rows} parts at a step");
        rows
    }

    /// Lets the rows of the page slide in afresh at set steps and asks, at every frame of the slide, that each
    /// part stands a whole number of device pixels right of where it rests: a row's words half a pixel off its
    /// ground while it slides is the shake.
    fn slides_as_one(name: &str, s: &mut State, scale: f32, w: f32, h: f32) {
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut paint = |s: &mut State| {
            p.begin(scale);
            crate::sugar::paint(&mut p, s, w / scale, h / scale);
            let mut xs: Vec<(String, f32)> = Vec::new();
            xs.extend(p.quads().iter().filter(|q| q.soft == 0.0).map(|q| (format!("q{:.2}", q.rect[1]), q.rect[0])));
            xs.extend(p.pics().iter().map(|q| (format!("p{:.2}", q.rect[1]), q.rect[0])));
            xs.extend(p.glyphs().iter().map(|g| (format!("g{:.2} {:?}", g.pos[1], g.uv), g.pos[0])));
            xs
        };
        s.listen.springs.step = Some(1.0 / 60.0);
        for _ in 0..90 {
            paint(s);
        }
        s.listen.arrivals = motion::Arrivals::default();
        // Only the frames while rows slide: what moves after on its own clock is not a row.
        let frames: Vec<_> = (0..90).map(|_| (paint(s), s.listen.arrivals.moving())).collect();
        let rest = &frames.last().expect("painted").0;
        let mut slid = 0;
        let sliding = frames.iter().map(|(f, moving)| (f, *moving)).enumerate();
        for (step, f) in sliding.filter(|(_, (f, moving))| *moving && f.len() == rest.len()).map(|(n, (f, _))| (n, f)) {
            for ((key, x), (was, home)) in f.iter().zip(rest) {
                if key != was {
                    continue;
                }
                let d = x - home;
                assert!((d - d.round()).abs() < 0.02, "{name} at {scale} step {step}: {key} stands {d} pixels right");
                slid += usize::from(d.abs() > 0.5);
            }
        }
        assert!(slid > 20, "{name} at {scale}: no rows slid in, {slid} parts out of line");
        s.listen.springs.step = None;
    }

    #[test]
    fn every_part_of_a_row_slides_in_as_one() {
        for scale in [2.6f32, 2.36] {
            for (name, mut s, _) in other_lists() {
                if name == "search results" || name == "the Lists tab" || name == "history" {
                    slides_as_one(name, &mut s, scale, 1080.0, 2316.0);
                }
            }
            let mut s = player();
            songs(&mut s, 200);
            s.listen_tab = LISTEN_LIBRARY;
            slides_as_one("player library", &mut s, scale, 1080.0, 2316.0);
        }
    }

    /// A song of the library playing on the first deck: the bar of what plays and its moving marks are shown.
    fn playing(s: &mut State) {
        if s.entries.is_empty() {
            songs(s, 1);
        }
        s.decks[0].loaded = Some(crate::state::tests::song_of(s, 0, 4));
        s.decks[0].load_number = 1;
        s.telemetry.decks[0].playing = true;
    }

    fn songs(s: &mut State, count: usize) {
        let first = s.entries.len();
        for n in 0..count {
            s.entries.push(crate::library::file(format!("/m/{n}.mp3").into(), &format!("Song {n}"), "Its singer", "m"));
        }
        s.meta = vec![None; s.entries.len()];
        s.shown = (first as u32..s.entries.len() as u32).collect();
    }

    /// A list scrolled part way under its head, the head's pills and the bar over it, upright, lying and on a
    /// desktop; `tag` names the run.
    fn list_pictures(tag: &str) {
        for (shape, size, scale) in
            [("upright", (1080.0, 2316.0), 2.6), ("lying", (2316.0, 1080.0), 2.6), ("desktop", (1920.0, 1080.0), 1.0)]
        {
            for (page, at) in [("library", 37.0), ("home", 120.0)] {
                let mut s = player();
                songs(&mut s, 200);
                s.listen_tab = if page == "home" { LISTEN_HOME } else { LISTEN_LIBRARY };
                s.listen_list = page == "library";
                s.scroll = at;
                s.listen.scroll[SCROLL_HOME].at = at;
                crate::picture(&mut s, size, scale, &format!("/tmp/lying/{tag}-{page}-{shape}.ppm"));
            }
            for at in [300.0, 390.0, 410.0] {
                let mut s = player();
                let service = Some(crate::hub::Service::ALL[0]);
                s.listen.online.pages.push(online::Page { service, top: hits(40), ..online::Page::default() });
                s.listen.scroll[SCROLL_ARTIST].max = 5000.0;
                s.listen.scroll[SCROLL_ARTIST].at = at;
                crate::picture(&mut s, size, scale, &format!("/tmp/lying/{tag}-opened-{shape}-{at}.ppm"));
            }
        }
    }

    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_lists_under_their_heads() {
        list_pictures("list");
    }

    #[test]
    fn every_part_of_a_row_moves_as_one_while_lists_scroll_by_a_third_of_a_pixel() {
        for scale in [2.6f32, 2.36] {
            for (w, h) in [(1080.0, 2316.0), (2316.0, 1080.0)] {
                let third = 1.0 / 3.0 / scale;
                let mut s = player();
                songs(&mut s, 200);
                s.listen_tab = LISTEN_LIBRARY;
                moves_as_one("player library", &mut s, scale, w, h, &mut |s, k| {
                    s.scroll = 300.0 + k as f32 * third;
                    k < 30
                });
                let mut s = player();
                s.listen.online.picks.1 = (0..40)
                    .map(|n| sugar_net::Hit {
                        id: format!("v{n}"),
                        title: format!("Song {n}"),
                        artist: "Its singer".to_owned(),
                        seconds: 180,
                        art: String::new(),
                        isrc: None,
                    })
                    .collect();
                s.listen_tab = LISTEN_HOME;
                moves_as_one("home", &mut s, scale, w, h, &mut |s, k| {
                    s.listen.scroll[SCROLL_HOME].at = 200.0 + k as f32 * third;
                    k < 30
                });
                // Pulled past its top and springing back.
                moves_as_one("home springing back", &mut s, scale, w, h, &mut |s, k| {
                    if k == 0 {
                        s.listen.scroll[SCROLL_HOME].at = 0.0;
                        s.listen.scroll[SCROLL_HOME].drag(60.0);
                        s.listen.scroll[SCROLL_HOME].release();
                    } else {
                        s.listen.scroll[SCROLL_HOME].step(1.0 / 1200.0);
                    }
                    k < 60
                });
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = View::Dj;
                s.browser = Some(0);
                songs(&mut s, 200);
                moves_as_one("DJ library", &mut s, scale, w, h, &mut |s, k| {
                    s.scroll = 300.0 + k as f32 * third;
                    k < 30
                });
                // Easing after a fling, and springing back past the top.
                let mut s = player();
                songs(&mut s, 200);
                s.listen_tab = LISTEN_LIBRARY;
                // Its springs step as finely as the fling does, so what eases with the rows keeps within a step.
                s.listen.stepped(1.0 / 1200.0);
                moves_as_one("player library easing", &mut s, scale, w, h, &mut |s, k| {
                    if k == 0 {
                        s.listen.scroll[SCROLL_LIBRARY].max = 9000.0;
                        s.listen.scroll[SCROLL_LIBRARY].at = 600.0;
                        s.scroll = 600.0;
                        s.listen.scroll[SCROLL_LIBRARY].fling(100.0);
                    } else {
                        s.listen.scroll[SCROLL_LIBRARY].step(1.0 / 120.0);
                    }
                    k < 60
                });
            }
        }
    }

    /// Songs found online, as a search or a page fills its rows.
    fn hits(count: usize) -> Vec<sugar_net::Hit> {
        (0..count)
            .map(|n| sugar_net::Hit {
                id: format!("v{n}"),
                title: format!("Song {n}"),
                artist: "Its singer".to_owned(),
                seconds: 180,
                art: String::new(),
                isrc: None,
            })
            .collect()
    }

    /// The player's other lists, made up here: search results, an opened account list, an artist, an album, the
    /// history and the Lists tab, each scrolled by thirds of a pixel, eased after a fling and sprung back.
    /// A player state made on the heap: a list of them keeps the test's stack light in debug builds.
    #[inline(never)]
    fn player_on_heap() -> Box<State> {
        Box::new(player())
    }

    fn other_lists() -> Vec<(&'static str, Box<State>, usize)> {
        let found = |s: &mut State| {
            let f = &mut s.listen.online.found;
            f.words = "song".into();
            s.listen.words = "song".into();
            f.songs = hits(80);
            f.from = vec![crate::hub::Service::ALL[0]; 80];
            f.also = vec![Vec::new(); 80];
        };
        let page = |album: bool, service: bool| {
            let mut s = player_on_heap();
            let album = album.then(|| sugar_net::catalog::Album { title: "An album".into(), ..Default::default() });
            let service = service.then_some(crate::hub::Service::ALL[0]);
            // An account's list still coming shows that more is on its way under its rows.
            let loading = service.is_some();
            s.listen.online.pages.push(online::Page { service, album, top: hits(80), loading, ..Default::default() });
            s
        };
        let mut search = player_on_heap();
        search.listen_tab = LISTEN_SEARCH;
        found(&mut search);
        let mut history = player_on_heap();
        songs(&mut history, 120);
        // Oldest first, as plays are kept, and at set times: the rows read the same whenever the test runs.
        for n in (0..120u64).rev() {
            let key = format!("/m/{n}.mp3");
            let play = crate::plays::Play {
                at: 1_797_508_800 - n * 600,
                decks: false,
                key,
                title: format!("Song {n}"),
                artist: "Its singer".into(),
            };
            history.plays.add(play);
        }
        history.listen_tab = LISTEN_LISTS;
        history.listen_list = true;
        history.shelf = crate::state::Shelf::History;
        let mut lists = player_on_heap();
        lists.listen_tab = LISTEN_LISTS;
        vec![
            ("search results", search, SCROLL_SEARCH),
            ("an opened account list", page(true, true), SCROLL_ARTIST),
            ("an artist", page(false, false), SCROLL_ARTIST),
            ("an album", page(true, false), SCROLL_ARTIST),
            ("history", history, SCROLL_HISTORY),
            ("the Lists tab", lists, SCROLL_LISTS),
        ]
    }

    #[test]
    fn every_part_of_a_row_moves_as_one_in_search_pages_history_and_lists() {
        for (w, h) in [(1080.0f32, 2316.0f32)] {
            for scale in [2.6f32, 2.36] {
                let third = 1.0 / 3.0 / scale;
                for (on, (name, mut s, n)) in
                    [false, true].into_iter().flat_map(|on| other_lists().into_iter().map(move |l| (on, l)))
                {
                    let lists = name == "the Lists tab";
                    if on {
                        playing(&mut s);
                    }
                    let name = &format!("{name}{}", if on { " with a song playing" } else { "" });
                    // The page's own arrival settled first: its heading rises with it, not with the rows.
                    let mut p =
                        sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
                    s.listen.springs.step = Some(1.0 / 30.0);
                    for _ in 0..60 {
                        p.begin(scale);
                        crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
                    }
                    // What eases on its own goes on by set steps, so no frame of the proof waits on the clock.
                    s.listen.springs.step = Some(1.0 / 120.0);
                    // Near its foot, where the last rows and what says more is coming pass the bars at the bottom.
                    let foot = s.listen.scroll[n].max;
                    if !lists && foot > 200.0 {
                        // The rows there slide in as they are first seen: let them settle before the proof.
                        s.listen.scroll[n].at = foot - 40.0;
                        for _ in 0..60 {
                            p.begin(scale);
                            crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
                        }
                        moves_as_one(&format!("{name} at its foot"), &mut s, scale, w, h, &mut |s, k| {
                            s.listen.scroll[n].at = foot - 40.0 + k as f32 * third;
                            k < 30
                        });
                    }
                    let rows = moves_as_one(name, &mut s, scale, w, h, &mut |s, k| {
                        s.listen.scroll[n].max = s.listen.scroll[n].max.max(9000.0);
                        s.listen.scroll[n].at = if lists { k as f32 * third } else { 200.0 + k as f32 * third };
                        k < 30
                    });
                    assert!(rows > 10, "{name}: no rows moved, at most {rows} parts at a step");
                    let mut eased = |s: &mut State, k: usize| {
                        if k == 0 {
                            s.listen.scroll[n].max = s.listen.scroll[n].max.max(9000.0);
                            s.listen.scroll[n].at = 600.0;
                            s.listen.scroll[n].fling(100.0);
                        } else {
                            s.listen.scroll[n].step(1.0 / 120.0);
                        }
                        k < 60
                    };
                    if !lists {
                        moves_as_one(&format!("{name} easing"), &mut s, scale, w, h, &mut eased);
                    }
                    moves_as_one(&format!("{name} springing back"), &mut s, scale, w, h, &mut |s, k| {
                        if k == 0 {
                            s.listen.scroll[n].at = 0.0;
                            s.listen.scroll[n].drag(60.0);
                            s.listen.scroll[n].release();
                        } else {
                            s.listen.scroll[n].step(1.0 / 120.0);
                        }
                        k < 60
                    });
                }
            }
        }
    }

    #[test]
    fn the_queue_sheet_moves_its_rows_as_one_while_it_slides_up() {
        for scale in [2.6f32, 2.36] {
            let mut s = player();
            for n in 0..30 {
                let hit = sugar_net::Hit {
                    id: format!("v{n}"),
                    title: format!("Song {n}"),
                    artist: "Its singer".to_owned(),
                    seconds: 180,
                    art: String::new(),
                    isrc: None,
                };
                s.listen.up_next.push(Up::Hit(hit, crate::hub::Service::Archive));
            }
            let r = Rect::new(0.0, 0.0, 1080.0 / scale, 2316.0 / scale);
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            let mut frames = Vec::new();
            s.listen.stepped(1.0 / 120.0);
            for k in 0..30 {
                // The sheet coming up a third of a device pixel a frame.
                let shown = 1.0 - (40.0 - k as f32 / 3.0) / scale / r.h;
                p.begin(scale);
                now::queue(&mut p, &mut s, r, None, Palette::default(), shown);
                frames.push(parts(&p));
            }
            // Then up and dragged down by its grip a third of a pixel a frame, the sheet easing after the finger.
            let up = frames.len();
            for k in 0..60 {
                s.listen.queue_pull = k as f32 / 3.0 / scale;
                p.begin(scale);
                now::queue(&mut p, &mut s, r, None, Palette::default(), 1.0);
                frames.push(parts(&p));
            }
            let (first, last) = (&frames[up], &frames[frames.len() - 1]);
            let fell =
                first.iter().filter_map(|(key, a)| Some(last.get(key)?.first()? - a.first()?)).fold(0.0, f32::max);
            assert!(fell >= 4.0, "at {scale} the sheet dragged by its grip came down only {fell} device pixels");
            let frames: Vec<_> = frames.into_iter().enumerate().filter(|(n, _)| *n != up).map(|(_, f)| f).collect();
            for (step, pair) in frames.windows(2).enumerate() {
                let mut by = std::collections::BTreeSet::new();
                for (key, ys) in &pair[1] {
                    let Some(was) = pair[0].get(key).filter(|w| w.len() == ys.len()) else { continue };
                    for (a, b) in was.iter().zip(ys) {
                        let d = b - a;
                        assert!((d - d.round()).abs() < 1e-2, "at {scale} step {step}: {key} moved {d} device pixels");
                        if d.abs() > 1e-3 {
                            by.insert(d.round() as i32);
                        }
                    }
                }
                assert!(by.len() <= 1, "at {scale} step {step}: parts moved by {by:?} pixels apart");
            }
        }
    }

    /// Swipes row `t` across by thirds of a device pixel and asks, at every step, that each part of the screen
    /// moves by whole pixels: the row's words stepping half a pixel apart from its ground is the shake.
    fn swipes_as_one(name: &str, s: &mut State, t: Target, scale: f32) {
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut paint = |s: &mut State| {
            p.begin(scale);
            crate::sugar::paint(&mut p, s, 1080.0 / scale, 2316.0 / scale);
            let mut xs: Vec<(String, f32)> = Vec::new();
            let quads = p.quads().iter().filter(|q| q.soft == 0.0);
            xs.extend(quads.map(|q| (format!("q{:.2} {:.2} {}", q.rect[1], q.rect[2], q.fill), q.rect[0])));
            xs.extend(p.pics().iter().map(|q| (format!("p{:.2}", q.rect[1]), q.rect[0])));
            xs.extend(p.glyphs().iter().map(|g| (format!("g{:.2} {:?}", g.pos[1], g.uv), g.pos[0])));
            xs
        };
        s.listen.springs.step = Some(1.0 / 60.0);
        for _ in 0..90 {
            paint(s);
        }
        let mut was = paint(s);
        let mut slid = 0;
        for k in 1..40 {
            s.listen.row_swipe = Some(RowSwipe { what: t, dx: 4.0 + k as f32 / 3.0 / scale, across: Some(true) });
            let f = paint(s);
            // Each part against its nearest like a frame before: the row steps a pixel at most.
            for (key, x) in &f {
                let near = was.iter().filter(|(k, _)| k == key).map(|(_, w)| x - w);
                let Some(d) = near.min_by(|a, b| a.abs().total_cmp(&b.abs())).filter(|d| d.abs() <= 2.5) else {
                    continue;
                };
                // Glass settling below drifts by tenths of a pixel on its own clock; it is not the row.
                if d.abs() <= 0.15 {
                    continue;
                }
                assert!((d - d.round()).abs() < 0.02, "{name} at {scale} step {k}: {key} at {x} moved {d} pixels");
                slid += usize::from(d.abs() > 0.5);
            }
            was = f;
        }
        assert!(slid > 20, "{name} at {scale}: the row did not follow, {slid} parts out of line");
        s.listen.row_swipe = None;
        s.listen.springs.step = None;
    }

    /// The state stays light enough to move about a 2 MB thread: its big parts live on the heap.
    #[test]
    fn the_state_is_light_to_move() {
        let size = std::mem::size_of::<State>();
        assert!(size < 64 * 1024, "the state is {size} bytes");
    }

    /// Swipes a row of each list right past the screen's edge: all the way, its touch keeps the row's own place,
    /// so the finger never loses the row it drags.
    #[test]
    fn a_row_swiped_right_all_the_way_keeps_its_touch_where_the_row_stands() {
        let scale = 2.6;
        for (name, mut s, _) in other_lists() {
            if !matches!(name, "search results" | "an artist" | "history") {
                continue;
            }
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            let mut paint = |s: &mut State| {
                s.tick();
                p.begin(scale);
                crate::sugar::paint(&mut p, s, 1080.0 / scale, 2316.0 / scale);
            };
            for _ in 0..60 {
                paint(&mut s);
            }
            let row = |t: Target| matches!(t, Target::ListenSong(_) | Target::ListenOnline(..));
            let home = s.hits.iter().filter(|h| row(h.target)).nth(2).unwrap_or_else(|| panic!("{name}: no row"));
            let (home, t) = (home.rect, home.target);
            let (x, y) = (home.x + home.w * 0.5, home.y + home.h * 0.5);
            s.pointer_down(1, x, y);
            for k in 1..=40 {
                s.pointer_move(1, x + k as f32 * 12.0, y);
                paint(&mut s);
                let at = s.hits.iter().rev().find(|h| h.target == t).map(|h| h.rect);
                assert_eq!(at, Some(home), "{name}: {} points along, the row's touch left its place", k * 12);
            }
            let dx = s.listen.row_swipe.map_or(0.0, |w| w.dx);
            assert!(dx > 400.0, "{name}: the row went {dx} with the finger");
            s.pointer_up(1, y);
        }
    }

    #[test]
    fn every_part_of_a_swiped_row_follows_the_finger_as_one() {
        for scale in [2.6f32, 2.36] {
            let mut s = player();
            songs(&mut s, 200);
            s.listen_tab = LISTEN_LIBRARY;
            let t = Target::ListenSong(s.shown[3]);
            swipes_as_one("player library", &mut s, t, scale);
            for (name, mut s, _) in other_lists() {
                if name == "history" {
                    let t = Target::ListenSong(s.shown[2]);
                    swipes_as_one(name, &mut s, t, scale);
                }
            }
        }
    }

    #[test]
    fn every_part_moves_as_one_when_rows_come_or_the_phone_turns_while_a_list_moves() {
        for scale in [2.6f32, 2.36] {
            let third = 1.0 / 3.0 / scale;
            let (w, h) = (1080.0, 2316.0);
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            // An account's list whose next rows come while it scrolls: those in sight go on as one.
            let (_, mut s, n) = other_lists().swap_remove(1);
            s.listen.online.pages[0].top.truncate(30);
            s.listen.springs.step = Some(1.0 / 30.0);
            for _ in 0..60 {
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            s.listen.springs.step = Some(1.0 / 120.0);
            moves_as_one("a list whose rows come while it scrolls", &mut s, scale, w, h, &mut |s, k| {
                if k == 12 {
                    let page = s.listen.online.pages.last_mut().expect("the page");
                    page.top = hits(80);
                    page.loading = false;
                }
                s.listen.scroll[n].at = 300.0 + k as f32 * third;
                k < 30
            });
            // Dragged upright, then the phone turns on its side under the finger and the drag goes on.
            let mut s = player();
            s.listen.online.picks.1 = hits(40);
            s.listen_tab = LISTEN_HOME;
            s.listen.scroll[SCROLL_HOME].at = 200.0;
            for _ in 0..10 {
                s.listen.scroll[SCROLL_HOME].drag(-third);
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            moves_as_one("home dragged as the phone turns", &mut s, scale, h, w, &mut |s, k| {
                s.listen.scroll[SCROLL_HOME].drag(-third);
                k < 30
            });
            s.listen.springs.step = None;
        }
    }

    /// Pictures of what the scroll proof covers: a list still loading at its foot with a song playing, and a
    /// library row swiped halfway, upright on the phone and on a desktop.
    #[test]
    #[ignore]
    fn pictures_of_the_scroll_proof_cases() {
        let dir = std::path::Path::new("/tmp/proof");
        std::fs::create_dir_all(dir).unwrap();
        for (shape, (w, h, scale)) in [("phone", (1080.0f32, 2316.0f32, 2.6f32)), ("desktop", (1920.0, 1080.0, 1.0))] {
            let (_, mut foot, n) = other_lists().swap_remove(1);
            playing(&mut foot);
            let mut swiped = player_on_heap();
            songs(&mut swiped, 200);
            swiped.listen_tab = LISTEN_LIBRARY;
            let t = Target::ListenSong(swiped.shown[3]);
            for (name, mut s) in [("foot", foot), ("swiped", swiped)] {
                let mut p =
                    sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
                let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
                s.listen.springs.step = Some(1.0 / 30.0);
                for k in 0..90 {
                    if name == "foot" && k == 10 {
                        s.listen.scroll[n].at = s.listen.scroll[n].max - 40.0;
                    }
                    if name == "swiped" {
                        s.listen.row_swipe = Some(RowSwipe { what: t, dx: 44.3, across: Some(true) });
                    }
                    p.begin(scale);
                    crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
                }
                let ground = p.ground();
                r.render(&mut p, ground);
                r.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for b in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[b[2], b[1], b[0]]);
                        }
                    }
                    std::fs::write(dir.join(format!("{name}-{shape}.ppm")), out).unwrap();
                });
            }
        }
    }

    #[test]
    fn the_bar_of_pages_shows_no_lens_on_its_first_frame() {
        let mut s = player();
        s.listen_tab = LISTEN_LIBRARY;
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(2.6);
        crate::sugar::paint(&mut p, &mut s, 1080.0 / 2.6, 2316.0 / 2.6);
        // The lens is a round pane narrower than a third of the screen, low on it, over the bar.
        let lens = p.panes().iter().find(|g| {
            let [_, y, w, h] = g.rect;
            w < 1080.0 / 3.0 && y > 2316.0 - 140.0 * 2.6 && g.radius >= h * 0.45
        });
        assert!(lens.is_none(), "no lens lit at rest on the first frame: {:?}", lens.map(|g| g.rect));
    }

    #[test]
    fn page_heads_are_frost_with_no_rim_to_show_as_a_seam() {
        let mut s = player();
        songs(&mut s, 50);
        s.listen_tab = LISTEN_LIBRARY;
        s.listen_list = true;
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(2.6);
        crate::sugar::paint(&mut p, &mut s, 1080.0 / 2.6, 2316.0 / 2.6);
        let head = p.panes().iter().find(|g| g.rect[1] <= 0.0 && g.rect[2] >= 1080.0 - 1.0);
        assert!(head.is_some_and(|g| g.curve == 0.0 && g.bend == 0.0), "a flat frosted head over the page");
    }

    #[test]
    fn a_tap_on_the_library_is_read_against_the_rows_as_drawn() {
        let mut s = player();
        s.listen_tab = LISTEN_LIBRARY;
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        for k in 0..9 {
            s.scroll = 100.0 + k as f32 / 3.0 / 2.36;
            p.begin(2.36);
            crate::sugar::paint(&mut p, &mut s, 1080.0 / 2.36, 2316.0 / 2.36);
            let px = s.scroll_drawn * 2.36;
            assert!((px - px.round()).abs() < 1e-3, "drawn on a whole pixel: {px}");
            assert!((s.scroll_drawn - s.scroll).abs() <= 0.5 / 2.36 + 1e-4, "within half a pixel of its place");
        }
    }

    #[test]
    fn every_lists_last_row_scrolls_clear_of_the_playing_songs_strip() {
        for (w, h, scale) in [(1080.0f32, 2316.0f32, 2.6f32), (2316.0, 1080.0, 2.6), (1920.0, 1080.0, 1.0)] {
            let (w, h) = (w / scale, h / scale);
            let mut library = player_on_heap();
            songs(&mut library, 200);
            library.listen_tab = LISTEN_LIBRARY;
            let mut all = other_lists();
            all.push(("player library", library, SCROLL_LIBRARY));
            // The Lists tab made up here holds no lists, so no rows to reach the foot.
            for (name, mut s, n) in all.into_iter().filter(|l| l.0 != "the Lists tab") {
                let mut p =
                    sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
                s.listen.springs.step = Some(1.0 / 30.0);
                for _ in 0..60 {
                    s.listen.scroll[n].at = s.listen.scroll[n].max;
                    if n == SCROLL_LIBRARY {
                        s.scroll = s.listen.scroll[n].max;
                    }
                    p.begin(scale);
                    crate::sugar::paint(&mut p, &mut s, w, h);
                }
                // Upright the playing song is a strip over the tabs; wide it stands beside the pages, and the tabs
                // are what covers the list's foot.
                let covers = |t: &&crate::state::Hit| {
                    t.target == Target::ListenOpen || matches!(t.target, Target::ListenTab(_)) && t.rect.y > h * 0.5
                };
                let strip = s.hits.iter().filter(covers).map(|t| t.rect).min_by(|a, b| a.y.total_cmp(&b.y));
                let strip = strip.unwrap_or_else(|| panic!("{name} at {w}x{h}: nothing drawn at the foot"));
                let area = s.listen.areas[n];
                let last = s
                    .hits
                    .iter()
                    .filter(|t| t.rect.h >= 30.0 && t.rect.h < 120.0 && t.rect.w > area.w * 0.4)
                    .filter(|t| {
                        matches!(t.target, Target::ListenPick(_) | Target::ListenSong(_) | Target::ListenOnline(..))
                    })
                    .filter(|t| t.rect.y < strip.y + strip.h)
                    .map(|t| t.rect.y + t.rect.h)
                    .fold(0.0f32, f32::max);
                // The library's rows answer as one area, its foot the last row's.
                let last = if n == SCROLL_LIBRARY { s.library.y + s.library.h } else { last };
                assert!(last > 0.0, "{name} at {w}x{h}: no rows drawn");
                assert!(
                    last <= strip.y + 0.5,
                    "{name} at {w}x{h} scale {scale}: the last row ends at {last}, under the strip at {}",
                    strip.y
                );
            }
        }
    }

    #[test]
    fn a_tap_on_the_first_or_last_pixel_of_a_row_picks_that_row_in_every_list() {
        for scale in [2.6f32, 2.36] {
            let (w, h) = (1080.0 / scale, 2316.0 / scale);
            for (name, mut s, n) in other_lists() {
                let mut p =
                    sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
                s.listen.springs.step = Some(1.0 / 30.0);
                for k in 0..60 {
                    s.listen.scroll[n].max = s.listen.scroll[n].max.max(9000.0);
                    s.listen.scroll[n].at =
                        if name == "the Lists tab" { 0.0 } else { 200.0 } + (k % 3) as f32 / 3.0 / scale;
                    p.begin(scale);
                    crate::sugar::paint(&mut p, &mut s, w, h);
                }
                let area = s.listen.areas[n];
                // A row the playing song's strip or the tabs lie over is theirs where they cover it.
                let bars: Vec<Rect> = s
                    .hits
                    .iter()
                    .filter(|t| t.rect.y > h * 0.5 && matches!(t.target, Target::ListenOpen | Target::ListenTab(_)))
                    .map(|t| t.rect)
                    .collect();
                let over = |x: f32, y: f32| s.hits.iter().rev().find(|t| t.rect.hit(x, y)).map(|t| t.target);
                let rows: Vec<_> = s
                    .hits
                    .iter()
                    .filter(|t| t.rect.h >= 30.0 && t.rect.h < 120.0 && t.rect.w > area.w * 0.5)
                    .filter(|t| t.rect.y >= area.y && t.rect.y + t.rect.h <= area.y + area.h)
                    .filter(|t| !matches!(t.target, Target::ListenScroll(_)))
                    .filter(|t| over(t.rect.x + 4.0, t.rect.y + t.rect.h * 0.5) == Some(t.target))
                    .filter(|t| !bars.iter().any(|b| b.y < t.rect.y + t.rect.h && t.rect.y < b.y + b.h))
                    .map(|t| (t.target, t.rect))
                    .collect();
                assert!(rows.len() >= 3, "{name} at {scale}: only {} rows drawn", rows.len());
                let px = 1.0 / scale;
                for (t, r) in rows {
                    // The first and the last device pixel the row covers, read at their middles.
                    let first = (r.y * scale).ceil() / scale + px * 0.5;
                    let last = ((r.y + r.h) * scale).floor() / scale - px * 0.5;
                    for y in [first, last] {
                        assert_eq!(over(r.x + 4.0, y), Some(t), "{name} at {scale}: a tap at {y} in {r:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_page_scrolled_up_under_the_bar_takes_no_press_meant_for_the_bar() {
        let mut s = player();
        s.listen.online.picks.1 = (0..14)
            .map(|n| sugar_net::Hit {
                id: format!("v{n}"),
                title: format!("Song {n}"),
                artist: "Its singer".to_owned(),
                seconds: 180,
                art: String::new(),
                isrc: None,
            })
            .collect();
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        // A phone on its side: the bar over the player, the pages on the right under it.
        let (w, h) = (1158.0, 540.0);
        p.begin(1.0);
        crate::sugar::paint(&mut p, &mut s, w, h);
        let over = |s: &State, x: f32, y: f32| s.hits.iter().rev().find(|t| t.rect.hit(x, y)).map(|t| t.target);
        let middle = |r: Rect| (r.x + r.w * 0.5, r.y + r.h * 0.5);
        let bar: Vec<(Target, Rect)> = s
            .hits
            .iter()
            .filter(|t| t.rect.y + t.rect.h <= 52.0 && t.rect.x > w * 0.5)
            .map(|t| (t.target, t.rect))
            .filter(|&(t, r)| over(&s, middle(r).0, middle(r).1) == Some(t))
            .collect();
        assert!(bar.len() > 2, "the bar has its buttons over the pages: {bar:?}");
        for at in (0..90).map(|n| n as f32 * 8.0) {
            s.listen.scroll[SCROLL_HOME].at = at;
            p.begin(1.0);
            crate::sugar::paint(&mut p, &mut s, w, h);
            for &(t, r) in &bar {
                assert_eq!(over(&s, middle(r).0, middle(r).1), Some(t), "with the page scrolled {at} points");
            }
        }
    }

    #[test]
    fn no_tile_of_a_page_scrolled_up_lies_on_the_bar_over_it() {
        let mut s = player();
        s.listen.online.picks.1 = (0..14)
            .map(|n| sugar_net::Hit {
                id: format!("v{n}"),
                title: format!("Song {n}"),
                artist: "Its singer".to_owned(),
                seconds: 180,
                art: String::new(),
                isrc: None,
            })
            .collect();
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        // A phone upright and on its side, and a laptop: each keeps a bar over the player.
        for (w, h) in [(1080.0 / 2.36, 2316.0 / 2.36), (1158.0, 540.0), (1440.0, 900.0)] {
            let mut under = 0;
            for at in (0..60).map(|n| n as f32 * 8.0) {
                s.listen.scroll[SCROLL_HOME].at = at;
                p.begin(1.0);
                crate::sugar::paint(&mut p, &mut s, w, h);
                let ground = |q: &sugar_ui::Quad| q.rect[0] == 0.0 && q.rect[1] == 0.0 && q.rect[2] == w;
                let bar = p.quads().iter().position(|q| ground(q) && q.rect[3] < 80.0).expect("the bar's ground");
                let deep = p.quads()[bar].rect[3];
                let reach = |g: &&sugar_ui::Pane| g.rect[1] < deep - 1.0 && g.rect[1] + g.rect[3] > 1.0;
                under += p.panes().iter().filter(reach).count();
                let over: Vec<[f32; 4]> = p.panes_over(bar).filter(reach).map(|g| g.rect).collect();
                assert!(over.is_empty(), "{w} wide, scrolled {at} points: glass on the bar at {over:?}");
            }
            assert!(under > 0, "{w} wide: no tile ever went up under the bar, so nothing was proven");
        }
    }

    #[test]
    fn the_words_at_the_upright_players_top_stay_sharp_as_its_pages_scroll() {
        let mut s = player();
        s.listen.online.picks.1 = (0..14)
            .map(|n| sugar_net::Hit {
                id: format!("v{n}"),
                title: format!("Song {n}"),
                artist: "Its singer".to_owned(),
                seconds: 180,
                art: String::new(),
                isrc: None,
            })
            .collect();
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let (w, h) = (1080.0 / 2.36, 2316.0 / 2.36);
        for (tab, scroll, at) in
            [(LISTEN_HOME, SCROLL_HOME), (LISTEN_SEARCH, SCROLL_SEARCH), (LISTEN_LISTS, SCROLL_LISTS)]
                .into_iter()
                .flat_map(|(t, n)| (0..60).map(move |k| (t, n, k as f32 * 7.5)))
        {
            s.listen_tab = tab;
            s.listen.scroll[scroll].at = at;
            p.begin(2.36);
            crate::sugar::paint(&mut p, &mut s, w, h);
            for g in p.glyphs().iter().filter(|g| g.pos[1] < 150.0) {
                let whole = g.pos[0].fract() == 0.0 && g.pos[1].fract() == 0.0;
                assert!(
                    whole && g.turn == [i16::MAX, 0],
                    "scrolled {at}: a top word at {:?} turned {:?}",
                    g.pos,
                    g.turn
                );
            }
        }
    }

    /// Draws the player's pages scrolled part way, upright and lying, as PPM pictures in /tmp/nav-pics.
    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_the_players_pages() {
        let dir = std::path::Path::new("/tmp/nav-pics");
        std::fs::create_dir_all(dir).unwrap();
        let hit = |n: usize| sugar_net::Hit {
            id: format!("v{n}"),
            title: if n == 6 { String::new() } else { format!("A song of the list, number {n}") },
            artist: format!("Its singer {n}"),
            seconds: 150 + n as u32,
            art: String::new(),
            isrc: None,
        };
        let shapes =
            [("upright", 1080.0, 2316.0, 2.6), ("lying", 2316.0, 1080.0, 2.6), ("laptop", 1920.0, 1080.0, 1.0)];
        for (shape, w, h, scale) in shapes {
            for page in ["liked", "lists", "lists-pulled", "search", "home", "history"] {
                let mut s = player();
                let mut p = sugar_ui::Painter::new(
                    sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf"))
                        .with_spare(crate::spare_font),
                );
                let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
                let n = match page {
                    "liked" => {
                        let service = Some(crate::hub::Service::ALL[0]);
                        let album =
                            Some(sugar_net::catalog::Album { title: "YouTube Liked".into(), ..Default::default() });
                        let top = (0..40).map(hit).collect();
                        let pg = online::Page { service, album, top, ..online::Page::default() };
                        s.listen.online.pages.push(pg);
                        SCROLL_ARTIST
                    }
                    "lists" | "lists-pulled" => {
                        s.listen_tab = LISTEN_LISTS;
                        SCROLL_LISTS
                    }
                    "search" => {
                        s.listen_tab = LISTEN_SEARCH;
                        SCROLL_SEARCH
                    }
                    "history" => {
                        s.listen_tab = LISTEN_LISTS;
                        s.listen_list = true;
                        s.shelf = crate::state::Shelf::History;
                        SCROLL_HISTORY
                    }
                    _ => SCROLL_HOME,
                };
                // Home's shelves made up here rather than fetched, put back each frame over whatever an answer
                // from the net would leave; a long title, a Greek and a Georgian one among them.
                let shelves = |s: &mut State| {
                    let named = |n: usize| sugar_net::Hit {
                        title: match n % 4 {
                            1 => "Βάζω τα χέρια στον ουρανό και χορεύω ως το πρωί".into(),
                            2 => "ჩემთან ერთად იცეკვე ამაღამ".into(),
                            3 => "A song whose name goes on far longer than any tile could ever hold".into(),
                            _ => format!("Song {n}"),
                        },
                        ..hit(n)
                    };
                    let album = |n: usize| sugar_net::catalog::Album {
                        title: format!("An album, number {n}"),
                        artist: format!("Its maker {n}"),
                        date: "2024-01-01".into(),
                        ..Default::default()
                    };
                    let chart = || sugar_net::catalog::Chart {
                        songs: (0..12).map(named).collect(),
                        albums: (0..8).map(album).collect(),
                    };
                    let o = &mut s.listen.online;
                    o.chart.0 = chart();
                    o.local = ("Greece".into(), chart(), (20..26).map(named).collect());
                    o.picks.1 = (30..39).map(named).collect();
                };
                // A second of frames, as the screen draws them, for every spring to settle.
                for f in 0..70 {
                    if page == "home" {
                        shelves(&mut s);
                    }
                    s.listen.scroll[n].at = match page {
                        "lists-pulled" => -PULL_TO_REFRESH * 0.5,
                        _ if f < 30 => 0.0,
                        _ => 420.0,
                    };
                    s.tick();
                    p.begin(scale);
                    crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
                }
                let ground = p.ground();
                r.render(&mut p, ground);
                r.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for b in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[b[2], b[1], b[0]]);
                        }
                    }
                    std::fs::write(dir.join(format!("{shape}-{page}.ppm")), out).unwrap();
                });
            }
        }
    }

    #[test]
    fn a_greek_title_in_capitals_turned_small_ends_its_words_in_the_final_sigma() {
        assert_eq!(plain_title("ΕΡΩΤΑΣ ΚΑΙ ΣΙΩΠΗ (Official Video)"), "ερωτας και σιωπη");
        assert_eq!(plain_title("Artist - ΤΟΥΣ ΦΙΛΟΥΣ"), "τους φιλους");
    }

    #[test]
    fn every_page_and_opened_list_can_be_pulled_to_look_again() {
        let mut s = player();
        for (tab, n) in [
            (LISTEN_HOME, SCROLL_HOME),
            (LISTEN_LIBRARY, SCROLL_LIBRARY),
            (LISTEN_SEARCH, SCROLL_SEARCH),
            (LISTEN_LISTS, SCROLL_LISTS),
        ] {
            s.listen_tab = tab;
            assert_eq!(s.shown_list(), n, "tab {tab}");
            // Search asks the net again, which a test must not.
            if tab == LISTEN_SEARCH {
                continue;
            }
            s.refreshed = None;
            s.listen_refresh(n);
            assert!(s.refreshed.is_some(), "tab {tab} looks again");
        }
        let service = Some(crate::hub::Service::ALL[0]);
        let top = vec![sugar_net::Hit::default()];
        s.listen.online.pages.push(online::Page { service, top, ..online::Page::default() });
        assert_eq!(s.shown_list(), SCROLL_ARTIST);
        s.listen.online.page_again(|_| None);
        let page = s.listen.online.page().expect("the opened list stays shown while it is asked for again");
        assert!(page.loading && page.top.len() == 1);
    }

    #[test]
    fn play_and_shuffle_stand_centred_on_an_opened_list() {
        for (name, w, h, scale) in
            [("upright", 1080.0, 2316.0, 2.6), ("lying", 2316.0, 1080.0, 2.6), ("laptop", 1920.0, 1080.0, 1.0)]
        {
            let mut s = player();
            let service = Some(crate::hub::Service::ALL[0]);
            let top = (0..40).map(|i| sugar_net::Hit {
                id: format!("{i}"),
                title: format!("song {i}"),
                ..Default::default()
            });
            s.listen.online.pages.push(online::Page { service, top: top.collect(), ..online::Page::default() });
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            for f in 0..3 {
                // Lying, the pills stand below the fold until the page is scrolled a little.
                s.listen.scroll[SCROLL_ARTIST].at =
                    if f > 0 { s.listen.scroll[SCROLL_ARTIST].max.min(150.0) } else { 0.0 };
                s.tick();
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            let at = |t: Target| s.hits.iter().find(|h| h.target == t).map(|h| h.rect).expect(name);
            let (play, shuffle) = (at(Target::ListenOnline(browse::PAGE, 0)), at(Target::ListenListShuffle));
            let face = at(Target::ListenScroll(SCROLL_ARTIST as u8));
            let (pair, page) = ((play.x + shuffle.x + shuffle.w) * 0.5, face.x + face.w * 0.5);
            assert!((pair - page).abs() < 0.5, "{name}: the pills' middle {pair} is off the page's middle {page}");
        }
    }

    #[test]
    fn a_list_opened_in_a_tab_goes_to_its_top_first_and_then_back() {
        let mut s = player();
        s.listen_tab = LISTEN_LISTS;
        s.listen_list = true;
        s.shelf = crate::state::Shelf::Recordings;
        assert_eq!(s.shown_list(), SCROLL_LIBRARY);
        s.listen.scroll[SCROLL_LIBRARY].max = 9000.0;
        s.scroll = 900.0;
        let t = Instant::now();
        s.tab_again(t);
        run(&mut s, SCROLL_LIBRARY, 0.4);
        assert!(s.listen_list, "its own top first");
        s.scroll = 0.0;
        s.tab_again(t + Duration::from_secs(1));
        assert!(!s.listen_list, "at its top, back to the Lists page");
        // An account's list opened over a page: the same.
        let mut s = player();
        s.listen_tab = LISTEN_HOME;
        s.listen.online.pages.push(online::Page::default());
        assert_eq!(s.shown_list(), SCROLL_ARTIST);
        down(&mut s, SCROLL_ARTIST);
        s.tab_again(t);
        run(&mut s, SCROLL_ARTIST, 0.4);
        assert!(s.listen.online.page().is_some(), "its own top first");
        s.tab_again(t + Duration::from_secs(1));
        assert!(s.listen.online.page().is_none(), "at its top, back to Home");
    }

    #[test]
    fn a_held_song_lands_on_the_row_under_the_finger() {
        let p = super::Player { queued_top: 100.0, ..Default::default() };
        let mid = |n: f32| 100.0 + (n + 0.5) * super::QUEUE_ROW;
        assert_eq!([mid(0.0), mid(1.0), mid(2.0)].map(|y| p.held_slot(y, 3)), [0, 1, 2]);
        // Above the first or past the last, it goes first or last.
        assert_eq!((p.held_slot(0.0, 3), p.held_slot(5000.0, 3)), (0, 2));
    }

    #[test]
    fn one_song_uploaded_twice_is_told_apart_from_another() {
        assert_eq!(plain_title("ZiZZi - ADYNAMIA (Official Music Video) (prod. by BeTaf Beats)"), "adynamia");
        assert_eq!(plain_title("ADYNAMIA"), "adynamia");
        assert_eq!(plain_title("Pio Psila | Official Audio"), "pio psila");
        assert!(not_a_song("Greek Hits 2024 Nonstop Mix"));
        assert!(!not_a_song("GEN Z"));
    }

    #[test]
    fn a_stride_reaches_every_song() {
        for len in [1usize, 2, 3, 10, 12, 97, 360] {
            let step = Player::stride(len);
            let mut seen = vec![false; len];
            for n in 0..len {
                seen[n * step % len] = true;
            }
            assert!(seen.iter().all(|&b| b), "{len} by {step}");
        }
    }

    /// Frame intervals of 60, 120, 144 and 240 Hz screens, and an uneven one, in milliseconds.
    const RATES: [&[f32]; 5] = [&[16.7], &[8.3], &[6.9], &[4.2], &[4.2, 16.7, 8.3, 11.0, 6.9]];

    /// The player on its side given the screen, or upright with its page open.
    fn lying(side: bool) -> State {
        let mut s = player();
        s.listen.bounds = if side { Rect::new(0.0, 0.0, 900.0, 400.0) } else { Rect::new(0.0, 0.0, 400.0, 900.0) };
        s.listen_full = side;
        s.listen.open = !side;
        s
    }

    /// A finger down on `t`, pulled `dy` down in `moves` even moves, the time between them taken in turn from
    /// `ms`, and let go.
    fn pull(s: &mut State, t: Target, dy: f32, moves: usize, ms: &[f32]) {
        s.hits.clear();
        crate::sugar::hit(s, Rect::new(0.0, 0.0, 2000.0, 2000.0), t);
        s.pointer_down(1, 300.0, 100.0);
        for k in 1..=moves {
            crate::clock::pass(Duration::from_secs_f32(ms[k % ms.len()] / 1000.0));
            s.pointer_move(1, 300.0, 100.0 + dy * k as f32 / moves as f32);
        }
        s.pointer_up(1, 100.0 + dy);
    }

    #[test]
    fn back_gives_back_the_screen_on_its_side_as_it_closes_the_page_upright() {
        for side in [true, false] {
            let mut s = lying(side);
            assert!(s.dismiss(), "side {side}");
            assert!(!s.listen_full && !s.listen.open, "side {side}");
            assert!(!s.dismiss(), "nothing more is open, side {side}");
        }
    }

    #[test]
    fn a_long_slow_pull_down_leaves_full_screen_at_any_rate() {
        for ms in RATES {
            // 200 points at 250 a second: well past the mark, too slow to be a fling.
            let moves = (800.0 / ms[0]) as usize;
            let per = 800.0 / moves as f32;
            let mut s = lying(true);
            pull(&mut s, Target::ListenSheet, 200.0, moves, &[per]);
            assert!(!s.listen_full, "the lyrics on its side, {ms:?}");
            let mut s = lying(false);
            pull(&mut s, Target::ListenSheet, 200.0, moves, &[per]);
            assert!(!s.listen.open, "the page upright, {ms:?}");
            let mut s = lying(false);
            (s.listen_film, s.listen.film_whole) = (true, true);
            pull(&mut s, Target::ListenFilmWake, 200.0, moves, &[per]);
            assert!(!s.listen_film && s.listen.open, "the video leaves full screen and only it, {ms:?}");
        }
    }

    #[test]
    fn a_short_pull_snaps_back_and_a_quick_one_leaves_at_any_rate() {
        for ms in RATES {
            let mut s = lying(true);
            pull(&mut s, Target::ListenSheet, 60.0, 40, &[20.0]);
            assert!(s.listen_full, "60 points over most of a second stays, {ms:?}");
            let mut s = lying(false);
            (s.listen_film, s.listen.film_whole) = (true, true);
            pull(&mut s, Target::ListenFilmWake, 60.0, 40, &[20.0]);
            assert!(s.listen_film, "the video stays, {ms:?}");
            // The same 60 points in a twentieth of a second is a fling down.
            let moves = (1..).find(|&n| (1..=n).map(|k| ms[k % ms.len()]).sum::<f32>() >= 50.0).unwrap();
            pull(&mut s, Target::ListenFilmWake, 60.0, moves, ms);
            assert!(!s.listen_film, "flung, {ms:?}");
            let mut s = lying(true);
            pull(&mut s, Target::ListenSheet, 60.0, moves, ms);
            assert!(!s.listen_full, "flung, {ms:?}");
        }
        // Pulled far, then flung back up before letting go: it stays.
        let mut s = lying(true);
        s.hits.clear();
        crate::sugar::hit(&mut s, Rect::new(0.0, 0.0, 2000.0, 2000.0), Target::ListenSheet);
        s.pointer_down(1, 300.0, 100.0);
        for k in 1..=30 {
            crate::clock::pass(Duration::from_millis(20));
            s.pointer_move(1, 300.0, 100.0 + k as f32 * 8.0);
        }
        for k in 1..=4 {
            crate::clock::pass(Duration::from_millis(8));
            s.pointer_move(1, 300.0, 340.0 - k as f32 * 15.0);
        }
        s.pointer_up(1, 280.0);
        assert!(s.listen_full, "flung back up");
    }

    #[test]
    fn full_screen_let_go_moves_by_the_clock_not_the_frames() {
        // Let go a third of the way out going down, it is where it would be in steps of a millisecond at every
        // frame of any screen, and at rest out of full screen within half a second.
        let fine: &[f32] = &[1.0];
        let mut curve: Vec<f32> = Vec::new();
        for ms in std::iter::once(fine).chain(RATES) {
            let mut s = lying(true);
            pull(&mut s, Target::ListenSheet, 133.0, 20, &[20.0]);
            assert!(!s.listen_full);
            let (mut t, mut i) = (0.0f32, 0);
            while t < 0.5 {
                let dt = ms[i % ms.len()] / 1000.0;
                s.listen.springs.step = Some(dt);
                s.listen.springs.begin();
                let k = s.listen.springs.unit(key(K_SHEET, 7), 0.0, SETTLE);
                t += dt;
                i += 1;
                if ms == fine {
                    curve.push(k);
                } else {
                    let want = curve[((t * 1000.0).round() as usize).clamp(1, curve.len()) - 1];
                    assert!((k - want).abs() < 0.02, "{ms:?} at {t}: {k} against {want}");
                }
            }
            assert!(!s.listen.springs.moving() && curve[0] < 2.0 / 3.0, "at rest, {ms:?}");
        }
    }
}
