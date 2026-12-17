//! Free-form items (`----`, named by a `mean` and a `name`) in an M4A's `moov/udta/meta/ilst`, where apps keep
//! what the standard items have no place for. The file is boxes: a big-endian length, a four-letter kind, a body.

/// A box: its kind, where it starts, where its body starts and where it ends.
fn boxes(data: &[u8]) -> Vec<([u8; 4], usize, usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(head) = data.get(at..at + 8) {
        let kind: [u8; 4] = head[4..8].try_into().unwrap_or_default();
        let (start, len) = match u32::from_be_bytes(head[..4].try_into().unwrap_or_default()) {
            0 => (8, data.len() - at),
            1 => match data.get(at + 8..at + 16) {
                Some(b) => (16, u64::from_be_bytes(b.try_into().unwrap_or_default()) as usize),
                None => break,
            },
            n => (8, n as usize),
        };
        if len < start || at + len > data.len() {
            break;
        }
        out.push((kind, at, at + start, at + len));
        at += len;
    }
    out
}

fn wrap(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend(kind);
    out.extend(body);
    out
}

/// The body of the box `path` leads to, from `data`.
fn find<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    let Some((first, rest)) = path.split_first() else { return Some(data) };
    let (_, _, start, end) = boxes(data).into_iter().find(|b| &b.0 == *first)?;
    let body = &data[start..end];
    // `meta` is a full box: a version and flags come before its children.
    find(if *first == b"meta" { body.get(4..)? } else { body }, rest)
}

/// A free-form item's mean, name and text.
fn item(body: &[u8]) -> Option<(String, String, String)> {
    let part = |kind: &[u8; 4], skip: usize| {
        boxes(body)
            .into_iter()
            .find(|b| &b.0 == kind)
            .and_then(|(_, _, s, e)| body.get(s + skip..e))
            .map(|b| String::from_utf8_lossy(b).into_owned())
    };
    Some((part(b"mean", 4)?, part(b"name", 4)?, part(b"data", 8)?))
}

/// The free-form items under `mean`, by name.
pub fn items(data: &[u8], mean: &str) -> Vec<(String, String)> {
    let Some(ilst) = find(data, &[b"moov", b"udta", b"meta", b"ilst"]) else { return Vec::new() };
    boxes(ilst)
        .into_iter()
        .filter(|b| &b.0 == b"----")
        .filter_map(|(_, _, s, e)| item(&ilst[s..e]))
        .filter(|i| i.0 == mean)
        .map(|i| (i.1, i.2))
        .collect()
}

/// The file with the free-form items under `mean` made again as `items`, the others kept. The boxes that hold them
/// are made when missing, and the places of the audio, when it comes after, moved by what the header grew.
pub fn with_items(data: &[u8], mean: &str, items: &[(&str, String)]) -> Result<Vec<u8>, String> {
    let top = boxes(data);
    let moov = top.iter().find(|b| &b.0 == b"moov").ok_or("not an M4A file")?;
    if top.iter().any(|b| &b.0 == b"moof") {
        return Err("an M4A in fragments, which DJ Sugar does not change".into());
    }
    let ours: Vec<u8> = items
        .iter()
        .flat_map(|(name, text)| {
            let mut body = wrap(b"mean", &[&[0; 4][..], mean.as_bytes()].concat());
            body.extend(wrap(b"name", &[&[0; 4][..], name.as_bytes()].concat()));
            body.extend(wrap(b"data", &[&[0, 0, 0, 1, 0, 0, 0, 0][..], text.as_bytes()].concat()));
            wrap(b"----", &body)
        })
        .collect();
    let ilst = |old: Option<&[u8]>| {
        let mut out: Vec<u8> = Vec::new();
        if let Some(old) = old {
            for (kind, h, s, e) in boxes(old) {
                if &kind != b"----" || item(&old[s..e]).is_none_or(|i| i.0 != mean) {
                    out.extend(&old[h..e]);
                }
            }
        }
        out.extend(&ours);
        wrap(b"ilst", &out)
    };
    let meta = |old: Option<&[u8]>| {
        let mut out = vec![0; 4];
        let kids = old.and_then(|o| o.get(4..)).unwrap_or_default();
        if !boxes(kids).iter().any(|b| &b.0 == b"hdlr") {
            out.extend(wrap(b"hdlr", &[&[0; 8][..], b"mdirappl", &[0; 9]].concat()));
        }
        out.extend(replace(kids, b"ilst", &ilst));
        wrap(b"meta", &out)
    };
    let udta = |old: Option<&[u8]>| wrap(b"udta", &replace(old.unwrap_or_default(), b"meta", &meta));
    let old_moov = &data[moov.2..moov.3];
    let mut new_moov = replace(old_moov, b"udta", &udta);
    let grew = new_moov.len() as i64 - old_moov.len() as i64;
    if top.iter().any(|b| &b.0 == b"mdat" && b.1 > moov.1) {
        shift(&mut new_moov, grew)?;
    }
    let mut out = data[..moov.1].to_vec();
    out.extend(wrap(b"moov", &new_moov));
    out.extend(&data[moov.3..]);
    Ok(out)
}

