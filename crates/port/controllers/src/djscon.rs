//! `.djscon`: a controller mapping as files a person can read and edit, as a folder or zipped into one file.
//! `controller.txt` says what the controller is and how it is recognised, `bindings.txt` what each message does
//! and what lights it, `scripts/` holds the scripts unchanged. XML mappings (`.midi.xml` / `.hid.xml`) convert to it
//! and back with nothing the app reads lost. The format is described in `docs/controllers.md`.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::mapping::{Input, Mapping, Options, Output, REQUIRED_SCRIPT, ScriptFile, SettingOption};
use crate::zip;

/// The extension of a controller package.
pub const EXTENSION: &str = "djscon";
/// The folder, under the app's own, that `.djscon` files go in: the entry for the app's table of file kinds.
pub const FOLDER: &str = "controllers";
const FORMAT: &str = "1";
const MANIFEST: &str = "controller.txt";
const BINDINGS: &str = "bindings.txt";
/// Scripts shared by many mappings, kept once in the controllers folder and named `lib/` by a package.
pub const LIBRARY: [&str; 4] = [REQUIRED_SCRIPT, "common-hid-packet-parser.js", "components.js", "lodash.js"];
/// The root element an XML mapping is written with, as the format names it.
const XML_ROOT: &str = include_str!("../../../../res/controllers-xml-root.txt");

/// Why a package or an XML mapping could not be read, written or converted, in words for the DJ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Why(pub String);

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for Why {
    fn from(s: String) -> Self {
        Why(s)
    }
}

impl From<&str> for Why {
    fn from(s: &str) -> Self {
        Why(s.to_owned())
    }
}

/// Whether `path` is a controller package, folder or file.
pub fn is_package(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == EXTENSION)
}

/// How a script is named in a mapping the DJ keeps: inside a package folder by its place under the controllers
/// folder (`flx4.djscon/scripts/flx4.js`), otherwise by its file name.
pub fn script_name(s: &ScriptFile) -> String {
    let p = &s.path;
    let in_package = s.source.is_none()
        && p.parent().is_some_and(|d| d.ends_with("scripts"))
        && p.parent().and_then(Path::parent).is_some_and(is_package);
    match (in_package, p.parent().and_then(Path::parent).and_then(Path::file_name)) {
        (true, Some(pkg)) => format!("{}/scripts/{}", pkg.to_string_lossy(), s.name()),
        _ => s.name(),
    }
}

// ---- tokens: words, "quoted words", and a trailing `# description`

fn needs_quotes(t: &str) -> bool {
    t.is_empty()
        || t == "-"
        || t == "->"
        || t.chars().any(|c| c.is_whitespace() || c.is_control() || "\"#=".contains(c))
}

fn word(t: &str) -> String {
    if !needs_quotes(t) {
        return t.to_owned();
    }
    let mut out = String::from("\"");
    for c in t.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A line's words, each with whether it was quoted, and the text after a bare `#`, if any.
type Words = (Vec<(String, bool)>, Option<String>);

fn words(line: &str) -> Result<Words, String> {
    let mut out = Vec::new();
    let mut chars = line.char_indices().peekable();
    while let Some(&(i, c)) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == '"' {
            chars.next();
            let mut w = String::new();
            loop {
                match chars.next() {
                    None => return Err("a quote is not closed".into()),
                    Some((_, '"')) => break,
                    Some((_, '\\')) => match chars.next() {
                        Some((_, 'n')) => w.push('\n'),
                        Some((_, 'r')) => w.push('\r'),
                        Some((_, 't')) => w.push('\t'),
                        Some((_, c)) => w.push(c),
                        None => return Err("a quote is not closed".into()),
                    },
                    Some((_, c)) => w.push(c),
                }
            }
            out.push((w, true));
            continue;
        }
        let start = i;
        let mut end = line.len();
        while let Some(&(j, c)) = chars.peek() {
            if c.is_whitespace() {
                end = j;
                break;
            }
            chars.next();
        }
        let w = &line[start..end];
        if w == "#" {
            let rest = line[end..].strip_prefix(' ').unwrap_or(&line[end..]);
            return Ok((out, Some(rest.to_owned())));
        }
        out.push((w.to_owned(), false));
    }
    Ok((out, None))
}

fn pairs(attrs: &[(String, String)]) -> String {
    attrs.iter().map(|(k, v)| format!("{}={}", word(k), word(v))).collect::<Vec<_>>().join(" ")
}

fn read_pairs(text: &str) -> Result<Vec<(String, String)>, String> {
    // `k=v` words: a quoted value follows its `k=` as the next word.
    let (ws, _) = words(text)?;
    let mut out = Vec::new();
    let mut it = ws.into_iter();
    while let Some((w, quoted)) = it.next() {
        if quoted {
            return Err(format!("{w}: expected name=value"));
        }
        let (k, v) = w.split_once('=').ok_or_else(|| format!("{w}: expected name=value"))?;
        let v = if v.is_empty() { it.next().filter(|(_, q)| *q).map(|(v, _)| v).unwrap_or_default() } else { v.into() };
        out.push((k.to_owned(), v));
    }
    Ok(out)
}

// ---- groups

fn group_word(g: &str) -> String {
    let alias =
        [("[Channel", "deck"), ("[Sampler", "sampler"), ("[PreviewDeck", "preview")].iter().find_map(|(p, a)| {
            let n = g.strip_prefix(p)?.strip_suffix(']')?;
            (!n.starts_with('0') && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).then(|| format!("{a}{n}"))
        });
    match g {
        "" => "-".into(),
        "[Master]" => "master".into(),
        "[Library]" => "library".into(),
        _ => alias.unwrap_or_else(|| if is_alias(g) { word_forced(g) } else { word(g) }),
    }
}

fn word_forced(t: &str) -> String {
    format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""))
}

fn is_alias(w: &str) -> bool {
    matches!(w, "master" | "library")
        || ["deck", "sampler", "preview"].iter().any(|a| {
            w.strip_prefix(a)
                .is_some_and(|n| !n.is_empty() && !n.starts_with('0') && n.chars().all(|c| c.is_ascii_digit()))
        })
}

