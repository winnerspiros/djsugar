//! Phrases kept from the piano roll, to put into any pattern of any project: a file each beside the projects, with
//! every note as it was, its levels, slides and colours too. A phrase can be a MIDI file instead, for other
//! programs to read, and MIDI files put in the folder are phrases as well.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::create::{Note, PPQ, file_name, midi, projects_dir};

/// The most notes read from one file, so a damaged one cannot fill the memory.
const MOST: usize = 100_000;

fn dir() -> Option<PathBuf> {
    projects_dir().map(|d| d.join("Phrases"))
}

/// The phrases kept, by name and file, newest first.
pub fn list() -> Vec<(String, PathBuf)> {
    let files = dir().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
    let mut kept: Vec<(SystemTime, String, PathBuf)> = files
        .filter(|e| e.path().extension().is_some_and(|x| x == "json") || is_midi(&e.path()))
        .map(|e| {
            let at = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            // A MIDI file is listed as one.
            let name =
                if is_midi(&e.path()) { format!("{}.mid", super::stem(&e.path())) } else { super::stem(&e.path()) };
            (at, name, e.path())
        })
        .collect();
    kept.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    kept.into_iter().map(|(_, name, path)| (name, path)).collect()
}

/// Keeps `notes` from their first one's start as a phrase named after `name`, numbered past those there are; the
/// name it got.
pub fn keep(name: &str, notes: &[Note]) -> Result<String, String> {
    let dir = dir().ok_or("There is nowhere to keep phrases")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let from = notes.iter().map(|n| n.at).min().ok_or("There are no notes to keep")?;
    let all: Vec<Value> = notes.iter().map(|n| Note { at: n.at - from, ..*n }.to_json()).collect();
    let name = file_name(name);
    let free = (1..).map(|k| format!("{name} {k}")).find(|n| !dir.join(format!("{n}.json")).exists());
    let name = free.ok_or("There is no name left")?;
    std::fs::write(dir.join(format!("{name}.json")), Value::Array(all).to_string()).map_err(|e| e.to_string())?;
    Ok(name)
}

fn is_midi(path: &Path) -> bool {
    path.extension().is_some_and(|x| x.eq_ignore_ascii_case("mid") || x.eq_ignore_ascii_case("midi"))
}

/// `notes` from their first one's start as a MIDI file of one track at `bpm`, in our ticks. A note's colour is
/// its MIDI channel, as FL Studio writes them; muted notes are left out.
fn midi_of(notes: &[Note], bpm: f32) -> Vec<u8> {
    let from = notes.iter().filter(|n| !n.mute).map(|n| n.at).min().unwrap_or(0);
    // (tick, on, key, velocity, channel): at one tick the offs come first.
    let mut ev: Vec<(u32, bool, u8, u8, u8)> = Vec::with_capacity(notes.len() * 2);
    for n in notes.iter().filter(|n| !n.mute) {
        let (at, ch) = (n.at - from, n.colour & 15);
        ev.push((at, true, n.pitch & 127, n.vel.clamp(1, 127), ch));
        ev.push((at + n.len.max(1), false, n.pitch & 127, 0, ch));
    }
    ev.sort_unstable();
    let us = (60_000_000.0 / bpm.max(20.0)) as u32;
    let mut t = vec![0, 0xff, 0x51, 3, (us >> 16) as u8, (us >> 8) as u8, us as u8];
    let mut last = 0;
    for (at, on, key, vel, ch) in ev {
        // The time since the last event, seven bits to a byte, the high bit set on all but the last.
        let gap = at - last;
        let bytes = (1..4).rev().filter(|k| gap >> (7 * k) > 0).map(|k| (gap >> (7 * k)) as u8 | 0x80);
        t.extend(bytes.chain([(gap & 0x7f) as u8]));
        t.extend([if on { 0x90 } else { 0x80 } | ch, key, vel]);
        last = at;
    }
    t.extend([0, 0xff, 0x2f, 0]);
    let mut out = b"MThd\0\0\0\x06\0\0\0\x01".to_vec();
    out.extend((PPQ as u16).to_be_bytes());
    out.extend(b"MTrk");
    out.extend((t.len() as u32).to_be_bytes());
    out.extend(t);
    out
}

/// Keeps `notes` as a MIDI file among the phrases, named and numbered as [`keep`] does; the file it wrote.
pub fn keep_midi(name: &str, notes: &[Note], bpm: f32) -> Result<PathBuf, String> {
    let dir = dir().ok_or("There is nowhere to keep phrases")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if notes.iter().all(|n| n.mute) {
        return Err("There are no notes to keep".into());
    }
    let name = file_name(name);
    let free = (1..).map(|k| dir.join(format!("{name} {k}.mid"))).find(|p| !p.exists());
    let path = free.ok_or("There is no name left")?;
    std::fs::write(&path, midi_of(notes, bpm)).map_err(|e| e.to_string())?;
    Ok(path)
}

