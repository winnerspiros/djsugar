//! Wavetables outside the synth: kept in a project as text, read from any sound file and written as the files other
//! synths read, one cycle after the other with a word on how long each is.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use djsugar_light::home::wire::{b64, unb64};
use djsugar_studio::instrument::wavetable::{CYCLE, Cut, Sheet};
use serde_json::Value;

use super::cue::find;

/// The rate a table's file says it is at: at this one a cycle is a low F.
const RATE: u32 = 44_100;

/// Where the player's own tables are kept.
pub fn dir() -> Option<PathBuf> {
    super::projects_dir().map(|d| d.join("wavetables"))
}

/// The cycles, each as text.
pub fn to_text(w: &Sheet) -> Value {
    let one = |c: &Vec<i16>| Value::String(b64(&c.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()));
    Value::Array(w.points().iter().map(one).collect())
}

/// The table [`to_text`] wrote; none for anything else.
pub fn from_text(v: &Value) -> Option<Sheet> {
    let one = |v: &Value| {
        let bytes = unb64(v.as_str()?)?;
        Some(bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect())
    };
    Sheet::from_points(v.as_array()?.iter().map(one).collect::<Option<Vec<Vec<i16>>>>()?)
}

/// How long the cycles of a wavetable's file say they are; none for a file that does not say.
pub fn said(path: &Path) -> Option<Cut> {
    let mut f = File::open(path).ok()?;
    let (len, _) = find(&mut f, b"clm ").ok()??;
    let mut text = Vec::new();
    f.take(u64::from(len.min(64))).read_to_end(&mut text).ok()?;
    let text = String::from_utf8_lossy(&text);
    let digits: String = text.strip_prefix("<!>")?.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|n| (16..=65_536).contains(n)).map(Cut::Every)
}

/// The sound file at `path` cut into a table, as `cut` says or, left to it, as the file itself does.
pub fn read(path: &Path, cut: Cut) -> Result<Sheet, String> {
    let s = super::pads::read(path).ok_or("It could not be read")?;
    let cut = if cut == Cut::Auto { said(path).unwrap_or_default() } else { cut };
    Sheet::from_sample(&s, cut).ok_or_else(|| match cut {
        Cut::Every(_) => "It is too short to cut that way".to_owned(),
        _ => "No steady pitch was heard to cut it by".to_owned(),
    })
}

/// The sound file at `path` cut as the synth cuts one it plays from.
pub fn played(path: &Path) -> Result<Sheet, String> {
    let s = super::pads::read(path).ok_or("It could not be read")?;
    Sheet::from_sample(&s, Cut::Auto).ok_or_else(|| "It has no cycles to read".to_owned())
}

/// Writes the table into `dir` under `name`, or the next free one like it.
pub fn write(w: &Sheet, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let mut out = crate::sounds::wav(1, RATE, &w.sample(RATE as f32).left);
    let text = format!("<!>{CYCLE} 00000000 wavetable");
    out.extend(b"clm ");
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(text.as_bytes());
    if text.len() % 2 == 1 {
        out.push(0);
    }
    let whole = out.len() as u32 - 8;
    out[4..8].copy_from_slice(&whole.to_le_bytes());
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = super::render::free(dir, &super::file_name(name), "wav");
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use djsugar_studio::instrument::wavetable::{Shape, Tool};

    use super::*;

    #[test]
    fn a_table_is_written_as_a_file_that_says_how_it_is_cut_and_read_back() {
        let dir = std::env::temp_dir().join(format!("create-tables-{}", std::process::id()));
        let mut w = Sheet::default();
        w.duplicate(0);
        w.shape(1, Shape::Saw);
        w.duplicate(1);
        w.tool(2, Tool::Flip);
        let path = write(&w, &dir, "Mine: one").unwrap();
        assert_eq!(said(&path), Some(Cut::Every(CYCLE)));
        let back = read(&path, Cut::Auto).unwrap();
        assert_eq!(back.len(), 3);
        for i in 0..3 {
            for u in [0.1, 0.3, 0.7] {
                assert!((back.at(i, u) - w.at(i, u)).abs() < 0.01, "cycle {i} at {u}");
            }
        }
        assert_eq!(read(&path, Cut::Every(1024)).unwrap().len(), 6);
        assert!(read(&path, Cut::Every(65_536)).is_err());
        assert!(read(&dir.join("none.wav"), Cut::Auto).is_err());
        assert_ne!(write(&w, &dir, "Mine: one").unwrap(), path, "one there already is left alone");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_table_is_kept_as_text_and_what_is_no_table_is_told_apart() {
        let mut w = Sheet::default();
        w.duplicate(0);
        w.draw(1, (0.2, -1.0), (0.9, 0.7));
        assert_eq!(from_text(&to_text(&w)), Some(w));
        for odd in [serde_json::json!([]), serde_json::json!(["AAA="]), serde_json::json!(["?"]), Value::Null] {
            assert_eq!(from_text(&odd), None, "{odd}");
        }
    }
}
