//! SFZ: a text of regions, each a list of `name=value`, taking what it does not say from its group, master and
//! global.

use std::collections::HashMap;

use super::{Multi, key_named};
use crate::instrument::region::{Envelope, Looping, Pass, Region, Tone};

type Said = HashMap<String, String>;

/// How deep files may take in other files, and how long the whole text may get.
const DEEPEST: usize = 8;
const LONGEST: usize = 16 << 20;

/// The text with comments out and the files it takes in put in place, `get` reading each.
fn gather(text: &str, get: &dyn Fn(&str) -> Option<String>, deep: usize, out: &mut String) {
    let mut rest = text;
    let mut clean = String::with_capacity(text.len());
    while let Some(at) = rest.find("/*") {
        clean.push_str(&rest[..at]);
        rest = rest[at..].find("*/").map_or("", |end| &rest[at + end + 2..]);
    }
    clean.push_str(rest);
    for line in clean.lines() {
        let line = line.split("//").next().unwrap_or_default();
        let taken = line.trim_start().strip_prefix("#include").and_then(|l| l.split('"').nth(1));
        match taken {
            Some(name) if deep < DEEPEST && out.len() < LONGEST => {
                if let Some(more) = get(name) {
                    gather(&more, get, deep + 1, out);
                }
            }
            Some(_) => {}
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
}

/// `line` with each `$name` that was defined put in, the longest names first.
fn filled(line: &str, defined: &[(String, String)]) -> String {
    let mut line = line.to_owned();
    if line.contains('$') {
        for (name, value) in defined {
            line = line.replace(name.as_str(), value);
        }
    }
    line
}

/// The `name=value` pairs of a stretch of text; a value runs to the next name, so file names keep their spaces.
fn pairs(line: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut rest = line;
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq].rsplit(char::is_whitespace).next().unwrap_or_default();
        let after = &rest[eq + 1..];
        let end = after.find('=').map_or(after.len(), |next| after[..next].rfind(char::is_whitespace).unwrap_or(next));
        out.push((name.to_ascii_lowercase(), after[..end].trim().to_owned()));
        rest = &after[end..];
    }
    out
}

fn number(s: &Said, name: &str) -> Option<f32> {
    s.get(name)?.parse().ok().filter(|v: &f32| v.is_finite())
}

fn key(s: &Said, name: &str) -> Option<i32> {
    let v = s.get(name)?;
    v.parse().ok().or_else(|| key_named(v).map(i32::from))
}

/// The sound groups by number, as the places the regions keep.
fn group(groups: &mut Vec<i64>, n: i64) -> u8 {
    let at = groups.iter().position(|g| *g == n).unwrap_or_else(|| {
        groups.push(n);
        groups.len() - 1
    });
    (at + 1).min(255) as u8
}

