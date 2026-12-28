use std::fmt;

use crate::film::Film;
use crate::frame::{GpuWork, Pixels, Spent, Work, changed, scenes_together, small_rect, srgb_to_linear, why_drawn};
use crate::glass::Glass;
use crate::glow::Glow;
use crate::light::{Lit, Tier};
use crate::paint::{Change, Class, runs};
use crate::pictures::{CELL, SIDE};
use crate::scenes::{Maker, Scenes};
use crate::text::ATLAS;
use crate::timing::{Kind, Timing};
use crate::{Glyph, Painter, Pic, Quad};

#[derive(Debug)]
pub enum RendererError {
    Surface(wgpu::CreateSurfaceError),
    Adapter(wgpu::RequestAdapterError),
    Device(wgpu::RequestDeviceError),
    Unsupported,
}

impl fmt::Display for RendererError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Surface(e) => write!(f, "surface: {e}"),
            Self::Adapter(e) => write!(f, "adapter: {e}"),
            Self::Device(e) => write!(f, "device: {e}"),
            Self::Unsupported => f.write_str("the window surface is not supported by the GPU"),
        }
    }
}

impl std::error::Error for RendererError {}

const GLYPH_ATTRIBUTES: [wgpu::VertexAttribute; 4] =
    wgpu::vertex_attr_array![0 => Float32x2, 1 => Uint16x4, 2 => Uint32, 3 => Snorm16x2];
const PIC_ATTRIBUTES: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Uint16x4, 2 => Float32, 3 => Uint32, 4 => Uint32x2];
const QUAD_ATTRIBUTES: [wgpu::VertexAttribute; 6] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Uint32, 3 => Uint32, 4 => Uint32, 5 => Uint32];
const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;
const ROW_ALIGN: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;

#[derive(Debug)]
enum Target<'w> {
    Surface { surface: wgpu::Surface<'w>, config: wgpu::SurfaceConfiguration },
    Offscreen { texture: wgpu::Texture, view: wgpu::TextureView, readback: wgpu::Buffer, width: u32, height: u32 },
}

#[derive(Debug)]
pub struct Renderer<'w> {
    target: Target<'w>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// The quads' pipeline for every shape but the plain ones and the music's pictures.
    pipeline: wgpu::RenderPipeline,
    /// The quads' pipeline for the plain ones only, each pixel of which it draws for less.
    plain_pipeline: wgpu::RenderPipeline,
    scenes: Scenes<wgpu::RenderPipeline>,
    glyph_pipeline: wgpu::RenderPipeline,
    pic_pipeline: wgpu::RenderPipeline,
    viewport: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    instances: Instances,
    glyphs: Instances,
    pics: Instances,
    atlas: wgpu::Texture,
    pictures: wgpu::Texture,
    /// What the shapes are drawn with, kept to bind afresh when the videos' planes grow.
    layout: wgpu::BindGroupLayout,
    views: [wgpu::TextureView; 2],
    film: Film,
    /// The decks' waveforms, sent once a track and moved by their places.
    waves: crate::wave::Gpu,
    glass: Glass,
    fresh: bool,
    /// Whether what is drawn on can be copied from, so that glass takes only the part it looks at, not the frame.
    seen: bool,
    /// There while the GPU's time is asked for.
    timing: Option<Timing>,
    can_time: bool,
    /// The graphics card and the way it is driven, for a log.
    pub about: String,
    paced_by_app: bool,
    /// The ways the screen can be presented to.
    modes: Vec<wgpu::PresentMode>,
    /// The fingerprint of the frame on screen.
    shown: Option<u64>,
    /// Frames kept as shown, then drawn because the screen was new, pictures waited, something changed, or a
    /// video brought a picture.
    kept: [u32; 5],
    /// When a frame last went to the screen, and the screen's refresh period.
    last_shown: std::time::Instant,
    period: std::time::Duration,
    /// While timed: the last frame's shapes, and the first that changed since.
    last_quads: Vec<u8>,
    what_changed: Option<Change>,
    work: Work,
    /// How many times smaller each way the music's pictures are drawn before being stretched onto the page.
    shrink: u32,
    /// The music's pictures' light passes, where the GPU can draw them, and the tier asked for.
    glow: Option<Glow>,
    tier: Tier,
}

