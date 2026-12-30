//! The list of extras the website offers, `site/mods/catalogue.json`: read here with every field checked; its
//! test makes it from the files under `site/mods` and the built-in skins so it never drifts from them.

use serde_json::Value;

use crate::mods::formats::{self, Kind as Format};
use crate::mods::zip;

/// The schema this app reads; a newer catalogue is refused whole, so the app asks to be updated.
pub const SCHEMA: u64 = 1;
/// The most the catalogue may be, and how many items it may list.
pub const MOST: usize = 256 << 10;
const ITEMS: usize = 500;
/// The most one download may be: a pack's own limit.
pub const FILE_MOST: u64 = zip::PACK.total;
/// The longest a line of text in an item may be, in characters.
const TEXT: usize = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mod,
    Skin,
    Pack,
    Controller,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Mod, Self::Skin, Self::Pack, Self::Controller];

    pub fn name(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Skin => "skin",
            Self::Pack => "pack",
            Self::Controller => "controller",
        }
    }

    /// What its tab and badge say.
    pub fn label(self) -> &'static str {
        match self {
            Self::Mod => "Mods",
            Self::Skin => "Skins",
            Self::Pack => "Sample packs",
            Self::Controller => "Controllers",
        }
    }

    pub fn format(self) -> Format {
        match self {
            Self::Mod => Format::Service,
            Self::Skin => Format::Skin,
            Self::Pack => Format::Pack,
            Self::Controller => Format::Controller,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub id: String,
    pub kind: Option<Kind>,
    pub name: String,
    pub author: String,
    pub version: String,
    pub summary: String,
    pub size: u64,
    pub sha256: String,
    /// The file, relative to the site; empty for a built-in skin that has no download.
    pub file: String,
    pub previews: Vec<String>,
    pub min_app: String,
    pub licence: String,
    /// Shipped inside the app: always there, never installed or removed.
    pub built_in: bool,
}

impl Item {
    pub fn kind(&self) -> Kind {
        self.kind.unwrap_or(Kind::Mod)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalogue {
    pub items: Vec<Item>,
}

/// A path on the site: relative, plain parts, nothing climbing out.
fn site_path(p: &str) -> bool {
    zip::safe_name(p) && !p.ends_with('/') && p.len() <= 200
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// One item, or why it is passed over.
fn item(v: &Value) -> Result<Item, String> {
    let text = |k: &str| -> String {
        v.get(k).and_then(Value::as_str).map(|s| s.trim().chars().take(TEXT).collect()).unwrap_or_default()
    };
    let id = text("id");
    if !plain_id(&id) {
        return Err(format!("an item's id {id:?} is not letters, digits and dashes"));
    }
    let kind = Kind::ALL
        .into_iter()
        .find(|k| k.name() == text("kind"))
        .ok_or(format!("{id}: a kind this app does not know"))?;
    let built_in = v.get("builtin").and_then(Value::as_bool).unwrap_or(false);
    let file = text("file");
    let size = v.get("size").and_then(Value::as_u64).unwrap_or(0);
    let sha256 = text("sha256").to_ascii_lowercase();
    if !file.is_empty() || !built_in {
        let format = formats::by_name(&file).filter(|f| f.kind == kind.format());
        if !site_path(&file) || format.is_none() {
            return Err(format!("{id}: its file {file:?} is not a {} on the site", kind.name()));
        }
        if size == 0 || size > FILE_MOST {
            return Err(format!("{id}: a size of {size} bytes"));
        }
        if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("{id}: no SHA-256 to check it by"));
        }
    }
    let previews: Vec<String> = v
        .get("previews")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|p| site_path(p))
        .take(4)
        .map(str::to_owned)
        .collect();
    let name = Some(text("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
    Ok(Item {
        kind: Some(kind),
        name,
        author: text("author"),
        version: text("version"),
        summary: text("summary"),
        size,
        sha256,
        file,
        previews,
        min_app: text("min_app"),
        licence: text("licence"),
        built_in,
        id,
    })
}

/// Reads a catalogue: refused whole when it is too big, not JSON or of a newer schema; an item that does not
/// check is left out, and fields this app does not know are passed over.
pub fn parse(bytes: &[u8]) -> Result<Catalogue, String> {
    if bytes.len() > MOST {
        return Err("the list of extras is too big".into());
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("the list of extras does not read: {e}"))?;
    let schema = v.get("schema").and_then(Value::as_u64).ok_or("the list of extras has no schema")?;
    if schema > SCHEMA {
        return Err("the list of extras is newer than this app: update DJ Sugar".into());
    }
    let mut items: Vec<Item> = Vec::new();
    for one in v.get("items").and_then(Value::as_array).into_iter().flatten().take(ITEMS) {
        match item(one) {
            Ok(i) if items.iter().all(|o| o.id != i.id) => items.push(i),
            Ok(i) => crate::log::note(&format!("extra: {} is listed twice", i.id)),
            Err(why) => crate::log::note(&format!("extra: {why}")),
        }
    }
    Ok(Catalogue { items })
}

/// Whether version `a` is later than `b`, read as dotted numbers.
pub fn newer(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (crate::skin::version(a), crate::skin::version(b));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

/// Whether this app is new enough for an item.
pub fn fits(i: &Item) -> bool {
    i.min_app.is_empty() || !newer(&i.min_app, env!("CARGO_PKG_VERSION"))
}

pub fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::mods::manifest::Manifest;
    use serde_json::json;
    use std::path::Path;

    /// The text file inside an extra that names it: `mod.txt` for a service mod, else its format's marker.
    fn head(format: &formats::Format, bytes: &[u8]) -> Result<Manifest, String> {
        let entries = zip::list(bytes, &zip::PACK)?;
        let want = if format.kind == Format::Service { "mod.txt" } else { format.marker };
        let e = entries.iter().find(|e| e.name.eq_ignore_ascii_case(want)).ok_or(format!("no {want} inside"))?;
        Ok(Manifest::parse(&zip::read(bytes, e)?))
    }

    /// Every file under `dir`, by path, folders walked in order.
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let mut all: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        all.sort();
        for p in all {
            if p.is_dir() { walk(&p, out) } else { out.push(p) }
        }
    }

    /// The catalogue of the repository at `repo`: every extra under `site/mods` with its real size and SHA-256,
    /// the built-in skins of `res/skins`, and what `site/mods/notes.txt` says of each.
    pub(crate) fn build(repo: &Path) -> Result<String, String> {
        let site = repo.join("site");
        let notes = Manifest::parse(&std::fs::read(site.join("mods/notes.txt")).unwrap_or_default());
        let mut items: Vec<(Kind, String, Value)> = Vec::new();
        let add = |kind: Kind, id: String, look: &str, mut v: Value, items: &mut Vec<(Kind, String, Value)>| {
            let note = |k: &str| notes.get(&format!("{id}.{k}")).unwrap_or("").to_owned();
            let img = format!("img/{}s", kind.name());
            let head = format!("{look}-");
            let mut previews: Vec<String> = std::fs::read_dir(site.join(&img))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.starts_with(&head) && n.ends_with(".webp"))
                .map(|n| format!("{img}/{n}"))
                .collect();
            previews.sort_by_key(|p| (!p.ends_with("-card.webp"), p.clone()));
            v["id"] = json!(id);
            v["kind"] = json!(kind.name());
            v["summary"] = json!(note("summary"));
            v["licence"] = json!(note("licence"));
            v["previews"] = json!(previews);
            items.push((kind, id, v));
            Ok::<(), String>(())
        };
        let mut files = Vec::new();
        walk(&site.join("mods"), &mut files);
        let built = |name: &str| {
            let named = |t: &[u8]| Manifest::parse(t).get("name").is_some_and(|n| n == name);
            crate::skin::BUILT_IN.iter().find(|b| named(b.1)).map(|b| b.0)
        };
        for path in files {
            let rel = path.strip_prefix(&site).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
            let Some(format) = formats::by_name(&rel) else { continue };
            let Some(kind) = Kind::ALL.into_iter().find(|k| k.format() == format.kind) else { continue };
            let bytes = std::fs::read(&path).map_err(|e| format!("{rel}: {e}"))?;
            crate::mods::route::check(format, &bytes).map_err(|e| format!("{rel}: {e}"))?;
            let m = head(format, &bytes).map_err(|e| format!("{rel}: {e}"))?;
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let get = |k: &str| m.get(k).unwrap_or("").to_owned();
            let inside = (kind == Kind::Skin).then(|| built(&get("name"))).flatten();
            let id = inside.map_or_else(|| m.get("id").map_or(stem.clone(), str::to_owned), str::to_owned);
            let v = json!({
                "name": get("name"), "author": get("author"), "version": get("version"), "min_app": get("min_app"),
                "size": bytes.len(), "sha256": sha256(&bytes), "file": rel, "builtin": inside.is_some(),
            });
            add(kind, id, &stem, v, &mut items)?;
        }
        for (id, text) in crate::skin::BUILT_IN {
            if items.iter().any(|i| i.1 == id) {
                continue;
            }
            let m = Manifest::parse(text);
            let get = |k: &str| m.get(k).unwrap_or("").to_owned();
            let v = json!({ "name": get("name"), "author": get("author"), "version": get("version"), "builtin": true });
            add(Kind::Skin, id.to_owned(), id, v, &mut items)?;
        }
        items.sort_by(|a, b| (a.0 as u8, &a.1).cmp(&(b.0 as u8, &b.1)));
        let all = json!({ "schema": SCHEMA, "items": items.into_iter().map(|i| i.2).collect::<Vec<_>>() });
        serde_json::to_string_pretty(&all).map(|t| t + "\n").map_err(|e| e.to_string())
    }

    pub fn entry(extra: &str) -> String {
        let sha = "a".repeat(64);
        format!(
            r#"{{"id": "night", "kind": "skin", "name": "Night", "version": "2", "size": 10, "sha256": "{sha}",
            "file": "mods/skins/night.djsskin"{extra}}}"#
        )
    }

    pub fn one(extra: &str) -> String {
        format!(r#"{{"schema": 1, "items": [{}]}}"#, entry(extra))
    }

    #[test]
    fn a_good_catalogue_reads_with_every_field() {
        let c = parse(one(r#", "author": "Me", "previews": ["img/n.webp", "../x.png"], "licence": "CC0""#).as_bytes())
            .unwrap();
        let i = &c.items[0];
        assert_eq!((i.id.as_str(), i.kind, i.name.as_str(), i.size), ("night", Some(Kind::Skin), "Night", 10));
        assert_eq!((i.author.as_str(), i.licence.as_str()), ("Me", "CC0"));
        assert_eq!(i.previews, ["img/n.webp"], "a preview climbing out of the site is dropped");
    }

    #[test]
    fn fields_it_does_not_know_are_passed_over() {
        let c = parse(one(r#", "colour": "red", "tags": [1, 2]"#).as_bytes()).unwrap();
        assert_eq!(c.items.len(), 1);
    }

    #[test]
    fn a_broken_or_newer_or_oversized_catalogue_is_refused() {
        assert!(parse(b"not json").is_err());
        assert!(parse(br#"{"items": []}"#).is_err(), "no schema");
        assert!(parse(br#"{"schema": 2, "items": []}"#).unwrap_err().contains("update"));
        let big = format!("{{\"schema\": 1, \"pad\": \"{}\", \"items\": []}}", "x".repeat(MOST));
        assert!(parse(big.as_bytes()).unwrap_err().contains("too big"));
    }

    #[test]
    fn a_bad_item_is_left_out_and_the_rest_kept() {
        let good = one("");
        for bad in [
            r#"{"id": "../up", "kind": "skin"}"#,
            r#"{"id": "x", "kind": "lightshow", "file": "mods/x.djslight"}"#,
            r#"{"id": "x", "kind": "skin", "file": "/etc/passwd", "size": 1, "sha256": ""}"#,
            r#"{"id": "x", "kind": "mod", "file": "mods/x.djsskin", "size": 1}"#,
            r#"{"id": "x", "kind": "skin", "file": "mods/x.djsskin", "size": 0}"#,
        ] {
            let text = good.replace("]}", &format!(", {bad}]}}"));
            let c = parse(text.as_bytes()).unwrap();
            assert_eq!(c.items.len(), 1, "{bad}");
        }
        let twice = format!(r#"{{"schema": 1, "items": [{}, {}]}}"#, entry(""), entry(r#", "name": "Other""#));
        let c = parse(twice.as_bytes()).unwrap();
        assert_eq!((c.items.len(), c.items[0].name.as_str()), (1, "Night"), "an id listed twice keeps the first");
    }

    #[test]
    fn a_built_in_skin_needs_no_file() {
        let c = parse(br#"{"schema": 1, "items": [{"id": "oled", "kind": "skin", "builtin": true}]}"#).unwrap();
        assert!(c.items[0].built_in && c.items[0].file.is_empty());
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("1.10", "1.9") && newer("2", "1.9.9") && !newer("1.0.0", "1"));
        assert!(fits(&Item::default()));
        assert!(!fits(&Item { min_app: "999.0".into(), ..Item::default() }));
    }

    /// `cargo xtask catalogue` writes it through this test, so the committed file is the one it checks.
    #[test]
    fn the_committed_catalogue_matches_the_files_on_the_site() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let made = build(&repo).unwrap();
        let at = repo.join("site/mods/catalogue.json");
        if std::env::var_os("DJSUGAR_WRITE_CATALOGUE").is_some() {
            std::fs::write(&at, &made).unwrap();
        }
        let kept = std::fs::read_to_string(&at).expect("site/mods/catalogue.json");
        assert_eq!(kept, made, "run cargo xtask catalogue");
        let c = parse(kept.as_bytes()).unwrap();
        for i in c.items.iter().filter(|i| !i.file.is_empty()) {
            let bytes = std::fs::read(repo.join("site").join(&i.file)).unwrap();
            assert_eq!((bytes.len() as u64, sha256(&bytes)), (i.size, i.sha256.clone()), "{}", i.id);
        }
        assert!(c.items.iter().any(|i| i.id == "ccmixter" && i.kind == Some(Kind::Mod)));
        for (id, _) in crate::skin::BUILT_IN {
            let i = c.items.iter().find(|i| i.id == id && i.built_in).unwrap_or_else(|| panic!("{id} is listed"));
            if repo.join(format!("site/mods/skins/{}", i.file.rsplit('/').next().unwrap_or(""))).is_file() {
                assert!(i.previews.iter().any(|p| p.ends_with("-card.webp")), "{id} has its card picture");
            }
        }
        for p in c.items.iter().flat_map(|i| &i.previews) {
            assert!(repo.join("site").join(p).is_file(), "{p} is on the site");
        }
    }
}