fn region(s: &Said, shift: i32) -> Option<Region> {
    let f = |name: &str| number(s, name);
    let at = |name: &str| f(name).filter(|v| *v >= 0.0).map(|v| v as usize);
    if s.get("trigger").is_some_and(|t| t.starts_with("release")) || f("end") == Some(-1.0) {
        return None;
    }
    let one = key(s, "key");
    let bound = |name: &str, plain: i32| key(s, name).or(one).unwrap_or(plain);
    let (low, high) = (bound("lokey", 0) + shift, bound("hikey", 127) + shift);
    // A region without keys is played by controllers only.
    if high < 0 || low > 127 || high < low {
        return None;
    }
    let root = key(s, "pitch_keycenter").or(one).unwrap_or(60) + shift;
    let velocity = |name: &str, plain: f32| f(name).unwrap_or(plain).clamp(0.0, 127.0) as u8;
    let looping = match s.get("loop_mode").or_else(|| s.get("loopmode")).map(String::as_str) {
        Some("loop_continuous") => Some(Looping::Forward),
        Some("loop_sustain") => Some(Looping::Held),
        Some(_) => Some(Looping::Off),
        None => None,
    };
    let loop_frames = at("loop_start").or_else(|| at("loopstart")).zip(at("loop_end").or_else(|| at("loopend")));
    let ms = |name: &str, plain: f32| f(name).unwrap_or(plain).clamp(0.0, 100.0) * 1000.0;
    let cents = f("tune").or_else(|| f("pitch")).unwrap_or(0.0);
    let tone = f("cutoff").map(|cutoff| {
        let pass = match s.get("fil_type").map(String::as_str) {
            Some(t) if t.starts_with("hpf") => Pass::High,
            Some(t) if t.starts_with("bpf") => Pass::Band,
            Some(t) if t.starts_with("brf") => Pass::Notch,
            _ => Pass::Low,
        };
        let resonance = (f("resonance").unwrap_or(0.0) / 40.0).clamp(0.0, 1.0);
        Tone { pass, cutoff: cutoff.clamp(20.0, 20_000.0), resonance }
    });
    let turns = f("seq_length").filter(|n| *n >= 2.0).map(|n| n.min(100.0) as u8);
    Some(Region {
        sample: 0,
        from: at("offset").unwrap_or(0),
        to: at("end").filter(|e| *e > 0).map(|e| e + 1),
        keys: (low.max(0) as u8, high.min(127) as u8),
        velocities: (velocity("lovel", 1.0).max(1), velocity("hivel", 127.0)),
        root: Some(root.clamp(0, 127) as u8),
        track: f("pitch_keytrack").unwrap_or(100.0) / 100.0,
        tune: cents / 100.0 + f("transpose").unwrap_or(0.0),
        gain_db: f("volume").unwrap_or(0.0).clamp(-144.0, 24.0),
        touch: f("amp_veltrack").map(|t| (t / 100.0).clamp(0.0, 1.0)),
        pan: (f("pan").unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0),
        looping,
        loop_frames: loop_frames.map(|(a, b)| (a, b + 1)),
        loop_fade: ms("loop_crossfade", 0.0),
        reverse: s.get("direction").is_some_and(|d| d == "reverse"),
        one_shot: s.get("loop_mode").or_else(|| s.get("loopmode")).is_some_and(|m| m == "one_shot"),
        choke: 0,
        turn: turns.map(|n| ((f("seq_position").unwrap_or(1.0).max(1.0) as u8 - 1).min(n - 1), n)),
        chance: (f("lorand").unwrap_or(0.0), f("hirand").unwrap_or(1.0)),
        envelope: Some(Envelope {
            delay: ms("ampeg_delay", 0.0),
            attack: ms("ampeg_attack", 0.0),
            hold: ms("ampeg_hold", 0.0),
            decay: ms("ampeg_decay", 0.0),
            sustain: (f("ampeg_sustain").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0),
            release: ms("ampeg_release", 0.02),
        }),
        tone,
        bpm: None,
    })
}

