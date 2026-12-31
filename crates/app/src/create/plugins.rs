//! The audio plugins on this computer (CLAP, VST3, and Audio Units on a Mac), for Create's instruments and effects.
//! Each file is looked into once, by a throwaway helper process, and what it held is kept until the file changes.
//! Phones have none.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use djsugar_engine::plugins::{Descriptor, scan, scan_audio_units};
use djsugar_studio::fx::{PluginFormat, PluginRef};
use serde_json::{Value, json};

/// How long one file may take: some plugins check a licence as they load.
const PATIENCE: Duration = Duration::from_secs(20);
/// Files looked into side by side.
const WORKERS: usize = 3;
/// Folders inside a plugin folder that are searched: makers sort theirs into one or two.
const DEEP: usize = 4;

/// A plugin a slot or a channel can load.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub maker: String,
    /// It plays notes; the others are effects.
    pub instrument: bool,
    pub plugin: PluginRef,
}

/// What one plugin file held, as of the time it was last changed; `error` when it could not be loaded.
#[derive(Clone, Debug, Default, PartialEq)]
struct Looked {
    changed: u64,
    found: Vec<Found>,
    error: Option<String>,
}

#[derive(Debug, Default)]
struct Shelf {
    files: Mutex<HashMap<PathBuf, Looked>>,
    scanning: AtomicBool,
    done: AtomicUsize,
    all: AtomicUsize,
}

fn shelf() -> &'static Shelf {
    static SHELF: OnceLock<Shelf> = OnceLock::new();
    SHELF.get_or_init(Shelf::default)
}

/// Every plugin known, by name. The first call reads what earlier scans kept and starts a scan for what is new.
pub fn list() -> Vec<Found> {
    static FIRST: OnceLock<()> = OnceLock::new();
    FIRST.get_or_init(|| {
        if let Some(kept) = kept_at().and_then(|p| std::fs::read(p).ok()) {
            *shelf().lock() = serde_json::from_slice(&kept).map(|v| from_json(&v)).unwrap_or_default();
        }
        scan_again();
    });
    shelf().list()
}

/// Files looked into and files to look into while a scan runs.
pub fn scanning() -> Option<(usize, usize)> {
    let s = shelf();
    let at = (s.done.load(Ordering::Relaxed), s.all.load(Ordering::Relaxed));
    s.scanning.load(Ordering::Relaxed).then_some(at)
}

/// Plugin files that could not be loaded, and why.
pub fn failed() -> Vec<(PathBuf, String)> {
    let mut out: Vec<_> =
        shelf().lock().iter().filter_map(|(p, l)| l.error.as_ref().map(|e| (p.clone(), e.clone()))).collect();
    out.sort();
    out
}

/// Looks for new, changed and removed plugins in the background; `failed` ones are tried again when the DJ asks
/// with [`retry`]. Nothing happens while a scan runs, or where no plugins can.
pub fn scan_again() {
    let Some(helper) = djsugar_engine::plugin_helper() else { return };
    let s = shelf();
    if s.scanning.swap(true, Ordering::AcqRel) {
        return;
    }
    let begun = std::thread::Builder::new().name("plugin-scan".into()).spawn(move || {
        s.scan(&folders(), &helper);
        if let Some(path) = kept_at() {
            let text = to_json(&s.lock()).to_string();
            if let Err(e) =
                path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, text))
            {
                log::warn!("the list of plugins was not kept: {e}");
            }
        }
        s.scanning.store(false, Ordering::Release);
    });
    if begun.is_err() {
        s.scanning.store(false, Ordering::Release);
    }
}

/// Tries the plugins that could not be loaded once more.
pub fn retry() {
    shelf().lock().retain(|_, l| l.error.is_none());
    scan_again();
}

impl Shelf {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<PathBuf, Looked>> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn list(&self) -> Vec<Found> {
        let mut out: Vec<Found> = self.lock().values().flat_map(|l| l.found.iter().cloned()).collect();
        out.sort_by_cached_key(|f| (f.name.to_lowercase(), f.plugin.format as u8, f.plugin.file.clone()));
        out
    }

