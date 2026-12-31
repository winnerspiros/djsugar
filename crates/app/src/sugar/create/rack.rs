//! The RACK section: a row a channel, its steps drawn, painted and looped, the graph editor under them, and the
//! sheet at the side with the pattern's list, the step tools, how the channel plays and the channel itself.

use std::fmt::Write as _;

use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::rack_arp::{self as arp, Fg};
use super::rack_card::{Card, cut_to, whole, wipe};
use super::rack_dice::{DICE, Dice, Thrown};
use super::rack_graph::Graph;
use super::rack_pick::{Picks, groups};
use super::rack_shape::{Bench, Grip, Sh};
use super::rack_steps::{self as steps, Lane, PLAIN, Row, Work};
use super::rack_tracker::Tracker;
use super::{
    BODY, BROWSE, Cr, Create, LABEL, Named, PIANO, RACK, RACK_WIDE, ROW, SMALL, SOUND, SUGAR, TEXT, TOUCH, chip, fade,
    hit, kit, say,
};
use crate::create::tools::{FILLS, Fill, fill};
use crate::create::{
    CHANNEL_PAN, CHANNEL_PITCH, CHANNEL_VOLUME, COLOURS, Channel, Layering, MOST_STEPS, PPQ, Pattern, STEP, ideas, look,
};
use crate::state::{Key, Mods, State, Target};

/// What a press in the rack touched, past the rows' own [`Cr::Channel`], [`Cr::Mute`] and [`Cr::Step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rk {
    /// The sheet opened on a page, or shut when it is on that one already; its ground, dragged along to scroll.
    Sheet(Page),
    Ground,
    /// The graph editor shown or not, its lane, its bars, and what is done to the whole lane.
    Graph,
    Lane(u8),
    Bars,
    Sweep(u8),
    /// The rest of its tools, and its line kept or put on another lane or channel.
    MoreTools,
    CopyLine,
    PasteLine,
    /// The tracker in place of the rows, its cells, and its buttons: a note put in or taken out, the value under
    /// the cursor nudged, the octave typed in, the lines moved on after a note.
    Tracker,
    Cells,
    Put,
    Wipe,
    Nudge(i8),
    Octave,
    Skip,
    /// The next page of steps, when they do not all fit.
    Flip,
    /// What the rack shows, by its place in the list of that page.
    Show(u8),
    /// Names tapped are chosen beside each other, or no longer; every channel shown chosen.
    Many,
    Everyone,
    /// The notes a channel shows in place of steps: they open in the piano roll.
    Notes(usize),
    /// The song's swing, dragged.
    Swing,
    /// In the list of patterns: one picked, moved, split by channel, coloured, removed; the first empty one.
    Pick(usize),
    PatternMove(i8),
    PatternSplit,
    PatternColour(u8),
    PatternRemove,
    PatternEmpty,
    /// Every channel of it but the drums moved by semitones.
    PatternPitch(i8),
    /// The pattern made this many steps longer; its length, dragged; so many bars; twice as long with what is in it
    /// again, half, or as long as what is in it.
    Longer(i16),
    Length,
    LongAs(u8),
    Twice,
    Half,
    Fit,
    /// The song's swing, in percent.
    SwingAs(u8),
    /// The card of one step: its ground, a knob of its, the step on beside, all plain, the step off, and shut.
    Card,
    CardKnob(u8),
    CardGo(i8),
    CardPlain,
    CardOff,
    CardShut,
    /// The step tools: turned round, spread evenly by more hits or turned, thrown, turned inside out, pitched.
    Turn(i8),
    Hits(i8),
    HitsTurn(i8),
    Random,
    /// What the throw goes by: a knob of the dice, more on the beat, the steps there kept.
    Die(u8),
    DiceBeats,
    DiceKeep,
    Invert,
    Pitch(i8),
    Cut,
    Copy,
    Paste,
    /// The steps the channel loops over, more or fewer; its repeats written out.
    Loop(i8),
    Burn,
    /// Steps made notes, or notes steps.
    ToNotes,
    ToSteps,
    /// How the channel plays: a knob of [`KNOBS`] or, from [`Rk::ARP`] on, of the arpeggio's page, one note at a
    /// time, every note gliding, a layer.
    Knob(u8),
    Mono,
    Glide,
    Keys,
    Layer(usize),
    /// Its chord and arpeggio.
    Figure(Fg),
    /// How the layers share its notes, its own sound beside them, a channel over it for others to join.
    Layering(u8),
    Own,
    NewLayer,
    /// What is put around its instrument.
    Shape(Sh),
    /// The channel itself, and all chosen with it.
    Mute,
    Solo,
    Colour(u8),
    /// A colour, or a strip, of its own for each; the strips from the first one's on, one each; the strip named and
    /// coloured after its channel.
    EachColour,
    EachStrip,
    InARow,
    NameStrip,
    Clone,
    Move(i8),
    Strip(usize),
    NewStrip,
    /// Of the groups there are, or none (0); a group's channels muted, soloed, or in no group any more.
    Group(u8),
    GroupMute(u8),
    GroupSolo(u8),
    GroupGone(u8),
    Replace,
    /// Sorted by name, colour, strip or group.
    Sort(u8),
    /// Channels no pattern plays, removed.
    Unused,
}

impl Rk {
    /// The first of the arpeggio page's knobs.
    pub const ARP: u8 = 100;
}

/// The sheet's pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Pattern,
    Steps,
    Play,
    Arp,
    Shape,
    Channel,
    /// What the rack shows, over the tabs of the others.
    Show,
}

const PAGES: [(&str, Page); 6] = [
    ("Pattern", Page::Pattern),
    ("Steps", Page::Steps),
    ("Play", Page::Play),
    ("Arp", Page::Arp),
    ("Shape", Page::Shape),
    ("Channel", Page::Channel),
];

/// The sheet's width; with this much beside it, a beat of steps, the rows make room instead of lying under it.
const SHEET: f32 = 380.0;
const BESIDE: f32 = 310.0;
/// The semitones a tap moves pitches by.
const PITCHES: [(&str, i8); 4] = [("-Oct", -12), ("-1", -1), ("+1", 1), ("+Oct", 12)];
/// The ruler over the steps.
const RULE: f32 = 18.0;
/// The widest and narrowest a step is drawn.
const CELL: (f32, f32) = (TOUCH, 84.0);
/// The step lengths an arpeggio and an echo take, in ticks.
pub(super) const RATES: [(&str, u32); 14] = [
    ("1/64", PPQ / 16),
    ("1/32T", PPQ / 12),
    ("1/32", PPQ / 8),
    ("1/16T", PPQ / 6),
    ("1/16", PPQ / 4),
    ("1/8T", PPQ / 3),
    ("1/16D", PPQ * 3 / 8),
    ("1/8", PPQ / 2),
    ("1/4T", PPQ * 2 / 3),
    ("1/8D", PPQ * 3 / 4),
    ("1/4", PPQ),
    ("1/4D", PPQ * 3 / 2),
    ("1/2", PPQ * 2),
    ("1/1", PPQ * 4),
];

/// A knob of how a channel plays: its name, its value 0 to 1, how that is set, and it in words.
pub(super) struct Knob {
    pub name: &'static str,
    /// Where it is lit from: its lowest, or the middle when it turns both ways.
    pub from: f32,
    pub get: fn(&Channel) -> f32,
    pub set: fn(&mut Channel, f32),
    pub text: fn(&Channel) -> String,
}

/// Knob `n` of how a channel plays, on either page.
fn knob(n: u8) -> &'static Knob {
    match n.checked_sub(Rk::ARP) {
        Some(k) => &arp::KNOBS[usize::from(k)],
        None => &KNOBS[usize::from(n)],
    }
}

pub(super) fn rate(ticks: u32) -> usize {
    RATES.iter().position(|r| r.1 >= ticks).unwrap_or(RATES.len() - 1)
}

pub(super) fn of(u: f32, most: f32) -> f32 {
    (u * most).round()
}

/// A knob of how much a key moves its note's velocity, pan or modulation.
macro_rules! tracking {
    ($name:literal, $n:literal) => {
        Knob {
            name: $name,
            from: 0.5,
            get: |c| (c.play.track[$n] + 1.0) * 0.5,
            set: |c, u| c.play.track[$n] = (u * 200.0 - 100.0).round() * 0.01,
            text: |c| format!("{:+.0}%", c.play.track[$n] * 100.0),
        }
    };
}

/// The knobs' groups on the page: each one's name and how many of [`KNOBS`] are in it.
const GROUPS: [(&str, usize); 5] =
    [("Level", 4), ("Time and voices", 5), ("Echo", 4), ("Keys", 3), ("What a key moves", 4)];

/// How a channel plays, a knob each, in the order the PLAY page shows them.
const KNOBS: [Knob; 20] = [
    Knob {
        name: "Volume",
        from: 0.0,
        get: |c| c.volume,
        set: |c, u| c.volume = u,
        text: |c| format!("{:.0}%", c.volume * 100.0),
    },
    Knob {
        name: "Pan",
        from: 0.5,
        get: |c| (c.pan + 1.0) * 0.5,
        set: |c, u| c.pan = u * 2.0 - 1.0,
        text: |c| match (c.pan * 100.0).round() {
            0.0 => "Centre".into(),
            v if v < 0.0 => format!("L{}", -v),
            v => format!("R{v}"),
        },
    },
    Knob {
        name: "Pitch",
        from: 0.5,
        get: |c| (c.pitch + 24.0) / 48.0,
        set: |c, u| c.pitch = of(u, 48.0) - 24.0,
        text: |c| format!("{:+.0}", c.pitch),
    },
    Knob {
        name: "Fine",
        from: 0.5,
        get: |c| ((c.pitch - c.pitch.round()) * 100.0 + 49.0) / 98.0,
        set: |c, u| c.pitch = (c.pitch.round() + (of(u, 98.0) - 49.0) / 100.0).clamp(-24.0, 24.0),
        text: |c| format!("{:+.0} cents", (c.pitch - c.pitch.round()) * 100.0),
    },
    Knob {
        name: "Swing",
        from: 0.0,
        get: |c| c.play.swing,
        set: |c, u| c.play.swing = u,
        text: |c| format!("{:.0}%", c.play.swing * 100.0),
    },
    Knob {
        name: "Shift",
        from: 0.5,
        get: |c| (c.play.shift as f32 / STEP as f32 + 1.0) * 0.5,
        set: |c, u| c.play.shift = ((u * 2.0 - 1.0) * STEP as f32).round() as i32,
        text: |c| format!("{:+.0}%", c.play.shift as f32 / STEP as f32 * 100.0),
    },
    Knob {
        name: "Gate",
        from: 0.0,
        get: |c| f32::from(c.play.gate) / 200.0,
        set: |c, u| c.play.gate = of(u, 200.0) as u8,
        text: |c| if c.play.gate == 0 { "Off".into() } else { format!("{}%", c.play.gate) },
    },
    Knob {
        name: "Cut group",
        from: 0.0,
        get: |c| f32::from(c.play.cut) / 16.0,
        set: |c, u| c.play.cut = of(u, 16.0) as u8,
        text: |c| if c.play.cut == 0 { "None".into() } else { format!("{}", c.play.cut) },
    },
    Knob {
        name: "Voices",
        from: 0.0,
        get: |c| f32::from(c.play.voices) / 16.0,
        set: |c, u| c.play.voices = of(u, 16.0) as u8,
        text: |c| if c.play.voices == 0 { "All".into() } else { format!("{}", c.play.voices) },
    },
    Knob {
        name: "Repeats",
        from: 0.0,
        get: |c| f32::from(c.play.echoes) / 8.0,
        set: |c, u| c.play.echoes = of(u, 8.0) as u8,
        text: |c| if c.play.echoes == 0 { "Off".into() } else { format!("{}", c.play.echoes) },
    },
    Knob {
        name: "Every",
        from: 0.0,
        get: |c| rate(c.play.echo_step) as f32 / (RATES.len() - 1) as f32,
        set: |c, u| c.play.echo_step = RATES[of(u, (RATES.len() - 1) as f32) as usize].1,
        text: |c| RATES[rate(c.play.echo_step)].0.into(),
    },
    Knob {
        name: "Fall",
        from: 0.0,
        get: |c| c.play.echo_fall,
        set: |c, u| c.play.echo_fall = u,
        text: |c| format!("{:.0}%", c.play.echo_fall * 100.0),
    },
    Knob {
        name: "Climb",
        from: 0.5,
        get: |c| (f32::from(c.play.echo_pitch) + 12.0) / 24.0,
        set: |c, u| c.play.echo_pitch = (of(u, 24.0) - 12.0) as i8,
        text: |c| format!("{:+}", c.play.echo_pitch),
    },
    Knob {
        name: "Root key",
        from: 0.0,
        get: |c| f32::from(c.play.root) / 127.0,
        set: |c, u| c.play.root = of(u, 127.0) as u8,
        text: |c| look::name(c.play.root),
    },
    Knob {
        name: "Lowest",
        from: 0.0,
        get: |c| f32::from(c.play.keys.0) / 127.0,
        set: |c, u| c.play.keys.0 = (of(u, 127.0) as u8).min(c.play.keys.1),
        text: |c| look::name(c.play.keys.0),
    },
    Knob {
        name: "Highest",
        from: 0.0,
        get: |c| f32::from(c.play.keys.1) / 127.0,
        set: |c, u| c.play.keys.1 = (of(u, 127.0) as u8).max(c.play.keys.0),
        text: |c| look::name(c.play.keys.1),
    },
    Knob {
        name: "Middle",
        from: 0.0,
        get: |c| f32::from(c.play.track_mid) / 127.0,
        set: |c, u| c.play.track_mid = of(u, 127.0) as u8,
        text: |c| look::name(c.play.track_mid),
    },
    tracking!("Velocity", 0),
    tracking!("Pan", 1),
    tracking!("Mod", 2),
];

