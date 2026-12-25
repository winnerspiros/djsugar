//! The desktop's video hardware, asked straight of the system: which of AV1, VP9 and H.264 it decodes and up
//! to what size, and the FFmpeg hardware path that reaches it (D3D11 on Windows, VA-API on Linux, VideoToolbox
//! on a Mac). FFmpeg is then told that path for the codecs the hardware has; for the rest it decodes in software.

use sugar_net::youtube::VideoCodec;

/// A codec the hardware decodes, and the widest and tallest picture it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Can {
    pub codec: VideoCodec,
    pub w: u32,
    pub h: u32,
    /// Frames a second it keeps up with at its biggest size (no system tells this; see [`pace`]).
    pub fps: u32,
}

/// What a hardware decoder plays at 4K: AV1 and VP9 decoders came with 4K60 from the start; H.264 ones mostly
/// stop at level 5.1, 4K at 30.
#[cfg(any(windows, target_os = "linux"))]
fn pace(codec: VideoCodec) -> u32 {
    match codec {
        VideoCodec::Av1 | VideoCodec::Vp9 => 60,
        VideoCodec::H264 => 30,
    }
}

impl Can {
    /// Whether a picture this size fits, either way round (a tall video is as wide as a wide one is tall).
    pub fn fits(&self, w: u32, h: u32) -> bool {
        let (big, small) = (self.w.max(self.h), self.w.min(self.h));
        w.max(h) <= big && w.min(h) <= small
    }
}

/// The hardware's decoders and FFmpeg's word for its path, or none when there is no such hardware.
#[derive(Clone, Debug, Default)]
pub struct Hw {
    pub path: &'static str,
    pub can: Vec<Can>,
}

impl Hw {
    pub fn get(&self, codec: VideoCodec) -> Option<Can> {
        self.can.iter().copied().find(|c| c.codec == codec)
    }
}

/// The hardware's decoders, asked once a run.
pub fn hw() -> &'static Hw {
    static HW: std::sync::OnceLock<Hw> = std::sync::OnceLock::new();
    HW.get_or_init(|| {
        let hw = Hw { path: PATH, can: probe() };
        let each: Vec<String> =
            hw.can.iter().map(|c| format!("{:?} up to {}x{}@{}", c.codec, c.w, c.h, c.fps)).collect();
        crate::log::note(&format!(
            "video hardware ({}): {}",
            hw.path,
            if each.is_empty() { "none".into() } else { each.join(", ") }
        ));
        hw
    })
}

/// The most lines Auto asks for with this hardware decoder: 2160 when it plays 4K at the pace the stream may
/// come at (60 when 60 frames a second are let be fetched), else 1440 when it takes that, else 1080.
pub fn lines(can: Option<Can>, sixty: bool) -> u32 {
    let Some(c) = can else { return 1080 };
    let pace = if sixty { 60 } else { 30 };
    if c.fits(3840, 2160) && c.fps >= pace {
        2160
    } else if c.fits(2560, 1440) {
        1440
    } else {
        1080
    }
}

/// The FFmpeg codec name a stream says it is, as one of ours.
pub fn codec_of(name: &str) -> Option<VideoCodec> {
    match name {
        "av1" => Some(VideoCodec::Av1),
        "vp9" => Some(VideoCodec::Vp9),
        "h264" => Some(VideoCodec::H264),
        _ => None,
    }
}

#[cfg(windows)]
const PATH: &str = "d3d11va";
#[cfg(target_os = "linux")]
const PATH: &str = "vaapi";
#[cfg(target_os = "macos")]
const PATH: &str = "videotoolbox";
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
const PATH: &str = "none";

