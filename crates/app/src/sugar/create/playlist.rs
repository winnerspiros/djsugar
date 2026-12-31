//! The SONG section's hands: seven tools over the clips, chosen one or many, moved, copied, stretched, slipped and
//! cut on the snap picked, by touch, mouse or keys; the ruler's loop and markers, the tempo lane, zooming and panning.

use super::playlist_menu::{Menu, Row};
use super::playlist_more::Mo;
use super::playlist_perf::Perf;
use super::playlist_wave::Waves;
use super::*;
use crate::create::{Point, reframed};

/// What a touch on the song does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Draw,
    Paint,
    Select,
    Slice,
    Slip,
    Mute,
    Erase,
}

/// The tools by name, with the key that picks each.
pub(super) const TOOLS_OF_SONG: [(&str, Tool, char); 7] = [
    ("Draw", Tool::Draw, 'p'),
    ("Paint", Tool::Paint, 'b'),
    ("Select", Tool::Select, 'e'),
    ("Slice", Tool::Slice, 'c'),
    ("Slip", Tool::Slip, 's'),
    ("Mute", Tool::Mute, 't'),
    ("Erase", Tool::Erase, 'd'),
];

/// The song's snaps in ticks; 0 is AUTO (placed on the bar, moved by the finest line drawn), 1 no snap.
pub(super) const SNAPS_OF_SONG: [(&str, u32); 8] = [
    ("Auto", 0),
    ("Bar", u32::MAX),
    ("1/2", PPQ * 2),
    ("1/4", PPQ),
    ("1/8", PPQ / 2),
    ("1/16", STEP),
    ("1/8 T", PPQ / 3),
    ("Off", 1),
];

/// A track's row by default, and the heights offered.
pub(super) const ROWS: [(&str, f32); 4] =
    [("Small tracks", 34.0), ("Tracks", 48.0), ("Tall tracks", 72.0), ("Huge tracks", 112.0)];
const ROW_LOW: f32 = 28.0;
const ROW_HIGH: f32 = 160.0;
/// Points from a clip's edge that pull it, from a handle that take it, and from a point of a line: for a mouse, and
/// for a finger, which hides what it is on.
const EDGE: [f32; 2] = [12.0, 20.0];
const NEAR: [f32; 2] = [16.0, 24.0];
pub(super) const POINT: [f32; 2] = [14.0, 22.0];
/// A clip's title bar, which always moves it.
pub(super) const CLIP_TITLE: f32 = super::style_canvas::CLIP_HEAD;
/// Within this of the song's sides a held clip scrolls it, and how many points a second it goes there.
const SIDE: f32 = 28.0;
const GLIDE: f32 = 520.0;
/// And how many tracks a second it climbs at the top or the foot.
const CLIMB: f32 = 7.0;

/// What the song section adds to a touch: a list opened, one of its rows, a part of a track or a knob.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sg {
    Menu(Menu),
    /// A row of the open list, done as the finger lifts so the list can be dragged.
    Row(u16),
    /// Beside the open list, which shuts it.
    Shut,
    Tool(Tool),
    Snap(u8),
    /// The chosen clips, a track, a marker, the song's time, an arrangement, the view: something done to it.
    Clip(Ct),
    Track(u16, Tr),
    Marker(u16, Mk),
    Time(Tm),
    Arr(Ar),
    Look(Lk),
    /// What the next touch places: a pattern, a sound file picked, automation of a knob, an FX device's cue.
    Pattern(u16),
    Audio,
    Knob(ParamId),
    Cue(u8),
    /// The open automation clip's shape or point.
    Auto(playlist_auto::Au),
    /// Performance mode: when launches take hold, what follows, everything stopped, the take written down.
    Sync(u8),
    Motion(u8),
    StopAll,
    WriteTake,
    /// Automation of the knob touched last, put on the song.
    Automate,
    /// A track's name at the left, and its light.
    Header(u16),
    Light(u16),
    Overview,
    /// A knob of the chosen audio clips, under the song.
    Turn(Kn),
    /// What playlist_more does to the chosen clips.
    More(playlist_more::Mo),
    /// A number typed over the one there.
    Type(Typed),
    /// A point of the tempo lane: the tempo before it kept until it comes, or the point taken away.
    Jump(u16),
    Untempo(u16),
}

/// Done to the chosen clips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ct {
    All,
    Rename,
    Cut,
    Copy,
    Paste,
    Double,
    Delete,
    Mute,
    Group,
    Split,
    SplitHere,
    /// Cut along the box last drawn, what was in it chosen.
    SplitBox,
    /// Its sound file looked for.
    Find,
    Unique,
    Merge,
    /// A clip for each channel its pattern plays, a track each.
    Parts,
    Bounce,
    Stems,
    Open,
    Reverse,
    Fit,
    /// A fitted sound's own tempo set right when it was heard at twice or at half of it.
    Halve,
    Twice,
    Stretch,
    Curve(u8),
    Take(u8),
    Colour(u8),
    /// Its knobs back where they start.
    Plain,
}

/// Done to a track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tr {
    Rename,
    Mute,
    Solo,
    Strip(u8),
    Colour(u8),
    Choose,
    Insert,
    Clone,
    Remove,
    Up,
    Down,
    /// Its height in percent.
    Size(u8),
    /// Its clips left as they are; what is put on it kept to what it holds.
    Lock,
    Content,
    /// Into the group of the track above, or out of it; a group's tracks folded away under its head.
    Under,
    Fold,
}

/// Done to a marker or the section from it to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mk {
    Rename,
    Go,
    Loop,
    Double,
    Earlier,
    Later,
    /// Its clips silent, or heard again.
    Mute,
    /// A point of the tempo lane there, or the next metre from there on.
    Tempo,
    Metre,
    Cut,
    Remove,
}

/// Done to the song's time, over the loop region or at the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tm {
    Insert,
    Delete,
    Double,
    Choose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ar {
    Open(u8),
    Rename,
    Clone,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lk {
    Fit,
    Chosen,
    In,
    Out,
    Row(u8),
    Knobs,
    Crossfade,
    Match,
}

/// The knobs of an audio clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kn {
    Gain,
    Pan,
    Pitch,
    Speed,
}

impl Kn {
    pub(super) const ALL: [Kn; 4] = [Kn::Gain, Kn::Pan, Kn::Pitch, Kn::Speed];

    fn slot(self, c: &mut Clip) -> &mut f32 {
        match self {
            Kn::Gain => &mut c.gain,
            Kn::Pan => &mut c.clip_pan,
            Kn::Pitch => &mut c.pitch,
            Kn::Speed => &mut c.speed,
        }
    }

    fn plain(self) -> f32 {
        if matches!(self, Kn::Gain | Kn::Speed) { 1.0 } else { 0.0 }
    }

    /// The knob's turn, 0 to 1, for a value of it and back: gain to twice, two octaves either way, a quarter of the
    /// speed to four times.
    pub(super) fn unit(self, v: f32) -> f32 {
        match self {
            Kn::Gain => v * 0.5,
            Kn::Pan => v * 0.5 + 0.5,
            Kn::Pitch => v / 48.0 + 0.5,
            Kn::Speed => v.max(0.01).log2() * 0.25 + 0.5,
        }
    }

    fn value(self, u: f32) -> f32 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Kn::Gain => u * 2.0,
            Kn::Pan => u * 2.0 - 1.0,
            Kn::Pitch => (u * 48.0 - 24.0).round(),
            Kn::Speed => ((u * 4.0 - 2.0).exp2() * 100.0).round() / 100.0,
        }
    }

    /// Clip `c`, which was `was`, with the knob at `v`. At another speed it still starts at the same place of its
    /// sound.
    fn put(self, c: &mut Clip, was: &Clip, v: f32) {
        *self.slot(c) = v;
        if self == Kn::Speed && matches!(c.kind, Kind::Audio(_)) {
            let start = f64::from(was.offset_ticks()) * f64::from(was.speed) / f64::from(v.max(0.01));
            c.set_ticks(c.at_ticks(), c.len_ticks(), start.round() as u32);
        }
    }

    pub(super) fn of(self, c: &Clip) -> f32 {
        *self.slot(&mut c.clone())
    }

    pub(super) fn shown(self, c: &Clip) -> (&'static str, String) {
        let v = self.of(c);
        match self {
            Kn::Gain if v < 0.001 => ("Gain", "off".into()),
            Kn::Gain if (v - 1.0).abs() < 0.005 => ("Gain", "0 dB".into()),
            Kn::Gain => ("Gain", format!("{:+.1} dB", 20.0 * v.log10())),
            Kn::Pan if v.abs() < 0.01 => ("Pan", "centre".into()),
            Kn::Pan => ("Pan", format!("{:.0}{}", v.abs() * 100.0, if v < 0.0 { "L" } else { "R" })),
            Kn::Pitch if v == 0.0 => ("Pitch", "0 st".into()),
            Kn::Pitch => ("Pitch", format!("{v:+.0} st")),
            Kn::Speed => ("Speed", format!("{:.0}%", v * 100.0)),
        }
    }
}

/// An arrangement by the song it is of, as the history counts them, and its number there.
pub(super) type Home = (u64, u32);

/// A number typed on the song: where the open automation clip's point is, a point of the tempo lane, a knob of the
/// chosen audio clips.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Typed {
    Point,
    Tempo(u16),
    Knob(Kn),
}

/// Which edge of a clip is pulled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
    Left,
    Right,
}

