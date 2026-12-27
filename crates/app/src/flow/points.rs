//! Where a pair of songs may swap: candidate (A exit, B entry) points, each on a phrase line of both forms, never
//! inside a sung line, scored by where real DJs cue (a table learned from djmix's aligned mixes) and by wordplay
//! between A's last line and B's first. The planner picks among them; docs/flow.md has the API.

use super::lyrics::{Index, Kind, Line};
use super::structure::{Label, Structure};

/// How often DJs in djmix/transitions cue on each section type, against the share of the songs' bars that type
/// holds: (label, share of B entries, share of A exits, share of bars). 34 transitions over 108 tracks labelled
/// by this segmenter, each share smoothed toward the bar share by 10 pseudo-counts (docs/flow.md, "Cue table").
pub const CUE_TABLE: [(Label, f32, f32, f32); 9] = [
    (Label::Intro, 0.193, 0.011, 0.047),
    (Label::Verse, 0.627, 0.559, 0.560),
    (Label::PreChorus, 0.005, 0.005, 0.024),
    (Label::Chorus, 0.038, 0.061, 0.068),
    (Label::Build, 0.077, 0.009, 0.040),
    (Label::Drop, 0.015, 0.015, 0.068),
    (Label::Break, 0.002, 0.002, 0.010),
    (Label::Bridge, 0.032, 0.123, 0.139),
    (Label::Outro, 0.010, 0.215, 0.045),
];

/// Bars a phrase line falls on, counted from each section's start.
const PHRASE: usize = 8;
/// Furthest a side's cue lift goes either way, in log odds.
const LIFT_CAP: f32 = 1.2;
/// The share of A that plays before it may leave, and the share of B it may enter by (DJ priors).
const OUT_FROM: f64 = 0.4;
const IN_BY: f64 = 0.45;
/// How much a wordplay's score adds to a point's.
const WORD_SHARE: f32 = 1.5;
/// How far around the swap A's last and B's first line may be, in bars.
const LINE_REACH: f64 = 2.0;

/// One song as the points read it.
#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub form: &'a Structure,
    /// Its timed lyric index, when known: no point lands inside one of its lines, and wordplay is read from it.
    pub lyrics: Option<&'a Index>,
}

/// What links A's last line to B's first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Play {
    /// One of the songs' titles sung in the other's line.
    Title,
    /// The same content word in both lines.
    SameWord,
    /// Their last words rhyme (same last vowel and what follows, in a phonetic key for Latin and Greek).
    Rhyme,
    /// A asks or calls, B's line answers.
    Answer,
}

/// The wordplay at a point: which lines and words (indexes into each [`Index`]) and how strong, 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Wordplay {
    pub play: Play,
    /// (line, word) in A and in B.
    pub a: (usize, usize),
    pub b: (usize, usize),
    pub a_text: Box<str>,
    pub b_text: Box<str>,
    pub score: f32,
}

/// A candidate swap: A hands over on `out_bar` (at `out_at` s) while B is at `in_bar` (`in_at` s).
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub out_bar: usize,
    pub out_at: f64,
    pub in_bar: usize,
    pub in_at: f64,
    /// The section A finishes on and the one B starts in.
    pub out_label: Label,
    pub in_label: Label,
    /// Each side's learned cue lift (log odds) and the wordplay bonus, summed with the phrase terms into `score`.
    pub cue_out: f32,
    pub cue_in: f32,
    pub words: Option<Wordplay>,
    pub score: f32,
}

/// The learned lift of cueing on `label`, entering (B) or leaving (A).
pub fn lift(label: Label, enter: bool) -> f32 {
    let Some(&(_, i, o, base)) = CUE_TABLE.iter().find(|r| r.0 == label) else { return 0.0 };
    let share = if enter { i } else { o };
    (share.max(1e-3) / base.max(1e-3)).ln().clamp(-LIFT_CAP, LIFT_CAP)
}