/// `body` with its child `kind` made by `make` from the old one, or added at the end.
fn replace(body: &[u8], kind: &[u8; 4], make: &dyn Fn(Option<&[u8]>) -> Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut done = false;
    for (k, h, s, e) in boxes(body) {
        if &k == kind && !done {
            out.extend(make(Some(&body[s..e])));
            done = true;
        } else {
            out.extend(&body[h..e]);
        }
    }
    if !done {
        out.extend(make(None));
    }
    out
}

/// Moves each track's chunk places (`stco`, `co64`) in a `moov` body by `by` bytes.
fn shift(moov: &mut [u8], by: i64) -> Result<(), String> {
    for (kind, _, s, e) in boxes(moov) {
        let body = &mut moov[s..e];
        match &kind {
            b"trak" | b"mdia" | b"minf" | b"stbl" => shift(body, by)?,
            b"stco" | b"co64" => {
                let wide = &kind == b"co64";
                let n = body.get(4..8).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap_or_default()) as usize);
                let size = if wide { 8 } else { 4 };
                for i in 0..n {
                    let Some(v) = body.get_mut(8 + i * size..8 + (i + 1) * size) else { break };
                    let old = if wide {
                        u64::from_be_bytes(v.try_into().unwrap_or_default()) as i64
                    } else {
                        i64::from(u32::from_be_bytes(v.try_into().unwrap_or_default()))
                    };
                    let new = old + by;
                    if wide {
                        v.copy_from_slice(&(new as u64).to_be_bytes());
                    } else {
                        v.copy_from_slice(&u32::try_from(new).map_err(|_| "an M4A too big to change")?.to_be_bytes());
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// A small M4A: a track whose one chunk of audio, `sound`, comes after the header.
#[cfg(test)]
pub fn tests_file() -> Vec<u8> {
    let stco = wrap(b"stco", &[&[0; 4][..], &1u32.to_be_bytes(), &0u32.to_be_bytes()].concat());
    let trak = wrap(b"trak", &wrap(b"mdia", &wrap(b"minf", &wrap(b"stbl", &stco))));
    let mut file = wrap(b"ftyp", b"M4A \0\0\0\0");
    let moov_at = file.len();
    file.extend(wrap(b"moov", &trak));
    let audio_at = file.len() as u32 + 8;
    file.extend(wrap(b"mdat", b"sound"));
    let at = moov_at + 8 + trak.len() - 4;
    file[at..at + 4].copy_from_slice(&audio_at.to_be_bytes());
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_are_added_and_the_audio_still_found() {
        let file = tests_file();
        let once = with_items(&file, "com.example", &[("a", "one".into()), ("b", "two".into())]).unwrap();
        let twice = with_items(&once, "com.example", &[("a", "three".into())]).unwrap();
        assert_eq!(items(&twice, "com.example"), vec![("a".to_string(), "three".to_string())]);
        let moov = find(&twice, &[b"moov"]).unwrap();
        let stco = find(moov, &[b"trak", b"mdia", b"minf", b"stbl", b"stco"]).unwrap();
        let place = u32::from_be_bytes(stco[8..12].try_into().unwrap()) as usize;
        assert_eq!(&twice[place..place + 5], b"sound");
    }
}