    fn scan(&self, folders: &[PathBuf], helper: &Path) {
        let mut files = Vec::new();
        folders.iter().for_each(|f| gather(f, DEEP, &mut files));
        files.sort();
        files.dedup();
        let mut known = self.lock();
        known.retain(|path, _| files.binary_search(path).is_ok());
        files.retain(|path| known.get(path).is_none_or(|l| l.changed != changed(path)));
        drop(known);
        self.done.store(0, Ordering::Relaxed);
        self.all.store(files.len(), Ordering::Relaxed);
        let next = AtomicUsize::new(0);
        std::thread::scope(|threads| {
            for _ in 0..WORKERS.min(files.len()) {
                threads.spawn(|| {
                    while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let looked = look(file, helper);
                        self.lock().insert(file.clone(), looked);
                        self.done.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
        });
        // The system lists Audio Units itself, without loading them.
        if cfg!(target_os = "macos")
            && let Ok(units) = scan_audio_units(helper, PATIENCE)
        {
            let found = units.iter().filter_map(|d| usable(d, PluginFormat::AudioUnit, Path::new(""))).collect();
            self.lock().insert(PathBuf::new(), Looked { found, ..Looked::default() });
        }
    }
}

/// Where scans are kept.
fn kept_at() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create").join("plugins.json"))
}

fn format_of(path: &Path) -> Option<PluginFormat> {
    let ext = path.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("clap") {
        Some(PluginFormat::Clap)
    } else if ext.eq_ignore_ascii_case("vst3") {
        Some(PluginFormat::Vst3)
    } else {
        None
    }
}

/// The plugin files and bundles under `folder`.
fn gather(folder: &Path, deep: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if format_of(&path).is_some() {
            out.push(path);
        } else if deep > 0 && path.is_dir() {
            gather(&path, deep - 1, out);
        }
    }
}

/// When a plugin was last changed, in seconds.
fn changed(path: &Path) -> u64 {
    let at = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    at.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

fn look(file: &Path, helper: &Path) -> Looked {
    let changed = changed(file);
    let Some(format) = format_of(file) else { return Looked::default() };
    match scan(helper, file, PATIENCE) {
        Ok(all) => {
            let found = all.iter().filter_map(|d| usable(d, format, file)).collect();
            Looked { changed, found, error: None }
        }
        Err(e) => Looked { changed, found: Vec::new(), error: Some(e.to_string()) },
    }
}

/// An effect or an instrument; note effects and the like have no slot here.
fn usable(d: &Descriptor, format: PluginFormat, file: &Path) -> Option<Found> {
    (d.is_instrument() || d.is_audio_effect()).then(|| Found {
        name: d.name.clone(),
        maker: d.vendor.clone(),
        instrument: d.is_instrument(),
        plugin: PluginRef { format, file: file.into(), id: d.id.clone(), state: None, knobs: Vec::new() },
    })
}

/// Where each system keeps plugins, and what `CLAP_PATH` and `VST3_PATH` add.
fn folders() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut out: Vec<PathBuf> = Vec::new();
    for name in ["CLAP_PATH", "VST3_PATH"] {
        out.extend(std::env::var_os(name).iter().flat_map(std::env::split_paths));
    }
    if cfg!(windows) {
        for base in [var("COMMONPROGRAMFILES"), var("LOCALAPPDATA").map(|d| d.join("Programs").join("Common"))] {
            out.extend(base.iter().flat_map(|b| [b.join("CLAP"), b.join("VST3")]));
        }
    } else if cfg!(target_os = "macos") {
        let shared = Some(PathBuf::from("/Library/Audio/Plug-Ins"));
        for base in [shared, var("HOME").map(|h| h.join("Library/Audio/Plug-Ins"))] {
            out.extend(base.iter().flat_map(|b| [b.join("CLAP"), b.join("VST3")]));
        }
    } else {
        out.extend(var("HOME").iter().flat_map(|h| [h.join(".clap"), h.join(".vst3")]));
        for lib in ["/usr/lib", "/usr/lib64", "/usr/local/lib"].map(Path::new) {
            out.extend([lib.join("clap"), lib.join("vst3")]);
        }
    }
    out
}

fn to_json(files: &HashMap<PathBuf, Looked>) -> Value {
    let found = |f: &Found| json!({ "name": f.name, "maker": f.maker, "instrument": f.instrument, "plugin": f.plugin });
    let file = |(path, l): (&PathBuf, &Looked)| {
        json!({ "file": path, "changed": l.changed, "error": l.error,
            "found": l.found.iter().map(found).collect::<Vec<_>>() })
    };
    json!(files.iter().map(file).collect::<Vec<_>>())
}

fn from_json(v: &Value) -> HashMap<PathBuf, Looked> {
    let text = |v: &Value, k: &str| v[k].as_str().map(String::from);
    let found = |f: &Value| {
        Some(Found {
            name: text(f, "name")?,
            maker: text(f, "maker")?,
            instrument: f["instrument"].as_bool()?,
            plugin: serde_json::from_value(f["plugin"].clone()).ok()?,
        })
    };
    let file = |l: &Value| {
        let looked = Looked {
            changed: l["changed"].as_u64()?,
            found: l["found"].as_array()?.iter().filter_map(found).collect(),
            error: text(l, "error"),
        };
        Some((PathBuf::from(text(l, "file")?), looked))
    };
    v.as_array().into_iter().flatten().filter_map(file).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_files_are_found_in_makers_folders_and_scans_are_kept() {
        let dir = std::env::temp_dir().join(format!("djsugar-shelf-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Maker/Synth.VST3/Contents")).unwrap();
        for f in ["One.clap", "readme.txt", "Maker/Two.clap", "Maker/Synth.VST3/Contents/inner.vst3"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let mut files = Vec::new();
        gather(&dir, DEEP, &mut files);
        files.sort();
        assert_eq!(files, ["Maker/Synth.VST3", "Maker/Two.clap", "One.clap"].map(|f| dir.join(f)));

        // Without a working helper every file fails, with the reason, and is not tried again until it changes.
        let shelf = Shelf::default();
        let gone = dir.join("no-helper");
        shelf.scan(std::slice::from_ref(&dir), &gone);
        assert_eq!((shelf.all.load(Ordering::Relaxed), shelf.done.load(Ordering::Relaxed)), (3, 3));
        assert!(shelf.lock().values().all(|l| l.error.is_some()));
        shelf.scan(std::slice::from_ref(&dir), &gone);
        assert_eq!(shelf.all.load(Ordering::Relaxed), 0);
        std::fs::remove_file(dir.join("One.clap")).unwrap();
        shelf.scan(std::slice::from_ref(&dir), &gone);
        assert_eq!(shelf.lock().len(), 2, "a removed plugin leaves the shelf");
        std::fs::remove_dir_all(&dir).unwrap();

        let d = Descriptor {
            id: "maker.synth".into(),
            name: "Synth".into(),
            vendor: "Maker".into(),
            version: "1".into(),
            features: vec!["instrument".into()],
        };
        let synth = usable(&d, PluginFormat::Vst3, Path::new("/x/Synth.vst3")).unwrap();
        assert!(synth.instrument);
        assert!(
            usable(&Descriptor { features: vec!["note-effect".into()], ..d }, PluginFormat::Clap, Path::new(""))
                .is_none()
        );
        shelf.lock().insert("/x/Synth.vst3".into(), Looked { changed: 7, found: vec![synth.clone()], error: None });
        let back = from_json(&serde_json::from_str(&to_json(&shelf.lock()).to_string()).unwrap());
        assert_eq!(back, *shelf.lock());
        assert_eq!(shelf.list(), [synth]);
    }
}