fn read_group((w, quoted): &(String, bool)) -> String {
    if *quoted {
        return w.clone();
    }
    match w.as_str() {
        "-" => String::new(),
        "master" => "[Master]".into(),
        "library" => "[Library]".into(),
        _ => {
            for (a, p) in [("deck", "[Channel"), ("sampler", "[Sampler"), ("preview", "[PreviewDeck")] {
                if is_alias(w)
                    && let Some(n) = w.strip_prefix(a)
                {
                    return format!("{p}{n}]");
                }
            }
            w.clone()
        }
    }
}

fn read_key((w, quoted): &(String, bool)) -> String {
    if !quoted && w == "-" { String::new() } else { w.clone() }
}

fn key_word(k: &str) -> String {
    if k.is_empty() { "-".into() } else { word(k) }
}

// ---- messages

fn kind(status: u8) -> &'static str {
    match status & 0xF0 {
        0x80 => "note-off",
        0x90 => "note",
        0xA0 => "aftertouch",
        0xB0 => "cc",
        0xC0 => "program",
        0xD0 => "pressure",
        0xE0 => "pitch",
        0xF0 => "system",
        _ => "raw",
    }
}

fn byte(w: &str) -> Result<u8, String> {
    let v = match w.strip_prefix("0x").or_else(|| w.strip_prefix("0X")) {
        Some(h) => u8::from_str_radix(h, 16),
        None => w.parse(),
    };
    v.map_err(|_| format!("{w} is not a byte (0x00 to 0xFF)"))
}

fn message(ws: &[(String, bool)]) -> Result<(u8, u8), String> {
    let [k, s, n] = ws else { return Err("expected a kind, a status and a number: note 0x90 0x0B".into()) };
    let (status, number) = (byte(&s.0)?, byte(&n.0)?);
    if k.0 != kind(status) {
        return Err(format!("{} is a {} message, not {}", s.0, kind(status), k.0));
    }
    Ok((status, number))
}

