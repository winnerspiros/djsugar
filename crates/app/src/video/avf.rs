//! A Mac's own decoder: AVFoundation reads the file and VideoToolbox decodes it into IOSurfaces, whose planes the
//! renderer reads through Metal and copies into its own on the GPU, with no copy through the processor.

use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use std::time::Duration;

use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use sugar_ui::hdr::Described;

use super::{CATCH, JUMP, LATE, Link, hand, lock, wait_for, wanted};

/// CoreMedia's time: `value / timescale` seconds.
#[repr(C)]
#[derive(Clone, Copy)]
struct CmTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

unsafe impl Encode for CmTime {
    const ENCODING: Encoding =
        Encoding::Struct("?", &[Encoding::LongLong, Encoding::Int, Encoding::UInt, Encoding::LongLong]);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CmTimeRange {
    start: CmTime,
    duration: CmTime,
}

unsafe impl Encode for CmTimeRange {
    const ENCODING: Encoding = Encoding::Struct("?", &[CmTime::ENCODING, CmTime::ENCODING]);
}

/// A `CMSampleBufferRef`'s pointee, named so Objective-C's type checks see the right encoding.
#[repr(C)]
struct SampleBuffer {
    _private: [u8; 0],
}

unsafe impl RefEncode for SampleBuffer {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("opaqueCMSampleBuffer", &[]));
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeVideo: &'static NSString;
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    static kCMTimePositiveInfinity: CmTime;
    fn CMTimeMakeWithSeconds(seconds: f64, timescale: i32) -> CmTime;
    fn CMTimeGetSeconds(time: CmTime) -> f64;
    fn CMSampleBufferGetImageBuffer(buffer: *mut SampleBuffer) -> *mut c_void;
    fn CMSampleBufferGetPresentationTimeStamp(buffer: *mut SampleBuffer) -> CmTime;
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: &'static NSString;
    static kCVPixelBufferIOSurfacePropertiesKey: &'static NSString;
    static kCVPixelBufferMetalCompatibilityKey: &'static NSString;
    fn CVPixelBufferGetIOSurface(buffer: *mut c_void) -> *mut c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

/// 8-bit 4:2:0 in two planes, studio range ('420v'); 10-bit in the high bits of 16 ('x420').
const NV12: u32 = u32::from_be_bytes(*b"420v");
const P010: u32 = u32::from_be_bytes(*b"x420");
/// `AVAssetReaderStatusReading` and `AVAssetReaderStatusCompleted`.
const READING: isize = 1;
const COMPLETED: isize = 2;

/// A decoded picture, kept until the renderer lets the last frame showing it go.
struct Sample(*mut SampleBuffer);

// SAFETY: the buffer is only released, once, and CoreMedia's reference counts are thread safe.
unsafe impl Send for Sample {}
// SAFETY: as above: nothing reads the buffer through a shared reference.
unsafe impl Sync for Sample {}

impl Drop for Sample {
    fn drop(&mut self) {
        // SAFETY: the buffer came from `copyNextSampleBuffer`, which handed over this one reference.
        unsafe { CFRelease(self.0.cast()) };
    }
}

/// A file's video track read from a time on, as the decoder's IOSurfaces.
struct Reader {
    asset: Retained<AnyObject>,
    track: Retained<AnyObject>,
    reader: Option<Retained<AnyObject>>,
    output: Option<Retained<AnyObject>>,
    deep: bool,
}

fn class(name: &std::ffi::CStr) -> Result<&'static AnyClass, String> {
    AnyClass::get(name).ok_or_else(|| format!("AVFoundation has no {name:?}"))
}

impl Reader {
    fn open(file: &Path, deep: bool) -> Result<Self, String> {
        let path = NSString::from_str(&file.to_string_lossy());
        let url = NSURL::fileURLWithPath(&path);
        let none: Option<&AnyObject> = None;
        // SAFETY: plain messages to AVFoundation's classes and the objects they hand back.
        unsafe {
            let asset: Option<Retained<AnyObject>> =
                msg_send![class(c"AVURLAsset")?, URLAssetWithURL: &*url, options: none];
            let asset = asset.ok_or("AVFoundation does not open the file")?;
            let tracks: Option<Retained<AnyObject>> = msg_send![&*asset, tracksWithMediaType: AVMediaTypeVideo];
            let track: Option<Retained<AnyObject>> = match tracks {
                Some(t) => msg_send![&*t, firstObject],
                None => None,
            };
            let track = track.ok_or("AVFoundation finds no video track in the file")?;
            Ok(Self { asset, track, reader: None, output: None, deep })
        }
    }

