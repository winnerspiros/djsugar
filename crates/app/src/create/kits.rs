//! Drum kits: the ready ones, the player's own kept as files, and folders of drum samples, each sample put on the
//! pad its name says.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::pads::{BANK, DEPTH, ENTRIES, Kit, Loop, PADS, Pad, Source, audio_in};
use super::{Channel, Clip, Ear, Kind, Project, Sound};
use djsugar_studio::param::Slot;

pub use djsugar_studio::instrument::kits::{names, ready};

/// The folder kits are kept in.
pub fn dir() -> Option<PathBuf> {
    super::projects_dir().map(|d| d.join("kits"))
}

fn named(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// The kits kept in `dir`, by name.
pub fn kept(dir: &Path) -> Vec<(String, PathBuf)> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut v: Vec<_> = files.filter(|p| p.extension().is_some_and(|x| x == "json")).map(|p| (named(&p), p)).collect();
    v.sort_by_key(|x| x.0.to_lowercase());
    v
}

/// Keeps `kit` in `dir` under `name`; its file. One there already is left alone.
pub fn keep(kit: &Kit, name: &str, dir: &Path) -> Result<PathBuf, String> {
    let mut kit = kit.clone();
    // A strip is the project's, not the kit's.
    kit.pads.iter_mut().for_each(|p| p.strip = None);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let name = crate::prepare::mix::export::file_name("{name}", name, "", "");
    let path = super::render::free(dir, &name, "json");
    let text = serde_json::to_string(&kit).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub fn load(path: &Path) -> Option<Kit> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// A kit with its files' sounds read, so that what plays it need not wait for them, and how many would not be.
#[derive(Debug)]
pub struct Read {
    pub kit: Kit,
    pub sounds: Vec<(PathBuf, Arc<djsugar_studio::Sample>)>,
    pub gone: usize,
}

impl Read {
    pub fn of(mut kit: Kit) -> Self {
        let files: std::collections::BTreeSet<PathBuf> = kit.files().map(|f| f.clone()).collect();
        let all = files.len();
        let sounds: Vec<_> =
            files.into_iter().filter_map(|f| super::pads::read(&f).map(|s| (f, Arc::new(s)))).collect();
        Self { gone: all - sounds.len(), kit, sounds }
    }
}

/// The words a drum sample's name has, and the pad each belongs on; the first that is there decides.
const WORDS: [(&[&str], usize); 18] = [
    (&["openhat", "openhihat", "hatopen", "hihatopen", "ohh", "oh"], 10),
    (&["pedalhat", "hatpedal", "phh"], 8),
    (&["closedhat", "hihat", "hat", "hats", "hh", "chh", "ch"], 6),
    (&["kick", "kik", "bd", "bassdrum", "kk"], 0),
    (&["rimshot", "rim", "sidestick", "stick", "rs"], 1),
    (&["snare", "sd", "sn", "snr"], 2),
    (&["clap", "claps", "cp", "handclap", "snap", "snaps"], 3),
    (&["floortom", "tomfloor"], 5),
    (&["lowtom", "tomlow", "lt", "tomlo", "ltom"], 7),
    (&["midtom", "tommid", "mt", "mtom"], 9),
    (&["hightom", "tomhigh", "hitom", "tomhi", "ht", "htom"], 11),
    (&["tom", "toms"], 9),
    (&["ride"], 15),
    (&["crash", "cymbal", "cym", "splash", "china"], 13),
    (&["perc", "percussion", "shaker", "cowbell", "conga", "bongo", "tamb", "tambourine", "clave", "block"], 14),
    // Said of other drums too: alone they are a hat's.
    (&["open"], 10),
    (&["pedal", "foot"], 8),
    (&["closed"], 6),
];

/// The pad of a bank a sample called `name` belongs on: found by its words, whole or two run together, so that
/// "Kick_01", "BD 3" and "open-hat" all are.
fn place(name: &str) -> Option<usize> {
    let mut words: Vec<String> = vec![String::new()];
    let mut last = ' ';
    for c in name.chars() {
        // "SnareTight" is two words.
        if !c.is_alphabetic() || (c.is_uppercase() && last.is_lowercase()) {
            words.push(String::new());
        }
        if c.is_alphabetic()
            && let Some(w) = words.last_mut()
        {
            w.extend(c.to_lowercase());
        }
        last = c;
    }
    words.retain(|w| !w.is_empty());
    let pairs: Vec<String> = words.windows(2).map(|w| w.concat()).collect();
    let is = |of: &[&str]| words.iter().chain(&pairs).any(|w| of.contains(&w.as_str()));
    // A pair says more than either of its words: "open hat" is no closed one.
    let at = WORDS.iter().find(|(of, _)| is(of))?.1;
    // A hat is what else is said of it, wherever in the name.
    let how = WORDS[WORDS.len() - 3..].iter().find(|(of, _)| at == 6 && is(of));
    Some(how.map_or(at, |w| w.1))
}

/// A kit of the samples in `files`: each on the pad its name says, a second of a kind on the same pad of the next
/// bank, and those that say nothing on the pads left over.
pub fn of_files(files: &[PathBuf]) -> Kit {
    let mut kit = Kit::default();
    let mut rest = Vec::new();
    let free = |kit: &Kit, i: usize| kit.pads.get(i).is_none_or(|p| p.layers.is_empty());
    for f in files {
        let name = named(f);
        let on = place(&name).and_then(|at| (at..PADS).step_by(BANK).find(|&i| free(&kit, i)).map(|i| (at, i)));
        let Some((at, i)) = on else {
            rest.push((name, f));
            continue;
        };
        let choke = u8::from(matches!(at, 6 | 8 | 10));
        *kit.pad_mut(i) = Pad { choke, ..Pad::of(&name, Source::File(f.clone())) };
    }
    for (name, f) in rest {
        let Some(i) = kit.free() else { break };
        *kit.pad_mut(i) = Pad::of(&name, Source::File(f.clone()));
    }
    kit.pad_mut(BANK - 1);
    kit
}

/// The folders in `dirs` that hold a drum kit: three kinds of drum at least, by their files' names.
pub fn find(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let (mut found, mut looked) = (Vec::new(), 0);
    let mut todo: Vec<(PathBuf, usize)> = dirs.into_iter().map(|d| (d, 0)).collect();
    let mut seen = std::collections::HashSet::new();
    while let Some((dir, deep)) = todo.pop() {
        if !seen.insert(dir.clone()) || looked > ENTRIES {
            continue;
        }
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            looked += 1;
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            if deep < DEPTH && !hidden && e.file_type().is_ok_and(|k| k.is_dir()) {
                todo.push((e.path(), deep + 1));
            }
        }
        let kinds: std::collections::HashSet<usize> = audio_in(&dir).iter().filter_map(|f| place(&named(f))).collect();
        if kinds.len() >= 3 {
            found.push(dir);
        }
    }
    found.sort_by_cached_key(|p| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
    found
}

impl Project {
    /// A channel of its own for pad `i` of channel `c`, after the others: its settings, its strip and its notes in
    /// every pattern, the channel's steps when `steps`, and what is layered under it when `layers`. None for an empty
    /// pad.
    fn part_pad(&mut self, c: usize, i: usize, steps: bool, layers: bool) -> Option<usize> {
        let ch = self.channels.get(c)?.clone();
        let Sound::Kit(kit) = &ch.sound else { return None };
        let pad = kit.pads.get(i).filter(|p| !p.layers.is_empty())?;
        let key = kit.key_of(i);
        let own = Pad { key: Some(key), strip: None, mute: false, solo: false, ..pad.clone() };
        // Cut from loops, it still follows the song's tempo as they did.
        let plays = |l: &Loop| pad.layers.iter().any(|x| matches!(&x.source, Source::File(f) if *f == l.file));
        let mut more: Vec<Loop> = kit.loops().into_iter().filter(plays).collect();
        let first = kit.loop_of(i).and_then(|l| more.iter().position(|m| *m == l));
        let open = first.map(|at| more.remove(at));
        let alone = Kit {
            pads: vec![own],
            bpm: open.as_ref().and_then(|l| l.bpm),
            fit: open.as_ref().is_some_and(|l| l.fit),
            cut: open.map(|l| l.file),
            more,
        };
        let name = if pad.name.is_empty() { format!("Pad {}", i + 1) } else { pad.name.clone() };
        let n = self.add_channel(&name, Sound::Kit(alone.clone()));
        self.channels[n] = Channel {
            id: self.channels[n].id,
            strip: pad.strip.unwrap_or(ch.strip),
            name,
            sound: Sound::Kit(alone),
            colour: pad.colour,
            mute: ch.mute || pad.mute || (kit.pads.iter().any(|p| p.solo) && !pad.solo),
            layers: if layers { ch.layers.clone() } else { Vec::new() },
            ..ch.clone()
        };
        // What plays the pads from another channel plays this one there too. Its steps play the first pad alone, and
        // would play this one with it: where it has some, this one is left out unless it has notes for it.
        for o in 0..self.channels.len() {
            let steps_there = self.patterns.iter().any(|p| p.steps.get(o).is_some_and(|r| r.iter().any(|v| *v > 0)));
            let noted =
                || self.patterns.iter().any(|p| p.notes.get(o).is_some_and(|r| r.iter().any(|x| x.pitch == key)));
            if self.channels[o].layers.contains(&c) && (steps || !steps_there || noted()) {
                self.channels[o].layers.push(n);
            }
        }
        for p in &mut self.patterns {
            p.notes[n] = p.notes[c].iter().filter(|n| n.pitch == key).copied().collect();
            if steps {
                p.steps[n] = p.steps[c].clone();
                p.hits[n] = p.hits[c].clone();
            }
            p.loops[n] = p.loops[c];
        }
        self.share_rides(c, n);
        Some(n)
    }

    /// What moves channel `c`'s knobs moves those of channel `n`, new now, too: copies on tracks that are free there and
    /// muted or soloed as the first ones' are, new ones where there are none.
    fn share_rides(&mut self, c: usize, n: usize) {
        let mut ways: Vec<(bool, bool)> = self.tracks.iter().map(|t| (t.mute, t.solo)).collect();
        let used = self.all_clips().flatten().map(|x| x.track + 1).max().unwrap_or(0);
        ways.resize(ways.len().max(used), (false, false));
        let had = ways.len();
        for clips in self.all_clips() {
            for k in 0..clips.len() {
                let mut ride = clips[k].clone();
                let Kind::Automation { param, .. } = &mut ride.kind else { continue };
                if (param.slot, usize::from(param.strip)) != (Slot::Source, c) {
                    continue;
                }
                param.strip = n as u16;
                let over = |x: &Clip| x.at < ride.at + ride.len && ride.at < x.at + x.len;
                let (way, free) = (ways[ride.track], |t: usize| !clips.iter().any(|x| x.track == t && over(x)));
                ride.track = (0..ways.len()).find(|&t| ways[t] == way && free(t)).unwrap_or_else(|| {
                    ways.push(way);
                    ways.len() - 1
                });
                clips.push(ride);
            }
        }
        for (t, way) in ways.into_iter().enumerate().skip(had) {
            let t = self.track_mut(t);
            (t.mute, t.solo) = way;
        }
    }

    /// Whether pad `i` of channel `c` and another cut each other off, which they do on one channel only.
    pub fn pad_chokes(&self, c: usize, i: usize) -> bool {
        let Some(Sound::Kit(kit)) = self.channels.get(c).map(|ch| &ch.sound) else { return false };
        let cut = |a: &Pad, b: &Pad| b.choke > 0 && (a.choke == b.choke || a.cuts == b.choke);
        let Some(pad) = kit.pads.get(i).filter(|p| !p.layers.is_empty()) else { return false };
        let others = kit.pads.iter().enumerate().filter(|(k, p)| *k != i && !p.layers.is_empty());
        others.into_iter().any(|(_, p)| cut(pad, p) || cut(p, pad))
    }

    /// Pad `i` of channel `c` taken out to a channel of its own with its notes; that channel.
    pub fn pad_to_channel(&mut self, c: usize, i: usize) -> Option<usize> {
        let Sound::Kit(kit) = &self.channels.get(c)?.sound else { return None };
        let key = kit.key_of(i);
        let twin = |k: usize| k != i && !kit.pads[k].layers.is_empty() && kit.key_of(k) == key;
        let shared = (0..kit.pads.len()).any(twin);
        // The channel's steps play its first pad and go along with it. Where another is on the same key they stay for
        // that one too, and what is layered under the channel hears them there.
        let first = kit.pads.iter().position(|p| !p.layers.is_empty()) == Some(i);
        let next = (i + 1..kit.pads.len()).find(|&k| twin(k));
        let kicks = || {
            let named = |k: &usize| !kit.pads[*k].layers.is_empty() && place(&kit.pads[*k].name) == Some(0);
            (0..kit.pads.len()).filter(named)
        };
        let kick = kicks().find(|&k| kit.key_of(k) == Kit::key(0)).or_else(|| kicks().next()) == Some(i);
        let n = self.part_pad(c, i, first, !shared)?;
        // What ducks to a kit ducks to its kick.
        if kick && !shared {
            for s in &mut self.strips {
                s.inserts
                    .iter_mut()
                    .filter(|x| x.key == Some(Ear::Channel(c)))
                    .for_each(|x| x.key = Some(Ear::Channel(n)));
                let ears = s.followers.iter_mut().filter(|f| f.from == Ear::Channel(c));
                ears.for_each(|f| f.from = Ear::Channel(n));
            }
        }
        if first && !shared {
            for p in &mut self.patterns {
                p.steps[c].fill(0);
                p.hits[c].clear();
            }
            // What played it by steps alone does so where it is now, and no pad left behind.
            for o in 0..self.channels.len() {
                let (rows, has) = (&self.patterns, |r: &Vec<u8>| r.iter().any(|v| *v > 0));
                let stepped = rows.iter().any(|p| p.steps.get(o).is_some_and(has));
                if stepped && rows.iter().all(|p| p.notes.get(o).is_none_or(Vec::is_empty)) {
                    self.channels[o].layers.retain(|l| *l != c);
                }
            }
        }
        let Sound::Kit(kit) = &mut self.channels[c].sound else { return None };
        // The rest were silent beside the only pad heard alone, and stay so.
        if std::mem::take(&mut kit.pads[i]).solo && !kit.pads.iter().any(|p| p.solo) {
            kit.pads.iter_mut().filter(|p| !p.layers.is_empty()).for_each(|p| p.mute = true);
        }
        // It takes the place left, so that it is the first now.
        if let Some(next) = next.filter(|_| first) {
            kit.pads.swap(i, next);
            kit.pads[i].key = Some(key).filter(|k| *k != Kit::key(i));
        }
        if !shared {
            self.patterns.iter_mut().for_each(|p| p.notes[c].retain(|n| n.pitch != key));
        }
        Some(n)
    }

    /// Every pad of channel `c` on a channel of its own, the channel itself muted. How many there are.
    pub fn pads_to_channels(&mut self, c: usize) -> usize {
        let Some(Sound::Kit(kit)) = self.channels.get(c).map(|ch| &ch.sound) else { return 0 };
        // The channel's steps play the key of its first pad, and what is layered under it hears each key once: from the
        // first pad on it that is heard, or that has a sound.
        let solo = kit.pads.iter().any(|p| p.solo);
        let heard = |i: &usize| !kit.pads[*i].mute && (kit.pads[*i].solo || !solo);
        let all: Vec<(usize, u8)> =
            (0..kit.pads.len()).filter(|&i| !kit.pads[i].layers.is_empty()).map(|i| (i, kit.key_of(i))).collect();
        let on = |key: u8| all.iter().filter(move |p| p.1 == key).map(|p| p.0);
        let how: Vec<(usize, bool, bool)> = all
            .iter()
            .map(|&(i, key)| (i, key == all[0].1, on(key).find(heard).or_else(|| on(key).next()) == Some(i)))
            .collect();
        let made = how.len();
        for (i, steps, layers) in how {
            self.part_pad(c, i, steps, layers);
        }
        if made > 0 {
            self.channels[c].mute = true;
        }
        made
    }

    /// Pad `i` of channel `c` plays on `key` from now on (none: its place's), and its notes in every pattern go
    /// with it.
    pub fn set_pad_key(&mut self, c: usize, i: usize, key: Option<u8>) {
        let Some(Sound::Kit(kit)) = self.channels.get_mut(c).map(|ch| &mut ch.sound) else { return };
        let was = kit.key_of(i);
        kit.pad_mut(i).key = key.filter(|k| *k != Kit::key(i));
        let now = kit.key_of(i);
        // Notes another pad plays as well stay with it.
        let shared = (0..kit.pads.len()).any(|k| k != i && !kit.pads[k].layers.is_empty() && kit.key_of(k) == was);
        if shared || was == now {
            return;
        }
        for n in self.patterns.iter_mut().flat_map(|p| &mut p.notes[c]).filter(|n| n.pitch == was) {
            n.pitch = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Note;
    use super::*;
    use crate::create::Insert;
    use djsugar_studio::param::ParamId;

    #[test]
    fn a_samples_name_says_its_pad() {
        for (name, at) in [
            ("Kick_01", 0),
            ("BD 3", 0),
            ("SnareTight", 2),
            ("open-hat", 10),
            ("Hat Open 2", 10),
            ("CH", 6),
            ("Hi-Hat closed", 6),
            ("808 Rimshot", 1),
            ("Low Tom", 7),
            ("tom", 9),
            ("RideBell", 15),
            ("Crash", 13),
            ("cowbell hit", 14),
        ] {
            assert_eq!(place(name), Some(at), "{name}");
        }
        assert_eq!((place("Conga Open"), place("Kick Open 2"), place("Bongo closed")), (Some(14), Some(0), Some(14)));
        assert_eq!((place("HH 909 Open"), place("Open 3"), place("Hat Foot")), (Some(10), Some(10), Some(8)));
        assert_eq!((place("Chord stab"), place("Vox"), place("")), (None, None, None));
    }

    #[test]
    fn a_folder_of_drums_is_a_kit_and_a_kept_kit_comes_back() {
        let dir = std::env::temp_dir().join(format!("create-kits-{}", std::process::id()));
        let drums = dir.join("music").join("My drums");
        std::fs::create_dir_all(&drums).unwrap();
        std::fs::create_dir_all(dir.join("music").join("Songs")).unwrap();
        for n in ["Kick 1.wav", "Kick 2.wav", "Snare.wav", "Hat.wav", "Hat open.wav", "Vox.wav"] {
            std::fs::write(drums.join(n), b"").unwrap();
        }
        std::fs::write(dir.join("music").join("Songs").join("Kick it.mp3"), b"").unwrap();
        assert_eq!(find(vec![dir.join("music")]), std::slice::from_ref(&drums));
        let mut kit = of_files(&audio_in(&drums));
        let on = |k: &Kit| {
            let named = k.pads.iter().enumerate().filter(|(_, p)| !p.layers.is_empty());
            named.map(|(i, p)| (i, p.name.clone())).collect::<Vec<_>>()
        };
        let want = [(0, "Kick 1"), (1, "Vox"), (2, "Snare"), (6, "Hat"), (10, "Hat open"), (16, "Kick 2")];
        assert_eq!(on(&kit), want.map(|(i, n)| (i, n.to_owned())));
        assert_eq!((kit.pads[6].choke, kit.pads[10].choke, kit.pads[2].choke), (1, 1, 0));
        kit.pads[2].strip = Some(2);
        let own = dir.join("kits");
        let path = keep(&kit, "My: drums", &own).unwrap();
        assert_ne!(keep(&kit, "My: drums", &own).unwrap(), path, "one there already is left alone");
        assert_eq!(kept(&own).len(), 2);
        let back = load(&path).unwrap();
        assert_eq!((on(&back), back.pads[2].strip), (on(&kit), None));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pads_part_into_channels_with_their_notes() {
        let mut p = Project::default();
        let mut kit = ready(0).unwrap();
        (kit.pads[2].strip, kit.pads[2].colour, kit.pads[3].mute) = (Some(2), 4, true);
        let c = p.add_channel("Drums", Sound::Kit(kit));
        p.patterns[0].notes[c] = vec![Note::new(0, 24, 36, 100), Note::new(96, 24, 38, 90), Note::new(192, 24, 38, 80)];
        p.patterns[0].steps[c][4] = 77;
        let before = p.channels.len();
        assert_eq!(p.pads_to_channels(c), BANK);
        let snare = &p.channels[before + 2];
        assert_eq!((snare.name.as_str(), snare.strip, snare.colour, snare.step_key()), ("Snare", 2, 4, 38));
        assert_eq!(p.patterns[0].notes[before + 2].len(), 2);
        assert_eq!((p.patterns[0].steps[before][4], p.patterns[0].steps[before + 1][4]), (77, 0));
        assert!(p.channels[c].mute && p.channels[before + 3].mute && !snare.mute);
        assert_eq!(p.pads_to_channels(0), 0, "a channel without pads has none to part");
        // One alone leaves its pad and takes its notes along.
        p.channels[c].mute = false;
        let n = p.pad_to_channel(c, 2).unwrap();
        assert_eq!((p.channels[n].name.as_str(), p.patterns[0].notes[n].len()), ("Snare", 2));
        assert_eq!(p.patterns[0].notes[c].iter().map(|n| n.pitch).collect::<Vec<_>>(), [36]);
        assert!(p.pad_to_channel(c, 2).is_none(), "it is empty now");
        assert_eq!((p.patterns[0].steps[n][4], p.patterns[0].steps[c][4]), (0, 77), "the kick's steps stay with it");
        let mut q = p.clone();
        if let Sound::Kit(k) = &mut q.channels[c].sound {
            k.pads[6].solo = true;
        }
        q.pad_to_channel(c, 6).unwrap();
        let Sound::Kit(left) = &q.channels[c].sound else { panic!("pads") };
        assert!(left.pads.iter().all(|p| p.layers.is_empty() || p.mute), "none comes in that was silent");
        let mut q = p.clone();
        let k = q.pad_to_channel(c, 0).unwrap();
        assert_eq!((q.patterns[0].steps[k][4], q.patterns[0].steps[c][4]), (77, 0), "or go where it goes");
        // With two pads on a key and a bass layered under them, taking one out leaves the bass one set of notes.
        let mut q = Project::default();
        let mut kit = ready(0).unwrap();
        kit.pads[1].key = Some(36);
        let k = q.add_channel("Drums", Sound::Kit(kit));
        q.channels[k].layers = vec![4];
        q.channels[2].layers = vec![k];
        q.patterns[0].steps[k][4] = 90;
        let n = q.pad_to_channel(k, 0).unwrap();
        assert_eq!((q.patterns[0].steps[k][4], q.patterns[0].steps[n][4]), (90, 90));
        assert!(q.channels[n].layers.is_empty() && q.channels[k].layers == [4]);
        assert_eq!(q.channels[2].layers, [k, n], "played from another channel, it still is");
        // Steps of a channel layered onto the kit play its first pad alone, and still do.
        let mut other = Project::default();
        let k = other.add_channel("Drums", Sound::Kit(ready(0).unwrap()));
        other.channels[1].layers = vec![k];
        other.patterns[0].steps[1][4] = 90;
        other.patterns[0].notes[1].clear();
        let mut one = other.clone();
        other.pads_to_channels(k);
        assert_eq!(other.channels[1].layers, [k, k + 1]);
        let snare = one.pad_to_channel(k, 2).unwrap();
        assert_eq!(one.channels[1].layers, [k]);
        let kick = one.pad_to_channel(k, 0).unwrap();
        assert_eq!((snare, &one.channels[1].layers[..]), (k + 1, &[kick][..]));
        // The one on its key stands first now, though another came before it.
        let Sound::Kit(kit) = &mut q.channels[k].sound else { panic!("pads") };
        let (one, hat) = (kit.pads[0].clone(), kit.pads[6].clone());
        (kit.pads[0], kit.pads[1], kit.pads[2]) = (one.clone(), hat, Pad { key: Some(36), ..one });
        q.pad_to_channel(k, 0).unwrap();
        assert_eq!((q.channels[k].step_key(), q.patterns[0].steps[k][4]), (36, 90));
        if let Sound::Kit(k) = &mut q.channels[k].sound {
            k.pads[1] = Pad { mute: false, key: Some(36), ..k.pads[0].clone() };
            k.pads[0].mute = true;
        }
        let before = q.channels.len();
        q.pads_to_channels(k);
        assert!(q.channels[before].layers.is_empty() && q.channels[before + 1].layers == [4], "the one that is heard");
        assert_eq!((q.patterns[0].steps[before][4], q.patterns[0].steps[before + 1][4]), (90, 90));
        // A layer from another loop than the first one's still has its tempo.
        let mut kit = Kit::slices(Path::new("a.wav"), &[(0.0, 1.0)], Some(120.0));
        kit.add_loop(Kit::slices(Path::new("b.wav"), &[(0.0, 1.0)], Some(100.0)));
        let layer = kit.pads[16].layers[0].clone();
        kit.pads[0].layers.push(layer);
        let k = q.add_channel("Loops", Sound::Kit(kit));
        let n = q.pad_to_channel(k, 0).unwrap();
        let Sound::Kit(alone) = &q.channels[n].sound else { panic!("pads") };
        let bpms: Vec<_> = alone.regions(|_| Some((1, 10))).iter().map(|r| r.bpm).collect();
        assert_eq!(bpms, [Some(120.0), Some(100.0)]);
        // What ducks to the kit goes on ducking to its kick, and the kit's fade is the pad's too, on a free track.
        let mut q = p.clone();
        q.strips[1].inserts[0] = Insert { key: Some(Ear::Channel(c)), ..Insert::new(6) };
        let fade = Kind::Automation { param: ParamId::new(c as u16, Slot::Source, 0), points: Vec::new() };
        q.clips.push(Clip::new(0, 0, 16, fade));
        assert!(q.pad_chokes(c, 6) && !q.pad_chokes(c, 0));
        q.pad_to_channel(c, 6).unwrap();
        if let Sound::Kit(k) = &mut q.channels[c].sound {
            *k.pad_mut(16) = Pad { key: None, ..k.pads[0].clone() };
        }
        let mut other = q.clone();
        other.pad_to_channel(c, 16).unwrap();
        assert_eq!(other.strips[1].inserts[0].key, Some(Ear::Channel(c)), "a second kick is not what it ducks to");
        let k = q.pad_to_channel(c, 0).unwrap();
        assert_eq!(q.strips[1].inserts[0].key, Some(Ear::Channel(k)));
        let of = |x: &Clip| if let Kind::Automation { param, .. } = &x.kind { Some(param.strip) } else { None };
        let rides: Vec<_> = q.clips.iter().filter_map(|x| Some((usize::from(of(x)?), x.track))).collect();
        assert_eq!(rides.iter().map(|r| r.0).collect::<Vec<_>>(), [c, k - 1, k]);
        assert!(rides[0].1 != rides[1].1 && rides[1].1 != rides[2].1 && rides[0].1 != rides[2].1, "{rides:?}");
        assert!(q.clips.iter().filter(|x| of(x).is_some()).all(|x| q.plays(x)));
        // One on a muted track is no more heard on the pad's channel, one on a soloed track is.
        for (mute, solo) in [(true, false), (false, true)] {
            let mut q = q.clone();
            let at = rides[0].1;
            (q.track_mut(at).mute, q.track_mut(at).solo) = (mute, solo);
            q.pad_to_channel(c, 1).unwrap();
            let new = q.clips.last().unwrap();
            assert_eq!((q.plays(new), new.track == at), (solo, false));
        }
        // A pad put on another key keeps its notes.
        p.set_pad_key(c, 0, Some(60));
        assert_eq!((p.patterns[0].notes[c][0].pitch, p.channels[c].step_key()), (60, 60));
        p.set_pad_key(c, 0, None);
        assert_eq!(p.patterns[0].notes[c][0].pitch, 36);
    }
}