/// `bindings.txt`: what each message from the controller does, then what lights each light.
pub fn bindings(m: &Mapping) -> String {
    let mut out = String::from(
        "# What each message from the controller does: <deck or group> <control> = <kind> <status> <number> \
         [options] [# note]\n# What lights each light: out <deck or group> <control> -> <kind> <status> <number> \
         [on= off= min= max=] [# note]\n",
    );
    let mut keys: Vec<&(u8, u8)> = m.inputs.keys().collect();
    keys.sort();
    for k in keys {
        for i in &m.inputs[k] {
            let mut line =
                format!("{} {} = {} 0x{:02X} 0x{:02X}", group_word(&i.group), key_word(&i.key), kind(k.0), k.0, k.1);
            for o in i.options.names() {
                line.push(' ');
                line.push_str(&o.to_ascii_lowercase());
            }
            if !i.description.is_empty() {
                line.push_str(" # ");
                line.push_str(&i.description);
            }
            out.push_str(&line);
            out.push('\n');
        }
    }
    for o in &m.outputs {
        let mut line = format!(
            "out {} {} -> {} 0x{:02X} 0x{:02X}",
            group_word(&o.group),
            key_word(&o.key),
            kind(o.status),
            o.status,
            o.control
        );
        if o.on != 0x7F {
            line.push_str(&format!(" on=0x{:02X}", o.on));
        }
        if o.off != 0 {
            line.push_str(&format!(" off=0x{:02X}", o.off));
        }
        if o.min.to_bits() != 0f64.to_bits() {
            line.push_str(&format!(" min={}", o.min));
        }
        if o.max.to_bits() != 1f64.to_bits() {
            line.push_str(&format!(" max={}", o.max));
        }
        if !o.description.is_empty() {
            line.push_str(" # ");
            line.push_str(&o.description);
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// Reads `bindings.txt` into `m`'s inputs and outputs.
fn read_bindings(text: &str, m: &mut Mapping) -> Result<(), Why> {
    for (n, line) in text.lines().enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let at = |e: String| Why(format!("{BINDINGS} line {}: {e}", n + 1));
        let (ws, note) = words(line).map_err(at)?;
        let description = note.unwrap_or_default();
        if ws.first().is_some_and(|w| w == &("out".to_string(), false)) {
            if ws.len() < 7 || ws[3] != ("->".to_string(), false) {
                return Err(at("expected out <group> <control> -> <kind> <status> <number>".into()));
            }
            let (status, control) = message(&ws[4..7]).map_err(at)?;
            let mut o = Output {
                group: read_group(&ws[1]),
                key: read_key(&ws[2]),
                status,
                control,
                on: 0x7F,
                off: 0,
                min: 0.0,
                max: 1.0,
                description,
                ..Default::default()
            };
            for (w, _) in &ws[7..] {
                let (k, v) = w.split_once('=').ok_or_else(|| at(format!("{w}: expected on=, off=, min= or max=")))?;
                let num = |v: &str| v.parse::<f64>().map_err(|_| at(format!("{v} is not a number")));
                match k {
                    "on" => o.on = byte(v).map_err(at)?,
                    "off" => o.off = byte(v).map_err(at)?,
                    "min" => o.min = num(v)?,
                    "max" => o.max = num(v)?,
                    _ => return Err(at(format!("{k}= is not something a light takes"))),
                }
            }
            m.outputs.push(o);
            continue;
        }
        if ws.len() < 6 || ws[2] != ("=".to_string(), false) {
            return Err(at("expected <group> <control> = <kind> <status> <number>".into()));
        }
        let (status, number) = message(&ws[3..6]).map_err(at)?;
        let mut bits = 0;
        for (w, _) in &ws[6..] {
            match Options::from_name(w) {
                0 => return Err(at(format!("{w} is not an option"))),
                b => bits |= b,
            }
        }
        m.inputs.entry((status, number)).or_default().push(Input {
            group: read_group(&ws[0]),
            key: read_key(&ws[1]),
            options: Options::new(bits),
            description,
            ..Default::default()
        });
    }
    Ok(())
}

// ---- controller.txt

fn line(out: &mut String, key: &str, value: &str) {
    let mut parts = value.split('\n');
    out.push_str(&format!("{key} = {}\n", parts.next().unwrap_or("")));
    for more in parts {
        out.push_str(&format!("  | {more}\n"));
    }
}

/// The keys a `[setting]` section uses itself, which an option's attributes may not be called.
const SETTING_KEYS: [&str; 3] = ["in", "description", "choice"];

/// `controller.txt`, naming the scripts as `scripts`.
fn manifest(m: &Mapping, scripts: &[(String, String)]) -> Result<String, Why> {
    let mut out = String::from(
        "# A DJ Sugar controller mapping. A MIDI or Bluetooth port is matched by the words of its name against `name`,\n\
         # or by a `port` pattern (* for anything; `port windows`, `port macos`, `port linux`, `port android` for one\n\
         # system); a USB HID device by a `usb` line's ids. A value going on over lines continues with `  | `.\n",
    );
    line(&mut out, "format", FORMAT);
    line(&mut out, "name", &m.name);
    line(&mut out, "author", &m.author);
    line(&mut out, "device", &m.device);
    for d in &m.devices {
        line(&mut out, "usb", &pairs(d));
    }
    for (os, pattern) in &m.ports {
        line(&mut out, &if os.is_empty() { "port".to_string() } else { format!("port {os}") }, pattern);
    }
    for (file, prefix) in scripts {
        let p = if prefix.is_empty() { String::new() } else { format!(" prefix={}", word(prefix)) };
        line(&mut out, "script", &format!("{}{p}", word(file)));
    }
    for (tag, text) in &m.info {
        line(&mut out, &format!("info {tag}"), text);
    }
    for o in &m.options {
        out.push_str("\n[setting]\n");
        for g in &o.groups {
            line(&mut out, "in", g);
        }
        for (k, v) in &o.attrs {
            if k.contains(' ') {
                return Err(Why(format!("setting attribute {k} cannot be written")));
            }
            let plain = !SETTING_KEYS.contains(&k.as_str()) && !k.starts_with("option");
            line(&mut out, &if plain { k.clone() } else { format!("option {k}") }, v);
        }
        if !o.description.is_empty() {
            line(&mut out, "description", &o.description);
        }
        for (text, attrs) in &o.values {
            line(&mut out, "choice", text);
            for (k, v) in attrs {
                line(&mut out, &format!("choice {k}"), v);
            }
        }
    }
    Ok(out)
}

/// `controller.txt` as `(section, key, value)` lines, values over several lines joined; section 0 is the top.
fn manifest_lines(text: &str) -> Result<Vec<(usize, String, String)>, Why> {
    let mut out: Vec<(usize, String, String)> = Vec::new();
    let mut section = 0;
    for (n, raw) in text.lines().enumerate() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(more) = raw.strip_prefix("  |") {
            let last = out.last_mut().ok_or_else(|| Why(format!("{MANIFEST} line {}: nothing to continue", n + 1)))?;
            last.2.push('\n');
            last.2.push_str(more.strip_prefix(' ').unwrap_or(more));
            continue;
        }
        if raw.trim().is_empty() || raw.starts_with('#') {
            continue;
        }
        if raw.trim() == "[setting]" {
            section += 1;
            continue;
        }
        let (k, v) = match raw.split_once(" =") {
            Some((k, v)) => (k, v.strip_prefix(' ').unwrap_or(v)),
            None => return Err(Why(format!("{MANIFEST} line {}: expected key = value", n + 1))),
        };
        out.push((section, k.trim().to_owned(), v.to_owned()));
    }
    Ok(out)
}

/// The name of the package `controller.txt` gives.
fn manifest_name(text: &str) -> Option<String> {
    manifest_lines(text).ok()?.into_iter().find(|(s, k, _)| *s == 0 && k == "name").map(|(_, _, v)| v)
}

/// Reads a package: its manifest, its bindings, and its scripts, found by `script`.
fn read(manifest: &str, bindings: &str, script: impl Fn(&str) -> Result<ScriptFile, Why>) -> Result<Mapping, Why> {
    let mut m = Mapping::default();
    let mut devices = Vec::new();
    let mut options: Vec<SettingOption> = Vec::new();
    for (section, k, v) in manifest_lines(manifest)? {
        if section > 0 {
            if options.len() < section {
                options.push(SettingOption::default());
            }
            let o = options.last_mut().expect("pushed above");
            match k.as_str() {
                "in" => o.groups.push(v),
                "description" => o.description = v,
                "choice" => o.values.push((v, Vec::new())),
                _ => match k.strip_prefix("choice ") {
                    None if k.starts_with("option ") => o.attrs.push((k["option ".len()..].to_owned(), v)),
                    Some(attr) => {
                        let last = o.values.last_mut().ok_or_else(|| Why(format!("{k} before any choice")))?;
                        last.1.push((attr.to_owned(), v));
                    }
                    None => o.attrs.push((k, v)),
                },
            }
            continue;
        }
        match k.as_str() {
            "format" if v != FORMAT => return Err(Why(format!("format {v}: this DJ Sugar reads format {FORMAT}"))),
            "format" => {}
            "name" => m.name = v,
            "author" => m.author = v,
            "device" => m.device = v,
            "usb" => devices.push(read_pairs(&v)?),
            "port" => m.ports.push((String::new(), v)),
            "script" => {
                let (ws, _) = words(&v)?;
                let file = ws.first().ok_or("a script line names no file")?.0.clone();
                let prefix = match ws.get(1) {
                    Some((p, false)) if p == "prefix=" => ws.get(2).map(|w| w.0.clone()).unwrap_or_default(),
                    Some((p, false)) => {
                        p.strip_prefix("prefix=").ok_or_else(|| format!("{p}: expected prefix="))?.into()
                    }
                    _ => String::new(),
                };
                let mut s = script(&file)?;
                s.prefix = prefix;
                m.scripts.push(s);
            }
            _ => match (k.strip_prefix("info "), k.strip_prefix("port ")) {
                (Some(tag), _) => m.info.push((tag.to_owned(), v)),
                (_, Some(os)) => m.ports.push((os.to_owned(), v)),
                _ => return Err(Why(format!("{MANIFEST}: {k} is not a key it takes"))),
            },
        }
    }
    m.set_devices(devices);
    m.set_options(options);
    read_bindings(bindings, &mut m)?;
    Ok(m)
}

/// Where a package's `lib/` scripts are: beside it when it sits in a controllers folder, else the app's own.
fn library_for(path: &Path) -> PathBuf {
    path.parent()
        .filter(|d| d.join(REQUIRED_SCRIPT).is_file())
        .map(Path::to_path_buf)
        .or_else(crate::default_mappings_dir)
        .unwrap_or_default()
}

fn from_library(file: &str, library: &Path) -> Result<ScriptFile, Why> {
    let name = file.strip_prefix("lib/").filter(|n| zip::safe_name(n) && !n.contains('/'));
    let path = library.join(name.ok_or_else(|| Why(format!("{file}: a script is in scripts/ or lib/")))?);
    if path.is_file() {
        Ok(ScriptFile::file(path, String::new()))
    } else {
        Err(Why(format!("{file} is not in this DJ Sugar")))
    }
}

/// Reads the package at `path`: a folder, or a zipped `.djscon` file.
pub fn load(path: &Path) -> Result<Mapping, Why> {
    let library = library_for(path);
    let mut m = if path.is_dir() {
        let text = |f: &str| std::fs::read_to_string(path.join(f)).map_err(|e| Why(format!("{f}: {e}")));
        read(&text(MANIFEST)?, &text(BINDINGS)?, |file| match file.strip_prefix("scripts/") {
            Some(n) if zip::safe_name(n) && path.join(file).is_file() => {
                Ok(ScriptFile::file(path.join(file), String::new()))
            }
            Some(_) => Err(Why(format!("{file} is not in the package"))),
            None => from_library(file, &library),
        })?
    } else {
        let bytes = std::fs::read(path).map_err(|e| Why(e.to_string()))?;
        load_djscon_in(&bytes, &library)?
    };
    m.path = path.to_path_buf();
    Ok(m)
}

/// The name of the package at `path`, reading no more than its manifest.
pub fn read_name(path: &Path) -> Option<String> {
    if path.is_dir() {
        return manifest_name(&std::fs::read_to_string(path.join(MANIFEST)).ok()?);
    }
    let files = zip::read(&std::fs::read(path).ok()?).ok()?;
    manifest_name(&String::from_utf8_lossy(&files.into_iter().find(|(n, _)| n == MANIFEST)?.1))
}

/// Reads a zipped `.djscon` from its bytes, its `lib/` scripts from the app's own controllers folder.
pub fn load_djscon(bytes: &[u8]) -> Result<Mapping, Why> {
    load_djscon_in(bytes, &crate::default_mappings_dir().unwrap_or_default())
}

/// Reads a zipped `.djscon` from its bytes, its `lib/` scripts from `library`.
pub fn load_djscon_in(bytes: &[u8], library: &Path) -> Result<Mapping, Why> {
    let files: HashMap<String, Vec<u8>> = zip::read(bytes)?.into_iter().collect();
    let text = |f: &str| {
        files.get(f).map(|b| String::from_utf8_lossy(b).into_owned()).ok_or_else(|| Why(format!("it has no {f}")))
    };
    read(&text(MANIFEST)?, &text(BINDINGS)?, |file| match files.get(file) {
        Some(b) if file.starts_with("scripts/") => Ok(ScriptFile {
            path: PathBuf::from(file),
            prefix: String::new(),
            source: Some(Arc::from(String::from_utf8_lossy(b).as_ref())),
        }),
        _ if file.starts_with("scripts/") => Err(Why(format!("{file} is not in the package"))),
        _ => from_library(file, library),
    })
}

/// `m` as one `.djscon` file, every script it runs inside it.
pub fn export_djscon(m: &Mapping) -> Result<Vec<u8>, Why> {
    let mut files = Vec::new();
    let mut named = Vec::new();
    for s in &m.scripts {
        let (name, text) = (format!("scripts/{}", s.name()), s.text()?.into_bytes());
        match files.iter().find(|(n, _): &&(String, Vec<u8>)| *n == name) {
            Some((_, t)) if *t != text => return Err(Why(format!("two scripts are called {}", s.name()))),
            Some(_) => {}
            None => files.push((name.clone(), text)),
        }
        named.push((name, s.prefix.clone()));
    }
    let mut out = vec![
        (MANIFEST.to_string(), manifest(m, &named)?.into_bytes()),
        (BINDINGS.to_string(), bindings(m).into_bytes()),
    ];
    out.extend(files);
    Ok(zip::write(&out)?)
}

/// Writes `m` as a package folder at `to`: the shared scripts in `library` named as `lib/`, the rest copied in.
pub fn write_folder(m: &Mapping, to: &Path, library: &Path) -> Result<(), Why> {
    let io = |e: std::io::Error| Why(e.to_string());
    let mut named = Vec::new();
    let mut copies = Vec::new();
    for s in &m.scripts {
        let (name, text) = (s.name(), s.text()?);
        let shared =
            LIBRARY.contains(&name.as_str()) && std::fs::read_to_string(library.join(&name)).is_ok_and(|t| t == text);
        if shared {
            named.push((format!("lib/{name}"), s.prefix.clone()));
        } else {
            match copies.iter().find(|(n, _)| *n == name) {
                Some((_, t)) if *t != text => return Err(Why(format!("two scripts are called {name}"))),
                Some(_) => {}
                None => copies.push((name.clone(), text)),
            }
            named.push((format!("scripts/{name}"), s.prefix.clone()));
        }
    }
    std::fs::create_dir_all(to).map_err(io)?;
    std::fs::write(to.join(MANIFEST), manifest(m, &named)?).map_err(io)?;
    std::fs::write(to.join(BINDINGS), bindings(m)).map_err(io)?;
    if !copies.is_empty() {
        std::fs::create_dir_all(to.join("scripts")).map_err(io)?;
    }
    for (name, text) in copies {
        std::fs::write(to.join("scripts").join(name), text).map_err(io)?;
    }
    Ok(())
}

// ---- XML mappings (.midi.xml / .hid.xml)

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn xml_attrs(attrs: &[(String, String)]) -> String {
    attrs.iter().map(|(k, v)| format!(" {k}=\"{}\"", esc(v))).collect()
}

/// `m` as an XML mapping. Its first script is left out when it is the one every mapping runs, which a reader
/// of the format loads by itself.
pub fn to_xml(m: &Mapping) -> String {
    let root = XML_ROOT.trim();
    let tag = root.split_whitespace().next().unwrap_or(root);
    let mut x = format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<{root}>\n  <info>\n");
    x += &format!("    <name>{}</name>\n    <author>{}</author>\n", esc(&m.name), esc(&m.author));
    for (t, text) in &m.info {
        x += &format!("    <{t}>{}</{t}>\n", esc(text));
    }
    if !m.devices.is_empty() {
        x += "    <devices>\n";
        for d in &m.devices {
            x += &format!("      <product{}/>\n", xml_attrs(d));
        }
        x += "    </devices>\n";
    }
    x += "  </info>\n";
    if !m.options.is_empty() {
        x += "  <settings>\n";
        let mut open: Vec<&String> = Vec::new();
        for o in &m.options {
            let same = open.iter().zip(&o.groups).take_while(|(a, b)| **a == *b).count();
            while open.len() > same {
                open.pop();
                x += &format!("{}</group>\n", "  ".repeat(open.len() + 2));
            }
            for g in &o.groups[same..] {
                x += &format!("{}<group label=\"{}\">\n", "  ".repeat(open.len() + 2), esc(g));
                open.push(g);
            }
            let pad = "  ".repeat(open.len() + 2);
            x += &format!("{pad}<option{}>\n", xml_attrs(&o.attrs));
            if !o.description.is_empty() {
                x += &format!("{pad}  <description>{}</description>\n", esc(&o.description));
            }
            for (text, attrs) in &o.values {
                x += &format!("{pad}  <value{}>{}</value>\n", xml_attrs(attrs), esc(text));
            }
            x += &format!("{pad}</option>\n");
        }
        while open.pop().is_some() {
            x += &format!("{}</group>\n", "  ".repeat(open.len() + 2));
        }
        x += "  </settings>\n";
    }
    x += &format!("  <controller id=\"{}\">\n    <scriptfiles>\n", esc(&m.device));
    let skip = usize::from(m.scripts.first().is_some_and(|s| s.name() == REQUIRED_SCRIPT && s.prefix.is_empty()));
    for s in &m.scripts[skip..] {
        let prefix =
            if s.prefix.is_empty() { String::new() } else { format!(" functionprefix=\"{}\"", esc(&s.prefix)) };
        x += &format!("      <file filename=\"{}\"{prefix}/>\n", esc(&s.name()));
    }
    x += "    </scriptfiles>\n    <controls>\n";
    let mut keys: Vec<&(u8, u8)> = m.inputs.keys().collect();
    keys.sort();
    for k in keys {
        for i in &m.inputs[k] {
            let opts: String = if i.options.is_empty() {
                "<normal/>".into()
            } else {
                i.options.names().iter().map(|n| format!("<{n}/>")).collect()
            };
            let d = if i.description.is_empty() {
                String::new()
            } else {
                format!("<description>{}</description>", esc(&i.description))
            };
            x += &format!(
                "      <control><group>{}</group><key>{}</key>{d}<status>0x{:02X}</status><midino>0x{:02X}</midino><options>{opts}</options></control>\n",
                esc(&i.group),
                esc(&i.key),
                k.0,
                k.1
            );
        }
    }
    x += "    </controls>\n    <outputs>\n";
    for o in &m.outputs {
        let d = if o.description.is_empty() {
            String::new()
        } else {
            format!("<description>{}</description>", esc(&o.description))
        };
        x += &format!(
            "      <output><group>{}</group><key>{}</key>{d}<status>0x{:02X}</status><midino>0x{:02X}</midino><on>0x{:02X}</on><off>0x{:02X}</off><minimum>{}</minimum><maximum>{}</maximum></output>\n",
            esc(&o.group),
            esc(&o.key),
            o.status,
            o.control,
            o.on,
            o.off,
            o.min,
            o.max
        );
    }
    x += &format!("    </outputs>\n  </controller>\n</{tag}>\n");
    x
}

/// `m` as a zip of an XML mapping called `stem` with its scripts beside it, to take to other software.
pub fn export_xml(m: &Mapping, stem: &str) -> Result<Vec<u8>, Why> {
    let ext = if m.is_hid() { "hid.xml" } else { "midi.xml" };
    let mut files = vec![(format!("{stem}.{ext}"), to_xml(m).into_bytes())];
    let skip = usize::from(m.scripts.first().is_some_and(|s| s.name() == REQUIRED_SCRIPT && s.prefix.is_empty()));
    for s in &m.scripts[skip..] {
        if !files.iter().any(|(n, _)| *n == s.name()) {
            files.push((s.name(), s.text()?.into_bytes()));
        }
    }
    Ok(zip::write(&files)?)
}

/// Whether `name` is an XML mapping's file name.
pub fn is_xml_mapping(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".midi.xml") || n.ends_with(".hid.xml")
}

