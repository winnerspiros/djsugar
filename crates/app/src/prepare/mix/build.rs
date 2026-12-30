//! Builds mixes automatically, each an ordinary project to edit after: a ready mix from a set, mashups of songs
//! by their maps, partners for a mashup over the library, and small edits. Deterministic, reasons in words.

use djsugar_engine::key::Key;
use djsugar_engine::phrases::PhraseKind;
use djsugar_engine::songmap::{SOFT_VOICE, SongMap};

use super::{ALL, MUSIC, VOCALS};
use super::{Auto, Clip, Control, Fade, FadeShape, Lane, Marker, Mix, Move, Point, Shape, SongClip, Span};
use crate::prepare::chem::{self, Curves, Join, LANES, Lane as Way, POINTS, Style, Tempo};
use crate::prepare::set::{Pick, Set};

/// The loudness songs are brought to before the export's own target.
const LEVEL_LUFS: f32 = -12.0;
/// The most a song's tempo is stretched to fit a mashup, as a share.
pub const MOST_STRETCH: f32 = 0.08;
/// A bass cut, in dB, for the song giving way in a bass swap.
const BASS_OUT_DB: f32 = -26.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
    Whole,
    /// From the start through the first chorus or drop and eight bars on, by the map.
    Strongest,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetOptions {
    pub length: Length,
    /// 0 plays it safe; 1 adds filter sweeps, risers and key shifts.
    pub adventurous: f32,
    pub seed: u64,
}

impl Default for SetOptions {
    fn default() -> Self {
        SetOptions { length: Length::Whole, adventurous: 0.3, seed: 1 }
    }
}

fn level(m: &SongMap) -> f32 {
    m.loudness.map_or(0.0, |l| (LEVEL_LUFS - l).clamp(-9.0, 9.0))
}

fn clip(p: &Pick, from: u32, to: u32, at: f64) -> SongClip {
    let mut c = SongClip::new(&p.song.path, &p.song.artist, &p.song.title, Span::Bars(from, to), at);
    c.gain_db = p.map.as_deref().map_or(0.0, level);
    c
}

/// Bars of `m` from `a` to `b` where the voice is forward.
fn forward(m: &SongMap, a: u32, b: u32) -> Vec<u32> {
    (a..b).filter(|&k| m.bars.get(k as usize).is_some_and(|x| x.vocal >= 30 && x.forward >= SOFT_VOICE)).collect()
}

/// The stretch of a song's bars a ready mix plays.
fn span_of(m: &SongMap, length: Length) -> (u32, u32) {
    let all = m.bars.len() as u32;
    if length == Length::Whole || m.sections.is_empty() {
        return (0, all);
    }
    let peak = |k: PhraseKind| matches!(k, PhraseKind::Chorus | PhraseKind::Drop);
    let first = m.sections.iter().find(|s| peak(s.kind)).map_or(all, |s| s.bar + s.bars);
    // A little past the first chorus, so the join out has room.
    (0, (first + 8).min(all))
}