/// When a line's singing ends: its last timed word, else no later than a sung pace allows (lyrics timed by line
/// only run each line on to the next one's start, gaps and all).
pub fn sung_end(l: &Line) -> f64 {
    match l.words.last().filter(|w| w.conf > 0.0) {
        Some(w) => w.t1.min(l.t1),
        None => l.t1.min(l.t0 + 1.0 + 0.45 * l.words.len().max(3) as f64),
    }
}

/// Whether `t` falls inside one of the song's sung lines.
pub fn mid_line(ix: &Index, t: f64) -> bool {
    mid_line_by(ix, t, 0.05)
}

/// [`mid_line`], `t` within `slack` s of a line's sung end counted as its end: rap lines run back to back.
pub fn mid_line_by(ix: &Index, t: f64, slack: f64) -> bool {
    ix.lines.iter().any(|l| t > l.t0 + 0.05 && t < sung_end(l) - slack)
}

fn label_at(form: &Structure, bar: usize) -> Option<Label> {
    form.sections.iter().find(|s| (s.from..s.to).contains(&bar)).map(|s| s.label)
}

/// Every phrase line of a form: each section's start and every [`PHRASE`] bars into it, with whether it
/// starts a section.
fn lines_of(form: &Structure) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    for s in &form.sections {
        let mut b = s.from;
        while b < s.to {
            out.push((b, b == s.from));
            b += PHRASE;
        }
    }
    out
}

fn sung_at(form: &Structure, bar: usize) -> bool {
    form.vocals.sung.get(bar).copied().unwrap_or(false)
}

/// A's exits: phrase lines past [`OUT_FROM`] of it, none inside a sung line, scored by the learned lift of the
/// section it finishes on and a section start's bonus.
pub fn exits(a: Side) -> Vec<(usize, f64, Label, f32)> {
    let n = a.form.sections.last().map_or(0, |s| s.to);
    let from = (n as f64 * OUT_FROM) as usize;
    lines_of(a.form)
        .into_iter()
        .filter(|&(b, _)| b >= from.max(1) && b < n)
        .filter(|&(b, _)| !a.lyrics.is_some_and(|ix| mid_line(ix, a.form.seconds(b))))
        .filter_map(|(b, start)| {
            let left = label_at(a.form, b - 1)?;
            let voice = if sung_at(a.form, b - 1) && sung_at(a.form, b) { -0.3 } else { 0.0 };
            Some((b, a.form.seconds(b), left, lift(left, false) + if start { 0.3 } else { 0.0 } + voice))
        })
        .collect()
}

/// B's entries: phrase lines before [`IN_BY`] of it, none inside a sung line, scored by the learned lift of the
/// section it comes in on and a section start's bonus.
pub fn entries(b: Side) -> Vec<(usize, f64, Label, f32)> {
    let n = b.form.sections.last().map_or(0, |s| s.to);
    let by = ((n as f64 * IN_BY) as usize).max(1);
    lines_of(b.form)
        .into_iter()
        .filter(|&(x, _)| x < by)
        .filter(|&(x, _)| !b.lyrics.is_some_and(|ix| mid_line(ix, b.form.seconds(x))))
        .filter_map(|(x, start)| {
            let at = label_at(b.form, x)?;
            Some((x, b.form.seconds(x), at, lift(at, true) + if start { 0.3 } else { 0.0 }))
        })
        .collect()
}

/// The reply openers a sung answer starts with.
const REPLIES: &[&str] = &["i", "i'm", "yes", "no", "because", "cause", "εγω", "ναι", "οχι", "γιατι"];

