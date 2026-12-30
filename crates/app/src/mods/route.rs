//! Taking in any of the app's own files, each checked by its own reader and put in its folder; and looking over
//! the folders for what was put there by hand, the bad ones listed with why.

use std::path::{Path, PathBuf};

use super::folders::{self, FOLDERS, Folder};
use super::formats::{self, Format, Kind};
use super::{pack, zip};

/// The most a file taken in may be, before it is read at all.
const MOST: u64 = 512 << 20;

/// What one file is, checked as its format: ready to keep, or why not.
pub fn check(format: &Format, bytes: &[u8]) -> Result<String, String> {
    match format.kind {
        Kind::Skin => crate::skin::Skin::open(bytes).map(|s| s.name),
        Kind::Service => super::service::ModService::open(bytes, PathBuf::new()).map(|m| m.name),
        Kind::Pack | Kind::Mix | Kind::Controller => {
            let entries = zip::list(bytes, &zip::PACK)?;
            if !entries.iter().any(|e| e.name.eq_ignore_ascii_case(format.marker)) {
                return Err(format!("no {} inside: this is not a {}", format.marker, format.title));
            }
            Ok(String::new())
        }
    }
}

/// What taking a file in did.
#[derive(Debug, PartialEq)]
pub struct Taken {
    pub kind: Kind,
    /// The pack's name, when it was one.
    pub pack: String,
    /// Where each file went.
    pub kept: Vec<PathBuf>,
    /// A pack's items that were not, and why.
    pub skipped: Vec<(String, String)>,
}

/// A plain file name for `name`, its extension made the format's own.
fn plain(name: &str, format: &Format) -> String {
    let stem = name.rsplit(['/', '\\']).next().unwrap_or("").rsplit_once('.').map_or(name, |x| x.0);
    let stem: String = stem.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '-' }).take(64).collect();
    let stem = stem.trim_matches('-');
    format!("{}.{}", if stem.is_empty() { "imported" } else { stem }, format.extension)
}

/// Takes in `bytes`, a file called `name`, into its folder under `root`: a pack's items each into theirs.
pub fn take(root: &Path, name: &str, mime: &str, bytes: &[u8]) -> Result<Taken, String> {
    let format = formats::sniff(name, mime, bytes).ok_or("not a DJ Sugar file")?;
    if format.kind == Kind::Pack {
        let p = pack::open(root, bytes)?;
        let skipped = p
            .items
            .iter()
            .filter_map(|i| match &i.ready {
                pack::Ready::Skipped(why) => Some((i.name.clone(), why.clone())),
                pack::Ready::Yes { clash: true, .. } => {
                    Some((i.name.clone(), "one of that name is kept already".into()))
                }
                pack::Ready::Yes { .. } => None,
            })
            .collect();
        let kept = p
            .items
            .iter()
            .filter(|i| i.chosen)
            .filter_map(|i| match &i.ready {
                pack::Ready::Yes { to, .. } => Some(to.clone()),
                pack::Ready::Skipped(_) => None,
            })
            .collect();
        pack::install(&p)?;
        return Ok(Taken { kind: Kind::Pack, pack: p.name.clone(), kept, skipped });
    }
    check(format, bytes)?;
    let to = match format.kind {
        Kind::Skin => crate::skin::store::destination(root, &crate::skin::Skin::open(bytes)?).0,
        Kind::Service => super::service::destination(root, bytes)?.0,
        _ => root.join(format.folder.name()).join(plain(name, format)),
    };
    crate::skin::store::write_whole(&to, bytes)?;
    Ok(Taken { kind: format.kind, pack: String::new(), kept: vec![to], skipped: Vec::new() })
}

