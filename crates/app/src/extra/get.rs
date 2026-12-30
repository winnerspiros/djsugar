//! Getting extras: the catalogue and its pictures from the website, each download checked by its size and
//! SHA-256 before the app's own import installs it, and a record of what each install put where.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::catalogue::{self, Catalogue, Item, Kind};
use crate::mods::formats::{self, Kind as Format};
use crate::mods::manifest::Manifest;
use crate::skin::store::{Skins, write_whole};

/// The website the extras come from, and the catalogue on it.
pub const SITE: &str = "https://winnerspiros.github.io/djsugar/";
pub const LIST: &str = "mods/catalogue.json";
/// The app's own folder for the kept catalogue, pictures, downloads and the record of installs.
const DIR: &str = "extra";
const RECORD: &str = "installed.txt";

pub fn url(path: &str) -> String {
    format!("{SITE}{path}")
}

/// The extras folder in the app's data, made when missing.
pub fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

/// `url`'s body, at most `most` bytes, the bytes come so far counted in `got`. Tests ask no network.
pub fn fetch(url: &str, most: u64, got: &AtomicU64) -> Result<Vec<u8>, String> {
    if cfg!(test) {
        return Err("no network in tests".into());
    }
    let mut resp = sugar_net::http::agent()
        .get(url)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .build()
        .call()
        .map_err(|e| format!("the site could not be reached: {e}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("the site answered {status}"));
    }
    let mut body = resp.body_mut().with_config().limit(most).reader();
    let (mut out, mut buf) = (Vec::new(), vec![0u8; 1 << 15]);
    loop {
        let n = body.read(&mut buf).map_err(|e| format!("the download broke off: {e}"))?;
        if n == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&buf[..n]);
        got.store(out.len() as u64, Ordering::Relaxed);
    }
}

/// The catalogue as shown, and why it is the kept copy when it is.
#[derive(Debug)]
pub struct Listed {
    pub catalogue: Catalogue,
    pub offline: Option<String>,
}

/// The catalogue just fetched, kept in `cache` for next time; failing that, the one kept, saying why.
pub fn listed(cache: Option<&Path>, fetched: Result<Vec<u8>, String>) -> Result<Listed, String> {
    match fetched.and_then(|b| catalogue::parse(&b).map(|c| (c, b))) {
        Ok((catalogue, bytes)) => {
            if let Some(d) = cache {
                let _ = write_whole(&d.join("catalogue.json"), &bytes);
            }
            Ok(Listed { catalogue, offline: None })
        }
        Err(why) => {
            let kept = cache.and_then(|d| std::fs::read(d.join("catalogue.json")).ok());
            match kept.map(|b| catalogue::parse(&b)) {
                Some(Ok(catalogue)) => Ok(Listed { catalogue, offline: Some(why) }),
                _ => Err(why),
            }
        }
    }
}

/// Where a preview picture is kept once fetched.
pub fn picture_at(cache: &Path, path: &str) -> PathBuf {
    cache.join("pictures").join(catalogue::sha256(path.as_bytes()))
}

/// Where the last download of an item is kept, for Undo to put it back.
pub fn download_at(cache: &Path, i: &Item) -> PathBuf {
    let ext = i.file.rsplit_once('.').map_or("", |x| x.1);
    cache.join("files").join(format!("{}.{ext}", i.id))
}

/// Whether the bytes are the item the catalogue lists: its size first, then its SHA-256.
pub fn verify(i: &Item, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 != i.size {
        return Err(format!("{} came as {} bytes, not the {} listed: not installed", i.name, bytes.len(), i.size));
    }
    if catalogue::sha256(bytes) != i.sha256 {
        return Err(format!("{} is not the file listed (its SHA-256 differs): not installed", i.name));
    }
    Ok(())
}

/// What an install put in: the item, its version and its files under the data folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub id: String,
    pub version: String,
    pub kept: Vec<String>,
}

/// Every install recorded under `root`.
pub fn records(root: &Path) -> Vec<Record> {
    let m = Manifest::parse(&std::fs::read(dir(root).join(RECORD)).unwrap_or_default());
    let mut ids: Vec<&str> = m.keys().filter_map(|k| k.split_once('.').map(|x| x.0)).collect();
    ids.dedup();
    ids.into_iter()
        .map(|id| {
            let head = format!("{id}.kept.");
            let kept = m.keys().filter(|k| k.starts_with(&head)).filter_map(|k| m.get(k)).map(str::to_owned).collect();
            let version = m.get(&format!("{id}.version")).unwrap_or("").to_owned();
            Record { id: id.to_owned(), version, kept }
        })
        .collect()
}

fn save(root: &Path, all: &[Record]) -> Result<(), String> {
    let mut text = String::from("# What each extra installed, so Uninstall takes away just that.\n");
    for r in all {
        text += &format!("[{}]\nversion = {}\n", r.id, r.version);
        for (n, k) in r.kept.iter().enumerate() {
            text += &format!("kept.{n} = {k}\n");
        }
    }
    write_whole(&dir(root).join(RECORD), text.as_bytes())
}

