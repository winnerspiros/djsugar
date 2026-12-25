//! Windows' own decoder: Media Foundation reads the file and decodes it on the graphics card into D3D11 textures,
//! each copied on the card into one of a few shared textures that the renderer reads in place through Vulkan.

use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sugar_ui::hdr::Described;
use windows::Win32::Foundation::{CloseHandle, E_FAIL, HANDLE, HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11Multithread, ID3D11Query, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter, IDXGIFactory4,
    IDXGIResource1,
};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFSourceReader, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_D3D_MANAGER,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_VERSION,
    MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video,
    MFSTARTUP_NOSOCKET, MFShutdown, MFStartup, MFVideoFormat_NV12, MFVideoFormat_P010,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR};

use super::{CATCH, JUMP, LATE, Link, hand, lock, wait_for, wanted};

/// Shared textures a decoder copies into: one shown, one on its way, and room for the renderer's frames in flight.
const POOL: usize = 4;

/// Each shared texture's key for the renderer, never used twice in a run.
static KEYS: AtomicU64 = AtomicU64::new(1);

/// A shared texture's NT handle, closed once the last frame showing it is let go.
struct Shared(usize);

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `CreateSharedHandle` and is closed only here.
        let _ = unsafe { CloseHandle(HANDLE(self.0 as *mut _)) };
    }
}

struct Slot {
    texture: ID3D11Texture2D,
    shared: Arc<Shared>,
    key: u64,
}

/// A file opened for decoding on the renderer's graphics card.
struct Reader {
    reader: IMFSourceReader,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    done: ID3D11Query,
    slots: Vec<Slot>,
    _manager: IMFDXGIDeviceManager,
}

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: pairs the `MFStartup` in `open`.
        let _ = unsafe { MFShutdown() };
    }
}

fn err(why: windows::core::Error) -> String {
    format!("Media Foundation: {why}")
}

/// The D3D11 device on the adapter the renderer draws with, which its textures must be on to be read there.
fn device() -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let luid = sugar_ui::adapter_luid().ok_or(windows::core::Error::from(E_FAIL))?;
    let luid = LUID {
        LowPart: u32::from_le_bytes([luid[0], luid[1], luid[2], luid[3]]),
        HighPart: i32::from_le_bytes([luid[4], luid[5], luid[6], luid[7]]),
    };
    // SAFETY: plain COM calls with out-pointers into locals.
    unsafe {
        let adapter: IDXGIAdapter = CreateDXGIFactory1::<IDXGIFactory4>()?.EnumAdapterByLuid(luid)?;
        let (mut device, mut context) = (None, None);
        let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (device, context) = device.zip(context).ok_or(windows::core::Error::from(E_FAIL))?;
        // Media Foundation's decoder and this thread's copies share the device.
        let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        Ok((device, context))
    }
}

fn open(file: &Path, deep: bool) -> windows::core::Result<Reader> {
    // SAFETY: COM and Media Foundation set up for this thread, then plain calls on the objects they hand back.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)?;
        let (device, context) = device()?;
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or(windows::core::Error::from(E_FAIL))?;
        manager.ResetDevice(&device, token)?;
        let mut attributes: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attributes, 2)?;
        let attributes = attributes.ok_or(windows::core::Error::from(E_FAIL))?;
        attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(file.as_os_str()), &attributes)?;
        let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(video, true)?;
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, if deep { &MFVideoFormat_P010 } else { &MFVideoFormat_NV12 })?;
        reader.SetCurrentMediaType(video, None, &kind)?;
        let mut done = None;
        device.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut done))?;
        let done = done.ok_or(windows::core::Error::from(E_FAIL))?;
        Ok(Reader { reader, device, context, done, slots: Vec::new(), _manager: manager })
    }
}

