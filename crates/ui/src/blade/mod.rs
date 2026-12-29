//! The renderer on Blade: the same frames as the wgpu one, from the same shaders and painted shapes, with one
//! command encoder a frame and the GPU's resources bound by name.

mod damage;
mod film;
mod glass;
mod glow;
#[cfg(any(target_os = "android", target_os = "windows"))]
mod hardware;
mod shader;
mod turn;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use blade_graphics as gpu;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::frame::{
    GpuWork, Pixels, Spent, Work, changed, mix, scenes_together, small_rect, srgb_to_linear, why_drawn,
};
use crate::light::{Lit, Tier};
use crate::paint::{Change, Class, runs};
use crate::pictures::{CELL, SIDE};
use crate::scenes::{Make, Scenes};
use crate::text::ATLAS;
use crate::wave::{Place, ROW, SLOTS, extent};
use crate::{Glyph, Painter, Pic, Quad};
use damage::{Damage, glyph_bounds, pane_bounds, pic_bounds, quad_bounds};
use turn::Turn;

/// Frames the CPU may write while the GPU draws the one before.
const FRAMES: usize = 2;

/// While timed, the GPU's clock is read on one frame in this many: a few a second, enough for the summary.
const TIME_EVERY: u64 = 31;
const OFFSCREEN_FORMAT: gpu::TextureFormat = gpu::TextureFormat::Bgra8UnormSrgb;
/// The tallest texture asked for: every Vulkan and Metal GPU the app runs on takes at least this.
const MOST: u32 = 8192;
/// How long a frame waits for the screen to hand it a picture before it is skipped.
const ACQUIRE_NS: u64 = 1_000_000_000;
const PIPELINES: &str = "blade.pipelines";

#[derive(Debug)]
pub enum RendererError {
    Gpu(gpu::NotSupportedError),
    Unsupported,
}

impl fmt::Display for RendererError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gpu(e) => write!(f, "gpu: {e}"),
            Self::Unsupported => f.write_str("the window surface is not supported by the GPU"),
        }
    }
}

impl std::error::Error for RendererError {}

/// What a window is to Blade.
trait Window: HasWindowHandle + HasDisplayHandle {}
impl<T: HasWindowHandle + HasDisplayHandle> Window for T {}

/// The GPU, asked for before there is a window to draw in, so the two can be made side by side.
pub struct Early {
    context: gpu::Context,
    cache: Option<PathBuf>,
}

impl fmt::Debug for Early {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Early").field("device", &self.context.device_information()).finish_non_exhaustive()
    }
}

impl Early {
    pub fn new() -> Result<Self, RendererError> {
        Ok(Self { context: context(Vec::new())?, cache: None })
    }
}

fn context(pipeline_cache: Vec<u8>) -> Result<gpu::Context, RendererError> {
    // Blade panics when timing is asked of a device without it (a Mac VM), and tells only once made: made
    // without first, then again with it where the device has it.
    let desc = gpu::ContextDesc { presentation: true, pipeline_cache: pipeline_cache.clone(), ..Default::default() };
    let first = init(desc)?;
    if !first.capabilities().timing {
        return Ok(first);
    }
    drop(first);
    init(gpu::ContextDesc { presentation: true, timing: true, pipeline_cache, ..Default::default() })
}

fn init(desc: gpu::ContextDesc) -> Result<gpu::Context, RendererError> {
    #[allow(unsafe_code, reason = "Blade asks that the context outlive what is made with it")]
    // SAFETY: the context is kept in an Arc by every renderer and pipeline maker that uses it.
    let context = unsafe { gpu::Context::init(desc) };
    context.map_err(RendererError::Gpu)
}

/// The shapes' bindings, by the names the shaders give them.
#[derive(Clone, Copy, Debug)]
struct Globals {
    viewport: [f32; 4],
    atlas: gpu::TextureView,
    pictures: gpu::TextureView,
    colours: gpu::TextureView,
    hazes: gpu::TextureView,
    linear_sampler: gpu::Sampler,
    sizes: [[f32; 4]; 4],
    waves: gpu::TextureView,
    places: [Place; SLOTS],
}

impl gpu::ShaderData for Globals {
    fn layout() -> gpu::ShaderDataLayout {
        let plain = |size: usize| gpu::ShaderBinding::Plain { size: size as u32 };
        gpu::ShaderDataLayout {
            bindings: vec![
                ("viewport", plain(size_of::<[f32; 4]>())),
                ("atlas", gpu::ShaderBinding::Texture),
                ("pictures", gpu::ShaderBinding::Texture),
                ("colours", gpu::ShaderBinding::Texture),
                ("hazes", gpu::ShaderBinding::Texture),
                ("linear_sampler", gpu::ShaderBinding::Sampler),
                ("sizes", plain(size_of::<[[f32; 4]; 4]>())),
                ("waves", gpu::ShaderBinding::Texture),
                ("places", plain(size_of::<[Place; SLOTS]>())),
            ],
        }
    }

    fn fill(&self, mut ctx: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.viewport.bind_to(&mut ctx, 0);
        self.atlas.bind_to(&mut ctx, 1);
        self.pictures.bind_to(&mut ctx, 2);
        self.colours.bind_to(&mut ctx, 3);
        self.hazes.bind_to(&mut ctx, 4);
        self.linear_sampler.bind_to(&mut ctx, 5);
        self.sizes.bind_to(&mut ctx, 6);
        self.waves.bind_to(&mut ctx, 7);
        self.places.bind_to(&mut ctx, 8);
    }
}

fn attribute(name: &'static str, offset: usize, format: gpu::VertexFormat) -> (&'static str, gpu::VertexAttribute) {
    (name, gpu::VertexAttribute { offset: offset as u32, format })
}

fn quad_layout() -> gpu::VertexLayout {
    use gpu::VertexFormat::{F32Vec4, U32};
    gpu::VertexLayout {
        attributes: vec![
            attribute("rect", 0, F32Vec4),
            attribute("shape", 16, F32Vec4),
            attribute("fill", 32, U32),
            attribute("stroke", 36, U32),
            attribute("fill2", 40, U32),
            attribute("arc", 44, U32),
        ],
        stride: size_of::<Quad>() as u32,
    }
}

fn glyph_layout() -> gpu::VertexLayout {
    use gpu::VertexFormat::{F32Vec2, I16Vec2Norm, U16Vec4, U32};
    gpu::VertexLayout {
        attributes: vec![
            attribute("pos", 0, F32Vec2),
            attribute("uv", 8, U16Vec4),
            attribute("colour", 16, U32),
            attribute("turn", 20, I16Vec2Norm),
        ],
        stride: size_of::<Glyph>() as u32,
    }
}

fn pic_layout() -> gpu::VertexLayout {
    use gpu::VertexFormat::{F32, F32Vec4, U16Vec4, U32, U32Vec2};
    gpu::VertexLayout {
        attributes: vec![
            attribute("rect", 0, F32Vec4),
            attribute("uv", 16, U16Vec4),
            attribute("radius", 24, F32),
            attribute("tint", 28, U32),
            attribute("vj", 32, U32Vec2),
        ],
        stride: size_of::<Pic>() as u32,
    }
}

