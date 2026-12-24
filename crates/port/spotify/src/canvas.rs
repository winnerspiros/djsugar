//! A track's Canvas, the short looping video Spotify shows with it: asked of the canvaz cache in protobuf,
//! written and read by hand here, as the stock messages of librespot leave out the request and the list.

/// The canvaz cache's own path on the account's spclient.
pub const PATH: &str = "/canvaz-cache/v0/canvases";

fn varint(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push((n as u8) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn field(out: &mut Vec<u8>, number: u64, bytes: &[u8]) {
    varint(out, number << 3 | 2);
    varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// The request for the canvas of `uri` (`spotify:track:...`): one entity, its URI as field 1, in field 1.
pub fn request(uri: &str) -> Vec<u8> {
    let mut entity = Vec::new();
    field(&mut entity, 1, uri.as_bytes());
    let mut out = Vec::new();
    field(&mut out, 1, &entity);
    out
}

/// The fields of one message: number and payload of each length-delimited one; None when it is not protobuf.
fn fields(mut b: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    fn read(b: &mut &[u8]) -> Option<u64> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = b.split_first()?;
            *b = rest;
            n |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Some(n);
            }
        }
        None
    }
    let mut out = Vec::new();
    while !b.is_empty() {
        let key = read(&mut b)?;
        match key & 7 {
            0 => drop(read(&mut b)?),
            1 => b = b.get(8..)?,
            5 => b = b.get(4..)?,
            2 => {
                let len = usize::try_from(read(&mut b)?).ok()?;
                let (payload, rest) = (b.get(..len)?, b.get(len..)?);
                out.push((key >> 3, payload));
                b = rest;
            }
            _ => return None,
        }
    }
    Some(out)
}

/// The video link of `uri`'s canvas in a reply: each canvas (field 1) has its link in field 2 and the entity it
/// belongs to in field 5. A still canvas is a picture, not a video, and is passed over.
pub fn video(reply: &[u8], uri: &str) -> Option<String> {
    let text = |b: &[u8]| std::str::from_utf8(b).ok().map(str::to_owned);
    let all = fields(reply)?.into_iter().filter(|(n, _)| *n == 1).filter_map(|(_, canvas)| {
        let inner = fields(canvas)?;
        let get = |n: u64| inner.iter().find(|(m, _)| *m == n).and_then(|(_, b)| text(b));
        let (url, of) = (get(2)?, get(5).unwrap_or_default());
        let mp4 = url.split(['?', '#']).next().is_some_and(|p| p.ends_with(".mp4"));
        (url.starts_with("https://") && mp4 && (of.is_empty() || of == uri)).then_some(url)
    });
    // Where Spotify offers the canvas in several sizes, the smallest that still fills a phone's screen is taken.
    all.min_by_key(|url| size_rank(url))
}

/// How a canvas link ranks by its size: an adequate small one (720p or below, not under 480p) first, then larger
/// ones, the tiniest last; an unmarked link sits among the adequate.
fn size_rank(url: &str) -> (u8, u32) {
    let marked = url
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter_map(|w| w.strip_suffix('p').and_then(|n| n.parse::<u32>().ok()))
        .find(|n| (144..=4320).contains(n));
    match marked {
        None => (0, 720),
        Some(h) if (480..=720).contains(&h) => (0, h),
        Some(h) if h > 720 => (1, h),
        Some(h) => (2, u32::MAX - h),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URI: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";

    #[test]
    fn the_smallest_adequate_canvas_size_ranks_first() {
        let mut urls = ["https://c/a_1080p.mp4", "https://c/a_360p.mp4", "https://c/a_720p.mp4"];
        urls.sort_by_key(|u| size_rank(u));
        assert_eq!(urls, ["https://c/a_720p.mp4", "https://c/a_1080p.mp4", "https://c/a_360p.mp4"]);
    }

    #[test]
    fn the_request_is_one_entity_by_its_uri() {
        let r = request(URI);
        assert_eq!(&r[..4], &[0x0a, 38, 0x0a, 36]);
        assert_eq!(&r[4..], URI.as_bytes());
    }

    /// A reply laid out as the canvaz cache sends one: a canvas with its id, link, file, kind, track and
    /// artist, then the time to keep it (field 2, a number).
    fn reply(url: &str, of: &str) -> Vec<u8> {
        let mut artist = Vec::new();
        field(&mut artist, 1, b"spotify:artist:0gxyHStUsqpMadRV0Di1Qt");
        let mut canvas = Vec::new();
        field(&mut canvas, 1, b"0a3d4ea2c0b84b1f");
        field(&mut canvas, 2, url.as_bytes());
        field(&mut canvas, 3, b"9b1a2fb0d0cb");
        canvas.extend_from_slice(&[0x20, 0x02]);
        field(&mut canvas, 5, of.as_bytes());
        field(&mut canvas, 6, &artist);
        let mut out = Vec::new();
        field(&mut out, 1, &canvas);
        out.extend_from_slice(&[0x10, 0x90, 0x1c]);
        out
    }

    #[test]
    fn a_reply_gives_its_tracks_video() {
        let url = "https://canvaz.scdn.co/upload/artist/0gxy/video/9b1a.cnvs.mp4";
        assert_eq!(video(&reply(url, URI), URI).as_deref(), Some(url));
        assert_eq!(video(&reply(url, "spotify:track:other"), URI), None, "another track's canvas");
        assert_eq!(video(&reply("https://i.scdn.co/image/ab67", URI), URI), None, "a still is no video");
        assert_eq!(video(&[], URI), None, "no canvas");
        assert_eq!(video(&[0x0a, 0x7f, 1], URI), None, "cut short");
    }
}
