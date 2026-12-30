//! What is wrong with a mix, in plain words, with the fix where there is one; and the clip lengths it needs.

use std::sync::Arc;

use djsugar_engine::songmap::{SOFT_VOICE, SongMap};

use super::{Clip, Mix, SongClip, Span, VOCALS, shifted};

/// What the checks and the renderer need to know of the songs: their maps and whether stems are kept.
pub trait Songs {
    fn map(&self, path: &str) -> Option<Arc<SongMap>>;
    fn has_stems(&self, path: &str) -> bool;
}

/// The app's own: maps from Prepare's store, stems from the engine's cache.
#[derive(Debug)]
pub struct Kept;

impl Songs for Kept {
    fn map(&self, path: &str) -> Option<Arc<SongMap>> {
        crate::prepare::map::get(std::path::Path::new(path))
    }

    fn has_stems(&self, path: &str) -> bool {
        djsugar_engine::stems::find(std::path::Path::new(path)).is_some()
    }
}

/// Where a bar of a song starts in its file, by its map's bars or its grid past them.
pub fn bar_start(map: &SongMap, bar: u32) -> f64 {
    map.bars.get(bar as usize).map_or(map.downbeat + f64::from(bar) * map.bar_seconds(), |b| b.start)
}

/// The seconds of its file a clip's span covers (once through).
pub fn source_seconds(clip: &SongClip, map: Option<&SongMap>) -> (f64, f64) {
    match (clip.span, map) {
        (Span::Seconds(a, b), _) => (a, b),
        (Span::Bars(a, b), Some(m)) => (bar_start(m, a), bar_start(m, b)),
        (Span::Bars(a, b), None) => (f64::from(a) * 2.0, f64::from(b) * 2.0),
    }
}

/// How many mix bars a clip lasts.
pub fn clip_bars(mix: &Mix, clip: &SongClip, map: Option<&SongMap>) -> f64 {
    let loops = f64::from(clip.loops.max(1));
    match (clip.span, map.filter(|m| m.bpm > 0.0)) {
        (Span::Bars(a, b), _) if clip.matched => f64::from(b.saturating_sub(a)) * loops,
        (Span::Seconds(a, b), Some(m)) if clip.matched => (b - a) / m.bar_seconds() * loops,
        _ => {
            let (a, b) = source_seconds(clip, map);
            mix.bar_at(mix.seconds(clip.at) + (b - a) * loops) - clip.at
        }
    }
}

/// The stretch a matched clip plays at, in percent off its own tempo, at mix bar `bar`.
pub fn stretch(mix: &Mix, clip: &SongClip, map: Option<&SongMap>, bar: f64) -> f32 {
    match map.filter(|m| m.bpm > 0.0 && clip.matched) {
        Some(m) => ((mix.bpm_at(bar) / f64::from(m.bpm) - 1.0) * 100.0) as f32,
        None => 0.0,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Flag {
    pub lane: Option<usize>,
    pub clip: Option<usize>,
    pub what: String,
    pub fix: String,
    /// What the model can do by itself to mend it, when it can.
    pub mend: Option<Mend>,
}

/// A change a check knows will mend what it found, done to the flagged clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mend {
    /// Shifts the clip to this many semitones.
    Shift(i8),
    /// Keeps only these stems of the clip.
    Stems(u8),
}

impl Mend {
    /// The button's words.
    pub fn words(self) -> &'static str {
        match self {
            Mend::Shift(_) => "SHIFT ITS KEY",
            Mend::Stems(s) if s == super::ALL => "PLAY IT WHOLE",
            Mend::Stems(_) => "TAKE ITS VOICE OUT",
        }
    }
}

/// Does a flag's mend to its clip of mix `mix`, as one undoable edit; false when it has none or its clip is gone.
pub fn mend(mixes: &mut super::Mixes, mix: usize, f: &Flag) -> bool {
    let (Some(m), Some(lane), Some(clip)) = (f.mend, f.lane, f.clip) else { return false };
    mixes.edit_song(super::At { mix, lane, clip }, |c| match m {
        Mend::Shift(n) => c.shift = n,
        Mend::Stems(s) => c.stems = s,
    })
}

/// The bars (of the mix) where a clip's voice is forward, by its map.
fn forward_bars(mix: &Mix, c: &SongClip, m: &SongMap) -> Vec<i64> {
    if c.stems & VOCALS == 0 || !c.matched {
        return Vec::new();
    }
    let Span::Bars(a, b) = c.span else { return Vec::new() };
    let mut out = Vec::new();
    for k in 0..clip_bars(mix, c, Some(m)).round() as u32 {
        let len = b.saturating_sub(a).max(1);
        let src = if c.reverse { b - 1 - k % len } else { a + k % len };
        if m.bars.get(src as usize).is_some_and(|x| x.vocal >= 30 && x.forward >= SOFT_VOICE) {
            out.push((c.at + f64::from(k)).floor() as i64);
        }
    }
    out
}

/// Each song clip with its lane, index and map.
fn songs<'a>(mix: &'a Mix, s: &dyn Songs) -> Vec<(usize, usize, &'a SongClip, Option<Arc<SongMap>>)> {
    let mut out = Vec::new();
    for (li, l) in mix.lanes.iter().enumerate().filter(|(_, l)| !l.mute) {
        for (ci, c) in l.clips.iter().enumerate() {
            if let Clip::Song(c) = c {
                out.push((li, ci, c, s.map(&c.path)));
            }
        }
    }
    out
}

