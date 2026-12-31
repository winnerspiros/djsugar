//! Sounds of a project that are not where it says they are, as after a folder was moved or the project came from
//! another machine: looked for by name where sounds are kept, and put right.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::Project;
use super::browse::walk;
use super::bundle::strings;

/// The files a project names, by the path it gives, and where each was found.
pub type Found = HashMap<String, PathBuf>;

/// What a search came to: the sounds found, and the names of those that are nowhere.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Astray {
    pub found: Found,
    pub gone: Vec<String>,
}

/// The parts of a path from its file's name up, whichever machine wrote it.
fn parts(path: &str) -> impl Iterator<Item = &str> {
    path.rsplit(['/', '\\']).filter(|p| !p.is_empty())
}

/// Whether `s` is a sound file's whole path, on this machine or another.
fn is_sound(s: &str) -> bool {
    let whole = s.starts_with('/') || s.starts_with("\\\\") || s.get(1..3).is_some_and(|x| x == ":\\" || x == ":/");
    let file = Path::new(parts(s).next().unwrap_or_default());
    whole
        && (crate::library::is_audio(file)
            || file.extension().is_some_and(|x| x.eq_ignore_ascii_case("sfz") || x.eq_ignore_ascii_case("sf2")))
}

/// How many folders above their files two paths share.
fn alike(a: &str, b: &Path) -> usize {
    let b = b.to_string_lossy();
    parts(a).zip(parts(&b)).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count()
}

/// Looks for what `p` names and is not there: under `beside`, the project's own folder, first, then under `places`.
/// Of several by one name it is the one whose folders are most like those it was in.
pub fn search(p: &Project, beside: Option<&Path>, places: &[PathBuf]) -> Astray {
    let mut lost: Vec<String> = Vec::new();
    strings(&mut p.to_json(), &mut |s| {
        if is_sound(s) && !lost.contains(s) && !Path::new(s.as_str()).is_file() {
            lost.push(s.clone());
        }
    });
    let mut out = Astray::default();
    let own: Vec<PathBuf> = beside.map(Path::to_owned).into_iter().collect();
    for places in [&own[..], places] {
        if lost.is_empty() || places.is_empty() {
            continue;
        }
        let mut best: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for f in walk(places, |_| {}) {
            let name = f.path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            best.entry(name).or_default().push(f.path);
        }
        lost.retain(|s| {
            let name = parts(s).next().unwrap_or_default().to_lowercase();
            // The first of those as alike: the places come in the order they are most likely in.
            let near = best.get(&name).and_then(|all| all.iter().rev().max_by_key(|f| alike(s, f)));
            near.map(|f| out.found.insert(s.clone(), f.clone())).is_none()
        });
    }
    out.gone = lost.iter().map(|s| parts(s).next().unwrap_or_default().to_owned()).collect();
    out
}

/// `p` with each sound where it was found; None when that changes nothing in it.
pub fn put_right(p: &Project, found: &Found) -> Option<Project> {
    let mut json = p.to_json();
    let mut any = false;
    strings(&mut json, &mut |s| {
        if let Some(to) = found.get(s.as_str()) {
            *s = to.to_string_lossy().into_owned();
            any = true;
        }
    });
    if any { Project::from_json(&json) } else { None }
}

#[cfg(test)]
mod tests {
    use super::super::{Clip, Kind, Sound, sound::Edit};
    use super::*;

    #[test]
    fn sounds_that_moved_are_found_by_name_and_folder_and_put_right_everywhere() {
        let dir = std::env::temp_dir().join(format!("create-astray-{}", std::process::id()));
        let put = |at: &str| {
            let f = dir.join(at);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, b"x").unwrap();
            f
        };
        let (own, other) = (put("song/Vox.wav"), put("music/Vox.wav"));
        let (wrong, kick) = (put("music/House/Kick.wav"), put("music/Trap/kick.WAV"));
        let here = put("music/Here.wav");
        let audio = |path: &str| Kind::Audio(path.into());
        let clips = vec![
            Clip::new(0, 0, 16, audio("/old/disk/Vox.wav")),
            Clip::new(1, 0, 16, audio("C:\\Beats\\Trap\\Kick.wav")),
            Clip::new(2, 0, 16, audio("/old/Gone.flac")),
            Clip::new(3, 0, 16, audio(&here.to_string_lossy())),
        ];
        let mut p = Project { clips, ..Project::default() };
        p.clips[0].takes = vec!["/old/disk/Vox.wav".into()];
        p.channels[0].sound = Sound::Sample("/old/disk/Vox.wav".into(), Edit::default());
        p.channels[1].name = "/old/disk/Vox".into();
        let places = [dir.join("music")];
        let got = search(&p, Some(&dir.join("song")), &places);
        assert_eq!(got.gone, ["Gone.flac"], "and what is where it should be is not looked for");
        let right = put_right(&p, &got.found).unwrap();
        let kinds: Vec<&Kind> = right.clips.iter().map(|c| &c.kind).collect();
        assert_eq!(kinds[0], &Kind::Audio(own.clone()), "beside the project before {}", other.display());
        assert_eq!(kinds[1], &Kind::Audio(kick), "in a folder of the same name, not {}", wrong.display());
        assert_eq!((kinds[2], kinds[3]), (&p.clips[2].kind, &p.clips[3].kind));
        assert_eq!(
            (&right.clips[0].takes, &right.channels[0].sound),
            (&vec![own.clone()], &Sound::Sample(own, Edit::default()))
        );
        let mut plain = right.clone();
        (plain.clips, plain.channels) = (p.clips.clone(), p.channels.clone());
        assert_eq!(plain, p, "nothing else is touched");
        assert!(put_right(&right, &got.found).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
