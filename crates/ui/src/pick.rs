//! The renderer picked for a window: Blade on Vulkan or Metal, or wgpu on DirectX 12, Vulkan, Metal or OpenGL,
//! as the settings ask, falling to the next when one cannot start so a bad driver never leaves the screen black.

use std::fmt;
use std::path::Path;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

#[cfg(feature = "blade")]
use crate::blade;
use crate::frame::{GpuWork, Pixels, Spent, Work};
use crate::paint::{Change, Painter};
#[cfg(feature = "wgpu")]
use crate::render;

/// A renderer to ask for, by the setting's place in [`BACKENDS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// The device's own: Blade on Vulkan or Metal, then wgpu's, then OpenGL.
    Auto,
    Vulkan,
    Metal,
    Dx12,
    Gl,
}

/// How frames meet the screen's refresh, by the setting's place in [`SYNCS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vsync {
    /// The device's own: the newest frame at each refresh, never torn.
    Auto,
    /// Every frame waits its refresh (FIFO).
    On,
    /// Waits its refresh, but a late frame shows at once, torn (FIFO relaxed).
    Adaptive,
    /// The newest frame at each refresh, never torn (mailbox, else FIFO latest ready).
    Fast,
    /// Shown at once, torn (immediate).
    Off,
    /// The newest frame, started as late as the refresh allows so input is read just before it is drawn.
    LowLatency,
}

#[cfg(target_os = "android")]
pub const BACKENDS: [(Backend, &str); 3] =
    [(Backend::Auto, "Auto"), (Backend::Vulkan, "Vulkan"), (Backend::Gl, "OpenGL ES")];
#[cfg(windows)]
pub const BACKENDS: [(Backend, &str); 4] =
    [(Backend::Auto, "Auto"), (Backend::Vulkan, "Vulkan"), (Backend::Dx12, "DirectX 12"), (Backend::Gl, "OpenGL")];
#[cfg(target_vendor = "apple")]
pub const BACKENDS: [(Backend, &str); 2] = [(Backend::Auto, "Auto"), (Backend::Metal, "Metal")];
#[cfg(not(any(target_os = "android", windows, target_vendor = "apple")))]
pub const BACKENDS: [(Backend, &str); 3] =
    [(Backend::Auto, "Auto"), (Backend::Vulkan, "Vulkan"), (Backend::Gl, "OpenGL")];

/// Phones never tear: Android's loader offers no immediate presenting, nor iOS's.
#[cfg(any(target_os = "android", target_os = "ios"))]
pub const SYNCS: [(Vsync, &str); 5] = [
    (Vsync::Auto, "Auto"),
    (Vsync::On, "On"),
    (Vsync::Adaptive, "Adaptive"),
    (Vsync::Fast, "Fast"),
    (Vsync::LowLatency, "Low latency"),
];
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub const SYNCS: [(Vsync, &str); 6] = [
    (Vsync::Auto, "Auto"),
    (Vsync::On, "On"),
    (Vsync::Adaptive, "Adaptive"),
    (Vsync::Fast, "Fast"),
    (Vsync::Off, "Off"),
    (Vsync::LowLatency, "Low latency"),
];

/// One way to draw: a library, and for wgpu the driver it drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    #[cfg(feature = "blade")]
    Blade,
    #[cfg(feature = "wgpu")]
    Wgpu(wgpu::Backends),
}

impl fmt::Display for Way {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            #[cfg(feature = "blade")]
            Self::Blade => f.write_str(if cfg!(target_vendor = "apple") { "Metal (Blade)" } else { "Vulkan (Blade)" }),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(b) => {
                let name = match *b {
                    wgpu::Backends::DX12 => "DirectX 12",
                    wgpu::Backends::GL => "OpenGL",
                    wgpu::Backends::METAL => "Metal",
                    _ => "Vulkan",
                };
                write!(f, "{name} (wgpu)")
            }
        }
    }
}