/// Where the root, the lowest and the highest key stand among [`KNOBS`].
const KEY_KNOBS: usize = 13;

/// Which of the document's knobs the first of [`KNOBS`] are.
const DOCUMENT: [u8; 3] = [CHANNEL_VOLUME, CHANNEL_PAN, CHANNEL_PITCH];

/// A press on channel `c`'s knob `knob` of the document.
fn knob_of(c: usize, knob: u8) -> Cr {
    Cr::Turn(ParamId::new(c as u16, Slot::Source, knob))
}

/// What a finger down in the rack is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    /// On step `k` of a channel, put on by this touch if `fresh`, at the velocity it had.
    Step { c: usize, k: usize, fresh: bool, vel: u8 },
    /// Setting its velocity up and down.
    Vel { c: usize, k: usize, vel: u8 },
    /// Painting steps on, or wiping them, last at step `at`.
    Paint { c: usize, on: bool, at: usize },
    /// Drawing in the graph editor, last at this step and value.
    Draw(f32, f32),
    /// A knob, from the value it had.
    Turn(f32),
    /// The arpeggio's pattern.
    Figure(arp::Grip),
    /// The sheet, from where it was scrolled.
    Scroll(f32),
    /// A picture of the channel's shape.
    Shape(Grip),
    /// One of [`KEY_KNOBS`]' three on the keyboard: the root, the lowest or the highest key.
    Keys(usize),
}

/// The rack's own state.
#[derive(Debug)]
pub struct Panel {
    sheet: Option<Page>,
    /// The page TOOLS opens: the last one open that was not the patterns'.
    tools: Page,
    scroll: f32,
    /// How much taller the sheet's page is than its room, as last drawn, and where it stands.
    over: f32,
    at: Rect,
    pub(super) graph: bool,
    pub(super) lane: Lane,
    /// The channels chosen, and those shown.
    pub(super) picks: Picks,
    pub(super) shown: Vec<usize>,
    pub(super) card: Card,
    flip: usize,
    /// Hits spread evenly, and the steps they are turned by.
    even: (u8, u8),
    pub(super) seed: u32,
    copied: Option<Row>,
    pub(super) dice: Dice,
    pub(super) thrown: Option<Thrown>,
    pub(super) plot: Graph,
    /// The next sound picked in the browser goes to the open channel.
    pub(super) replacing: bool,
    hold: Option<Hold>,
    /// The steps as last drawn: where step 0 stands and how wide each is, and those on the screen.
    pub(super) x0: f32,
    /// How tall a row was last drawn.
    row: f32,
    pub(super) cell: f32,
    pub(super) seen: (usize, usize),
    pub(super) bars: Rect,
    keys: Rect,
    line: String,
    pub(super) tracker: Tracker,
    pub(super) arp: arp::Bench,
    pub(super) shape: Bench,
}

impl Default for Panel {
    fn default() -> Self {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        Panel {
            sheet: None,
            tools: Page::Steps,
            scroll: 0.0,
            over: 0.0,
            at: none,
            graph: false,
            lane: Lane::Velocity,
            picks: Picks::default(),
            shown: Vec::new(),
            card: Card::default(),
            flip: 0,
            even: (4, 0),
            seed: 0,
            copied: None,
            dice: Dice::default(),
            thrown: None,
            plot: Graph::default(),
            replacing: false,
            hold: None,
            x0: 0.0,
            row: ROW,
            cell: TOUCH,
            seen: (0, 0),
            bars: none,
            keys: none,
            line: String::new(),
            tracker: Tracker::default(),
            arp: arp::Bench::default(),
            shape: Bench::default(),
        }
    }
}

impl Panel {
    /// The step the graph editor is being drawn at.
    pub(super) fn drawn_at(&self) -> Option<f32> {
        match self.hold {
            Some(Hold::Draw(at, _)) => Some(at),
            _ => None,
        }
    }

    /// What of the shape's picture is held.
    pub(super) fn shape_grip(&self) -> Option<Grip> {
        match self.hold {
            Some(Hold::Shape(g)) => Some(g),
            _ => None,
        }
    }
}

#[cfg(test)]
impl Panel {
    /// The sheet scrolled down to `y`.
    pub(super) fn show_from(&mut self, y: f32) {
        self.scroll = y;
    }

    pub(super) fn for_shots(&mut self, name: &str, sheet: Option<Page>) {
        self.sheet = sheet;
        self.graph = name == "rack-graph";
        self.lane = if self.graph { Lane::Pan } else { Lane::Velocity };
        self.tracker.on = name == "rack-tracker";
        self.shape.show(u8::from(name == "rack-filter"));
    }
}

/// The colour a palette place gives, or `own` for the first.
fn palette(place: u8, own: u32) -> u32 {
    match COLOURS[usize::from(place).min(COLOURS.len() - 1)] {
        0 => own,
        c => rgb(c),
    }
}

impl Create {
    /// Channel `c`'s colour: its own, else its place's in the palette.
    pub(super) fn tint(&self, c: usize) -> u32 {
        palette(self.project.channels.get(c).map_or(0, |ch| ch.colour), look::hue(c))
    }

    fn pat(&mut self) -> &mut Pattern {
        &mut self.project.patterns[self.pattern]
    }

    /// Whether the browser stands beside the section open, for a sound to be dragged from.
    fn docked(&self) -> bool {
        self.section != BROWSE && self.bars.areas[3].w > 0.0
    }

    /// Opens the rack with its sheet on `page`.
    pub(super) fn rack_open(&mut self, page: Page) {
        self.section = RACK;
        (self.rack.sheet, self.rack.scroll) = (Some(page), 0.0);
    }

    /// Opens the sheet on `page`, or shuts it when it is there already.
    fn sheet(&mut self, page: Page) {
        self.rack.sheet = (self.rack.sheet != Some(page)).then_some(page);
        if !matches!(page, Page::Pattern | Page::Show) {
            self.rack.tools = page;
        }
        self.rack.scroll = 0.0;
    }

    pub(super) fn rack_press(&mut self, s: &mut State, t: Rk) {
        let c = self.channel;
        match t {
            Rk::Sheet(page) => self.sheet(page),
            Rk::Ground => self.rack.hold = Some(Hold::Scroll(self.rack.scroll)),
            // The graph stands under the rows, so it brings them back.
            Rk::Graph => self.rack.graph = std::mem::take(&mut self.rack.tracker.on) || !self.rack.graph,
            Rk::Tracker => self.rack.tracker.on ^= true,
            Rk::Cells => self.tracker_press(),
            Rk::Put | Rk::Wipe | Rk::Nudge(_) | Rk::Octave | Rk::Skip => self.tracker_edit(s, t),
            Rk::Lane(n) => self.rack.lane = Lane::ALL[usize::from(n) % Lane::ALL.len()].1,
            Rk::MoreTools => self.graph_turn(),
            Rk::CopyLine => self.graph_line(s, false),
            Rk::Flip => self.rack.flip += 1,
            // Opened when the finger lifts, so the rows can be dragged along.
            Rk::Notes(_) => self.grab = Some(super::Grab::Level(self.scroll[0])),
            Rk::Pick(i) => {
                (self.pattern, self.rack.flip) = (i, 0);
                self.rack.hold = Some(Hold::Scroll(self.rack.scroll));
            }
            Rk::PatternEmpty => {
                self.pattern = match self.project.patterns.iter().position(steps::empty) {
                    Some(i) => i,
                    None => {
                        self.edit();
                        self.project.add_pattern()
                    }
                };
                self.rack.flip = 0;
            }
            Rk::Copy => {
                self.rack.copied = Some(Row::of(&self.project.patterns[self.pattern], c));
                say(s, format!("Copied the steps of {}", self.project.channels[c].name));
            }
            Rk::Replace => {
                self.rack.replacing ^= true;
                if self.rack.replacing {
                    say(s, format!("Pick a sound for {}", self.project.channels[c].name));
                    if !self.docked() {
                        self.section = BROWSE;
                        self.find_stems(s);
                    }
                }
            }
            Rk::Bars => {
                self.edit();
                let at = self.graph_at(self.tap);
                self.rack.hold = Some(Hold::Draw(at.0, at.1));
                self.graph_draw(at, at);
            }
            Rk::Keys => {
                self.edit();
                let play = &self.project.channels[c].play;
                let far = |k: u8| (look::key_x(self.rack.keys, k) - self.tap.0).abs();
                let from = [play.root, play.keys.0, play.keys.1].map(far);
                let near = (0..3).min_by(|&a, &b| from[a].total_cmp(&from[b])).unwrap_or(0);
                self.rack.hold = Some(Hold::Keys(near));
            }
            Rk::Shape(t) => self.rack.hold = self.shaper_press(s, t).map(Hold::Shape),
            Rk::Swing => {
                self.edit();
                self.rack.hold = Some(Hold::Turn(self.project.swing));
            }
            Rk::Figure(t) => self.rack.hold = self.figure_press(s, t).map(Hold::Figure),
            Rk::Die(n) => {
                self.edit();
                self.rack.hold = Some(Hold::Turn((DICE[usize::from(n)].get)(&self.rack.dice)));
            }
            Rk::Knob(n) => {
                self.edit();
                self.rack.hold = Some(Hold::Turn((knob(n).get)(&self.project.channels[c])));
            }
            _ if self.pick_press(t) => {
                // The list's rows are as wide as the sheet: dragged, they scroll it.
                if matches!(t, Rk::Show(_)) {
                    self.rack.hold = Some(Hold::Scroll(self.rack.scroll));
                }
            }
            _ if self.card_press(s, t) => {}
            Rk::Longer(by) if by > 0 && whole(&self.project.patterns[self.pattern]) >= MOST_STEPS => {
                say(s, format!("A pattern has {MOST_STEPS} steps at most"));
            }
            Rk::Paste if self.rack.copied.is_none() => say(s, "Copy a channel's steps first".into()),
            Rk::PasteLine if !self.rack.plot.kept() => say(s, "Copy a line first".into()),
            _ => {
                self.edit();
                if !self.pick_edit(s, t) {
                    self.rack_edit(s, t);
                }
                self.clamp();
            }
        }
    }