/// Bars two whole songs may play over each other before it is more a mashup than a mix.
pub const LONGEST_OVERLAP: f64 = 32.0;

/// What is wrong with `mix`: songs whose file is gone, clips past their song's end, stems not kept, voices over
/// voices, keys that clash, overlaps too long, a risk of clipping.
pub fn check(mix: &Mix, s: &dyn Songs) -> Vec<Flag> {
    let mut flags = Vec::new();
    let flag = |li: usize, ci: usize, what: String, fix: String, mend: Option<Mend>| Flag {
        lane: Some(li),
        clip: Some(ci),
        what,
        fix,
        mend,
    };
    let all = songs(mix, s);
    for (li, ci, c, m) in &all {
        if !std::path::Path::new(&c.path).is_file() {
            let what = format!("{}'s file is missing ({})", c.title, c.path);
            flags.push(flag(*li, *ci, what, "relink it from the library".into(), None));
        }
        if let Some(m) = m {
            let (_, end) = source_seconds(c, Some(m));
            if end > m.duration + 0.05 {
                flags.push(flag(
                    *li,
                    *ci,
                    format!("{} runs {:.1} s past the end of the song", c.title, end - m.duration),
                    "shorten the clip".into(),
                    None,
                ));
            }
        } else {
            flags.push(flag(*li, *ci, format!("{} is not mapped yet", c.title), "map it in Prepare".into(), None));
        }
        if c.stems != super::ALL && !s.has_stems(&c.path) {
            flags.push(flag(
                *li,
                *ci,
                format!("{} has no stems kept yet, so its parts cannot be picked", c.title),
                "separate it first, or play it whole".into(),
                Some(Mend::Stems(super::ALL)),
            ));
        }
    }
    for (i, (la, _, a, ma)) in all.iter().enumerate() {
        for (lb, cb, b, mb) in &all[i + 1..] {
            let (Some(ma), Some(mb)) = (ma, mb) else { continue };
            let (ea, eb) = (a.at + clip_bars(mix, a, Some(ma)), b.at + clip_bars(mix, b, Some(mb)));
            if a.at >= eb || b.at >= ea {
                continue;
            }
            let over = ea.min(eb) - a.at.max(b.at);
            if a.stems == super::ALL && b.stems == super::ALL && la != lb && over > LONGEST_OVERLAP {
                flags.push(flag(
                    *lb,
                    *cb,
                    format!("{} and {} play over each other for {over:.0} bars", a.title, b.title),
                    format!("bring {} in later or fade {} sooner", b.title, a.title),
                    None,
                ));
            }
            let va = forward_bars(mix, a, ma);
            let both = forward_bars(mix, b, mb).into_iter().filter(|x| va.contains(x)).count();
            if both > 0 {
                flags.push(flag(
                    *lb,
                    *cb,
                    format!("{} sings over {} for {both} bars", b.title, a.title),
                    "take the voice out of one (stems: music) or move it".into(),
                    Some(Mend::Stems(b.stems & !VOCALS)),
                ));
            }
            let (ka, kb) = (shifted(ma.key, a.shift), shifted(mb.key, b.shift));
            if ka.is_some() && kb.is_some() && crate::prepare::chem::key_move(ka, kb).1 < 0.3 {
                let fix = crate::prepare::chem::fix(ka, kb);
                let what = format!("{} and {} clash in key while they overlap", a.title, b.title);
                let to = (i32::from(b.shift) + fix).clamp(-12, 12) as i8;
                let (fix, mend) = if fix != 0 {
                    (format!("shift {} by {fix:+} semitones (to {to})", b.title), Some(Mend::Shift(to)))
                } else {
                    (format!("no small shift fixes it; lane {} or {} should give way", la + 1, lb + 1), None)
                };
                flags.push(Flag { lane: Some(*lb), clip: Some(*cb), what, fix, mend });
            }
        }
    }
    if let Some(bar) = loudest_overlap(mix, &all) {
        flags.push(Flag {
            lane: None,
            clip: None,
            what: format!("around bar {} the songs together are loud enough to clip", bar + 1),
            fix: "lower a lane, or keep the limiter on".into(),
            mend: None,
        });
    }
    flags
}

/// A bar where the clips' summed level (by their maps' loudness and gains) passes full scale.
fn loudest_overlap(mix: &Mix, all: &[(usize, usize, &SongClip, Option<Arc<SongMap>>)]) -> Option<u32> {
    let end = all.iter().map(|(_, _, c, m)| c.at + clip_bars(mix, c, m.as_deref())).fold(0.0, f64::max);
    (0..end.ceil() as u32).find(|&bar| {
        let b = f64::from(bar) + 0.5;
        let sum: f32 = all
            .iter()
            .filter(|(_, _, c, m)| c.at <= b && b < c.at + clip_bars(mix, c, m.as_deref()))
            .map(|(li, _, c, m)| {
                // Peaks sit about 9 dB over a song's loudness.
                let lufs = m.as_ref().and_then(|m| m.loudness).unwrap_or(-10.0);
                10f32.powf((lufs + 9.0 + c.gain_db + mix.lanes[*li].gain_db) / 20.0)
            })
            .sum();
        sum > 1.6
    })
}
