//! Which picture codecs this device decodes, and how well: asked of it at the first video (kept on disk by the
//! system's build, so asked once), told to the network layer so YouTube pictures come in the best of them.

use std::sync::OnceLock;

use sugar_net::youtube::VideoCodec;

/// A codec the device has a decoder for, and whether that decoder is the hardware's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub codec: VideoCodec,
    pub hardware: bool,
    pub name: String,
}

const ALL: [VideoCodec; 3] = [VideoCodec::Av1, VideoCodec::Vp9, VideoCodec::H264];

fn label(c: VideoCodec) -> &'static str {
    match c {
        VideoCodec::Av1 => "AV1",
        VideoCodec::Vp9 => "VP9",
        VideoCodec::H264 => "H.264",
    }
}

fn key(c: VideoCodec) -> &'static str {
    match c {
        VideoCodec::Av1 => "av1",
        VideoCodec::Vp9 => "vp9",
        VideoCodec::H264 => "h264",
    }
}

/// Hardware AV1, VP9, H.264, then software H.264 and VP9; software AV1 is too slow for a phone.
pub fn order(found: &[Found], phone: bool) -> Vec<VideoCodec> {
    let rank = |f: &Found| match (f.hardware, f.codec) {
        (true, VideoCodec::Av1) => Some(0),
        (true, VideoCodec::Vp9) => Some(1),
        (true, VideoCodec::H264) => Some(2),
        (false, VideoCodec::H264) => Some(3),
        (false, VideoCodec::Vp9) => Some(4),
        (false, VideoCodec::Av1) => (!phone).then_some(5),
    };
    let mut v: Vec<_> = found.iter().filter_map(|f| Some((rank(f)?, f.codec))).collect();
    v.sort_by_key(|&(r, _)| r);
    v.into_iter().map(|(_, c)| c).collect()
}

/// The line told once: each codec's decoder, and the one asked first.
pub fn told(found: &[Found], order: &[VideoCodec]) -> String {
    let each: Vec<String> = ALL
        .iter()
        .map(|&c| match found.iter().find(|f| f.codec == c) {
            Some(f) => format!("{} {} ({})", label(c), if f.hardware { "hardware" } else { "software" }, f.name),
            None => format!("{} none", label(c)),
        })
        .collect();
    let first = order.first().map_or("none", |&c| label(c));
    format!("video decoders: {}: pictures asked as {first} first", each.join(", "))
}

fn write(sign: &str, found: &[Found]) -> String {
    let mut s = format!("{sign}\n");
    for f in found {
        s += &format!("{} {} {}\n", key(f.codec), if f.hardware { "hw" } else { "sw" }, f.name);
    }
    s
}

fn read(text: &str, sign: &str) -> Option<Vec<Found>> {
    let mut lines = text.lines();
    (lines.next()? == sign).then_some(())?;
    lines
        .map(|l| {
            let mut w = l.splitn(3, ' ');
            let word = w.next()?;
            let codec = ALL.into_iter().find(|&c| key(c) == word)?;
            let hardware = w.next()? == "hw";
            Some(Found { codec, hardware, name: w.next()?.to_owned() })
        })
        .collect()
}

/// The device's decoders, asked once a run and, under the same system build, once ever.
fn found() -> &'static [Found] {
    static FOUND: OnceLock<Vec<Found>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let sign = signature();
        let file = crate::store::dir().map(|d| d.join("video-decoders"));
        if let Some(f) = file.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| read(&t, &sign)) {
            return f;
        }
        let f = probe();
        if let Some(p) = file {
            let _ = std::fs::write(p, write(&sign, &f));
        }
        f
    })
}

/// The codecs pictures are asked in; installed as the network layer's source, so asked off the main thread.
pub fn ranked() -> Vec<VideoCodec> {
    static ORDER: OnceLock<Vec<VideoCodec>> = OnceLock::new();
    ORDER
        .get_or_init(|| {
            let f = found();
            let o = order(f, cfg!(target_os = "android"));
            crate::log::note(&told(f, &o));
            o
        })
        .clone()
}

/// Whether the decoder asked first is the hardware's and takes 4K, so Auto may ask for 2160 lines.
#[cfg(not(target_os = "android"))]
pub fn four_k() -> bool {
    let first = ranked().first().copied();
    first.is_some_and(|c| {
        found().iter().any(|f| f.codec == c && f.hardware) && super::hw::hw().get(c).is_some_and(|h| h.fits(3840, 2160))
    })
}

pub fn install() {
    sugar_net::youtube::set_video_codec_source(ranked);
}