    /// The presses that change the project, already kept for undo.
    fn rack_edit(&mut self, s: &mut State, t: Rk) {
        let (c, i) = (self.channel, self.pattern);
        match t {
            Rk::Sweep(n) => self.graph_sweep(n),
            Rk::PasteLine => self.graph_line(s, true),
            Rk::PatternMove(by) => {
                let to = i.saturating_add_signed(isize::from(by)).min(self.project.patterns.len() - 1);
                self.project.move_pattern(i, to);
                self.list.perf.renumber(|k| Some(crate::create::rack::carried(k, i, to)));
                self.pattern = to;
                self.rack.picks.list_again();
            }
            Rk::PatternSplit => match self.project.split_pattern(i) {
                0 => say(s, "Only one channel plays in this pattern".into()),
                n => {
                    self.list.perf.renumber(|k| Some(if k > i { k + n } else { k }));
                    say(s, format!("{n} patterns more, one a channel"));
                }
            },
            Rk::PatternColour(n) => self.pat().colour = n,
            Rk::PatternRemove if self.project.patterns.len() > 1 => {
                self.project.remove_pattern(i);
                self.list.perf.renumber(|k| (k != i).then(|| k - usize::from(k > i)));
                self.list.perf.relight(&mut self.project);
                self.rack.picks.list_again();
            }
            Rk::PatternRemove => {}
            Rk::Longer(by) => {
                let pat = self.pat();
                cut_to(pat, whole(pat).saturating_add_signed(i32::from(by)).clamp(1, MOST_STEPS));
            }
            Rk::Turn(by) => self.work(Work::Turn(by)),
            Rk::Hits(by) => {
                let n = steps::span(&self.project.patterns[i], c).min(255) as u8;
                self.rack.even.0 = self.rack.even.0.saturating_add_signed(by).min(n);
                self.spread();
            }
            Rk::HitsTurn(by) => {
                let n = steps::span(&self.project.patterns[i], c) as i32;
                self.rack.even.1 = (i32::from(self.rack.even.1) + i32::from(by)).rem_euclid(n.min(255)) as u8;
                self.spread();
            }
            Rk::Random => self.roll(true),
            Rk::DiceBeats => {
                self.rack.dice.beats ^= true;
                self.roll(false);
            }
            Rk::DiceKeep => {
                self.rack.dice.keep ^= true;
                self.roll(false);
            }
            Rk::Invert => self.work(Work::Invert),
            Rk::Pitch(by) => self.work(Work::Pitch { by, keys: self.project.channels[c].pitched() }),
            // The whole pattern in another key: drums stay as they are.
            Rk::PatternPitch(by) => {
                for (c, _) in self.project.channels.iter().enumerate().filter(|(_, ch)| ch.pitched()) {
                    steps::work(&mut self.project.patterns[i], c, Work::Pitch { by, keys: true });
                }
            }
            Rk::Cut => {
                let pat = &mut self.project.patterns[i];
                let row = Row::of(pat, c);
                Row { span: row.span, ..Row::default() }.put(pat, c);
                self.rack.copied = Some(row);
            }
            Rk::Paste => {
                if let Some(row) = &self.rack.copied {
                    row.put(&mut self.project.patterns[i], c);
                }
            }
            Rk::Loop(by) => {
                let pat = &mut self.project.patterns[i];
                let n = (steps::span(pat, c) as i32 + i32::from(by)).clamp(1, pat.len as i32);
                steps::set_span(pat, c, n as u32);
            }
            Rk::Burn => steps::burn(&mut self.project.patterns[i], c),
            Rk::ToNotes => drop(self.project.steps_to_notes(i, c)),
            Rk::ToSteps => {
                let ch = &self.project.channels[c];
                steps::to_steps(&mut self.project.patterns[i], c, ch.step_key(), ch.pitched());
            }
            Rk::Mono => self.project.channels[c].play.mono ^= true,
            Rk::Glide => self.project.channels[c].play.glide ^= true,
            Rk::Layering(n) => {
                self.project.channels[c].play.layering = Layering::ALL[usize::from(n) % Layering::ALL.len()];
            }
            Rk::Own => self.project.channels[c].play.own ^= true,
            Rk::NewLayer => {
                self.channel = self.project.layer_channel(c);
                say(s, "Tick the channels it plays: they sound together from its notes".into());
            }
            Rk::Layer(k) => {
                let l = &mut self.project.channels[c].layers;
                match l.iter().position(|&x| x == k) {
                    Some(at) => drop(l.remove(at)),
                    None => l.push(k),
                }
            }
            Rk::Clone => self.channel = self.project.clone_channel(c),
            Rk::Move(by) => {
                // Past the channels a group filter hides, to the next one shown.
                let at = self.rack.shown.iter().position(|&k| k == c);
                let to = at.and_then(|a| self.rack.shown.get(a.checked_add_signed(isize::from(by))?).copied());
                if let Some(to) = to {
                    self.project.move_channel(c, to);
                    self.channel = to;
                }
            }
            Rk::Sort(by) => self.sort(by),
            Rk::Unused => {
                let idle = |p: &crate::create::Project, k: usize| {
                    p.patterns.iter().all(|q| q.is_empty(k)) && !p.channels.iter().any(|x| x.layers.contains(&k))
                };
                let before = self.project.channels.len();
                for k in (0..before).rev() {
                    if self.project.channels.len() > 1 && idle(&self.project, k) {
                        self.project.remove_channel(k);
                        self.channel -= usize::from(self.channel > k);
                    }
                }
                say(
                    s,
                    match before - self.project.channels.len() {
                        0 => "Every channel plays in a pattern".into(),
                        1 => "Removed 1 channel no pattern plays".into(),
                        n => format!("Removed {n} channels no pattern plays"),
                    },
                );
            }
            _ => {}
        }
    }

    fn work(&mut self, w: Work) {
        let c = self.channel;
        steps::work(self.pat(), c, w);
    }

    fn spread(&mut self) {
        let (hits, turn) = self.rack.even;
        self.work(Work::Even { hits, turn });
    }

    /// A fill of [`FILLS`] over the steps the open channel loops; turned round, its notes and hits go along.
    pub(super) fn rack_fill(&mut self, k: usize) {
        self.edit();
        let (c, i) = (self.channel, self.pattern);
        match FILLS[k % FILLS.len()].1 {
            Fill::Left => self.work(Work::Turn(-1)),
            Fill::Right => self.work(Work::Turn(1)),
            f => {
                let n = steps::span(&self.project.patterns[i], c);
                fill(&mut self.project.patterns[i].steps[c][..n], f);
            }
        }
    }

    /// Channels put in order of name, colour, strip or group, those alike staying as they are.
    fn sort(&mut self, by: u8) {
        let key = |c: &Channel| match by {
            0 => (0, c.name.to_lowercase()),
            1 => (usize::from(c.colour), String::new()),
            2 => (c.strip, String::new()),
            // Those in no group last.
            _ => (usize::from(c.group.is_empty()), c.group.to_lowercase()),
        };
        for to in 0..self.project.channels.len() {
            let Some(from) = (to..self.project.channels.len()).min_by_key(|&k| key(&self.project.channels[k])) else {
                continue;
            };
            if from == to {
                continue;
            }
            self.project.move_channel(from, to);
            self.channel = match self.channel {
                x if x == from => to,
                x if (to..from).contains(&x) => x + 1,
                x => x,
            };
        }
    }

    /// The sound picked in the browser for the open channel, when it was asked for; whether it was.
    pub(super) fn replace(&mut self, name: &str, sound: &crate::create::Sound) -> bool {
        if !std::mem::take(&mut self.rack.replacing) {
            return false;
        }
        self.edit();
        self.put_sound(self.channel, name, sound.clone());
        self.audition();
        true
    }

    /// Channel `c` takes a sound and its name, and keeps what it plays.
    pub(super) fn put_sound(&mut self, c: usize, name: &str, sound: crate::create::Sound) {
        name.clone_into(&mut self.project.channels[c].name);
        self.project.set_sound(c, sound);
    }

    /// The step of a channel's own loop under step `k` of the pattern: a repeat stands for the step it repeats.
    fn own(&self, c: usize, k: usize) -> usize {
        k % steps::span(&self.project.patterns[self.pattern], c).max(1)
    }

    pub(super) fn step_press(&mut self, c: usize, k: usize) {
        self.edit();
        let k = self.own(c, k);
        let step = &mut self.pat().steps[c][k];
        let fresh = *step == 0;
        if fresh {
            *step = PLAIN;
        }
        let vel = *step;
        self.channel = c;
        self.rack.hold = Some(Hold::Step { c, k, fresh, vel });
    }

    /// The step under `x`, held to those on the screen.
    fn step_under(&self, x: f32) -> usize {
        let (from, to) = self.rack.seen;
        (((x - self.rack.x0) / self.rack.cell.max(1.0)).max(0.0) as usize).clamp(from, to.max(from + 1) - 1)
    }

    /// A key or another touch may take away what a finger holds in the rack, so it holds nothing from then on.
    pub(super) fn rack_let_go(&mut self) {
        self.rack.hold = None;
        self.rack.card.let_go();
        self.rack.picks.let_go();
        self.tracker_release();
    }

    /// A drag of what a press in the rack took; false when it took nothing.
    pub(super) fn rack_drag(&mut self, t: Cr, x: f32, y: f32) -> bool {
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        let Some(hold) = self.rack.hold else {
            return self.card_drag(dx, dy) || self.route_drag(dy) || self.tracker_drag(x, y);
        };
        match hold {
            // The way it first goes says what it does: along the row paints, up and down sets the velocity.
            Hold::Step { c, k, fresh, vel } => {
                if dx.abs() > dy.abs() && dx.abs() > self.rack.cell * 0.4 {
                    self.rack.hold = Some(Hold::Paint { c, on: fresh, at: self.step_under(self.tap.0) });
                    if !fresh {
                        self.pat().steps[c][k] = 0;
                    }
                    return self.rack_drag(t, x, y);
                }
                if dy.abs() > 6.0 {
                    self.rack.hold = Some(Hold::Vel { c, k, vel });
                    return self.rack_drag(t, x, y);
                }
            }
            Hold::Vel { c, k, vel } => {
                self.pat().steps[c][k] = (f32::from(vel) - dy).clamp(1.0, 127.0) as u8;
            }
            Hold::Paint { c, on, at } => {
                let to = self.step_under(x);
                for k in at.min(to)..=at.max(to) {
                    let k = self.own(c, k);
                    let v = &mut self.pat().steps[c][k];
                    *v = match on {
                        true if *v == 0 => PLAIN,
                        true => *v,
                        false => 0,
                    };
                }
                self.rack.hold = Some(Hold::Paint { c, on, at: to });
            }
            Hold::Draw(k, u) => {
                let at = self.graph_at((x, y));
                self.graph_draw((k, u), at);
                self.rack.hold = Some(Hold::Draw(at.0, at.1));
            }
            Hold::Turn(from) => {
                let u = (from + (dx - dy) / 200.0).clamp(0.0, 1.0);
                match t {
                    Cr::Rack(Rk::Knob(n)) => (knob(n).set)(&mut self.project.channels[self.channel], u),
                    Cr::Rack(Rk::Die(n)) => self.turn_die(n, u),
                    _ => self.project.swing = u,
                }
            }
            Hold::Figure(grip) => self.rack.hold = Some(Hold::Figure(self.figure_drag(grip, (x, y)))),
            Hold::Keys(n) => {
                let key = f32::from(look::key_at(self.rack.keys, x)) / 127.0;
                (KNOBS[KEY_KNOBS + n].set)(&mut self.project.channels[self.channel], key);
            }
            Hold::Shape(grip) => self.shaper_drag(grip, (x, y)),
            Hold::Scroll(from) => self.rack.scroll = (from - dy).clamp(0.0, self.rack.over),
        }
        true
    }

    /// The finger lifted; whether the rack had it.
    pub(super) fn rack_release(&mut self, s: &mut State, t: Cr, still: bool) -> bool {
        let hold = self.rack.hold.take();
        match (t, hold) {
            _ if self.card_release(still) || self.route_release(still) => {}
            (_, Some(Hold::Step { c, k, fresh: false, .. })) => self.pat().steps[c][k] = 0,
            (Cr::Rack(Rk::Notes(c)), _) if still && self.grab.take().is_some() => {
                (self.channel, self.section, self.roll.centre) = (c, PIANO, true);
            }
            // A name tapped is heard.
            (Cr::Channel(c), None) if still && self.grab.take().is_some() => {
                if c < self.project.channels.len() && !self.pick_tap(c) {
                    self.start(s);
                    self.audition();
                }
            }
            _ => return self.tracker_release() || hold.is_some(),
        }
        true
    }

    /// `t` held or right clicked: a name opens its channel's page, a knob goes back to where it starts, a
    /// pattern's name is typed.
    pub(super) fn rack_hold(&mut self, s: &mut State, t: Cr) {
        self.rack.hold = None;
        match t {
            Cr::Channel(c) => {
                self.channel = c;
                self.rack_open(Page::Channel);
            }
            Cr::Route(c) => self.route_show(c),
            // The other button wipes a step; held, it shows all it has.
            Cr::Step(c, k) if s.right_clicked() => {
                self.edit();
                let k = self.own(c, usize::from(k));
                self.channel = c;
                wipe(self.pat(), c, k);
            }
            Cr::Step(c, k) => self.card_open(c, usize::from(k)),
            Cr::Rack(Rk::CardKnob(n)) => self.card_back(n),
            Cr::Rack(Rk::Pick(i)) => {
                self.pattern = i;
                self.rename(s, Named::Pattern(i));
            }
            Cr::Rack(Rk::Swing) => {
                self.edit();
                self.project.swing = 0.0;
            }
            Cr::Rack(Rk::Die(n)) => {
                self.edit();
                self.turn_die(n, (DICE[usize::from(n)].get)(&Dice::default()));
            }
            Cr::Rack(Rk::Knob(n)) => {
                self.edit();
                let k = knob(n);
                let plain = Channel::new("", crate::create::Sound::Bass808);
                (k.set)(&mut self.project.channels[self.channel], (k.get)(&plain));
            }
            _ => {}
        }
    }

