//! Chords along the song: a marker whose name ends in a chord is one. Progressions of the song's key written as
//! such markers, the chords a clip plays read onto them, and the markers' chords played on a channel.

use super::super::pianoroll_chords::{KNOWN, named, offered};
use super::*;
use crate::create::arrange::{chord_word, key_of, section_name};
use crate::create::{MOST_STEPS, Marker, NAMES};

/// Progressions written a bar a chord, as steps of the key from 0: those of a major key, and of a minor one.
const PROGRESSIONS: [[[usize; 4]; 6]; 2] = [
    [[0, 4, 5, 3], [0, 5, 3, 4], [5, 3, 0, 4], [0, 3, 4, 3], [1, 4, 0, 5], [0, 3, 5, 4]],
    [[0, 5, 2, 6], [0, 6, 5, 6], [0, 3, 4, 0], [0, 5, 3, 4], [0, 2, 6, 5], [5, 6, 0, 0]],
];
/// The keys from C as a key with flats writes them, and the keys that are written so: F, Bb, Eb, Ab and Db major,
/// and the minor keys with as many flats.
const FLATS: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"];
const FLAT_KEYS: [[u8; 6]; 2] = [[5, 10, 3, 8, 1, 1], [2, 7, 0, 5, 10, 3]];
/// The key a chord played from the markers is laid about, and how hard it is struck.
pub(super) const CHORD_KEY: i32 = 55;
const CHORD_VEL: u8 = 92;
/// The C a bass line's roots are counted from.
const BASS_KEY: i32 = 36;
/// How far a chord's three keys must stand out of a bar's other pitches, of 1, to be named.
const CLEAR: f32 = 0.2;

impl Create {
    /// The rows of the chords' list: the progressions of the key, and what reads and plays the markers' chords.
    pub(super) fn chord_rows(&self, lead: Option<&Clip>) -> Vec<Row> {
        let p = &self.project;
        let mut v: Vec<Row> = progressions(p)
            .into_iter()
            .enumerate()
            .map(|(n, names)| row(names.join("  "), false, Sg::More(Mo::Chords(n as u8))))
            .collect();
        if lead.is_some_and(|c| matches!(c.kind, Kind::Pattern(_))) {
            v.push(row("Name the chords this clip plays", false, Sg::More(Mo::ReadChords)));
        }
        if lead.is_some_and(|c| self.has_form(c) && !c.reverse) {
            v.push(row("Name the chords heard in this song", false, Sg::More(Mo::HearChords)));
        }
        if p.markers.iter().any(|m| chord_of(&m.name).is_some()) {
            let on = p.channels.get(self.channel).map_or("", |c| c.name.as_str());
            v.push(row(format!("Play the markers' chords on {on}"), false, Sg::More(Mo::PlayChords)));
            v.push(row(format!("Play their bass on {on}"), false, Sg::More(Mo::PlayBass)));
            v.push(row("Take the chords off the markers", false, Sg::More(Mo::NoChords)));
        }
        v
    }

    /// The bars a progression is written over, in steps: the loop region, else four bars from the cursor's.
    fn chord_bars(&self) -> Vec<u32> {
        let p = &self.project;
        let bars = |from: u32, to: u32| p.beats(i64::from(from), i64::from(to)).into_iter().filter(|b| b.1);
        match p.looped {
            Some((from, to)) => bars(from, to).map(|b| b.0 as u32).take(64).collect(),
            // Four bars as the metre lane has them there, whatever their lengths.
            None => {
                let from = p.bar_start(self.cursor);
                bars(from, from + 4 * 256).map(|b| b.0 as u32).take(4).collect()
            }
        }
    }

    /// Writes progression `n` of the song's key along it: a marker a bar named by its chord, round and round over
    /// the loop region or four bars from the cursor. A marker already there keeps its name before the chord.
    pub(super) fn write_chords(&mut self, s: &mut State, n: usize) {
        let Some(names) = progressions(&self.project).into_iter().nth(n) else { return };
        let bars = self.chord_bars();
        if bars.is_empty() {
            return say(s, "No bar starts in the loop region: make it a bar or longer".into());
        }
        self.edit();
        for (k, &at) in bars.iter().enumerate() {
            name_chord(&mut self.project.markers, at, &names[k % names.len()]);
        }
        say(s, format!("{}, a bar each: Build > Chords plays them", names.join("  ")));
    }