/// Every XML mapping among `files` (names inside a zip or folder, and their bytes), each read with its scripts from
/// among the same files, or from `library`; with why for each that can't be.
pub fn from_xml_files(files: &[(String, Vec<u8>)], library: &Path) -> Vec<(String, Result<Mapping, Why>)> {
    let by_name: HashMap<&str, &Vec<u8>> = files.iter().map(|(n, b)| (n.rsplit('/').next().unwrap_or(n), b)).collect();
    files
        .iter()
        .filter(|(n, _)| is_xml_mapping(n))
        .map(|(name, bytes)| {
            let read = || -> Result<Mapping, Why> {
                let mut m = Mapping::parse(&String::from_utf8_lossy(bytes), library)?;
                for s in m.scripts.iter_mut().skip(1) {
                    let file = s.name();
                    match by_name.get(file.as_str()) {
                        Some(b) => {
                            s.source = Some(Arc::from(String::from_utf8_lossy(b).as_ref()));
                            s.path = PathBuf::from(&file);
                        }
                        None if s.path.is_file() => {}
                        None => return Err(Why(format!("it needs {file}, which is not among the files"))),
                    }
                }
                Ok(m)
            };
            (name.clone(), read())
        })
        .collect()
}

/// Where `a` and `b` first differ in anything a controller runs or the app shows, if they do.
pub fn difference(a: &Mapping, b: &Mapping) -> Result<(), Why> {
    let same = |what: &str, x: String, y: String| if x == y { Ok(()) } else { Err(Why(format!("{what}: {x} / {y}"))) };
    same("name", a.name.clone(), b.name.clone())?;
    same("author", a.author.clone(), b.author.clone())?;
    same("device", a.device.clone(), b.device.clone())?;
    same("info", format!("{:?}", a.info), format!("{:?}", b.info))?;
    same("devices", format!("{:?}", a.devices), format!("{:?}", b.devices))?;
    same("products", format!("{:?}", a.products), format!("{:?}", b.products))?;
    same("ports", format!("{:?}", a.ports), format!("{:?}", b.ports))?;
    same("settings", format!("{:?}", a.options), format!("{:?}", b.options))?;
    same("setting values", format!("{:?}", a.settings), format!("{:?}", b.settings))?;
    same("setting labels", format!("{:?}", a.setting_defs), format!("{:?}", b.setting_defs))?;
    same("variables", format!("{:?}", a.variables), format!("{:?}", b.variables))?;
    let sorted = |m: &Mapping| {
        let mut v: Vec<_> = m.inputs.iter().map(|(k, i)| format!("{k:?} {i:?}")).collect();
        v.sort();
        v
    };
    let (ia, ib) = (sorted(a), sorted(b));
    same("bindings", ia.len().to_string(), ib.len().to_string())?;
    for (x, y) in ia.into_iter().zip(ib) {
        same("binding", x, y)?;
    }
    same("lights", a.outputs.len().to_string(), b.outputs.len().to_string())?;
    for (x, y) in a.outputs.iter().zip(&b.outputs) {
        same("light", format!("{x:?}"), format!("{y:?}"))?;
    }
    same("scripts", a.scripts.len().to_string(), b.scripts.len().to_string())?;
    for (x, y) in a.scripts.iter().zip(&b.scripts) {
        same("script", format!("{} {}", x.name(), x.prefix), format!("{} {}", y.name(), y.prefix))?;
        if x.text()? != y.text()? {
            return Err(Why(format!("script {}: the text differs", x.name())));
        }
    }
    Ok(())
}

