//! A project in one file with every sound it plays, to keep or hand on: a zip of the project and its samples, which
//! opens anywhere.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use djsugar_controllers::zip;
use serde_json::Value;

use super::{Project, Sound, pads};

const PROJECT: &str = "project.json";
const SOUNDS: &str = "sounds/";
/// The most a bundle may unpack to.
const MOST: u64 = 8 << 30;

/// Every string of `v`, to change in place.
pub(super) fn strings(v: &mut Value, f: &mut impl FnMut(&mut String)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => a.iter_mut().for_each(|x| strings(x, f)),
        Value::Object(o) => o.values_mut().for_each(|x| strings(x, f)),
        _ => {}
    }
}

/// The files of `p` that hold many sounds: its multi-samples, and those a pad or a zone plays one sound of.
fn of_many(p: &Project) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for c in &p.channels {
        let mut sound = c.sound.clone();
        let single = |f: &&mut PathBuf| !crate::library::is_audio(f);
        match &mut sound {
            Sound::Multi(path, _) => out.push(path.clone()),
            Sound::Kit(k) => out.extend(k.files().filter(single).map(|f| f.clone())),
            Sound::Zones(m) => out.extend(m.files().filter(single).map(|f| f.clone())),
            _ => {}
        }
    }
    out
}

/// Writes `p` and the sounds it names to `to`; how many sounds, and those that are gone.
pub fn pack(p: &Project, to: &Path) -> Result<(usize, Vec<PathBuf>), String> {
    let mut json = p.to_json();
    let (mut names, mut gone): (HashMap<PathBuf, String>, Vec<PathBuf>) = (HashMap::new(), Vec::new());
    // The multi-samples, each in a folder of its own with all it plays: where it goes, by where it is.
    let (mut multis, mut folders, mut parts): (HashMap<String, String>, Vec<String>, Vec<_>) = Default::default();
    for path in &of_many(p) {
        let own = path.to_string_lossy().into_owned();
        if own.is_empty() || multis.contains_key(&own) || gone.contains(path) {
            continue;
        }
        let Some(all) = pads::parts(path) else {
            gone.push(path.clone());
            continue;
        };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().replace(['\\', ':'], "_");
        let name = |n: usize| if n == 1 { format!("{SOUNDS}{stem}") } else { format!("{SOUNDS}{n} {stem}") };
        let free = |name: &String| !folders.iter().any(|f| f.eq_ignore_ascii_case(name));
        let Some(folder) = (1..).map(name).find(free) else { continue };
        multis.insert(own, if all.own.is_empty() { folder.clone() } else { format!("{folder}/{}", all.own) });
        gone.extend(all.gone.iter().cloned());
        parts.push((folder.clone(), all));
        folders.push(folder);
    }
    let mut order = Vec::new();
    strings(&mut json, &mut |s| {
        if let Some(to) = multis.get(s.as_str()) {
            s.clone_from(to);
            return;
        }
        let path = Path::new(s.as_str());
        // A whole path is a sound; names and notes are not.
        if !path.is_absolute() || path.file_name().is_none() || !crate::library::is_audio(path) {
            return;
        }
        if !path.is_file() {
            if !gone.iter().any(|g| g == path) {
                gone.push(path.to_owned());
            }
            return;
        }
        let name = names.entry(path.to_owned()).or_insert_with(|| {
            let file = path.file_name().unwrap_or_default().to_string_lossy().replace(['\\', ':'], "_");
            let mut name = format!("{SOUNDS}{file}");
            let mut n = 2;
            let taken = |name: &str, order: &[(PathBuf, String)]| {
                order.iter().map(|o| &o.1).chain(&folders).any(|o| o.eq_ignore_ascii_case(name))
            };
            while taken(&name, &order) {
                name = format!("{SOUNDS}{n} {file}");
                n += 1;
            }
            order.push((path.to_owned(), name.clone()));
            name
        });
        s.clone_from(name);
    });
    let mut texts = vec![];
    let mut count = order.len();
    for (folder, all) in parts {
        count += all.files.iter().filter(|f| !pads::is_text(&f.0)).count();
        order.extend(all.files.into_iter().map(|(from, at)| (from, format!("{folder}/{at}"))));
        texts.extend(all.texts.into_iter().map(|(at, text)| (format!("{folder}/{at}"), text)));
    }
    let files = 1 + order.len() + texts.len();
    if files > zip::MAX_ENTRIES {
        return Err(format!("{files} files in it, more than {}", zip::MAX_ENTRIES));
    }
    let err = |e: std::io::Error| format!("{}: {e}", to.display());
    let part = to.with_extension("part");
    let write = || -> Result<(), String> {
        let mut w = zip::Writer::new(std::io::BufWriter::new(std::fs::File::create(&part).map_err(err)?));
        let text = serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?;
        w.add(PROJECT, &mut std::io::Cursor::new(text))?;
        for (name, text) in &texts {
            w.add(name, &mut std::io::Cursor::new(text))?;
        }
        for (path, name) in &order {
            w.add(name, &mut std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?)?;
        }
        std::io::Write::flush(&mut w.finish()?).map_err(err)?;
        std::fs::rename(&part, to).map_err(err)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    Ok((count, gone))
}

/// Unpacks a bundle into a folder of its own under `dir` and opens the project in it, its sounds where they now are;
/// the project's own file too.
pub fn open(from: &Path, dir: &Path) -> Result<(Project, PathBuf), String> {
    let stem = from.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let into = (1..)
        .map(|n| dir.join(if n == 1 { stem.clone() } else { format!("{stem} {n}") }))
        .find(|d| !d.exists())
        .ok_or("no room for it")?;
    let read = || -> Result<(Project, PathBuf), String> {
        zip::unpack(from, &into, MOST)?;
        let text = std::fs::read(into.join(PROJECT)).map_err(|_| "there is no project in it")?;
        let mut json: Value = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
        strings(&mut json, &mut |s| {
            if s.starts_with(SOUNDS) && zip::safe_name(s) {
                *s = into.join(s.as_str()).to_string_lossy().into_owned();
            }
        });
        let p = Project::from_json(&json).ok_or("its project does not read")?;
        let file = into.join(format!("{stem}.json"));
        p.save(&file).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(into.join(PROJECT));
        Ok((p, file))
    };
    read().inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&into);
    })
}