/// The best wordplay between A's last line ending by `out_at` and B's first line starting from `in_at`.
pub fn wordplay(a: &Index, out_at: f64, a_bar: f64, b: &Index, in_at: f64, b_bar: f64) -> Option<Wordplay> {
    let reach_a = LINE_REACH * a_bar.max(0.5);
    let reach_b = LINE_REACH * b_bar.max(0.5);
    let ia = a.lines.iter().rposition(|l| l.t0 < out_at && l.t1 >= out_at - reach_a && sung_end(l) <= out_at + 0.25)?;
    let ib = b.lines.iter().position(|l| l.t0 >= in_at - 0.25 && l.t0 <= in_at + reach_b)?;
    let (la, lb) = (&a.lines[ia], &b.lines[ib]);
    let mut best: Option<Wordplay> = None;
    let mut offer = |play, wa: usize, wb: usize, score: f32| {
        let sure = 0.5 + 0.5 * la.conf.min(lb.conf).clamp(0.0, 1.0);
        let score = score * sure;
        if best.as_ref().is_none_or(|x| score > x.score) {
            let text = |l: &Line, w: usize| l.words.get(w).map_or_else(|| l.text.clone(), |x| x.text.clone());
            best = Some(Wordplay { play, a: (ia, wa), b: (ib, wb), a_text: text(la, wa), b_text: text(lb, wb), score });
        }
    };
    let title_in = |l: &Line, title: &[Box<str>]| {
        (!title.is_empty())
            .then(|| l.words.windows(title.len()).position(|w| w.iter().zip(title).all(|(w, t)| &w.stem == t)))
            .flatten()
    };
    if let Some(p) = title_in(la, &b.title_stems) {
        offer(Play::Title, p, 0, 1.0);
    }
    if let Some(p) = title_in(lb, &a.title_stems) {
        offer(Play::Title, la.words.len().saturating_sub(1), p, 0.85);
    }
    let last_a = la.words.len().saturating_sub(1);
    for (i, wa) in la.words.iter().enumerate() {
        if super::lyrics::stop(&wa.norm) || wa.stem.chars().count() < 3 {
            continue;
        }
        if let Some(j) = lb.words.iter().position(|wb| wb.stem == wa.stem) {
            let edge = if i == last_a { 0.15 } else { 0.0 } + if j == 0 { 0.1 } else { 0.0 };
            offer(Play::SameWord, i, j, 0.6 + edge);
        }
    }
    let last_b = lb.words.len().saturating_sub(1);
    // A one-vowel key rhymes in Greek, where it is the stressed last vowel; elsewhere ("me", "one") it is no rhyme.
    let greek = |l: &Line| l.words.last().is_some_and(|w| w.text.chars().any(|c| ('\u{370}'..='\u{3ff}').contains(&c)));
    let weak_ok = !(la.last_rhyme_weak || lb.last_rhyme_weak) || (greek(la) && greek(lb));
    if !la.last_rhyme.is_empty() && weak_ok && !la.words.is_empty() && !lb.words.is_empty() {
        let len = la.last_rhyme.chars().count() as f32;
        let weak = if la.last_rhyme_weak || lb.last_rhyme_weak { 0.6 } else { 1.0 };
        let differ = la.words[last_a].norm != lb.words[last_b].norm;
        if la.last_rhyme == lb.last_rhyme && differ {
            offer(Play::Rhyme, last_a, last_b, ((0.35 + 0.07 * len) * weak).min(0.75));
        } else if la.last_rhyme == lb.first_rhyme && la.words[last_a].norm != lb.words[0].norm {
            offer(Play::Rhyme, last_a, 0, ((0.4 + 0.07 * len) * weak).min(0.8));
        }
    }
    if matches!(la.kind, Kind::Question | Kind::Call) && lb.kind == Kind::Statement {
        let opener = lb.words.first().is_some_and(|w| REPLIES.contains(&&*w.norm));
        offer(Play::Answer, last_a, 0, if opener { 0.7 } else { 0.5 });
    }
    best
}

