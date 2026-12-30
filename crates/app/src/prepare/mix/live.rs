//! A ready mix used live, two ways. [`Player`] streams the render to any callback size, sample for sample the
//! export's; [`plan`] lays the mix onto the app's decks as loads, starts and control lanes, so a DJ can take over a
//! deck mid-mix, a hand on a control ending its lane as it does for Flow.

use djsugar_engine::automation::{MAX_POINTS, Shape as Curve};
use djsugar_engine::{AVAILABLE_EFFECTS, eq_group};

use super::check::{Songs, clip_bars, source_seconds};
use super::render::{BLOCK, Renderer};
use super::{Clip, Control, Cue, Effect, EffectClip, Hook, Mix, Play, Point, SampleClip, Shape, Side, SongClip};

/// The render pulled by an audio callback: always made in the renderer's own blocks, so any callback size hears
/// the same samples an export writes.
#[derive(Debug)]
pub struct Player<'a> {
    render: Renderer<'a>,
    held: Vec<[f32; 2]>,
    at: usize,
    playing: bool,
}

impl<'a> Player<'a> {
    pub fn new(mix: &Mix, songs: &'a dyn Songs, bar: f64) -> Self {
        Player { render: Renderer::new(mix, songs, bar, None), held: Vec::new(), at: 0, playing: true }
    }

    /// The next `out.len()` frames; false once the mix has ended.
    pub fn fill(&mut self, out: &mut [[f32; 2]]) -> bool {
        let mut done = 0;
        while done < out.len() {
            if self.at == self.held.len() {
                self.held.resize(BLOCK, [0.0; 2]);
                self.playing = self.render.next(&mut self.held);
                self.at = 0;
            }
            let n = (self.held.len() - self.at).min(out.len() - done);
            out[done..done + n].copy_from_slice(&self.held[self.at..self.at + n]);
            (done, self.at) = (done + n, self.at + n);
        }
        self.playing
    }

    /// The mix bar now heard.
    pub fn bar(&self) -> f64 {
        let m = self.render.mix();
        let frame = self.render.frame() - (self.held.len() - self.at) as i64;
        m.bar_at(frame as f64 / f64::from(m.rate))
    }

    /// The hooks from `from` up to the bar now heard, for the lights and the video to take.
    pub fn hooks_since(&self, from: f64) -> Vec<Hook> {
        let now = self.bar();
        self.render.mix().hooks.iter().filter(|h| h.bar >= from && h.bar < now).cloned().collect()
    }
}

/// The decks a plan plays on.
pub const DECKS: usize = 4;
/// The unit playing the mix's master effects.
const MASTER_UNIT: usize = djsugar_engine::BEAT_FX_UNIT;

/// A thing done to a deck or the mixer at a mix bar.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Loads the song, cued at this second of its file, its key and tempo matched or not.
    Load {
        path: String,
        artist: String,
        title: String,
        at: f64,
        matched: bool,
        key_lock: bool,
    },
    Start,
    Stop,
    /// The deck to this tempo (the mix's), from here on.
    Tempo(f64),
    /// The deck's play head to this second of its file.
    Seek(f64),
    /// A control set at once.
    Set {
        group: String,
        item: String,
        value: f64,
    },
    /// A control moved along points in mix bars, at most the engine's points to a lane.
    Lane {
        group: String,
        item: String,
        points: Vec<(f64, f64, Curve)>,
    },
    /// A sample played, as its clip says.
    Sample(SampleClip),
    /// A hook for the lights or the video.
    Hook(Cue, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub bar: f64,
    /// The deck, or none for the mixer, the master effects, samples and hooks.
    pub deck: Option<usize>,
    pub what: Do,
}

fn curve(s: Shape) -> Curve {
    match s {
        Shape::Step => Curve::Hold,
        Shape::Line => Curve::Linear,
        Shape::Curve => Curve::Exp,
    }
}