impl<'w> Renderer<'w> {
    /// A renderer onto a window. `kept` is a folder for the compiled shaders, so a later start need not
    /// compile them again.
    pub fn new(
        target: impl Into<wgpu::SurfaceTarget<'w>>,
        width: u32,
        height: u32,
        kept: Option<&std::path::Path>,
        early: Option<Early>,
        backends: wgpu::Backends,
        present: Option<wgpu::PresentMode>,
    ) -> Result<Self, RendererError> {
        let (instance, early) = match early {
            Some(e) => (e.instance, Some((e.adapter, e.device, e.queue))),
            None => (instance(backends), None),
        };
        let surface = instance.create_surface(target).map_err(RendererError::Surface)?;
        let (adapter, device, queue) = match early.filter(|(a, ..)| a.is_surface_supported(&surface)) {
            Some(e) => e,
            None => {
                let adapter = adapter(&instance, Some(&surface))?;
                let (device, queue) = device(&adapter)?;
                (adapter, device, queue)
            }
        };
        let mut config =
            surface.get_default_config(&adapter, width.max(1), height.max(1)).ok_or(RendererError::Unsupported)?;
        let caps = surface.get_capabilities(&adapter);
        let views = adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS);
        let format = surface_formats(&caps.formats, config.format, views);
        config.format = format.0;
        if format.1 != format.0 {
            config.view_formats.push(format.1);
        }
        let seen = caps.usages.contains(wgpu::TextureUsages::COPY_SRC);
        if seen {
            config.usage |= wgpu::TextureUsages::COPY_SRC;
        }
        config.present_mode = present_mode(&caps.present_modes, present);
        // Two in flight, as Blade: the CPU's next frame overlaps the GPU's, so their sum may pass the refresh.
        config.desired_maximum_frame_latency = 2;
        let format = format.1;
        surface.configure(&device, &config);
        let modes = caps.present_modes;
        let chosen = config.present_mode;
        let mut r = Self::build(&adapter, device, queue, format, seen, kept, Target::Surface { surface, config })?;
        r.modes = modes;
        r.paced_by_app = paces(chosen);
        log::info!("Presenting {chosen:?}");
        Ok(r)
    }

    /// Presents as `mode` from the next frame on, or as near as the screen allows: FIFO where it has nothing nearer.
    pub fn set_present(&mut self, mode: Option<wgpu::PresentMode>) {
        let Target::Surface { surface, config } = &mut self.target else { return };
        let mode = present_mode(&self.modes, mode);
        if config.present_mode == mode {
            return;
        }
        config.present_mode = mode;
        surface.configure(&self.device, config);
        self.paced_by_app = paces(mode);
        self.shown = None;
        log::info!("Presenting {mode:?}, as asked");
    }

    /// Whether presenting does not wait for the screen, so the app must space its frames itself.
    pub fn paced_by_app(&self) -> bool {
        self.paced_by_app
    }

    pub fn offscreen(width: u32, height: u32) -> Result<Renderer<'static>, RendererError> {
        let instance = wgpu::Instance::default();
        let adapter = adapter(&instance, None)?;
        let (device, queue) = device(&adapter)?;
        let target = offscreen_target(&device, width, height);
        Renderer::build(&adapter, device, queue, OFFSCREEN_FORMAT, true, None, target)
    }

    fn build(
        adapter: &wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        seen: bool,
        kept: Option<&std::path::Path>,
        target: Target<'w>,
    ) -> Result<Self, RendererError> {
        let info = adapter.get_info();
        let kept = crate::kept::Kept::open(&device, &info, kept);
        let can_time = device.features().contains(wgpu::Features::TIMESTAMP_QUERY);

        let viewport = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                plane_entry(3),
                plane_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let side = (SIDE * CELL) as u32;
        let pictures = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let pictures_view = pictures.create_view(&Default::default());
        let atlas = atlas_texture(&device, ATLAS);
        let atlas_view = atlas.create_view(&Default::default());
        let film = Film::new(&device, kept.cache());
        let views = [atlas_view, pictures_view];
        let waves = crate::wave::Gpu::new(&device);
        let bind_group = bind(&device, &layout, &viewport, &views, (&film, &waves));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let make = |shader: &wgpu::ShaderModule, stride: usize, attributes: &[wgpu::VertexAttribute]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: stride as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: kept.cache(),
            })
        };
        let glyph_pipeline = make(
            &device.create_shader_module(wgpu::include_wgsl!("glyph.wgsl")),
            size_of::<Glyph>(),
            &GLYPH_ATTRIBUTES,
        );
        let pic_pipeline =
            make(&device.create_shader_module(wgpu::include_wgsl!("pic.wgsl")), size_of::<Pic>(), &PIC_ATTRIBUTES);
        let glass = Glass::new(&device, format, &layout, kept.cache());
        let quad = Maker {
            device: device.clone(),
            layout: pipeline_layout.clone(),
            module: device.create_shader_module(wgpu::include_wgsl!("quad.wgsl")),
            format,
            stride: size_of::<Quad>(),
            attributes: &QUAD_ATTRIBUTES,
            kept,
            high: false,
        };
        let pipeline = quad.make("fs_shapes", None);
        let plain_pipeline = quad.make("fs_plain", None);
        quad.kept.keep();
        let glow = Glow::new(adapter, quad.clone(), format);
        let scenes = Scenes::new(quad);
        let pics = Instances::new(&device, 64 * size_of::<Pic>());
        let instances = Instances::new(&device, 256 * size_of::<Quad>());
        let glyphs = Instances::new(&device, 1024 * size_of::<Glyph>());
        let r = Self {
            target,
            device,
            queue,
            pipeline,
            plain_pipeline,
            scenes,
            glyph_pipeline,
            pic_pipeline,
            viewport,
            bind_group,
            instances,
            glyphs,
            pics,
            atlas,
            pictures,
            layout,
            views,
            film,
            waves,
            glass,
            fresh: true,
            seen,
            timing: None,
            can_time,
            paced_by_app: false,
            modes: Vec::new(),
            shown: None,
            kept: [0; 5],
            last_shown: std::time::Instant::now(),
            period: std::time::Duration::from_micros(8_333),
            last_quads: Vec::new(),
            what_changed: None,
            work: Work::default(),
            shrink: 1,
            glow,
            tier: Tier::Full,
            about: format!(
                "{:?} on {} ({} {}), {:?}, glass {} the screen, its pixels {format:?}",
                info.backend,
                info.name,
                info.driver,
                info.driver_info,
                info.device_type,
                if seen { "drawn on" } else { "copied to" }
            ),
        };
        r.write_viewport();
        Ok(r)
    }

    /// Copies in the pictures of video new since the last, binding the shapes afresh when their room grew.
    fn upload_videos(&mut self, painter: &mut Painter) {
        if self.film.upload(&self.device, &self.queue, &mut painter.videos) {
            self.bind_group = bind(&self.device, &self.layout, &self.viewport, &self.views, (&self.film, &self.waves));
            self.work.bound += 1;
            let (w, h) = self.film.size();
            self.scenes.notes.push(if painter.videos.iter().all(Option::is_none) {
                "the videos' pictures are let go, no video showing".to_owned()
            } else {
                format!(
                    "the videos' pictures are turned to colours once each at up to {w}x{h}, their blurred ground made \
                     at {}x{}, not again for each frame of the screen",
                    w / 8,
                    h / 8
                )
            });
        }
    }

    /// Megabytes held on the GPU by kind: the screen's pictures (as many as frames in flight, plus the one shown),
    /// the glass, the pictures and waveforms, the glyphs and the videos.
    pub fn gpu_megabytes(&self) -> [(&'static str, u64); 5] {
        let screen = match &self.target {
            Target::Surface { config, .. } => {
                let texel = config.format.block_copy_size(None).unwrap_or(4);
                u64::from(config.width * config.height * texel * (config.desired_maximum_frame_latency + 1))
            }
            Target::Offscreen { texture, .. } => bytes(texture),
        };
        let pictures = bytes(&self.pictures) + self.waves.bytes();
        let glass = self.glass.bytes() + self.glow.as_ref().map_or(0, Glow::bytes);
        let held = [screen, glass, pictures, bytes(&self.atlas), self.film.bytes()];
        let [s, g, p, a, v] = held.map(|b| b >> 20);
        [("screen", s), ("glass", g), ("pictures", p), ("glyphs", a), ("video", v)]
    }

    /// Megabytes the GPU's memory allocator has handed out and has reserved from the driver, when it can tell:
    /// what the named counts miss, such as blocks kept after their textures went. Walks every allocation.
    pub fn gpu_pool(&self) -> Option<(u64, u64)> {
        let r = self.device.generate_allocator_report()?;
        Some((r.total_allocated_bytes >> 20, r.total_reserved_bytes >> 20))
    }

    pub fn size(&self) -> (u32, u32) {
        match &self.target {
            Target::Surface { config, .. } => (config.width, config.height),
            Target::Offscreen { width, height, .. } => (*width, *height),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width, height) == self.size() {
            return;
        }
        match &mut self.target {
            Target::Surface { surface, config } => {
                config.width = width;
                config.height = height;
                surface.configure(&self.device, config);
                self.shown = None;
            }
            offscreen => *offscreen = offscreen_target(&self.device, width, height),
        }
        self.write_viewport();
    }

    fn write_viewport(&self) {
        let (w, h) = self.size();
        self.queue.write_buffer(&self.viewport, 0, bytemuck::cast_slice(&[w as f32, h as f32, 0.0, 0.0]));
    }

    /// Draws what was painted, and says where the time went.
    pub fn render(&mut self, painter: &mut Painter, clear: u32) -> Spent {
        self.scenes.ahead();
        if let Some(g) = &mut self.glow {
            g.scenes.ahead();
        }
        let mut spent = Spent::default();
        let began = std::time::Instant::now();
        if matches!(self.target, Target::Surface { .. }) {
            // No more frames than the screen shows, drawn or kept: a loop asking for them never runs ahead of it.
            // A little under the period, so a frame on time is never pushed past its refresh.
            let due = self.last_shown + self.period.mul_f32(0.9);
            std::thread::sleep(due.saturating_duration_since(began));
            self.last_shown = std::time::Instant::now();
            spent.paced = began.elapsed();
        }
        let began = std::time::Instant::now();
        // A screen showing what this frame would draw keeps it: nothing is acquired, sent or presented.
        let print = painter.fingerprint(clear);
        if matches!(self.target, Target::Surface { .. }) {
            let why =
                why_drawn(self.fresh, painter.uploads_waiting(), painter.video_waiting(), self.shown == Some(print));
            self.kept[why] += 1;
            if why == 0 {
                spent.drawn_up = began.elapsed();
                return spent;
            }
            if why == 3 && self.timing.is_some() {
                self.what_changed = Some(painter.first_change(&mut self.last_quads));
            }
        }
        let compared = began.elapsed();
        spent.drawn[0] = compared;
        let began = std::time::Instant::now();
        self.shown = None;
        let frame = match &self.target {
            Target::Surface { surface, config } => match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(f) => Some(f),
                // Set up again once, then drawn on as given: a screen that stays suboptimal is not asked for ever.
                other @ (wgpu::CurrentSurfaceTexture::Suboptimal(_)
                | wgpu::CurrentSurfaceTexture::Outdated
                | wgpu::CurrentSurfaceTexture::Lost) => {
                    drop(other);
                    surface.configure(&self.device, config);
                    match surface.get_current_texture() {
                        wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => Some(f),
                        _ => None,
                    }
                }
                _ => None,
            },
            Target::Offscreen { .. } => None,
        };
        spent.acquired = began.elapsed();
        let began = std::time::Instant::now();
        let (view, screen) = match (&frame, &self.target) {
            (Some(f), Target::Surface { config, .. }) => {
                let d =
                    wgpu::TextureViewDescriptor { format: config.view_formats.first().copied(), ..Default::default() };
                (f.texture.create_view(&d), f.texture.clone())
            }
            (Some(f), _) => (f.texture.create_view(&Default::default()), f.texture.clone()),
            (None, Target::Offscreen { view, texture, .. }) => (view.clone(), texture.clone()),
            (None, Target::Surface { .. }) => return spent,
        };
        let polled = std::time::Instant::now();
        if let Some(t) = &mut self.timing {
            t.begin();
        }
        spent.drawn[4] = polled.elapsed();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let [uploads, glass] = self.draw(&mut encoder, (&view, &screen), painter, clear);
        spent.drawn[1] = uploads;
        spent.drawn[2] = glass;
        if let Target::Offscreen { texture, readback, width, height, .. } = &self.target {
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_row(*width)),
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d { width: *width, height: *height, depth_or_array_layers: 1 },
            );
        }
        if let Some(t) = &mut self.timing {
            t.end(&mut encoder);
        }
        let commands = encoder.finish();
        spent.drawn_up = compared + began.elapsed();
        spent.drawn[3] = began.elapsed().saturating_sub(uploads + glass + spent.drawn[4]);
        let began = std::time::Instant::now();
        self.queue.submit([commands]);
        if let Some(t) = &mut self.timing {
            t.sent();
        }
        spent.sent = began.elapsed();
        let began = std::time::Instant::now();
        if let Some(f) = frame {
            self.queue.present(f);
            self.shown = Some(print);
        }
        spent.presented = began.elapsed();
        spent
    }

    /// Has the GPU's own time over each frame measured, or not; nothing is measured on a GPU that cannot tell it.
    pub fn timed(&mut self, on: bool) {
        if on != self.timing.is_some() {
            self.timing = (on && self.can_time).then(|| Timing::new(&self.device, &self.queue));
        }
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

    /// Has the music's pictures lit at `tier` from the next frame on, as far as the GPU can.
    pub fn light(&mut self, tier: Tier) {
        self.tier = tier;
    }

    fn tier(&self) -> Tier {
        if self.glow.is_some() { self.tier } else { Tier::Bare }
    }

    /// What the log is to say of the pipelines made since last asked, and of frames that waited for one.
    pub fn notes(&mut self) -> Vec<String> {
        let mut notes = std::mem::take(&mut self.scenes.notes);
        notes.extend(self.glow.as_mut().map(|g| std::mem::take(&mut g.scenes.notes)).into_iter().flatten());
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
        self.timing.as_mut().map(Timing::work)
    }

    pub fn read(&self, sink: impl FnOnce(Pixels<'_>)) {
        let Target::Offscreen { readback, width, height, .. } = &self.target else { return };
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        if self.device.poll(wgpu::PollType::wait_indefinitely()).is_err() {
            return;
        }
        if let Ok(bytes) = slice.get_mapped_range() {
            sink(Pixels { bytes: &bytes, stride: padded_row(*width) as usize, width: *width, height: *height });
        }
        readback.unmap();
    }

    /// Draws the music's pictures into the high-range picture and spreads their light, or into the small picture
    /// when they are drawn smaller: where they lie among the shapes and whether lit so, or none when drawn as they are.
    fn small_pictures(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        painter: &Painter,
        quad_bytes: u64,
    ) -> Option<(std::ops::Range<u32>, bool)> {
        let quads = painter.quads();
        let tier = self.tier();
        let shrink = if tier.high() { self.shrink } else { self.shrink.max(tier.shrink() as u32) };
        let within = (shrink > 1 || tier.high()).then(|| scenes_together(quads, painter.spans().map(|[q, ..]| q)));
        let Some(within) = within.flatten() else {
            self.glass.unshrink();
            self.glow.iter_mut().for_each(Glow::rest);
            return None;
        };
        let (w, h) = self.size();
        let small = match self.glow.as_mut().filter(|_| tier.high()) {
            Some(glow) => {
                self.glass.unshrink();
                let lit = Lit::new(&quads[within.start as usize..within.end as usize], (w, h), tier, |p| p);
                glow.begin((&self.device, &self.queue), (w, h), (tier, shrink), &lit)
            }
            None => {
                self.glow.iter_mut().for_each(Glow::rest);
                self.glass.small(&self.device, &self.queue, (w.div_ceil(shrink), h.div_ceil(shrink)))
            }
        };
        let mut pass = open(encoder, &small, wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), self.timing.as_ref());
        self.work.passes += 1;
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..quad_bytes));
        for (class, run) in runs(quads, within.clone()) {
            let Class::Scene(look) = class else { continue };
            let pipeline = match self.glow.as_mut().filter(|_| tier.high()) {
                Some(glow) => glow.scenes.get(look),
                None => self.scenes.get(look),
            };
            let Some(pipeline) = pipeline else { continue };
            pass.set_pipeline(pipeline);
            pass.draw(0..4, run);
            self.work.draws += 1;
        }
        drop(pass);
        if let Some(glow) = self.glow.as_ref().filter(|_| tier.high()) {
            self.work.passes += glow.spread(encoder, self.timing.as_ref());
        }
        Some((within, tier.high()))
    }

    fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        (view, screen): (&wgpu::TextureView, &wgpu::Texture),
        painter: &mut Painter,
        clear: u32,
    ) -> [std::time::Duration; 2] {
        let began = std::time::Instant::now();
        let fresh = std::mem::take(&mut self.fresh);
        self.upload_videos(painter);
        painter.pictures.pending(fresh, |[x, y, width, height], pixels| {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.pictures,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
        });
        painter.fonts.most = self.device.limits().max_texture_dimension_2d as usize;
        let grown = self.atlas.height() as usize != painter.fonts.height;
        if grown {
            self.atlas = atlas_texture(&self.device, painter.fonts.height);
            self.views[0] = self.atlas.create_view(&Default::default());
            self.bind_group = bind(&self.device, &self.layout, &self.viewport, &self.views, (&self.film, &self.waves));
        }
        if let Some((row, pixels)) = painter.atlas_update(fresh || grown) {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y: row as u32, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ATLAS as u32), rows_per_image: None },
                wgpu::Extent3d { width: ATLAS as u32, height: (pixels.len() / ATLAS) as u32, depth_or_array_layers: 1 },
            );
        }
        let (regrown, w) = self.waves.send(&self.device, &self.queue, &painter.waves);
        if regrown {
            self.bind_group = bind(&self.device, &self.layout, &self.viewport, &self.views, (&self.film, &self.waves));
            self.work.bound += 1;
        }
        let quads = painter.quads();
        let glyphs = painter.glyphs();
        let (quad_bytes, q) = self.instances.send(&self.device, &self.queue, bytemuck::cast_slice(quads));
        let (glyph_bytes, g) = self.glyphs.send(&self.device, &self.queue, bytemuck::cast_slice(glyphs));
        let (pic_bytes, p) = self.pics.send(&self.device, &self.queue, bytemuck::cast_slice(painter.pics()));
        self.work.frames += 1;
        self.work.bytes += q + g + p + w;
        let [r, g, b, _] = clear.to_le_bytes().map(|c| srgb_to_linear(f64::from(c) / 255.0));
        let uploaded = began.elapsed();
        let began = std::time::Instant::now();
        // With panes of glass the frame goes to a picture they can look at, and from there to the screen.
        let scene = if painter.panes().is_empty() {
            self.glass.rest();
            None
        } else {
            let (panes, clear) = (painter.panes(), painter.any_clear());
            self.glass.begin(&self.device, &self.queue, self.size(), (panes, clear), self.seen)
        };
        let glass = began.elapsed();
        self.work.bound += std::mem::take(&mut self.glass.bound);
        self.work.passes += self.film.develop(encoder, self.timing.as_ref());
        let small = self.small_pictures(encoder, painter, quad_bytes);
        let onto = scene.as_ref().unwrap_or(view);
        let timing = self.timing.as_ref();
        let mut pass = open(encoder, onto, wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }), timing);
        if scene.is_some() {
            self.glass.fit_pass(&mut pass);
        }
        self.work.passes += 1;
        pass.set_bind_group(0, &self.bind_group, &[]);
        for (n, [q, p, g]) in painter.spans().enumerate() {
            if let Some((panes, clear)) = painter.sheet(n) {
                drop(pass);
                let under = &painter.panes()[panes.start as usize..panes.end as usize];
                self.glass.blur(encoder, under, clear, timing, self.seen.then_some(screen));
                pass = open(encoder, onto, wgpu::LoadOp::Load, timing);
                self.glass.fit_pass(&mut pass);
                self.work.passes += 1;
                pass.set_bind_group(0, &self.bind_group, &[]);
                self.glass.draw(&mut pass, panes, clear);
                self.work.draws += 1;
            }
            if !q.is_empty() {
                pass.set_vertex_buffer(0, self.instances.slice(..quad_bytes));
                for (class, run) in runs(quads, q) {
                    if let (Class::Scene(_), Some((within, high))) = (class, &small)
                        && within.start <= run.start
                        && run.end <= within.end
                    {
                        if run.start == within.start {
                            let size = self.size();
                            let rect = small_rect(&quads[within.start as usize..within.end as usize], size);
                            match self.glow.as_ref().filter(|_| *high) {
                                Some(glow) => glow.finish(&mut pass, rect, size),
                                None => self.glass.stretch(&mut pass, rect, size),
                            }
                            pass.set_bind_group(0, &self.bind_group, &[]);
                            pass.set_vertex_buffer(0, self.instances.slice(..quad_bytes));
                            self.work.draws += 1;
                        }
                        continue;
                    }
                    let pipeline = match class {
                        Class::Plain => &self.plain_pipeline,
                        Class::Shapes => &self.pipeline,
                        Class::Scene(look) => match self.scenes.get(look) {
                            Some(p) => p,
                            None => continue,
                        },
                    };
                    pass.set_pipeline(pipeline);
                    pass.draw(0..4, run);
                    self.work.draws += 1;
                }
            }
            if !p.is_empty() {
                pass.set_pipeline(&self.pic_pipeline);
                pass.set_vertex_buffer(0, self.pics.slice(..pic_bytes));
                pass.draw(0..4, p);
                self.work.draws += 1;
            }
            if !g.is_empty() {
                pass.set_pipeline(&self.glyph_pipeline);
                pass.set_vertex_buffer(0, self.glyphs.slice(..glyph_bytes));
                pass.draw(0..4, g);
                self.work.draws += 1;
            }
        }
        drop(pass);
        if scene.is_some() {
            self.glass.show(encoder, view, timing);
        }
        [uploaded, glass]
    }
}

