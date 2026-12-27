//! Standard MIDI files: the song written out as one track per channel, and a file read back as a pattern.

use super::{Kind, Note, PPQ, Project, STEP, Sound};

/// The rack's steps sound on this key when written out.
const STEP_KEY: u8 = 60;

fn var(out: &mut Vec<u8>, mut v: u32) {
    let mut b = [0u8; 4];
    let mut n = 0;
    loop {
        b[n] = (v & 0x7f) as u8;
        n += 1;
        v >>= 7;
        if v == 0 {
            break;
        }
    }
    for k in (0..n).rev() {
        out.push(b[k] | if k > 0 { 0x80 } else { 0 });
    }
}

/// The song as a type 1 file: a tempo track, then a track per channel, drums on MIDI channel 10.
pub fn write(p: &Project) -> Vec<u8> {
    let mut tracks = Vec::new();
    let mut tempo = Vec::new();
    var(&mut tempo, 0);
    let us = (60_000_000.0 / p.bpm.max(20.0)) as u32;
    tempo.extend_from_slice(&[0xff, 0x51, 3, (us >> 16) as u8, (us >> 8) as u8, us as u8]);
    var(&mut tempo, 0);
    let den = p.sig.1.max(1).trailing_zeros() as u8;
    tempo.extend_from_slice(&[0xff, 0x58, 4, p.sig.0, den, 24, 8]);
    tracks.push(tempo);
    for (c, ch) in p.channels.iter().enumerate() {
        let mc = if matches!(ch.sound, Sound::Drum(_)) { 9 } else { (c % 15 + usize::from(c >= 9)) as u8 };
        // (tick, on, key, velocity) over every pattern clip on the playlist.
        let mut ev: Vec<(u32, bool, u8, u8)> = Vec::new();
        for clip in &p.clips {
            let Kind::Pattern(i) = clip.kind else { continue };
            let Some(pat) = p.patterns.get(i) else { continue };
            let (from, to) = (clip.at * STEP, (clip.at + clip.len) * STEP);
            let mut put = |n: Note| {
                let at = from + n.at;
                if at < to {
                    ev.push((at, true, n.pitch, n.vel.max(1)));
                    ev.push(((at + n.len).min(to), false, n.pitch, 0));
                }
            };
            for (k, &v) in pat.steps.get(c).into_iter().flatten().enumerate() {
                if v > 0 {
                    put(Note { at: k as u32 * STEP, len: STEP, pitch: STEP_KEY, vel: v, slide: false });
                }
            }
            for &n in pat.notes.get(c).into_iter().flatten() {
                put(n);
            }
        }
        ev.sort_by_key(|e| (e.0, e.1));
        let mut t = Vec::new();
        var(&mut t, 0);
        t.extend_from_slice(&[0xff, 0x03, ch.name.len().min(127) as u8]);
        t.extend_from_slice(&ch.name.as_bytes()[..ch.name.len().min(127)]);
        let mut last = 0;
        for (at, on, key, vel) in ev {
            var(&mut t, at - last);
            last = at;
            t.extend_from_slice(&[if on { 0x90 } else { 0x80 } | mc, key & 0x7f, vel & 0x7f]);
        }
        tracks.push(t);
    }
    let mut out = b"MThd\0\0\0\x06\0\x01".to_vec();
    out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
    out.extend_from_slice(&(PPQ as u16).to_be_bytes());
    for mut t in tracks {
        var(&mut t, 0);
        t.extend_from_slice(&[0xff, 0x2f, 0]);
        out.extend_from_slice(b"MTrk");
        out.extend_from_slice(&(t.len() as u32).to_be_bytes());
        out.extend_from_slice(&t);
    }
    out
}