/// A pipeline drawing instances of `vertex` as four-cornered strips, blended over what is drawn.
fn pipeline(
    context: &gpu::Context,
    shader: &gpu::Shader,
    (vertex, fs, constants): (&gpu::VertexLayout, &str, &gpu::PipelineConstants),
    format: gpu::TextureFormat,
) -> gpu::RenderPipeline {
    let none = gpu::PipelineConstants::default();
    context.create_render_pipeline(gpu::RenderPipelineDesc {
        name: fs,
        data_layouts: &[&<Globals as gpu::ShaderData>::layout()],
        vertex: gpu::ShaderFunction { shader, entry_point: "vs", constants: &none },
        vertex_fetches: &[gpu::VertexFetchState { layout: vertex, instanced: true }],
        primitive: gpu::PrimitiveState { topology: gpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
        depth_stencil: None,
        fragment: Some(gpu::ShaderFunction { shader, entry_point: fs, constants }),
        color_targets: &[gpu::ColorTargetState {
            format,
            blend: Some(gpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: gpu::ColorWrites::ALL,
        }],
        multisample_state: Default::default(),
    })
}

/// A pass that draws onto `view`, begun with `init`.
fn open<'e>(
    encoder: &'e mut gpu::CommandEncoder,
    name: &str,
    view: gpu::TextureView,
    init: gpu::InitOp,
) -> gpu::RenderCommandEncoder<'e> {
    let colors = [gpu::RenderTarget { view, init_op: init, finish_op: gpu::FinishOp::Store }];
    encoder.render(name, gpu::RenderTargetSet { colors: &colors, depth_stencil: None })
}

/// Draws `run` of the instances in `buffer` with `pipeline`.
fn instanced(
    pass: &mut gpu::RenderCommandEncoder<'_>,
    pipeline: &gpu::RenderPipeline,
    globals: &Globals,
    buffer: gpu::Buffer,
    run: std::ops::Range<u32>,
) {
    let mut pc = pass.with(pipeline);
    pc.bind(0, globals);
    pc.bind_vertex(0, buffer.into());
    pc.draw(0, 4, run.start, run.end - run.start);
}

fn shader(context: &gpu::Context, source: &str, input: &str) -> gpu::Shader {
    context.create_shader(gpu::ShaderDesc { source: &shader::by_name(source, input), naga_module: None })
}

/// Makes the quads' pipelines, on whichever thread, and writes out what the driver compiled.
struct Maker {
    context: Arc<gpu::Context>,
    shader: gpu::Shader,
    vertex: gpu::VertexLayout,
    format: gpu::TextureFormat,
    cache: Option<PathBuf>,
    /// Whether its pictures go to the half-float picture of light.rs, bloomed and tone mapped by their own passes.
    high: bool,
}

impl Maker {
    fn make(&self, fs: &str, look: Option<u32>) -> gpu::RenderPipeline {
        let mut constants: gpu::PipelineConstants =
            look.map(|n| ("LOOK".to_owned(), f64::from(n))).into_iter().collect();
        if self.high {
            constants.insert("HDR".to_owned(), 1.0);
        }
        pipeline(&self.context, &self.shader, (&self.vertex, fs, &constants), self.format)
    }
}

impl Make for Maker {
    type Pipeline = gpu::RenderPipeline;

    fn scene(&self, look: Option<u32>) -> gpu::RenderPipeline {
        self.make("fs_scene", look)
    }

    fn keep(&self) {
        if let Some(file) = &self.cache {
            let _ = std::fs::write(file, self.context.pipeline_cache_data());
        }
    }
}

/// Shapes of one kind in memory both sides see, one buffer for each frame in flight, each with what was last
/// written to it: a frame in which one shape moved writes that one alone.
#[derive(Debug, Default)]
struct Instances {
    slots: [Option<(gpu::Buffer, Vec<u8>)>; FRAMES],
    /// Each slot's frames in a row at under a quarter of its buffer, as `Staging::idle`.
    idle: [u32; FRAMES],
}

impl Instances {
    /// Writes what of `data` differs from what this slot held; gives the buffer, and the bytes written.
    fn send(&mut self, context: &gpu::Context, slot: usize, data: &[u8]) -> (gpu::Buffer, u64) {
        let (buffer, mut sent) = match self.slots[slot].take() {
            Some((b, sent)) if b.size() >= data.len() as u64 && self.idle[slot] < SHRINK => {
                let roomy = b.size() > (data.len() as u64 * 4).max(LEAST);
                self.idle[slot] = if roomy { self.idle[slot] + 1 } else { 0 };
                (b, sent)
            }
            old => {
                if let Some((b, _)) = old {
                    context.destroy_buffer(b);
                }
                self.idle[slot] = 0;
                let size = (data.len() as u64).max(LEAST).next_power_of_two();
                (
                    context.create_buffer(gpu::BufferDesc { name: "instances", size, memory: gpu::Memory::Shared }),
                    Vec::new(),
                )
            }
        };
        let mut written = 0;
        for run in changed(&sent, data) {
            written += run.len() as u64;
            #[allow(unsafe_code, reason = "a copy into memory the GPU reads")]
            // SAFETY: the buffer holds at least `data.len()` bytes, and the GPU is done with this slot's frame.
            unsafe {
                std::ptr::copy_nonoverlapping(data[run.clone()].as_ptr(), buffer.data().add(run.start), run.len())
            };
        }
        sent.clear();
        sent.extend_from_slice(data);
        self.slots[slot] = Some((buffer, sent));
        (buffer, written)
    }

    /// What the slot before `slot` was last sent: the frame before's shapes, as frames are drawn in turn.
    fn before(&self, slot: usize) -> &[u8] {
        self.slots[(slot + FRAMES - 1) % FRAMES].as_ref().map_or(&[], |s| &s.1)
    }

    fn destroy(&mut self, context: &gpu::Context) {
        for (buffer, _) in self.slots.iter_mut().filter_map(Option::take) {
            context.destroy_buffer(buffer);
        }
    }
}

/// Bytes on their way to textures, in memory the GPU copies from, one for each frame in flight.
#[derive(Debug, Default)]
struct Staging {
    buffer: Option<gpu::Buffer>,
    used: u64,
    copies: Vec<(gpu::BufferPiece, u32, gpu::TexturePiece, gpu::Extent)>,
    /// Bytes gathered before the frame's room is known, kept from frame to frame so none is allocated anew.
    held: Vec<u8>,
    parts: Vec<(std::ops::Range<usize>, u32, gpu::TexturePiece, gpu::Extent)>,
    /// Frames in a row that needed under a quarter of the buffer: at `SHRINK` it is made anew, smaller.
    idle: u32,
}

/// Frames a reused buffer may stay four times too big before it is made anew at the size needed: some ten seconds
/// of drawing, so a page that comes and goes keeps its room rather than trading buffers back and forth.
const SHRINK: u32 = 600;

/// The smallest buffer of shapes made, a few hundred: a page that starts with few needs no run of doublings.
const LEAST: u64 = 16 << 10;

impl Staging {
    /// Grows to hold `bytes` this frame, before any is put.
    fn reserve(&mut self, context: &gpu::Context, bytes: u64) {
        self.used = 0;
        self.copies.clear();
        let roomy = self.buffer.is_some_and(|b| b.size() > (bytes * 4).max(1 << 16));
        self.idle = if roomy { self.idle + 1 } else { 0 };
        if self.buffer.is_none_or(|b| b.size() < bytes) || self.idle >= SHRINK {
            self.idle = 0;
            if let Some(old) = self.buffer.take() {
                context.destroy_buffer(old);
            }
            let size = bytes.max(1 << 16).next_power_of_two();
            self.buffer =
                Some(context.create_buffer(gpu::BufferDesc { name: "staging", size, memory: gpu::Memory::Upload }));
        }
    }