/// The ways to try for `backend`, the asked one first, then the device's own in turn.
fn ways(backend: Backend) -> Vec<Way> {
    let asked = match backend {
        Backend::Auto => None,
        #[cfg(feature = "blade")]
        Backend::Vulkan if !cfg!(target_vendor = "apple") => Some(Way::Blade),
        #[cfg(feature = "blade")]
        Backend::Metal if cfg!(target_vendor = "apple") => Some(Way::Blade),
        #[cfg(feature = "wgpu")]
        Backend::Vulkan => Some(Way::Wgpu(wgpu::Backends::VULKAN)),
        #[cfg(feature = "wgpu")]
        Backend::Metal => Some(Way::Wgpu(wgpu::Backends::METAL)),
        #[cfg(feature = "wgpu")]
        Backend::Dx12 => Some(Way::Wgpu(wgpu::Backends::DX12)),
        #[cfg(feature = "wgpu")]
        Backend::Gl => Some(Way::Wgpu(wgpu::Backends::GL)),
        #[cfg(not(feature = "wgpu"))]
        _ => None,
    };
    let own = [
        #[cfg(feature = "blade")]
        Way::Blade,
        #[cfg(all(feature = "wgpu", windows))]
        Way::Wgpu(wgpu::Backends::DX12),
        #[cfg(all(feature = "wgpu", target_vendor = "apple"))]
        Way::Wgpu(wgpu::Backends::METAL),
        #[cfg(all(feature = "wgpu", not(target_vendor = "apple")))]
        Way::Wgpu(wgpu::Backends::VULKAN),
        #[cfg(all(feature = "wgpu", not(target_vendor = "apple")))]
        Way::Wgpu(wgpu::Backends::GL),
    ];
    let mut v: Vec<Way> = asked.into_iter().collect();
    v.extend(own.into_iter().filter(|w| Some(*w) != asked));
    v
}

#[derive(Debug)]
pub enum RendererError {
    #[cfg(feature = "blade")]
    Blade(blade::RendererError),
    #[cfg(feature = "wgpu")]
    Wgpu(render::RendererError),
    /// A renderer that cannot take a new window: it is made anew.
    Window,
}

impl fmt::Display for RendererError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            #[cfg(feature = "blade")]
            Self::Blade(e) => e.fmt(f),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(e) => e.fmt(f),
            Self::Window => f.write_str("this renderer lets its window go with the GPU"),
        }
    }
}

impl std::error::Error for RendererError {}

/// The GPU, asked for before there is a window to draw in, so the two can be made side by side.
#[derive(Debug)]
pub enum Early {
    #[cfg(feature = "blade")]
    Blade(Box<blade::Early>),
    #[cfg(feature = "wgpu")]
    Wgpu(render::Early, wgpu::Backends),
}

impl Early {
    /// Blade's GPU, when that is what was asked for early.
    #[cfg(feature = "blade")]
    fn blade(self) -> Option<blade::Early> {
        match self {
            Self::Blade(e) => Some(*e),
            #[cfg(feature = "wgpu")]
            Self::Wgpu(..) => None,
        }
    }

    /// wgpu's GPU, when that is what was asked for early.
    #[cfg(feature = "wgpu")]
    fn wgpu(self) -> Option<render::Early> {
        match self {
            Self::Wgpu(e, _) => Some(e),
            #[cfg(feature = "blade")]
            Self::Blade(_) => None,
        }
    }

    /// The GPU of the first way `backend` is drawn.
    pub fn new(backend: Backend) -> Result<Self, RendererError> {
        match ways(backend)[0] {
            #[cfg(feature = "blade")]
            Way::Blade => blade::Early::new().map(|e| Self::Blade(Box::new(e))).map_err(RendererError::Blade),
            #[cfg(feature = "wgpu")]
            Way::Wgpu(b) => render::Early::new(b).map(|e| Self::Wgpu(e, b)).map_err(RendererError::Wgpu),
        }
    }

    fn way(&self) -> Way {
        match self {
            #[cfg(feature = "blade")]
            Self::Blade(_) => Way::Blade,
            #[cfg(feature = "wgpu")]
            Self::Wgpu(_, b) => Way::Wgpu(*b),
        }
    }
}

enum Inner<'w> {
    #[cfg(feature = "blade")]
    Blade(Box<blade::Renderer<'w>>),
    #[cfg(feature = "wgpu")]
    Wgpu(Box<render::Renderer<'w>>),
}

/// The same call on whichever renderer draws.
macro_rules! each {
    ($inner:expr, $r:ident => $e:expr) => {
        match $inner {
            #[cfg(feature = "blade")]
            Inner::Blade($r) => $e,
            #[cfg(feature = "wgpu")]
            Inner::Wgpu($r) => $e,
        }
    };
}

pub struct Renderer<'w> {
    inner: Inner<'w>,
    vsync: Vsync,
    /// The renderer and graphics card drawing, and why they were picked, for a log.
    pub about: String,
}

impl fmt::Debug for Renderer<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Renderer").field("about", &self.about).field("vsync", &self.vsync).finish_non_exhaustive()
    }
}