    /// Names the chords heard in the leading audio clip's song on markers along it: each bar's pitches, as Flow
    /// kept them, matched to the nearest major or minor chord and moved by the clip's own pitch; a marker where
    /// the chord changes. A bar whose pitches make no clear chord is left unnamed.
    pub(super) fn hear_chords(&mut self, s: &mut State) {
        let Some(c) = self.clip.and_then(|i| self.project.clips.get(i)).cloned() else { return };
        let Some((form, w, per)) = self.heard_form(&c) else {
            return say(s, "Its sound is still being read: try again".into());
        };
        let (from, to) = (f64::from(c.at_ticks()), f64::from(c.end_ticks()));
        let mut found: Vec<(u32, String)> = Vec::new();
        let mut last = None;
        for (bar, pitches) in form.chroma.iter().enumerate() {
            let frame = (form.seconds(bar) * f64::from(w.rate())).max(0.0) as usize;
            let Some(tick) = heard_at(&c, frame, w.frames(), per).filter(|t| (from..to).contains(t)) else { continue };
            let Some((root, minor)) = triad_of(pitches) else { continue };
            let chord = ((i32::from(root) + c.pitch.round() as i32).rem_euclid(12) as u8, minor);
            if last.replace(chord) != Some(chord) {
                let name = format!("{}{}", NAMES[usize::from(chord.0)], if minor { "m" } else { "" });
                found.push(((tick as u32 + STEP / 2) / STEP, spelled(&self.project, &name)));
            }
        }
        if found.is_empty() {
            return say(s, "No clear chords were heard in it".into());
        }
        self.edit();
        unchord(&mut self.project.markers, (c.at, c.at + c.len));
        for (at, chord) in &found {
            name_chord(&mut self.project.markers, *at, chord);
        }
        say(s, format!("{} chords heard in it, on the markers: Build > Chords plays them", found.len()));
    }

    /// Takes the chords off the markers: one that named only a chord goes, one that names a section too keeps that.
    pub(super) fn clear_chords(&mut self, s: &mut State) {
        let named = self.project.markers.iter().filter(|m| chord_of(&m.name).is_some()).count();
        if named == 0 {
            return;
        }
        self.edit();
        unchord(&mut self.project.markers, (0, u32::MAX));
        say(s, format!("{named} chords taken off the markers"));
    }

    /// Names the chord the leading pattern clip plays in each of its bars on a marker there: what its tuned
    /// channels sound together, drums left out. A bar with no chord to name is left as it is.
    pub(super) fn read_chords(&mut self, s: &mut State) {
        let p = &self.project;
        let Some(c) = self.clip.and_then(|i| p.clips.get(i)) else { return };
        let Kind::Pattern(n) = c.kind else { return };
        let Some(pat) = p.patterns.get(n) else { return };
        let (c_at, c_end) = (c.at, c.at + c.len);
        // Each channel comes round on its own count, and only keys that are pitches make a chord.
        let round = |ch: usize| (pat.loop_of(ch) * STEP).max(1);
        let tuned = |ch: usize| p.channels.get(ch).is_some_and(|x| !x.mute && x.pitched());
        let bars: Vec<(u32, u32)> = {
            // From where the clip starts, then from every bar line inside it.
            let lines = p.beats(i64::from(c.at) + 1, i64::from(c.at + c.len)).into_iter().filter(|b| b.1);
            let starts: Vec<u32> = [c.at].into_iter().chain(lines.map(|b| b.0 as u32)).collect();
            starts.iter().enumerate().map(|(k, &a)| (a, starts.get(k + 1).copied().unwrap_or(c.at + c.len))).collect()
        };
        let mut found: Vec<(u32, String)> = Vec::new();
        for (from, to) in bars {
            // The bar as each channel counts its own time, which comes round along the clip.
            let (into, len) = (from.saturating_sub(c.at) * STEP + c.offset_ticks(), (to - from) * STEP);
            let sounds = |ch: usize| {
                let round = round(ch);
                move |note: &&Note| {
                    let at = (note.at % round + round - into % round) % round;
                    !note.mute && note.at < round && (at < len || at + note.len > round)
                }
            };
            let keys =
                (0..pat.notes.len()).filter(|&ch| tuned(ch)).flat_map(|ch| pat.notes[ch].iter().filter(sounds(ch)));
            if let Some(name) = named(keys.map(|x| x.pitch)) {
                found.push((from, spelled(p, &name)));
            }
        }
        if found.is_empty() {
            return say(s, "No chord to name in it: two keys or more of a tuned channel make one".into());
        }
        self.edit();
        unchord(&mut self.project.markers, (c_at, c_end));
        for (at, chord) in &found {
            name_chord(&mut self.project.markers, *at, chord);
        }
        say(s, format!("{} bars named by their chords", found.len()));
    }