/// A ready mix of a set's songs, each join built from its plan; songs without a map are left out, said why.
pub fn from_set(set: &Set, pool: &[Pick], o: SetOptions) -> (Mix, Vec<String>) {
    let mut reasons = Vec::new();
    let songs: Vec<&Pick> = set
        .songs
        .iter()
        .filter_map(|s| {
            let p = crate::prepare::set::find(s, pool).map(|i| &pool[i]).filter(|p| p.map.is_some());
            if p.is_none() {
                reasons.push(format!("{} left out: not mapped yet", s.title));
            }
            p
        })
        .collect();
    let bpm = songs.first().and_then(|p| p.map.as_ref()).map_or(120.0, |m| m.bpm);
    let mut mix = Mix::new(&set.name, bpm);
    mix.seed = o.seed;
    mix.lanes = vec![Lane { name: "A".into(), ..Lane::default() }, Lane { name: "B".into(), ..Lane::default() }];
    let mut at = 0.0;
    let mut prev: Option<(usize, usize, u32, u32)> = None;
    for (i, p) in songs.iter().enumerate() {
        let Some(m) = p.map.as_deref() else { continue };
        let (from, to) = span_of(m, o.length);
        let lane = i % 2;
        let mut c = clip(p, from, to, at);
        if let Some((pl, pc, pfrom, _)) = prev {
            let a = songs[i - 1];
            let ma = a.map.as_deref().unwrap_or(m);
            let planned = set.songs.iter().find(|s| s.path == a.song.path).and_then(|s| s.join);
            let ch = chem::chem(&a.traits, &p.traits, Some(ma), Some(m), None, set.curve(i - 1));
            let join = planned.filter(|j| j.style != Style::Decide).unwrap_or(ch.join);
            let Clip::Song(prev_clip) = &mix.lanes[pl].clips[pc] else { continue };
            let (_, pto) = match prev_clip.span {
                Span::Bars(x, y) => (x, y),
                Span::Seconds(..) => (pfrom, pfrom),
            };
            let prev_at = prev_clip.at;
            let out_bar = join.out_bar.clamp(pfrom + 1, pto.max(pfrom + 1));
            let (style, bars, why) = safe_join(ma, m, Join { out_bar, ..join }, pto);
            reasons.push(format!("{} into {}: {why}", a.song.title, p.song.title));
            let start = prev_at + f64::from(out_bar - pfrom);
            let in_bar = join.in_bar.min(to.saturating_sub(1));
            c.span = Span::Bars(in_bar, to);
            c.at = start;
            if join.shift != 0 {
                c.shift = join.shift;
                reasons.push(format!("{} shifted {:+} semitones as planned", p.song.title, join.shift));
            } else if (ch.shift != 0) && (ch.shift.abs() <= 1 || o.adventurous >= 0.5) {
                c.shift = ch.shift as i8;
                reasons.push(format!("{} shifted {:+} semitones to fit by the wheel of keys", p.song.title, ch.shift));
            }
            let end_prev = match style {
                Style::Cut | Style::Decide => out_bar,
                Style::EchoOut | Style::Brake => out_bar + 1,
                _ => out_bar + bars,
            };
            let drawn = style == join.style
                && (join.curves.is_some()
                    || matches!(style, Style::BassSwap | Style::FilterSweep | Style::StemSwap | Style::Brake));
            let lead = f64::from(out_bar - pfrom);
            if let Clip::Song(pcl) = &mut mix.lanes[pl].clips[pc] {
                pcl.span = Span::Bars(pfrom, end_prev.min(pto));
                if drawn {
                    moved(pcl, &join.curves(), 0, lead, bars);
                } else if style == Style::Blend {
                    pcl.fade_out = Fade { bars: f64::from(bars), shape: FadeShape::Equal };
                    let swap = f64::from(bars / 2);
                    pcl.eq[0] = vec![
                        Point { bar: lead + swap, value: 0.0, shape: Shape::Step },
                        Point { bar: lead + swap + 0.001, value: BASS_OUT_DB, shape: Shape::Step },
                    ];
                }
            }
            if drawn {
                moved(&mut c, &join.curves(), 1, 0.0, bars);
            }
            match style {
                Style::Blend if !drawn => {
                    c.fade_in = Fade { bars: f64::from(bars), shape: FadeShape::Equal };
                    let swap = f64::from(bars / 2);
                    c.eq[0] = vec![
                        Point { bar: 0.0, value: BASS_OUT_DB, shape: Shape::Step },
                        Point { bar: swap, value: 0.0, shape: Shape::Step },
                    ];
                    if o.adventurous >= 0.5 {
                        mix.lanes[pl].clips.push(Clip::Effect(Move::FilterSweep.clip(start, f64::from(bars))));
                    }
                }
                Style::LoopOut => {
                    let lp = ma.loops.iter().filter(|l| !l.sung && l.bar + l.bars <= out_bar).max_by_key(|l| l.seam);
                    if let Some(l) = lp {
                        let mut held = clip(a, l.bar, l.bar + l.bars, start);
                        held.loops = bars.div_ceil(l.bars).max(1);
                        held.fade_out = Fade { bars: f64::from(bars), shape: FadeShape::Line };
                        if let Clip::Song(pcl) = &mut mix.lanes[pl].clips[pc] {
                            pcl.span = Span::Bars(pfrom, out_bar);
                        }
                        mix.lanes[pl].clips.push(Clip::Song(held));
                    }
                }
                Style::EchoOut => {
                    mix.lanes[pl].clips.push(Clip::Effect(Move::EchoOut.clip(start, 1.0)));
                }
                Style::Brake => mix.lanes[pl].clips.push(Clip::Effect(Move::Brake.clip(start, 1.0))),
                _ => {}
            }
            let (bpm_a, bpm_b) = (f64::from(ma.bpm), f64::from(m.bpm));
            if (bpm_b / bpm_a - 1.0).abs() > 1e-3 && join.tempo != Tempo::Keep {
                let ease = match join.tempo {
                    Tempo::Ramp(0) if style.overlaps() => f64::from(bars),
                    Tempo::Ramp(n) => f64::from(n),
                    _ => 0.0,
                };
                mix.tempo.push(Point { bar: start, value: bpm_a as f32, shape: Shape::Line });
                mix.tempo.push(Point { bar: start + ease.max(0.001), value: bpm_b as f32, shape: Shape::Step });
                reasons.push(format!("tempo eased from {bpm_a:.1} to {bpm_b:.1} over {ease} bars"));
            }
            if o.adventurous >= 0.8
                && let Some(s) = m.sections.iter().find(|s| matches!(s.kind, PhraseKind::Drop | PhraseKind::Chorus))
            {
                let at = c.at + f64::from(s.bar.saturating_sub(in_bar)) - 4.0;
                if at > c.at {
                    mix.lanes[lane].clips.push(Clip::Effect(Move::Riser.clip(at, 4.0)));
                }
            }
        }
        mix.markers.push(Marker { bar: c.at, text: format!("{} - {}", p.song.artist, p.song.title) });
        at = c.at;
        let (cf, ct) = match c.span {
            Span::Bars(x, y) => (x, y),
            Span::Seconds(..) => (from, to),
        };
        mix.lanes[lane].clips.push(Clip::Song(c));
        prev = Some((lane, mix.lanes[lane].clips.len() - 1, cf, ct));
    }
    mix.tempo.sort_by(|a, b| a.bar.total_cmp(&b.bar));
    (mix, reasons)
}