impl Reader {
    fn seek(&self, at: f64) -> Result<(), String> {
        let at = PROPVARIANT::from((at.max(0.0) * 1e7) as i64);
        // SAFETY: a plain call with a time in 100 ns units.
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &at) }.map_err(err)
    }

    /// The next picture and its time in seconds; none at the end.
    fn next(&self) -> Result<Option<(f64, ID3D11Texture2D, u32)>, String> {
        let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
        let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        loop {
            // SAFETY: out-pointers into locals.
            unsafe { self.reader.ReadSample(video, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample)) }
                .map_err(err)?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err("Media Foundation: the stream failed".into());
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            let Some(s) = sample.take() else { continue };
            // SAFETY: plain calls on the sample the reader handed over.
            let dxgi = unsafe { s.GetBufferByIndex(0) }.map_err(err)?.cast::<IMFDXGIBuffer>();
            let dxgi = dxgi.map_err(|_| "the decoder gives its pictures in memory, not on the graphics card")?;
            let mut raw = std::ptr::null_mut();
            // SAFETY: asks for the texture behind the buffer, which comes with a reference of its own.
            unsafe { dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw) }.map_err(err)?;
            // SAFETY: `raw` is an `ID3D11Texture2D` just referenced for us.
            let texture = unsafe { ID3D11Texture2D::from_raw(raw) };
            // SAFETY: a plain call.
            let index = unsafe { dxgi.GetSubresourceIndex() }.map_err(err)?;
            return Ok(Some((time as f64 / 1e7, texture, index)));
        }
    }

    /// Makes the shared textures the pictures are copied into, of the decoded ones' format.
    fn make_slots(&mut self, from: &ID3D11Texture2D, (w, h): (u32, u32)) -> windows::core::Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: plain calls; the handle is owned by `Shared`.
        unsafe {
            from.GetDesc(&mut desc);
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32,
            };
            for _ in 0..POOL {
                let mut texture = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut texture))?;
                let texture = texture.ok_or(windows::core::Error::from(E_FAIL))?;
                let access = DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0;
                let handle = texture.cast::<IDXGIResource1>()?.CreateSharedHandle(None, access, PCWSTR::null())?;
                let shared = Arc::new(Shared(handle.0 as usize));
                self.slots.push(Slot { texture, shared, key: KEYS.fetch_add(1, Ordering::Relaxed) });
            }
        }
        Ok(())
    }

    /// Copies `texture`'s picture into a free shared texture and waits until the card has done it.
    fn copy(&mut self, texture: &ID3D11Texture2D, index: u32, (w, h): (u32, u32)) -> Result<Option<usize>, String> {
        if self.slots.is_empty() {
            self.make_slots(texture, (w, h)).map_err(err)?;
        }
        // A texture is free once no frame the renderer may still draw holds it.
        let Some(n) = self.slots.iter().position(|s| Arc::strong_count(&s.shared) == 1) else { return Ok(None) };
        let area = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
        // SAFETY: plain calls on this device's objects; the source is the decoder's texture it handed over.
        unsafe {
            self.context.CopySubresourceRegion(&self.slots[n].texture, 0, 0, 0, 0, texture, index, Some(&area));
            self.context.End(&self.done);
            self.context.Flush();
        }
        let since = Instant::now();
        loop {
            let mut done = BOOL(0);
            let size = std::mem::size_of::<BOOL>() as u32;
            // SAFETY: an event query writes one BOOL, once it has passed.
            let asked = unsafe { self.context.GetData(&self.done, Some((&raw mut done).cast()), size, 0) };
            if asked.is_ok() && done.as_bool() {
                return Ok(Some(n));
            }
            if since.elapsed() > Duration::from_millis(200) {
                return Err("the graphics card did not copy a picture within 200 ms".into());
            }
            std::thread::sleep(Duration::from_micros(250));
        }
    }
}

/// Plays `file` decoded by Media Foundation into textures the renderer reads in place; an error before or while
/// playing (no hardware decoder, frames not on the card) leaves the rest of the video to FFmpeg.
pub fn play(
    link: &Link,
    (file, round, codec): (&Path, u64, &str),
    (w, h): (u32, u32),
    described: Described,
    deep: bool,
) -> Result<(), String> {
    let mut reader = open(file, deep).map_err(err)?;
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
        let Some((pts, texture, index)) = reader.next()? else {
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
            return Err("the renderer cannot import the decoder's textures".into());
        }
        let Some(n) = reader.copy(&texture, index, (w, h))? else { continue };
        drop(texture);
        let slot = &reader.slots[n];
        let buffer = NonNull::new(slot.shared.0 as *mut std::ffi::c_void).ok_or("no shared handle")?;
        let (key, hold) = (slot.key, slot.shared.clone());
        hand(link, |f| {
            (f.width, f.height, f.sample, f.low) = (w, h, if deep { 2 } else { 1 }, false);
            f.luma.clear();
            f.chroma.clear();
            f.colours = described;
            f.bars = [0.0; 4];
            f.hardware =
                Some(sugar_ui::HardwareFrame { buffer, key, deep, size: (w, h), origin: (0, 0), hold, look: None });
            Ok(())
        })?;
        if !told {
            told = true;
            lock(link).running = true;
            crate::log::note(&format!(
                "video: decoding {codec} {w}x{h} in hardware, zero-copy (Media Foundation, D3D11)"
            ));
        }
    }
}