/// How an item stands here.
#[derive(Clone, Debug, PartialEq)]
pub enum Have {
    No,
    BuiltIn,
    /// Installed, at this version.
    Yes(String),
}

/// Whether the item is installed: by its record while any file it put in is there, a service mod also when
/// one of its id was installed by hand.
pub fn have(root: Option<&Path>, all: &[Record], i: &Item) -> Have {
    if i.built_in {
        return Have::BuiltIn;
    }
    let there = |r: &&Record| root.is_some_and(|root| r.kept.iter().any(|k| root.join(k).is_file()));
    if let Some(r) = all.iter().filter(there).find(|r| r.id == i.id) {
        return Have::Yes(r.version.clone());
    }
    match crate::mods::service::installed().into_iter().find(|m| i.kind() == Kind::Mod && m.id == i.id) {
        Some(m) => Have::Yes(m.version.clone()),
        None => Have::No,
    }
}

/// The skin an installed or built-in skin item is worn by: its file's name or the built-in's id.
pub fn skin_id(all: &[Record], i: &Item) -> Option<String> {
    if i.built_in {
        return Some(i.id.clone());
    }
    let r = all.iter().find(|r| r.id == i.id)?;
    let k = r.kept.iter().find(|k| formats::by_name(k).is_some_and(|f| f.kind == Format::Skin))?;
    k.rsplit('/').next().map(str::to_owned)
}

/// What an install did, to be said.
#[derive(Debug, PartialEq)]
pub struct Done {
    pub record: Record,
    pub skipped: usize,
}

/// Installs a checked download through the app's own import, as opening the file would, and records what it
/// put in. A later version takes the earlier one's place: a pack's earlier files go first, since a pack never
/// writes over a file that is there.
pub fn install(root: &Path, i: &Item, bytes: &[u8]) -> Result<Done, String> {
    verify(i, bytes)?;
    let mut all = records(root);
    let old = all.iter().position(|r| r.id == i.id).map(|n| all.remove(n));
    if i.kind() == Kind::Pack {
        for k in old.iter().flat_map(|r| &r.kept) {
            let _ = std::fs::remove_file(root.join(k));
        }
    }
    let name = i.file.rsplit('/').next().unwrap_or(&i.file);
    let taken = crate::mods::route::take(root, name, "", bytes)?;
    let kept: Vec<String> = taken
        .kept
        .iter()
        .filter_map(|p| p.strip_prefix(root).ok())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    for k in old.iter().flat_map(|r| &r.kept).filter(|k| !kept.contains(k)) {
        let _ = std::fs::remove_file(root.join(k));
    }
    let record = Record { id: i.id.clone(), version: i.version.clone(), kept };
    all.push(record.clone());
    save(root, &all)?;
    if i.kind() == Kind::Mod {
        crate::mods::service::load(&root.join(crate::mods::folders::Folder::Mods.name()));
    }
    Ok(Done { record, skipped: taken.skipped.len() })
}