/// A join's drawn moves on one of its songs' clips, from clip bar `from` over `bars`: fader and stems as the
/// clip's controls, the bands as its EQ in dB, the filter as its filter; lanes left alone add nothing.
fn moved(c: &mut SongClip, cv: &Curves, side: usize, from: f64, bars: u32) {
    let at = |k: usize| from + f64::from(bars) * k as f64 / (POINTS - 1) as f64;
    for (n, lane) in LANES.into_iter().enumerate() {
        let pts = cv.pts[n][side];
        if pts.iter().all(|&v| v == lane.rest()) {
            continue;
        }
        let shape = if cv.bend[n] == chem::Bend::Step { Shape::Step } else { Shape::Line };
        let line = |f: &dyn Fn(f32) -> f32| -> Vec<Point> {
            (0..POINTS).map(|k| Point { bar: at(k), value: f(f32::from(pts[k]) / 100.0), shape }).collect()
        };
        let db = |v: f32| (20.0 * v.max(0.05).log10()).max(BASS_OUT_DB);
        match lane {
            Way::Volume => c.autos.push(Auto { control: Control::Volume, points: line(&|v| v) }),
            Way::Low | Way::Mid | Way::High => c.eq[n - 1] = line(&db),
            Way::Filter => c.filter = line(&|v| (v - 0.5) * 2.0),
            Way::Music => {
                c.autos.extend((0..3).map(|k| Auto { control: Control::Stem(k), points: line(&|v| v) }));
            }
            Way::Vocals => c.autos.push(Auto { control: Control::Stem(3), points: line(&|v| v) }),
        }
    }
}

/// The planned join made safe: a blend or a held loop is shortened until no forward voice meets another, else
/// it becomes a cut. The style, its bars, and why.
fn safe_join(a: &SongMap, b: &SongMap, j: Join, a_end: u32) -> (Style, u32, String) {
    let mut bars = j.bars.max(1);
    if !j.style.overlaps() || j.style == Style::StemSwap {
        return (j.style, bars, format!("{} as planned", j.style.name()));
    }
    while bars >= 2 {
        let va = forward(a, j.out_bar, (j.out_bar + bars).min(a_end));
        let vb = forward(b, j.in_bar, j.in_bar + bars);
        let both = va.iter().any(|x| vb.contains(&(x - j.out_bar + j.in_bar)));
        if !both {
            let why = if bars == j.bars {
                format!("{} over {bars} bars, the bass swapped at bar {} of it", j.style.name(), bars / 2 + 1)
            } else {
                format!("{} shortened to {bars} bars so the two voices do not meet", j.style.name())
            };
            return (j.style, bars, why);
        }
        bars /= 2;
    }
    (Style::Cut, 0, "a cut on the bar: both sing all through the planned blend".into())
}