/// A file name for a package from `name`: lower case, words joined by hyphens.
pub fn file_stem(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    let base = [".midi.xml", ".hid.xml", ".xml", ".djscon", ".zip"]
        .iter()
        .find_map(|e| {
            base.len().checked_sub(e.len()).filter(|&i| base[i..].eq_ignore_ascii_case(e)).map(|i| &base[..i])
        })
        .unwrap_or(base);
    let stem: Vec<String> =
        base.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    if stem.is_empty() { "controller".into() } else { stem.join("-") }
}

/// What taking in one file gave: the package written, or why not, by the name it came under.
pub type Taken = Vec<(String, Result<PathBuf, Why>)>;

/// Takes in `path`, a `.djscon` (file or folder), an XML mapping with its scripts beside it, a folder of them or a
/// zip of them, as `.djscon` files in `into`; each checked to read back the same, with why for any that couldn't.
pub fn take_in(path: &Path, into: &Path, library: &Path) -> Taken {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let fail = |w: Why| vec![(name.clone(), Err(w))];
    if is_package(path) {
        let m = match load(path) {
            Ok(m) => m,
            Err(w) => return fail(w),
        };
        return vec![(name.clone(), keep(&m, &file_stem(&name), into))];
    }
    let files: Vec<(String, Vec<u8>)> = if path.is_dir() {
        let Ok(entries) = std::fs::read_dir(path) else { return fail("the folder cannot be read".into()) };
        entries
            .flatten()
            .filter(|e| e.path().is_file())
            .filter(|e| e.metadata().is_ok_and(|m| m.len() < 32 << 20))
            .filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).ok()?)))
            .collect()
    } else {
        let Ok(bytes) = std::fs::read(path) else { return fail("the file cannot be read".into()) };
        if zip::is_zip(&bytes) {
            match zip::read(&bytes) {
                Ok(f) if f.iter().any(|(n, _)| n == MANIFEST) => {
                    return vec![(
                        name.clone(),
                        load_djscon_in(&bytes, library).and_then(|m| keep(&m, &file_stem(&name), into)),
                    )];
                }
                Ok(f) => f,
                Err(e) => return fail(Why(e)),
            }
        } else {
            let mut f = vec![(name.clone(), bytes)];
            let beside = path.parent().map(Path::to_path_buf).unwrap_or_default();
            if let Ok(m) = Mapping::parse(&String::from_utf8_lossy(&f[0].1), &beside) {
                f.extend(m.scripts.iter().skip(1).filter_map(|s| Some((s.name(), std::fs::read(&s.path).ok()?))));
            }
            f
        }
    };
    let found = from_xml_files(&files, library);
    if found.is_empty() {
        return fail("there is no XML mapping (.midi.xml / .hid.xml) in it".into());
    }
    found.into_iter().map(|(n, m)| (n.clone(), m.and_then(|m| keep(&m, &file_stem(&n), into)))).collect()
}