/// A pass that draws onto `view`, over what is there or over a colour.
pub(crate) fn open<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    timing: Option<&Timing>,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: timing.and_then(|t| t.pass(Kind::Drawing)),
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// The GPU, asked for before there is a window to draw in: a phone takes 70 ms to hand it over, and as long
/// to bring the window, so the two can run side by side.
#[derive(Debug)]
pub struct Early {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Early {
    pub fn new(backends: wgpu::Backends) -> Result<Self, RendererError> {
        let instance = instance(backends);
        let adapter = adapter(&instance, None)?;
        let (device, queue) = device(&adapter)?;
        Ok(Self { instance, adapter, device, queue })
    }
}

/// The GPU's driver for `backends`, without the debug layers' and GL debug callbacks' cost in a release.
fn instance(backends: wgpu::Backends) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends;
    desc.flags = wgpu::InstanceFlags::from_build_config();
    if !cfg!(debug_assertions) {
        desc.backend_options.gl.debug_fns = wgpu::GlDebugFns::Disabled;
    }
    wgpu::Instance::new(desc)
}

/// `want` if the screen has it; else the nearest it has that never tears, then FIFO, which every screen has.
/// Unasked, desktops take the newest frame at each refresh (mailbox) and phones wait their turn.
fn present_mode(modes: &[wgpu::PresentMode], want: Option<wgpu::PresentMode>) -> wgpu::PresentMode {
    use wgpu::PresentMode as P;
    let phone = cfg!(any(target_os = "android", target_os = "ios"));
    let want = want.unwrap_or(if phone || !modes.contains(&P::Mailbox) { P::AutoVsync } else { P::Mailbox });
    let near: &[P] = match want {
        P::Mailbox => &[P::Mailbox],
        P::Immediate | P::AutoNoVsync => &[P::Immediate, P::Mailbox],
        P::FifoRelaxed => &[P::FifoRelaxed],
        P::AutoVsync => return P::AutoVsync,
        _ => &[],
    };
    near.iter().copied().find(|m| modes.contains(m)).unwrap_or(P::Fifo)
}

/// Whether presenting as `mode` leaves the app to space its frames.
fn paces(mode: wgpu::PresentMode) -> bool {
    matches!(mode, wgpu::PresentMode::Mailbox | wgpu::PresentMode::Immediate | wgpu::PresentMode::AutoNoVsync)
}

fn device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), RendererError> {
    block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        required_features: adapter.features() & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::PIPELINE_CACHE),
        ..Default::default()
    }))
    .map_err(RendererError::Device)
}

fn adapter(instance: &wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<wgpu::Adapter, RendererError> {
    block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: surface,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))
    .map_err(RendererError::Adapter)
}

fn padded_row(width: u32) -> u32 {
    (width * 4).div_ceil(ROW_ALIGN) * ROW_ALIGN
}

fn offscreen_target<'w>(device: &wgpu::Device, width: u32, height: u32) -> Target<'w> {
    let (width, height) = (width.max(1), height.max(1));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: OFFSCREEN_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(padded_row(width)) * u64::from(height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    Target::Offscreen { texture, view, readback, width, height }
}

/// Shapes of one kind on the GPU, with a copy of what was last sent: a frame in which one shape moved sends that
/// one alone, not the page's every shape again.
#[derive(Debug)]
pub(crate) struct Instances {
    buffer: wgpu::Buffer,
    sent: Vec<u8>,
}

impl Instances {
    pub(crate) fn new(device: &wgpu::Device, bytes: usize) -> Self {
        Self { buffer: instance_buffer(device, bytes), sent: Vec::new() }
    }

    /// Sends what of `data` differs from what was sent before; returns the bytes it takes, and those written.
    pub(crate) fn send(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) -> (u64, u64) {
        if data.len() as u64 > self.buffer.size() {
            self.buffer = instance_buffer(device, data.len().next_power_of_two());
            self.sent.clear();
        }
        let mut written = 0;
        for run in changed(&self.sent, data) {
            written += run.len() as u64;
            queue.write_buffer(&self.buffer, run.start as u64, &data[run]);
        }
        self.sent.clear();
        self.sent.extend_from_slice(data);
        (data.len() as u64, written)
    }

    pub(crate) fn slice<S: std::ops::RangeBounds<wgpu::BufferAddress>>(&self, bounds: S) -> wgpu::BufferSlice<'_> {
        self.buffer.slice(bounds)
    }
}

fn instance_buffer(device: &wgpu::Device, bytes: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The screen's own format and the one drawn through: an sRGB view, so the words' edges blend in linear light even
/// where the screen offers no sRGB format of its own (thin, fuzzy light words on dark otherwise). A driver that
/// cannot give a view of another format (`views` false) is drawn in its own format, as it always was.
fn surface_formats(
    offered: &[wgpu::TextureFormat],
    default: wgpu::TextureFormat,
    views: bool,
) -> (wgpu::TextureFormat, wgpu::TextureFormat) {
    match offered.iter().find(|f| f.has_srgb_suffix()) {
        Some(&f) => (f, f),
        None if views => (default, default.add_srgb_suffix()),
        None => (default, default),
    }
}

fn block_on<F: Future>(f: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut f = std::pin::pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::park();
    }
}

/// A videos' colours or hazes in the shapes' bindings: one layer for each video.
fn plane_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    }
}

/// Bytes of a texture without mipmaps or multisampling, as all of these are.
pub(crate) fn bytes(t: &wgpu::Texture) -> u64 {
    let texel = t.format().block_copy_size(None).unwrap_or(4);
    u64::from(t.width()) * u64::from(t.height()) * u64::from(t.depth_or_array_layers()) * u64::from(texel)
}

