//! Projects of other programs opened as ours: what they have that we have is kept, the rest is told of.

mod flp;

use std::path::{Path, PathBuf};

use super::Project;

/// A project read, and what of it could not be kept, a line each.
#[derive(Debug)]
pub struct Read {
    pub project: Project,
    pub lost: Vec<String>,
}

fn ending(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

/// Whether [`open`] reads files that end as `path` does.
pub fn reads(path: &Path) -> bool {
    matches!(ending(path).as_str(), "flp")
}

/// The project in the file at `path`, whichever program wrote it.
pub fn open(path: &Path) -> Result<Read, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut read = match ending(path).as_str() {
        "flp" => flp::read(&bytes, path)?,
        _ => return Err("this kind of project is not read here".into()),
    };
    let p = &mut read.project;
    if p.name.trim().is_empty() {
        p.name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    }
    p.mend();
    Ok(read)
}

/// How deep under a project's folder a sound that is not where it was is looked for, and how many files at most.
const DEPTH: usize = 3;
const LOOK: usize = 5000;

/// Finds sounds where a project says they are, or by name under the project's own folder.
struct Finder {
    home: PathBuf,
    /// Every file under `home` by its name in small letters, read at the first sound that is not in its place.
    near: Option<std::collections::HashMap<String, PathBuf>>,
    missing: usize,
}

impl Finder {
    fn new(project: &Path) -> Self {
        Finder { home: project.parent().map(Path::to_owned).unwrap_or_default(), near: None, missing: 0 }
    }

    /// The sound at `named`, which may be a path of another system; where it would be when it is nowhere.
    fn find(&mut self, named: &str) -> PathBuf {
        let there = PathBuf::from(named);
        if there.is_absolute() && there.is_file() {
            return there;
        }
        let name = named.rsplit(['/', '\\']).next().unwrap_or(named);
        let home = &self.home;
        let near = self.near.get_or_insert_with(|| {
            let (mut all, mut looked, mut todo) = (std::collections::HashMap::new(), 0, vec![(home.clone(), 0)]);
            while let Some((dir, depth)) = todo.pop() {
                for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                    looked += 1;
                    if looked > LOOK {
                        return all;
                    }
                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                        if depth < DEPTH {
                            todo.push((e.path(), depth + 1));
                        }
                    } else {
                        all.entry(e.file_name().to_string_lossy().to_lowercase()).or_insert_with(|| e.path());
                    }
                }
            }
            all
        });
        if let Some(found) = near.get(&name.to_lowercase()) {
            return found.clone();
        }
        self.missing += 1;
        self.home.join(name)
    }

    /// Says how many sounds were not found, when some were not.
    fn tell(&self, lost: &mut Vec<String>) {
        if self.missing > 0 {
            lost.push(format!("{} sounds were not found: put them beside the project", self.missing));
        }
    }
}

/// The nearest of our colours to `rgb`.
fn colour(rgb: u32) -> u8 {
    let part = |c: u32, k: u32| (c >> k & 0xff) as i32;
    let far = |c: u32| [0, 8, 16].iter().map(|&k| (part(c, k) - part(rgb, k)).pow(2)).sum::<i32>();
    (1..super::COLOURS.len()).min_by_key(|&i| far(super::COLOURS[i])).unwrap_or(0) as u8
}