impl<'w> Renderer<'w> {
    /// A renderer onto a window, drawn the way `backend` asks, else the next way that starts. `kept` is a folder
    /// for the compiled pipelines, so a later start need not compile them again.
    pub fn new<W>(
        window: W,
        width: u32,
        height: u32,
        kept: Option<&Path>,
        early: Option<Early>,
        backend: Backend,
        vsync: Vsync,
    ) -> Result<Self, RendererError>
    where
        W: HasWindowHandle + HasDisplayHandle + Clone + Send + Sync + 'w,
    {
        let mut early = early;
        let mut failed = Vec::new();
        let mut last = RendererError::Window;
        for way in ways(backend) {
            let made = Self::start(way, window.clone(), width, height, kept, &mut early, vsync);
            match made {
                Ok(inner) => {
                    let why = match (backend, failed.is_empty()) {
                        (Backend::Auto, true) => "the device's own".to_owned(),
                        (_, true) => "as set".to_owned(),
                        (_, false) => format!("after {}", failed.join(", ")),
                    };
                    let mut r = Self { inner, vsync: Vsync::Auto, about: String::new() };
                    r.about = format!("{way}, {why}, V-Sync {vsync:?}: {}", each!(&r.inner, r => &r.about));
                    log::info!("Drawn by {}", r.about);
                    r.vsync = vsync;
                    return Ok(r);
                }
                Err(e) => {
                    log::warn!("{way} could not start: {e}");
                    failed.push(format!("{way} failed ({e})"));
                    last = e;
                }
            }
        }
        Err(last)
    }

    fn start<W>(
        way: Way,
        window: W,
        width: u32,
        height: u32,
        kept: Option<&Path>,
        early: &mut Option<Early>,
        vsync: Vsync,
    ) -> Result<Inner<'w>, RendererError>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'w,
    {
        let early = early.take_if(|e| e.way() == way);
        match way {
            #[cfg(feature = "blade")]
            Way::Blade => {
                let early = early.and_then(Early::blade);
                let mut r = blade::Renderer::new(window, width, height, kept, early).map_err(RendererError::Blade)?;
                if vsync != Vsync::Auto {
                    r.set_display_sync(display_sync(vsync));
                }
                Ok(Inner::Blade(Box::new(r)))
            }
            #[cfg(feature = "wgpu")]
            Way::Wgpu(b) => {
                let early = early.and_then(Early::wgpu);
                let r = render::Renderer::new(window, width, height, kept, early, b, present_mode(vsync))
                    .map_err(RendererError::Wgpu)?;
                Ok(Inner::Wgpu(Box::new(r)))
            }
        }
    }

