//! Packs: one `.djspack` zip holding many items, each a whole file of its own format checked by that format's
//! own reader, listed in `pack.txt`. Installed all chosen or none.

use std::path::{Path, PathBuf};

use super::formats::{self, Kind};
use super::manifest::Manifest;
use super::zip;

pub const FORMAT: u32 = 1;

/// What an item in a pack is, as it would be installed.
#[derive(Debug)]
pub enum Ready {
    /// Checked: where it goes, whether one of that name is there, and its bytes.
    Yes { to: PathBuf, clash: bool, bytes: Vec<u8> },
    /// Not installable here, and why: a kind this app does not know, or a file that did not read.
    Skipped(String),
}

#[derive(Debug)]
pub struct Item {
    pub name: String,
    pub ready: Ready,
    /// Ticked to install: every ready item that takes nobody's place, at first.
    pub chosen: bool,
}

#[derive(Debug, Default)]
pub struct Pack {
    pub name: String,
    pub items: Vec<Item>,
}

/// An item's bytes checked as its own format, and where in `root` it would go.
fn check(root: &Path, kind: Kind, bytes: Vec<u8>) -> Result<(PathBuf, bool, Vec<u8>), String> {
    match kind {
        Kind::Skin => {
            let skin = crate::skin::Skin::open(&bytes)?;
            let (to, clash) = crate::skin::store::destination(root, &skin);
            Ok((to, clash, bytes))
        }
        Kind::Service => {
            let (to, clash) = super::service::destination(root, &bytes)?;
            Ok((to, clash, bytes))
        }
        Kind::Pack => Err("packs inside packs are not opened".into()),
        Kind::Mix => Err("ready mixes open from Prepare's MIXES".into()),
        Kind::Controller => Err("controller mappings install from Settings > Controllers in this build".into()),
    }
}

/// Reads a pack: refused whole only when it is no pack or broken; any one item that cannot be installed is
/// listed as skipped, with why.
pub fn open(root: &Path, bytes: &[u8]) -> Result<Pack, String> {
    let entries = zip::list(bytes, &zip::PACK)?;
    let head = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("pack.txt"))
        .ok_or("no pack.txt inside: this is not a pack")?;
    let m = Manifest::parse(&zip::read(bytes, head)?);
    let format = m.get("format").map_or(Some(1), |f| f.parse::<u32>().ok()).ok_or("its format is not a number")?;
    if format > FORMAT {
        return Err(format!("made for pack format {format}; this app reads up to {FORMAT}. Update the app"));
    }
    let text = |k: &str| m.get(k).unwrap_or("").chars().take(64).collect::<String>();
    let mut pack = Pack { name: text("name"), items: Vec::new() };
    let mut sections: Vec<&str> =
        m.keys().filter_map(|k| k.strip_prefix("item.")?.split_once('.').map(|x| x.0)).collect();
    sections.dedup();
    for n in sections {
        let at = |k: &str| m.get(&format!("item.{n}.{k}")).unwrap_or("").to_owned();
        let (path, kind) = (at("path"), at("kind").to_ascii_lowercase());
        let name = Some(at("name")).filter(|x| !x.is_empty()).unwrap_or_else(|| path.clone());
        let format = formats::FORMATS.iter().find(|f| {
            let k = format!("{:?}", f.kind).to_ascii_lowercase();
            k == kind || f.extension == kind
        });
        let ready = match (format, entries.iter().find(|e| e.name == path)) {
            (None, _) => Ready::Skipped(format!("a kind this app does not know yet: {kind:?}")),
            (_, None) => Ready::Skipped(format!("{path} is not inside")),
            (Some(f), Some(e)) => match zip::read(bytes, e).and_then(|b| check(root, f.kind, b)) {
                Ok((to, clash, bytes)) => Ready::Yes { to, clash, bytes },
                Err(why) => Ready::Skipped(why),
            },
        };
        let chosen = matches!(ready, Ready::Yes { clash: false, .. });
        pack.items.push(Item { name, ready, chosen });
    }
    if pack.items.is_empty() {
        return Err("the pack lists nothing".into());
    }
    Ok(pack)
}