/// One way to lay one song's voice over another's music.
#[derive(Clone, Debug)]
pub struct Proposal {
    pub mix: Mix,
    pub score: f32,
    pub reasons: Vec<String>,
}

/// Which way two songs go together: the one giving the voice, the one giving the music, the shift for the voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pairing {
    pub voice: usize,
    pub music: usize,
    pub shift: i8,
    pub stretch: f32,
    pub fit: f32,
    pub score: f32,
}

/// The tempo ratio to bring `from` to `to`, halving or doubling when that is nearer.
fn ratio(from: f32, to: f32) -> f32 {
    [to / from, to / (from * 2.0), to * 2.0 / from]
        .into_iter()
        .min_by(|x, y| (x - 1.0).abs().total_cmp(&(y - 1.0).abs()))
        .unwrap_or(1.0)
}

/// How well `voice`'s sung notes fit `key` shifted by `s`, and the best small shift.
fn best_shift(v: &SongMap, key: Option<Key>) -> (i8, f32) {
    let Some(k) = key else { return (0, 0.5) };
    (-3i8..=3)
        .map(|s| (s, v.voice.fits(k.transpose(-i32::from(s))) - 0.03 * f32::from(s.unsigned_abs())))
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.abs().cmp(&a.0.abs())))
        .unwrap_or((0, 0.5))
}

/// Pairs the voice of one with the music of the other, if they can go: tempo within reach, the voice fitting.
pub fn pair(v: &Pick, u: &Pick) -> Option<Pairing> {
    let (mv, mu) = (v.map.as_deref()?, u.map.as_deref()?);
    if mv.voice.share < 20 || mv.bpm <= 0.0 || mu.bpm <= 0.0 {
        return None;
    }
    let r = ratio(mv.bpm, mu.bpm);
    if (r - 1.0).abs() > MOST_STRETCH {
        return None;
    }
    let (shift, fit) = best_shift(mv, mu.key);
    let key = chem::key_move(super::shifted(mv.key, shift), mu.key).1;
    let instrumental = 1.0 - f32::from(mu.voice.share) / 100.0;
    let score = 0.35 * (1.0 - (r - 1.0).abs() / MOST_STRETCH) + 0.35 * fit + 0.15 * key + 0.15 * instrumental;
    Some(Pairing { voice: 0, music: 0, shift, stretch: (r - 1.0) * 100.0, fit, score })
}

/// The best pairing among `songs` (indices into it).
pub fn best_pair(songs: &[&Pick]) -> Option<Pairing> {
    let mut best: Option<Pairing> = None;
    for (i, v) in songs.iter().enumerate() {
        for (j, u) in songs.iter().enumerate().filter(|(j, _)| *j != i) {
            if let Some(mut p) = pair(v, u) {
                (p.voice, p.music) = (i, j);
                if best.is_none_or(|b| p.score > b.score) {
                    best = Some(p);
                }
            }
        }
    }
    best
}

fn sung_sections(m: &SongMap, kinds: &[PhraseKind]) -> Vec<(u32, u32)> {
    m.sections.iter().filter(|s| kinds.contains(&s.kind) && s.vocal >= 30).map(|s| (s.bar, s.bars)).collect()
}