    /// A renderer drawing into memory, for tests and pictures: Blade's, else wgpu's where Blade finds no GPU.
    pub fn offscreen(width: u32, height: u32) -> Result<Renderer<'static>, RendererError> {
        #[cfg(feature = "wgpu")]
        let wgpu = || render::Renderer::offscreen(width, height).map(|r| Inner::Wgpu(Box::new(r)));
        #[cfg(feature = "blade")]
        let made = blade::Renderer::offscreen(width, height).map(|r| Inner::Blade(Box::new(r)));
        #[cfg(all(feature = "blade", feature = "wgpu"))]
        let made = made.or_else(|_| wgpu().map_err(RendererError::Wgpu));
        #[cfg(all(feature = "blade", not(feature = "wgpu")))]
        let made = made.map_err(RendererError::Blade);
        #[cfg(not(feature = "blade"))]
        let made = wgpu().map_err(RendererError::Wgpu);
        let inner = made?;
        let about = each!(&inner, r => r.about.clone());
        Ok(Renderer { inner, vsync: Vsync::Auto, about })
    }

    /// Lets go of the window, which the system takes back while the app is hidden. Blade keeps the GPU and all
    /// made with it for the window given back; wgpu's surface cannot outlive its window, so it is let go.
    pub fn lose_window(self) -> Option<Self> {
        match self.inner {
            #[cfg(feature = "blade")]
            Inner::Blade(mut r) => {
                r.lose_window();
                Some(Self { inner: Inner::Blade(r), vsync: self.vsync, about: self.about })
            }
            #[cfg(feature = "wgpu")]
            Inner::Wgpu(_) => None,
        }
    }

    /// Draws on `window`, given back after [`Self::lose_window`].
    pub fn take_window(
        &mut self,
        window: impl HasWindowHandle + HasDisplayHandle + 'w,
        width: u32,
        height: u32,
    ) -> Result<(), RendererError> {
        match &mut self.inner {
            #[cfg(feature = "blade")]
            Inner::Blade(r) => r.take_window(window, width, height).map_err(RendererError::Blade),
            #[cfg(feature = "wgpu")]
            Inner::Wgpu(_) => {
                drop((window, width, height));
                Err(RendererError::Window)
            }
        }
    }

    /// Presents as `vsync` from the next frame on.
    pub fn set_vsync(&mut self, vsync: Vsync) {
        if vsync == self.vsync {
            return;
        }
        self.vsync = vsync;
        match &mut self.inner {
            #[cfg(feature = "blade")]
            Inner::Blade(r) => r.set_display_sync(display_sync(vsync)),
            #[cfg(feature = "wgpu")]
            Inner::Wgpu(r) => r.set_present(present_mode(vsync)),
        }
    }

    /// Whether frames are started as late as the refresh allows, the app timing them to the screen's deadline.
    pub fn just_in_time(&self) -> bool {
        self.vsync == Vsync::LowLatency
    }

    pub fn paced_by_app(&self) -> bool {
        each!(&self.inner, r => r.paced_by_app())
    }

    pub fn gpu_megabytes(&self) -> [(&'static str, u64); 5] {
        each!(&self.inner, r => r.gpu_megabytes())
    }

    pub fn gpu_pool(&self) -> Option<(u64, u64)> {
        each!(&self.inner, r => r.gpu_pool())
    }

    pub fn size(&self) -> (u32, u32) {
        each!(&self.inner, r => r.size())
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        each!(&mut self.inner, r => r.resize(width, height));
    }

    pub fn render(&mut self, painter: &mut Painter, clear: u32) -> Spent {
        each!(&mut self.inner, r => r.render(painter, clear))
    }

    pub fn timed(&mut self, on: bool) {
        each!(&mut self.inner, r => r.timed(on));
    }

    pub fn refresh(&mut self, hz: f32) {
        each!(&mut self.inner, r => r.refresh(hz));
    }

    pub fn shrink_pictures(&mut self, times: u32) {
        each!(&mut self.inner, r => r.shrink_pictures(times));
    }

    /// Has the music's pictures lit at `tier` from the next frame on, as far as the GPU can.
    pub fn light(&mut self, tier: crate::Tier) {
        each!(&mut self.inner, r => r.light(tier));
    }

    pub fn notes(&mut self) -> Vec<String> {
        each!(&mut self.inner, r => r.notes())
    }

    pub fn what_changed(&mut self) -> Option<Change> {
        each!(&mut self.inner, r => r.what_changed())
    }

    pub fn work(&mut self) -> Work {
        each!(&mut self.inner, r => r.work())
    }

    pub fn kept(&mut self) -> [u32; 5] {
        each!(&mut self.inner, r => r.kept())
    }

    pub fn gpu_work(&mut self) -> Option<GpuWork> {
        each!(&mut self.inner, r => r.gpu_work())
    }

    pub fn read(&self, sink: impl FnOnce(Pixels<'_>)) {
        each!(&self.inner, r => r.read(sink));
    }
}

/// Blade's presenting for `vsync`. Blade has no FIFO relaxed, so Adaptive waits each refresh.
#[cfg(feature = "blade")]
fn display_sync(vsync: Vsync) -> blade_graphics::DisplaySync {
    use blade_graphics::DisplaySync as D;
    let phone = cfg!(any(target_os = "android", target_os = "ios"));
    match vsync {
        Vsync::Auto => blade::display_sync(phone, std::env::var("DJSUGAR_PRESENT").ok().as_deref()).0,
        Vsync::On | Vsync::Adaptive => D::Block,
        Vsync::Fast | Vsync::LowLatency if phone => D::Latest,
        Vsync::Fast | Vsync::LowLatency => D::Recent,
        Vsync::Off => D::Tear,
    }
}

/// wgpu's presenting for `vsync`, `None` for the device's own.
#[cfg(feature = "wgpu")]
fn present_mode(vsync: Vsync) -> Option<wgpu::PresentMode> {
    use wgpu::PresentMode as P;
    match vsync {
        Vsync::Auto => None,
        Vsync::On => Some(P::Fifo),
        Vsync::Adaptive => Some(P::FifoRelaxed),
        Vsync::Fast | Vsync::LowLatency => Some(P::Mailbox),
        Vsync::Off => Some(P::Immediate),
    }
}