/// Takes away what an install put in through the app's own removals: a skin as Settings deletes one (Default
/// worn where it was), a service mod as its Remove does; any other file is deleted.
pub fn uninstall(root: &Path, i: &Item, skins: &mut Skins) -> Result<(), String> {
    let mut all = records(root);
    let Some(n) = all.iter().position(|r| r.id == i.id) else {
        return crate::mods::service::remove(&i.id);
    };
    let r = all.remove(n);
    for k in &r.kept {
        let path = root.join(k);
        let file = k.rsplit('/').next().unwrap_or(k);
        match formats::by_name(k).map(|f| f.kind) {
            Some(Format::Skin) => skins.delete(file)?,
            Some(Format::Service) => match crate::mods::service::installed().into_iter().find(|m| m.path == path) {
                Some(m) => crate::mods::service::remove(&m.id)?,
                None => drop(std::fs::remove_file(&path)),
            },
            _ => drop(std::fs::remove_file(&path)),
        }
    }
    save(root, &all)?;
    skins.look_again();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::zip;
    use crate::skin::store::tests::folder_for;

    fn item(id: &str, kind: Kind, file: &str, bytes: &[u8]) -> Item {
        Item {
            id: id.into(),
            kind: Some(kind),
            name: id.into(),
            version: "1".into(),
            size: bytes.len() as u64,
            sha256: catalogue::sha256(bytes),
            file: file.into(),
            ..Item::default()
        }
    }

    fn skin(name: &str) -> Vec<u8> {
        zip::write(&[("skin.txt", format!("name = {name}\n[dj]\naccent = #0f0\n").as_bytes())])
    }

    fn service() -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/mods/plugins/ccmixter.djsmod")).unwrap()
    }

    #[test]
    fn a_download_that_is_not_the_file_listed_is_refused() {
        let root = folder_for("extra-sha");
        let bytes = skin("Night");
        let mut i = item("night", Kind::Skin, "mods/skins/night.djsskin", &bytes);
        i.sha256 = catalogue::sha256(b"something else");
        assert!(install(&root, &i, &bytes).unwrap_err().contains("SHA-256"));
        i.size += 1;
        assert!(install(&root, &i, &bytes).unwrap_err().contains("bytes"));
        assert!(!root.join("skins/dj/night.djsskin").exists() && records(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_skin_installs_is_worn_and_uninstalls() {
        let root = folder_for("extra-skin");
        let mut skins = Skins::load(Some(root.clone()), false);
        let bytes = skin("Night");
        let i = item("night", Kind::Skin, "mods/skins/night.djsskin", &bytes);
        assert_eq!(have(Some(&root), &records(&root), &i), Have::No);
        install(&root, &i, &bytes).unwrap();
        let all = records(&root);
        assert_eq!(have(Some(&root), &all, &i), Have::Yes("1".into()));
        let id = skin_id(&all, &i).unwrap();
        skins.look_again();
        skins.wear(crate::skin::Part::Dj, &id).unwrap();
        uninstall(&root, &i, &mut skins).unwrap();
        assert!(!root.join("skins/dj/night.djsskin").exists());
        assert_eq!(skins.worn(crate::skin::Part::Dj).id, "default", "a removed skin is not left worn");
        assert_eq!(have(Some(&root), &records(&root), &i), Have::No);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_service_mod_installs_and_uninstalls_through_its_remove() {
        let root = folder_for("extra-mod");
        let mut skins = Skins::load(Some(root.clone()), false);
        let bytes = service();
        let i = item("ccmixter", Kind::Mod, "mods/plugins/ccmixter.djsmod", &bytes);
        install(&root, &i, &bytes).unwrap();
        assert!(root.join("mods/ccmixter.djsmod").is_file());
        assert!(crate::mods::service::installed().iter().any(|m| m.id == "ccmixter"));
        uninstall(&root, &i, &mut skins).unwrap();
        assert!(!root.join("mods/ccmixter.djsmod").exists());
        assert!(crate::mods::service::installed().iter().all(|m| m.id != "ccmixter"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pack_records_what_it_put_in_and_uninstall_takes_just_that() {
        let root = folder_for("extra-pack");
        let mut skins = Skins::load(Some(root.clone()), false);
        std::fs::create_dir_all(root.join("skins/dj")).unwrap();
        std::fs::write(root.join("skins/dj/mine.djsskin"), skin("Mine")).unwrap();
        let text = "name = Two\n[item.1]\nkind = skin\npath = a.djsskin\n[item.2]\nkind = skin\npath = b.djsskin\n";
        let (a, b) = (skin("Alpha"), skin("Beta"));
        let bytes = zip::write(&[("pack.txt", text.as_bytes()), ("a.djsskin", &a), ("b.djsskin", &b)]);
        let mut i = item("two", Kind::Pack, "mods/packs/two.djspack", &bytes);
        let done = install(&root, &i, &bytes).unwrap();
        assert_eq!(done.record.kept, ["skins/dj/alpha.djsskin", "skins/dj/beta.djsskin"]);
        i.version = "2".into();
        install(&root, &i, &bytes).unwrap();
        assert_eq!(records(&root).len(), 1, "an update takes the earlier one's place");
        assert!(root.join("skins/dj/alpha.djsskin").is_file(), "the update put its files back in");
        uninstall(&root, &i, &mut skins).unwrap();
        assert!(!root.join("skins/dj/alpha.djsskin").exists() && !root.join("skins/dj/beta.djsskin").exists());
        assert!(root.join("skins/dj/mine.djsskin").is_file(), "what the pack did not put in stays");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_controller_mapping_installs_into_its_folder_and_uninstalls() {
        let root = folder_for("extra-con");
        let mut skins = Skins::load(Some(root.clone()), false);
        let bytes = zip::write(&[("controller.txt", b"name = Pad\n".as_slice())]);
        let i = item("pad", Kind::Controller, "mods/controllers/pad.djscon", &bytes);
        install(&root, &i, &bytes).unwrap();
        assert!(root.join("controllers/pad.djscon").is_file());
        uninstall(&root, &i, &mut skins).unwrap();
        assert!(!root.join("controllers/pad.djscon").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn offline_the_kept_catalogue_is_shown_with_why() {
        let root = folder_for("extra-offline");
        let cache = dir(&root);
        assert!(listed(Some(&cache), Err("down".into())).is_err(), "nothing kept yet");
        let fresh = catalogue::tests::one("");
        let got = listed(Some(&cache), Ok(fresh.into_bytes())).unwrap();
        assert!(got.offline.is_none() && got.catalogue.items.len() == 1);
        let later = listed(Some(&cache), Err("the site could not be reached".into())).unwrap();
        assert_eq!(later.catalogue, got.catalogue);
        assert!(later.offline.unwrap().contains("reached"));
        let broken = listed(Some(&cache), Ok(b"{".to_vec())).unwrap();
        assert!(broken.offline.is_some(), "a broken answer falls back to the kept list too");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tests_never_reach_the_network() {
        assert!(fetch(&url(LIST), 1 << 20, &AtomicU64::new(0)).is_err());
    }
}