/// The regions of an SFZ `text`, `get` reading the files it takes in.
pub fn from_sfz(text: &str, get: &dyn Fn(&str) -> Option<String>) -> Multi {
    let mut whole = String::new();
    gather(text, get, 0, &mut whole);
    let mut defined: Vec<(String, String)> = Vec::new();
    // What the global, the master and the group say, the control header, and the region being read.
    let mut said: [Said; 5] = Default::default();
    const CONTROL: usize = 3;
    const REGION: usize = 4;
    let mut level = None;
    let (mut out, mut groups) = (Multi::default(), Vec::new());
    // Each region's own group, and the one that cuts it.
    let mut cuts: Vec<(Option<i64>, Option<i64>)> = Vec::new();
    let mut places: HashMap<String, u32> = HashMap::new();
    let mut finish = |said: &mut [Said; 5]| {
        let own = std::mem::take(&mut said[REGION]);
        let mut all = said[0].clone();
        for s in [&said[1], &said[2], &own] {
            all.extend(s.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        let control = &said[CONTROL];
        let shift =
            number(control, "note_offset").unwrap_or(0.0) + 12.0 * number(control, "octave_offset").unwrap_or(0.0);
        let Some(sample) = all.get("sample").filter(|s| !s.starts_with('*') && !s.is_empty()) else { return };
        let Some(mut r) = region(&all, shift.clamp(-127.0, 127.0) as i32) else { return };
        let file = format!("{}{sample}", control.get("default_path").map_or("", String::as_str)).replace('\\', "/");
        r.sample = *places.entry(file).or_insert_with_key(|f| {
            out.files.push(f.clone());
            out.files.len() as u32 - 1
        });
        let whole = |name: &str| number(&all, name).map(|v| v as i64).filter(|g| *g != 0);
        cuts.push((whole("group").or_else(|| whole("polyphony_group")), whole("off_by").or_else(|| whole("offby"))));
        out.regions.push(r);
    };
    for line in whole.lines() {
        if let Some(d) = line.trim_start().strip_prefix("#define") {
            let mut words = d.split_whitespace();
            if let (Some(name), Some(value)) = (words.next(), words.next()) {
                defined.retain(|d| d.0 != name);
                defined.push((name.to_owned(), value.to_owned()));
                defined.sort_by_key(|d| std::cmp::Reverse(d.0.len()));
            }
            continue;
        }
        let line = filled(line, &defined);
        // Each header, with what follows it on the line.
        for (i, part) in line.split('<').enumerate() {
            let mut told = part;
            if i > 0 {
                let Some((header, after)) = part.split_once('>') else { continue };
                if level == Some(REGION) {
                    finish(&mut said);
                }
                let to = match header.trim() {
                    "global" => Some(0),
                    "master" => Some(1),
                    "group" => Some(2),
                    "control" => Some(CONTROL),
                    "region" => Some(REGION),
                    _ => None,
                };
                // A header takes back what those under it said.
                if let Some(n) = to.filter(|n| *n < CONTROL) {
                    said[n..CONTROL].iter_mut().for_each(HashMap::clear);
                }
                level = to;
                told = after;
            }
            if let Some(n) = level {
                said[n].extend(pairs(told));
            }
        }
    }
    if level == Some(REGION) {
        finish(&mut said);
    }
    // A group that something is cut by, and those it cuts, choke each other.
    for (r, (own, by)) in out.regions.iter_mut().zip(&cuts) {
        let cutter = own.filter(|g| cuts.iter().any(|c| c.1 == Some(*g)));
        if let Some(g) = by.or(cutter) {
            r.choke = group(&mut groups, g);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_take_what_they_do_not_say_from_the_headers_over_them() {
        let text = r#"
            // A kit and a piano
            <control> default_path=samples\ note_offset=0
            #define $REL 0.5
            <global> ampeg_release=$REL volume=-3 /* over
            lines */
            <group> lovel=1 hivel=63
            <region> sample=piano soft C4.wav key=c4 tune=-50
            <region> sample=piano soft G4.wav lokey=62 hikey=g5 pitch_keycenter=67 loop_mode=loop_sustain loop_start=10 loop_end=99
            <group> volume=0
            <region> sample=hat closed.wav key=42 amp_veltrack=50 group=1 off_by=1 loop_mode=one_shot
            <region> sample=hat open.wav key=46 group=1 off_by=1 seq_length=2 seq_position=2 cutoff=800 fil_type=hpf_2p
            <region> sample=*sine key=50
            <region> sample=up.wav key=51 trigger=release
            #include "more.sfz"
        "#;
        let m = from_sfz(text, &|name| (name == "more.sfz").then(|| "<region> sample=piano soft C4.wav key=72".into()));
        assert_eq!(m.files[..2], ["samples/piano soft C4.wav", "samples/piano soft G4.wav"]);
        assert_eq!((m.files.len(), m.regions.len()), (4, 5));
        let r = &m.regions;
        assert_eq!((r[0].keys, r[0].velocities, r[0].tune, r[0].gain_db), ((60, 60), (1, 63), -0.5, -3.0));
        assert_eq!(r[0].envelope.unwrap().release, 500.0);
        assert_eq!((r[1].keys, r[1].root), ((62, 79), Some(67)));
        assert_eq!((r[1].looping, r[1].loop_frames), (Some(Looping::Held), Some((10, 100))));
        assert_eq!((r[2].touch, r[3].touch), (Some(0.5), None));
        assert!(r[2].one_shot && r[2].choke == 1 && r[3].choke == 1 && r[0].choke == 0);
        assert_eq!((r[2].velocities, r[2].gain_db), ((1, 127), 0.0), "the group before is forgotten");
        assert_eq!((r[3].turn, r[3].tone.unwrap().pass), (Some((1, 2)), Pass::High));
        assert_eq!((r[4].sample, r[4].keys), (0, (72, 72)), "a file named twice is one");
    }

    #[test]
    fn broken_text_gives_what_it_can() {
        for t in [
            "",
            "<region>",
            "<region> sample=",
            "<region sample=a.wav",
            "= = =",
            "/* <region> sample=a.wav",
            "<region> sample=a.wav hikey=-1",
        ] {
            assert!(from_sfz(t, &|_| None).regions.is_empty(), "{t}");
        }
        let round = from_sfz("#include \"a\"\n<region> sample=a.wav", &|_| Some("#include \"a\"".into()));
        assert_eq!(round.regions.len(), 1, "a file that takes itself in ends");
    }
}
