//! Sounds of the player's own: a channel's sound kept under a name, to put on any channel of any project.

use std::path::{Path, PathBuf};
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};

use djsugar_studio::instrument::presets::{PRESETS, Traits};

use super::{Channel, Project};

/// Where they are kept.
pub fn dir() -> Option<PathBuf> {
    super::projects_dir().map(|d| d.join("sounds"))
}

/// Those kept, by name.
pub fn all() -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = dir()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p))
        .collect();
    v.sort_by_key(|x| x.0.to_lowercase());
    v
}

/// Keeps channel `c`'s sound as a file in `dir`; its name there.
pub fn save(p: &Project, c: usize, dir: &Path) -> Result<PathBuf, String> {
    let ch = p.channels.get(c).ok_or("There is no such channel")?;
    // A project of that channel alone, so whatever a channel holds is kept and read as projects are.
    let mut one = Project { name: ch.name.clone(), ..super::template(0) };
    let n = one.add_channel(&ch.name, ch.sound.clone());
    let id = one.channels[n].id;
    one.channels[n] = Channel { id, strip: 0, mute: false, solo: false, layers: Vec::new(), ..ch.clone() };
    while one.channels.len() > 1 {
        one.remove_channel(0);
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let name = crate::prepare::mix::export::file_name("{name}", &ch.name, "", "");
    let path = super::render::free(dir, &name, "json");
    one.save(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// The channel a kept sound is.
pub fn load(path: &Path) -> Option<Channel> {
    Project::load(path).ok()?.channels.into_iter().next()
}

/// The words each ready-made preset is told by, in their order; none until they have all been heard once, which the
/// first to ask sets going on a thread of its own.
pub fn traits() -> Option<&'static [Traits]> {
    static ASKED: Once = Once::new();
    ASKED.call_once(|| {
        let listen = || drop(HEARD.set((djsugar_studio::instrument::presets::listen(), Instant::now())));
        if let Err(e) = std::thread::Builder::new().name("create-traits".into()).spawn(listen) {
            crate::log::note(&format!("Presets are not told by their sound: {e}"));
        }
    });
    HEARD.get().map(|h| h.0.as_slice())
}

/// The words of every preset, and when they were all told.
static HEARD: OnceLock<(Vec<Traits>, Instant)> = OnceLock::new();

/// Whether what waits for [`traits`] is still to be drawn again: until they are told, and a moment after.
pub fn listening() -> bool {
    HEARD.get().is_none_or(|h| h.1.elapsed() < Duration::from_millis(500))
}

/// What a search finds a preset by: its name, its family, what plays it and, once heard, what it sounds like.
pub fn said_of(n: usize) -> String {
    let Some(p) = PRESETS.get(n) else { return String::new() };
    let mut said = format!("{} {} {}", p.name, p.family.name(), p.engine.name());
    for word in traits().and_then(|t| t.get(n)).into_iter().flat_map(|t| t.names()) {
        said.push(' ');
        said.push_str(word);
    }
    said
}

#[cfg(test)]
mod tests {
    use super::super::Sound;
    use super::*;

    #[test]
    fn a_channels_sound_is_kept_and_put_back() {
        let dir = std::env::temp_dir().join(format!("create-presets-{}", std::process::id()));
        let mut p = Project::default();
        p.channels[4].sound = Sound::Synth { wave: 2, attack: 9, release: 300, glide: 120 };
        (p.channels[4].pan, p.channels[4].mute) = (0.25, true);
        let path = save(&p, 4, &dir).unwrap();
        let c = load(&path).unwrap();
        assert_eq!((c.name.as_str(), &c.sound, c.pan, c.mute, c.strip), ("Bass", &p.channels[4].sound, 0.25, false, 0));
        assert_ne!(save(&p, 4, &dir).unwrap(), path, "one there already is left alone");
        let _ = std::fs::remove_dir_all(dir);
    }
}