/// Takes in every XML mapping lying loose in `dir` (put there by hand) as a package beside it, moving the XML into
/// `dir/taken-in` once it is.
pub fn take_in_loose(dir: &Path) -> Taken {
    let loose: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_xml_mapping(&p.file_name().unwrap_or_default().to_string_lossy()))
        .collect();
    let library = library_for(&dir.join("x"));
    let mut out = Taken::new();
    for p in loose {
        let taken = take_in(&p, dir, &library);
        if taken.iter().all(|(_, r)| r.is_ok()) {
            let done = dir.join("taken-in");
            let moved = std::fs::create_dir_all(&done)
                .and_then(|()| std::fs::rename(&p, done.join(p.file_name().unwrap_or_default())));
            if let Err(e) = moved {
                out.push((p.display().to_string(), Err(Why(format!("taken in, but not moved aside: {e}")))));
            }
        }
        out.extend(taken);
    }
    out
}

/// Writes `m` as `stem.djscon` in `into`, numbered when the name is taken, once it reads back the same.
fn keep(m: &Mapping, stem: &str, into: &Path) -> Result<PathBuf, Why> {
    let bytes = export_djscon(m)?;
    let back = load_djscon_in(&bytes, &library_for(&into.join("x")))?;
    difference(m, &back).map_err(|w| Why(format!("it would not come back the same: {w}")))?;
    std::fs::create_dir_all(into).map_err(|e| Why(e.to_string()))?;
    let path = (1..)
        .map(|n| into.join(if n == 1 { format!("{stem}.{EXTENSION}") } else { format!("{stem}-{n}.{EXTENSION}") }))
        .find(|p| !p.exists())
        .expect("a free name");
    std::fs::write(&path, bytes).map_err(|e| Why(e.to_string()))?;
    Ok(path)
}