/// Each codec's decoder profile is asked of the D3D11 video device, then the sizes it takes NV12 at.
#[cfg(windows)]
fn probe() -> Vec<Can> {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0,
        D3D11_DECODER_PROFILE_H264_VLD_NOFGT, D3D11_DECODER_PROFILE_VP9_VLD_PROFILE0, D3D11_SDK_VERSION,
        D3D11_VIDEO_DECODER_DESC, D3D11CreateDevice, ID3D11Device, ID3D11VideoDevice,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
    use windows::core::Interface;

    let mut device: Option<ID3D11Device> = None;
    // SAFETY: plain out-pointers into locals; no adapter (the default one) and no software module.
    let made = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    };
    let Some(video) = made.ok().and(device).and_then(|d| d.cast::<ID3D11VideoDevice>().ok()) else {
        return Vec::new();
    };
    let each = [
        (VideoCodec::Av1, D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0),
        (VideoCodec::Vp9, D3D11_DECODER_PROFILE_VP9_VLD_PROFILE0),
        (VideoCodec::H264, D3D11_DECODER_PROFILE_H264_VLD_NOFGT),
    ];
    each.into_iter()
        .filter_map(|(codec, guid)| {
            // SAFETY: the GUID lives on the stack for the call.
            let nv12 = unsafe { video.CheckVideoDecoderFormat(&guid, DXGI_FORMAT_NV12) }.is_ok_and(|b| b.as_bool());
            if !nv12 {
                return None;
            }
            let takes = |w: u32, h: u32| {
                let desc = D3D11_VIDEO_DECODER_DESC {
                    Guid: guid,
                    SampleWidth: w,
                    SampleHeight: h,
                    OutputFormat: DXGI_FORMAT_NV12,
                };
                // SAFETY: the description lives on the stack for the call.
                unsafe { video.GetVideoDecoderConfigCount(&desc) }.is_ok_and(|n| n > 0)
            };
            let sizes = [(3840, 2160), (2560, 1440), (1920, 1080), (1280, 720)];
            let (w, h) = sizes.into_iter().find(|&(w, h)| takes(w, h))?;
            Some(Can { codec, w, h, fps: pace(codec) })
        })
        .collect()
}

/// libva is opened at run time (no link to it), on the first render node; each codec's profile is asked for a
/// decoding entry point and its biggest picture.
/// Tests never touch the host's GPU driver: loading one into the test process crashed CI's Linux runners.
#[cfg(target_os = "linux")]
fn probe() -> Vec<Can> {
    if cfg!(test) { Vec::new() } else { va::probe().unwrap_or_default() }
}

#[cfg(target_os = "linux")]
mod va {
    use std::ffi::{CStr, c_void};
    use std::os::fd::AsRawFd;

    use super::{Can, VideoCodec};

    type Display = *mut c_void;
    const VLD: i32 = 1;
    const MAX_W: i32 = 18;
    const MAX_H: i32 = 19;
    const NOT_SUPPORTED: u32 = 0x8000_0000;

    #[repr(C)]
    struct Attrib {
        kind: i32,
        value: u32,
    }

    /// A library opened for the probe and kept loaded: GPU drivers libva loads are not safe to unload.
    struct Lib(*mut c_void);

