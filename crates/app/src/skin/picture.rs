//! A skin's pictures: their size read from the header before any decoding, decoded on a thread of their own
//! that is given up on when slow or when it panics, then shrunk to the most a slot shows.

use std::time::Duration;

/// The most a picture may measure on a side before it is decoded, and the memory decoding may take.
const SIDE: u32 = 8192;
const MEMORY: u64 = 160 << 20;
const BUDGET: Duration = Duration::from_secs(3);

/// Pixels, four bytes each, `w` by `h`.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

fn limits() -> image::Limits {
    let mut l = image::Limits::default();
    l.max_image_width = Some(SIDE);
    l.max_image_height = Some(SIDE);
    l.max_alloc = Some(MEMORY);
    l
}

/// The picture in `bytes` (PNG, JPEG or WebP) no larger than `most` on a side, or why not.
pub fn decode(bytes: Vec<u8>, most: u32) -> Result<Picture, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("skin picture".into())
        .spawn(move || {
            let got = std::panic::catch_unwind(move || decode_here(&bytes, most));
            let _ = tx.send(got.unwrap_or_else(|_| Err("the picture could not be read".into())));
        })
        .map_err(|e| e.to_string())?;
    rx.recv_timeout(BUDGET).unwrap_or_else(|_| Err("the picture took too long to read".into()))
}

fn decode_here(bytes: &[u8], most: u32) -> Result<Picture, String> {
    let read = || {
        let mut r =
            image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
        if !matches!(r.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)) {
            return Err("pictures are PNG, JPEG or WebP".to_string());
        }
        r.limits(limits());
        Ok(r)
    };
    let (w, h) = read()?.into_dimensions().map_err(|e| e.to_string())?;
    if w == 0 || h == 0 || w > SIDE || h > SIDE {
        return Err(format!("the picture is {w} by {h}; the most is {SIDE} a side"));
    }
    let img = read()?.decode().map_err(|e| e.to_string())?;
    let img = if w.max(h) > most { img.thumbnail(most, most) } else { img };
    let rgba = img.into_rgba8();
    Ok(Picture { w: rgba.width(), h: rgba.height(), rgba: rgba.into_raw() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 10, 90, 255]))
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn a_big_picture_is_shrunk_to_its_slot() {
        let p = decode(png(600, 300), 256).unwrap();
        assert_eq!((p.w, p.h), (256, 128));
        assert_eq!(p.rgba.len(), 256 * 128 * 4);
    }

    #[test]
    fn a_picture_claiming_a_huge_size_is_refused_before_decoding() {
        let mut p = png(4, 4);
        p[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        assert!(decode(p, 256).is_err());
    }

    #[test]
    fn garbage_and_other_formats_are_refused_not_panicked_on() {
        assert!(decode(b"GIF89a....".to_vec(), 256).is_err());
        assert!(decode(vec![0x89, b'P', b'N', b'G', 1, 2, 3], 256).is_err());
        assert!(decode(Vec::new(), 256).is_err());
    }
}