    /// Copies `pixels` of rows `row` bytes long into `piece` of the texture, `extent` big.
    fn put(&mut self, pixels: &[u8], row: u32, piece: gpu::TexturePiece, extent: gpu::Extent) {
        let Some(buffer) = self.buffer else { return };
        let at = self.used.next_multiple_of(16);
        #[allow(unsafe_code, reason = "a copy into memory the GPU copies from")]
        // SAFETY: `reserve` made room for every byte put this frame, and the GPU is done with this slot's frame.
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), buffer.data().add(at as usize), pixels.len())
        };
        self.used = at + pixels.len() as u64;
        self.copies.push((buffer.at(at), row, piece, extent));
    }

    fn destroy(&mut self, context: &gpu::Context) {
        if let Some(b) = self.buffer.take() {
            context.destroy_buffer(b);
        }
    }
}

enum Target {
    /// No surface while the window is away.
    Surface {
        /// Boxed: blade's surface is large beside the offscreen target.
        surface: Option<Box<gpu::Surface>>,
        config: gpu::SurfaceConfig,
    },
    Offscreen {
        texture: gpu::Texture,
        view: gpu::TextureView,
        readback: gpu::Buffer,
        width: u32,
        height: u32,
    },
}

/// A texture and the view the shaders read it through.
#[derive(Clone, Copy, Debug)]
struct Image {
    texture: gpu::Texture,
    view: gpu::TextureView,
    height: u32,
    bytes: u64,
}

impl Image {
    fn new(
        context: &gpu::Context,
        format: gpu::TextureFormat,
        (width, height, layers): (u32, u32, u32),
        dimension: gpu::ViewDimension,
        usage: gpu::TextureUsage,
    ) -> Self {
        let texture = context.create_texture(gpu::TextureDesc {
            name: "image",
            format,
            size: gpu::Extent { width, height, depth: 1 },
            array_layer_count: layers,
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            usage,
            external: None,
        });
        let view = context.create_texture_view(
            texture,
            gpu::TextureViewDesc { name: "image", format, dimension, subresources: &Default::default() },
        );
        let texel = match format {
            gpu::TextureFormat::R8Unorm => 1,
            gpu::TextureFormat::Rg8Unorm => 2,
            gpu::TextureFormat::Rgba16Float => 8,
            _ => 4,
        };
        Self { texture, view, height, bytes: u64::from(width * height * layers * texel) }
    }

    fn destroy(self, context: &gpu::Context) {
        context.destroy_texture_view(self.view);
        context.destroy_texture(self.texture);
    }
}

/// Textures let go of while a frame that may read them is still drawn: destroyed once it is. On a phone, also
/// decoders' buffers and their imports, given back once no frame reads them.
#[derive(Debug, Default)]
struct Gone {
    images: Vec<Image>,
    #[cfg(any(target_os = "android", target_os = "windows", target_os = "macos"))]
    frames: Vec<crate::HardwareFrame>,
    /// A Mac decoder's planes imported from their IOSurfaces, copied out of by a frame still drawn.
    #[cfg(target_os = "macos")]
    surfaces: Vec<gpu::Texture>,
    #[cfg(any(target_os = "android", target_os = "windows"))]
    imports: Vec<gpu::HardwareBufferImage>,
    #[cfg(any(target_os = "android", target_os = "windows"))]
    buffers: Vec<gpu::Buffer>,
}

impl Gone {
    fn extend(&mut self, images: impl IntoIterator<Item = Image>) {
        self.images.extend(images);
    }

    fn destroy(&mut self, context: &gpu::Context) {
        for i in self.images.drain(..) {
            i.destroy(context);
        }
        #[cfg(any(target_os = "android", target_os = "windows"))]
        {
            self.frames.clear();
            for i in self.imports.drain(..) {
                context.destroy_hardware_buffer_image(i);
            }
            for b in self.buffers.drain(..) {
                context.destroy_buffer(b);
            }
        }
        #[cfg(target_os = "macos")]
        {
            self.frames.clear();
            for t in self.surfaces.drain(..) {
                context.destroy_texture(t);
            }
        }
    }
}

/// What a texture is made for unless told otherwise: read by the shaders, copied into.
const READ: gpu::TextureUsage = gpu::TextureUsage::RESOURCE.union(gpu::TextureUsage::COPY);

/// The decks' waveforms on the GPU: a layer of entries per slot, and the slots' places, bound as they are.
#[derive(Debug)]
struct Waves {
    image: Image,
    places: [Place; SLOTS],
    has: [Option<(usize, usize)>; SLOTS],
}

pub struct Renderer<'w> {
    context: Arc<gpu::Context>,
    window: Option<Box<dyn Window + 'w>>,
    target: Target,
    encoders: [gpu::CommandEncoder; FRAMES],
    /// Each frame slot's last submission, waited for before the slot is written again.
    syncs: [Option<gpu::SyncPoint>; FRAMES],
    slot: usize,
    pipeline: gpu::RenderPipeline,
    plain_pipeline: gpu::RenderPipeline,
    glyph_pipeline: gpu::RenderPipeline,
    pic_pipeline: gpu::RenderPipeline,
    scenes: Scenes<gpu::RenderPipeline>,
    instances: Instances,
    glyphs: Instances,
    pics: Instances,
    staging: [Staging; FRAMES],
    atlas: Image,
    pictures: Image,
    film: film::Film,
    glass: glass::Glass,
    /// The screen's pixels, which every pipeline draws.
    format: gpu::TextureFormat,
    /// Whether the screen's pictures can be copied from, so that glass takes only the part it looks at.
    seen: bool,
    /// How many times smaller each way the music's pictures are drawn before being stretched onto the page.
    shrink: u32,
    /// The music's pictures' light passes, and the tier asked for.
    glow: glow::Glow,
    tier: Tier,
    sampler: gpu::Sampler,
    waves: Waves,
    /// Textures made since the last frame's commands, readied before this one's first pass.
    new: Vec<gpu::Texture>,
    /// For each frame slot, the textures to destroy once its last frame is drawn.
    gone: [Gone; FRAMES],
    fresh: bool,
    timed: bool,
    /// Frames drawn, which picks the ones timed.
    drawn: u64,
    can_time: bool,
    work_gpu: GpuWork,
    pub about: String,
    paced_by_app: bool,
    shown: Option<u64>,
    kept: [u32; 5],
    last_shown: std::time::Instant,
    period: std::time::Duration,
    last_quads: Vec<u8>,
    what_changed: Option<Change>,
    work: Work,
    /// How the frame last shown was laid out, when the screen holds it: a frame laid out alike is told to the
    /// screen as only the shapes that differ.
    laid: Option<u64>,
    damaged: Vec<gpu::ScissorRect>,
    /// How far the screen's pictures are turned from the window, drawn here instead of by the compositor.
    turn: Turn,
    /// Acquires in a row that said the swapchain no longer fits, each followed by building it again.
    unfit: u8,
}

impl fmt::Debug for Renderer<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Renderer").field("about", &self.about).field("size", &self.size()).finish_non_exhaustive()
    }
}