    /// Whether the rack does something of its own when `t` is held.
    pub(super) fn rack_holds(t: Cr) -> bool {
        matches!(t, Cr::Channel(_) | Cr::Route(_) | Cr::Step(..))
            || matches!(t, Cr::Rack(Rk::Pick(_) | Rk::Swing | Rk::Knob(_) | Rk::Die(_) | Rk::CardKnob(_)))
    }

    /// The rack's keys; whether `key` is one.
    pub(super) fn rack_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if self.rack.tracker.on && !self.keys.by_name && self.tracker_key(s, key, m) {
            return true;
        }
        if key == Key::Escape && self.card_shut() || self.pick_key(s, key, m) {
            return true;
        }
        let t = match key {
            Key::Escape if self.rack.sheet.is_some() => {
                self.rack.sheet = None;
                return true;
            }
            Key::Up | Key::Down if m.alt => Rk::Move(if key == Key::Up { -1 } else { 1 }),
            Key::Up | Key::Down if !m.ctrl && !m.shift => {
                let all = &self.rack.shown;
                let at = all.iter().position(|&k| k == self.channel).unwrap_or(0);
                let to = if key == Key::Up { at.saturating_sub(1) } else { (at + 1).min(all.len().max(1) - 1) };
                self.channel = all.get(to).copied().unwrap_or(0);
                self.rack.picks.leave();
                self.follow(to);
                return true;
            }
            Key::Up | Key::Down if m.ctrl => Rk::Pitch(if key == Key::Up { 12 } else { -12 }),
            Key::Up | Key::Down => Rk::Pitch(if key == Key::Up { 1 } else { -1 }),
            Key::Left | Key::Right if m.shift => Rk::Turn(if key == Key::Left { -1 } else { 1 }),
            Key::PageUp | Key::PageDown => {
                self.press(s, Cr::Pattern(if key == Key::PageUp { -1 } else { 1 }));
                return true;
            }
            Key::Char('c') if m.ctrl => Rk::Copy,
            Key::Char('x') if m.ctrl => Rk::Cut,
            Key::Char('v') if m.ctrl => Rk::Paste,
            Key::Char('d') if m.ctrl => Rk::Clone,
            Key::Char('i') if m.ctrl => Rk::Invert,
            Key::Char('r') if m.alt => Rk::Random,
            Key::Char('g') if !m.ctrl => Rk::Graph,
            Key::Char('t') if !m.ctrl => Rk::Tracker,
            Key::F(2) => {
                self.rename(s, Named::Channel(self.channel));
                return true;
            }
            Key::F(4) => Rk::PatternEmpty,
            Key::Enter => Rk::Sheet(Page::Channel),
            _ => return false,
        };
        self.press(s, Cr::Rack(t));
        true
    }

    /// Scrolls so that the row `at` places down shows whole.
    fn follow(&mut self, at: usize) {
        let tall = self.rack.row;
        let room = (self.bars.areas[0].h - RULE).max(tall);
        let y = at as f32 * tall;
        self.scroll[0] = self.scroll[0].clamp((y + tall - room).max(0.0), y.max((y + tall - room).max(0.0)));
    }

    /// A wheel over the sheet scrolls it.
    pub(super) fn rack_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        let over = self.section == RACK && self.rack.sheet.is_some() && self.rack.at.hit(x, y);
        if over {
            self.rack.scroll = (self.rack.scroll - dy).clamp(0.0, self.rack.over);
        }
        over
    }

    /// The bar over the rows: the pattern and its list, its length, the swing, the groups, the graph and tools.
    fn rack_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        let mut line = std::mem::take(&mut self.rack.line);
        let phone = self.bars.strip.take();
        let row = phone.unwrap_or(Rect::new(r.x + kit::S2, r.y + kit::S1, r.w - 2.0 * kit::S2, TOUCH));
        let (y, end) = (row.y, row.x + row.w);
        let mut x = row.x;
        let open = |page| self.rack.sheet == Some(page);
        // The pattern: its colour and name, a tap opens the list.
        let pat = &self.project.patterns[self.pattern];
        let nw = if phone.is_some() { 104.0 } else { 168.0 };
        let nb = Rect::new(x, y, nw, TOUCH);
        let list = Target::Create(Cr::Rack(Rk::Sheet(Page::Pattern)));
        let lit = open(Page::Pattern) || s.lit(list);
        p.outlined(nb.x, nb.y, nb.w, nb.h, kit::R2, if lit { kit::INK4 } else { kit::INK3 }, 1.0, kit::LINE);
        p.rect(nb.x + 6.0, nb.y + 12.0, 4.0, nb.h - 24.0, 2.0, palette(pat.colour, kit::NOTE));
        let name = self.named(Named::Pattern(self.pattern), &pat.name);
        p.text_in(nb.x + 16.0, nb.y + 21.0, nb.w - 34.0, Style { weight: Weight::Bold, ..BODY }, &name);
        line.clear();
        let _ = write!(line, "{} of {}", self.pattern + 1, self.project.patterns.len());
        p.text_in(nb.x + 16.0, nb.y + 36.0, nb.w - 34.0, SMALL, &line);
        let (tx, ty) = (nb.x + nb.w - 12.0, nb.y + nb.h * 0.5);
        p.tri([(tx - 4.0, ty - 2.0), (tx + 4.0, ty - 2.0), (tx, ty + 4.0)], 0.5, kit::TEXT2);
        hit(s, nb, list);
        x += nw + kit::S1;
        let c = self.channel;
        let bar = self.project.bar_steps().max(1);
        let long = steps::length(whole(&self.project.patterns[self.pattern]), bar);
        let (from, to) = self.rack.seen;
        let flips = to > 0 && to - from < self.project.patterns[self.pattern].len as usize && !self.rack.tracker.on;
        line.clear();
        let _ = write!(line, "{}-{} >", from + 1, to);
        let show = self.show_name().to_owned();
        let graph = self.rack.graph && !self.rack.tracker.on;
        let tools = self.rack.sheet.is_some_and(|g| !matches!(g, Page::Pattern | Page::Show));
        let many = self.rack.picks.many;
        let mut items: Vec<(&str, bool, Cr)> = Vec::with_capacity(10);
        if phone.is_some() {
            // The steps' next page, else the open channel's volume, which its narrow row has no room for: in the
            // same place, so that the buttons beside it stand still.
            let b = Rect::new(x, y, 68.0, TOUCH);
            if flips {
                chip(p, s, b, &line, false, Cr::Rack(Rk::Flip));
            } else {
                self.volume_knob(p, s, b, c);
            }
            x += b.w + kit::S1;
        } else {
            items.extend([("Back", false, Cr::Pattern(-1)), ("Next", false, Cr::Pattern(1))]);
        }
        items.push(("Tools", tools, Cr::Rack(Rk::Sheet(self.rack.tools))));
        items.push(("Graph", graph, Cr::Rack(Rk::Graph)));
        items.push(("Tracker", self.rack.tracker.on, Cr::Rack(Rk::Tracker)));
        if flips && phone.is_none() {
            items.push((&line, false, Cr::Rack(Rk::Flip)));
        }
        items.push((&show, show != "Filter", Cr::Rack(Rk::Sheet(Page::Show))));
        items.push(("Choose", many, Cr::Rack(Rk::Many)));
        items.extend([("New", false, Cr::NewPattern), ("Clone", false, Cr::ClonePattern)]);
        let mut took = 0.0;
        if phone.is_some() {
            items.push((&long, false, Cr::Rack(Rk::Sheet(Page::Pattern))));
            self.bars.strip = Some(Rect::new(x, y, end - x, TOUCH));
            self.tool_row(p, s, r, &items);
        } else {
            // Only a row's worth, so nothing is pushed under the steps on a narrow window.
            let wide = |p: &Painter, i: &(&str, bool, Cr)| {
                kit::tool_width(p, super::mark_of(i.2).map(|m| m.0), i.0, false) + kit::S4
            };
            let mut room = end - x;
            let fit = items.iter().take_while(|i| {
                room -= wide(p, i);
                room >= 0.0
            });
            let fit = fit.count();
            x = self.tool_row(p, s, Rect::new(x - kit::S2, r.y + 3.0, end - x + kit::S4, TOUCH), &items[..fit]).0;
            x += kit::S2;
            if x + TOUCH <= end {
                self.swing_knob(p, s, Rect::new(x, y, TOUCH, TOUCH));
                x += TOUCH + kit::S1;
            }
            if r.w < RACK_WIDE && x + TOUCH <= end {
                self.volume_knob(p, s, Rect::new(x, y, TOUCH, TOUCH), c);
                x += TOUCH + kit::S1;
            }
            if r.w < RACK_WIDE && x + TOUCH <= end {
                self.pan_knob(p, s, Rect::new(x, y, TOUCH, TOUCH), c);
                x += TOUCH + kit::S1;
            }
            // Dragged along, the length changes; a tap opens the rest of it.
            let lw = p.text_width(LABEL, &long) + 38.0;
            if x + lw <= end {
                let look = if self.rack.card.sizing() { kit::Look::On(SUGAR) } else { kit::Look::Quiet };
                let b = Rect::new(x, y + 6.0, lw, 36.0);
                kit::tool(p, s, b, (Some(kit::Icon::Length), &long), look, Target::Create(Cr::Rack(Rk::Length)));
            }
            took = TOUCH + 2.0 * kit::S1;
        }
        self.rack.line = line;
        took
    }

    fn volume_knob(&self, p: &mut Painter, s: &mut State, b: Rect, c: usize) {
        let (cx, cy) = (b.x + b.w * 0.5, b.y + b.h * 0.5 - 4.0);
        look::knob(p, cx, cy, 14.0, self.project.channels[c].volume, self.tint(c), "Vol");
        hit(s, b, Target::Create(knob_of(c, CHANNEL_VOLUME)));
    }

    fn pan_knob(&self, p: &mut Painter, s: &mut State, b: Rect, c: usize) {
        let at = (b.x + b.w * 0.5, b.y + b.h * 0.5 - 4.0);
        look::small_dial(p, at, 14.0, (0.5, (self.project.channels[c].pan + 1.0) * 0.5), self.tint(c), "Pan");
        hit(s, b, Target::Create(knob_of(c, CHANNEL_PAN)));
    }

    fn swing_knob(&self, p: &mut Painter, s: &mut State, b: Rect) {
        look::knob(p, b.x + b.w * 0.5, b.y + b.h * 0.5 - 4.0, 14.0, self.project.swing, SUGAR, "Swing");
        hit(s, b, Target::Create(Cr::Rack(Rk::Swing)));
    }

    pub(super) fn rack(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let top = self.rack_bar(p, s, r);
        let full = Rect::new(r.x, r.y + top, r.w, r.h - top);
        let mut r = full;
        let sheet = self.rack.sheet.map(|page| {
            let w = SHEET.min(full.w);
            if full.w - w >= BESIDE {
                r.w -= w;
            }
            (page, Rect::new(full.x + full.w - w, full.y, w, full.h))
        });
        self.bars.areas[0] = r;
        let mut shown = std::mem::take(&mut self.rack.shown);
        self.channels_shown(&mut shown);
        let graph_h = if self.rack.graph && !self.rack.tracker.on {
            TOUCH + kit::S2 + (r.h * 0.3).clamp(72.0, 170.0)
        } else {
            0.0
        };
        if self.rack.tracker.on {
            self.tracker(p, s, r, &shown);
        } else {
            self.rack_rows(p, s, Rect::new(r.x, r.y, r.w, r.h - graph_h), &shown);
        }
        self.rack.shown = shown;
        if graph_h > 0.0 {
            self.graph_editor(p, s, Rect::new(r.x, r.y + r.h - graph_h, r.w, graph_h));
        }
        if let Some((page, at)) = sheet {
            self.sheet_page(p, s, at, page);
        }
        self.draw_card(p, s, full);
    }

    /// How far the steps start from the left, and whether the knobs and route stand in each row.
    pub(super) fn left(w: f32) -> (f32, f32, bool) {
        // Narrow, a row is its name and light, the steps a finger wide; wide, two knobs and the route join them.
        let wide = w >= RACK_WIDE;
        let name = if wide { 150.0 } else { 60.0 };
        (2.0 + name + TOUCH + if wide { TOUCH * 3.0 + 8.0 } else { 0.0 } + 2.0, name, wide)
    }

    fn rack_rows(&mut self, p: &mut Painter, s: &mut State, r: Rect, shown: &[usize]) {
        let (left, name_w, wide) = Self::left(r.w);
        let len = self.project.patterns[self.pattern].len as usize;
        let room = r.w - left - 2.0;
        // As many steps as fit at a touchable size, a page of whole beats at a time.
        let fit = (((room / CELL.0) as usize) / 4 * 4).clamp(4, len.max(4));
        let page = self.rack.flip % len.div_ceil(fit).max(1);
        self.rack.flip = page;
        let cell = (room / fit as f32).min(CELL.1);
        let seen = page * fit..(page * fit + fit).min(len);
        let x0 = r.x + left - (page * fit) as f32 * cell;
        (self.rack.x0, self.rack.cell, self.rack.seen) = (x0, cell, (seen.start, seen.end));
        let playing = self.head().filter(|_| !self.song).map(|a| a as usize % len.max(1));
        // The ruler: each beat numbered, the bar's first brighter, the step playing lit.
        let bar = (self.project.bar_steps() as usize).max(1);
        let mut line = std::mem::take(&mut self.rack.line);
        for k in seen.clone() {
            let cx = x0 + k as f32 * cell;
            if playing == Some(k) {
                p.rect(cx + 3.0, r.y + RULE - 4.0, cell - 6.0, 3.0, 1.5, look::HEAD);
            }
            if k % steps::BEAT == 0 {
                look::ruled(p, (cx + 4.0, r.y + 12.0), k % bar == 0, super::number(&mut line, k / 4 + 1));
            }
        }
        let list = Rect::new(r.x, r.y + RULE, r.w, r.h - RULE);
        // On a big screen the rows take the height there is, up to a comfortable pad, in whole points.
        let most = if wide { 68.0 } else { ROW };
        let tall = ((list.h - ROW - kit::S2) / shown.len().max(1) as f32).clamp(ROW, most).floor();
        self.rack.row = tall;
        let over = (shown.len() as f32 * tall + ROW + kit::S2 - list.h).max(0.0);
        self.scroll[0] = self.scroll[0].min(over);
        for (row, &c) in shown.iter().enumerate() {
            let y = list.y + row as f32 * tall - self.scroll[0];
            if y < list.y - 0.5 || y + tall > list.y + list.h + 0.5 {
                continue;
            }
            let tint = self.tint(c);
            let on = c == self.channel;
            if on {
                p.rect(
                    r.x,
                    y + 1.0,
                    left + cell * seen.len() as f32,
                    tall - 2.0,
                    kit::R2,
                    look::mix(kit::INK1, tint, 0.1),
                );
            }
            self.row_head(p, s, Rect::new(r.x, y, left, tall), (c, name_w, wide), &mut line);
            self.row_steps(p, s, (x0, y, cell), c, seen.clone(), playing);
        }
        self.rack.line = line;
        let pat = &self.project.patterns[self.pattern];
        let rows = shown.len() as f32 * tall;
        if steps::empty(pat) && !shown.is_empty() {
            let w = (r.w - left - 24.0).min(220.0);
            let b = Rect::new(r.x + left + 4.0, list.y + (list.h.min(rows) - TOUCH).max(0.0) * 0.5, w, TOUCH);
            let face = (Some(kit::Icon::Wand), "Make a beat");
            kit::tool(p, s, b, face, kit::Look::Main(SUGAR), Target::Create(Cr::Starter));
        }
        let y = list.y + rows - self.scroll[0] + kit::S1;
        if y + TOUCH <= list.y + list.h {
            let docked = self.docked();
            let mut x = r.x + kit::S1;
            if !docked {
                let add = Rect::new(x, y + 6.0, 124.0, 36.0);
                let face = (Some(kit::Icon::Plus), "Add channel");
                kit::tool(p, s, add, face, kit::Look::Main(SUGAR), Target::Create(Cr::Section(BROWSE)));
                x += add.w + kit::S1;
            }
            let remove = Rect::new(x, y + 6.0, 144.0, 36.0);
            let face = (Some(kit::Icon::Delete), "Remove channel");
            kit::tool(p, s, remove, face, kit::Look::Quiet, Target::Create(Cr::RemoveChannel));
            x += remove.w;
            let hint = match docked {
                true => {
                    "Drag a sound here from the browser; drag along a row to paint steps, up or down for velocity; hold one for the rest"
                }
                false => {
                    "Drag along a row to paint steps, up or down for velocity; hold a step for all it has, a name for its channel"
                }
            };
            p.text_in(x + 12.0, y + 28.0, r.x + r.w - x - 16.0, Style { colour: kit::TEXT3, ..SMALL }, hint);
        }
    }

    /// A row's name, light and, when wide, its pan, volume and strip.
    fn row_head(
        &self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        (c, name_w, wide): (usize, f32, bool),
        line: &mut String,
    ) {
        let ch = &self.project.channels[c];
        let (on, tint) = (c == self.channel, self.tint(c));
        let nb = Rect::new(r.x + 2.0, r.y + 4.0, name_w, r.h - 8.0);
        let t = Target::Create(Cr::Channel(c));
        let fill = look::mix(kit::INK2, tint, if on { 0.24 } else { 0.0 } + 0.12 * kit::lift(s, t));
        let edge = if on { look::mix(kit::INK2, tint, 0.6) } else { kit::LINE_SOFT };
        p.outlined(nb.x, nb.y, nb.w, nb.h, kit::R2, fill, 1.0, edge);
        let name = self.named(Named::Channel(c), &ch.name);
        let mut x = nb.x + 10.0;
        if wide {
            kit::icon(p, (nb.x + 17.0, nb.y + nb.h * 0.5), 7.5, super::sound_mark(&ch.sound).0, tint);
            x += 22.0;
        } else {
            p.rect(nb.x + 3.0, nb.y + 10.0, 2.5, nb.h - 20.0, 1.25, tint);
        }
        let weight = if on { Weight::Semibold } else { Weight::Regular };
        let st = Style { colour: if ch.mute { kit::TEXT3 } else { TEXT }, weight, ..BODY };
        p.text_in(x, nb.y + nb.h * 0.5 + 4.5, nb.x + nb.w - x - 4.0, st, &name);
        self.pick_ring(p, nb, c);
        hit(s, nb, t);
        let mb = Rect::new(nb.x + nb.w, r.y, TOUCH, r.h);
        look::light(p, mb.x + mb.w * 0.5, mb.y + mb.h * 0.5, tint, !ch.mute, ch.solo);
        hit(s, mb, Target::Create(Cr::Mute(c)));
        if !wide {
            return;
        }
        let pan = Rect::new(mb.x + mb.w, r.y, TOUCH, r.h);
        self.pan_knob(p, s, pan, c);
        self.volume_knob(p, s, Rect::new(pan.x + TOUCH, r.y, TOUCH, r.h), c);
        self.route_button(p, s, Rect::new(pan.x + 2.0 * TOUCH, r.y + 5.0, TOUCH + 6.0, r.h - 10.0), c, line);
    }

    /// A row's steps from `seen`, its loop's repeats dimmed; a channel with notes and no steps shows those.
    fn row_steps(
        &self,
        p: &mut Painter,
        s: &mut State,
        (x0, y, cell): (f32, f32, f32),
        c: usize,
        seen: std::ops::Range<usize>,
        playing: Option<usize>,
    ) {
        let (pat, tall) = (&self.project.patterns[self.pattern], self.rack.row);
        let tint = self.tint(c);
        let row = &pat.steps[c];
        if !pat.notes[c].is_empty() && row.iter().all(|&v| v == 0) {
            let b = Rect::new(x0 + seen.start as f32 * cell, y, seen.len() as f32 * cell, tall);
            self.row_notes(p, s, b, (cell, seen.start), c);
            return;
        }
        let span = steps::span(pat, c);
        let now = playing.map(|k| k % span.max(1));
        let far = look::mix(tint, kit::INK1, 0.55);
        for k in seen {
            let own = k % span;
            let cx = x0 + k as f32 * cell;
            let b = Rect::new(cx + 2.0, y + 4.0, cell - 4.0, tall - 8.0);
            let v = row[own];
            // The step playing is lit where the pattern is, a short loop's own step under it too.
            let lit = playing == Some(k) || (own == k && now == Some(own));
            look::pad(p, b, v, if k < span { tint } else { far }, k / 4, lit);
            if v > 0 && pat.hit(c, own) != crate::create::Hit::default() {
                p.disc(b.x + b.w - 7.0, b.y + 7.0, 2.5, look::HEAD, look::HEAD);
            }
            if k == span {
                p.rect(cx - 1.0, y + 2.0, 2.0, tall - 4.0, 1.0, look::HEAD);
            }
            hit(s, Rect::new(cx, y, cell, tall), Target::Create(Cr::Step(c, k as u16)));
        }
    }

    /// Channel `c`'s notes of the piano roll drawn small along its row; a tap opens them there.
    fn row_notes(&self, p: &mut Painter, s: &mut State, b: Rect, (cell, first): (f32, usize), c: usize) {
        let notes = &self.project.patterns[self.pattern].notes[c];
        let tint = self.tint(c);
        p.rect(b.x + 2.0, b.y + 4.0, b.w - 4.0, b.h - 8.0, 6.0, look::mix(kit::INK1, tint, 0.15));
        let (lo, hi) = notes.iter().fold((127u8, 0u8), |(lo, hi), n| (n.pitch.min(lo), n.pitch.max(hi)));
        let rows = f32::from(hi.saturating_sub(lo)) + 1.0;
        let h = ((b.h - 16.0) / rows).clamp(2.0, 8.0);
        let gap = (b.h - 16.0 - h) / (rows - 1.0).max(1.0);
        for n in notes {
            let x = b.x + (n.at as f32 / STEP as f32 - first as f32) * cell;
            let (from, to) = (x.max(b.x + 3.0), (x + n.len as f32 / STEP as f32 * cell).min(b.x + b.w - 3.0));
            if to > from {
                let ny = b.y + 8.0 + if rows > 1.0 { f32::from(hi - n.pitch) * gap } else { (b.h - 16.0 - h) * 0.5 };
                let ink = if n.mute { fade(tint, 0x40) } else { fade(tint, 0x70 + u32::from(n.vel)) };
                p.rect(from, ny, (to - from - 1.0).max(1.0), h, 1.0, ink);
            }
        }
        hit(s, b, Target::Create(Cr::Rack(Rk::Notes(c))));
    }

    /// The sheet: its pages in a switch along the top, and the open one, scrolled when taller than its room.
    fn sheet_page(&mut self, p: &mut Painter, s: &mut State, r: Rect, page: Page) {
        self.rack.at = r;
        p.layer();
        p.glow(r.x - 2.0, r.y, r.w, r.h, 0.0, 16.0, fade(rgb(0x000000), 0x90));
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        p.rect(r.x, r.y, 1.0, r.h, 0.0, kit::LINE);
        hit(s, r, Target::Create(Cr::Rack(Rk::Ground)));
        if let Some(on) = PAGES.iter().position(|g| g.1 == page) {
            let tabs = Rect::new(r.x + kit::S1, r.y + 2.0, r.w - TOUCH - 3.0 * kit::S1, TOUCH);
            kit::tabs(p, s, tabs, &PAGES.map(|g| g.0), (on, on as f32), |n| {
                // The open page's own tab keeps it open.
                Target::Create(Cr::Rack(if n == on { Rk::Ground } else { Rk::Sheet(PAGES[n].1) }))
            });
        } else {
            p.text(r.x + kit::S3, r.y + 32.0, kit::TITLE, "Channels shown");
        }
        let shut = Rect::new(r.x + r.w - TOUCH - kit::S1, r.y + 2.0, TOUCH, TOUCH);
        kit::button(p, s, shut, "Done", kit::Look::Quiet, Target::Create(Cr::Rack(Rk::Sheet(page))));
        let top = r.y + TOUCH + kit::S1;
        let room = Rect::new(r.x + kit::S1, top, r.w - kit::S2, r.y + r.h - top);
        let mut f = Leaf::new(room, self.rack.scroll);
        match page {
            Page::Pattern => self.pattern_page(p, s, &mut f),
            Page::Steps => self.steps_page(p, s, &mut f),
            Page::Play => self.play_page(p, s, &mut f),
            Page::Arp => self.arp_page(p, s, &mut f),
            Page::Shape => self.shape_page(p, s, &mut f),
            Page::Channel => self.channel_page(p, s, &mut f),
            Page::Show => self.show_page(p, s, &mut f),
        }
        let tall = f.end() + self.rack.scroll - top;
        self.rack.over = (tall - room.h).max(0.0);
        self.rack.scroll = self.rack.scroll.min(self.rack.over);
        // How much of the page shows, and where in it: a bar at the edge.
        if self.rack.over > 0.0 {
            let h = room.h * room.h / tall;
            let y = top + (room.h - h) * self.rack.scroll / self.rack.over;
            p.rect(r.x + r.w - 3.0, y, 2.0, h, 1.0, kit::TEXT3);
        }
    }

    fn pattern_page(&self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        let pat = &self.project.patterns[self.pattern];
        let bar = self.project.bar_steps().max(1) as i16;
        for (label, t) in [
            ("New", Cr::NewPattern),
            ("Clone", Cr::ClonePattern),
            ("Name", Cr::Rename(Named::Pattern(self.pattern))),
            ("Up", Cr::Rack(Rk::PatternMove(-1))),
            ("Down", Cr::Rack(Rk::PatternMove(1))),
            ("Split", Cr::Rack(Rk::PatternSplit)),
            ("First empty", Cr::Rack(Rk::PatternEmpty)),
            ("Delete", Cr::Rack(Rk::PatternRemove)),
        ] {
            f.chip(p, s, label, false, t);
        }
        f.title(p, "Length");
        let long = steps::length(whole(pat), bar as u32);
        let longer = |by| Cr::Rack(Rk::Longer(by));
        f.chip(p, s, "- Bar", false, longer(-bar));
        f.chip(p, s, "-", false, longer(-1));
        f.word(p, &long, 92.0);
        f.chip(p, s, "+", false, longer(1));
        f.chip(p, s, "Add bar", false, longer(bar));
        f.line();
        for bars in [1u8, 2, 4, 8, 16] {
            if u32::from(bars) * bar as u32 <= MOST_STEPS {
                let label = steps::length(u32::from(bars) * bar as u32, bar as u32);
                f.chip(p, s, &label, whole(pat) == u32::from(bars) * bar as u32, Cr::Rack(Rk::LongAs(bars)));
            }
        }
        f.line();
        f.chip(p, s, "Double", false, Cr::Rack(Rk::Twice));
        f.chip(p, s, "Half", false, Cr::Rack(Rk::Half));
        f.chip(p, s, "Fit to what is in it", false, Cr::Rack(Rk::Fit));
        f.title(p, "Pitch, drums left as they are");
        for (label, by) in PITCHES {
            f.chip(p, s, label, false, Cr::Rack(Rk::PatternPitch(by)));
        }
        f.title(p, &format!("Song swing: {:.0}%", self.project.swing * 100.0));
        if let Some(b) = f.place(TOUCH, TOUCH) {
            self.swing_knob(p, s, b);
        }
        for (label, by) in [("Straight", 0u8), ("Light", 25), ("Shuffle", 50), ("Triplet", 67)] {
            let on = (self.project.swing * 100.0).round() == f32::from(by);
            f.chip(p, s, label, on, Cr::Rack(Rk::SwingAs(by)));
        }
        f.title(p, "Colour");
        self.swatches(p, s, f, pat.colour, kit::NOTE, Rk::PatternColour);
        f.title(p, "Patterns");
        for (i, q) in self.project.patterns.iter().enumerate() {
            let w = f.r.w;
            let Some(b) = f.place(w, ROW - 2.0) else { continue };
            let t = Target::Create(Cr::Rack(Rk::Pick(i)));
            let on = i == self.pattern;
            let fill = if on || s.lit(t) { kit::INK4 } else { kit::INK3 };
            p.rect(b.x, b.y, b.w, b.h, kit::R2, fill);
            p.rect(b.x + 6.0, b.y + 10.0, 4.0, b.h - 20.0, 2.0, palette(q.colour, kit::NOTE));
            if on {
                p.outlined(b.x, b.y, b.w, b.h, kit::R2, 0, 1.0, SUGAR);
            }
            let used = (0..q.steps.len()).filter(|&k| !q.is_empty(k)).count();
            p.text_in(b.x + 18.0, b.y + b.h * 0.5 + 4.0, b.w - 150.0, BODY, &self.named(Named::Pattern(i), &q.name));
            let what = match used {
                0 => "Empty".to_owned(),
                1 => format!("{}, 1 channel", steps::length(whole(q), bar as u32)),
                n => format!("{}, {n} channels", steps::length(whole(q), bar as u32)),
            };
            let tw = p.text_width(SMALL, &what).min(120.0);
            p.text_in(b.x + b.w - tw - 10.0, b.y + b.h * 0.5 + 3.5, tw, SMALL, &what);
            hit(s, b, t);
        }
    }

    fn steps_page(&self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        let (c, pat) = (self.channel, &self.project.patterns[self.pattern]);
        let rk = |t| Cr::Rack(t);
        f.title(p, &self.project.channels[c].name);
        f.chip(p, s, "Solo", self.project.channels[c].solo, Cr::Solo);
        for (k, (label, _)) in FILLS.iter().enumerate() {
            f.chip(p, s, label, false, Cr::Fill(k as u8));
        }
        f.chip(p, s, "Invert", false, rk(Rk::Invert));
        let beat = format!("{} beat", ideas::BEATS[self.beat % ideas::BEATS.len()].0);
        f.chip(p, s, &beat, false, Cr::Beat);
        let song = if self.browser.beat.is_some() { "Listening" } else { "Beat of a song" };
        f.chip(p, s, song, self.browser.beat.is_some(), Cr::Browse(super::browser::Br::SongBeat));
        self.dice_page(p, s, f);
        f.title(p, "Spread evenly");
        let (hits, turn) = self.rack.even;
        f.chip(p, s, "-", false, rk(Rk::Hits(-1)));
        f.word(p, &format!("{hits} hits"), 56.0);
        f.chip(p, s, "+", false, rk(Rk::Hits(1)));
        f.chip(p, s, "-", false, rk(Rk::HitsTurn(-1)));
        f.word(p, &format!("Turn {turn}"), 56.0);
        f.chip(p, s, "+", false, rk(Rk::HitsTurn(1)));
        f.title(p, "Loop of its own");
        let span = steps::span(pat, c);
        let whole = span == pat.len as usize;
        f.chip(p, s, "-", false, rk(Rk::Loop(-1)));
        f.word(p, &if whole { "Whole".to_owned() } else { format!("{span} steps") }, 64.0);
        f.chip(p, s, "+", false, rk(Rk::Loop(1)));
        if !whole {
            f.chip(p, s, "Write out repeats", false, rk(Rk::Burn));
        }
        f.title(p, "Move and pitch");
        for (label, t) in [("Cut", Rk::Cut), ("Copy", Rk::Copy), ("Paste", Rk::Paste)] {
            f.chip(p, s, label, t == Rk::Paste && self.rack.copied.is_some(), rk(t));
        }
        for (label, by) in [("Beat back", -(steps::BEAT as i8)), ("Beat on", steps::BEAT as i8)] {
            f.chip(p, s, label, false, rk(Rk::Turn(by)));
        }
        for (label, by) in PITCHES {
            f.chip(p, s, label, false, rk(Rk::Pitch(by)));
        }
        if pat.steps[c].iter().any(|&v| v > 0) {
            f.chip(p, s, "Steps to notes", false, rk(Rk::ToNotes));
        }
        if !pat.notes[c].is_empty() {
            f.chip(p, s, "Notes to steps", false, rk(Rk::ToSteps));
        }
    }

    fn play_page(&mut self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        let c = self.channel;
        f.title(p, &self.project.channels[c].name);
        let play = self.project.channels[c].play;
        let mut from = 0;
        for (group, (title, many)) in GROUPS.iter().enumerate() {
            f.title(p, title);
            if from == KEY_KNOBS
                && let Some(b) = f.place(f.r.w, TOUCH)
            {
                self.rack.keys = b;
                look::keyboard(p, b, |k| match k {
                    _ if k == play.root => Some(SUGAR),
                    _ if k < play.keys.0 || k > play.keys.1 => Some(if look::black(k) { kit::INK2 } else { kit::INK4 }),
                    _ => None,
                });
                hit(s, b, Target::Create(Cr::Rack(Rk::Keys)));
                f.line();
            }
            // Without an echo, the rest of its knobs have nothing to turn.
            let shown = if group == 2 && play.echoes == 0 { 1 } else { *many };
            self.play_knobs(p, s, f, from..from + shown);
            from += many;
            if group == 1 {
                f.chip(p, s, "One note at a time", play.mono, Cr::Rack(Rk::Mono));
                f.chip(p, s, "Glide", play.glide, Cr::Rack(Rk::Glide));
            }
        }
        f.title(p, "Its notes also play");
        let ch = &self.project.channels[c];
        for (k, other) in self.project.channels.iter().enumerate().filter(|(k, _)| *k != c) {
            f.chip(p, s, &other.name, ch.layers.contains(&k), Cr::Rack(Rk::Layer(k)));
        }
        if !ch.layers.is_empty() {
            f.line();
            if let Some(b) = f.place(f.r.w, TOUCH) {
                let on = Layering::ALL.iter().position(|l| *l == play.layering).unwrap_or(0);
                let names = Layering::ALL.map(Layering::name);
                kit::tabs(p, s, b, &names, (on, on as f32), |n| Target::Create(Cr::Rack(Rk::Layering(n as u8))));
            }
            f.line();
            f.chip(p, s, "Its own sound too", play.own, Cr::Rack(Rk::Own));
        }
        f.chip(p, s, "New layer channel", false, Cr::Rack(Rk::NewLayer));
    }

    fn play_knobs(&self, p: &mut Painter, s: &mut State, f: &mut Leaf, which: std::ops::Range<usize>) {
        let (c, tint) = (self.channel, self.tint(self.channel));
        let ch = &self.project.channels[c];
        for n in which {
            let k = &KNOBS[n];
            // The document's own knobs are turned as any other is: learned, automated, typed in.
            let t = match DOCUMENT.get(n) {
                Some(&id) => knob_of(c, id),
                None => Cr::Rack(Rk::Knob(n as u8)),
            };
            f.dial(p, s, (k.name, &(k.text)(ch)), (k.from, (k.get)(ch)), tint, t);
        }
        f.line();
    }

    fn channel_page(&self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        let c = self.channel;
        let ch = &self.project.channels[c];
        self.pick_title(p, s, f);
        for (label, on, t) in [
            ("Name", false, Cr::Rename(Named::Channel(c))),
            ("Edit sound", false, Cr::Section(SOUND)),
            ("Replace sound", self.rack.replacing, Cr::Rack(Rk::Replace)),
            ("Clone", false, Cr::Rack(Rk::Clone)),
            ("Up", false, Cr::Rack(Rk::Move(-1))),
            ("Down", false, Cr::Rack(Rk::Move(1))),
            ("Delete", false, Cr::RemoveChannel),
        ] {
            f.chip(p, s, label, on, t);
        }
        f.title(p, "Colour");
        self.swatches(p, s, f, ch.colour, look::hue(c), Rk::Colour);
        if self.one_of_many(c) {
            f.chip(p, s, "One each", false, Cr::Rack(Rk::EachColour));
        }
        f.title(p, "Mixer strip");
        for (i, st) in self.project.strips.iter().enumerate() {
            f.chip(p, s, &st.name, i == ch.strip, Cr::Rack(Rk::Strip(i)));
        }
        f.chip(p, s, "New", false, Cr::Rack(Rk::NewStrip));
        if self.one_of_many(c) {
            f.chip(p, s, "New for each", false, Cr::Rack(Rk::EachStrip));
            f.chip(p, s, "One each from the first", false, Cr::Rack(Rk::InARow));
        }
        f.chip(p, s, "Named as the channel", false, Cr::Rack(Rk::NameStrip));
        f.title(p, "Group");
        f.chip(p, s, "None", ch.group.is_empty(), Cr::Rack(Rk::Group(0)));
        for (i, g) in groups(&self.project).iter().enumerate() {
            f.chip(p, s, g, *g == ch.group, Cr::Rack(Rk::Group(i as u8 + 1)));
        }
        let new = self.named(Named::Group(c), "New");
        f.chip(p, s, &new, false, Cr::Rename(Named::Group(c)));
        f.title(p, "All channels");
        for (n, label) in ["Sort by name", "By colour", "By strip", "By group"].iter().enumerate() {
            f.chip(p, s, label, false, Cr::Rack(Rk::Sort(n as u8)));
        }
        f.chip(p, s, "Remove unused", false, Cr::Rack(Rk::Unused));
    }

    /// The palette, the colour `on` ringed; the first is `own`, what it has when none is picked.
    fn swatches(&self, p: &mut Painter, s: &mut State, f: &mut Leaf, on: u8, own: u32, t: fn(u8) -> Rk) {
        for n in 0..COLOURS.len() as u8 {
            let Some(b) = f.place(TOUCH, TOUCH) else { continue };
            let (cx, cy) = (b.x + b.w * 0.5, b.y + b.h * 0.5);
            let ink = palette(n, own);
            p.disc(cx, cy, 13.0, look::mix(ink, look::HEAD, 0.2), ink);
            if n == 0 {
                kit::centred(p, b, Style { colour: kit::ON_ACCENT, ..LABEL }, "A");
            }
            if n == on {
                p.outlined(cx - 17.0, cy - 17.0, 34.0, 34.0, 17.0, 0, 2.0, TEXT);
            }
            hit(s, b, Target::Create(Cr::Rack(t(n))));
        }
    }
}