    /// Starts reading again from `at` seconds.
    fn seek(&mut self, at: f64) -> Result<(), String> {
        if let Some(r) = self.reader.take() {
            // SAFETY: a plain message to a reader of ours.
            let () = unsafe { msg_send![&*r, cancelReading] };
        }
        self.output = None;
        let format = NSNumber::new_u32(if self.deep { P010 } else { NV12 });
        let surface = NSDictionary::<NSString, AnyObject>::new();
        let metal = NSNumber::new_bool(true);
        // SAFETY: CoreVideo's keys are constant strings; then plain messages to AVFoundation's objects.
        unsafe {
            let keys = [
                kCVPixelBufferPixelFormatTypeKey,
                kCVPixelBufferIOSurfacePropertiesKey,
                kCVPixelBufferMetalCompatibilityKey,
            ];
            let values: [&AnyObject; 3] = [&format, &surface, &metal];
            let settings = NSDictionary::from_slices(&keys, &values);
            let error: *mut *mut AnyObject = std::ptr::null_mut();
            let reader: Option<Retained<AnyObject>> =
                msg_send![class(c"AVAssetReader")?, assetReaderWithAsset: &*self.asset, error: error];
            let reader = reader.ok_or("AVFoundation makes no reader for the file")?;
            let range =
                CmTimeRange { start: CMTimeMakeWithSeconds(at.max(0.0), 600), duration: kCMTimePositiveInfinity };
            let () = msg_send![&*reader, setTimeRange: range];
            let output: Option<Retained<AnyObject>> = msg_send![
                class(c"AVAssetReaderTrackOutput")?,
                assetReaderTrackOutputWithTrack: &*self.track,
                outputSettings: &*settings
            ];
            let output = output.ok_or("AVFoundation makes no output for the track")?;
            let () = msg_send![&*output, setAlwaysCopiesSampleData: false];
            let fits: bool = msg_send![&*reader, canAddOutput: &*output];
            if !fits {
                return Err("AVFoundation will not decode the track to IOSurfaces".into());
            }
            let () = msg_send![&*reader, addOutput: &*output];
            let started: bool = msg_send![&*reader, startReading];
            if !started {
                return Err("AVFoundation does not start reading the file".into());
            }
            self.reader = Some(reader);
            self.output = Some(output);
        }
        Ok(())
    }

    /// The next picture and its time in seconds; none at the end.
    fn next(&self) -> Result<Option<(f64, Sample)>, String> {
        let (Some(reader), Some(output)) = (&self.reader, &self.output) else { return Ok(None) };
        // SAFETY: plain messages; the sample comes with a reference that `Sample` gives back.
        unsafe {
            let raw: *mut SampleBuffer = msg_send![&**output, copyNextSampleBuffer];
            if raw.is_null() {
                let status: isize = msg_send![&**reader, status];
                return if status == READING || status == COMPLETED {
                    Ok(None)
                } else {
                    Err("AVFoundation failed reading the file".into())
                };
            }
            let sample = Sample(raw);
            Ok(Some((CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(raw)), sample)))
        }
    }
}

/// The IOSurface behind a decoded sample, when the decoder left the picture in one.
fn surface_of(sample: &Sample) -> Option<NonNull<c_void>> {
    // SAFETY: the sample is alive; both calls only read it.
    unsafe {
        let image = CMSampleBufferGetImageBuffer(sample.0);
        NonNull::new(if image.is_null() { image } else { CVPixelBufferGetIOSurface(image) })
    }
}

/// Plays `file` decoded by AVFoundation into IOSurfaces the renderer reads; an error before or while playing (a
/// file it does not open, a codec it does not decode) leaves the rest of the video to FFmpeg.
pub fn play(
    link: &Link,
    (file, round, codec): (&Path, u64, &str),
    (w, h): (u32, u32),
    described: Described,
    deep: bool,
) -> Result<(), String> {
    let mut reader = Reader::open(file, deep)?;
    let (_, target) = wanted(link, round);
    reader.seek(target)?;
    let mut last = f64::NEG_INFINITY;
    let mut told = false;
    loop {
        let (stop, now) = wanted(link, round);
        if stop {
            return Ok(());
        }
        if last.is_finite() && (now < last - JUMP || now > last + CATCH) {
            reader.seek(now)?;
            last = f64::NEG_INFINITY;
            continue;
        }
        let Some((pts, sample)) = reader.next()? else {
            // Past its end: the last frame stays until the song jumps back or the thread is let go.
            let held = if last.is_finite() { last } else { now };
            loop {
                let (stop, now) = wanted(link, round);
                if stop {
                    return Ok(());
                }
                if now < held - JUMP {
                    reader.seek(now)?;
                    last = f64::NEG_INFINITY;
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            continue;
        };
        if pts < now - LATE {
            last = pts;
            continue;
        }
        if !wait_for(link, round, pts, last) {
            last = f64::NEG_INFINITY;
            let (stop, now) = wanted(link, round);
            if !stop {
                reader.seek(now)?;
            }
            continue;
        }
        last = pts;
        if !sugar_ui::takes_hardware_frames() {
            return Err("the renderer cannot read the decoder's IOSurfaces".into());
        }
        let buffer = surface_of(&sample).ok_or("the decoder gives its pictures in memory, not in IOSurfaces")?;
        let hold = Arc::new(sample);
        hand(link, |f| {
            (f.width, f.height, f.sample, f.low) = (w, h, if deep { 2 } else { 1 }, false);
            f.luma.clear();
            f.chroma.clear();
            f.colours = described;
            f.bars = [0.0; 4];
            f.hardware =
                Some(sugar_ui::HardwareFrame { buffer, key: 0, deep, size: (w, h), origin: (0, 0), hold, look: None });
            Ok(())
        })?;
        if !told {
            told = true;
            lock(link).running = true;
            crate::log::note(&format!(
                "video: decoding {codec} {w}x{h} in hardware, zero-copy (VideoToolbox, IOSurface)"
            ));
        }
    }
}