/// Whether `port` fits `pattern`, `*` standing for anything, letters in either case.
pub fn fits(pattern: &str, port: &str) -> bool {
    let (p, s) = (pattern.to_lowercase(), port.to_lowercase());
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return p == s;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !s.starts_with(first) || !s[first.len()..].ends_with(last) || s.len() < first.len() + last.len() {
        return false;
    }
    let mut at = first.len();
    let end = s.len() - last.len();
    for mid in &parts[1..parts.len() - 1] {
        match s[at..end].find(mid) {
            Some(i) => at += i + mid.len(),
            None => return false,
        }
    }
    true
}

/// The system a `port <system>` line names for the one running.
pub const SYSTEM: &str = if cfg!(target_os = "android") {
    "android"
} else if cfg!(target_os = "ios") {
    "ios"
} else if cfg!(target_os = "macos") {
    "macos"
} else if cfg!(windows) {
    "windows"
} else {
    "linux"
};

/// The top lines of the manifest of the package at `path`, none for any other file.
fn top_lines(path: &Path) -> Vec<(String, String)> {
    if !is_package(path) {
        return Vec::new();
    }
    let text = if path.is_dir() {
        std::fs::read_to_string(path.join(MANIFEST)).ok()
    } else {
        std::fs::read(path)
            .ok()
            .and_then(|b| zip::read(&b).ok())
            .and_then(|f| f.into_iter().find(|(n, _)| n == MANIFEST))
            .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
    };
    let lines = text.and_then(|t| manifest_lines(&t).ok()).unwrap_or_default();
    lines.into_iter().filter(|(s, _, _)| *s == 0).map(|(_, k, v)| (k, v)).collect()
}

/// The port patterns of the package at `path` for this system.
pub fn port_rules(path: &Path) -> Vec<String> {
    let for_here = |k: &str| k == "port" || k.strip_prefix("port ") == Some(SYSTEM);
    top_lines(path).into_iter().filter(|(k, _)| for_here(k)).map(|(_, v)| v).collect()
}

/// Whether the package at `path` is for a USB HID device rather than a MIDI port.
pub fn is_hid_package(path: &Path) -> bool {
    top_lines(path)
        .iter()
        .filter(|(k, _)| k == "usb")
        .any(|(_, v)| read_pairs(v).is_ok_and(|d| crate::hid::Product::from_attributes(|n| attr_of(&d, n)).is_some()))
}