impl<'w> Renderer<'w> {
    /// A renderer onto a window. `kept` is a folder for the compiled pipelines, so a later start need not
    /// compile them again.
    pub fn new(
        window: impl HasWindowHandle + HasDisplayHandle + 'w,
        width: u32,
        height: u32,
        kept: Option<&Path>,
        early: Option<Early>,
    ) -> Result<Self, RendererError> {
        let cache = kept.map(|d| d.join(PIPELINES));
        let early = match early {
            Some(e) => e,
            None => {
                let data = cache.as_deref().and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
                Early { context: context(data)?, cache: None }
            }
        };
        let context = early.context;
        let mobile = cfg!(any(target_os = "android", target_os = "ios"));
        let (display_sync, why) = display_sync(mobile, std::env::var("DJSUGAR_PRESENT").ok().as_deref());
        log::info!("Presenting {display_sync:?}: {why}");
        let config = gpu::SurfaceConfig {
            size: gpu::Extent { width: width.max(1), height: height.max(1), depth: 1 },
            usage: screen_usage(cfg!(target_vendor = "apple")),
            display_sync,
            color_space: gpu::ColorSpace::Linear,
            // Two frames in flight: the next is laid out while the GPU draws this one. With one, 4 ms of CPU and
            // 6 ms of GPU ran end to end and a 120 Hz phone showed every other refresh (840 of 1200 frames).
            max_frame_latency: 2,
            // A display that is turned (a phone held sideways) is drawn turned, so the compositor needn't turn
            // each frame with its own GPU pass; desktops report no turn.
            pre_rotate: true,
            ..Default::default()
        };
        let surface = context.create_surface_configured(&window, config).map_err(|_| RendererError::Unsupported)?;
        let info = surface.info();
        let target = Target::Surface { surface: Some(Box::new(surface)), config };
        let mut r = Self::build(Arc::new(context), info.format, cache.or(early.cache), target);
        r.seen = info.usage.contains(gpu::TextureUsage::COPY);
        r.window = Some(Box::new(window));
        r.paced_by_app = paced_by_app(display_sync);
        r.turn = Turn(info.transform);
        log::info!("Screen turn drawn by the app: {:?}", info.transform);
        log::info!("Screen copyable: {} (else glass draws the scene apart while panes show)", r.seen);
        Ok(r)
    }

    /// Lets go of the window, which the system takes back while the app is hidden: the GPU and all made with it
    /// stay, for the window given back. Memory the GPU's allocator holds unused goes back to the system.
    pub fn lose_window(&mut self) {
        self.idle();
        if let Target::Surface { surface, .. } = &mut self.target
            && let Some(mut s) = surface.take()
        {
            self.context.destroy_surface(&mut s);
        }
        self.window = None;
        self.shown = None;
        self.laid = None;
        for g in &mut self.gone {
            g.destroy(&self.context);
        }
        self.context.trim_memory();
    }

    /// Draws on `window`, `width` by `height`, given back after [`Self::lose_window`]. Fails when the window's
    /// pixels are not those the pipelines draw.
    pub fn take_window(
        &mut self,
        window: impl HasWindowHandle + HasDisplayHandle + 'w,
        width: u32,
        height: u32,
    ) -> Result<(), RendererError> {
        let Target::Surface { surface, config } = &mut self.target else { return Err(RendererError::Unsupported) };
        config.size = gpu::Extent { width: width.max(1), height: height.max(1), depth: 1 };
        let mut made =
            self.context.create_surface_configured(&window, *config).map_err(|_| RendererError::Unsupported)?;
        let info = made.info();
        if info.format != self.format {
            self.context.destroy_surface(&mut made);
            return Err(RendererError::Unsupported);
        }
        *surface = Some(Box::new(made));
        self.laid = None;
        self.turn = Turn(info.transform);
        self.seen = info.usage.contains(gpu::TextureUsage::COPY);
        self.window = Some(Box::new(window));
        Ok(())
    }

    /// Whether presenting does not wait for the screen, so the app must space its frames itself.
    pub fn paced_by_app(&self) -> bool {
        self.paced_by_app
    }

    /// Presents as `sync` from the next frame on, for a setting or a measurement to pick per device.
    pub fn set_display_sync(&mut self, sync: gpu::DisplaySync) {
        self.idle();
        let Target::Surface { surface, config } = &mut self.target else { return };
        if config.display_sync == sync {
            return;
        }
        config.display_sync = sync;
        if let Some(surface) = surface {
            self.context.reconfigure_surface(surface, *config);
        }
        self.paced_by_app = paced_by_app(sync);
        self.shown = None;
        self.laid = None;
        log::info!("Presenting {sync:?}, as asked");
    }