/// The glyph atlas on the GPU, `rows` high.
fn atlas_texture(device: &wgpu::Device, rows: usize) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: ATLAS as u32, height: rows as u32, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    viewport: &wgpu::Buffer,
    [atlas, pictures]: &[wgpu::TextureView; 2],
    (film, waves): (&Film, &crate::wave::Gpu),
) -> wgpu::BindGroup {
    let [colours, haze] = film.views();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: viewport.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(atlas) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(pictures) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&colours) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&haze) },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&film.sampler) },
            wgpu::BindGroupEntry { binding: 6, resource: film.sizes.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&waves.view) },
            wgpu::BindGroupEntry { binding: 8, resource: waves.places.as_entire_binding() },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_without_an_srgb_format_is_still_drawn_through_an_srgb_view() {
        use wgpu::TextureFormat::{Bgra8Unorm, Rgba8Unorm, Rgba8UnormSrgb};
        assert_eq!(surface_formats(&[Rgba8Unorm, Rgba8UnormSrgb], Rgba8Unorm, true), (Rgba8UnormSrgb, Rgba8UnormSrgb));
        assert_eq!(surface_formats(&[Rgba8Unorm], Rgba8Unorm, true), (Rgba8Unorm, Rgba8UnormSrgb));
        assert_eq!(surface_formats(&[Bgra8Unorm], Bgra8Unorm, true).1, wgpu::TextureFormat::Bgra8UnormSrgb);
        // A driver that refuses a view of another format would refuse the whole screen: it keeps its own.
        assert_eq!(surface_formats(&[Rgba8Unorm], Rgba8Unorm, false), (Rgba8Unorm, Rgba8Unorm));
    }

    /// Two hundred sizes, each drawn with a pane of glass: what the GPU holds after them is what it held after the
    /// first few, and a size of nothing draws nothing.
    #[test]
    fn resizes_leave_the_gpu_as_they_found_it() {
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(96, 64) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut held = Vec::new();
        for n in 0..200u32 {
            let (w, h) = (64 + n % 97, 48 + n * 7 % 61);
            r.resize(w, h);
            p.begin(1.0);
            p.rect(0.0, 0.0, w as f32, h as f32, 0.0, 0xff10_2030);
            p.glass(4.0, 4.0, 40.0, 30.0, 6.0, 0x40ff_ffff, 0x2000_0000, 1.0);
            r.render(&mut p, 0);
            // A GPU works behind the frames handed to it and lets go of a size's pictures only once it has drawn
            // the last frame that used them: what it holds is counted when it has caught up.
            let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
            let report = r.device.generate_allocator_report();
            held.push(report.map_or(0, |a| a.allocations.len()));
        }
        assert_eq!(r.work().frames, 200);
        let most = held[5..].iter().max().copied().unwrap_or(0);
        eprintln!("GPU allocations after 5 sizes {}, after 200 up to {most}", held[4]);
        assert!(most <= held[4] + 20, "allocations after 5 sizes {}, after 200 up to {most}", held[4]);
        r.resize(0, 0);
        assert_ne!(r.size(), (0, 0), "a size of nothing keeps the last target, drawn on by no one");
    }

    /// A window dragged through sixty sizes: the pictures behind glass are made a few times, not sixty, each frame is
    /// at its size, and once the size rests they are made at exactly it and draw the very same frame.
    #[test]
    fn a_live_resize_makes_the_glass_pictures_a_few_times() {
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(320, 240) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut draw = |r: &mut Renderer<'_>, (w, h): (u32, u32)| {
            r.resize(w, h);
            p.begin(1.0);
            p.rect(0.0, 0.0, w as f32, h as f32, 0.0, 0xff10_2030);
            p.rect(w as f32 - 60.0, h as f32 - 50.0, 50.0, 40.0, 8.0, 0xffe0_8040);
            p.glass(w as f32 - 90.0, h as f32 - 70.0, 90.0, 70.0, 6.0, 0x40ff_ffff, 0x2000_0000, 1.0);
            r.render(&mut p, 0);
        };
        draw(&mut r, (320, 240));
        let first = r.glass.keeping.rebuilt;
        let mut size = (320, 240);
        for n in 1..=60u32 {
            size = if n % 7 == 0 { (size.0 - 9, size.1 - 4) } else { (size.0 + 6, size.1 + 3) };
            draw(&mut r, size);
            assert_eq!(r.size(), size);
        }
        let during = r.glass.keeping.rebuilt - first;
        let moving = pixels(&r);
        std::thread::sleep(crate::behind::RESIZE_REST);
        draw(&mut r, size);
        let rested = pixels(&r);
        eprintln!(
            "glass pictures made {during} times over 60 sizes, then {} once rested",
            r.glass.keeping.rebuilt - first - during
        );
        assert!(during <= 4, "made {during} times over 60 sizes");
        assert_eq!(r.glass.keeping.rebuilt, first + during + 1, "made at exactly the size once it rests");
        assert_eq!(r.size(), size);
        let most = moving.iter().zip(&rested).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(moving.len() == rested.len() && most <= 2, "drawn on larger pictures it differs by up to {most}");
    }

    /// Prepare's ground: the sun stands over the horizon, and a hit lights the floor's lines.
    #[test]
    fn the_neon_floor_lights_up_on_the_hit() {
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(320, 180) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut shot = |hit: f32| {
            p.begin(1.0);
            p.vapor((0.0, 0.0, 320.0, 180.0), 3.0, [0.5, 0.3, 0.2, hit], [0xff40_1060, 0xffff_4fa8, 0xff4f_d8ff]);
            r.render(&mut p, 0);
            pixels(&r)
        };
        let (rest, hit) = (shot(0.0), shot(1.0));
        let floor = |px: &[u8]| {
            px[150 * 320 * 4..].chunks(4).map(|c| c[..3].iter().map(|&v| u64::from(v)).sum::<u64>()).sum::<u64>()
        };
        assert!(floor(&hit) > floor(&rest) * 9 / 8, "{} {}", floor(&hit), floor(&rest));
        let sun = (105 * 320 + 227) * 4;
        assert!(rest[sun..sun + 3].iter().any(|&v| v > 60), "the sun is up: {:?}", &rest[sun..sun + 4]);
    }

    /// Beams and glows are light: they add up where they cross, fade from the lens to the far end and from the
    /// axis to the edge, and leave the room black beyond them and outside where they are cut.
    #[test]
    fn light_adds_up_and_falls_off() {
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(200, 100) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut shot = |n: usize| {
            p.begin(1.0);
            p.rect(0.0, 0.0, 200.0, 100.0, 0.0, 0xff00_0000);
            for _ in 0..n {
                p.beam((20.0, 50.0), (180.0, 50.0), (4.0, 30.0), (0.0, 1.0), 0x80ff_ffff, [0.0, 0.0, 150.0, 100.0]);
                p.halo((175.0, 50.0), (15.0, 0.0), (0.0, 8.0), 0.5, 0x80ff_ffff, [0.0, 0.0, 200.0, 100.0]);
            }
            r.render(&mut p, 0);
            let px = pixels(&r);
            move |x: usize, y: usize| px[(y * 200 + x) * 4 + 1]
        };
        let one = shot(1);
        let two = shot(2);
        assert!(one(30, 50) > one(120, 50), "brighter near the lens: {} {}", one(30, 50), one(120, 50));
        assert!(one(100, 50) > one(100, 60) && one(100, 60) > one(100, 66), "softer off the axis");
        assert!(one(100, 5) <= 1 && one(155, 50) <= 1 && one(5, 50) <= 1, "dark past its edge, its cut and its lens");
        assert!(two(60, 50) > one(60, 50) + 8, "two add up: {} {}", two(60, 50), one(60, 50));
        assert!(one(175, 50) > 20 && one(175, 50) > one(185, 50) && one(175, 62) <= 1, "the glow is an ellipse");
    }

    #[test]
    fn rows_are_padded_for_copies() {
        assert_eq!(padded_row(64), 256);
        assert_eq!(padded_row(65), 512);
        assert_eq!(padded_row(1920), 7680);
    }

    /// Held by every test that opens a GPU: two devices at once in one process have crashed a software adapter.
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn gpu() -> std::sync::MutexGuard<'static, ()> {
        GPU.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn pixels(r: &Renderer<'_>) -> Vec<u8> {
        let mut out = Vec::new();
        r.read(|p| {
            for row in p.bytes.chunks(p.stride).take(p.height as usize) {
                out.extend_from_slice(&row[..p.width as usize * 4]);
            }
        });
        out
    }

    /// Every look of the music's pictures, each with a warp, and shapes of other kinds between them.
    fn looks(p: &mut Painter) {
        p.begin(1.0);
        p.rect(0.0, 0.0, 320.0, 256.0, 0.0, 0xff10_2030);
        for look in 0..20u32 {
            let (x, y) = ((look % 5) as f32 * 64.0, (look / 5) as f32 * 64.0);
            let colours = [0xff30_80e0, 0xc0e0_4080, 0xff40_e0a0];
            p.scene((x, y, 64.0, 64.0), 10.0, (look, look % 6), 0.37, 3.25, [0.6, 0.4, 0.7, 0.9], colours, 0.5);
            p.bubble(x + 20.0, y + 20.0, 9.0, 8.0, 0x80ff_ffff, 0.5, (0.1, 0.2), 0.3);
        }
    }

    /// The nice values of this process's threads named `name`, from /proc.
    #[cfg(target_os = "linux")]
    fn nice_of(name: &str) -> Vec<i64> {
        let Ok(tasks) = std::fs::read_dir("/proc/self/task") else { return Vec::new() };
        tasks
            .flatten()
            .filter_map(|t| {
                let comm = std::fs::read_to_string(t.path().join("comm")).ok()?;
                if comm.trim() != name {
                    return None;
                }
                let stat = std::fs::read_to_string(t.path().join("stat")).ok()?;
                // The fields after the name in parentheses; the nice value is the 19th field of the whole line.
                stat.rsplit_once(") ")?.1.split(' ').nth(16)?.parse().ok()
            })
            .collect()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn looks_are_made_ahead_behind_the_screens_thread() {
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(320, 256) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        looks(&mut p);
        r.render(&mut p, 0);
        r.scenes.settle();
        // Other tests' renderers may have threads of the name too, not yet past the pipeline for any look.
        let nice = nice_of("pictures");
        assert!(nice.contains(&10), "the looks' pipelines are made at the screen's priority: {nice:?}");
    }

    #[test]
    fn each_look_drawn_by_its_own_pipeline_looks_the_same() {
        // A machine with no GPU, not even one in software, has nothing to compare.
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(320, 256) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        looks(&mut p);
        r.scenes.own_looks = false;
        r.render(&mut p, 0);
        let any = pixels(&r);
        let work = r.work();
        r.scenes.own_looks = true;
        r.render(&mut p, 0);
        r.scenes.settle();
        r.render(&mut p, 0);
        let own = pixels(&r);
        let off: Vec<u8> = any.iter().zip(&own).map(|(a, b)| a.abs_diff(*b)).collect();
        let most = off.iter().copied().max().unwrap_or(0);
        let many = off.iter().filter(|d| **d > 0).count();
        assert!(most <= 3 && many * 50 <= off.len(), "{many} values differ, by up to {most}");
        // One plain backdrop, then a picture and a bubble for each look: a draw each, in one pass.
        assert_eq!(work, Work { frames: 1, draws: 41, passes: 1, bytes: 41 * 48, bound: 0 });
    }
    /// A page of `(w, h)` with the music's picture of `look` over it, or none, and a bar over that.
    fn music_page(p: &mut Painter, (w, h): (f32, f32), look: Option<u32>) {
        p.begin(1.0);
        p.rect(0.0, 0.0, w, h, 0.0, 0xff10_2030);
        let colours = [0xff30_80e0, 0xc0e0_4080, 0xff40_e0a0];
        let Some(look) = look else { return };
        p.scene((0.0, 0.0, w, h), 0.0, (look, 0), 0.37, 3.25, [0.6, 0.4, 0.7, 0.9], colours, 0.45);
        p.rect(20.0, h - 60.0, w * 0.5, 10.0, 5.0, 0xffff_ffff);
    }

    /// Each look over a small page, drawn as it is and halved then stretched: alike, and the bar over it sharp.
    #[test]
    fn the_music_drawn_smaller_looks_alike() {
        let (w, h) = (216.0, 464.0);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w as u32, h as u32) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut worst = (0.0f64, 0);
        for look in 0..20u32 {
            let mut drawn = Vec::new();
            for times in [1, 2] {
                r.shrink_pictures(times);
                music_page(&mut p, (w, h), Some(look));
                r.render(&mut p, 0);
                r.scenes.settle();
                r.render(&mut p, 0);
                drawn.push(pixels(&r));
            }
            let off = drawn[0].iter().zip(&drawn[1]).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>();
            let off = off / drawn[0].len() as f64;
            if off > worst.0 {
                worst = (off, look);
            }
            // The bar drawn over the pictures stays sharp: it is not drawn smaller.
            let at = ((h as usize - 55) * w as usize + 60) * 4;
            assert_eq!(drawn[1][at..at + 3], drawn[0][at..at + 3], "look {look}");
        }
        assert!(worst.0 < 12.0, "look {} differs by {:.2} drawn halved", worst.1, worst.0);
    }

    /// A page with a picture lit at each tier: the passes each runs, the pictures each holds, and how alike they look.
    #[test]
    fn each_tier_of_light_runs_its_passes_and_looks_alike() {
        let (w, h) = (216.0, 464.0);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w as u32, h as u32) else { return };
        if r.glow.is_none() {
            return;
        }
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut drawn = Vec::new();
        for (tier, passes) in [(Tier::Full, 12), (Tier::Lean, 10), (Tier::Bare, 2)] {
            r.light(tier);
            music_page(&mut p, (w, h), Some(15));
            r.render(&mut p, 0);
            r.scenes.settle();
            r.glow.as_mut().unwrap().scenes.settle();
            r.render(&mut p, 0);
            let px = pixels(&r);
            assert!(px.chunks(4).any(|c| c[..3].iter().any(|v| *v > 40)), "{tier:?}: the picture shows");
            let work = r.work();
            assert_eq!(work.passes, passes * 2, "{tier:?}: the picture, its light's passes, then the page");
            drawn.push((px, r.glow.as_ref().unwrap().bytes()));
        }
        let off =
            |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64;
        assert!(off(&drawn[0].0, &drawn[1].0) < 10.0, "lean looks like full: {:.2}", off(&drawn[0].0, &drawn[1].0));
        assert!(off(&drawn[0].0, &drawn[2].0) < 24.0, "bare like full: {:.2}", off(&drawn[0].0, &drawn[2].0));
        // The bar over the pictures is drawn after them, as it is, at every tier.
        let at = ((h as usize - 55) * w as usize + 60) * 4;
        assert!(drawn.iter().all(|d| d.0[at..at + 3] == drawn[0].0[at..at + 3]));
        let bytes = drawn.iter().map(|d| d.1).collect::<Vec<_>>();
        assert!(bytes[0] > bytes[1] && bytes[1] > 0 && bytes[2] == 0, "smaller pictures down the tiers: {bytes:?}");
        // A page without the pictures lets go of the light's pictures.
        r.light(Tier::Full);
        music_page(&mut p, (w, h), None);
        r.render(&mut p, 0);
        assert_eq!(r.glow.as_ref().unwrap().bytes(), 0);
    }

    /// How long the GPU takes for each look over a whole phone's page, as it is and smaller: run by hand.
    #[test]
    #[ignore = "a measurement with the GPU's timestamps, not a check"]
    fn the_music_drawn_smaller_takes_a_fraction_of_the_work() {
        let (w, h) = (1080.0, 2316.0);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w as u32, h as u32) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut took = [std::time::Duration::ZERO; 4];
        for look in 0..20u32 {
            for (k, times) in [1, 2, 3, 0].into_iter().enumerate() {
                r.shrink_pictures(times);
                music_page(&mut p, (w, h), (times > 0).then_some(look));
                r.render(&mut p, 0);
                r.scenes.settle();
                r.timed(true);
                for _ in 0..3 {
                    r.render(&mut p, 0);
                    let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
                }
                let gpu = r.gpu_work().unwrap_or_default();
                took[k] += std::time::Duration::from_nanos(gpu.ns[0] / u64::from(gpu.frames.max(1)));
                r.timed(false);
            }
        }
        let ms = took.map(|t| t.as_secs_f64() * 1e3 / 20.0);
        println!(
            "every look over a page, the GPU drawing: {:.2} ms as it is, {:.2} ms halved, {:.2} ms a third, \
             {:.2} ms without them, in software",
            ms[0], ms[1], ms[2], ms[3]
        );
    }

    /// How long the GPU takes for a look over a whole phone's page at each tier of light: run by hand.
    #[test]
    #[ignore = "a measurement with the GPU's timestamps, not a check"]
    fn each_tier_of_light_takes_less_of_the_gpu() {
        let (w, h) = (1080.0, 2316.0);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w as u32, h as u32) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let looks = [0, 8, 14, 15, 17, 18];
        for tier in [Tier::Full, Tier::Lean, Tier::Bare] {
            r.light(tier);
            let mut took = std::time::Duration::ZERO;
            for look in looks {
                music_page(&mut p, (w, h), Some(look));
                r.render(&mut p, 0);
                r.scenes.settle();
                r.glow.iter_mut().for_each(|g| g.scenes.settle());
                r.timed(true);
                for _ in 0..3 {
                    r.render(&mut p, 0);
                    let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
                }
                let gpu = r.gpu_work().unwrap_or_default();
                took += std::time::Duration::from_nanos(gpu.ns[0] / u64::from(gpu.frames.max(1)));
                r.timed(false);
            }
            println!(
                "{tier:?}: {:.2} ms a frame over a page, in software",
                took.as_secs_f64() * 1e3 / looks.len() as f64
            );
        }
    }

    /// A decoded frame of stripes and a ramp, so that a blur and a cut show in the pixels.
    fn test_frame(w: u32, h: u32, shift: u32) -> crate::VideoFrame {
        let luma = (0..w * h).map(|i| (((i % w + shift) / 16 % 2) * 160 + (i / w) * 60 / h + 16) as u8).collect();
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let chroma = (0..cw * ch).flat_map(|i| [(i % cw * 255 / cw) as u8, (i / cw * 255 / ch) as u8]).collect();
        crate::VideoFrame {
            width: w,
            height: h,
            luma,
            luma_stride: w,
            chroma,
            chroma_stride: cw * 2,
            fresh: true,
            ..Default::default()
        }
    }

    /// The full-screen video as the phone shows it: fitted to the width over its blurred ground, words over it.
    fn full_screen(p: &mut Painter, (w, h): (f32, f32)) {
        p.begin(1.0);
        p.video_ground(0, [0.0, 0.0, w, h], 0.0, 0xff60_6060);
        let fh = w * 720.0 / 1280.0;
        p.video(0, 0.0, (h - fh) * 0.5, w, fh, 0.0, 0xffff_ffff);
        p.rect(60.0, h - 200.0, w - 120.0, 10.0, 5.0, 0xffff_ffff);
    }

    #[test]
    fn a_videos_picture_is_turned_and_blurred_once_not_for_each_frame_of_the_screen() {
        let (w, h) = (432.0, 928.0);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w as u32, h as u32) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.videos[0] = Some(test_frame(1280, 720, 0));
        full_screen(&mut p, (w, h));
        r.render(&mut p, 0);
        assert_eq!(r.work().passes, 3, "a new picture: turned to colours, its haze made, then the page");
        r.render(&mut p, 0);
        assert_eq!(r.work().passes, 1, "no new picture: the page alone, nothing blurred again");
        assert_eq!(r.film.haze_size(), (160, 96), "the ground is blurred at an eighth of the planes' 1280x768");
        p.videos[1] = Some(test_frame(640, 360, 3));
        p.videos[0].as_mut().unwrap().fresh = true;
        r.render(&mut p, 0);
        assert_eq!(r.work().passes, 5, "two videos fading into each other: two passes for each new picture");
        let px = pixels(&r);
        let at = |x: u32, y: u32| px[((y * w as u32 + x) * 4) as usize] as i32;
        // The sharp picture keeps its 16-texel stripes; the ground above it is a haze with no stripe left in it.
        let mid = (h * 0.5) as u32;
        let sharp = (100..140).map(|x| at(x, mid)).max().unwrap() - (100..140).map(|x| at(x, mid)).min().unwrap();
        let soft = (100..140).map(|x| at(x, 40)).max().unwrap() - (100..140).map(|x| at(x, 40)).min().unwrap();
        assert!(sharp > 80 && soft < 20, "stripes {sharp} sharp, {soft} in the ground");
    }

    /// How long a phone-sized frame with a full-screen video takes in software, between and with new pictures: run by
    /// hand, as the measure of what the video costs.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn a_full_screen_video_costs_the_gpu_little_between_its_pictures() {
        let (w, h) = (1080.0, 2316.0);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w as u32, h as u32) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut took = [0.0f64; 3];
        // Wall time in software, where the GPU is the CPU: the first frame of each kind is left out as warming up.
        for (k, video) in [(0, false), (1, true), (2, true)] {
            for n in 0..9 {
                if video && (k == 1 || n == 0) {
                    p.videos[0] = Some(test_frame(1280, 720, n));
                }
                if video {
                    full_screen(&mut p, (w, h));
                } else {
                    p.begin(1.0);
                    p.rect(0.0, 0.0, w, h, 0.0, 0xff10_2030);
                }
                let began = std::time::Instant::now();
                r.render(&mut p, 0);
                let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
                if n > 0 {
                    took[k] += began.elapsed().as_secs_f64() * 1e3 / 8.0;
                }
            }
        }
        println!(
            "a 1080x2316 frame drawn in software: {:.2} ms with no video, {:.2} ms with a full-screen \
             video bringing a new picture every frame, {:.2} ms between its pictures",
            took[0], took[1], took[2]
        );
    }

    /// A library page as the phone shows it: bubbles adrift on a ground, rows of tracks with covers and two lines
    /// of words, a bar of glass at the head and one at the foot with buttons on it. Bubble 0 is at `drift`.
    fn library(p: &mut Painter, (w, h): (f32, f32), drift: f32, glass: bool) {
        let title = crate::Style::new(15.0, crate::Weight::Bold, 0xffff_ffff);
        let artist = crate::Style::new(13.0, crate::Weight::Regular, 0xc0ff_ffff);
        p.begin(1.0);
        p.floor(0xff10_1828);
        p.gradient(0.0, 0.0, w, h, 0.0, 0xff20_2848, 0xff10_1020, 0.0, 0);
        for n in 0..24 {
            let (x, y) = ((n * 97 % 500) as f32 + if n == 0 { drift } else { 0.0 }, (n * 211 % 1100) as f32);
            p.bubble(x, y, 30.0, 30.0, 0x40ff_ffff, 0.5, (0.2, -0.3), n as f32 * 0.1);
        }
        p.layer();
        for row in 0..12u64 {
            let y = 90.0 + row as f32 * 80.0;
            p.rect(8.0, y, w - 16.0, 72.0, 12.0, 0x30ff_ffff);
            p.outlined(w - 60.0, y + 24.0, 24.0, 24.0, 12.0, 0x40ff_ffff, 1.0, 0x80ff_ffff);
            for k in 0..14 {
                p.disc(90.0 + k as f32 * 6.0, y + 64.0, 2.0, 0x60ff_ffff, 0x00ff_ffff);
            }
            p.picture(row, 16.0, y + 6.0, 60.0, 60.0, 8.0, 0xffff_ffff);
            p.text_in(88.0, y + 28.0, w - 160.0, title, "A song with a fairly long title");
            p.text_in(88.0, y + 50.0, w - 160.0, artist, "Someone who sang it");
        }
        if glass {
            p.glass(0.0, 0.0, w, 72.0, 0.0, 0x40ff_ffff, 0x2000_0000, 1.0);
        }
        p.text(16.0, 44.0, title, "Library");
        if glass {
            p.glass(0.0, h - 90.0, w, 90.0, 24.0, 0x40ff_ffff, 0x2000_0000, 1.0);
        }
        for k in 0..5 {
            p.disc(54.0 + k as f32 * 108.0, h - 45.0, 22.0, 0x80ff_ffff, 0x20ff_ffff);
        }
    }

    fn library_painter() -> Painter {
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        for key in 0..12u64 {
            let rgba: Vec<u8> = (0..64 * 64 * 4).map(|i| (i as u64 * (key + 3) % 251) as u8).collect();
            p.pictures.set(key, 64, 64, &rgba);
        }
        p
    }

    /// Glass over bubbles that drift: the part looked at copied from the screen draws the very pixels a frame drawn
    /// whole into a picture of its own does, and after the first frame no bind group is made again.
    #[test]
    fn glass_copying_what_it_looks_at_draws_what_a_whole_frame_does_and_binds_nothing_new() {
        let (w, h) = (270.0, 580.0);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w as u32, h as u32) else { return };
        let mut p = library_painter();
        library(&mut p, (w, h), 0.0, true);
        r.render(&mut p, 0);
        r.scenes.settle();
        r.work();
        for n in 1..4 {
            library(&mut p, (w, h), n as f32 * 7.0, true);
            r.seen = true;
            r.render(&mut p, 0);
            let copied = pixels(&r);
            let work = r.work();
            assert_eq!(work.bound, 0, "frame {n}: a bubble moved, nothing to bind anew");
            assert!(work.bytes <= 48, "frame {n}: {} bytes sent for one bubble moved", work.bytes);
            r.seen = false;
            r.render(&mut p, 0);
            assert!(copied == pixels(&r), "frame {n}: glass over a copy differs from the frame drawn whole");
            r.work();
        }
    }

    /// Where a library frame's time on the CPU goes when one bubble moves, and what it makes and sends: run by
    /// hand. Software-GPU time inside submit is not a phone's, so only the parts before it are compared.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn a_library_frame_with_one_bubble_moved_costs_the_cpu_little() {
        let (w, h) = (540.0, 1158.0);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w as u32, h as u32) else { return };
        let mut p = library_painter();
        for glass in [true, false] {
            for n in 0..3 {
                library(&mut p, (w, h), n as f32, glass);
                r.render(&mut p, 0);
                r.scenes.settle();
            }
            r.work();
            let frames = 300;
            let mut sum = [0.0f64; 7];
            for n in 0..frames {
                library(&mut p, (w, h), 3.0 + n as f32 * 0.5, glass);
                let began = std::time::Instant::now();
                std::hint::black_box(p.fingerprint(0));
                sum[0] += began.elapsed().as_secs_f64();
                let s = r.render(&mut p, 0);
                for (k, d) in [s.drawn_up, s.drawn[1], s.drawn[2], s.drawn[3], s.sent].iter().enumerate() {
                    sum[k + 1] += d.as_secs_f64();
                }
                let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
            }
            let work = r.work();
            let us = sum.map(|t| t * 1e6 / f64::from(frames));
            println!(
                "a library frame {}, {} quads, {} glyphs, {} pictures: {:.0} us fingerprint, {:.0} us drawn up ({:.0} \
                 copying to the GPU, {:.0} readying glass, {:.0} writing commands), {:.0} us submitted in software",
                if glass { "with glass" } else { "without glass" },
                p.quads().len(),
                p.glyphs().len(),
                p.pics().len(),
                us[0],
                us[1],
                us[2],
                us[3],
                us[4],
                us[5]
            );
            let f = u64::from(work.frames.max(1));
            println!(
                "each frame: {} draws, {} passes, {} bytes sent, {} bind groups made",
                u64::from(work.draws) / f,
                u64::from(work.passes) / f,
                work.bytes / f,
                u64::from(work.bound) / f
            );
        }
    }

    /// A flat frame of one grey, studio range, or a made-up colourful one with gradients, hard edges and patches.
    fn words_frame(grey: Option<u8>) -> crate::VideoFrame {
        let (w, h) = (640u32, 360u32);
        let y_of = |x: u32, y: u32| match grey {
            Some(g) => g,
            None if (200..300).contains(&x) && (60..160).contains(&y) => 235,
            None if (420..520).contains(&x) && (200..300).contains(&y) => 18,
            None if (x / 40 + y / 40) % 2 == 0 && y > 280 => 200,
            None => (40 + x * 150 / w + y * 40 / h) as u8,
        };
        let luma = (0..w * h).map(|i| y_of(i % w, i / w)).collect();
        let (cw, ch) = (w / 2, h / 2);
        let c_of = |x: u32, y: u32| match grey {
            Some(_) => [128, 128],
            None => [(60 + x * 140 / cw) as u8, (200 - y * 140 / ch) as u8],
        };
        let chroma = (0..cw * ch).flat_map(|i| c_of(i % cw, i / cw)).collect();
        crate::VideoFrame {
            width: w,
            height: h,
            luma,
            luma_stride: w,
            chroma,
            chroma_stride: cw * 2,
            fresh: true,
            ..Default::default()
        }
    }

    /// The player's page at half a phone's size with the words `open` over a playing video, drawn with the calls
    /// the page makes (crates/app/src/listen/now.rs): the softened video, then each line on its soft shadow.
    const WORDS_SIZE: (u32, u32) = (540, 1158);
    const PANE: [f32; 4] = [0.0, 60.0, 540.0, 760.0];
    const SUNG_Y: f32 = 60.0 + 760.0 * 0.36;

    fn words_page(p: &mut Painter, open: f32, text: bool) {
        let (w, h) = (WORDS_SIZE.0 as f32, WORDS_SIZE.1 as f32);
        let fade = |c: u32, a: f32| c & 0x00ff_ffff | ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24;
        p.begin(1.0);
        p.rect(0.0, 0.0, w, h, 0.0, crate::rgb(0x241830));
        p.layer();
        // The sharp card the words open over, its corners straightening as they come.
        let side = 492.0 * (1.0 - open * 0.9);
        p.video(0, 270.0 - side * 0.5, 366.0 - side * 0.5, side, side, 22.0 * (1.0 - open), 0xffff_ffff);
        p.video_soft(0, [PANE[0] - 120.0, PANE[1], PANE[2] + 240.0, PANE[3]], 120.0, fade(0xa6a4a8, open));
        p.layer();
        let bar = PANE[1] + PANE[3];
        p.text(24.0, bar + 40.0, crate::Style::new(22.0, crate::Weight::Bold, 0xffff_ffff), "A song with a video");
        p.rect(24.0, bar + 90.0, 492.0, 4.0, 2.0, 0xff80_8080);
        for x in [150.0, 270.0, 390.0] {
            p.rect(x - 26.0, bar + 150.0, 52.0, 52.0, 26.0, 0xffff_ffff);
        }
        if !text {
            return;
        }
        let lines =
            ["the night was long", "and the lights went down", "SING IT LOUD NOW", "we will be fine", "till morning"];
        for (n, line) in lines.iter().enumerate() {
            let sung = n == 2;
            let (size, light) = if sung { (34.0, 1.0) } else { (26.0, 0.5) };
            let y = SUNG_Y + (n as f32 - 2.0) * 52.0;
            let a = open * light;
            let halo = if sung { 250.0 } else { 225.0 };
            let dark = |n: f32| crate::Style::new(size, crate::Weight::Bold, fade(0, a * halo * n / 255.0));
            p.text_soft(24.0, y + size * 0.05, 500.0, dark(1.0), line, size * 0.18);
            p.text_soft(24.0, y, 500.0, dark(0.8), line, size * 0.06);
            let ink = fade(0xffffff, open * light);
            p.text_in(24.0, y, 500.0, crate::Style::new(size, crate::Weight::Bold, ink), line);
        }
    }

    fn linear(c: u8) -> f64 {
        let s = f64::from(c) / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    }

    /// Light of the pixel at x, y of a BGRA read-back, in linear light.
    fn light(px: &[u8], x: u32, y: u32) -> f64 {
        let i = ((y * WORDS_SIZE.0 + x) * 4) as usize;
        0.0722 * linear(px[i]) + 0.7152 * linear(px[i + 1]) + 0.2126 * linear(px[i + 2])
    }

    fn drawn(r: &mut Renderer<'_>, p: &mut Painter, frame: crate::VideoFrame, open: f32, text: bool) -> Vec<u8> {
        p.videos[0] = Some(frame);
        words_page(p, open, text);
        r.render(p, 0);
        pixels(r)
    }

    #[test]
    fn words_over_a_video_keep_its_light_and_still_read_on_snow() {
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(WORDS_SIZE.0, WORDS_SIZE.1) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let x = WORDS_SIZE.0 / 2;
        // Between the lines, a little above the sung one: the ground the words lie on.
        let y = (SUNG_Y - 40.0) as u32;
        for (luma, least) in [(126u8, 0.40), (40, 0.40), (235, 0.15)] {
            let sharp = drawn(&mut r, &mut p, words_frame(Some(luma)), 0.0, false);
            let soft = drawn(&mut r, &mut p, words_frame(Some(luma)), 1.0, false);
            let kept = light(&soft, x, y) / light(&sharp, 270, 360);
            assert!(
                kept >= least,
                "a frame of grey {luma} keeps {kept:.3} of its light under the words, {least} wanted"
            );
        }
        // White words over a white frame stand out from what is right around them.
        let px = drawn(&mut r, &mut p, words_frame(Some(235)), 1.0, true);
        let (top, foot) = ((SUNG_Y - 30.0) as u32, (SUNG_Y + 8.0) as u32);
        let ink = |x: u32, y: u32| light(&px, x, y) > 0.9;
        let (mut sum, mut n, mut glyphs) = (0.0, 0, 0);
        for y in top..foot {
            for x in 8..WORDS_SIZE.0 - 8 {
                if ink(x, y) {
                    glyphs += 1;
                    continue;
                }
                let near = (1..=5).any(|d| ink(x + d, y) || ink(x - d, y) || ink(x, y + d) || ink(x, y - d));
                let close = (1..=2).any(|d| ink(x + d, y) || ink(x - d, y) || ink(x, y + d) || ink(x, y - d));
                if near && !close {
                    sum += light(&px, x, y);
                    n += 1;
                }
            }
        }
        assert!(glyphs > 200 && n > 100, "{glyphs} pixels of ink, {n} around them");
        let contrast = 1.05 / (sum / f64::from(n) + 0.05);
        assert!(
            contrast >= 4.5,
            "white words on snow stand at {contrast:.2} to 1, {:.3} around them",
            sum / f64::from(n)
        );
    }

    #[test]
    fn the_ground_under_words_is_a_clean_blur_that_melts_into_the_page() {
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(WORDS_SIZE.0, WORDS_SIZE.1) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut stripes = test_frame(640, 360, 0);
        stripes.fresh = true;
        let px = drawn(&mut r, &mut p, stripes, 1.0, false);
        let level = |x: u32, y: u32| i32::from(px[((y * WORDS_SIZE.0 + x) * 4 + 1) as usize]);
        let mut worst = 0;
        for y in (PANE[1] as u32 + 140..PANE[1] as u32 + 600).step_by(7) {
            for x in 130..410 {
                worst = worst.max((level(x + 1, y) - level(x, y)).abs()).max((level(x, y + 1) - level(x, y)).abs());
            }
        }
        assert!(worst <= 4, "neighbouring pixels of the softened stripes differ by {worst} levels");
        // Across the top and the foot of the words' ground over a flat grey: no step, no crease.
        for open in [1.0, 0.5] {
            let px = drawn(&mut r, &mut p, words_frame(Some(126)), open, false);
            let row = |y: u32| {
                (200..340).map(|x| f64::from(px[((y * WORDS_SIZE.0 + x) * 4 + 1) as usize])).sum::<f64>() / 140.0
            };
            for (from, to) in [(10u32, 110u32), (560, 815)] {
                let at: Vec<f64> = (from..to).map(row).collect();
                let step = at.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
                let crease = at.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).fold(0.0, f64::max);
                assert!(
                    step <= 2.0 && crease <= 1.0,
                    "open {open}, rows {from}-{to}: step {step:.2}, crease {crease:.2}"
                );
            }
        }
    }

    #[test]
    fn a_softened_video_not_shown_leaves_the_sharp_one_as_it_was() {
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(WORDS_SIZE.0, WORDS_SIZE.1) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let a = drawn(&mut r, &mut p, words_frame(None), 0.0, false);
        p.videos[0] = Some(words_frame(None));
        words_page(&mut p, 0.0, false);
        p.video(0, 24.0, 120.0, 492.0, 492.0, 22.0, 0x00ff_ffff);
        r.render(&mut p, 0);
        assert!(a == pixels(&r), "nothing shown over the sharp card changes it");
    }

    /// The words' page over a colourful made-up video, open all the way, half and a quarter, as pictures for a person
    /// to look at: written as PPM files to the folder `WORDS_SHOTS` names.
    #[test]
    #[ignore = "pictures to look at, not a check"]
    fn words_page_pictures() {
        let Ok(dir) = std::env::var("WORDS_SHOTS") else { return };
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(WORDS_SIZE.0, WORDS_SIZE.1) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        for (name, frame, open) in [
            ("open", None, 1.0),
            ("half", None, 0.5),
            ("quarter", None, 0.25),
            ("three", None, 0.75),
            ("snow", Some(235), 1.0),
            ("grey", Some(126), 1.0),
        ] {
            let px = drawn(&mut r, &mut p, words_frame(frame), open, true);
            let mut out = format!("P6 {} {} 255\n", WORDS_SIZE.0, WORDS_SIZE.1).into_bytes();
            out.extend(px.chunks(4).flat_map(|c| [c[2], c[1], c[0]]));
            std::fs::write(format!("{dir}/{name}.ppm"), out).unwrap();
        }
    }

    /// The music's pictures on a drop and in a lull, as pictures to look at: PPM files where `SCENE_SHOTS` names.
    #[test]
    #[ignore = "pictures to look at, not a check"]
    fn scene_pictures() {
        let Ok(dir) = std::env::var("SCENE_SHOTS") else { return };
        let _gpu = gpu();
        let (w, h) = (720u32, 960u32);
        let Ok(mut r) = Renderer::offscreen(w, h) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let colours = [0xffff_5a3c, 0xff6a_3cff, 0xffff_d9a0];
        let tiers = [(Tier::Full, ""), (Tier::Lean, "_lean"), (Tier::Bare, "_bare")];
        let shots = [("drop", [0.9, 0.6, 0.5, 0.8]), ("lull", [0.2, 0.3, 0.2, 0.0])];
        for look in [0, 4, 8, 9, 10, 13, 14, 15, 16, 17, 18] {
            for ((name, levels), (tier, kind)) in shots.into_iter().flat_map(|s| tiers.map(|t| (s, t))) {
                r.light(tier);
                p.begin(1.0);
                p.scene((0.0, 0.0, w as f32, h as f32), 0.0, (look, 0), 0.4, 7.3, levels, colours, 0.45);
                r.render(&mut p, 0);
                let px = pixels(&r);
                let mut out = format!("P6 {w} {h} 255\n").into_bytes();
                out.extend(px.chunks(4).flat_map(|c| [c[2], c[1], c[0]]));
                std::fs::write(format!("{dir}/{look:02}_{name}{kind}.ppm"), out).unwrap();
            }
        }
    }

    /// Flat 16 by 16 patches of 8-bit studio-range Y', Cb, Cr codes: greys, the primaries, skin and codes beyond
    /// the legal range, so the clamps are checked too.
    const SDR_PATCHES: [[u8; 3]; 8] = [
        [16, 128, 128],
        [235, 128, 128],
        [126, 128, 128],
        [63, 102, 240],
        [173, 42, 26],
        [32, 240, 118],
        [150, 110, 160],
        [250, 20, 250],
    ];

    /// An 8-bit SDR video's pixels on any GPU: each flat patch comes out as the shader's BT.709 studio-range maths
    /// worked out here, within 1 of 255 in every channel.
    #[test]
    fn an_sdr_video_s_pixels_are_its_codes_through_bt709_on_every_system() {
        let (w, h) = (16 * SDR_PATCHES.len() as u32, 16u32);
        let code = |x: u32| SDR_PATCHES[(x / 16) as usize];
        let frame = crate::VideoFrame {
            width: w,
            height: h,
            luma: (0..w * h).map(|i| code(i % w)[0]).collect(),
            luma_stride: w,
            chroma: (0..w / 2 * h / 2).flat_map(|i| [code(i % (w / 2) * 2)[1], code(i % (w / 2) * 2)[2]]).collect(),
            chroma_stride: w,
            fresh: true,
            ..Default::default()
        };
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w, h) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.videos[0] = Some(frame);
        p.begin(1.0);
        p.video(0, 0.0, 0.0, w as f32, h as f32, 0.0, 0xffff_ffff);
        r.render(&mut p, 0);
        let px = pixels(&r);
        for (n, [y, cb, cr]) in SDR_PATCHES.iter().enumerate() {
            let y = (f32::from(*y) / 255.0 - 0.0627) * 1.164;
            let (u, v) = (f32::from(*cb) / 255.0 - 0.5, f32::from(*cr) / 255.0 - 0.5);
            let want = [y + 1.793 * v, y - 0.213 * u - 0.533 * v, y + 2.112 * u]
                .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as i32);
            // Every pixel of the patch but its edge, where a scaled picture may blend with its neighbour.
            for yy in 2..14 {
                for x in n as u32 * 16 + 2..n as u32 * 16 + 14 {
                    let at = &px[((yy * w + x) * 4) as usize..][..3];
                    let got = [at[2], at[1], at[0]].map(i32::from);
                    assert!(
                        got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1),
                        "patch {n} at {x},{yy}: {got:?}, {want:?} wanted"
                    );
                }
            }
        }
    }

    /// PQ's code (0 to 1) for light in nits, the inverse of `hdr::pq_to_nits`.
    fn pq_code(nits: f32) -> f32 {
        let (m1, m2) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
        let (c1, c2, c3) = (3424.0 / 4096.0, 2413.0 / 4096.0 * 32.0, 2392.0 / 4096.0 * 32.0);
        let y = (nits / 10_000.0f32).powf(m1);
        ((c1 + c2 * y) / (1.0 + c3 * y)).powf(m2)
    }

    /// Greys of these lights in nits, a bar of 64 texels each.
    const NITS: [f32; 12] = [0.5, 5.0, 20.0, 50.0, 100.0, 150.0, 203.0, 300.0, 500.0, 700.0, 1000.0, 4000.0];

    /// A P010 frame, PQ in BT.2020, as a phone's decoder hands an HDR music video: the greys of `NITS` above, and
    /// below them BT.2020's red, green and blue each at 203 and at 1000 nits, white between.
    fn hdr_frame() -> crate::VideoFrame {
        let (w, h) = (64 * NITS.len() as u32, 64u32);
        let ten = |e: [f32; 3]| {
            // R'G'B' to BT.2020's studio-range Y'CbCr codes (BT.2100's non-constant luminance).
            let y = 0.2627 * e[0] + 0.678 * e[1] + 0.0593 * e[2];
            let (cb, cr) = ((e[2] - y) / 1.8814, (e[0] - y) / 1.4746);
            [64.0 + 876.0 * y, 512.0 + 896.0 * cb, 512.0 + 896.0 * cr].map(|v| v.round() as u16)
        };
        let pixel = |x: u32, y: u32| {
            let bar = (x / 64) as usize;
            if y < 32 {
                return ten([pq_code(NITS[bar]); 3]);
            }
            let (lit, hue) = (if bar < 6 { 203.0 } else { 1000.0 }, bar % 6);
            let e = pq_code(lit);
            ten(match hue {
                0 => [e, 0.0, 0.0],
                2 => [0.0, e, 0.0],
                4 => [0.0, 0.0, e],
                _ => [e; 3],
            })
        };
        let (cw, ch) = (w / 2, h / 2);
        let luma =
            (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| (pixel(x, y)[0] << 6).to_le_bytes());
        let chroma = (0..ch).flat_map(|y| (0..cw).map(move |x| (x, y))).flat_map(|(x, y)| {
            let p = pixel(x * 2, y * 2);
            [(p[1] << 6).to_le_bytes(), (p[2] << 6).to_le_bytes()].concat()
        });
        crate::VideoFrame {
            width: w,
            height: h,
            luma: luma.collect(),
            luma_stride: w * 2,
            chroma: chroma.collect(),
            chroma_stride: cw * 4,
            colours: crate::hdr::Described { wide: true, transfer: crate::hdr::Transfer::Pq, peak: 0 },
            sample: 2,
            low: false,
            fresh: true,
            bars: [0.0; 4],
            hardware: None,
        }
    }

    /// The SDR twin of `hdr_frame`'s greys: the same light over SDR white (203 nits) in 8-bit studio range,
    /// through the sRGB curve the SDR path decodes with, so what is over white clips flat.
    fn sdr_twin() -> crate::VideoFrame {
        let (w, h) = (64 * NITS.len() as u32, 64u32);
        let srgb = |l: f32| if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        let luma =
            (0..w * h).map(|i| (16.0 + 219.0 * srgb((NITS[(i % w / 64) as usize] / 203.0).min(1.0))).round() as u8);
        let (cw, ch) = (w / 2, h / 2);
        crate::VideoFrame {
            width: w,
            height: h,
            luma: luma.collect(),
            luma_stride: w,
            chroma: vec![128; (cw * ch * 2) as usize],
            chroma_stride: cw * 2,
            fresh: true,
            ..Default::default()
        }
    }

    /// A grey picture with black sides, its mask over them or not, drawn at its own size over a red ground.
    fn barred(bars: [f32; 4], radius: f32) -> Option<Vec<u8>> {
        let (w, h) = (64u32, 32u32);
        let _gpu = gpu();
        let mut r = Renderer::offscreen(w, h).ok()?;
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let luma = (0..w * h).map(|i| if (16..48).contains(&(i % w)) { 128 } else { 16 }).collect();
        let chroma = vec![128; (w * h / 2) as usize];
        let f = crate::VideoFrame {
            width: w,
            height: h,
            luma,
            luma_stride: w,
            chroma,
            chroma_stride: w,
            fresh: true,
            bars,
            ..Default::default()
        };
        p.videos[0] = Some(f);
        p.begin(1.0);
        p.rect(0.0, 0.0, w as f32, h as f32, 0.0, 0xffff_0000);
        p.video(0, 0.0, 0.0, w as f32, h as f32, radius, 0xffff_ffff);
        r.render(&mut p, 0);
        Some(pixels(&r))
    }

    /// The picture inside a video's black bars is zoomed to fill its box: neither the bars nor the ground behind
    /// them (the cover, on the player's page) shows.
    #[test]
    fn a_videos_picture_inside_its_bars_fills_the_box() {
        let (Some(open), Some(whole)) = (barred([0.0, 0.0, 0.25, 0.25], 0.0), barred([0.0; 4], 0.0)) else { return };
        let at = |px: &[u8], x: u32| px[((16 * 64 + x) * 4) as usize..][..3].to_vec();
        assert!(at(&whole, 4)[2] < 40, "without a mask the bar is black: {:?}", at(&whole, 4));
        for x in [1, 4, 32, 60, 62] {
            assert_ne!(at(&open, x), vec![255, 0, 0], "no ground shows at {x}");
            assert_eq!(at(&open, x), at(&whole, 32), "the picture fills at {x}");
        }
    }

    /// A frame that needs more letters than the atlas holds grows it on the GPU too: a word drawn after all of them
    /// comes out as it does alone.
    #[test]
    fn letters_past_a_full_atlas_are_drawn_through_the_grown_texture() {
        let (w, h) = (800u32, 600u32);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w, h) else { return };
        let style = |px: f32| crate::Style { px, weight: crate::Weight::Regular, colour: 0xffff_ffff };
        let line = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        let word = |p: &mut Painter| {
            p.text(10.0, 520.0, style(90.0), "Rg@");
        };
        let mut alone = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        alone.frame(1.0, word);
        r.render(&mut alone, 0);
        let want = pixels(&r);
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.frame(1.0, |p| {
            for n in 0..400 {
                let px = 20.0 + n as f32 * 0.25;
                for (i, c) in line.chars().enumerate() {
                    p.text((i % 8) as f32 * 100.0, 120.0, style(px), &c.to_string());
                }
            }
            word(p);
        });
        assert!(p.fonts.height > crate::text::ATLAS, "the frame grew the atlas");
        r.render(&mut p, 0);
        let got = pixels(&r);
        let rows = |px: &[u8]| px[(400 * w * 4) as usize..].to_vec();
        assert!(rows(&want).iter().any(|&b| b > 0), "the word has ink");
        assert!(rows(&got) == rows(&want), "the word drawn after a full atlas is as it is alone");
    }

    /// An HDR frame's picture inside its bars fills the box as an SDR frame's does, in either layer.
    #[test]
    fn an_hdr_videos_picture_inside_its_bars_fills_the_box() {
        for (layer, zoom, both) in [(0, 1, false), (1, 1, false), (0, 3, false), (1, 3, false), (1, 3, true)] {
            let mut f = hdr_frame();
            f.bars = [0.5, 0.0, 0.0, 0.0];
            let (w, h) = (f.width, f.height * zoom);
            let _gpu = gpu();
            let Ok(mut r) = Renderer::offscreen(w, h) else { return };
            let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
            if both {
                p.videos[0] = Some(sdr_twin());
            }
            p.videos[layer] = Some(f);
            p.begin(1.0);
            p.rect(0.0, 0.0, w as f32, h as f32, 0.0, 0xffff_0000);
            p.video(layer, 0.0, 0.0, w as f32, h as f32, 0.0, 0xffff_ffff);
            r.render(&mut p, 0);
            let px = pixels(&r);
            let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize..][..3].to_vec();
            for y in [0, h / 8, h / 2, h - 1] {
                assert_ne!(at(w / 2, y), vec![255, 0, 0], "layer {layer} at {zoom}x, both {both}: ground at {y}");
            }
        }
    }

    /// A small picture with round corners and bars, zoomed to fill, keeps the box's round corners.
    #[test]
    fn a_rounded_videos_picture_inside_its_bars_keeps_round_corners() {
        let Some(open) = barred([0.0, 0.0, 0.25, 0.25], 8.0) else { return };
        let at = |x: u32, y: u32| open[((y * 64 + x) * 4) as usize..][..3].to_vec();
        assert_eq!(at(0, 0), vec![255, 0, 0], "the box's top left corner is cut round");
        assert_eq!(at(63, 31), vec![255, 0, 0], "the box's foot right corner is cut round");
        assert_ne!(at(0, 16), vec![255, 0, 0], "the box's left edge is picture");
        assert_ne!(at(32, 0), vec![255, 0, 0], "the box's top edge is picture");
    }

    /// A picture of the bar mask to look at, run by hand: a frame with black sides over its own blurred ground,
    /// whole, small with round corners, feathered, and an HDR frame with bars, each over a striped ground.
    #[test]
    #[ignore = "writes a picture to look at"]
    fn picture_of_the_bar_mask() {
        let (w, h) = (640u32, 940u32);
        let _gpu = gpu();
        let Ok(mut r) = Renderer::offscreen(w, h) else { return };
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let (fw, fh) = (320u32, 180u32);
        let side = 40;
        let luma = (0..fw * fh)
            .map(|i| {
                let (x, y) = (i % fw, i / fw);
                if x < side || x >= fw - side {
                    if (20..30).contains(&y) && x < side - 8 && x > 4 { 235 } else { 16 }
                } else {
                    (60 + (x * 3 + y * 2) % 160) as u8
                }
            })
            .collect();
        let chroma = (0..fw * fh / 2).map(|i| if i % 2 == 0 { 90 } else { 170 }).collect();
        let bars = [0.0, 0.0, side as f32 / fw as f32, side as f32 / fw as f32];
        let f = crate::VideoFrame {
            width: fw,
            height: fh,
            luma,
            luma_stride: fw,
            chroma,
            chroma_stride: fw,
            fresh: true,
            bars,
            ..Default::default()
        };
        let mut hdr = hdr_frame();
        hdr.bars = [0.25, 0.0, 0.1, 0.1];
        p.videos = [Some(f), Some(hdr)];
        p.begin(1.0);
        for i in 0..16 {
            p.rect(i as f32 * 40.0, 0.0, 20.0, h as f32, 0.0, 0xff30_6030);
        }
        p.video_ground(0, [0.0, 0.0, 640.0, 360.0], 0.0, 0xffff_ffff);
        p.video(0, 0.0, 0.0, 640.0, 360.0, 0.0, 0xffff_ffff);
        p.video_ground(0, [0.0, 380.0, 300.0, 170.0], 0.0, 0xffff_ffff);
        p.video(0, 20.0, 400.0, 260.0, 146.0, 24.0, 0xffff_ffff);
        p.video_soft(0, [330.0, 400.0, 290.0, 163.0], 24.0, 0xffff_ffff);
        p.video(1, 0.0, 580.0, 640.0, 160.0, 0.0, 0xffff_ffff);
        p.video(1, 20.0, 760.0, 260.0, 160.0, 24.0, 0xffff_ffff);
        p.video_soft(1, [330.0, 760.0, 290.0, 160.0], 24.0, 0xffff_ffff);
        r.render(&mut p, 0);
        let px = pixels(&r);
        let dir = "/tmp/bars";
        std::fs::create_dir_all(dir).unwrap();
        let mut out = format!("P6 {w} {h} 255\n").into_bytes();
        out.extend(px.chunks(4).flat_map(|c| [c[2], c[1], c[0]]));
        std::fs::write(format!("{dir}/bar-mask.ppm"), out).unwrap();
    }

    /// The HDR frame drawn at its own size above its SDR twin; the screen's 8-bit sRGB bytes, BGRA.
    fn hdr_beside_sdr() -> Option<(Vec<u8>, u32, u32)> {
        let (w, h) = (64 * NITS.len() as u32, 160u32);
        let _gpu = gpu();
        let mut r = Renderer::offscreen(w, h).ok()?;
        let mut p = Painter::new(crate::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.videos = [Some(hdr_frame()), Some(sdr_twin())];
        p.begin(1.0);
        p.video(0, 0.0, 0.0, w as f32, 64.0, 0.0, 0xffff_ffff);
        p.video(1, 0.0, 80.0, w as f32, 64.0, 0.0, 0xffff_ffff);
        r.render(&mut p, 0);
        Some((pixels(&r), w, h))
    }

    /// A PQ video's greys come out as `hdr::to_sdr` says, within 2 of 255: SDR white (203 nits) near the top but
    /// under it, each brighter grey up to the 1000 nit peak still brighter, the darks as the SDR twin's.
    #[test]
    fn an_hdr_video_is_tone_mapped_on_the_gpu_as_the_maths_says() {
        let Some((px, w, _)) = hdr_beside_sdr() else { return };
        let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize..][..3].to_vec();
        let d = crate::hdr::Described { wide: true, transfer: crate::hdr::Transfer::Pq, peak: 0 };
        let srgb = |l: f32| if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        let mut last = 0;
        for (n, nits) in NITS.iter().enumerate() {
            let x = n as u32 * 64 + 32;
            let got = at(x, 16);
            // The 10-bit code the frame holds, as the shader reads it.
            let e = ((64.0 + 876.0 * pq_code(*nits)).round() - 64.0) / 876.0;
            let want = (srgb(crate::hdr::to_sdr(d, [e; 3], 1000.0)[1]) * 255.0).round() as i32;
            assert!(got.iter().all(|&c| (i32::from(c) - want).abs() <= 2), "{nits} nits: {got:?}, {want} wanted");
            if *nits <= 1000.0 {
                assert!(i32::from(got[1]) > last || *nits < 1.0, "{nits} nits is no brighter than the grey before");
                last = i32::from(got[1]);
            }
            if *nits <= 100.0 {
                let twin = at(x, 96)[1];
                assert!((i32::from(twin) - i32::from(got[1])).abs() <= 3, "{nits} nits: {got:?} beside {twin} in SDR");
            }
        }
        let (white, bright) = (at(6 * 64 + 32, 16)[1], at(9 * 64 + 32, 16)[1]);
        assert!(white < bright && bright < 255, "700 nits at {bright} over SDR white at {white}: not clipped flat");
    }

    /// A picture of the HDR frame above its SDR twin, to look at: run by hand.
    #[test]
    #[ignore = "writes a picture to look at"]
    fn picture_of_hdr_beside_sdr() {
        let Some((px, w, h)) = hdr_beside_sdr() else { return };
        let dir = "/tmp/hdr";
        std::fs::create_dir_all(dir).unwrap();
        let mut out = format!("P6 {w} {h} 255\n").into_bytes();
        out.extend(px.chunks(4).flat_map(|c| [c[2], c[1], c[0]]));
        std::fs::write(format!("{dir}/hdr-beside-sdr.ppm"), out).unwrap();
    }
}