/// The best `keep` swaps from A into B, best first: every exit of A against every entry of B, each side's
/// cue lift plus the wordplay bonus, a sung line meeting a sung line marked down.
pub fn candidates(a: Side, b: Side, keep: usize) -> Vec<Point> {
    let (outs, ins) = (exits(a), entries(b));
    let mut all = Vec::with_capacity(outs.len() * ins.len());
    for &(o_bar, o_at, o_label, o_score) in &outs {
        for &(i_bar, i_at, i_label, i_score) in &ins {
            let words = match (a.lyrics, b.lyrics) {
                (Some(x), Some(y)) => wordplay(x, o_at, a.form.bar, y, i_at, b.form.bar),
                _ => None,
            };
            let clash = if sung_at(a.form, o_bar) && sung_at(b.form, i_bar) { 0.4 } else { 0.0 };
            let bonus = WORD_SHARE * words.as_ref().map_or(0.0, |w| w.score);
            all.push(Point {
                out_bar: o_bar,
                out_at: o_at,
                in_bar: i_bar,
                in_at: i_at,
                out_label: o_label,
                in_label: i_label,
                cue_out: o_score,
                cue_in: i_score,
                score: o_score + i_score + bonus - clash,
                words,
            });
        }
    }
    all.sort_by(|x, y| y.score.total_cmp(&x.score));
    all.truncate(keep);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::structure::{Section, VocalMap};
    use djsugar_engine::lyrics as lrc;

    fn form(labels: &[(Label, usize)], sung: &[bool]) -> Structure {
        let mut s = Structure { bar: 2.0, first: 0.0, source: "rules".into(), ..Default::default() };
        let mut at = 0;
        for &(label, len) in labels {
            s.sections.push(Section {
                from: at,
                to: at + len,
                label,
                confidence: 0.6,
                group: 0,
                energy: 0.5,
                vocal: 0.0,
                edge: None,
                lines: (0, 0),
            });
            at += len;
        }
        s.vocals =
            VocalMap { sung: (0..at).map(|b| sung.get(b).copied().unwrap_or(false)).collect(), ..Default::default() };
        s
    }

    fn index(title: &str, lines: &[(f64, f64, &str)]) -> Index {
        let lines: Vec<lrc::Line> = lines
            .iter()
            .map(|&(t0, t1, text)| lrc::Line {
                start: Some(t0),
                end: Some(t1),
                text: text.into(),
                ..Default::default()
            })
            .collect();
        let song = super::super::lyrics::Song {
            title,
            artist: "",
            lines: &lines,
            checked: false,
            grid: None,
            bars: None,
            phrases: &[],
            vocal: None,
        };
        Index::build(&song)
    }

    #[test]
    fn the_table_favours_intros_in_and_outros_out() {
        assert!(lift(Label::Intro, true) > 0.0 && lift(Label::Outro, false) > 0.0);
        assert!(lift(Label::Intro, false) < 0.0 && lift(Label::Outro, true) < 0.0);
    }

    #[test]
    fn no_point_lands_inside_a_sung_line() {
        let a = form(&[(Label::Intro, 8), (Label::Verse, 16), (Label::Chorus, 16), (Label::Outro, 8)], &[]);
        let b = form(&[(Label::Intro, 8), (Label::Verse, 16), (Label::Chorus, 16), (Label::Outro, 8)], &[]);
        // A sings across bar 40 (80 s), B across bar 8 (16 s).
        let ia = index("", &[(78.0, 83.0, "hold me through the night")]);
        let ib = index("", &[(15.0, 18.0, "under the city lights")]);
        let got = candidates(Side { form: &a, lyrics: Some(&ia) }, Side { form: &b, lyrics: Some(&ib) }, 200);
        assert!(!got.is_empty());
        assert!(got.iter().all(|p| p.out_bar != 40 && p.in_bar != 8));
        assert!(got.iter().all(|p| p.out_bar % 8 == 0 && p.in_bar % 8 == 0));
    }

    #[test]
    fn a_rhyme_and_a_shared_word_are_found_across_the_swap() {
        let a = index("", &[(70.0, 79.5, "we were dancing in the night")]);
        let b = index("", &[(80.0, 84.0, "under the light")]);
        let w = wordplay(&a, 80.0, 2.0, &b, 80.0, 2.0).expect("a rhyme");
        assert_eq!(w.play, Play::Rhyme);
        let b = index("", &[(80.0, 84.0, "night in my veins")]);
        let w = wordplay(&a, 80.0, 2.0, &b, 80.0, 2.0).expect("the same word");
        assert_eq!((w.play, &*w.b_text), (Play::SameWord, "night"));
        let a = index("", &[(70.0, 79.5, "you make me")]);
        let b = index("", &[(80.0, 84.0, "it's already one")]);
        assert_eq!(wordplay(&a, 80.0, 2.0, &b, 80.0, 2.0), None);
    }

    #[test]
    fn greek_rhymes_by_sound() {
        let a = index("", &[(70.0, 79.5, "μου λείπει η καρδιά")]);
        let b = index("", &[(80.0, 84.0, "πάμε ξανά")]);
        assert_eq!(wordplay(&a, 80.0, 2.0, &b, 80.0, 2.0).map(|w| w.play), Some(Play::Rhyme));
    }

    #[test]
    fn the_next_title_sung_by_a_wins_the_bonus() {
        let a = form(&[(Label::Intro, 8), (Label::Verse, 16), (Label::Chorus, 16), (Label::Outro, 8)], &[]);
        let b = form(&[(Label::Intro, 8), (Label::Verse, 16), (Label::Chorus, 16), (Label::Outro, 8)], &[]);
        let ia = index("", &[(60.0, 63.5, "and I'm waiting for the summer rain")]);
        let ib = index("Summer Rain", &[(16.5, 20.0, "drops on the window")]);
        let got = candidates(Side { form: &a, lyrics: Some(&ia) }, Side { form: &b, lyrics: Some(&ib) }, 500);
        let rank = |o: usize, i: usize| got.iter().position(|p| (p.out_bar, p.in_bar) == (o, i)).unwrap();
        let played = &got[rank(32, 8)];
        assert_eq!(played.words.as_ref().map(|w| w.play), Some(Play::Title));
        assert!(rank(32, 8) < rank(24, 8) && rank(32, 8) < rank(40, 8));
    }

    struct Read {
        name: String,
        form: Structure,
        index: Option<Index>,
    }

    /// One song file's form, read as a deck reads it (no stems), and its lyric index from a `.lrc` beside it.
    fn read_song(p: &std::path::Path) -> Option<Read> {
        use crate::flow::structure;
        let t = sugar_decode::file(p).ok()?;
        let per = crate::state::DETAIL_FRAMES;
        let detail = crate::state::bands(&t, per);
        let grid = sugar_analysis::grid(t.rate, &t.frames)?;
        let phrases = crate::automix::phrases(&detail, per, &grid, t.rate);
        let lines =
            std::fs::read_to_string(p.with_extension("lrc")).ok().and_then(|x| lrc::parse(&x)).unwrap_or_default();
        let aura = crate::flow::aura(&crate::flow::Facts {
            detail: &detail,
            per,
            grid: Some(grid),
            rate: t.rate,
            frames: t.frames.len(),
            key: None,
            phrases: &phrases,
            lufs: None,
            genre: None,
            stems: false,
            vocals: None,
            vocal_rate: 0.0,
            downbeats: &[],
            grid_fit: f32::NAN,
        });
        let lyric = structure::lyric_spans(&lines, Some(grid), &phrases);
        let from =
            structure::Sources { sound: Some((&t.frames, t.rate)), chroma: &[], stems: None, length: t.frames.len() };
        let form = structure::of_song(None, &aura, from, &lyric);
        let name = p.file_stem()?.to_string_lossy().into_owned();
        let title = name.split(" - ").nth(1).unwrap_or(&name).to_owned();
        let index = (!lines.is_empty()).then(|| {
            Index::build(&super::super::lyrics::Song {
                title: &title,
                artist: "",
                lines: &lines,
                checked: lines.iter().any(|l| !l.words.is_empty()),
                grid: Some(grid),
                bars: Some((form.bar, form.first)),
                phrases: &phrases,
                vocal: None,
            })
        });
        Some(Read { name, form, index })
    }

    /// Writes each listed song's sections, and the best points between songs listed one after another, as JSON
    /// lines: `FORM_LIST=list.txt FORM_OUT=out.jsonl cargo test --release -p djsugar form_dump -- --ignored`.
    #[test]
    #[ignore = "reads the songs FORM_LIST names"]
    fn form_dump() {
        let (Ok(list), Ok(out)) = (std::env::var("FORM_LIST"), std::env::var("FORM_OUT")) else { return };
        let mut text = String::new();
        let mut was: Vec<Read> = Vec::new();
        for path in std::fs::read_to_string(list).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty()) {
            let Some(r) = read_song(std::path::Path::new(path)) else {
                text += &format!("{}\n", serde_json::json!({ "path": path, "failed": true }));
                continue;
            };
            let sections: Vec<_> = r
                .form
                .sections
                .iter()
                .map(|s| serde_json::json!([r.form.seconds(s.from), r.form.seconds(s.to), s.label.name()]))
                .collect();
            text += &format!(
                "{}\n",
                serde_json::json!({ "path": path, "bar": r.form.bar, "first": r.form.first, "sections": sections })
            );
            for a in was.iter().filter(|a| a.index.is_some() && r.index.is_some()) {
                let (sa, sb) = (
                    Side { form: &a.form, lyrics: a.index.as_ref() },
                    Side { form: &r.form, lyrics: r.index.as_ref() },
                );
                let best: Vec<_> = candidates(sa, sb, usize::MAX)
                    .into_iter()
                    .filter(|p| p.words.is_some())
                    .take(3)
                    .map(|p| {
                        let w = p.words.unwrap();
                        let line = |ix: &Option<Index>, l: usize| ix.as_ref().map(|x| x.lines[l].text.to_string());
                        serde_json::json!({
                            "out_at": p.out_at, "out": p.out_label.name(), "in_at": p.in_at, "in": p.in_label.name(),
                            "score": p.score, "play": format!("{:?}", w.play), "a_word": &*w.a_text, "b_word": &*w.b_text,
                            "a_line": line(&a.index, w.a.0), "b_line": line(&r.index, w.b.0),
                        })
                    })
                    .collect();
                let top = candidates(sa, sb, 3)
                    .into_iter()
                    .map(|p| serde_json::json!([p.out_at, p.out_label.name(), p.in_at, p.in_label.name(), p.score]))
                    .collect::<Vec<_>>();
                text +=
                    &format!("{}\n", serde_json::json!({ "pair": [&a.name, &r.name], "top": top, "wordplay": best }));
            }
            was.push(r);
        }
        std::fs::write(out, text).unwrap();
    }

    /// Aftoktonia (97.1) into 9MM swapped mid-line, none clear: rap lines run back to back, so no bar line fell
    /// in a gap. A bar line a beat or less before a line's end is that line's end.
    #[test]
    fn a_bar_line_just_before_a_rap_line_end_is_clear() {
        let words = "ti les re ela tha deis pos paei auto to pragma";
        let ix = index("Aftoktonia", &[(7.5, 10.287, words), (10.3, 12.9, words)]);
        let a =
            super::super::Aura { bpm: 97.1, bar: 240.0 / 97.1, grid: true, ..super::super::timing::tests::bare(180.0) };
        let swap = 4.0 * a.bar;
        assert!(mid_line(&ix, swap), "0.4 s before the end is inside it by the plain test");
        assert!(!super::super::craft::mid_line(&a, Some(&ix), swap), "a beat is {:.2} s", a.bar / 4.0);
        assert!(super::super::craft::mid_line(&a, Some(&ix), swap - a.bar / 2.0));
    }
}