/// The notes of the phrase at `path`: of a MIDI file every track's, from the first one's start.
pub fn read(path: &Path) -> Option<Vec<Note>> {
    if is_midi(path) {
        let file = midi::read(&std::fs::read(path).ok()?)?;
        // A channel is a note colour, as it was written; one past the colours there are is the channel's own.
        let coloured = |p: midi::Part| {
            let colour = if usize::from(p.channel) < crate::create::COLOURS.len() { p.channel } else { 0 };
            p.notes.into_iter().map(move |n| Note { colour, ..n })
        };
        let mut notes: Vec<Note> = file.parts.into_iter().flat_map(coloured).take(MOST).collect();
        let from = notes.iter().map(|n| n.at).min()?;
        notes.iter_mut().for_each(|n| n.at -= from);
        notes.sort_by_key(|n| (n.at, n.pitch));
        return Some(notes);
    }
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let notes: Vec<Note> = v.as_array()?.iter().take(MOST).filter_map(Note::from_json).collect();
    (!notes.is_empty()).then_some(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phrase_comes_back_as_it_was_kept_and_is_numbered() {
        let here = std::env::temp_dir().join(format!("dj-phrases-{}", std::process::id()));
        crate::store::keep_in(Some(here.clone()));
        let one = Note { slide: true, pan: -9, fine: 7, release: 3, colour: 2, ..Note::new(96, 24, 60, 90) };
        assert_eq!(keep("Bass: a/b", &[one, Note { at: 120, ..one }]).as_deref(), Ok("Bass_ a_b 1"));
        assert_eq!(keep("Bass: a/b", &[one]).as_deref(), Ok("Bass_ a_b 2"));
        assert!(keep("None", &[]).is_err());
        let all = list();
        assert_eq!(all.len(), 2);
        let first = all.iter().find(|p| p.0.ends_with('1')).expect("the first");
        assert_eq!(read(&first.1), Some(vec![Note { at: 0, ..one }, Note { at: 24, ..one }]));
        std::fs::write(&first.1, "[1, {}, \"x\"]").unwrap();
        assert_eq!(read(&first.1), None, "a damaged file is no phrase");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(here);
    }

    #[test]
    fn a_phrase_kept_as_a_midi_file_reads_back_and_so_does_one_from_elsewhere() {
        let here = std::env::temp_dir().join(format!("dj-phrases-midi-{}", std::process::id()));
        crate::store::keep_in(Some(here.clone()));
        let far = Note { colour: 3, ..Note::new(96 + 20_000, 300, 72, 127) };
        let notes = [Note::new(96, 24, 60, 90), Note { mute: true, ..Note::new(100, 24, 61, 90) }, far];
        let path = keep_midi("Lead", &notes, 140.0).expect("kept");
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("Lead 1.mid"));
        assert_eq!(keep_midi("Lead", &notes, 140.0).map(|p| super::super::stem(&p)).as_deref(), Ok("Lead 2"));
        assert!(keep_midi("Lead", &notes[1..2], 140.0).is_err(), "only a muted note is nothing to keep");
        let bytes = std::fs::read(&path).unwrap();
        // The far note is on the MIDI channel of its colour, 20000 ticks on: three bytes of time.
        assert!(bytes.windows(6).any(|w| w == [0x81, 0x9c, 0x08, 0x93, 72, 127]), "{bytes:?}");
        let bpm = midi::read(&bytes).and_then(|f| f.tempo.first().map(|t| t.1)).expect("its tempo");
        assert!((bpm - 140.0).abs() < 0.01, "{bpm}");
        let back = read(&path).expect("read back");
        let plain: Vec<_> = back.iter().map(|n| (n.at, n.len, n.pitch, n.vel)).collect();
        assert_eq!(plain, [(0, 24, 60, 90), (20_000, 300, 72, 127)], "from its first note, the muted one left out");
        assert_eq!(back.iter().map(|n| n.colour).collect::<Vec<_>>(), [0, 3], "each note has its colour again");
        // A muted note before the first that sounds leaves no silence at the file's start.
        let late = [Note { mute: true, ..Note::new(0, 24, 60, 90) }, Note::new(960, 24, 62, 90)];
        let first = midi::read(&midi_of(&late, 120.0)).and_then(|f| Some(f.parts.first()?.notes.first()?.at));
        assert_eq!(first, Some(0));
        assert!(list().iter().any(|p| p.0 == "Lead 1.mid") && list().len() == 2);
        std::fs::write(here.join("create/Phrases/Other.MID"), &bytes).unwrap();
        assert!(list().iter().any(|p| p.0 == "Other.mid" && read(&p.1).is_some()), "one put in the folder");
        std::fs::write(&path, b"MThd junk").unwrap();
        assert_eq!(read(&path), None, "a damaged file is no phrase");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(here);
    }
}