    impl Lib {
        fn open(name: &CStr) -> Option<Lib> {
            // SAFETY: a NUL-ended name; a null back is handled.
            let h = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL | libc::RTLD_NODELETE) };
            (!h.is_null()).then_some(Lib(h))
        }

        /// SAFETY: `T` must be the function pointer type the symbol has.
        unsafe fn sym<T: Copy>(&self, name: &CStr) -> Option<T> {
            // SAFETY: the handle is open; the caller vouches for the type.
            let p = unsafe { libc::dlsym(self.0, name.as_ptr()) };
            if p.is_null() { None } else { Some(unsafe { std::mem::transmute_copy(&p) }) }
        }
    }

    pub fn probe() -> Option<Vec<Can>> {
        let va = Lib::open(c"libva.so.2")?;
        let drm = Lib::open(c"libva-drm.so.2")?;
        let node = (128..136)
            .find_map(|n| std::fs::File::options().read(true).write(true).open(format!("/dev/dri/renderD{n}")).ok())?;
        // SAFETY: each type is libva's own (va.h, va_drm.h) for its symbol.
        unsafe {
            let get: unsafe extern "C" fn(i32) -> Display = drm.sym(c"vaGetDisplayDRM")?;
            let init: unsafe extern "C" fn(Display, *mut i32, *mut i32) -> i32 = va.sym(c"vaInitialize")?;
            let end: unsafe extern "C" fn(Display) -> i32 = va.sym(c"vaTerminate")?;
            let most_profiles: unsafe extern "C" fn(Display) -> i32 = va.sym(c"vaMaxNumProfiles")?;
            let profiles: unsafe extern "C" fn(Display, *mut i32, *mut i32) -> i32 =
                va.sym(c"vaQueryConfigProfiles")?;
            let most_entries: unsafe extern "C" fn(Display) -> i32 = va.sym(c"vaMaxNumEntrypoints")?;
            let entries: unsafe extern "C" fn(Display, i32, *mut i32, *mut i32) -> i32 =
                va.sym(c"vaQueryConfigEntrypoints")?;
            let attribs: unsafe extern "C" fn(Display, i32, i32, *mut Attrib, i32) -> i32 =
                va.sym(c"vaGetConfigAttributes")?;
            let dpy = get(node.as_raw_fd());
            let (mut major, mut minor) = (0, 0);
            if dpy.is_null() {
                return None;
            }
            if init(dpy, &mut major, &mut minor) != 0 {
                end(dpy);
                return None;
            }
            let mut list = vec![0i32; most_profiles(dpy).max(0) as usize];
            let mut n = 0;
            let had = profiles(dpy, list.as_mut_ptr(), &mut n) == 0;
            list.truncate(if had { n.max(0) as usize } else { 0 });
            let mut points = vec![0i32; most_entries(dpy).max(1) as usize];
            // VAProfileAV1Profile0, VAProfileVP9Profile0, VAProfileH264High then Main.
            let each = [(VideoCodec::Av1, 32), (VideoCodec::Vp9, 19), (VideoCodec::H264, 7), (VideoCodec::H264, 6)];
            let mut can: Vec<Can> = Vec::new();
            for (codec, profile) in each {
                if can.iter().any(|c| c.codec == codec) || !list.contains(&profile) {
                    continue;
                }
                let mut k = 0;
                if entries(dpy, profile, points.as_mut_ptr(), &mut k) != 0
                    || !points[..k.max(0) as usize].contains(&VLD)
                {
                    continue;
                }
                let mut a = [Attrib { kind: MAX_W, value: 0 }, Attrib { kind: MAX_H, value: 0 }];
                let told = attribs(dpy, profile, VLD, a.as_mut_ptr(), 2) == 0;
                // Drivers that do not tell sizes are of a time when 4K decoding was common already.
                let size = |v: u32| if told && v != NOT_SUPPORTED && v > 0 { v } else { 4096 };
                can.push(Can { codec, w: size(a[0].value), h: size(a[1].value), fps: super::pace(codec) });
            }
            end(dpy);
            Some(can)
        }
    }
}

/// VideoToolbox says which codecs its hardware decodes; Apple's decoders all take 4K at 60.
#[cfg(target_os = "macos")]
fn probe() -> Vec<Can> {
    #[link(name = "VideoToolbox", kind = "framework")]
    unsafe extern "C" {
        fn VTIsHardwareDecodeSupported(codec: u32) -> u8;
    }
    let four = |s: &[u8; 4]| u32::from_be_bytes(*s);
    [(VideoCodec::Av1, b"av01"), (VideoCodec::Vp9, b"vp09"), (VideoCodec::H264, b"avc1")]
        .into_iter()
        // SAFETY: takes a four-character code and returns a Boolean; no pointers.
        .filter(|(_, t)| unsafe { VTIsHardwareDecodeSupported(four(t)) } != 0)
        .map(|(codec, _)| Can { codec, w: 4096, h: 2304, fps: 60 })
        .collect()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn probe() -> Vec<Can> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fit_either_way_round() {
        let c = Can { codec: VideoCodec::Vp9, w: 3840, h: 2160, fps: 60 };
        assert!(c.fits(3840, 2160) && c.fits(2160, 3840) && c.fits(1920, 1080));
        assert!(!c.fits(4096, 2160));
    }

    #[test]
    fn lines_follow_size_and_pace() {
        let c = |w, h, fps| Can { codec: VideoCodec::H264, w, h, fps };
        assert_eq!(lines(Some(c(3840, 2160, 60)), true), 2160);
        assert_eq!(lines(Some(c(3840, 2160, 30)), false), 2160);
        assert_eq!(lines(Some(c(3840, 2160, 30)), true), 1440);
        assert_eq!(lines(Some(c(2560, 1440, 30)), false), 1440);
        assert_eq!(lines(Some(c(1920, 1080, 60)), true), 1080);
        assert_eq!(lines(None, true), 1080);
    }
}
