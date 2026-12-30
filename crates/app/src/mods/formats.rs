//! The app's own file formats: what each is called, how systems know it, and which folder it goes in.

use super::folders::Folder;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Skin,
    Pack,
    /// A ready mix from Prepare, with its songs' maps and audio.
    Mix,
    /// A controller mapping: `controller.txt`, `bindings.txt` and its scripts.
    Controller,
    /// A streaming service described in `mod.txt` and `service.txt`, run by the app's engine.
    Service,
}

#[derive(Debug)]
pub struct Format {
    pub kind: Kind,
    pub extension: &'static str,
    pub mime: &'static str,
    /// What it is described as to people; its Apple type is `com.djsugar.` and the end of its mime.
    pub title: &'static str,
    pub folder: Folder,
    /// The file inside the zip that tells this format from another when a name is lost.
    pub marker: &'static str,
}

/// Every format; a new one (effects `.djsfx`, light shows `.djslight`) is one more line here.
pub const FORMATS: [Format; 5] = [
    Format {
        kind: Kind::Skin,
        extension: "djsskin",
        mime: "application/vnd.djsugar.skin",
        title: "DJ Sugar skin",
        folder: Folder::DjSkins,
        marker: "skin.txt",
    },
    Format {
        kind: Kind::Pack,
        extension: "djspack",
        mime: "application/vnd.djsugar.pack",
        title: "DJ Sugar pack",
        folder: Folder::Packs,
        marker: "pack.txt",
    },
    Format {
        kind: Kind::Mix,
        extension: crate::prepare::mix::bundle::BUNDLE,
        mime: "application/vnd.djsugar.mix",
        title: "DJ Sugar ready mix",
        folder: Folder::Mixes,
        marker: "project.sugarmix",
    },
    Format {
        kind: Kind::Controller,
        extension: "djscon",
        mime: "application/vnd.djsugar.controller",
        title: "DJ Sugar controller mapping",
        folder: Folder::Controllers,
        marker: "controller.txt",
    },
    Format {
        kind: Kind::Service,
        extension: "djsmod",
        mime: "application/vnd.djsugar.mod",
        title: "DJ Sugar service mod",
        folder: Folder::Mods,
        marker: "service.txt",
    },
];

/// Every format's extension, for a file chooser's filter.
#[cfg(not(target_os = "android"))]
pub const EXTENSIONS: [&str; FORMATS.len()] = {
    let mut out = [""; FORMATS.len()];
    let mut i = 0;
    while i < FORMATS.len() {
        out[i] = FORMATS[i].extension;
        i += 1;
    }
    out
};

/// The format a file name ends in, in any case.
pub fn by_name(name: &str) -> Option<&'static Format> {
    let (_, ext) = name.rsplit_once('.')?;
    FORMATS.iter().find(|f| f.extension.eq_ignore_ascii_case(ext))
}

/// The format a system's type names, as a share or an open hands it in.
pub fn by_mime(mime: &str) -> Option<&'static Format> {
    FORMATS.iter().find(|f| f.mime.eq_ignore_ascii_case(mime.trim()))
}

/// The format of a file by its name, else by its type, else by what is inside the zip.
pub fn sniff(name: &str, mime: &str, bytes: &[u8]) -> Option<&'static Format> {
    by_name(name).or_else(|| by_mime(mime)).or_else(|| {
        let names = super::zip::list(bytes, &super::zip::PACK).ok()?;
        FORMATS.iter().find(|f| names.iter().any(|e| e.name.eq_ignore_ascii_case(f.marker)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_or_type_tells_its_format() {
        assert_eq!(by_name("Night.DJSSKIN").map(|f| f.kind), Some(Kind::Skin));
        assert_eq!(by_name("all.djspack").map(|f| f.kind), Some(Kind::Pack));
        assert_eq!(by_name("set.sugarmixpack").map(|f| f.kind), Some(Kind::Mix));
        assert_eq!(by_name("deck.djscon").map(|f| f.folder), Some(Folder::Controllers));
        assert!(by_name("skin.zip").is_none() && by_name("djsskin").is_none());
        assert_eq!(by_mime("application/vnd.djsugar.pack").map(|f| f.kind), Some(Kind::Pack));
    }

    #[test]
    fn a_file_with_no_name_is_known_by_what_it_holds() {
        let skin = super::super::zip::write(&[("skin.txt", b"name = x")]);
        assert_eq!(sniff("", "application/octet-stream", &skin).map(|f| f.kind), Some(Kind::Skin));
        assert!(sniff("", "", b"PK nonsense").is_none());
    }

    #[test]
    fn every_system_is_told_of_every_format() {
        let android = include_str!("../../../../platform/android/AndroidManifest.xml");
        let package = include_str!("../../../../xtask/src/package.rs");
        for f in &FORMATS {
            assert!(
                android.contains(f.mime) && android.contains(&format!("\\\\.{}\"", f.extension)),
                "{}",
                f.extension
            );
            assert!(package.contains(&format!("(\"{}\", \"{}\"", f.extension, f.mime)), "{}", f.extension);
        }
    }

    #[test]
    fn every_format_has_its_own_names() {
        for (i, a) in FORMATS.iter().enumerate() {
            for b in &FORMATS[i + 1..] {
                assert!(a.extension != b.extension && a.mime != b.mime);
            }
        }
    }
}