/// The sheet's page as it is laid out: things set along it one after another, onto a new row when the next would
/// pass its end, and only those wholly on the screen drawn.
pub(super) struct Leaf {
    r: Rect,
    /// Where the page starts, scrolled.
    top: f32,
    x: f32,
    y: f32,
    /// The height of the row being set.
    row: f32,
}

impl Leaf {
    fn new(r: Rect, scroll: f32) -> Self {
        Leaf { r, top: r.y - scroll, x: r.x, y: r.y - scroll, row: 0.0 }
    }

    pub(super) fn width(&self) -> f32 {
        self.r.w
    }

    /// How tall a picture placed next is: `most`, or less down to `least` for it to show without a scroll.
    pub(super) fn fit(&self, least: f32, most: f32) -> f32 {
        let above = self.y - self.top + if self.row > 0.0 { self.row + kit::S1 } else { 0.0 };
        (self.r.h - above).clamp(least, most)
    }

    /// Starts a new row, unless this one is empty.
    pub(super) fn line(&mut self) {
        if self.row > 0.0 {
            (self.x, self.y, self.row) = (self.r.x, self.y + self.row + kit::S1, 0.0);
        }
    }

    /// Room for a thing `w` by `h`; none when it would not show whole.
    pub(super) fn place(&mut self, w: f32, h: f32) -> Option<Rect> {
        if self.x + w > self.r.x + self.r.w + 0.5 {
            self.line();
        }
        let b = Rect::new(self.x, self.y, w, h);
        (self.x, self.row) = (self.x + w + kit::S1, self.row.max(h));
        (b.y >= self.r.y - 0.5 && b.y + h <= self.r.y + self.r.h + 0.5).then_some(b)
    }