fn read_var(b: &[u8], i: &mut usize) -> Option<u32> {
    let mut v = 0u32;
    for _ in 0..4 {
        let x = *b.get(*i)?;
        *i += 1;
        v = (v << 7) | u32::from(x & 0x7f);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Each track's name and notes.
pub type Tracks = Vec<(String, Vec<Note>)>;

/// The notes of each track that has any, in our ticks, with the track's name and its tempo if given.
pub fn read(b: &[u8]) -> Option<(Tracks, Option<f32>)> {
    if b.get(..4)? != b"MThd" {
        return None;
    }
    let div = u16::from_be_bytes([*b.get(12)?, *b.get(13)?]);
    if div & 0x8000 != 0 || div == 0 {
        return None;
    }
    let scale = |t: u64| (t * u64::from(PPQ) / u64::from(div)) as u32;
    let mut at = 8 + u32::from_be_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    let (mut out, mut bpm) = (Vec::new(), None);
    while at + 8 <= b.len() {
        let len = u32::from_be_bytes(b[at + 4..at + 8].try_into().ok()?) as usize;
        let body = b.get(at + 8..(at + 8 + len).min(b.len()))?;
        let is_track = &b[at..at + 4] == b"MTrk";
        at += 8 + len;
        if !is_track {
            continue;
        }
        let (mut i, mut t, mut status) = (0usize, 0u64, 0u8);
        let mut name = String::new();
        let mut open: Vec<(u8, u64, u8)> = Vec::new();
        let mut notes = Vec::new();
        while i < body.len() {
            t += u64::from(read_var(body, &mut i)?);
            let mut s = *body.get(i)?;
            if s & 0x80 != 0 {
                i += 1;
                if s < 0xf0 {
                    status = s;
                }
            } else {
                s = status;
            }
            match s {
                0xff => {
                    let kind = *body.get(i)?;
                    i += 1;
                    let n = read_var(body, &mut i)? as usize;
                    let data = body.get(i..i + n)?;
                    i += n;
                    match kind {
                        0x03 => name = String::from_utf8_lossy(data).into_owned(),
                        0x51 if n == 3 && bpm.is_none() => {
                            let us = u32::from_be_bytes([0, data[0], data[1], data[2]]).max(1);
                            bpm = Some((60_000_000.0 / us as f32 * 10.0).round() / 10.0);
                        }
                        0x2f => break,
                        _ => {}
                    }
                }
                0xf0 | 0xf7 => {
                    let n = read_var(body, &mut i)? as usize;
                    i += n;
                }
                _ if s >= 0x80 => {
                    let size = if matches!(s & 0xf0, 0xc0 | 0xd0) { 1 } else { 2 };
                    let data = body.get(i..i + size)?;
                    i += size;
                    let (key, vel) = (data[0] & 0x7f, data.get(1).copied().unwrap_or(0));
                    match s & 0xf0 {
                        0x90 if vel > 0 => open.push((key, t, vel)),
                        0x80 | 0x90 => {
                            if let Some(k) = open.iter().position(|o| o.0 == key) {
                                let (key, from, vel) = open.remove(k);
                                let (a, e) = (scale(from), scale(t));
                                notes.push(Note { at: a, len: (e - a).max(1), pitch: key, vel, slide: false });
                            }
                        }
                        _ => {}
                    }
                }
                _ => return None,
            }
        }
        if !notes.is_empty() {
            notes.sort_by_key(|n| (n.at, n.pitch));
            out.push((if name.is_empty() { format!("Track {}", out.len() + 1) } else { name }, notes));
        }
    }
    Some((out, bpm))
}

/// Reads a file into a new pattern of the project, a synth channel per track; the pattern made.
pub fn import(p: &mut Project, bytes: &[u8]) -> Option<usize> {
    let (tracks, bpm) = read(bytes)?;
    if tracks.is_empty() {
        return None;
    }
    let pat = p.add_pattern();
    for (name, notes) in tracks {
        let c = p.add_channel(&name, Sound::Synth { wave: 1, attack: 4, release: 120, glide: 80 });
        p.patterns[pat].notes[c] = notes;
    }
    if let Some(b) = bpm {
        p.bpm = b.clamp(40.0, 240.0);
    }
    Some(pat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_written_out_reads_back() {
        let mut p = Project::default();
        let bass = p.channels.iter().position(|c| c.name == "Bass").unwrap();
        p.patterns[0].notes[bass] = vec![
            Note { at: 0, len: 48, pitch: 36, vel: 90, slide: false },
            Note { at: 96, len: 24, pitch: 43, vel: 70, slide: false },
        ];
        let bytes = write(&p);
        let (tracks, bpm) = read(&bytes).unwrap();
        assert_eq!(bpm, Some(124.0));
        let b = tracks.iter().find(|t| t.0 == "Bass").unwrap();
        assert_eq!(b.1.len(), 2);
        assert_eq!((b.1[1].at, b.1[1].len, b.1[1].pitch, b.1[1].vel), (96, 24, 43, 70));
        let kick = tracks.iter().find(|t| t.0 == "Kick").unwrap();
        assert_eq!(kick.1.len(), 4, "the four kicks are notes");
        let before = p.patterns.len();
        let pat = import(&mut p, &bytes).unwrap();
        assert_eq!(pat, before);
        assert!(p.patterns[pat].notes.iter().any(|n| n.len() == 2));
    }

    #[test]
    fn junk_is_refused() {
        assert!(read(b"nope").is_none());
        assert!(read(b"MThd\0\0\0\x06\0\x01\0\x01\x80\x00").is_none());
    }
}
