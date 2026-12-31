//! Sounds a project plays that are not where it says: looked for beside the screen as it opens or when asked, and put
//! right where they are found.

use std::path::Path;
use std::sync::mpsc::channel;

use super::*;
use crate::create::{astray, browse};

impl Create {
    /// Looks for the project's sounds that are not there: beside its own file, then wherever the browser
    /// finds sounds.
    pub(super) fn look_for_sounds(&mut self, asked: bool) {
        let (p, beside) = (self.project.clone(), self.path.as_deref().and_then(Path::parent).map(Path::to_owned));
        let kept = self.browser.kept().clone();
        let (tell, told) = channel();
        let look = move || {
            let places: Vec<PathBuf> = browse::places(&kept).into_iter().map(|x| x.1).collect();
            let _ = tell.send(astray::search(&p, beside.as_deref(), &places));
        };
        if std::thread::Builder::new().name("create-astray".into()).spawn(look).is_ok() {
            self.list.astray = Some((asked, told));
        }
    }

    /// Takes what the search came to, and what has come back to its place by itself since it was last tried.
    pub(super) fn astray_tick(&mut self, s: &mut State) {
        let clips = &self.project.clips;
        for path in self.list.waves.back(|f| clips.iter().any(|c| matches!(&c.kind, Kind::Audio(p) if p == f))) {
            if let Some(d) = self.live.as_mut().map(Live::decoded).or(self.list.ahead.as_mut()) {
                d.again(&path);
            }
        }
        // Not under a finger, whose clips go back to how they were taken, nor under a performance.
        if self.list.hold.is_some() || self.launch {
            return;
        }
        let Some((asked, told)) = &self.list.astray else { return };
        let (asked, got) = match told.try_recv() {
            Ok(got) => (*asked, got),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => return self.list.astray = None,
        };
        self.list.astray = None;
        // By the paths, so whatever was edited meanwhile stays.
        if let Some(right) = astray::put_right(&self.project, &got.found) {
            if asked {
                self.edit();
            }
            self.project = right;
            self.dirty = true;
            self.clamp();
        }
        if let Some(words) = told_of(&got).or_else(|| asked.then(|| "Every sound is where it should be".into())) {
            say(s, words);
        }
    }
}

/// What a search came to, in words; None when nothing was astray.
fn told_of(got: &astray::Astray) -> Option<String> {
    let found = match got.found.len() {
        0 => None,
        1 => got.found.values().next().map(|f| format!("Found {}", f.display())),
        n => Some(format!("Found {n} sounds that had moved")),
    };
    let gone = match &got.gone[..] {
        [] => None,
        [one] => Some(format!("{one} is not there")),
        [one, other] => Some(format!("{one} and {other} are not there")),
        [one, rest @ ..] => Some(format!("{one} and {} more sounds are not there", rest.len())),
    };
    match (found, gone) {
        (Some(a), Some(b)) => Some(format!("{a}; {b}")),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;

    #[test]
    fn a_project_opened_after_its_sounds_moved_finds_them_and_says_so() {
        let dir = std::env::temp_dir().join(format!("create-moved-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sounds")).unwrap();
        let wav = dir.join("sounds/Astray Vox.wav");
        std::fs::write(&wav, crate::sounds::wav(2, 8_000, &vec![0.1; 16_000])).unwrap();
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SONG;
        let clip = |t, f: &str| Clip::new(t, 0, 16, Kind::Audio(f.into()));
        let clips = vec![clip(0, "/away/Astray Vox.wav"), clip(1, "/away/Astray Kick.wav")];
        let p = crate::create::Project { clips, ..Default::default() };
        s.create.put_project(p, Some(dir.join("Song.json")));
        let from = std::time::Instant::now();
        while s.create.list.astray.is_some() && from.elapsed().as_secs() < 60 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            paint_at(&mut s, 1600.0, 1000.0);
        }
        assert_eq!(s.create.project.clips[0].kind, Kind::Audio(wav.clone()));
        assert_eq!(s.create.project.clips[1].kind, Kind::Audio("/away/Astray Kick.wav".into()));
        let got = astray::Astray {
            found: [("/away/Astray Vox.wav".to_owned(), wav)].into(),
            gone: vec!["Astray Kick.wav".into()],
        };
        // Found while clips are launched, they are put right once that is over: the performance goes on.
        s.create.project.clips[0] = clip(0, "/away/Astray Vox.wav");
        s.create.project.clips[0].launched = true;
        let (tell, told) = channel();
        tell.send(got.clone()).unwrap();
        (s.create.list.astray, s.create.launch) = (Some((false, told)), true);
        paint_at(&mut s, 1600.0, 1000.0);
        assert!(s.create.project.clips[0].launched && s.create.list.astray.is_some());
        s.create.launch = false;
        paint_at(&mut s, 1600.0, 1000.0);
        assert_eq!(s.create.project.clips[0].kind, Kind::Audio(dir.join("sounds/Astray Vox.wav")));
        assert!(told_of(&got).unwrap().ends_with("Astray Vox.wav; Astray Kick.wav is not there"));
        assert_eq!(told_of(&astray::Astray::default()), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