    /// Plays the chords the markers name on the open channel: a pattern of its own, each chord held to the next
    /// one (a marker that names none does not stop it) and laid near the one before, on a clip under the song from
    /// the first chord on, for as long as a pattern can be. With `bass`, only their roots, low.
    pub(super) fn play_chords(&mut self, s: &mut State, bass: bool) {
        let p = &self.project;
        let end = p.looped.map_or(p.song_steps(), |l| l.1).max(p.markers.last().map_or(0, |m| m.at + p.bar_steps()));
        let named: Vec<(u32, Chord)> = p.markers.iter().filter_map(|m| Some((m.at, chord_of(&m.name)?))).collect();
        let Some(&(first, _)) = named.first() else {
            return say(s, "No marker names a chord yet: write a progression, or name markers Am, F, C7".into());
        };
        let last = end.min(first + MOST_STEPS);
        let (mut notes, mut about, mut played) = (Vec::new(), CHORD_KEY, 0);
        for (k, &(from, (root, steps))) in named.iter().enumerate().filter(|n| n.1.0 < last) {
            let to = named.get(k + 1).map_or(end, |n| n.0).min(last);
            let keys = if bass { vec![BASS_KEY + i32::from(root)] } else { voiced(root, steps, about) };
            about = keys.iter().sum::<i32>() / keys.len().max(1) as i32;
            let len = (to - from).max(1) * STEP;
            notes.extend(keys.iter().map(|&k| Note::new((from - first) * STEP, len, k.clamp(0, 127) as u8, CHORD_VEL)));
            played += 1;
        }
        let (channel, track) = (self.channel, self.free_track(first, last - first));
        self.edit();
        let p = &mut self.project;
        let n = p.add_pattern();
        p.patterns[n].name = if bass { "Bass line" } else { "Chords" }.into();
        p.patterns[n].resize(last - first);
        if let Some(slot) = p.patterns[n].notes.get_mut(channel) {
            *slot = notes;
        }
        p.clips.push(Clip::new(track, first, last - first, Kind::Pattern(n)));
        let i = p.clips.len() - 1;
        let name = p.channels.get(channel).map_or(String::new(), |c| c.name.clone());
        self.choose(vec![i], Some(i));
        self.show_clip(i);
        let rest = if played < named.len() { ", as far as one pattern goes" } else { "" };
        let what = if bass { "roots" } else { "chords" };
        say(s, format!("{played} {what} on {name}{rest}: open the clip to play them your way"));
    }
}

/// The major or minor chord a bar's twelve pitches (from C, 0 to 255) make most clearly: its root and whether it
/// is minor. None when its three keys do not stand out of the rest.
pub(super) fn triad_of(pitches: &[u8; 12]) -> Option<(u8, bool)> {
    let at = |key: usize| f32::from(pitches[key % 12]) / 255.0;
    let all: f32 = (0..12).map(at).sum();
    let clear = |root: usize, third: usize| {
        let own = at(root) + at(root + third) + at(root + 7);
        own / 3.0 - (all - own) / 9.0
    };
    let chords = (0..12).flat_map(|root| [(clear(root, 4), root, false), (clear(root, 3), root, true)]);
    let best = chords.max_by(|a, b| a.0.total_cmp(&b.0))?;
    (best.0 > CLEAR).then_some((best.1 as u8, best.2))
}