    pub fn offscreen(width: u32, height: u32) -> Result<Renderer<'static>, RendererError> {
        let context = Arc::new(context(Vec::new())?);
        let target = offscreen_target(&context, width, height);
        Ok(Renderer::build(context, OFFSCREEN_FORMAT, None, target))
    }

    fn build(context: Arc<gpu::Context>, format: gpu::TextureFormat, cache: Option<PathBuf>, target: Target) -> Self {
        let info = context.device_information().clone();
        let can_time = context.capabilities().timing;
        // One encoder a frame in flight: each has its own timestamps, read once its frame is drawn.
        let encoders = std::array::from_fn(|_| {
            let mut encoder = context.create_command_encoder(gpu::CommandEncoderDesc {
                name: "frame",
                buffer_count: 1,
                manual_barriers: false,
            });
            // Timestamps cost a query per pass and a clock reading per frame: only some frames, while timed.
            encoder.set_timing(false);
            encoder
        });
        let side = (SIDE * CELL) as u32;
        let (d2, array) = (gpu::ViewDimension::D2, gpu::ViewDimension::D2Array);
        let pictures = Image::new(&context, gpu::TextureFormat::Rgba8UnormSrgb, (side, side, 1), d2, READ);
        let atlas = Image::new(&context, gpu::TextureFormat::R8Unorm, (ATLAS as u32, ATLAS as u32, 1), d2, READ);
        let waves = Image::new(&context, gpu::TextureFormat::Rgba8Unorm, (ROW, 1, SLOTS as u32), array, READ);
        let mut new = vec![pictures.texture, atlas.texture, waves.texture];
        let film = film::Film::new(&context, &mut new);
        #[cfg(target_os = "android")]
        crate::paint::TAKES_HARDWARE_FRAMES
            .store(context.imports_hardware_buffers(), std::sync::atomic::Ordering::Relaxed);
        #[cfg(target_os = "macos")]
        crate::paint::TAKES_HARDWARE_FRAMES.store(true, std::sync::atomic::Ordering::Relaxed);
        #[cfg(target_os = "windows")]
        if let Some(luid) = context.adapter_luid().filter(|_| context.d3d11_texture_format(false).is_some()) {
            let _ = crate::paint::ADAPTER_LUID.set(luid);
            crate::paint::TAKES_HARDWARE_FRAMES.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Target::Offscreen { texture, .. } = &target {
            new.push(*texture);
        }
        let sampler = context.create_sampler(gpu::SamplerDesc {
            name: "linear",
            mag_filter: gpu::FilterMode::Linear,
            min_filter: gpu::FilterMode::Linear,
            ..Default::default()
        });
        let glyph = shader(&context, include_str!("../glyph.wgsl"), "Glyph");
        let pic = shader(&context, include_str!("../pic.wgsl"), "Pic");
        let none = gpu::PipelineConstants::default();
        let glyph_pipeline = pipeline(&context, &glyph, (&glyph_layout(), "fs", &none), format);
        let pic_pipeline = pipeline(&context, &pic, (&pic_layout(), "fs", &none), format);
        let maker = Maker {
            context: context.clone(),
            shader: shader(&context, include_str!("../quad.wgsl"), "Quad"),
            vertex: quad_layout(),
            format,
            cache: cache.clone(),
            high: false,
        };
        let high = Maker {
            context: context.clone(),
            shader: shader(&context, include_str!("../quad.wgsl"), "Quad"),
            vertex: quad_layout(),
            format: glow::HIGH,
            cache,
            high: true,
        };
        let glow = glow::Glow::new(&context, format, sampler, high);
        let glass = glass::Glass::new(&context, format, sampler);
        let pipeline = maker.make("fs_shapes", None);
        let plain_pipeline = maker.make("fs_plain", None);
        maker.keep();
        Self {
            about: format!(
                "Blade on {} ({} {}){}, its pixels {format:?}",
                info.device_name,
                info.driver_name,
                info.driver_info,
                if info.is_software_emulated { ", in software" } else { "" }
            ),
            scenes: Scenes::new(maker),
            context,
            window: None,
            target,
            encoders,
            syncs: [None, None],
            slot: 0,
            pipeline,
            plain_pipeline,
            glyph_pipeline,
            pic_pipeline,
            instances: Instances::default(),
            glyphs: Instances::default(),
            pics: Instances::default(),
            staging: Default::default(),
            atlas,
            pictures,
            film,
            glass,
            format,
            seen: false,
            shrink: 1,
            glow,
            tier: Tier::Full,
            sampler,
            waves: Waves { image: waves, places: [Place::default(); SLOTS], has: [None; SLOTS] },
            new,
            gone: Default::default(),
            fresh: true,
            timed: false,
            drawn: 0,
            can_time,
            work_gpu: GpuWork::default(),
            paced_by_app: false,
            shown: None,
            kept: [0; 5],
            last_shown: std::time::Instant::now(),
            period: std::time::Duration::from_micros(8_333),
            last_quads: Vec::new(),
            what_changed: None,
            work: Work::default(),
            laid: None,
            damaged: Vec::new(),
            turn: Turn::default(),
            unfit: 0,
        }
    }

    /// Megabytes held on the GPU by kind: the screen's pictures, the glass, the pictures and waveforms, the
    /// glyphs and the videos.
    pub fn gpu_megabytes(&self) -> [(&'static str, u64); 5] {
        let screen = match &self.target {
            Target::Surface { config, .. } => {
                u64::from(config.size.width * config.size.height * 4) * (FRAMES as u64 + 1)
            }
            Target::Offscreen { width, height, .. } => u64::from(width * height * 4),
        };
        let pictures = self.pictures.bytes + self.waves.image.bytes;
        let held = [screen, self.glass.bytes() + self.glow.bytes(), pictures, self.atlas.bytes, self.film.bytes()];
        let [s, g, p, a, v] = held.map(|b| b >> 20);
        [("screen", s), ("glass", g), ("pictures", p), ("glyphs", a), ("video", v)]
    }

    /// Megabytes the GPU holds for the app and the most it may: the driver's budget, else the heap size and
    /// what the allocator handed out.
    pub fn gpu_pool(&self) -> Option<(u64, u64)> {
        let m = self.context.memory_stats();
        Some((m.usage >> 20, m.budget >> 20))
    }

    pub fn size(&self) -> (u32, u32) {
        match &self.target {
            Target::Surface { config, .. } => (config.size.width, config.size.height),
            Target::Offscreen { width, height, .. } => (*width, *height),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width, height) == self.size() {
            return;
        }
        self.idle();
        match &mut self.target {
            Target::Surface { surface, config } => {
                config.size = gpu::Extent { width, height, depth: 1 };
                if let Some(surface) = surface {
                    self.context.reconfigure_surface(surface, *config);
                }
                self.shown = None;
                self.laid = None;
            }
            offscreen => {
                destroy_target(&self.context, offscreen);
                *offscreen = offscreen_target(&self.context, width, height);
                if let Target::Offscreen { texture, .. } = offscreen {
                    self.new.push(*texture);
                }
            }
        }
    }

    /// Waits until the GPU has drawn every frame handed to it.
    fn idle(&mut self) {
        for sync in self.syncs.iter_mut().filter_map(Option::take) {
            let _ = self.context.wait_for(&sync, !0);
        }
    }

    /// The next picture of the screen: set up again once when out of date, made anew when lost.
    fn acquire(&mut self) -> Option<gpu::Frame> {
        if self.unfit > 0 && self.unfit < 3 {
            // The display turned, or the window changed under the swapchain: it is built again to fit.
            self.idle();
            if let Target::Surface { surface: Some(surface), config } = &mut self.target {
                self.context.reconfigure_surface(surface, *config);
            }
            self.laid = None;
        }
        let Target::Surface { surface: Some(surface), config } = &mut self.target else { return None };
        match surface.try_acquire_frame(ACQUIRE_NS) {
            // Built again twice and still unfit, it is kept as it is.
            Ok(a) => {
                self.unfit = if a.suboptimal { self.unfit.saturating_add(1) } else { 0 };
                return Some(a.frame);
            }
            Err(gpu::SurfaceError::Timeout) => return None,
            Err(gpu::SurfaceError::OutOfDate | gpu::SurfaceError::Other) => {}
            Err(gpu::SurfaceError::Lost) => {
                let window = self.window.as_deref()?;
                self.context.destroy_surface(surface);
                **surface = self.context.create_surface(&window).ok()?;
            }
        }
        for sync in self.syncs.iter_mut().filter_map(Option::take) {
            let _ = self.context.wait_for(&sync, !0);
        }
        self.laid = None;
        self.context.reconfigure_surface(surface, *config);
        surface.try_acquire_frame(ACQUIRE_NS).ok().map(|a| a.frame)
    }

    /// Draws what was painted, and says where the time went.
    pub fn render(&mut self, painter: &mut Painter, clear: u32) -> Spent {
        self.scenes.ahead();
        self.glow.scenes.ahead();
        let mut spent = Spent::default();
        let onscreen = matches!(self.target, Target::Surface { .. });
        let began = std::time::Instant::now();
        if onscreen {
            // No more frames than the screen shows, drawn or kept; a little under the period, so one on time is
            // never pushed past its refresh.
            let due = self.last_shown + self.period.mul_f32(0.9);
            std::thread::sleep(due.saturating_duration_since(began));
            self.last_shown = std::time::Instant::now();
            spent.paced = began.elapsed();
        }
        let began = std::time::Instant::now();
        let print = painter.fingerprint(clear);
        if onscreen {
            let why =
                why_drawn(self.fresh, painter.uploads_waiting(), painter.video_waiting(), self.shown == Some(print));
            self.kept[why] += 1;
            if why == 0 {
                spent.drawn_up = began.elapsed();
                return spent;
            }
            if why == 3 && self.timed {
                self.what_changed = Some(painter.first_change(&mut self.last_quads));
            }
        }
        let compared = began.elapsed();
        spent.drawn[0] = compared;
        let began = std::time::Instant::now();
        self.shown = None;
        let frame = self.acquire();
        if let Target::Surface { surface: Some(s), .. } = &self.target {
            let turn = Turn(s.info().transform);
            if turn != self.turn {
                log::info!("Screen turn drawn by the app: {:?}", turn.0);
                self.turn = turn;
            }
        }
        spent.acquired = began.elapsed();
        if onscreen && frame.is_none() {
            return spent;
        }
        let began = std::time::Instant::now();
        self.slot = (self.slot + 1) % FRAMES;
        let drawn_before = self.syncs[self.slot].take().map(|sync| self.context.wait_for(&sync, !0));
        self.gone[self.slot].destroy(&self.context);
        // While timed, one frame in `TIME_EVERY` writes timestamps: the summary takes their average all the same.
        self.drawn += 1;
        self.encoders[self.slot].set_timing(self.timed && self.drawn.is_multiple_of(TIME_EVERY));
        self.encoders[self.slot].start();
        let polled = std::time::Instant::now();
        // Blade waits for timestamps not yet written: only a frame seen drawn has any.
        if matches!(drawn_before, Some(Ok(true))) {
            self.read_timing();
        }
        spent.drawn[4] = polled.elapsed();
        let (view, screen) = match (&frame, &self.target) {
            (Some(f), _) => (f.texture_view(), Some(f.texture())),
            (None, Target::Offscreen { view, .. }) => (*view, None),
            (None, Target::Surface { .. }) => return spent,
        };
        let ([uploads, glass], damage) = self.draw((view, screen), painter, clear);
        spent.drawn[1] = uploads;
        spent.drawn[2] = glass;
        if let Target::Offscreen { texture, readback, width, height, .. } = &self.target {
            let extent = gpu::Extent { width: *width, height: *height, depth: 1 };
            self.encoders[self.slot].transfer("readback").copy_texture_to_buffer(
                (*texture).into(),
                (*readback).into(),
                width * 4,
                extent,
            );
        }
        if let Some(f) = frame {
            match damage.pixels(self.size()) {
                Some(rects) => {
                    self.damaged.clear();
                    let (turn, size) = (self.turn, self.size());
                    self.damaged.extend(rects.map(|r| turn.scissor(r, size)));
                    self.encoders[self.slot].present_with_damage(f, &self.damaged);
                }
                None => self.encoders[self.slot].present(f),
            }
            self.shown = Some(print);
        }
        spent.drawn_up = compared + began.elapsed();
        spent.drawn[3] = began.elapsed().saturating_sub(uploads + glass + spent.drawn[4]);
        let began = std::time::Instant::now();
        self.syncs[self.slot] = Some(self.context.submit(&mut self.encoders[self.slot]));
        // Blade presents as part of the submission: the time it takes is counted as sent.
        spent.sent = began.elapsed();
        spent
    }

    /// Takes in the GPU's times for the last frame drawn with this slot's commands, while timed.
    fn read_timing(&mut self) {
        if !self.timed {
            return;
        }
        let timing = self.encoders[self.slot].last_timing();
        let Some(&(_, first)) = timing.passes.first() else { return };
        let ends = timing.passes.iter().skip(1).map(|&(_, at)| at).chain([timing.done]);
        for (&(name, start), end) in timing.passes.iter().zip(ends) {
            let kind = match name {
                "frost" => 1,
                "copy" => 2,
                _ => 0,
            };
            self.work_gpu.ns[kind] += end.saturating_duration_since(start).as_nanos() as u64;
        }
        if timing.done > first {
            self.work_gpu.frames += 1;
        }
    }

    /// Has the GPU's own time over each frame measured, or not; nothing is measured on a GPU that cannot tell it.
    pub fn timed(&mut self, on: bool) {
        self.timed = on && self.can_time;
    }

    /// Sets the screen's refresh rate, which kept frames are paced to.
    pub fn refresh(&mut self, hz: f32) {
        if hz >= 20.0 {
            self.period = std::time::Duration::from_secs_f32(1.0 / hz);
        }
    }

    /// Has the music's pictures drawn `times` smaller each way and stretched onto the page, 1 for as they are: they
    /// are soft and glowing, and each of their pixels is a dear sum, so a hot phone draws a quarter or a ninth.
    pub fn shrink_pictures(&mut self, times: u32) {
        self.shrink = times.clamp(1, 4);
    }

    /// Has the music's pictures lit at `tier` from the next frame on.
    pub fn light(&mut self, tier: Tier) {
        self.tier = tier;
    }

    /// What the log is to say of the pipelines made since last asked, and of frames that waited for one.
    pub fn notes(&mut self) -> Vec<String> {
        let mut notes = std::mem::take(&mut self.scenes.notes);
        notes.append(&mut self.glow.scenes.notes);
        notes
    }

    /// While timed, the first shape that differed in the last changed frame.
    pub fn what_changed(&mut self) -> Option<Change> {
        self.what_changed.take()
    }

    /// The draws, passes and bytes sent over the frames drawn since this was last asked.
    pub fn work(&mut self) -> Work {
        std::mem::take(&mut self.work)
    }

    /// Frames kept since last asked, then those drawn for a new screen, waiting pictures, a change, or a video's
    /// new picture.
    pub fn kept(&mut self) -> [u32; 5] {
        std::mem::take(&mut self.kept)
    }

    /// The GPU's time over the frames whose times have come back since this was last asked.
    pub fn gpu_work(&mut self) -> Option<GpuWork> {
        self.timed.then(|| std::mem::take(&mut self.work_gpu))
    }

    pub fn read(&self, sink: impl FnOnce(Pixels<'_>)) {
        let Target::Offscreen { readback, width, height, .. } = &self.target else { return };
        if let Some(sync) = &self.syncs[self.slot] {
            let _ = self.context.wait_for(sync, !0);
        }
        let len = (width * 4 * height) as usize;
        #[allow(unsafe_code, reason = "reading memory the GPU copied the frame into")]
        // SAFETY: the readback buffer holds `len` bytes, written by the copy the wait above saw finished.
        let bytes = unsafe { std::slice::from_raw_parts(readback.data(), len) };
        sink(Pixels { bytes, stride: (width * 4) as usize, width: *width, height: *height });
    }

    /// Sends what changed of the painted pictures, glyphs and waveforms to the staging memory, ahead of the
    /// frame's commands; says whether any texture the shapes read changed.
    fn upload(&mut self, painter: &mut Painter, fresh: bool) -> bool {
        painter.fonts.most = MOST as usize;
        let grown = self.atlas.height as usize != painter.fonts.height;
        let gone = &mut self.gone[(self.slot + 1) % FRAMES];
        if grown {
            gone.extend([self.atlas]);
            let size = (ATLAS as u32, painter.fonts.height as u32, 1);
            self.atlas = Image::new(&self.context, gpu::TextureFormat::R8Unorm, size, gpu::ViewDimension::D2, READ);
            self.new.push(self.atlas.texture);
        }
        let rows = painter.waves.rows(MOST);
        if rows > self.waves.image.height {
            gone.extend([self.waves.image]);
            let size = (ROW, rows, SLOTS as u32);
            let array = gpu::ViewDimension::D2Array;
            self.waves.image = Image::new(&self.context, gpu::TextureFormat::Rgba8Unorm, size, array, READ);
            self.new.push(self.waves.image.texture);
            self.waves.has = [None; SLOTS];
        }
        let staging = &mut self.staging[self.slot];
        let (mut held, mut parts) = (std::mem::take(&mut staging.held), std::mem::take(&mut staging.parts));
        held.clear();
        parts.clear();
        let mut hold = |bytes: &[u8], row, piece, extent| {
            parts.push((held.len()..held.len() + bytes.len(), row, piece, extent));
            held.extend_from_slice(bytes);
        };
        let piece = |texture, [x, y, layer]: [u32; 3]| gpu::TexturePiece {
            texture,
            mip_level: 0,
            array_layer: layer,
            origin: [x, y, 0],
        };
        let pictures = self.pictures.texture;
        painter.pictures.pending(fresh, |[x, y, width, height], pixels| {
            hold(pixels, width * 4, piece(pictures, [x, y, 0]), gpu::Extent { width, height, depth: 1 });
        });
        if let Some((row, pixels)) = painter.atlas_update(fresh || grown) {
            let extent = gpu::Extent { width: ATLAS as u32, height: (pixels.len() / ATLAS) as u32, depth: 1 };
            hold(pixels, ATLAS as u32, piece(self.atlas.texture, [0, row as u32, 0]), extent);
        }
        let waves = self.waves.image.texture;
        painter.waves.unsent(&mut self.waves.has, rows, |slot, y, part| {
            let (width, height) = extent(part);
            hold(
                bytemuck::cast_slice(part),
                ROW * 4,
                piece(waves, [0, y, slot]),
                gpu::Extent { width, height, depth: 1 },
            );
        });
        let moved = self.waves.places != painter.waves.places;
        if moved {
            self.waves.places = painter.waves.places;
            self.work.bytes += size_of::<[Place; SLOTS]>() as u64;
        }
        let total = held.len() as u64 + 16 * parts.len() as u64 + film::Film::waiting(&painter.videos);
        staging.reserve(&self.context, total);
        for (range, row, piece, extent) in &parts {
            staging.put(&held[range.clone()], *row, *piece, *extent);
        }
        self.work.bytes += held.len() as u64;
        // The bytes gathered shrink with the buffer: taken out above, the buffer's remaking cannot see them.
        if staging.idle == 0 && held.capacity() > (total as usize * 4).max(1 << 16) {
            held.clear();
            held.shrink_to(total as usize);
        }
        (staging.held, staging.parts) = (held, parts);
        self.work.bytes += self.film.upload(staging, &mut painter.videos, (&self.context, gone));
        for t in self.new.drain(..) {
            self.encoders[self.slot].init_texture(t);
        }
        if !staging.copies.is_empty() {
            let mut t = self.encoders[self.slot].transfer("uploads");
            for &(src, row, dst, extent) in &staging.copies {
                t.copy_buffer_to_texture(src, row, dst, extent);
            }
        }
        moved || !staging.copies.is_empty()
    }

    /// Makes room for the videos' pictures when they would not fit, and says so.
    fn video_room(&mut self, painter: &mut Painter) {
        let gone = &mut self.gone[(self.slot + 1) % FRAMES];
        if !self.film.room((&*self.context, &mut self.new, gone), &mut painter.videos) {
            return;
        }
        let (w, h) = self.film.size();
        self.scenes.notes.push(if painter.videos.iter().all(Option::is_none) {
            "the videos' pictures are let go, no video showing".to_owned()
        } else {
            format!(
                "the videos' pictures are turned to colours once each at up to {w}x{h}, their blurred ground made at \
                 {}x{}, not again for each frame of the screen",
                w / 8,
                h / 8
            )
        });
    }

    /// Readies the glass for this frame: the picture the frame is drawn into when the screen can't be looked at,
    /// and the one the music's pictures go into when lit in high range or drawn smaller, with where they lie among
    /// the shapes and whether lit so.
    #[allow(clippy::type_complexity)]
    fn ready_glass(
        &mut self,
        painter: &Painter,
    ) -> (Option<gpu::TextureView>, Option<(gpu::TextureView, std::ops::Range<u32>, bool)>) {
        // The glass's pictures are the screen's, turned as it is.
        self.glass.turn = self.turn;
        let (turn, window) = (self.turn, self.size());
        let size = turn.size(window);
        let gone = &mut self.gone[(self.slot + 1) % FRAMES];
        let hands = (&*self.context, &mut self.new, &mut *gone);
        let scene = if painter.panes().is_empty() {
            self.glass.rest(hands.2);
            None
        } else {
            let panes = (painter.panes(), painter.any_clear());
            self.glass.begin(hands, self.slot, size, panes, self.seen)
        };
        let quads = painter.quads();
        let (tier, high) = (self.tier, self.tier.high());
        let shrink = if high { self.shrink } else { self.shrink.max(tier.shrink() as u32) };
        let within = (shrink > 1 || high).then(|| scenes_together(quads, painter.spans().map(|[q, ..]| q)));
        let Some(within) = within.flatten() else {
            self.glass.unshrink(gone);
            self.glow.rest(gone);
            return (scene, None);
        };
        let view = if high {
            self.glass.unshrink(gone);
            let lit =
                Lit::new(&quads[within.start as usize..within.end as usize], window, tier, |p| turn.point(p, window));
            self.glow.begin((&*self.context, &mut self.new, gone), size, (tier, shrink), lit)
        } else {
            self.glow.rest(gone);
            let small = (size.0.div_ceil(shrink), size.1.div_ceil(shrink));
            self.glass.small((&*self.context, &mut self.new, gone), small)
        };
        (scene, Some((view, within, high)))
    }

    fn draw(
        &mut self,
        (view, screen): (gpu::TextureView, Option<gpu::Texture>),
        painter: &mut Painter,
        clear: u32,
    ) -> ([std::time::Duration; 2], Damage) {
        let began = std::time::Instant::now();
        let fresh = std::mem::take(&mut self.fresh);
        self.video_room(painter);
        let readied = std::time::Instant::now();
        let (scene, small) = self.ready_glass(painter);
        let glass = readied.elapsed();
        let textures = self.upload(painter, fresh);
        let slot = self.slot;
        let (quads, glyphs) = (painter.quads(), painter.glyphs());
        let (quad_buffer, q) = self.instances.send(&self.context, slot, bytemuck::cast_slice(quads));
        let (glyph_buffer, g) = self.glyphs.send(&self.context, slot, bytemuck::cast_slice(glyphs));
        let (pic_buffer, p) = self.pics.send(&self.context, slot, bytemuck::cast_slice(painter.pics()));
        self.work.frames += 1;
        self.work.bytes += q + g + p;
        let [r, g, b, _] = clear.to_le_bytes().map(|c| srgb_to_linear(f64::from(c) / 255.0) as f32);
        let uploaded = began.elapsed().saturating_sub(glass);
        let size = self.size();
        let [colours, hazes] = self.film.views();
        let globals = Globals {
            viewport: self.turn.uniform(size),
            atlas: self.atlas.view,
            pictures: self.pictures.view,
            colours,
            hazes,
            linear_sampler: self.sampler,
            sizes: self.film.sizes,
            waves: self.waves.image.view,
            places: self.waves.places,
        };
        #[cfg(any(target_os = "android", target_os = "windows"))]
        self.film.harvest(slot);
        let encoder = &mut self.encoders[slot];
        let developed = self.film.develop(encoder, self.sampler);
        self.work.passes += developed;
        // Shapes as sent before look as they did only while the textures they read and their pipelines are too.
        let mut still = !fresh && !textures && developed == 0;
        let laid = layout(painter, clear, size, (self.shrink | (self.tier as u32) << 8, self.seen));
        let mut damage = Damage::none(self.shrink as f32);
        if self.laid == Some(laid) {
            damage.differ(self.instances.before(slot), quads, quad_bounds);
            damage.differ(self.glyphs.before(slot), glyphs, glyph_bounds);
            damage.differ(self.pics.before(slot), painter.pics(), pic_bounds);
        }
        if let Some((small, within, high)) = &small {
            let clear = gpu::InitOp::Clear(gpu::TextureColor::TransparentBlack);
            let mut pass = open(encoder, "drawing", *small, clear);
            self.work.passes += 1;
            for (class, run) in runs(quads, within.clone()) {
                let Class::Scene(look) = class else { continue };
                let scenes = if *high { &mut self.glow.scenes } else { &mut self.scenes };
                let Some(pipeline) = scenes.get(look) else {
                    still = false;
                    continue;
                };
                instanced(&mut pass, pipeline, &globals, quad_buffer, run);
                self.work.draws += 1;
            }
            drop(pass);
            if *high {
                self.work.passes += self.glow.spread(encoder);
            }
        }
        // The screen is readied after the work that does not need it, which then runs while it is still shown.
        if let Some(screen) = screen {
            encoder.init_texture(screen);
        }
        let onto = scene.unwrap_or(view);
        let mut pass = open(encoder, "drawing", onto, gpu::InitOp::ClearColor([r, g, b, 1.0]));
        if scene.is_some() {
            self.glass.fit_pass(&mut pass);
        }
        self.work.passes += 1;
        // What lies under each sheet, so a sheet over what it was last made of is not blurred again.
        let mut under = laid;
        for (n, [q, p, g]) in painter.spans().enumerate() {
            if let Some((panes, clear)) = painter.sheet(n) {
                drop(pass);
                let over = &painter.panes()[panes.start as usize..panes.end as usize];
                let screen = screen.filter(|_| self.seen);
                if self.glass.blur(encoder, (over, clear), screen, still.then_some(under)) {
                    over.iter().for_each(|pane| damage.add(pane_bounds(pane)));
                }
                pass = open(encoder, "drawing", onto, gpu::InitOp::Load);
                self.glass.fit_pass(&mut pass);
                self.work.passes += 1;
                self.glass.draw(&mut pass, panes, clear, size);
                self.work.draws += 1;
            }
            mix(&mut under, bytemuck::cast_slice(&quads[q.start as usize..q.end as usize]));
            mix(&mut under, bytemuck::cast_slice(&painter.pics()[p.start as usize..p.end as usize]));
            mix(&mut under, bytemuck::cast_slice(&glyphs[g.start as usize..g.end as usize]));
            for (class, run) in runs(quads, q) {
                if let (Class::Scene(_), Some((_, within, high))) = (class, &small)
                    && within.start <= run.start
                    && run.end <= within.end
                {
                    if run.start == within.start {
                        let rect = small_rect(&quads[within.start as usize..within.end as usize], size);
                        if *high {
                            self.glow.finish(&mut pass, rect, size, self.turn);
                        } else {
                            self.glass.stretch(&mut pass, rect, size);
                        }
                        self.work.draws += 1;
                    }
                    continue;
                }
                let pipeline = match class {
                    Class::Plain => &self.plain_pipeline,
                    Class::Shapes => &self.pipeline,
                    Class::Scene(look) => match self.scenes.get(look) {
                        Some(p) => p,
                        None => {
                            still = false;
                            continue;
                        }
                    },
                };
                instanced(&mut pass, pipeline, &globals, quad_buffer, run);
                self.work.draws += 1;
            }
            if !p.is_empty() {
                instanced(&mut pass, &self.pic_pipeline, &globals, pic_buffer, p);
                self.work.draws += 1;
            }
            if !g.is_empty() {
                instanced(&mut pass, &self.glyph_pipeline, &globals, glyph_buffer, g);
                self.work.draws += 1;
            }
        }
        drop(pass);
        if scene.is_some() {
            self.glass.show(encoder, view);
        }
        let known = still && self.laid == Some(laid);
        self.laid = still.then_some(laid);
        ([uploaded, glass], if known { damage } else { Damage::all() })
    }
}

impl Drop for Renderer<'_> {
    fn drop(&mut self) {
        self.idle();
        let c = &*self.context;
        for p in [&mut self.pipeline, &mut self.plain_pipeline, &mut self.glyph_pipeline, &mut self.pic_pipeline] {
            c.destroy_render_pipeline(p);
        }
        for mut p in self.scenes.made() {
            c.destroy_render_pipeline(&mut p);
        }
        self.instances.destroy(c);
        self.glyphs.destroy(c);
        self.pics.destroy(c);
        for s in &mut self.staging {
            s.destroy(c);
        }
        for i in [self.atlas, self.pictures, self.waves.image] {
            i.destroy(c);
        }
        for g in &mut self.gone {
            g.destroy(c);
        }
        self.film.destroy(c);
        self.glass.destroy(c);
        self.glow.destroy(c);
        c.destroy_sampler(self.sampler);
        for e in &mut self.encoders {
            c.destroy_command_encoder(e);
        }
        match &mut self.target {
            Target::Surface { surface, .. } => surface.iter_mut().for_each(|s| c.destroy_surface(s)),
            offscreen => destroy_target(c, offscreen),
        }
    }
}

/// A fingerprint of how a frame is laid out: its screen, clear colour and settings, its panes, and which shapes
/// each span and sheet holds.
fn layout(painter: &Painter, clear: u32, size: (u32, u32), (shrink, seen): (u32, bool)) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325;
    mix(&mut h, bytemuck::cast_slice(&[clear, size.0, size.1, shrink, u32::from(seen)]));
    mix(&mut h, bytemuck::cast_slice(painter.panes()));
    for (n, [q, p, g]) in painter.spans().enumerate() {
        let sheet = painter.sheet(n).map_or([0; 3], |(r, c)| [r.start, r.end, 1 + u32::from(c)]);
        let at = [q.start, q.end, p.start, p.end, g.start, g.end, sheet[0], sheet[1], sheet[2]];
        mix(&mut h, bytemuck::cast_slice(&at));
    }
    h
}