    pub(super) fn chip(&mut self, p: &mut Painter, s: &mut State, label: &str, on: bool, t: Cr) {
        let w = (p.text_width(LABEL, label) + 20.0).clamp(TOUCH, self.r.w);
        if let Some(b) = self.place(w, TOUCH) {
            chip(p, s, b, label, on, t);
        }
    }

    /// A knob lit from one place, 0 to 1, to where it stands, with its name and its value in words.
    pub(super) fn dial(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        (name, text): (&str, &str),
        at: (f32, f32),
        ink: u32,
        t: Cr,
    ) {
        let Some(b) = self.place(70.0, 68.0) else { return };
        look::small_dial(p, (b.x + b.w * 0.5, b.y + 22.0), 17.0, at, ink, name);
        kit::centred(p, Rect::new(b.x, b.y + 50.0, b.w, 14.0), SMALL, text);
        hit(s, b, Target::Create(t));
    }

    /// The knob the rack calls `n`, as `ch` has it.
    pub(super) fn knob(&mut self, p: &mut Painter, s: &mut State, ch: &Channel, tint: u32, n: u8) {
        let k = knob(n);
        self.dial(p, s, (k.name, &(k.text)(ch)), (k.from, (k.get)(ch)), tint, Cr::Rack(Rk::Knob(n)));
    }