/// Three mashups of `songs` (two or more), best first, each with its reasons; empty when no pair can go.
pub fn mashups(songs: &[&Pick], seed: u64) -> Vec<Proposal> {
    let Some(p) = best_pair(songs) else { return Vec::new() };
    let (v, u) = (songs[p.voice], songs[p.music]);
    let (Some(mv), Some(mu)) = (v.map.as_deref(), u.map.as_deref()) else { return Vec::new() };
    let head = vec![
        format!("{} gives the voice, {} the music", v.song.title, u.song.title),
        format!("tempo stretched {:+.1}% to {:.1} bpm", p.stretch, mu.bpm),
        format!("voice shifted {:+} semitones: {:.0}% of its notes in the key", p.shift, p.fit * 100.0),
    ];
    let verses = sung_sections(mv, &[PhraseKind::Verse, PhraseKind::Build, PhraseKind::Breakdown]);
    let choruses = sung_sections(mv, &[PhraseKind::Chorus, PhraseKind::Drop]);
    let others = songs.iter().enumerate().filter(|(i, _)| *i != p.voice && *i != p.music).map(|(_, s)| *s);
    let extra: Vec<&Pick> = others.collect();
    let mut out = Vec::new();
    for (k, name) in
        ["verse over the verses, chorus over the choruses", "only the choruses", "the voice straight through"]
            .iter()
            .enumerate()
    {
        let mut mix = Mix::new(&format!("{} x {}", v.song.title, u.song.title), mu.bpm);
        mix.seed = seed;
        let mut music = clip(u, 0, mu.bars.len() as u32, 0.0);
        music.stems = if mu.voice.share >= 10 { MUSIC } else { ALL };
        let mut voice_lane = Lane { name: "voice".into(), ..Lane::default() };
        let (mut placed, mut matched, mut wanted) = (0u32, 0u32, 0u32);
        let mut used = (0usize, 0usize);
        let mut straight = 0usize;
        for s in &mu.sections {
            let peak = matches!(s.kind, PhraseKind::Chorus | PhraseKind::Drop);
            let body = matches!(s.kind, PhraseKind::Verse | PhraseKind::Build | PhraseKind::Breakdown);
            let pick = match k {
                0 if peak => choruses.get(used.1 % choruses.len().max(1)).inspect(|_| used.1 += 1),
                0 if body => verses.get(used.0 % verses.len().max(1)).inspect(|_| used.0 += 1),
                1 if peak => choruses.get(used.1 % choruses.len().max(1)).inspect(|_| used.1 += 1),
                2 if peak || body => {
                    let all: Vec<&(u32, u32)> = verses.iter().chain(&choruses).collect();
                    let mut sorted = all.clone();
                    sorted.sort();
                    straight += 1;
                    sorted.get(straight - 1).copied()
                }
                _ => None,
            };
            if peak || body {
                wanted += s.bars;
            }
            let Some(&(bar, bars)) = pick else { continue };
            let take = bars.min(s.bars);
            let mut c = clip(v, bar, bar + take, f64::from(s.bar));
            c.stems = VOCALS;
            c.shift = p.shift;
            c.loops = s.bars.div_ceil(take.max(1)).min(if take == bars { 1 } else { 4 });
            c.fade_in = Fade { bars: 0.25, shape: FadeShape::Line };
            c.fade_out = Fade { bars: 0.25, shape: FadeShape::Line };
            placed += take;
            if bars == s.bars {
                matched += 1;
            }
            voice_lane.clips.push(Clip::Song(c));
        }
        if placed == 0 {
            continue;
        }
        let cover = placed as f32 / wanted.max(1) as f32;
        let score = p.score * 0.6 + 0.3 * cover.min(1.0) + 0.1 * (matched as f32 / voice_lane.clips.len() as f32);
        let mut reasons = head.clone();
        reasons.insert(0, format!("{name}: {placed} sung bars laid, {matched} sections the same length"));
        mix.lanes = vec![Lane { name: "music".into(), clips: vec![Clip::Song(music)], ..Lane::default() }, voice_lane];
        for (n, e) in extra.iter().enumerate() {
            if let Some(m) = e.map.as_deref().filter(|m| (ratio(m.bpm, mu.bpm) - 1.0).abs() <= MOST_STRETCH) {
                let lp = m.loops.iter().filter(|l| !l.sung).max_by_key(|l| l.seam);
                if let Some(l) = lp {
                    let mut c = clip(e, l.bar, l.bar + l.bars, 0.0);
                    c.stems = DRUMS_ONLY;
                    c.loops = (mu.bars.len() as u32 / l.bars.max(1)).max(1);
                    c.gain_db -= 6.0;
                    mix.lanes.push(Lane {
                        name: format!("extra {}", n + 1),
                        clips: vec![Clip::Song(c)],
                        ..Lane::default()
                    });
                    reasons.push(format!("{}'s cleanest unsung loop under it all, 6 dB down", e.song.title));
                }
            }
        }
        out.push(Proposal { mix, score, reasons });
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    out
}

const DRUMS_ONLY: u8 = super::DRUMS;

/// Songs of `pool` whose voice would sit over `song`'s music or the other way, best first: cheap, tempo and the
/// voice's notes only.
pub fn partners(song: usize, pool: &[Pick], n: usize) -> Vec<(usize, f32, String)> {
    let mut out: Vec<(usize, f32, String)> = Vec::new();
    for (i, other) in pool.iter().enumerate().filter(|(i, _)| *i != song) {
        let a = pair(&pool[song], other).map(|p| (p.score, "its music under this voice"));
        let b = pair(other, &pool[song]).map(|p| (p.score, "its voice over this music"));
        let best = match (a, b) {
            (Some(x), Some(y)) => Some(if x.0 >= y.0 { x } else { y }),
            (x, y) => x.or(y),
        };
        if let Some((s, why)) = best {
            out.push((i, s, why.into()));
        }
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    out.truncate(n);
    out
}

/// The song with `bars` of its cleanest unsung loop before it, for a DJ to mix in over.
pub fn intro_edit(p: &Pick, bars: u32) -> Option<Mix> {
    let m = p.map.as_deref()?;
    let l = m.loops.iter().filter(|l| !l.sung).max_by_key(|l| l.seam)?;
    let mut mix = Mix::new(&format!("{} (intro edit)", p.song.title), m.bpm);
    let mut lp = clip(p, l.bar, l.bar + l.bars, 0.0);
    lp.loops = bars.div_ceil(l.bars).max(1);
    let body = clip(p, 0, m.bars.len() as u32, f64::from(lp.loops * l.bars));
    mix.lanes = vec![Lane { name: "song".into(), clips: vec![Clip::Song(lp), Clip::Song(body)], ..Lane::default() }];
    Some(mix)
}

/// The song with its last clean loop held `bars` more, fading out.
pub fn outro_edit(p: &Pick, bars: u32) -> Option<Mix> {
    let m = p.map.as_deref()?;
    let l = m.loops.iter().filter(|l| !l.sung).max_by_key(|l| (l.bar, l.seam))?;
    let mut mix = Mix::new(&format!("{} (outro edit)", p.song.title), m.bpm);
    let end = (l.bar + l.bars).min(m.bars.len() as u32);
    let body = clip(p, 0, end, 0.0);
    let mut lp = clip(p, l.bar, end, f64::from(end));
    lp.loops = bars.div_ceil(l.bars).max(1);
    lp.fade_out = Fade { bars: f64::from(bars.min(8)), shape: FadeShape::Line };
    mix.lanes = vec![Lane { name: "song".into(), clips: vec![Clip::Song(body), Clip::Song(lp)], ..Lane::default() }];
    Some(mix)
}

/// A part of a song looped `times`, cleanly when the map found it a good loop.
pub fn extend_loop(p: &Pick, bar: u32, bars: u32, times: u32) -> Option<(Mix, String)> {
    let m = p.map.as_deref()?;
    let mut mix = Mix::new(&format!("{} (loop)", p.song.title), m.bpm);
    let mut c = clip(p, bar, bar + bars, 0.0);
    c.loops = times.max(1);
    let seam = m.loops.iter().find(|l| l.bar == bar && l.bars == bars).map_or(0, |l| l.seam);
    mix.lanes = vec![Lane { name: "loop".into(), clips: vec![Clip::Song(c)], ..Lane::default() }];
    let why = if seam >= 60 {
        format!("a clean loop, seam {seam}")
    } else {
        "not a loop the map found clean: listen at the seam".into()
    };
    Some((mix, why))
}

/// Only the way from one song into another, eight bars either side of the join.
pub fn transition(a: &Pick, b: &Pick, o: SetOptions) -> Option<(Mix, Vec<String>)> {
    let mut set = Set::new("transition");
    set.songs = vec![a.song.clone(), b.song.clone()];
    let (mut mix, reasons) = from_set(&set, &[a.clone(), b.clone()], o);
    let start = match mix.lanes.get(1)?.clips.first()? {
        Clip::Song(c) => c.at,
        _ => return None,
    };
    let from = (start - 8.0).max(0.0);
    for lane in &mut mix.lanes {
        for c in &mut lane.clips {
            if let Clip::Song(s) = c
                && let Span::Bars(x, y) = s.span
            {
                let cut = (from - s.at).max(0.0) as u32;
                let end = (start + 16.0 - s.at).max(1.0) as u32;
                s.span = Span::Bars(x + cut.min(y - x - 1), (x + end).min(y));
                s.at = (s.at - from).max(0.0);
            }
            if let Clip::Effect(e) = c {
                e.at -= from;
            }
        }
    }
    for t in &mut mix.tempo {
        t.bar = (t.bar - from).max(0.0);
    }
    mix.name = format!("{} into {}", a.song.title, b.song.title);
    mix.markers.clear();
    Some((mix, reasons))
}