/// A line of the clip (clip bars) as lanes in mix bars, each of at most the engine's points, `f` mapping values.
fn lanes(at: f64, points: &[Point], group: &str, item: &str, f: impl Fn(f32) -> f64) -> Vec<(f64, Do)> {
    points
        .chunks(MAX_POINTS)
        .map(|c| {
            let pts = c.iter().map(|p| (at + p.bar, f(p.value), curve(p.shape))).collect();
            (at + c[0].bar, Do::Lane { group: group.into(), item: item.into(), points: pts })
        })
        .collect()
}

fn set(group: &str, item: &str, value: f64) -> Do {
    Do::Set { group: group.into(), item: item.into(), value }
}

/// The engine's own effect a mix effect plays as.
pub fn unit_effect(e: Effect) -> Option<usize> {
    let name = match e {
        Effect::Unit(n) => return (usize::from(n) < AVAILABLE_EFFECTS.len()).then_some(usize::from(n)),
        Effect::Echo => "Echo",
        Effect::EchoOut => "Echo Out",
        Effect::Filter => "Filter",
        Effect::Noise => "Noise",
        Effect::Roll => "Roll",
        Effect::Brake => "Brake",
        Effect::Gate => "Gate",
    };
    AVAILABLE_EFFECTS.iter().position(|n| *n == name)
}

/// An effect clip on unit `unit`, slot `slot`, routed to `route` (`[ChannelN]` or `[Master]`).
fn effect_steps(e: &EffectClip, unit: usize, slot: usize, route: &str) -> Vec<(f64, Do)> {
    let Some(n) = unit_effect(e.effect) else { return Vec::new() };
    let ug = djsugar_engine::effect_unit_group(unit);
    let sg = djsugar_engine::effect_group(unit, slot);
    let mut out = vec![
        (e.at, set(&sg, "loaded_effect", n as f64 + 1.0)),
        (e.at, set(&ug, &format!("group_{route}_enable"), 1.0)),
        (e.at, set(&sg, "beats", f64::from(e.beats).clamp(0.0, 4.0))),
        (e.at, set(&sg, "enabled", 1.0)),
        (e.at + e.bars, set(&sg, "enabled", 0.0)),
    ];
    let amount =
        if e.amount.is_empty() { vec![Point { bar: 0.0, value: 0.5, shape: Shape::Step }] } else { e.amount.clone() };
    out.extend(lanes(e.at, &amount, &sg, "meta", f64::from));
    for (k, p) in e.params.iter().enumerate() {
        out.extend(lanes(e.at, p, &sg, &format!("parameter{}", k + 1), f64::from));
    }
    for (b, p) in ["band_low", "band_mid", "band_high"].iter().zip(&e.bands) {
        out.extend(lanes(e.at, p, &ug, b, f64::from));
    }
    out
}