/// What a finger on the song holds. Places are in ticks and tracks, so the song may scroll under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Hold {
    /// The chosen clips from the tick and track they were taken at, or an edge of them; `on` was chosen before,
    /// `placed` was put down by this touch, `copy` moves copies.
    Clips {
        i: usize,
        tick: i64,
        track: i32,
        edge: Option<Edge>,
        on: bool,
        placed: bool,
        copy: bool,
    },
    /// A fade handle of audio clip `i`, its fade out if `out`, at the length it had.
    Fade {
        i: usize,
        out: bool,
        from: u32,
    },
    /// Points drawn on an automation clip; one of them moved; the line after one bent.
    Draw(usize),
    Point {
        i: usize,
        k: usize,
        from: Point,
        fresh: bool,
    },
    Bend {
        i: usize,
        k: usize,
        from: Point,
    },
    /// A box over the clips, from and to in ticks and tracks.
    Lasso {
        from: (f32, f32),
        to: (f32, f32),
        add: bool,
    },
    /// A cut down the tracks at a tick.
    Slice {
        tick: u32,
        from: i32,
        to: i32,
    },
    /// The same clip painted along a track, from its first.
    Paint {
        i: usize,
    },
    Slip {
        tick: i64,
    },
    /// The song under a finger that landed on nothing chosen, from this far down the tracks and last at this place
    /// across; `tap` when lifting without a move does what a tap there does.
    Pan {
        scroll: f32,
        x: f32,
        tap: bool,
    },
    Mute(bool),
    Erase,
    /// The ruler pressed at a bar, and whether it has been dragged.
    Ruler {
        from: u32,
        moved: bool,
    },
    LoopEnd {
        end: bool,
    },
    Marker {
        i: usize,
        at: u32,
        moved: bool,
    },
    /// A point of the tempo lane as it was taken, and whether this touch put it down.
    Tempo {
        i: usize,
        step: u32,
        bpm: f32,
        fresh: bool,
    },
    /// The tracks, or the open list, scrolled from where they were.
    Rows(f32),
    List(f32, u16),
    Overview,
    Turn(Kn),
}

/// A bounce under way: its file and the gain a clip of it needs, or why there is none.
pub(super) type Bounced = std::sync::Arc<std::sync::Mutex<Option<Result<(std::path::PathBuf, f32), String>>>>;

/// The SONG section's own state.
#[derive(Debug)]
pub struct List {
    pub(super) tool: Tool,
    pub(super) snap: usize,
    /// Alt was held as the touch began: it moves things freely, the snap left as it is.
    loose: bool,
    /// The clip last tapped, and when: tapped again at once it opens.
    tapped_clip: Option<(usize, std::time::Instant)>,
    /// The chosen clips, in order, when there is more than one; `Create::clip` leads them.
    pub(super) sel: Vec<usize>,
    /// The box the chosen clips were chosen with, from and to in ticks, its first and last track, and where each of
    /// them was: once they are elsewhere it is no more.
    boxed: Option<(u32, u32, usize, usize)>,
    boxed_at: Vec<(u32, u32, usize)>,
    /// The chosen clips as they were when taken.
    pub(super) taken: Vec<Clip>,
    pub(super) copied: Vec<Clip>,
    /// The patterns those play, by the place each had: found again by them when it has moved since.
    pub(super) copied_of: HashMap<usize, crate::create::Pattern>,
    /// How many patterns there were then.
    pub(super) copied_among: usize,
    pub(super) hold: Option<Hold>,
    /// Where the finger holding was last, and when the song last scrolled for it.
    pub(super) at: (f32, f32),
    glided: Option<std::time::Instant>,
    /// A track's height as picked, and where each track's top was last drawn, from the view's, with the end of the
    /// last.
    pub(super) row: f32,
    pub(super) tops: Vec<f32>,
    pub(super) stretch: bool,
    /// The section was last drawn with a desktop's room.
    pub(super) roomy: bool,
    /// It was tall enough for the clip's knobs as well.
    pub(super) tall: bool,
    /// The knobs under the song, None for as the screen has room.
    pub(super) knobs: Option<bool>,
    /// Audio clips dropped over each other fade across.
    pub(super) crossfade: bool,
    /// The knob the next automation clip rides, and the one touched last.
    pub(super) target: Option<ParamId>,
    pub(super) touched: Option<ParamId>,
    pub(super) menu: Option<Menu>,
    pub(super) menu_at: (f32, f32),
    pub(super) menu_since: Option<std::time::Instant>,
    pub(super) menu_scroll: f32,
    pub(super) rows: Vec<Row>,
    pub(super) waves: Waves,
    /// What patterns look like in their clips, by place.
    pub(super) looks: HashMap<usize, playlist_draw::Look>,
    pub(super) perf: Perf,
    pub(super) auto: playlist_auto::Hand,
    /// The point last touched of the open automation clip.
    pub(super) point: usize,
    pub(super) rate: usize,
    pub(super) overview: Rect,
    /// The last knob turn's end, for a second tap that puts it back.
    tapped: Option<(Kn, std::time::Instant)>,
    /// The playhead was on the screen at the last frame, so the view goes with it.
    pub(super) follows: bool,
    pub(super) bounce: Option<(Bounced, Vec<Clip>, Clip, Home)>,
    /// Audio is fitted to the tempo and key as it lands; files put down and not yet listened to, with their length
    /// in seconds; a song being split into its stems.
    pub(super) matching: bool,
    pub(super) unmatched: Vec<(PathBuf, f32)>,
    pub(super) stems: Option<playlist_match::Stems>,
    /// The project's sounds made ready before the studio first plays, the files they are from, and when that was
    /// last looked at.
    pub(super) ahead: Option<render::Decoded>,
    pub(super) ahead_of: Vec<PathBuf>,
    pub(super) ahead_at: Option<std::time::Instant>,
    /// Sounds listened to for the hits their clips are chopped on.
    pub(super) hits: Option<playlist_more::Listening>,
    /// The song has been on the screen, at the zoom it opens with there.
    pub(super) seen: bool,
    /// The song gliding on along after a finger let go of it, in points, and when it was last moved on.
    pub(super) pan: crate::listen::motion::Scroll,
    panned: Option<std::time::Instant>,
    /// A search for the project's sounds that are not there, and whether it was asked for.
    pub(super) astray: Option<(bool, std::sync::mpsc::Receiver<crate::create::astray::Astray>)>,
    /// The leading clip's song as Flow read its sections.
    pub(super) form: playlist_more::Form,
    /// The words typed to find an action, and Enter pressed on them.
    pub(super) finder: playlist_more::Finder,
}

impl Default for List {
    fn default() -> Self {
        List {
            tool: Tool::Draw,
            snap: 0,
            loose: false,
            tapped_clip: None,
            sel: Vec::new(),
            boxed: None,
            boxed_at: Vec::new(),
            taken: Vec::new(),
            copied: Vec::new(),
            copied_of: HashMap::new(),
            copied_among: 0,
            hold: None,
            at: (0.0, 0.0),
            glided: None,
            row: 48.0,
            tops: Vec::new(),
            stretch: false,
            roomy: true,
            tall: true,
            knobs: None,
            crossfade: true,
            target: None,
            touched: None,
            menu: None,
            menu_at: (0.0, 0.0),
            menu_since: None,
            menu_scroll: 0.0,
            rows: Vec::new(),
            waves: Waves::default(),
            looks: HashMap::new(),
            perf: Perf::default(),
            auto: playlist_auto::Hand::default(),
            point: 0,
            rate: 2,
            overview: Rect::new(0.0, 0.0, 0.0, 0.0),
            tapped: None,
            follows: false,
            bounce: None,
            matching: true,
            unmatched: Vec::new(),
            stems: None,
            ahead: None,
            ahead_of: Vec::new(),
            ahead_at: None,
            hits: None,
            pan: Default::default(),
            panned: None,
            seen: false,
            astray: None,
            form: None,
            finder: playlist_more::Finder::default(),
        }
    }
}

/// A tempo to the hundredth, as short as it is.
pub(super) fn tempo_text(bpm: f32) -> String {
    format!("{}", (bpm * 100.0).round() / 100.0)
}

/// `v` on the nearest multiple of `snap`.
fn nearest(v: i64, snap: u32) -> i64 {
    let s = i64::from(snap.max(1));
    (v + s / 2).div_euclid(s) * s
}

impl Create {
    /// The chosen clips by place, in order.
    pub(super) fn chosen_clips(&self) -> Vec<usize> {
        if self.list.sel.is_empty() { self.clip.into_iter().collect() } else { self.list.sel.clone() }
    }

    fn is_chosen(&self, i: usize) -> bool {
        self.clip == Some(i) || self.list.sel.contains(&i)
    }

    /// Makes `v` the chosen clips, with every other clip of their groups; `lead` is the one shown.
    pub(super) fn choose(&mut self, mut v: Vec<usize>, lead: Option<usize>) {
        let clips = &self.project.clips;
        let groups: Vec<u32> = v.iter().filter_map(|&i| clips.get(i)).map(|c| c.group).filter(|&g| g > 0).collect();
        if !groups.is_empty() {
            v.extend((0..clips.len()).filter(|&i| groups.contains(&clips[i].group)));
        }
        // Clips of a locked track are left where they are, so nothing chosen can change them.
        v.retain(|&i| clips.get(i).is_some_and(|c| self.free(c.track)));
        v.sort_unstable();
        v.dedup();
        self.clip = lead.filter(|i| v.contains(i)).or(v.first().copied());
        self.list.sel = if v.len() > 1 { v } else { Vec::new() };
        (self.list.point, self.list.boxed) = (0, None);
    }

    /// Where the chosen clips are: start, length and track of each.
    fn chosen_places(&self) -> Vec<(u32, u32, usize)> {
        let clips = &self.project.clips;
        let place = |c: &Clip| (c.at_ticks(), c.len_ticks(), c.track);
        self.chosen_clips().iter().filter_map(|&i| clips.get(i)).map(place).collect()
    }

