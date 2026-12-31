//! A project in one file with every sound it plays, to keep or hand on: a zip of the project and its samples, which
//! opens anywhere.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use djsugar_controllers::zip;
use serde_json::Value;

use super::Project;

const PROJECT: &str = "project.json";
const SOUNDS: &str = "sounds/";
/// The most a bundle may unpack to.
const MOST: u64 = 8 << 30;

/// Every string of `v`, to change in place.
fn strings(v: &mut Value, f: &mut impl FnMut(&mut String)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => a.iter_mut().for_each(|x| strings(x, f)),
        Value::Object(o) => o.values_mut().for_each(|x| strings(x, f)),
        _ => {}
    }
}

/// Writes `p` and the sounds it names to `to`; how many sounds, and those that are gone.
pub fn pack(p: &Project, to: &Path) -> Result<(usize, Vec<PathBuf>), String> {
    let mut json = p.to_json();
    let (mut names, mut gone): (HashMap<PathBuf, String>, Vec<PathBuf>) = (HashMap::new(), Vec::new());
    let mut order = Vec::new();
    strings(&mut json, &mut |s| {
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
            while order.iter().any(|(_, o): &(PathBuf, String)| o.eq_ignore_ascii_case(&name)) {
                name = format!("{SOUNDS}{n} {file}");
                n += 1;
            }
            order.push((path.to_owned(), name.clone()));
            name
        });
        s.clone_from(name);
    });
    let err = |e: std::io::Error| format!("{}: {e}", to.display());
    let part = to.with_extension("part");
    let write = || -> Result<(), String> {
        let mut w = zip::Writer::new(std::io::BufWriter::new(std::fs::File::create(&part).map_err(err)?));
        let text = serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?;
        w.add(PROJECT, &mut std::io::Cursor::new(text))?;
        for (path, name) in &order {
            w.add(name, &mut std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?)?;
        }
        std::io::Write::flush(&mut w.finish()?).map_err(err)?;
        std::fs::rename(&part, to).map_err(err)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    Ok((order.len(), gone))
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
        p.clips.push(Clip::new(2, 0, 16, Kind::Audio("/gone/x.wav".into())));
        let zip = dir.join("Beat.zip");
        assert_eq!(pack(&p, &zip).unwrap(), (2, vec![PathBuf::from("/gone/x.wav")]));
        std::fs::remove_file(&one).unwrap();
        let (q, file) = open(&zip, &dir.join("out")).unwrap();
        assert_eq!((q.name.as_str(), q.channels.len()), ("/not a sound", p.channels.len()));
        let Kind::Audio(at) = &q.clips[1].kind else { panic!() };
        let Sound::Sample(ch, _) = &q.channels[p.channels.len() - 2].sound else { panic!() };
        assert!(at == ch && at.starts_with(dir.join("out/Beat")) && at.is_file(), "{at:?}");
        let Sound::Sample(other, _) = &q.channels[p.channels.len() - 1].sound else { panic!() };
        assert_eq!(std::fs::read(other).unwrap(), std::fs::read(&two).unwrap(), "two of one name stay apart");
        assert_eq!(Project::load(&file).unwrap(), q);
        std::fs::write(&zip, b"no zip").unwrap();
        assert!(open(&zip, &dir.join("out")).is_err());
        assert_eq!(std::fs::read_dir(dir.join("out")).unwrap().count(), 1, "what fails leaves nothing");
        let _ = std::fs::remove_dir_all(dir);
    }
}