/// What a song clip does on deck `d`, in mix bars.
fn song_steps(mix: &Mix, c: &SongClip, lane: usize, d: usize, songs: &dyn Songs) -> Vec<(f64, Do)> {
    let map = songs.map(&c.path);
    let (from, _) = source_seconds(c, map.as_deref());
    let len = clip_bars(mix, c, map.as_deref());
    let g = djsugar_engine::deck_group(d);
    let lead = (c.at - 1.0).max(0.0);
    let db = |x: f32| f64::from(10f32.powf(x / 20.0));
    let mut out = vec![
        (
            lead,
            Do::Load {
                path: c.path.clone(),
                artist: c.artist.clone(),
                title: c.title.clone(),
                at: from,
                matched: c.matched,
                key_lock: c.key_lock,
            },
        ),
        (lead, set(&g, "pregain", db(c.gain_db))),
        (
            lead,
            set(
                &g,
                "orientation",
                match mix.side(lane) {
                    Side::A => 0.0,
                    Side::Thru => 1.0,
                    Side::B => 2.0,
                },
            ),
        ),
        (lead, set(&g, "pitch_adjust", f64::from(c.shift))),
        (c.at, Do::Start),
        (c.at + len, Do::Stop),
    ];
    if c.matched {
        out.push((c.at, Do::Tempo(mix.bpm_at(c.at))));
        out.extend(
            mix.tempo
                .iter()
                .filter(|p| p.bar > c.at && p.bar < c.at + len)
                .map(|p| (p.bar, Do::Tempo(f64::from(p.value)))),
        );
    }
    // The fader carries the fades as lines, under the clip's own fader line.
    let mut fader = vec![Point { bar: 0.0, value: if c.fade_in.bars > 0.0 { 0.0 } else { 1.0 }, shape: Shape::Line }];
    if c.fade_in.bars > 0.0 {
        fader.push(Point { bar: c.fade_in.bars, value: 1.0, shape: Shape::Line });
    }
    if c.fade_out.bars > 0.0 {
        fader.push(Point { bar: (len - c.fade_out.bars).max(0.0), value: 1.0, shape: Shape::Line });
        fader.push(Point { bar: len, value: 0.0, shape: Shape::Step });
    }
    let volume = c.autos.iter().find(|a| a.control == Control::Volume).map(|a| a.points.as_slice()).unwrap_or(&[]);
    for p in volume {
        let k = fader.partition_point(|q| q.bar <= p.bar);
        fader.insert(k, *p);
    }
    for p in &mut fader {
        p.value *= c.auto(Control::Volume, p.bar).clamp(0.0, 1.0);
    }
    out.extend(lanes(c.at, &fader, &g, "volume", f64::from));
    for (k, eq) in c.eq.iter().enumerate() {
        out.extend(lanes(c.at, eq, &eq_group(d), &format!("parameter{}", k + 1), db));
    }
    out.extend(lanes(c.at, &c.filter, &djsugar_engine::quick_effect_group(d), "super1", |v| f64::from(v) * 0.5 + 0.5));
    for a in &c.autos {
        out.extend(match a.control {
            Control::Volume => Vec::new(),
            Control::Kill(b) => lanes(c.at, &a.points, &eq_group(d), &format!("button_parameter{}", b + 1), |v| {
                f64::from(u8::from(v > 0.5))
            }),
            Control::Stem(s) => {
                lanes(c.at, &a.points, &djsugar_engine::stem_group(d, usize::from(s)), "volume", f64::from)
            }
            Control::Pitch => lanes(c.at, &a.points, &g, "pitch_adjust", |v| f64::from(v) + f64::from(c.shift)),
        });
    }
    let beat = 0.25;
    for a in &c.actions {
        let at = c.at + a.bar;
        match a.play {
            Play::Jump { cue: Some(n), .. } => out.push((at, set(&g, &format!("hotcue_{}_goto", n + 1), 1.0))),
            Play::Jump { to, cue: None } => out.push((at, Do::Seek(to))),
            Play::Loop { beats, bars } => {
                out.push((at, set(&g, "beatloop_size", f64::from(beats))));
                out.push((at, set(&g, "beatloop_activate", 1.0)));
                out.push((at + bars, set(&g, "reloop_toggle", 1.0)));
            }
            Play::Roll { beats, bars } => {
                out.push((at, set(&g, "beatloop_size", f64::from(beats))));
                out.push((at, set(&g, "beatlooproll_activate", 1.0)));
                out.push((at + bars, set(&g, "beatlooproll_activate", 0.0)));
            }
            Play::Scratch { bars } => {
                let n = ((bars / beat * 2.0).round() as usize).max(2);
                let wiggle: Vec<Point> = (0..=n)
                    .map(|k| Point {
                        bar: k as f64 * beat / 2.0,
                        value: if k % 2 == 0 { 1.5 } else { -1.5 },
                        shape: Shape::Line,
                    })
                    .collect();
                out.push((at, set(&g, "scratch2_enable", 1.0)));
                out.extend(lanes(at, &wiggle, &g, "scratch2", f64::from));
                out.push((at + bars, set(&g, "scratch2_enable", 0.0)));
            }
            Play::Backspin { .. } => out.push((at, set(&g, "spinback", 1.0))),
            Play::Brake { .. } => out.push((at, set(&g, "brake", 1.0))),
        }
    }
    out
}