    /// The box the chosen clips were chosen with, while an edge of it runs through one of them.
    pub(super) fn box_cuts(&self) -> Option<(u32, u32, usize, usize)> {
        let b = self.list.boxed.filter(|_| self.list.boxed_at == self.chosen_places())?;
        let through = |c: &Clip| [b.0, b.1].iter().any(|&t| c.at_ticks() < t && t < c.end_ticks());
        let on = self.chosen_clips();
        on.iter()
            .filter_map(|&i| self.project.clips.get(i))
            .any(|c| (b.2..=b.3).contains(&c.track) && through(c))
            .then_some(b)
    }

    /// Cuts the chosen clips along the box they were chosen with: what was in it is chosen, to be moved, copied or
    /// deleted without the rest.
    pub(super) fn cut_box(&mut self) {
        let Some((a, b, top, low)) = self.box_cuts() else { return };
        let on: Vec<usize> = self.chosen_clips();
        let old = self.project.clips.len();
        for t in [b, a] {
            self.cut_at(t, |i, c| on.contains(&i) && (top..=low).contains(&c.track));
        }
        let clips = &self.project.clips;
        let inside = |i: &usize| {
            let c = &clips[*i];
            (*i >= old || on.contains(i)) && (top..=low).contains(&c.track) && c.at_ticks() >= a && c.end_ticks() <= b
        };
        let v: Vec<usize> = (0..clips.len()).filter(inside).collect();
        // Parts of a group are one of their own, or the rest of it would come along.
        let last = clips.iter().map(|c| c.group).max().unwrap_or(0);
        for &i in &v {
            let c = &mut self.project.clips[i];
            c.group += if c.group > 0 { last } else { 0 };
        }
        self.choose(v, None);
    }

    /// Keeps the song for undo, once a touch, as it first changes it.
    pub(super) fn begin(&mut self) {
        if !self.touch.lane_edit {
            self.edit();
            self.touch.lane_edit = true;
        }
    }

    /// The bar round tick `t`: where it starts and its length, in ticks.
    fn bar_of(&self, t: u32) -> (u32, u32) {
        let step = t / STEP;
        let (n, d) = self.project.sig_at(step);
        let len = u32::from(n) * 16 / u32::from(d.max(1));
        (self.project.bar_start(step) * STEP, len.max(1) * STEP)
    }

    /// The bar `step` is in, where it starts and how long it is in steps, as the metre has it there.
    pub(super) fn bar_steps_at(&self, step: u32) -> (u32, u32) {
        let (from, len) = self.bar_of(step * STEP);
        (from / STEP, (len / STEP).max(1))
    }

    /// The start of a bar nearest `step`.
    pub(super) fn bar_near(&self, step: u32) -> u32 {
        let (from, len) = self.bar_steps_at(step);
        if (step - from) * 2 >= len { from + len } else { from }
    }

    /// The number at `t` as it is typed.
    pub(super) fn song_value(&self, t: Typed) -> Option<String> {
        let c = self.clip.and_then(|i| self.project.clips.get(i));
        match (t, c.map(|c| &c.kind)) {
            (Typed::Point, Some(Kind::Automation { param, points })) => {
                Some(self.knob_at(*param, points.get(self.list.point)?.level)?.0)
            }
            (Typed::Point, _) => None,
            (Typed::Tempo(i), _) => self.project.tempo.get(usize::from(i)).map(|q| tempo_text(q.1)),
            (Typed::Knob(k), _) => {
                let v = k.of(c?);
                Some(match k {
                    Kn::Gain => fxui::db_text(v),
                    Kn::Pan | Kn::Speed => format!("{:.0}", v * 100.0),
                    Kn::Pitch => format!("{v}"),
                })
            }
        }
    }

    /// The number typed for `t` taken, as [`Create::song_value`] shows it.
    pub(super) fn song_typed(&mut self, t: Typed, text: &str) {
        match t {
            Typed::Point => {
                let (Some(i), k) = (self.clip, self.list.point) else { return };
                let Some(Kind::Automation { param, .. }) = self.project.clips.get(i).map(|c| &c.kind) else { return };
                let level = self.knob_read(*param, text);
                if let (Some(level), Some(Kind::Automation { points, .. })) =
                    (level, self.project.clips.get_mut(i).map(|c| &mut c.kind))
                    && let Some(q) = points.get_mut(k)
                {
                    q.level = level;
                }
            }
            Typed::Tempo(i) => {
                if let (Some(v), Some(q)) = (fxui::number(text), self.project.tempo.get_mut(usize::from(i))) {
                    q.1 = v.clamp(40.0, 240.0);
                }
            }
            Typed::Knob(k) => {
                let Some(v) = fxui::number(text) else { return };
                let v = match k {
                    Kn::Gain => 10.0f32.powf(v / 20.0).min(2.0),
                    Kn::Pan => (v / 100.0).clamp(-1.0, 1.0),
                    Kn::Pitch => v.clamp(-24.0, 24.0),
                    Kn::Speed => (v / 100.0).clamp(0.25, 4.0),
                };
                for i in self.chosen_clips() {
                    let c = &mut self.project.clips[i];
                    k.put(c, &c.clone(), v);
                }
            }
        }
    }

    /// The snap things are moved by, in ticks: AUTO is the finest line drawn.
    pub(super) fn move_snap(&self) -> u32 {
        let bar = self.project.bar_steps().max(1) * STEP;
        match SNAPS_OF_SONG[self.list.snap].1 {
            _ if self.list.loose => 1,
            0 if self.song_px >= 14.0 => STEP,
            0 if self.song_px * 4.0 >= 10.0 => (bar / 4).max(1),
            0 | u32::MAX => bar,
            s => s,
        }
    }

    /// Tick `t` down to where a thing placed there starts: its bar on AUTO, else the snap.
    fn placed_at(&self, t: u32) -> u32 {
        let (from, len) = self.bar_of(t);
        match SNAPS_OF_SONG[self.list.snap].1 {
            0 | u32::MAX => from,
            s if s < len => from + (t - from) / s * s,
            _ => from,
        }
    }

    /// The tick and track under a point of the song.
    fn spot(&self, (x, y): (f32, f32)) -> (i64, i32) {
        let g = self.lanes;
        ((g.step_at(x) * STEP as f32) as i64, self.track_at(y).floor() as i32)
    }

    /// The track at height `y` of the screen, with the share of the way down it; past the last, as if more came.
    pub(super) fn track_at(&self, y: f32) -> f32 {
        let (tops, y) = (&self.list.tops, y - self.lanes.r.y);
        let Some((&end, all)) = tops.split_last().filter(|(e, _)| y < **e) else {
            let end = tops.last().copied().unwrap_or(0.0);
            return tops.len().saturating_sub(1) as f32 + (y - end) / self.lanes.row.max(1.0);
        };
        // Folded tracks have no height, so the last to start at or over `y` is the one seen there.
        let i = all.partition_point(|&t| t <= y);
        if i == 0 {
            return if all.first().is_some_and(|&t| y < t) { -1.0 } else { 0.0 };
        }
        let next = tops.get(i).copied().unwrap_or(end);
        (i - 1) as f32 + ((y - all[i - 1]) / (next - all[i - 1]).max(1.0)).clamp(0.0, 0.999)
    }

    /// Where on the screen track `t` starts and how tall it is: nothing for one folded away.
    pub(super) fn track_box(&self, t: usize) -> (f32, f32) {
        let (tops, g) = (&self.list.tops, self.lanes);
        match (tops.get(t), tops.get(t + 1)) {
            (Some(a), Some(b)) => (g.r.y + a, b - a),
            _ => {
                let past = (t + 1).saturating_sub(tops.len()) as f32;
                (g.r.y + tops.last().copied().unwrap_or(0.0) + past * g.row, g.row)
            }
        }
    }

    /// How near a touch must land: what a mouse needs, or a finger.
    pub(super) fn reach(&self, r: [f32; 2]) -> f32 {
        r[usize::from(!self.roll.mouse)]
    }

    /// Whether the clips of track `t` may be changed by hand.
    pub(super) fn free(&self, t: usize) -> bool {
        !self.project.tracks.get(t).is_some_and(|t| t.fixed)
    }