    /// Words between two buttons, in the middle of `w`.
    pub(super) fn word(&mut self, p: &mut Painter, text: &str, w: f32) {
        if let Some(b) = self.place(w, TOUCH) {
            kit::centred(p, b, Style { weight: Weight::Semibold, ..BODY }, text);
        }
    }

    /// A caption over what follows it, on rows of their own.
    pub(super) fn title(&mut self, p: &mut Painter, text: &str) {
        self.line();
        if let Some(b) = self.place(self.r.w, 20.0) {
            p.text_in(b.x + kit::S1, b.y + 14.0, b.w - kit::S2, kit::CAPTION, text);
        }
        self.line();
    }

    /// Where the last row ends.
    fn end(&self) -> f32 {
        self.y + self.row + kit::S1
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::{Hit, Note, Sound};
    use crate::state::View;

    pub const DESK: (f32, f32) = (1600.0, 1000.0);
    pub const PHONE: (f32, f32) = (890.0, 411.0);

    pub fn state((w, h): (f32, f32)) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, w, h);
        s
    }

    pub fn mid(s: &State, t: Cr) -> (f32, f32) {
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    /// The finger down on `from`, through each of `to`, and up.
    pub fn drag(s: &mut State, from: (f32, f32), to: &[(f32, f32)]) {
        s.pointer_down(1, from.0, from.1);
        to.iter().for_each(|p| s.pointer_move(1, p.0, p.1));
        s.pointer_up(1, to.last().unwrap_or(&from).1);
    }

    /// The sheet's control `t` tapped, scrolled to when it lies under the edge, and the screen drawn again.
    pub fn tap(s: &mut State, size: (f32, f32), t: Cr) {
        for _ in 0..12 {
            paint_at(s, size.0, size.1);
            if s.rect_of(Target::Create(t)).is_some() {
                break;
            }
            s.create.rack.scroll += 48.0;
        }
        let at = mid(s, t);
        drag(s, at, &[]);
        paint_at(s, size.0, size.1);
    }

    pub fn rk(s: &mut State, t: Rk) {
        tap(s, DESK, Cr::Rack(t));
    }

    /// The sheet opened on `page` as a hand does it: TOOLS, then the page's tab.
    fn open(s: &mut State, page: Page) {
        if s.create.rack.sheet.is_none() {
            let first = if page == Page::Pattern { page } else { s.create.rack.tools };
            rk(s, Rk::Sheet(first));
        }
        if s.create.rack.sheet != Some(page) {
            rk(s, Rk::Sheet(page));
        }
    }

    fn on(s: &State, c: usize) -> Vec<usize> {
        s.create.project.patterns[s.create.pattern].steps[c]
            .iter()
            .enumerate()
            .filter(|(_, v)| **v > 0)
            .map(|(k, _)| k)
            .collect()
    }

    #[test]
    fn a_drag_along_a_row_paints_steps_and_from_one_on_wipes_them() {
        let mut s = state(DESK);
        let y = mid(&s, Cr::Step(3, 0)).1;
        let x = |s: &State, k| mid(s, Cr::Step(3, k)).0;
        let (a, b, z) = (x(&s, 1), x(&s, 4), x(&s, 6));
        drag(&mut s, (a, y), &[(b, y + 9.0), (z, y - 9.0)]);
        assert_eq!(on(&s, 3), [1, 2, 3, 4, 5, 6], "every step crossed, though the finger jumped");
        drag(&mut s, (b, y), &[(z, y)]);
        assert_eq!(on(&s, 3), [1, 2, 3], "from a step on, it wipes");
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(on(&s, 3).len(), 6, "a whole stroke undoes at once");
        drag(&mut s, (a, y), &[(a + 2.0, y - 20.0)]);
        assert_eq!(s.create.project.patterns[0].steps[3][1], PLAIN + 20, "up is louder");
    }

    #[test]
    fn a_short_loop_repeats_in_the_row_and_its_repeats_edit_the_step_they_repeat() {
        let mut s = state(DESK);
        open(&mut s, Page::Steps);
        s.create.channel = 3;
        for _ in 0..13 {
            rk(&mut s, Rk::Loop(-1));
        }
        assert_eq!(s.create.project.patterns[0].loops[3], 3);
        let at = mid(&s, Cr::Step(3, 7));
        drag(&mut s, at, &[]);
        assert_eq!(on(&s, 3), [1], "step 8 stands for the second of three");
        paint_at(&mut s, DESK.0, DESK.1);
        rk(&mut s, Rk::Burn);
        assert_eq!((on(&s, 3), s.create.project.patterns[0].loops[3]), (vec![1, 4, 7, 10, 13], 0));
    }

    #[test]
    fn the_graph_editor_draws_each_lane_under_its_steps() {
        for size in [DESK, PHONE] {
            let mut s = state(size);
            s.create.channel = 0;
            tap(&mut s, size, Cr::Rack(Rk::Graph));
            let v = s.create.rack.bars;
            assert!(v.h >= 60.0 && v.x + v.w <= size.0 + 0.5, "{size:?}: {v:?}");
            let x = |s: &State, k: f32| s.create.rack.x0 + s.create.rack.cell * k;
            let (a, z) = ((x(&s, 0.5), v.y + v.h - 1.0), (x(&s, 11.5), v.y + 1.0));
            drag(&mut s, a, &[z]);
            let vel = &s.create.project.patterns[0].steps[0];
            assert!(vel[0] < vel[4] && vel[4] < vel[8] && vel[1] == 0, "{size:?}: {vel:?}");
            while s.create.rack.lane != Lane::Pan {
                let next = Lane::ALL.iter().position(|l| l.1 == s.create.rack.lane).unwrap() + 1;
                tap(&mut s, size, Cr::Rack(Rk::Lane(next as u8)));
            }
            let top = (x(&s, 4.5), v.y + 1.0);
            drag(&mut s, top, &[]);
            assert_eq!(s.create.project.patterns[0].hit(0, 4).pan, 63, "{size:?}: the top is right");
            tap(&mut s, size, Cr::Rack(Rk::Sweep(0)));
            assert_eq!(s.create.project.patterns[0].hit(0, 4), Hit::default());
        }
    }

    #[test]
    fn the_graph_draws_over_notes_and_every_tool_is_a_tap_away() {
        for size in [DESK, PHONE] {
            let mut s = state(size);
            s.create.channel = 4;
            s.create.project.patterns[0].steps[4].fill(0);
            s.create.project.patterns[0].notes[4] = [0, 4, 8].map(|k| Note::new(k * STEP, STEP, 60, 100)).to_vec();
            tap(&mut s, size, Cr::Rack(Rk::Graph));
            s.create.rack.lane = Lane::Pitch;
            paint_at(&mut s, size.0, size.1);
            let v = s.create.rack.bars;
            let x = |s: &State, k: f32| s.create.rack.x0 + s.create.rack.cell * k;
            let (from, up, down) = ((x(&s, 4.5), v.y + v.h * 0.5), v.y + 1.0, v.y + v.h - 1.0);
            let keys = |s: &State| s.create.project.patterns[0].notes[4].iter().map(|n| n.pitch).collect::<Vec<_>>();
            drag(&mut s, from, &[(from.0, up)]);
            assert_eq!(keys(&s), [60, 84, 60], "{size:?}");
            // Painted again while the finger is down, the middle stays where it was.
            s.pointer_down(1, from.0, up);
            for y in [down, up, down] {
                s.pointer_move(1, from.0, y);
                paint_at(&mut s, size.0, size.1);
            }
            s.pointer_up(1, down);
            assert_eq!(keys(&s), [60, 36, 60], "{size:?}");
            let tools = (0..super::super::rack_graph::SWEEPS.len() as u8).map(Rk::Sweep);
            for t in tools.chain([Rk::CopyLine, Rk::PasteLine]) {
                for _ in 0..6 {
                    paint_at(&mut s, size.0, size.1);
                    if s.rect_of(Target::Create(Cr::Rack(t))).is_some() {
                        break;
                    }
                    tap(&mut s, size, Cr::Rack(Rk::MoreTools));
                }
                tap(&mut s, size, Cr::Rack(t));
            }
        }
    }

    #[test]
    fn a_throw_follows_its_dice_until_the_steps_are_touched() {
        let mut s = state(DESK);
        s.create.channel = 3;
        open(&mut s, Page::Steps);
        rk(&mut s, Rk::Random);
        let first = on(&s, 3);
        let at = |s: &mut State| {
            s.create.rack.scroll = 0.0;
            paint_at(s, DESK.0, DESK.1);
            mid(s, Cr::Rack(Rk::Die(0)))
        };
        let (x, y) = at(&mut s);
        drag(&mut s, (x, y), &[(x, y - 60.0)]);
        let fuller = on(&s, 3);
        assert!(fuller.len() > first.len() && first.iter().all(|k| fuller.contains(k)), "{first:?} then {fuller:?}");
        drag(&mut s, (x, y), &[(x, y + 60.0)]);
        assert_eq!(on(&s, 3), first, "turned back, it is the first throw again");
        rk(&mut s, Rk::Random);
        assert_ne!(on(&s, 3), first, "each throw is its own");
        s.create.project.patterns[0].steps[3].fill(0);
        let (x, y) = at(&mut s);
        drag(&mut s, (x, y), &[(x, y - 90.0)]);
        assert!(on(&s, 3).is_empty(), "steps set by hand are left alone");
    }

    #[test]
    fn channels_clone_move_colour_route_group_and_layer_from_the_sheet() {
        let mut s = state(DESK);
        let (x, y) = mid(&s, Cr::Channel(1));
        s.context(x, y);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!((s.create.channel, s.create.rack.sheet), (1, Some(Page::Channel)), "a right click opens it");
        rk(&mut s, Rk::Clone);
        let p = &s.create.project;
        assert_eq!((p.channels[2].name.as_str(), &p.patterns[0].steps[2]), ("Snare copy", &p.patterns[0].steps[1]));
        rk(&mut s, Rk::Move(-1));
        assert_eq!((s.create.channel, s.create.project.channels[1].name.as_str()), (1, "Snare copy"));
        rk(&mut s, Rk::Colour(4));
        rk(&mut s, Rk::Strip(3));
        tap(&mut s, DESK, Cr::Rename(Named::Group(1)));
        s.type_text("Hits");
        s.key(Key::Enter, Mods::default());
        let ch = &s.create.project.channels[1];
        assert_eq!((ch.colour, ch.strip, ch.group.as_str()), (4, 3, "Hits"));
        rk(&mut s, Rk::NewStrip);
        assert_eq!(s.create.project.strips.last().unwrap().name, "Snare copy", "a strip of its own, by its name");
        rk(&mut s, Rk::Sheet(Page::Show));
        rk(&mut s, Rk::Show(5));
        assert_eq!(s.create.rack.shown, [1], "only the group");
        assert!(s.rect_of(Target::Create(Cr::Channel(0))).is_none());
        rk(&mut s, Rk::Show(0));
        assert_eq!(s.create.rack.shown.len(), s.create.project.channels.len());
        rk(&mut s, Rk::Sheet(Page::Show));
        open(&mut s, Page::Play);
        rk(&mut s, Rk::Layer(5));
        assert_eq!(s.create.project.channels[1].layers, [5]);
        rk(&mut s, Rk::Mono);
        assert!(s.create.project.channels[1].play.mono);
    }

    #[test]
    fn every_knob_of_how_a_channel_plays_turns_and_goes_back() {
        let mut ch = Channel::new("A", Sound::Drum(0));
        let plain = ch.clone();
        for k in KNOBS.iter().chain(&arp::KNOBS) {
            let was = (k.get)(&ch);
            for u in [0.0, 1.0] {
                (k.set)(&mut ch, u);
                assert!(((k.get)(&ch) - u).abs() < 0.01, "{} at {u}", k.name);
                assert!(!(k.text)(&ch).is_empty());
            }
            (k.set)(&mut ch, was);
            assert_eq!(ch, plain, "{} back where it was", k.name);
        }
        let mut s = state(DESK);
        open(&mut s, Page::Play);
        let at = mid(&s, Cr::Rack(Rk::Knob(6)));
        drag(&mut s, at, &[(at.0, at.1 - 50.0)]);
        assert_eq!(s.create.project.channels[s.create.channel].play.gate, 50);
        s.context(at.0, at.1);
        assert_eq!(s.create.project.channels[s.create.channel].play.gate, 0, "held, it goes back");
        paint_at(&mut s, DESK.0, DESK.1);
        for knob in DOCUMENT {
            assert!(
                s.hits.iter().any(|h| h.target == Target::Create(knob_of(s.create.channel, knob))),
                "turned as the document's own"
            );
        }
        // The pitch goes by whole semitones under a finger, and the cents have a knob of their own.
        s.create.project.channels[s.create.channel].pitch = 0.25;
        let r = s.rect_of(Target::Create(knob_of(s.create.channel, CHANNEL_PITCH))).unwrap();
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        drag(&mut s, at, &[(at.0, at.1 - 23.0)]);
        assert_eq!(s.create.project.channels[s.create.channel].pitch, 5.25);
    }

    #[test]
    fn the_root_and_the_range_are_dragged_on_the_keyboard() {
        for size in [DESK, PHONE] {
            let mut s = state(size);
            s.create.channel = 4;
            s.create.rack_open(Page::Play);
            let there = |s: &State| s.rect_of(Target::Create(Cr::Rack(Rk::Keys))).is_some();
            for down in 0..40 {
                s.create.rack.scroll = down as f32 * 20.0;
                paint_at(&mut s, size.0, size.1);
                if there(&s) {
                    break;
                }
            }
            let x = |s: &State, k: u8| look::key_x(s.create.rack.keys, k);
            for (from, to) in [(60, 72), (0, 48), (127, 84)] {
                let (k, y) = (s.create.rack.keys, mid(&s, Cr::Rack(Rk::Keys)).1);
                let (a, b) = (x(&s, from).clamp(k.x + 1.0, k.x + k.w - 1.0), x(&s, to));
                drag(&mut s, (a, y), &[(b, y)]);
                paint_at(&mut s, size.0, size.1);
            }
            let play = s.create.project.channels[4].play;
            assert_eq!((play.root, play.keys), (72, (48, 84)), "{size:?}");
        }
    }

    #[test]
    fn a_layer_channel_takes_the_notes_and_plays_what_is_ticked() {
        let mut s = state(DESK);
        s.create.channel = 1;
        let steps = on(&s, 1);
        open(&mut s, Page::Play);
        rk(&mut s, Rk::NewLayer);
        let p = &s.create.project;
        assert_eq!(
            (s.create.channel, p.channels[1].name.as_str(), p.channels[2].name.as_str()),
            (1, "Snare layers", "Snare")
        );
        assert_eq!((on(&s, 1), on(&s, 2).len()), (steps, 0), "its steps moved over");
        assert_eq!((&p.channels[1].layers[..], p.channels[1].play.own), (&[2][..], false));
        rk(&mut s, Rk::Layer(3));
        rk(&mut s, Rk::Layering(1));
        rk(&mut s, Rk::Own);
        let ch = &s.create.project.channels[1];
        assert_eq!((&ch.layers[..], ch.play.layering, ch.play.own), (&[2, 3][..], Layering::Turns, true));
    }

    #[test]
    fn patterns_are_picked_named_moved_split_and_lengthened_from_their_list() {
        let mut s = state(DESK);
        open(&mut s, Page::Pattern);
        tap(&mut s, DESK, Cr::NewPattern);
        assert_eq!(s.create.pattern, 1);
        rk(&mut s, Rk::Pick(0));
        assert_eq!(s.create.pattern, 0);
        tap(&mut s, DESK, Cr::Rename(Named::Pattern(0)));
        s.type_text("Verse");
        s.key(Key::Enter, Mods::default());
        rk(&mut s, Rk::PatternMove(1));
        assert_eq!((s.create.pattern, s.create.project.patterns[1].name.as_str()), (1, "Verse"));
        rk(&mut s, Rk::Longer(16));
        rk(&mut s, Rk::Longer(1));
        assert_eq!((s.create.project.patterns[1].len, s.create.project.patterns[1].steps[0].len()), (33, 33));
        rk(&mut s, Rk::PatternSplit);
        assert_eq!(s.create.project.patterns.len(), 5, "kick, snare and hat apart");
        s.create.project.patterns[1].notes[4] = vec![Note::new(0, STEP, 40, 90)];
        rk(&mut s, Rk::PatternPitch(1));
        assert_eq!(s.create.project.patterns[1].notes[4][0].pitch, 41);
        assert_eq!(s.create.project.patterns[1].hit(0, 0), Hit::default(), "the kick stays as it is");
        rk(&mut s, Rk::PatternEmpty);
        assert_eq!(s.create.pattern, 0, "the one still empty");
        rk(&mut s, Rk::PatternRemove);
        assert_eq!(s.create.project.patterns.len(), 4);
        let at = mid(&s, Cr::Rack(Rk::Swing));
        drag(&mut s, at, &[(at.0 + 100.0, at.1)]);
        assert_eq!(s.create.project.swing, 0.5);
    }

    #[test]
    fn a_row_with_notes_shows_them_and_opens_the_roll_and_steps_and_notes_swap() {
        let mut s = state(DESK);
        s.create.project.patterns[0].notes[4] = vec![Note::new(0, STEP, 60, 90), Note::new(5 * STEP, STEP, 67, 90)];
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.rect_of(Target::Create(Cr::Step(4, 0))).is_none());
        let at = mid(&s, Cr::Rack(Rk::Notes(4)));
        drag(&mut s, at, &[]);
        assert_eq!((s.create.section, s.create.channel), (PIANO, 4));
        s.create.section = RACK;
        open(&mut s, Page::Steps);
        rk(&mut s, Rk::ToSteps);
        assert_eq!((on(&s, 4), s.create.project.patterns[0].hit(4, 5).pitch), (vec![0, 5], 7));
        rk(&mut s, Rk::ToNotes);
        assert_eq!(s.create.project.patterns[0].notes[4].iter().map(|n| n.pitch).collect::<Vec<_>>(), [60, 67]);
    }

    #[test]
    fn the_rack_works_from_the_keyboard() {
        let mut s = state(DESK);
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        s.create.channel = 0;
        s.create_key(Key::Char('c'), ctrl);
        s.create_key(Key::Down, Mods::default());
        s.create_key(Key::Down, Mods::default());
        s.create_key(Key::Char('v'), ctrl);
        assert_eq!((s.create.channel, on(&s, 2)), (2, vec![0, 4, 8, 12]), "the kick's steps on the hat");
        s.create_key(Key::Right, Mods { shift: true, ..Mods::default() });
        assert_eq!(on(&s, 2), [1, 5, 9, 13]);
        s.create_key(Key::Up, Mods { alt: true, ..Mods::default() });
        assert_eq!((s.create.channel, s.create.project.channels[1].name.as_str()), (1, "Hat"));
        s.create_key(Key::Char('x'), ctrl);
        assert!(on(&s, 1).is_empty());
        s.create_key(Key::Char('m'), Mods::default());
        assert!(s.create.project.channels[1].mute);
        s.create_key(Key::Enter, Mods::default());
        assert_eq!(s.create.rack.sheet, Some(Page::Channel));
        s.create_key(Key::Escape, Mods::default());
        assert_eq!(s.create.rack.sheet, None);
    }

    #[test]
    fn sorting_keeps_the_open_channel_and_unused_ones_go() {
        let mut s = state(DESK);
        s.create.channel = 1;
        open(&mut s, Page::Channel);
        rk(&mut s, Rk::Sort(0));
        let names: Vec<&str> = s.create.project.channels.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Bass", "Clap", "Hat", "Kick", "Snare"]);
        assert_eq!((s.create.channel, on(&s, 4)), (4, vec![4, 12]), "the snare, its steps with it");
        rk(&mut s, Rk::Unused);
        assert_eq!((s.create.project.channels.len(), s.create.channel), (3, 2));
    }

    #[test]
    fn a_sound_picked_after_replace_takes_the_channels_place() {
        let mut s = state(DESK);
        s.create.channel = 1;
        open(&mut s, Page::Channel);
        rk(&mut s, Rk::Replace);
        tap(&mut s, DESK, Cr::Item(5));
        tap(&mut s, DESK, Cr::AddChannel);
        let p = &s.create.project;
        assert_eq!((p.channels.len(), p.channels[1].name.as_str(), &p.channels[1].sound), (5, "Tom", &Sound::Drum(5)));
        assert_eq!(on(&s, 1), [4, 12]);
        tap(&mut s, DESK, Cr::Item(5));
        tap(&mut s, DESK, Cr::AddChannel);
        assert_eq!(s.create.project.channels.len(), 6, "once only");
    }

    #[test]
    fn everything_on_the_sheet_and_in_the_rows_is_a_finger_wide_and_on_the_screen() {
        for size in [PHONE, (800.0, 360.0), DESK] {
            for (_, page) in PAGES {
                let mut s = state(size);
                (s.create.rack.sheet, s.create.rack.graph) = (Some(page), true);
                paint_at(&mut s, size.0, size.1);
                let bad = s.hits.iter().find(|h| {
                    let mine = matches!(h.target, Target::Create(Cr::Rack(t)) if t != Rk::Ground && t != Rk::Bars)
                        || matches!(h.target, Target::Create(Cr::Step(..) | Cr::Channel(_) | Cr::Mute(_)));
                    let r = h.rect;
                    mine && (r.w < TOUCH - 0.5 || r.h < 40.0 || r.x + r.w > size.0 + 0.5 || r.y + r.h > size.1 + 0.5)
                });
                assert!(bad.is_none(), "{size:?} {page:?}: {bad:?}");
            }
        }
    }
}