/// The mix as steps on the decks and the mixer, in bar order: each song clip on a deck free by then (the lane's
/// own deck when it can), its lane's effects on the deck's unit, the master's on the beat effects unit. Clips no
/// deck is free for are named in the second part.
pub fn plan(mix: &Mix, songs: &dyn Songs) -> (Vec<Step>, Vec<String>) {
    let mut clips: Vec<(usize, &SongClip)> = Vec::new();
    for (li, l) in mix.lanes.iter().enumerate().filter(|(_, l)| !l.mute) {
        clips.extend(l.clips.iter().filter_map(|c| if let Clip::Song(s) = c { Some((li, s)) } else { None }));
    }
    clips.sort_by(|a, b| a.1.at.total_cmp(&b.1.at));
    let mut free = [0.0f64; DECKS];
    let mut steps = Vec::new();
    let mut left = Vec::new();
    // Which deck each lane's song clips played on, for its effects.
    let mut lane_deck: Vec<Option<usize>> = vec![None; mix.lanes.len()];
    for (li, c) in clips {
        let lead = (c.at - 1.0).max(0.0);
        let own = li % DECKS;
        let Some(d) = std::iter::once(own).chain(0..DECKS).find(|&d| free[d] <= lead) else {
            left.push(format!("no deck is free for {} at bar {:.0}", c.title, c.at + 1.0));
            continue;
        };
        free[d] = c.at + clip_bars(mix, c, songs.map(&c.path).as_deref());
        lane_deck[li] = lane_deck[li].or(Some(d));
        steps.extend(song_steps(mix, c, li, d, songs).into_iter().map(|(bar, what)| Step { bar, deck: Some(d), what }));
    }
    steps.extend(
        lanes(0.0, &mix.crossfader, "[Master]", "crossfader", f64::from).into_iter().map(|(bar, what)| Step {
            bar,
            deck: None,
            what,
        }),
    );
    for (li, l) in mix.lanes.iter().enumerate().filter(|(_, l)| !l.mute) {
        let d = lane_deck[li].unwrap_or(li % DECKS);
        let route = djsugar_engine::deck_group(d);
        let effects = l.clips.iter().filter_map(|c| if let Clip::Effect(e) = c { Some(e) } else { None });
        for (k, e) in effects.enumerate() {
            let slot = k % djsugar_engine::EFFECTS_PER_UNIT;
            steps.extend(effect_steps(e, d, slot, &route).into_iter().map(|(bar, what)| Step {
                bar,
                deck: Some(d),
                what,
            }));
        }
        for c in &l.clips {
            if let Clip::Sample(s) = c {
                steps.push(Step { bar: s.at, deck: None, what: Do::Sample(s.clone()) });
            }
        }
    }
    for (k, e) in mix.master.iter().enumerate() {
        let slot = k % djsugar_engine::EFFECTS_PER_UNIT;
        steps.extend(effect_steps(e, MASTER_UNIT, slot, "[Master]").into_iter().map(|(bar, what)| Step {
            bar,
            deck: None,
            what,
        }));
    }
    steps.extend(mix.hooks.iter().map(|h| Step { bar: h.bar, deck: None, what: Do::Hook(h.cue, h.name.clone()) }));
    steps.sort_by(|a, b| a.bar.total_cmp(&b.bar));
    (steps, left)
}

/// The controls whose lanes a hand takes back on `deck` (the mixer's for none) at `bar`: those the plan still
/// moves there. Clearing them leaves the deck to the DJ; the rest of the plan plays on.
pub fn take_over(steps: &[Step], deck: Option<usize>, bar: f64) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for s in steps.iter().filter(|s| s.deck == deck) {
        if let Do::Lane { group, item, points } = &s.what
            && points.last().is_some_and(|p| p.0 > bar)
            && !out.iter().any(|(g, i)| g == group && i == item)
        {
            out.push((group.clone(), item.clone()));
        }
    }
    out
}

/// The steps still to come for the decks other than `deck` once a DJ took it over at `bar`.
pub fn without(steps: &[Step], deck: usize, bar: f64) -> Vec<Step> {
    steps.iter().filter(|s| s.bar >= bar && s.deck != Some(deck)).cloned().collect()
}