#[cfg(test)]
mod tests {
    use super::super::sound::Edit;
    use super::super::{Clip, Kind, Sound};
    use super::*;

    #[test]
    fn a_project_travels_with_its_sounds() {
        let dir = std::env::temp_dir().join(format!("create-bundle-{}", std::process::id()));
        for d in ["a", "b", "out"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let (one, two) = (dir.join("a/kick.wav"), dir.join("b/kick.wav"));
        std::fs::write(&one, crate::sounds::wav(2, 48_000, &[0.5; 64])).unwrap();
        std::fs::write(&two, crate::sounds::wav(2, 48_000, &[0.25; 64])).unwrap();
        let mut p = Project { name: "/not a sound".into(), ..Project::default() };
        p.add_channel("One", Sound::Sample(one.clone(), Edit::default()));
        p.add_channel("Two", Sound::Sample(two.clone(), Edit::default()));
        p.clips.push(Clip::new(1, 0, 16, Kind::Audio(one.clone())));
        // A whole place on every system, for none but a whole place is taken for a sound.
        let gone = dir.join("gone/x.wav");
        p.clips.push(Clip::new(2, 0, 16, Kind::Audio(gone.clone())));
        let zip = dir.join("Beat.zip");
        assert_eq!(pack(&p, &zip).unwrap(), (2, vec![gone]));
        std::fs::remove_file(&one).unwrap();
        let (q, file) = open(&zip, &dir.join("out")).unwrap();
        assert_eq!((q.name.as_str(), q.channels.len()), ("/not a sound", p.channels.len()));
        let Kind::Audio(at) = &q.clips[1].kind else { panic!() };
        let Sound::Sample(ch, _) = &q.channels[p.channels.len() - 2].sound else { panic!() };
        assert!(at == ch && at.starts_with(dir.join("out/Beat")) && at.is_file(), "{at:?}");
        let Sound::Sample(other, _) = &q.channels[p.channels.len() - 1].sound else { panic!() };
        assert_eq!(std::fs::read(other).unwrap(), std::fs::read(&two).unwrap(), "two of one name stay apart");
        assert_eq!(Project::load(&file), Ok(q));
        std::fs::write(&zip, b"no zip").unwrap();
        assert!(open(&zip, &dir.join("out")).is_err());
        assert_eq!(std::fs::read_dir(dir.join("out")).unwrap().count(), 1, "what fails leaves nothing");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn multi_samples_travel_with_all_they_play() {
        let dir = std::env::temp_dir().join(format!("create-bundle-multi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["maps", "Songs", "Keys", "Lib/Presets", "Lib/Samples", "out"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let sound = |at: &str| {
            let file = dir.join(at);
            std::fs::write(&file, crate::sounds::wav(2, 48_000, &[0.5; 2048])).unwrap();
            file
        };
        // One Create made of a recording, which it names by its whole place; a folder of notes; a library laid out
        // in folders with a text that takes in another; and one that is gone.
        let take = sound("Songs/my take.wav");
        let map = dir.join("maps/keys-1-0.sfz");
        let f = |from, to, key| super::super::ear::Found { from, to, key, hold: None };
        let text = super::super::ear::keys_sfz(&take.to_string_lossy(), &[f(0, 500, 48.0), f(500, 1000, 55.0)]);
        std::fs::write(&map, text.unwrap()).unwrap();
        ["Keys/A C3.wav", "Keys/A C4.wav", "Lib/Samples/Kick.wav"].iter().for_each(|at| drop(sound(at)));
        let lib = dir.join("Lib/Presets/Kit.sfz");
        std::fs::write(&lib, "#include \"more.sfz\"\n<region> sample=..\\samples\\kick.wav key=36").unwrap();
        std::fs::write(dir.join("Lib/Presets/more.sfz"), "<region> sample=gone.wav key=40").unwrap();
        let mut p = Project::default();
        let first = p.channels.len();
        for (n, at) in [&map, &dir.join("Keys"), &lib, &map, &dir.join("no.sfz")].into_iter().enumerate() {
            p.add_channel(&n.to_string(), Sound::Multi(at.clone(), 0));
        }
        // Zones laid by hand: a recording of their own, and a sound out of the library.
        let (own, mut zones) = (sound("Songs/own.wav"), pads::Map::default());
        zones.add("Own", pads::Source::File(own), 60);
        zones.add("Kick", pads::Source::Of { file: lib.clone(), preset: 0, sound: 0 }, 72);
        p.add_channel("By hand", Sound::Zones(zones));
        let zip = dir.join("Beat.zip");
        let (count, gone) = pack(&p, &zip).unwrap();
        assert_eq!((count, gone), (5, vec![dir.join("Lib/Presets/gone.wav"), dir.join("no.sfz")]));
        let load = |p: &Project, n: usize| match &p.channels[first + n].sound {
            Sound::Multi(at, 0) => (at.clone(), pads::load(at, 0).map(|l| (l.regions, l.sounds.len()))),
            other => panic!("{other:?}"),
        };
        let before: Vec<_> = (0..5).map(|n| load(&p, n).1).collect();
        for d in ["maps", "Songs", "Keys", "Lib"] {
            std::fs::remove_dir_all(dir.join(d)).unwrap();
        }
        let (q, _) = open(&zip, &dir.join("out")).unwrap();
        for (n, was) in before.iter().enumerate() {
            let (at, now) = load(&q, n);
            assert_eq!(now, *was, "{n} plays as it did, from {}", at.display());
            assert!(n == 4 || now.is_some() && at.starts_with(dir.join("out/Beat")), "{}", at.display());
        }
        assert_eq!(load(&q, 0).0, load(&q, 3).0, "one map played twice is kept once");
        let Sound::Zones(mut zones) = q.channels[first + 5].sound.clone() else { panic!("zones") };
        assert!(zones.files().all(|f| f.starts_with(dir.join("out/Beat")) && f.is_file()), "{zones:?}");
        let pads::Source::Of { file, .. } = &zones.zones[1].source else { panic!("{zones:?}") };
        assert_eq!(*file, load(&q, 2).0, "the library beside its own channel's, once");
        let said = std::fs::read_to_string(load(&q, 0).0).unwrap();
        assert!(!said.contains("Songs"), "no word of where it was: {said}");
        // Zones laid out by hand take along the files they play and the multi-samples they take sounds from.
        std::fs::create_dir_all(dir.join("Own")).unwrap();
        let (own, font) = (sound("Own/low.wav"), dir.join("Fonts/Piano.sf2"));
        std::fs::create_dir_all(font.parent().unwrap()).unwrap();
        std::fs::write(&font, b"RIFF").unwrap();
        let mut map = pads::Map::default();
        map.add("Low", pads::Source::File(own), 36);
        map.add("High", pads::Source::Of { file: font.clone(), preset: 0, sound: 2 }, 72);
        let mut p = Project::default();
        let c = p.add_channel("Own keys", Sound::Zones(map));
        let zip = dir.join("Zones.zip");
        assert_eq!(pack(&p, &zip).unwrap(), (2, Vec::new()));
        std::fs::remove_dir_all(dir.join("Own")).unwrap();
        std::fs::remove_dir_all(dir.join("Fonts")).unwrap();
        let (q, _) = open(&zip, &dir.join("out")).unwrap();
        let Sound::Zones(map) = &q.channels[c].sound else { panic!("zones") };
        let files: Vec<PathBuf> = map.clone().files().map(|f| f.clone()).collect();
        assert!(files.iter().all(|f| f.is_file() && f.starts_with(dir.join("out/Zones"))), "{files:?}");
        assert!(matches!(&map.zones[1].source, pads::Source::Of { preset: 0, sound: 2, .. }));
        let _ = std::fs::remove_dir_all(dir);
    }
}