fn offscreen_target(context: &gpu::Context, width: u32, height: u32) -> Target {
    let (width, height) = (width.max(1), height.max(1));
    let texture = context.create_texture(gpu::TextureDesc {
        name: "offscreen",
        format: OFFSCREEN_FORMAT,
        size: gpu::Extent { width, height, depth: 1 },
        array_layer_count: 1,
        mip_level_count: 1,
        sample_count: 1,
        dimension: gpu::TextureDimension::D2,
        usage: gpu::TextureUsage::TARGET | gpu::TextureUsage::COPY | gpu::TextureUsage::RESOURCE,
        external: None,
    });
    let view = context.create_texture_view(
        texture,
        gpu::TextureViewDesc {
            name: "offscreen",
            format: OFFSCREEN_FORMAT,
            dimension: gpu::ViewDimension::D2,
            subresources: &Default::default(),
        },
    );
    let size = u64::from(width * 4) * u64::from(height);
    let readback = context.create_buffer(gpu::BufferDesc { name: "readback", size, memory: gpu::Memory::Download });
    Target::Offscreen { texture, view, readback, width, height }
}

fn destroy_target(context: &gpu::Context, target: &mut Target) {
    if let Target::Offscreen { texture, view, readback, .. } = target {
        context.destroy_texture_view(*view);
        context.destroy_texture(*texture);
        context.destroy_buffer(*readback);
    }
}