#[cfg(target_os = "android")]
fn signature() -> String {
    let p = |n: &std::ffi::CStr| crate::android::property(n).unwrap_or_default();
    format!("1 {} {}", p(c"ro.build.fingerprint"), p(c"ro.build.version.sdk"))
}

#[cfg(target_os = "android")]
fn probe() -> Vec<Found> {
    use ndk::media::media_codec::{MediaCodec, MediaCodecDirection};
    use ndk::media::media_format::MediaFormat;
    let soft = |n: &str| {
        let n = n.to_ascii_lowercase();
        ["omx.google.", "c2.android.", "c2.google."].iter().any(|p| n.starts_with(p)) || n.contains(".sw.")
    };
    let mime = |c| match c {
        VideoCodec::Av1 => "video/av01",
        VideoCodec::Vp9 => "video/x-vnd.on2.vp9",
        VideoCodec::H264 => "video/avc",
    };
    ALL.into_iter()
        .filter_map(|codec| {
            let m = mime(codec);
            let dec = MediaCodec::from_decoder_type(m)?;
            let name = dec.name().unwrap_or_else(|_| "unnamed".into());
            // A decoder that will not take 1080p pictures is no use for the sharp one.
            let mut f = MediaFormat::new();
            f.set_str("mime", m);
            f.set_i32("width", 1920);
            f.set_i32("height", 1080);
            if let Err(e) = dec.configure(&f, None, MediaCodecDirection::Decoder) {
                crate::log::note(&format!("video decoder {name} refused 1920x1080 ({e}): left out"));
                return None;
            }
            Some(Found { codec, hardware: !soft(&name), name })
        })
        .collect()
}

#[cfg(not(target_os = "android"))]
fn signature() -> String {
    let v = std::process::Command::new("ffmpeg").arg("-version").output();
    let first = v.map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_owned());
    format!("2 {} {:?}", first.unwrap_or_default(), super::hw::hw())
}

/// FFmpeg's decoders: the video hardware's where FFmpeg has its path ([`super::hw`]), else software ones (its
/// plain AV1 one needs the graphics card, so only dav1d or aom).
#[cfg(not(target_os = "android"))]
fn probe() -> Vec<Found> {
    let hw = super::hw::hw();
    let soft = software();
    let accels = std::process::Command::new("ffmpeg").args(["-hide_banner", "-hwaccels"]).output();
    let accels = accels.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let reached = accels.lines().any(|l| l.trim() == hw.path);
    ALL.into_iter()
        .filter_map(|codec| match hw.get(codec).filter(|_| reached) {
            Some(c) => Some(Found { codec, hardware: true, name: format!("{} {}x{}", hw.path, c.w, c.h) }),
            None => soft.iter().find(|f| f.codec == codec).cloned(),
        })
        .collect()
}

#[cfg(not(target_os = "android"))]
fn software() -> Vec<Found> {
    let out = std::process::Command::new("ffmpeg").args(["-hide_banner", "-decoders"]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let names: Vec<&str> = text.lines().filter_map(|l| l.split_whitespace().nth(1)).collect();
    let pick = |codec, wanted: &[&str]| {
        let n = wanted.iter().find(|w| names.contains(*w))?;
        Some(Found { codec, hardware: false, name: (*n).to_owned() })
    };
    [
        pick(VideoCodec::Av1, &["libdav1d", "libaom-av1"]),
        pick(VideoCodec::Vp9, &["vp9", "libvpx-vp9"]),
        pick(VideoCodec::H264, &["h264"]),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(codec: VideoCodec, hardware: bool) -> Found {
        Found { codec, hardware, name: "x.y".into() }
    }

    #[test]
    fn hardware_first_and_no_software_av1_on_a_phone() {
        let all = [f(VideoCodec::Av1, false), f(VideoCodec::Vp9, false), f(VideoCodec::H264, true)];
        assert_eq!(order(&all, true), [VideoCodec::H264, VideoCodec::Vp9]);
        assert_eq!(order(&all, false), [VideoCodec::H264, VideoCodec::Vp9, VideoCodec::Av1]);
        let hw = [f(VideoCodec::H264, true), f(VideoCodec::Vp9, true), f(VideoCodec::Av1, true)];
        assert_eq!(order(&hw, true), [VideoCodec::Av1, VideoCodec::Vp9, VideoCodec::H264]);
    }

    #[test]
    fn kept_decoders_read_back_under_the_same_build_only() {
        let all = vec![f(VideoCodec::Av1, true), f(VideoCodec::H264, false)];
        assert_eq!(read(&write("b", &all), "b"), Some(all.clone()));
        assert_eq!(read(&write("b", &all), "c"), None);
        assert!(told(&all, &order(&all, true)).ends_with("H.264 software (x.y): pictures asked as AV1 first"));
    }
}
