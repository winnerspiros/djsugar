//! Mappings handed on and taken in. A mapping goes out as one file in DJ Sugar's format, carrying any script it needs
//! that DJ Sugar doesn't ship. One taken in, ours or another app's `.midi.xml` with its scripts beside it, becomes one
//! of the DJ's own, its scripts kept in `scripts/` beside the own mappings.

use std::path::{Path, PathBuf};

use crate::format::DjSugarMapping;
use crate::mapping::{Mapping, REQUIRED_SCRIPT};
use crate::own::{self, OwnMapping};

/// Where the own mappings' scripts are kept.
pub fn scripts_dir(own_dir: &Path) -> PathBuf {
    own_dir.join("scripts")
}

/// Where a script of an own mapping is: shipped with DJ Sugar, or kept with the own mappings.
fn script(file: &str, bundled: &Path, own_dir: &Path) -> Option<PathBuf> {
    [bundled.join(file), scripts_dir(own_dir).join(file)].into_iter().find(|p| p.is_file())
}

/// The folder an own mapping's scripts are read from: DJ Sugar's own unless one is only among the kept ones.
pub fn scripts_for(m: &DjSugarMapping, bundled: &Path, own_dir: &Path) -> PathBuf {
    let shipped = m.scripts.iter().all(|(f, _)| bundled.join(f).is_file());
    if shipped { bundled.to_path_buf() } else { scripts_dir(own_dir) }
}

/// `m` as a file to hand on: the scripts it names that DJ Sugar doesn't ship go inside it.
pub fn export(m: &DjSugarMapping, bundled: &Path, own_dir: &Path) -> DjSugarMapping {
    let mut out = m.clone();
    for (file, _) in &m.scripts {
        if bundled.join(file).is_file() {
            continue;
        }
        if let Some(text) = script(file, bundled, own_dir).and_then(|p| std::fs::read_to_string(p).ok()) {
            out.sources.insert(file.clone(), text);
        }
    }
    out
}

/// Takes in the mapping file at `file`: DJ Sugar's (`.json`, `.djsugar-mapping`) or another app's `.midi.xml`.
pub fn import(file: &Path, bundled: &Path, own_dir: &Path) -> Result<OwnMapping, String> {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let keep = scripts_dir(own_dir);
    std::fs::create_dir_all(&keep).map_err(|e| e.to_string())?;
    let (mut mapping, based_on) = if name.ends_with(".midi.xml") || name.ends_with(".xml") {
        let stock = Mapping::load(file)?;
        // Its scripts, from beside the file; the one every mapping needs is DJ Sugar's.
        for s in &stock.scripts {
            let Some(f) = s.path.file_name() else { continue };
            if !s.path.ends_with(REQUIRED_SCRIPT) && s.path.is_file() {
                std::fs::copy(&s.path, keep.join(f)).map_err(|e| e.to_string())?;
            }
        }
        (DjSugarMapping::from_stock(&stock), String::new())
    } else {
        let m = DjSugarMapping::read(file)?;
        let based_on = m.based_on.clone().unwrap_or_default();
        if !based_on.is_empty() && !bundled.join(&based_on).is_file() {
            return Err(format!("It builds on {based_on}, which this DJ Sugar does not have"));
        }
        (m, based_on)
    };
    for (f, text) in std::mem::take(&mut mapping.sources) {
        let Some(f) = Path::new(&f).file_name() else { continue };
        std::fs::write(keep.join(f), text).map_err(|e| e.to_string())?;
    }
    if mapping.scripts.iter().any(|(f, _)| !bundled.join(f).is_file())
        && let Some(req) = script(REQUIRED_SCRIPT, bundled, own_dir)
    {
        let _ = std::fs::copy(req, keep.join(REQUIRED_SCRIPT));
    }
    let taken: Vec<String> = own::all(own_dir).into_iter().map(|m| m.name).collect();
    let title =
        if mapping.name.is_empty() { name.trim_end_matches(".midi.xml").to_owned() } else { mapping.name.clone() };
    let title = if taken.contains(&title) { own::copy_name(&title, &taken) } else { title };
    own::save_new(own_dir, &title, &based_on, mapping).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_stock_mapping_goes_out_and_comes_back_whole() {
        let bundled = crate::default_mappings_dir().unwrap();
        let own_dir = std::env::temp_dir().join(format!("djsugar-share-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&own_dir);
        let first = import(&bundled.join("Pioneer-DDJ-FLX4.midi.xml"), &bundled, &own_dir).unwrap();
        assert!(!first.mapping.rows.is_empty());
        let file = own_dir.join("handed-on.json");
        export(&first.mapping, &bundled, &own_dir).write(&file).unwrap();
        let again = import(&file, &bundled, &own_dir).unwrap();
        assert_eq!(again.mapping.rows, first.mapping.rows);
        assert_ne!(again.name, first.name, "a second copy gets a name of its own");
        let built = again.mapping.build(None, &scripts_for(&again.mapping, &bundled, &own_dir));
        for s in &built.scripts {
            assert!(s.path.is_file(), "{}", s.path.display());
        }
        let _ = std::fs::remove_dir_all(&own_dir);
    }
}
