//! Templates of a player's own: the ties of one device kept under a name, to be put on it, or on another, again.

use std::path::{Path, PathBuf};

use djsugar_controllers::learn::Binding;

pub fn dir() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-ties"))
}

/// The names of those kept in `dir`, in order.
pub fn list(dir: &Path) -> Vec<String> {
    let name = |e: std::fs::DirEntry| {
        let p = e.path();
        (p.extension()? == "tsv").then(|| p.file_stem()?.to_str().map(str::to_owned)).flatten()
    };
    let mut all: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(name).collect();
    all.sort_by_key(|n| n.to_lowercase());
    all
}

/// Keeps `ties` under a name like `name` that is free, and tells which.
pub fn keep(dir: &Path, name: &str, ties: &[Binding]) -> std::io::Result<String> {
    std::fs::create_dir_all(dir)?;
    let path = super::render::free(dir, &super::file_name(name), "tsv");
    let text: String = ties.iter().map(|b| Binding { port: String::new(), ..b.clone() }.line() + "\n").collect();
    std::fs::write(&path, text)?;
    Ok(path.file_stem().unwrap_or_default().to_string_lossy().into_owned())
}

/// The ties kept as `name`, for the device `port`.
pub fn read(dir: &Path, name: &str, port: &str) -> std::io::Result<Vec<Binding>> {
    let text = std::fs::read_to_string(dir.join(format!("{name}.tsv")))?;
    let on = |b: Binding| Binding { port: port.to_owned(), ..b };
    Ok(text.lines().filter_map(Binding::parse).map(on).collect())
}

pub fn forget(dir: &Path, name: &str) -> std::io::Result<()> {
    std::fs::remove_file(dir.join(format!("{name}.tsv")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_devices_ties_are_kept_under_a_name_and_put_on_another() {
        let dir = std::env::temp_dir().join(format!("djsugar-ties-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(list(&dir).is_empty());
        let tie = Binding::parse("do play\tnote 0 60\tgate\t0\t1\t0.25\tOld box").unwrap();
        assert_eq!(keep(&dir, "Old box", std::slice::from_ref(&tie)).unwrap(), "Old box");
        let second = keep(&dir, "Old box", &[]).unwrap();
        assert_ne!(second, "Old box", "the first is not written over");
        assert_eq!(list(&dir).len(), 2);
        let got = read(&dir, "Old box", "New box").unwrap();
        assert_eq!(got, [Binding { port: "New box".into(), ..tie }]);
        forget(&dir, &second).unwrap();
        assert_eq!(list(&dir), ["Old box"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