/// Takes the chords off the markers from step `from` up to `to`: one that named only a chord goes, one that names
/// a section too keeps that.
fn unchord(markers: &mut Vec<Marker>, (from, to): (u32, u32)) {
    let within = |m: &Marker| (from..to).contains(&m.at) && chord_of(&m.name).is_some();
    // A marker with no name at all names no chord: it stays.
    markers.retain(|m| !(within(m) && section_name(&m.name).is_empty()));
    markers.iter_mut().filter(|m| within(m)).for_each(|m| m.name = section_name(&m.name).to_owned());
}

/// Puts section `name` on the marker at step `at`: before the chord of one that only names a chord, on a new one
/// where there is none; a marker that names a section already keeps its name. False when nothing changed.
pub(super) fn name_section(markers: &mut Vec<Marker>, at: u32, name: &str) -> bool {
    match markers.iter_mut().find(|m| m.at == at) {
        Some(m) if section_name(&m.name).is_empty() && !m.name.is_empty() => m.name = format!("{name} {}", m.name),
        Some(_) => return false,
        None => {
            let i = markers.partition_point(|m| m.at < at);
            markers.insert(i, Marker { at, name: name.to_owned() });
        }
    }
    true
}

/// Writes `chord` on the marker at step `at`, after the section it names if any; with none there, on a new one.
fn name_chord(markers: &mut Vec<Marker>, at: u32, chord: &str) {
    match markers.iter_mut().find(|m| m.at == at) {
        Some(m) => m.name = format!("{} {chord}", section_name(&m.name)).trim_start().to_owned(),
        None => {
            let i = markers.partition_point(|m| m.at < at);
            markers.insert(i, Marker { at, name: chord.to_owned() });
        }
    }
}

/// The progressions offered in the song's key, each as the names of its four chords.
fn progressions(p: &Project) -> Vec<Vec<String>> {
    let chords = offered(p.root, p.scale).0;
    let named = |steps: &[usize; 4]| steps.iter().filter_map(|&d| Some(spelled(p, &chords.get(d)?.name))).collect();
    PROGRESSIONS[usize::from(minor(p))].iter().map(named).filter(|names: &Vec<String>| names.len() == 4).collect()
}

/// Whether the song's key is a minor one: its first chord is.
fn minor(p: &Project) -> bool {
    offered(p.root, p.scale).0.first().is_some_and(|c| c.name.ends_with('m'))
}

/// A chord's name as the song's key writes it: with flats where the key has them ("G#" is "Ab" in C minor).
fn spelled(p: &Project, name: &str) -> String {
    if !FLAT_KEYS[usize::from(minor(p))].contains(&(p.root % 12)) {
        return name.to_owned();
    }
    let flat = |part: &str| match key_of(part) {
        Some((key, rest)) if part[1..].starts_with('#') => format!("{}{rest}", FLATS[usize::from(key)]),
        _ => part.to_owned(),
    };
    name.split('/').map(flat).collect::<Vec<_>>().join("/")
}

/// A chord: its root from C and its steps over it.
pub(super) type Chord = (u8, &'static [u8]);

/// The chord a marker's name ends in ("Am", "Verse F#m7", "Bb"; "C/E" is C whatever its bass).
pub(super) fn chord_of(name: &str) -> Option<Chord> {
    let (root, end) = chord_word(name.split_whitespace().next_back()?)?;
    Some((root, KNOWN.iter().find(|k| k.1 == end)?.0))
}

/// The keys of the chord of `steps` over `root` (from C), turned and set in the octave that brings them nearest
/// to `about`, so one chord leads into the next with little movement.
pub(super) fn voiced(root: u8, steps: &[u8], about: i32) -> Vec<i32> {
    let close: Vec<i32> = steps.iter().map(|&s| 48 + i32::from(root) + i32::from(s)).collect();
    let middle = |keys: &[i32]| keys.iter().sum::<i32>() / keys.len().max(1) as i32;
    let mut best = close.clone();
    for turn in 0..close.len() {
        for octave in [-12, 0, 12] {
            let mut keys: Vec<i32> = close.iter().map(|k| k + octave).collect();
            keys[..turn].iter_mut().for_each(|k| *k += 12);
            keys.sort_unstable();
            if (middle(&keys) - about).abs() < (middle(&best) - about).abs() {
                best = keys;
            }
        }
    }
    best
}