fn attr_of<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../res/controllers")
    }

    /// Every built-in XML mapping, packed into one `.djscon` file and read again, then written back as an XML
    /// mapping and read from that, comes back the same each time: controls, messages, options, settings and scripts.
    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_built_in_comes_back_the_same_through_a_package_and_xml() {
        let mut n = 0;
        let mut wrong = Vec::new();
        for p in std::fs::read_dir(res()).unwrap().flatten().map(|e| e.path()) {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if !is_xml_mapping(&name) {
                continue;
            }
            let built_in = Mapping::load(&p).unwrap();
            let packed = load_djscon_in(&export_djscon(&built_in).unwrap(), &res()).unwrap();
            let files = zip::read(&export_xml(&packed, &file_stem(&name)).unwrap()).unwrap();
            let (_, from_xml) = from_xml_files(&files, &res()).into_iter().next().unwrap();
            for (how, m) in [("a package", Ok(packed)), ("XML", from_xml)] {
                match m.map(|m| difference(&built_in, &m)) {
                    Ok(Ok(())) => {}
                    Ok(Err(w)) | Err(w) => wrong.push(format!("{name} through {how}: {w}")),
                }
            }
            n += 1;
        }
        assert!(n > 250, "{n} mappings");
        assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("djscon-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_zip_a_folder_and_a_loose_xml_mapping_are_all_taken_in_whole() {
        let flx4 = Mapping::load(&res().join("flx4.midi.xml")).unwrap();
        let (from, into) = (scratch("from"), scratch("into"));
        std::fs::write(from.join("shared.zip"), export_xml(&flx4, "flx4").unwrap()).unwrap();
        for (name, bytes) in zip::read(&export_xml(&flx4, "loose").unwrap()).unwrap() {
            std::fs::write(from.join(name), bytes).unwrap();
        }
        let taken: Taken =
            [from.join("shared.zip"), from.clone()].iter().flat_map(|p| take_in(p, &into, &res())).collect();
        assert_eq!(taken.len(), 2, "{taken:?}");
        for (name, r) in taken {
            let back = Mapping::load(&r.unwrap_or_else(|w| panic!("{name}: {w}"))).unwrap();
            difference(&flx4, &back).unwrap();
        }
        let loose = take_in_loose(&from);
        assert!(loose.iter().all(|(_, r)| r.is_ok()), "{loose:?}");
        assert!(from.join("loose.djscon").is_file() && from.join("taken-in/loose.midi.xml").is_file());
        assert!(!from.join("loose.midi.xml").exists());
    }

    #[test]
    fn what_cannot_convert_is_reported_with_why() {
        let from = scratch("bad");
        let xml = "<a><info><name>X</name></info><controller id=\"x\"><scriptfiles><file filename=\"gone.js\"/></scriptfiles></controller></a>";
        let z =
            zip::write(&[("x.midi.xml".into(), xml.as_bytes().to_vec()), ("y.midi.xml".into(), b"<not xml".to_vec())])
                .unwrap();
        std::fs::write(from.join("bad.zip"), z).unwrap();
        let taken = take_in(&from.join("bad.zip"), &from, &res());
        assert_eq!(taken.len(), 2);
        let why: Vec<String> = taken.into_iter().map(|(n, r)| format!("{n}: {}", r.unwrap_err())).collect();
        assert!(why[0].contains("gone.js"), "{why:?}");
        let none = take_in(&res().join("README.md"), &from, &res());
        assert!(none[0].1.as_ref().unwrap_err().0.contains("no XML mapping"));
    }

    #[test]
    fn a_package_s_port_patterns_and_hid_ids_are_read_from_its_manifest() {
        let d = scratch("pkg").join("mine.djscon");
        std::fs::create_dir_all(&d).unwrap();
        let manifest =
            "format = 1\nname = Mine\nport = MYPAD*\nport plan9 = never\nusb = vendor_id=0x1234 product_id=0x0001\n";
        std::fs::write(d.join(MANIFEST), manifest).unwrap();
        std::fs::write(d.join(BINDINGS), "deck1 play = note 0x90 0x01\n").unwrap();
        assert_eq!(port_rules(&d), ["MYPAD*"]);
        assert!(is_hid_package(&d));
        let m = load(&d).unwrap();
        assert_eq!((m.name.as_str(), m.inputs.len(), m.products.len()), ("Mine", 1, 1));
        assert_eq!(read_name(&d).as_deref(), Some("Mine"));
        let listed = [("Mine".to_string(), d.clone())];
        assert_eq!(crate::manager::match_mapping("MYPAD MIDI 1", &listed), Some(d.as_path()));
        assert_eq!(crate::manager::match_mapping("Other", &listed), None);
    }

    #[test]
    fn bindings_read_back_with_decks_options_and_notes() {
        let mut m = Mapping::default();
        let i = |group: &str, key: &str, bits, d: &str| Input {
            group: group.into(),
            key: key.into(),
            options: Options::new(bits),
            description: d.into(),
            ..Default::default()
        };
        m.inputs.insert((0x90, 0x0B), vec![i("[Channel1]", "play", 0, "Play # pause")]);
        m.inputs.insert((0xB0, 0x13), vec![i("[Channel2]", "volume", Options::SOFT_TAKEOVER, "")]);
        m.inputs.insert((0xB0, 0x14), vec![i("deck1", "a key = b", 0, ""), i("", "-", Options::SCRIPT, "")]);
        m.outputs.push(Output {
            group: "[Sampler3]".into(),
            key: "play_indicator".into(),
            status: 0x97,
            control: 1,
            on: 0x7F,
            min: 0.5,
            max: 1.0,
            ..Default::default()
        });
        let text = bindings(&m);
        assert!(text.contains("deck1 play = note 0x90 0x0B # Play # pause"), "{text}");
        assert!(text.contains("deck2 volume = cc 0xB0 0x13 soft-takeover"), "{text}");
        assert!(text.contains("out sampler3 play_indicator -> note 0x97 0x01 min=0.5"), "{text}");
        let mut back = Mapping::default();
        read_bindings(&text, &mut back).unwrap();
        difference(&m, &back).unwrap();
    }

    #[test]
    fn broken_lines_are_refused_with_where_and_why() {
        let mut m = Mapping::default();
        for bad in
            ["deck1 play = note 0xB0 0x0B", "deck1 play = note 0x90", "deck1 play = note 0x90 0x0B wobble", "\"open"]
        {
            let e = read_bindings(bad, &mut m).unwrap_err();
            assert!(e.0.starts_with("bindings.txt line 1:"), "{bad}: {e}");
        }
        assert!(read("format = 9\n", "", |_| Err(Why("no".into()))).is_err());
        assert!(read("name = x\nscript = ../../etc/passwd\n", "", |f| from_library(f, Path::new("/"))).is_err());
    }

    #[test]
    fn packages_that_are_broken_are_refused_without_a_panic() {
        assert!(load_djscon_in(b"not a zip", &res()).is_err());
        let only_manifest = zip::write(&[(MANIFEST.into(), b"name = x\n".to_vec())]).unwrap();
        assert!(load_djscon_in(&only_manifest, &res()).is_err());
        let climbing = zip::write(&[
            (MANIFEST.into(), b"name = x\nscript = scripts/../x.js\n".to_vec()),
            (BINDINGS.into(), Vec::new()),
        ])
        .unwrap();
        assert!(load_djscon_in(&climbing, &res()).is_err());
    }

    #[test]
    fn port_patterns_fit_whole_names_with_stars() {
        assert!(fits("DDJ-FLX4*", "ddj-flx4 MIDI 1"));
        assert!(fits("*FLX4*", "AlphaTheta DDJ-FLX4 – Port (#0)"));
        assert!(fits("a*b*c", "aXbYc"));
        assert!(!fits("DDJ-FLX4", "DDJ-FLX4 MIDI 1"));
        assert!(!fits("ab*ba", "aba"));
    }

    #[test]
    fn names_become_plain_file_stems() {
        assert_eq!(file_stem("My Deck (v2).midi.xml"), "my-deck-v2");
        assert_eq!(file_stem("x/flx4.DJSCON"), "flx4");
        assert_eq!(file_stem("!!!"), "controller");
    }
}