/// Installs the chosen items, all or none: each written beside its place first, then all moved in; anything
/// they replace kept until every one is in, and put back when any fails.
pub fn install(pack: &Pack) -> Result<usize, String> {
    let chosen: Vec<(&PathBuf, &[u8])> = pack
        .items
        .iter()
        .filter(|i| i.chosen)
        .filter_map(|i| match &i.ready {
            Ready::Yes { to, bytes, .. } => Some((to, bytes.as_slice())),
            Ready::Skipped(_) => None,
        })
        .collect();
    let stamp = std::process::id();
    let aside = |to: &Path| to.with_extension(format!("old-{stamp}"));
    let fresh = |to: &Path| to.with_extension(format!("new-{stamp}"));
    let mut written = Vec::new();
    let mut moved: Vec<(&PathBuf, bool)> = Vec::new();
    let undo = |written: &[PathBuf], moved: &[(&PathBuf, bool)]| {
        for (to, replaced) in moved.iter().rev() {
            let _ = std::fs::remove_file(to);
            if *replaced {
                let _ = std::fs::rename(aside(to), to);
            }
        }
        for w in written {
            let _ = std::fs::remove_file(w);
        }
    };
    let result = (|| {
        for (to, bytes) in &chosen {
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(fresh(to), bytes).map_err(|e| format!("{}: {e}", to.display()))?;
            written.push(fresh(to));
        }
        for (to, _) in &chosen {
            let replaced = to.exists();
            if replaced {
                std::fs::rename(to, aside(to)).map_err(|e| format!("{}: {e}", to.display()))?;
            }
            moved.push((to, replaced));
            std::fs::rename(fresh(to), to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            for (to, replaced) in &moved {
                if *replaced {
                    let _ = std::fs::remove_file(aside(to));
                }
            }
            Ok(chosen.len())
        }
        Err(why) => {
            undo(&written, &moved);
            Err(why)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::store::tests::folder_for;

    fn skin(name: &str) -> Vec<u8> {
        zip::write(&[("skin.txt", format!("name = {name}\n[dj]\naccent = #0f0\n").as_bytes())])
    }

    fn mixed() -> Vec<u8> {
        let mut text = String::from("name = Mixed\n");
        for (n, (kind, path)) in
            [("skin", "a.djsskin"), ("skin", "b.djsskin"), ("lightshow", "x.djslight"), ("skin", "none.djsskin")]
                .iter()
                .enumerate()
        {
            text += &format!("[item.{n}]\nkind = {kind}\npath = {path}\n");
        }
        let (a, b) = (skin("Alpha"), skin("Beta"));
        zip::write(&[("pack.txt", text.as_bytes()), ("a.djsskin", &a), ("b.djsskin", &b), ("x.djslight", b"lights")])
    }

    #[test]
    fn a_mixed_pack_installs_its_skins_and_skips_what_it_cannot() {
        let root = folder_for("pack-mixed");
        let p = open(&root, &mixed()).unwrap();
        assert_eq!(p.name, "Mixed");
        let skipped: Vec<_> =
            p.items.iter().filter(|i| matches!(i.ready, Ready::Skipped(_))).map(|i| i.name.as_str()).collect();
        assert_eq!(skipped, ["x.djslight", "none.djsskin"]);
        assert_eq!(install(&p).unwrap(), 2);
        assert!(root.join("skins/dj/alpha.djsskin").is_file() && root.join("skins/dj/beta.djsskin").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_items_chosen_are_installed() {
        let root = folder_for("pack-some");
        let mut p = open(&root, &mixed()).unwrap();
        p.items[1].chosen = false;
        assert_eq!(install(&p).unwrap(), 1);
        assert!(root.join("skins/dj/alpha.djsskin").is_file() && !root.join("skins/dj/beta.djsskin").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_item_taking_an_installed_ones_name_waits_to_be_chosen() {
        let root = folder_for("pack-clash");
        std::fs::create_dir_all(root.join("skins/dj")).unwrap();
        std::fs::write(root.join("skins/dj/alpha.djsskin"), b"mine").unwrap();
        let mut p = open(&root, &mixed()).unwrap();
        assert!(matches!(p.items[0].ready, Ready::Yes { clash: true, .. }) && !p.items[0].chosen);
        install(&p).unwrap();
        assert_eq!(std::fs::read(root.join("skins/dj/alpha.djsskin")).unwrap(), b"mine");
        p.items[0].chosen = true;
        install(&p).unwrap();
        assert_eq!(std::fs::read(root.join("skins/dj/alpha.djsskin")).unwrap(), skin("Alpha"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_install_puts_everything_back() {
        let root = folder_for("pack-rollback");
        let blocked = root.join(format!("skins/dj/beta.new-{}", std::process::id()));
        std::fs::create_dir_all(&blocked).unwrap();
        std::fs::write(root.join("skins/dj/alpha.djsskin"), b"mine").unwrap();
        let mut p = open(&root, &mixed()).unwrap();
        for i in &mut p.items {
            i.chosen = matches!(i.ready, Ready::Yes { .. });
        }
        assert!(install(&p).is_err());
        assert_eq!(std::fs::read(root.join("skins/dj/alpha.djsskin")).unwrap(), b"mine");
        assert!(blocked.is_dir() && !root.join("skins/dj/beta.djsskin").exists());
        let left: Vec<_> = std::fs::read_dir(root.join("skins/dj")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 2, "{left:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_bomb_inside_a_pack_is_skipped_and_the_rest_still_installs() {
        let root = folder_for("pack-bomb");
        let zeros = vec![0u8; 40 << 20];
        let bomb = zip::write(&[("skin.txt", b"name = Boom"), ("big.png", &zeros)]);
        let inner = zip::write(&[("pack.txt", b"[item.1]\nkind = pack\npath = p.djspack\n"), ("x", b"x")]);
        let text = "[item.1]\nkind = skin\npath = bomb.djsskin\n[item.2]\nkind = skin\npath = ok.djsskin\n[item.3]\nkind = pack\npath = in.djspack\n";
        let ok = skin("Fine");
        let p = zip::write(&[
            ("pack.txt", text.as_bytes()),
            ("bomb.djsskin", &bomb),
            ("ok.djsskin", &ok),
            ("in.djspack", &inner),
        ]);
        let p = open(&root, &p).unwrap();
        assert!(matches!(&p.items[0].ready, Ready::Skipped(w) if w.contains("too big")));
        assert!(matches!(&p.items[2].ready, Ready::Skipped(w) if w.contains("inside packs")));
        assert_eq!(install(&p).unwrap(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn garbage_is_no_pack_and_never_panics() {
        let root = folder_for("pack-garbage");
        assert!(open(&root, b"").is_err());
        assert!(open(&root, &zip::write(&[("pack.txt", b"")])).is_err());
        let mut good = mixed();
        for i in (0..good.len()).step_by(37) {
            good[i] ^= 0x5a;
            let _ = open(&root, &good);
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