/// How frames reach the screen, and why: `asked` (`DJSUGAR_PRESENT`) is fifo, latest, mailbox or immediate. Android
/// has no IMMEDIATE and its MAILBOX draws frames never shown, so phones wait for the newest ready frame each refresh.
pub(crate) fn display_sync(mobile: bool, asked: Option<&str>) -> (gpu::DisplaySync, &'static str) {
    match asked.map(str::to_ascii_lowercase).as_deref() {
        Some("fifo") => (gpu::DisplaySync::Block, "asked for FIFO"),
        Some("latest") => (gpu::DisplaySync::Latest, "asked for FIFO_LATEST_READY, else FIFO"),
        Some("mailbox" | "recent") => (gpu::DisplaySync::Recent, "asked for MAILBOX, else FIFO_RELAXED or IMMEDIATE"),
        Some("immediate" | "tear") => (gpu::DisplaySync::Tear, "asked for IMMEDIATE, else MAILBOX"),
        _ if mobile => (gpu::DisplaySync::Latest, "a phone: the newest frame at each refresh, never torn"),
        _ => (gpu::DisplaySync::Recent, "a desktop: the newest frame, unpaced"),
    }
}

/// What the screen's pictures are made for. Metal keeps a drawable only drawn to (framebuffer-only) in the layout
/// the display reads fastest; there glass draws the scene apart only while panes show, and copies it on.
fn screen_usage(apple: bool) -> gpu::TextureUsage {
    if apple { gpu::TextureUsage::TARGET } else { gpu::TextureUsage::TARGET | gpu::TextureUsage::COPY }
}

/// Whether presenting as `sync` leaves the app to space its frames.
fn paced_by_app(sync: gpu::DisplaySync) -> bool {
    matches!(sync, gpu::DisplaySync::Recent | gpu::DisplaySync::Tear)
}