/// Takes in the file at `path`, as [`take`] does.
pub fn take_file(root: &Path, path: &Path) -> Result<Taken, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MOST {
        return Err("the file is too big".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    take(root, &path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(), "", &bytes)
}

/// One folder as the Files page shows it.
#[derive(Debug, PartialEq)]
pub struct Looked {
    pub folder: Folder,
    pub count: usize,
    /// Files of the folder's format that do not read, and why.
    pub skipped: Vec<(String, String)>,
    /// What the folder holds, by name.
    pub files: Vec<PathBuf>,
}

/// Every folder under `root`, its files counted; the files of a format checked as they would be on import.
pub fn scan(root: &Path) -> Vec<Looked> {
    FOLDERS
        .iter()
        .map(|&(folder, name, _)| {
            let files = folders::files_in(&root.join(name));
            let mut skipped = Vec::new();
            for path in &files {
                let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let Some(format) = formats::by_name(&file).filter(|f| f.folder == folder) else { continue };
                let read = match std::fs::metadata(path) {
                    Ok(m) if m.len() > MOST => Err("too big".to_string()),
                    _ => std::fs::read(path).map_err(|e| e.to_string()),
                };
                if let Err(why) = read.and_then(|b| check(format, &b)) {
                    skipped.push((file, why));
                }
            }
            Looked { folder, count: files.len() - skipped.len(), skipped, files }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::store::tests::folder_for;

    fn skin(name: &str, part: &str) -> Vec<u8> {
        zip::write(&[("skin.txt", format!("name = {name}\npart = {part}\n").as_bytes())])
    }

    #[test]
    fn each_kind_of_file_goes_to_its_own_folder() {
        let root = folder_for("route");
        let t = take(&root, "Night.djsskin", "", &skin("Night", "dj")).unwrap();
        assert_eq!(t.kept, [root.join("skins/dj/night.djsskin")]);
        let t = take(&root, "x.djsskin", "", &skin("Calm", "player")).unwrap();
        assert_eq!(t.kept, [root.join("skins/player/calm.djsskin")]);
        let con = zip::write(&[("controller.txt", b"name = x"), ("bindings.txt", b"")]);
        assert_eq!(take(&root, "My Deck.djscon", "", &con).unwrap().kept, [root.join("controllers/My-Deck.djscon")]);
        let mix = zip::write(&[("project.sugarmix", b"{}"), ("songs.txt", b"")]);
        assert_eq!(take(&root, "", "", &mix).unwrap().kept, [root.join("mixes/imported.sugarmixpack")]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pack_spreads_its_items_and_says_what_it_skipped() {
        let root = folder_for("route-pack");
        let con = zip::write(&[("controller.txt", b"name = x")]);
        let text = "[item.1]\nkind = skin\npath = a.djsskin\n[item.2]\nkind = controller\npath = c.djscon\n";
        let a = skin("Alpha", "both");
        let p = zip::write(&[("pack.txt", text.as_bytes()), ("a.djsskin", &a), ("c.djscon", &con)]);
        let t = take(&root, "all.djspack", "", &p).unwrap();
        assert_eq!(t.kept, [root.join("skins/dj/alpha.djsskin")]);
        assert_eq!(t.skipped.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn what_is_not_ours_or_does_not_read_is_refused_and_nothing_is_kept() {
        let root = folder_for("route-bad");
        assert!(take(&root, "song.mp3", "", b"ID3").is_err());
        assert!(take(&root, "x.djsskin", "", b"PK\x03\x04 broken").is_err());
        assert!(take(&root, "x.djscon", "", &zip::write(&[("readme", b"")])).is_err());
        assert!(scan(&root).iter().all(|l| l.count == 0 && l.skipped.is_empty()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn files_dropped_in_by_hand_are_counted_and_bad_ones_listed_with_why() {
        let root = folder_for("scan");
        std::fs::create_dir_all(root.join("skins/dj")).unwrap();
        std::fs::create_dir_all(root.join("samples")).unwrap();
        std::fs::write(root.join("skins/dj/good.djsskin"), skin("Good", "dj")).unwrap();
        std::fs::write(root.join("skins/dj/bad.djsskin"), b"rubbish").unwrap();
        std::fs::write(root.join("samples/horn.wav"), b"RIFF").unwrap();
        let looked = scan(&root);
        let dj = looked.iter().find(|l| l.folder == Folder::DjSkins).unwrap();
        assert_eq!((dj.count, dj.skipped.len(), dj.skipped[0].0.as_str()), (1, 1, "bad.djsskin"));
        assert_eq!(looked.iter().find(|l| l.folder == Folder::Samples).unwrap().count, 1);
        assert_eq!(looked.len(), FOLDERS.len());
        let _ = std::fs::remove_dir_all(&root);
    }
}