    /// The clip under a point, the one drawn on top first; the chosen one before others.
    pub(super) fn clip_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        let (tick, track) = self.spot((x, y));
        if tick < 0 || track < 0 {
            return None;
        }
        let on = |c: &Clip| {
            let from = i64::from(c.at_ticks());
            c.track == track as usize && tick >= from && tick < from + i64::from(c.len_ticks())
        };
        let clips = &self.project.clips;
        let lead = self.clip.filter(|&i| clips.get(i).is_some_and(on));
        lead.or_else(|| clips.iter().rposition(on))
    }

    /// A clip of what is being placed, at tick `at` of `track`, or of what the track keeps to; None when nothing is
    /// picked for it.
    fn fresh_clip(&self, track: usize, at: u32) -> Option<Clip> {
        let mut c = self.picked_clip(track, at)?;
        // A track that keeps to its content takes the clip it holds most of.
        if self.project.tracks.get(track).is_some_and(|t| t.content)
            && let Some(own) = self.most_of(track)
        {
            c = Clip { launched: false, group: 0, ..own.clone() };
            c.set_ticks(at, own.len_ticks(), own.offset_ticks());
        }
        Some(c)
    }

    fn picked_clip(&self, track: usize, at: u32) -> Option<Clip> {
        let p = &self.project;
        let step = at / STEP;
        let bar = self.bar_of(at).1 / STEP;
        let mut c = match self.place {
            0 => Clip::new(track, step, p.patterns[self.pattern].ticks() / STEP, Kind::Pattern(self.pattern)),
            1 => {
                let (_, path) = self.picked.clone()?;
                let secs = sugar_decode::seconds(&path).unwrap_or(8.0);
                let per = 15.0 / f64::from(p.bpm_at(step as f32).max(20.0));
                Clip::new(track, step, ((secs / per) as u32).max(1), Kind::Audio(path))
            }
            2 => self.automation_clip(track, step, bar * 4),
            _ => Clip::new(track, step, bar, Kind::Cue(self.cue)),
        };
        let (len, off) = (c.len_ticks(), c.offset_ticks());
        c.set_ticks(at, len, off);
        Some(c)
    }

    /// The clip track `t` holds most of.
    fn most_of(&self, t: usize) -> Option<&Clip> {
        let on = || self.project.clips.iter().filter(|c| c.track == t);
        let same = |a: &Clip, b: &Clip| (&a.kind, a.len, a.offset) == (&b.kind, b.len, b.offset);
        // The first of those as many, so it does not change as more of it are put down.
        on().rev().max_by_key(|c| on().filter(|o| same(c, o)).count())
    }

    pub(super) fn lane_press(&mut self, s: &mut State, at: (f32, f32)) {
        let mods = s.wheel_mods;
        self.list.loose = mods.alt;
        let (tick, track) = self.spot(at);
        let found = self.clip_at(at);
        // Under a finger the song moves with it; a tap puts a clip down or chooses one, and a chosen one is moved.
        let mine = found.is_some_and(|i| self.is_chosen(i) && self.free(self.project.clips[i].track));
        // While launching too, as a launch waits for its bar: only one that waits for nothing starts at the touch.
        let moves = match self.launch {
            true => found.is_none() || !self.list.perf.at_once(),
            false => self.list.tool == Tool::Draw && !mine,
        };
        if !self.roll.mouse && moves {
            let tap = !self.list.pan.catch();
            self.list.hold = Some(Hold::Pan { scroll: self.scroll[2], x: at.0, tap });
            return;
        }
        if !self.launch && track >= 0 && !self.free(track as usize) {
            return say(s, format!("{} is locked: its list unlocks it", self.track_name(track as usize)));
        }
        if self.launch {
            if let Some(i) = found {
                self.launch_clip(s, i);
            }
            return;
        }
        match self.list.tool {
            Tool::Erase => {
                self.list.hold = Some(Hold::Erase);
                self.tool_over(at);
            }
            Tool::Mute => {
                let on = found.is_some_and(|i| !self.project.clips[i].mute);
                self.list.hold = Some(Hold::Mute(on));
                self.tool_over(at);
            }
            Tool::Slice => {
                let tick = nearest(tick, self.move_snap()).max(0) as u32;
                self.list.hold = Some(Hold::Slice { tick, from: track, to: track });
            }
            Tool::Select if found.is_none() => self.box_clips(at, mods.shift || mods.ctrl),
            _ => match found {
                Some(i) => self.take_clip(i, at, mods),
                None if mods.ctrl => self.box_clips(at, mods.shift),
                None => self.put_clip(s, at),
            },
        }
    }

    /// Clip `i` was tapped: true when it had been just before as well.
    fn tapped_twice(&mut self, i: usize) -> bool {
        let now = crate::clock::now();
        let last = self.list.tapped_clip.replace((i, now));
        let twice = last.is_some_and(|(k, t)| k == i && now - t < LONG_PRESS);
        if twice {
            self.list.tapped_clip = None;
        }
        twice
    }

    /// Opens what clip `i` plays: its pattern in the roll or the rack, its sound in the editor, a line's shapes.
    fn open_clip(&mut self, s: &mut State, i: usize) {
        self.choose(vec![i], Some(i));
        self.shut_menu();
        match &self.project.clips[i].kind {
            Kind::Pattern(_) => self.press(s, Cr::Song(Sg::Clip(Ct::Open))),
            Kind::Audio(_) => self.press(s, Cr::Edit(edit::Ed::Clip)),
            Kind::Automation { .. } => self.open_menu(Menu::Shape, self.tap),
            Kind::Cue(_) => {}
        }
    }

    /// A finger lifted where it landed, on nothing chosen.
    fn lane_tap(&mut self, s: &mut State, at: (f32, f32)) {
        let (_, track) = self.spot(at);
        if self.launch {
            if let Some(i) = self.clip_at(at) {
                self.launch_clip(s, i);
            }
            return;
        }
        if track >= 0 && !self.free(track as usize) {
            return say(s, format!("{} is locked: its list unlocks it", self.track_name(track as usize)));
        }
        match self.clip_at(at) {
            Some(i) => {
                self.tapped_twice(i);
                self.choose(vec![i], Some(i));
            }
            None => self.put_clip(s, at),
        }
        self.list.hold = None;
    }

    /// The song moved under the finger as far as it went since the last move.
    fn pan_to(&mut self, (x, y): (f32, f32), scroll: f32, last: f32) {
        let px = self.song_px;
        let pan = &mut self.list.pan;
        pan.at = self.song_x * px;
        pan.max = (self.project.song_steps() as f32 * px).max(pan.at);
        pan.drag(x - last);
        self.song_x = (pan.at / px).max(0.0);
        let per = self.list.row / self.lanes.row.max(1.0);
        self.scroll[2] = (scroll - (y - self.tap.1) * per).max(0.0);
    }

    fn box_clips(&mut self, at: (f32, f32), add: bool) {
        let g = self.lanes;
        let from = (g.step_at(at.0) * STEP as f32, self.track_at(at.1));
        if !add {
            self.choose(Vec::new(), None);
        }
        self.list.hold = Some(Hold::Lasso { from, to: from, add });
    }

    /// Puts down what is being placed under the finger, which can carry it on or paint more of it.
    fn put_clip(&mut self, s: &mut State, at: (f32, f32)) {
        let (tick, track) = self.spot(at);
        if track < 0 {
            return;
        }
        if !self.free(track as usize) {
            return;
        }
        let from = self.placed_at(tick.max(0) as u32);
        let Some(c) = self.fresh_clip(track as usize, from) else { return };
        self.begin();
        self.project.clips.push(c);
        let i = self.project.clips.len() - 1;
        self.match_clip(s, i);
        self.choose(vec![i], Some(i));
        self.take_chosen();
        self.list.hold = Some(match self.list.tool {
            Tool::Paint => Hold::Paint { i },
            _ => Hold::Clips { i, tick, track, edge: None, on: false, placed: true, copy: false },
        });
    }

    /// Clip `i` taken: by a handle, an edge, the line drawn in it, or whole with the others chosen.
    fn take_clip(&mut self, i: usize, at: (f32, f32), mods: Mods) {
        let (tick, track) = self.spot(at);
        let g = self.lanes;
        let c = &self.project.clips[i];
        let on = self.is_chosen(i);
        let x_of = |ticks: u32| g.r.x + (ticks as f32 / STEP as f32 - g.x0) * g.px;
        let (x0, x1) = (x_of(c.at_ticks()), x_of(c.at_ticks() + c.len_ticks()));
        let top = self.track_box(c.track).0;
        let (edge_in, near) = (self.reach(EDGE), self.reach(NEAR));
        let title = at.1 - top < CLIP_TITLE + 4.0;
        if self.list.tool == Tool::Select || mods.ctrl {
            let mut v = self.chosen_clips();
            if on && v.len() > 1 && mods.ctrl {
                v.retain(|&k| k != i);
                return self.choose(v, None);
            }
            if !on {
                v.push(i);
                self.choose(v, Some(i));
            }
        } else if self.list.tool == Tool::Slip {
            if !on {
                self.choose(vec![i], Some(i));
            }
            self.list.taken = self.chosen_clips().iter().map(|&k| self.project.clips[k].clone()).collect();
            self.list.hold = Some(Hold::Slip { tick });
            return;
        } else if self.clip == Some(i) && self.list.sel.is_empty() {
            // The one chosen clip's own handles: an audio clip's fades along its title, automation's points.
            if matches!(c.kind, Kind::Audio(_)) && title {
                let (fin, fout) = (x0 + c.fades.0 as f32 * g.px, x1 - c.fades.1 as f32 * g.px);
                let out = (at.0 - fout).abs() < (at.0 - fin).abs();
                if (at.0 - if out { fout } else { fin }).abs() < near {
                    let from = if out { c.fades.1 } else { c.fades.0 };
                    self.list.hold = Some(Hold::Fade { i, out, from });
                    return;
                }
            }
            // A point at the line's top reaches into the title, which else moves the clip.
            if matches!(c.kind, Kind::Automation { .. })
                && (self.point_near(i, at).is_some() || !title && x1 - at.0 >= edge_in)
            {
                return self.line_press(i, at);
            }
        } else if !on {
            self.choose(vec![i], Some(i));
        }
        let edge = match () {
            () if x1 - x0 > 2.0 * edge_in && x1 - at.0 < edge_in => Some(Edge::Right),
            () if x1 - x0 > 3.0 * edge_in && at.0 - x0 < edge_in && !title => Some(Edge::Left),
            () => None,
        };
        self.clip = Some(i);
        self.list.taken = self.chosen_clips().iter().map(|&k| self.project.clips[k].clone()).collect();
        self.list.hold = Some(Hold::Clips { i, tick, track, edge, on, placed: false, copy: mods.shift });
    }

    /// Gives the groups of `copies` numbers of their own, apart from the clips they were copied from.
    pub(super) fn regroup(&self, copies: &mut [Clip]) {
        let top = self.project.clips.iter().map(|c| c.group).max().unwrap_or(0);
        copies.iter_mut().filter(|c| c.group > 0).for_each(|c| c.group += top);
    }

    /// The MUTE and ERASE tools over the clip under the finger.
    fn tool_over(&mut self, at: (f32, f32)) {
        let Some(i) = self.clip_at(at).filter(|&i| self.free(self.project.clips[i].track)) else { return };
        match self.list.hold {
            Some(Hold::Erase) => {
                self.begin();
                self.project.clips.remove(i);
                (self.clip, self.list.sel) = (None, Vec::new());
            }
            Some(Hold::Mute(on)) if self.project.clips[i].mute != on => {
                self.begin();
                self.project.clips[i].mute = on;
            }
            _ => {}
        }
    }

    /// A press on any part of the song that is not a button; true when it was one.
    pub(super) fn song_press(&mut self, s: &mut State, t: Cr) -> bool {
        let at = self.tap;
        self.list.at = at;
        self.list.hold = None;
        if self.list.menu.is_some() && !matches!(t, Cr::Song(Sg::Row(_) | Sg::Menu(_) | Sg::Shut | Sg::Type(_))) {
            self.shut_menu();
        }
        match t {
            Cr::Lane => self.lane_press(s, at),
            Cr::Ruler => self.ruler_press(at),
            Cr::TempoLane => self.tempo_press(),
            Cr::Song(g) => self.song_do(s, g),
            _ => return false,
        }
        true
    }

    fn ruler_press(&mut self, (x, y): (f32, f32)) {
        let g = self.lanes;
        let tick = (g.step_at(x).max(0.0) * STEP as f32) as u32;
        let x_of = |step: u32| g.r.x + (step as f32 - g.x0) * g.px;
        if y - self.ruler.y < CLIP_TITLE
            && let Some(i) = self.project.markers.iter().rposition(|m| (0.0..60.0).contains(&(x - x_of(m.at))))
        {
            let at = self.project.markers[i].at;
            self.list.hold = Some(Hold::Marker { i, at, moved: false });
            return;
        }
        if let Some((a, b)) = self.project.looped {
            let (da, db) = ((x - x_of(a)).abs(), (x - x_of(b)).abs());
            let near = self.reach(NEAR);
            if da.min(db) < near && x_of(b) - x_of(a) > 2.0 * near {
                self.list.hold = Some(Hold::LoopEnd { end: db < da });
                return;
            }
        }
        self.list.hold = Some(Hold::Ruler { from: self.placed_at(tick) / STEP, moved: false });
    }

    /// A touch on the tempo lane takes the point under it, or puts one on the beat at the tempo its height
    /// gives.
    fn tempo_press(&mut self) {
        let (g, (x, y), lane) = (self.lanes, self.tap, self.touch.tempo_lane);
        let reach = self.reach(NEAR);
        let far = |q: &(u32, f32)| ((q.0 as f32 - g.x0) * g.px + g.r.x - x).abs();
        let all = self.project.tempo.iter().enumerate();
        let near = all.filter(|q| far(q.1) < reach).min_by(|a, b| far(a.1).total_cmp(&far(b.1))).map(|q| q.0);
        if near.is_none() {
            self.begin();
        }
        let tempo = &mut self.project.tempo;
        let i = near.unwrap_or_else(|| {
            let step = ((g.step_at(x).max(0.0) / 4.0).round() * 4.0) as u32;
            let i = tempo.partition_point(|q| q.0 < step);
            let bpm = tempo_of(lane, y).round();
            if tempo.get(i).is_some_and(|q| q.0 == step) {
                tempo[i].1 = bpm;
            } else {
                tempo.insert(i, (step, bpm));
            }
            i
        });
        let (step, bpm) = tempo[i];
        self.list.hold = Some(Hold::Tempo { i, step, bpm, fresh: near.is_none() });
    }

    /// The finger holding part of the song at (x, y); false when it holds nothing of it.
    pub(super) fn song_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(hold) = self.list.hold else { return false };
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        self.list.at = (x, y);
        let g = self.lanes;
        let (tick, track) = self.spot((x, y));
        let snap = self.move_snap();
        match hold {
            Hold::Clips { i, tick: t0, track: r0, edge, on, placed, copy } => {
                let far = dx.hypot(dy) >= 6.0;
                if !far && !self.touch.lane_edit {
                    return true;
                }
                if copy && !self.touch.lane_edit {
                    self.begin();
                    let from = self.project.clips.len();
                    let mut copies = self.list.taken.clone();
                    self.regroup(&mut copies);
                    self.list.taken.clone_from(&copies);
                    self.project.clips.extend(copies);
                    let lead = self.chosen_clips().iter().position(|&k| k == i).map_or(from, |k| from + k);
                    self.choose((from..self.project.clips.len()).collect(), Some(lead));
                    let hold = Hold::Clips { i: lead, tick: t0, track: r0, edge, on, placed, copy };
                    self.list.hold = Some(hold);
                }
                // What a touch just put down stays until the finger has truly moved.
                if placed && !far {
                    return true;
                }
                self.begin();
                self.pull(edge, nearest(tick - t0, snap), track - r0, snap);
            }
            Hold::Fade { i, out, from } => {
                self.begin();
                let by = (dx / g.px).round() as i64;
                let Some(c) = self.project.clips.get_mut(i) else { return true };
                let other = if out { c.fades.0 } else { c.fades.1 };
                let v = (i64::from(from) + if out { -by } else { by }).clamp(0, i64::from(c.len - other.min(c.len)));
                if out { c.fades.1 = v as u32 } else { c.fades.0 = v as u32 }
            }
            Hold::Draw(..) | Hold::Point { .. } | Hold::Bend { .. } => self.line_drag(hold, (x, y)),
            Hold::Lasso { from, add, .. } => {
                let to = (g.step_at(x) * STEP as f32, self.track_at(y));
                self.list.hold = Some(Hold::Lasso { from, to, add });
            }
            Hold::Slice { from, .. } => {
                let tick = nearest(tick, snap).max(0) as u32;
                self.list.hold = Some(Hold::Slice { tick, from, to: track });
            }
            Hold::Paint { i } => self.paint_on(i, tick),
            Hold::Slip { tick: t0 } => {
                let by = nearest(t0 - tick, snap);
                self.begin();
                for (k, was) in self.chosen_clips().into_iter().zip(self.list.taken.clone()) {
                    if let Some(c) = self.project.clips.get_mut(k) {
                        let off = (i64::from(was.offset_ticks()) + by).max(0) as u32;
                        c.set_ticks(was.at_ticks(), was.len_ticks(), off);
                    }
                }
            }
            Hold::Pan { scroll, x: last, tap } => {
                if !tap || dx.hypot(dy) >= 6.0 {
                    self.pan_to((x, y), scroll, last);
                    self.list.hold = Some(Hold::Pan { scroll, x, tap: false });
                }
            }
            Hold::Mute(_) | Hold::Erase => self.tool_over((x, y)),
            Hold::Ruler { from, moved } if moved || dx.abs() >= 6.0 => {
                self.begin();
                self.list.hold = Some(Hold::Ruler { from, moved: true });
                // Whole bars from where it was pressed to the finger, both ends' bars with it.
                let at = g.step_at(x).max(0.0) as u32;
                let (low, high) = (from.min(at), from.max(at));
                let ((a, _), (b, len)) = (self.bar_steps_at(low), self.bar_steps_at(high));
                let a = if low == from { from } else { a };
                self.project.looped = Some((a, if high > b || at <= from { b + len } else { b.max(a + 1) }));
            }
            Hold::LoopEnd { end } => {
                self.begin();
                let to = (nearest(tick, snap).max(0) as u32).div_ceil(STEP);
                if let Some((a, b)) = &mut self.project.looped {
                    if end { *b = to.max(*a + 1) } else { *a = to.min(*b - 1) }
                }
            }
            Hold::Marker { i, at, moved } if moved || dx.abs() >= 6.0 => {
                self.begin();
                self.list.hold = Some(Hold::Marker { i, at, moved: true });
                let to = i64::from(self.bar_near((at as f32 + dx / g.px).max(0.0) as u32));
                // It keeps its place among the others, so its number holds while it is moved.
                let m = &mut self.project.markers;
                let lo = i.checked_sub(1).map_or(0, |k| i64::from(m[k].at) + 1);
                let hi = m.get(i + 1).map_or(i64::MAX, |n| i64::from(n.at) - 1);
                if let Some(m) = m.get_mut(i) {
                    m.at = to.clamp(lo, hi.max(lo)) as u32;
                }
            }
            Hold::Marker { .. } | Hold::Ruler { .. } => {}
            Hold::Tempo { i, step, bpm, .. } => {
                if !self.touch.lane_edit && dx.hypot(dy) < 6.0 {
                    return true;
                }
                self.begin();
                let tempo = &mut self.project.tempo;
                let lo = i.checked_sub(1).map_or(0, |k| tempo[k].0 + 1);
                let hi = tempo.get(i + 1).map_or(u32::MAX, |q| q.0 - 1);
                let to = ((step as f32 + dx / g.px) / 4.0).round() * 4.0;
                let per = (TEMPO_HI - TEMPO_LO) / self.touch.tempo_lane.h.max(1.0);
                tempo[i] = ((to.max(0.0) as u32).clamp(lo, hi.max(lo)), (bpm - dy * per).clamp(40.0, 240.0).round());
            }
            Hold::Rows(from) => self.scroll[2] = (from - dy).max(0.0),
            Hold::List(from, _) => self.list.menu_scroll = (from - dy).max(0.0),
            Hold::Overview => self.overview_to(x),
            Hold::Turn(k) => {
                self.begin();
                let by = (dx - dy) / 220.0;
                for (i, was) in self.chosen_clips().into_iter().zip(self.list.taken.clone()) {
                    if let Some(c) = self.project.clips.get_mut(i) {
                        k.put(c, &was, k.value(k.unit(k.of(&was)) + by));
                    }
                }
            }
        }
        true
    }

    /// Moves the taken clips by `by` ticks and `rows` tracks, or pulls an edge of each, from how they were taken.
    fn pull(&mut self, edge: Option<Edge>, by: i64, rows: i32, snap: u32) {
        let taken = std::mem::take(&mut self.list.taken);
        let first = taken.iter().map(Clip::at_ticks).min().unwrap_or(0);
        let top = taken.iter().map(|c| c.track).min().unwrap_or(0) as i32;
        // Together they stop where the first of them would.
        let (by, rows) = if edge.is_none() { (by.max(-i64::from(first)), rows.max(-top)) } else { (by, 0) };
        // Nor onto a locked track.
        let rows = if taken.iter().all(|c| self.free((c.track as i32 + rows) as usize)) { rows } else { 0 };
        for (i, was) in self.chosen_clips().into_iter().zip(&taken) {
            let Some(c) = self.project.clips.get_mut(i) else { continue };
            let (at, len, off) = (i64::from(was.at_ticks()), i64::from(was.len_ticks()), i64::from(was.offset_ticks()));
            *c = was.clone();
            let least = i64::from(snap.min(was.len_ticks())).max(1);
            if let Some(edge) = edge.filter(|_| self.list.stretch && !matches!(was.kind, Kind::Pattern(_))) {
                // Stretched, all of it stays in the clip: a sound goes faster or slower, a line's points move.
                let by = if edge == Edge::Left { by.clamp(-at, len - least) } else { by.max(least - len) };
                let (from, new) = if edge == Edge::Left { (at + by, len - by) } else { (at, len + by) };
                c.set_ticks(from as u32, new as u32, was.offset_ticks());
                if let Kind::Audio(path) = &was.kind {
                    // One no tempo is heard in fills its clip as it is.
                    let fills =
                        was.fit && was.tempo <= 0.0 && matches!(self.list.waves.get(path, true), (Some(_), None));
                    if fills {
                        let start = was.offset_ticks() as f32 * new as f32 / len as f32;
                        c.set_ticks(from as u32, new as u32, start.round() as u32);
                    } else {
                        Kn::Speed.put(c, was, (was.speed * len as f32 / new as f32).clamp(0.25, 4.0));
                    }
                }
                c.fades = (c.fades.0.min(c.len), c.fades.1.min(c.len.saturating_sub(c.fades.0)));
                continue;
            }
            match edge {
                None => {
                    c.track = (was.track as i32 + rows) as usize;
                    c.set_ticks((at + by) as u32, was.len_ticks(), was.offset_ticks());
                }
                Some(Edge::Right) => {
                    let new = (len + by).max(least);
                    c.resize(new as u32);
                }
                Some(Edge::Left) => {
                    // Audio and patterns uncover what was cut off, as far back as they start; a line is held level.
                    let back = if matches!(was.kind, Kind::Audio(_)) { off } else { i64::MAX };
                    let by = by.clamp(-back.min(at), len - least);
                    c.set_ticks((at + by) as u32, (len - by) as u32, was.offset_ticks());
                    if let Kind::Pattern(n) = was.kind {
                        let span = i64::from(self.project.patterns[n].ticks().max(1));
                        c.set_ticks((at + by) as u32, (len - by) as u32, (off + by).rem_euclid(span) as u32);
                    } else if matches!(was.kind, Kind::Audio(_)) {
                        c.set_ticks((at + by) as u32, (len - by) as u32, (off + by) as u32);
                    } else if let Kind::Automation { points, .. } = &mut c.kind {
                        *points = reframed(points, was.len_ticks(), by, (len - by) as u32);
                    }
                }
            }
            c.fades = (c.fades.0.min(c.len), c.fades.1.min(c.len.saturating_sub(c.fades.0)));
        }
        self.list.taken = taken;
    }

    /// PAINT: the clip put down again and again along its track as far as `tick`, never over another.
    fn paint_on(&mut self, i: usize, tick: i64) {
        let Some(c) = self.project.clips.get(i).cloned() else { return };
        let (at, len) = (i64::from(c.at_ticks()), i64::from(c.len_ticks().max(1)));
        let k = (tick - at).div_euclid(len);
        let (lo, hi) = (k.min(0), k.max(0));
        for n in lo..=hi {
            let from = at + n * len;
            let clash = |o: &Clip| {
                let a = i64::from(o.at_ticks());
                o.track == c.track && a < from + len && a + i64::from(o.len_ticks()) > from
            };
            if n == 0 || from < 0 || self.project.clips.iter().any(clash) {
                continue;
            }
            let mut more = c.clone();
            more.set_ticks(from as u32, c.len_ticks(), c.offset_ticks());
            self.project.clips.push(more);
        }
    }

    /// The finger lifted off part of the song at `at`; None when it held nothing of it.
    pub(super) fn song_release(&mut self, s: &mut State, at: (f32, f32)) -> Option<bool> {
        self.list.loose = false;
        let hold = self.list.hold.take()?;
        let still = (at.0 - self.tap.0).hypot(at.1 - self.tap.1) < 6.0;
        match hold {
            Hold::Clips { i, .. } if still && !self.touch.lane_edit && self.tapped_twice(i) => self.open_clip(s, i),
            Hold::Clips { i, on, edge: None, placed: false, .. } if still && !self.touch.lane_edit => {
                if on && self.list.tool == Tool::Select && self.list.sel.len() > 1 {
                    let mut v = self.chosen_clips();
                    v.retain(|&k| k != i);
                    self.choose(v, None);
                } else if on && self.list.sel.len() > 1 {
                    self.choose(vec![i], Some(i));
                } else if on {
                    self.open_menu(Menu::Clip, at);
                }
            }
            Hold::Clips { .. } if self.touch.lane_edit => self.fade_across(),
            Hold::Pan { tap, .. } => {
                self.list.pan.release();
                if tap {
                    self.lane_tap(s, at);
                }
            }
            Hold::Draw(i) => self.line_drawn(i),
            Hold::Point { i, k, fresh: false, .. } if still => {
                self.list.point = k;
                self.clip = Some(i);
                self.open_menu(Menu::Ease, at);
            }
            Hold::Lasso { from, to, add } => {
                let mut v = if add { self.chosen_clips() } else { Vec::new() };
                let (a, b) = (from.0.min(to.0), from.0.max(to.0));
                let (top, low) = (from.1.min(to.1), from.1.max(to.1));
                let hit = |c: &Clip| {
                    let (x, y) = (c.at_ticks() as f32, c.track as f32);
                    x < b && x + c.len_ticks() as f32 > a && y < low && y + 1.0 > top
                };
                v.extend(self.project.clips.iter().enumerate().filter(|(_, c)| hit(c)).map(|(i, _)| i));
                self.choose(v, None);
                let snap = self.move_snap();
                let edge = |t: f32| nearest(t as i64, snap).max(0) as u32;
                let tracks = (top.max(0.0) as usize, (low.ceil() as usize).saturating_sub(1));
                let (from, to) = (edge(a), edge(b));
                let on = !add && to > from;
                self.list.boxed = on.then_some((from, to, tracks.0, tracks.1));
                self.list.boxed_at = self.chosen_places();
            }
            Hold::Slice { tick, from, to } => {
                let tracks = from.min(to).max(0) as usize..=from.max(to).max(0) as usize;
                self.cut_at(tick, |_, c| tracks.contains(&c.track));
            }
            // A tap on the ruler puts where playing starts; on a marker, there, or launches its section.
            Hold::Ruler { from, moved: false } => {
                let x = |m: u32| (m as f32 - self.lanes.x0) * self.lanes.px + self.lanes.r.x;
                let near = self.project.markers.iter().find(|m| (x(m.at) - at.0).abs() < 24.0);
                let to = near.map_or(from, |m| m.at);
                self.go(s, to);
            }
            Hold::Marker { i, moved: false, .. } => self.marker_tap(s, i),
            Hold::Tempo { i, fresh: false, .. } if still && !self.touch.lane_edit => {
                self.open_menu(Menu::Tempo(i as u16), at);
            }
            Hold::List(_, n) if still => self.menu_pick(s, usize::from(n)),
            Hold::Rows(_) if still => {
                let track = self.track_at(at.1).max(0.0) as u16;
                self.open_menu(Menu::Track(track), at);
            }
            Hold::Turn(k) if still => {
                let now = std::time::Instant::now();
                let again = self.list.tapped.is_some_and(|(n, t)| n == k && now - t < LONG_PRESS);
                self.list.tapped = (!again).then_some((k, now));
                if again {
                    self.begin();
                    for i in self.chosen_clips() {
                        let c = &mut self.project.clips[i];
                        k.put(c, &c.clone(), k.plain());
                    }
                }
            }
            _ => {}
        }
        self.clamp();
        Some(true)
    }

    /// A long press or a right click on part of the song: the list of what can be done there; on empty rows a held
    /// finger draws a box and a right click opens what can be placed.
    pub(super) fn song_hold(&mut self, s: &mut State, t: Cr, at: (f32, f32)) {
        match t {
            Cr::Lane if self.launch => {}
            Cr::Lane => {
                let placed = matches!(self.list.hold, Some(Hold::Clips { placed: true, .. } | Hold::Paint { .. }));
                if matches!(self.list.hold, Some(Hold::Point { .. })) {
                    self.list.hold = None;
                    self.open_menu(Menu::Ease, at);
                } else if let Some(Hold::Erase | Hold::Mute(_) | Hold::Slice { .. } | Hold::Lasso { .. }) =
                    self.list.hold
                {
                    // The tool goes on with what it is doing.
                } else if placed || matches!(self.list.hold, Some(Hold::Pan { .. })) && self.clip_at(at).is_none() {
                    self.list.pan = Default::default();
                    self.undo_touch();
                    self.box_clips(at, false);
                } else if let Some(t) = self.clip_at(at).map(|i| self.project.clips[i].track).filter(|&t| !self.free(t))
                {
                    self.undo_touch();
                    say(s, format!("{} is locked: its list unlocks it", self.track_name(t)));
                } else if let Some(i) = self.clip_at(at) {
                    self.undo_touch();
                    if !self.is_chosen(i) {
                        self.choose(vec![i], Some(i));
                    }
                    self.clip = Some(i);
                    self.open_menu(Menu::Clip, at);
                } else {
                    self.open_menu(Menu::Place, at);
                }
            }
            Cr::Ruler => {
                self.undo_touch();
                let g = self.lanes;
                let on =
                    |m: &crate::create::Marker| (0.0..60.0).contains(&(at.0 - g.r.x - (m.at as f32 - g.x0) * g.px));
                let found = self.project.markers.iter().rposition(on);
                self.open_menu(found.map_or(Menu::Time, |i| Menu::Marker(i as u16)), at);
            }
            // Held still a knob's value is typed; one being turned goes on.
            Cr::Song(Sg::Turn(k)) if !self.touch.lane_edit => {
                self.list.hold = None;
                self.rename(s, Named::Song(Typed::Knob(k)));
            }
            Cr::Song(Sg::Header(n) | Sg::Light(n)) => {
                self.undo_touch();
                self.open_menu(Menu::Track(n), at);
            }
            _ => {}
        }
    }

    /// Lets go of what is held and undoes what the touch did so far.
    fn undo_touch(&mut self) {
        // With an edit of the gear's on top of the touch's own, that is not the one to take back.
        if self.touch.lane_edit && !self.midi.edited {
            self.history.undo(&mut self.project);
            (self.clip, self.list.sel) = (None, Vec::new());
        }
        (self.list.hold, self.list.loose, self.touch.lane_edit) = (None, false, false);
        self.clamp();
    }

    /// Cuts in two, at tick `t`, each clip `which` takes that crosses it; the second halves play on from the cut.
    pub(super) fn cut_at(&mut self, t: u32, which: impl Fn(usize, &Clip) -> bool) {
        let crosses = |c: &Clip| c.at_ticks() < t && c.at_ticks() + c.len_ticks() > t;
        let on = |(i, c): &(usize, &Clip)| which(*i, c) && crosses(c) && self.free(c.track);
        let v: Vec<usize> = self.project.clips.iter().enumerate().filter(on).map(|(i, _)| i).collect();
        if v.is_empty() {
            return;
        }
        self.begin();
        self.pin_fills(&v);
        for i in v {
            self.project.cut_clip(i, t);
        }
    }

    /// Audio clips of the chosen ones' tracks that lie over each other fade across where they do.
    fn fade_across(&mut self) {
        if !self.list.crossfade {
            return;
        }
        let mut tracks: Vec<usize> = self.chosen_clips().iter().map(|&i| self.project.clips[i].track).collect();
        tracks.sort_unstable();
        tracks.dedup();
        for t in tracks {
            crossfade(&mut self.project.clips, t);
        }
    }

    /// Moves where playing starts to `step`; while the song plays it goes on from there.
    pub(super) fn go(&mut self, s: &mut State, step: u32) {
        self.cursor = step;
        self.midi.paused = None;
        if self.live.as_ref().is_some_and(Live::playing) && self.what() == What::Song {
            self.play_from(s, self.plan(false));
        }
    }

    /// Zooms the song by `by` keeping the step under `x` where it is.
    pub(super) fn zoom_at(&mut self, x: f32, by: f32) {
        let g = self.lanes;
        let step = g.step_at(x);
        self.song_px = (self.song_px * by).clamp(ZOOM.0, ZOOM.1);
        self.song_x = (step - (x - g.r.x) / self.song_px).max(0.0);
    }

    /// Steps `from` to `to` across the whole view.
    pub(super) fn zoom_to(&mut self, from: f32, to: f32) {
        let w = self.lanes.r.w.max(1.0);
        self.song_px = (w * 0.96 / (to - from).max(1.0)).clamp(ZOOM.0, ZOOM.1);
        self.song_x = (from - w * 0.02 / self.song_px).max(0.0);
    }

    /// The tracks' height by `by`, keeping the one under `y` where it is.
    pub(super) fn row_zoom(&mut self, y: f32, by: f32) {
        let g = self.lanes;
        let track = self.scroll[2] / self.list.row + (y - g.r.y) / self.list.row;
        self.list.row = (self.list.row * by).clamp(ROW_LOW, ROW_HIGH);
        self.scroll[2] = (track * self.list.row - (y - g.r.y)).max(0.0);
    }

    /// The overview strip touched at `x`: the view centred there.
    fn overview_to(&mut self, x: f32) {
        let o = self.list.overview;
        let end = self.song_end();
        let at = ((x - o.x) / o.w.max(1.0)).clamp(0.0, 1.0) * end;
        self.song_x = (at - self.lanes.r.w / self.song_px * 0.5).max(0.0);
    }

    /// The steps the overview shows: the song and a little room after it.
    pub(super) fn song_end(&self) -> f32 {
        self.project.song_steps() as f32 + 4.0 * self.project.bar_steps() as f32
    }

    /// A second finger on the song starts a pinch: what the first one began is taken back.
    pub(super) fn pinch_starts(&mut self) {
        if self.section == PIANO {
            self.touch.pinch = None;
            return self.roll_pinch_starts();
        }
        self.undo_touch();
        self.list.pan = Default::default();
        (self.grab, self.touch.pinch) = (None, None);
    }

    /// Two fingers on the song zoom it by the gap between them, across or, held one over the other, down the
    /// tracks, and move it with their middle; the piano roll takes its own, any other section none.
    pub(crate) fn pinch(&mut self, a: (f32, f32), b: (f32, f32)) -> bool {
        if self.section == PIANO {
            self.roll_pinch(a, b);
        }
        if self.section != SONG {
            return self.section == PIANO;
        }
        let gap = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
        let mid = ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
        let g = self.lanes;
        let at = Pinch {
            down: gap.1 > gap.0,
            gap: gap.0.max(gap.1).max(1.0),
            px: self.song_px,
            row: self.list.row,
            step: g.step_at(mid.0),
            track: self.scroll[2] / self.list.row + (mid.1 - g.r.y) / self.list.row,
        };
        let pin = *self.touch.pinch.get_or_insert(at);
        let by = if pin.down { gap.1 } else { gap.0 }.max(1.0) / pin.gap;
        if pin.down {
            self.list.row = (pin.row * by).clamp(ROW_LOW, ROW_HIGH);
        } else {
            self.song_px = (pin.px * by).clamp(ZOOM.0, ZOOM.1);
        }
        self.song_x = (pin.step - (mid.0 - g.r.x) / self.song_px).max(0.0);
        self.scroll[2] = (pin.track * self.list.row - (mid.1 - g.r.y)).max(0.0);
        true
    }

    /// The wheel over the song: along it, with Shift (or over the tracks' names) down the tracks, with Ctrl a zoom
    /// about the pointer, with Alt the tracks' height; over an open list, down it.
    pub(super) fn song_wheel(&mut self, (x, y): (f32, f32), dy: f32, m: Mods) -> bool {
        if self.section != SONG || self.files || self.bars.more {
            return false;
        }
        let by = if dy > 0.0 { 1.1 } else { 0.9 };
        if self.list.menu.is_some() {
            self.list.menu_scroll = (self.list.menu_scroll - dy).max(0.0);
        } else if !self.bars.areas[2].hit(x, y) {
            return false;
        } else if m.alt {
            self.row_zoom(y, by);
        } else if m.ctrl {
            self.zoom_at(x, by);
        } else if m.shift || x < self.lanes.r.x {
            self.scroll[2] = (self.scroll[2] - dy).max(0.0);
        } else {
            self.song_x = (self.song_x - dy / self.song_px).max(0.0);
        }
        true
    }

    /// The song's keys: a letter picks a tool, Ctrl copies, pastes and groups, Shift and the arrows nudge, with
    /// Alt by the least there is.
    pub(super) fn song_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if self.section != SONG {
            return false;
        }
        let act = match key {
            Key::Escape if self.list.menu.is_some() => {
                self.shut_menu();
                return true;
            }
            Key::Escape if self.clip.is_some() => {
                self.choose(Vec::new(), None);
                return true;
            }
            Key::Left | Key::Right | Key::Up | Key::Down if m.shift && self.clip.is_some() => {
                let snap = if m.alt { 1 } else { i64::from(self.move_snap()) };
                let (by, rows) = match key {
                    Key::Left => (-snap, 0),
                    Key::Right => (snap, 0),
                    Key::Up => (0, -1),
                    _ => (0, 1),
                };
                self.edit();
                self.list.taken = self.chosen_clips().iter().map(|&k| self.project.clips[k].clone()).collect();
                self.pull(None, by, rows, 1);
                return true;
            }
            Key::Left | Key::Right => {
                let bar = self.project.bar_steps().max(1);
                let to = if key == Key::Left { self.cursor.saturating_sub(bar) } else { self.cursor + bar };
                self.go(s, to);
                return true;
            }
            Key::Home => {
                self.song_x = 0.0;
                self.go(s, 0);
                return true;
            }
            Key::PageUp | Key::PageDown => {
                let mid = self.lanes.r.x + self.lanes.r.w * 0.5;
                self.zoom_at(mid, if key == Key::PageUp { 1.25 } else { 0.8 });
                return true;
            }
            Key::End => {
                let end = self.project.song_steps();
                self.go(s, end);
                return true;
            }
            Key::Delete | Key::Backspace if m.shift && self.clip.is_some() => Sg::More(Mo::Close),
            Key::Char(c) if m.ctrl => match c.to_ascii_lowercase() {
                'a' => Sg::Clip(Ct::All),
                'c' => Sg::Clip(Ct::Copy),
                'x' => Sg::Clip(Ct::Cut),
                'v' => Sg::Clip(Ct::Paste),
                'b' | 'd' => Sg::Clip(Ct::Double),
                'g' if m.shift => Sg::Clip(Ct::Merge),
                'g' => Sg::Clip(Ct::Group),
                'u' => Sg::Clip(Ct::Unique),
                'e' => Sg::Clip(Ct::SplitHere),
                'j' => Sg::Clip(Ct::Bounce),
                _ => return false,
            },
            Key::Char('k' | 'K') if m.alt => Sg::More(Mo::Find),
            Key::Char(c) if !m.alt => match c.to_ascii_lowercase() {
                'm' if m.shift => Sg::Clip(Ct::Mute),
                'c' if m.shift => Sg::More(Mo::Alike),
                'i' if m.shift => Sg::More(Mo::Others),
                'q' => Sg::More(Mo::Snap(m.shift)),
                'z' => Sg::Look(if self.clip.is_some() { Lk::Chosen } else { Lk::Fit }),
                c => match TOOLS_OF_SONG.iter().find(|t| t.2 == c) {
                    Some(t) => Sg::Tool(t.1),
                    None => return false,
                },
            },
            _ => return false,
        };
        self.press(s, Cr::Song(act));
        true
    }

    /// Each frame: waveforms read, the view with the playhead, the song scrolled for a clip held at its side, knob
    /// moves taken down, the launcher's timeline laid on, a bounce done.
    pub(super) fn song_tick(&mut self, s: &mut State) {
        self.list.waves.collect();
        self.auto_tick();
        if let Some(at) = self.playhead().filter(|_| self.what() == What::Launched) {
            self.list.perf.tick(&mut self.project, at);
        }
        self.bounced(s);
        self.match_tick(s);
        self.stems_tick(s);
        self.astray_tick(s);
        self.more_tick(s);
        self.ahead_tick();
        // Shown beside another view it goes with the playhead as well.
        if !self.shows(SONG) {
            return;
        }
        let last = self.list.panned.replace(std::time::Instant::now());
        if self.list.pan.moving() {
            self.list.pan.step(last.map_or(0.0, |t| crate::clock::since(t, 0.05)));
            self.song_x = (self.list.pan.at / self.song_px).max(0.0);
        }
        if let Some(at) = self.playhead().filter(|_| self.what() == What::Song) {
            let shown = self.lanes.r.w / self.song_px;
            let seen = (self.song_x..self.song_x + shown).contains(&at);
            if !seen && self.list.follows && self.list.hold.is_none() && self.touch.pinch.is_none() {
                self.song_x = (at - shown * 0.05).max(0.0);
            }
            self.list.follows = seen || self.list.follows && self.list.hold.is_none();
        } else {
            self.list.follows = true;
        }
        self.glide();
    }

    fn glide(&mut self) {
        let held = matches!(self.list.hold, Some(Hold::Clips { .. } | Hold::Paint { .. } | Hold::Lasso { .. }));
        let (at, g) = (self.list.at, self.lanes);
        let across = match at.0 {
            x if x > g.r.x + g.r.w - SIDE => 1.0,
            x if x < g.r.x + SIDE && self.song_x > 0.0 => -1.0,
            _ => 0.0,
        };
        let down = match at.1 {
            _ if matches!(self.list.hold, Some(Hold::Paint { .. })) => 0.0,
            y if y > g.r.y + g.r.h - SIDE * 0.5 => 1.0,
            y if y < g.r.y + SIDE * 0.25 && self.scroll[2] > 0.0 => -1.0,
            _ => 0.0,
        };
        // Only once the finger has moved: a clip taken at the side stays where it is.
        let across = if (at.0 - self.tap.0).abs() >= 6.0 { across } else { 0.0 };
        let down = if (at.1 - self.tap.1).abs() >= 6.0 { down } else { 0.0 };
        if !held || across == 0.0 && down == 0.0 {
            self.list.glided = None;
            return;
        }
        let now = crate::clock::now();
        let dt = self.list.glided.map_or(0.0, |t| (now - t).as_secs_f32().min(0.05));
        self.list.glided = Some(now);
        self.song_x = (self.song_x + across * GLIDE * dt / self.song_px).max(0.0);
        self.scroll[2] = (self.scroll[2] + down * CLIMB * self.list.row * dt).max(0.0);
        self.lanes.x0 = self.song_x;
        self.song_drag(at.0, at.1);
    }

    /// Where tick `t` of the song is, in words: its bar, with the beat and the step where it is not on them.
    pub(super) fn place_words(&self, t: u32) -> String {
        let step = t / STEP;
        let from = self.project.bar_start(step);
        let bar = self.project.beats(0, i64::from(from) + 1).iter().filter(|b| b.1).count();
        let beat = 16 / u32::from(self.project.sig_at(step).1.max(1)).min(16);
        let (beats, steps) = ((step - from) / beat, (step - from) % beat);
        match (beats, steps, t % STEP) {
            (0, 0, 0) => format!("Bar {bar}"),
            (b, 0, 0) => format!("Bar {bar}.{}", b + 1),
            (b, s, over) => format!("Bar {bar}.{}.{}{}", b + 1, s + 1, if over > 0 { "+" } else { "" }),
        }
    }

    /// `t` ticks in words: whole bars, else beats.
    pub(super) fn length_words(&self, t: u32) -> String {
        let bar = self.project.bar_steps().max(1) * STEP;
        let (n, what) = match t.is_multiple_of(bar) && t > 0 {
            true => (t as f32 / bar as f32, "bar"),
            false => ((t as f32 / PPQ as f32 * 100.0).round() / 100.0, "beat"),
        };
        format!("{n} {what}{}", if n == 1.0 { "" } else { "s" })
    }

    /// What the drag under way comes to, for the bubble by the finger that does it.
    pub(super) fn hold_words(&self) -> Option<String> {
        let clips = &self.project.clips;
        let points = |i: usize| match &clips.get(i)?.kind {
            Kind::Automation { param, points } => Some((*param, points)),
            _ => None,
        };
        Some(
            match self
                .list
                .hold
                .filter(|_| self.touch.lane_edit || matches!(self.list.hold, Some(Hold::Slice { .. })))?
            {
                Hold::Clips { i, edge, .. } => {
                    let c = clips.get(i)?;
                    match edge {
                        None => self.place_words(c.at_ticks()),
                        Some(_) if self.list.stretch && matches!(c.kind, Kind::Audio(_)) => {
                            format!("{}, {:.0}% speed", self.length_words(c.len_ticks()), c.speed * 100.0)
                        }
                        Some(_) => self.length_words(c.len_ticks()),
                    }
                }
                Hold::Fade { i, out, .. } => {
                    let c = clips.get(i)?;
                    let (what, t) = if out { ("Out over", c.fades.1) } else { ("In over", c.fades.0) };
                    format!("{what} {}", self.length_words(t * STEP))
                }
                Hold::Point { i, k, .. } => {
                    let (param, v) = points(i)?;
                    let (text, unit) = self.knob_at(param, v.get(k)?.level)?;
                    format!("{text}{unit}")
                }
                Hold::Draw(i) => {
                    let (param, v) = points(i)?;
                    let (text, unit) = self.knob_at(param, v.get(self.list.point)?.level)?;
                    format!("{text}{unit}")
                }
                Hold::Slip { .. } => {
                    let c = clips.get(self.clip?)?;
                    format!("From {} in", self.length_words(c.offset_ticks()))
                }
                Hold::Slice { tick, .. } => self.place_words(tick),
                Hold::Ruler { moved: true, .. } | Hold::LoopEnd { .. } => {
                    let (a, b) = self.project.looped?;
                    format!("{}, {}", self.place_words(a * STEP), self.length_words((b - a) * STEP))
                }
                Hold::Marker { i, .. } => self.place_words(self.project.markers.get(i)?.at * STEP),
                Hold::Tempo { i, .. } => {
                    let &(at, bpm) = self.project.tempo.get(i)?;
                    format!("{bpm:.0} BPM, {}", self.place_words(at * STEP).to_lowercase())
                }
                _ => return None,
            },
        )
    }

    /// A sound dropped on the song at `at`: an audio clip there, on the snap.
    pub(super) fn drop_audio(&mut self, s: &mut State, name: &str, path: PathBuf, at: (f32, f32)) {
        let (from, track) = self.drop_spot(at);
        self.put_audio(s, name, path, track, from);
    }

    /// The tick and track a sound let go at a point of the song goes to.
    pub(super) fn drop_spot(&self, at: (f32, f32)) -> (u32, usize) {
        let (tick, track) = self.spot(at);
        (self.placed_at(tick.max(0) as u32), track.max(0) as usize)
    }

    /// A sound put on the song at the cursor, on the first track with nothing over it or after it.
    pub(super) fn audio_at_cursor(&mut self, s: &mut State, name: &str, path: PathBuf) {
        let track = self.free_track(self.cursor, u32::MAX / 2);
        self.put_audio(s, name, path, track, self.cursor * STEP);
    }

    fn put_audio(&mut self, s: &mut State, name: &str, path: PathBuf, track: usize, at: u32) {
        if !self.free(track) {
            return say(s, format!("{} is locked: its list unlocks it", self.track_name(track)));
        }
        (self.picked, self.place) = (Some((name.to_owned(), path)), 1);
        let Some(c) = self.picked_clip(track, at) else { return };
        self.edit();
        self.project.clips.push(c);
        let i = self.project.clips.len() - 1;
        self.match_clip(s, i);
        self.choose(vec![i], Some(i));
        self.show_clip(i);
    }
}

/// The least and most points a step takes.
pub(super) const ZOOM: (f32, f32) = (0.25, 96.0);

/// Fades the audio clips of `track` across wherever one lies over the end of another.
pub(super) fn crossfade(clips: &mut [Clip], track: usize) {
    let mut row: Vec<usize> =
        (0..clips.len()).filter(|&i| clips[i].track == track && matches!(clips[i].kind, Kind::Audio(_))).collect();
    row.sort_by_key(|&i| clips[i].at);
    for w in row.windows(2) {
        let (a, b) = (clips[w[0]].clone(), &mut clips[w[1]]);
        let over = (a.at + a.len).saturating_sub(b.at);
        if over == 0 || b.at + b.len <= a.at + a.len || b.at == a.at {
            continue;
        }
        b.fades.0 = over.min(b.len - b.fades.1.min(b.len));
        let a = &mut clips[w[0]];
        a.fades.1 = over.min(a.len - a.fades.0.min(a.len));
    }
}
