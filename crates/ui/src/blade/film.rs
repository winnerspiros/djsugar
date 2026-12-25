//! The videos on Blade, as film.rs: each new picture turned to colours once and its haze made once, from planes
//! copied in through the frame's staging memory.

use blade_graphics as gpu;

use super::{Gone, Image, Staging, open, shader};
use crate::VideoFrame;
use crate::frame::{HAZE, told, video_room};

const COLOURS: gpu::TextureFormat = gpu::TextureFormat::Rgba8UnormSrgb;

/// What film.wgsl's `convert` reads: the planes as decoded, and each layer's size and kind.
#[derive(Clone, Copy)]
struct Turn {
    luma: gpu::TextureView,
    chroma: gpu::TextureView,
    sizes: [[f32; 4]; 4],
    luma16: gpu::TextureView,
    chroma16: gpu::TextureView,
}

impl gpu::ShaderData for Turn {
    fn layout() -> gpu::ShaderDataLayout {
        gpu::ShaderDataLayout {
            bindings: vec![
                ("luma", gpu::ShaderBinding::Texture),
                ("chroma", gpu::ShaderBinding::Texture),
                ("sizes", gpu::ShaderBinding::Plain { size: 64 }),
                ("luma16", gpu::ShaderBinding::Texture),
                ("chroma16", gpu::ShaderBinding::Texture),
            ],
        }
    }

    fn fill(&self, mut ctx: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.luma.bind_to(&mut ctx, 0);
        self.chroma.bind_to(&mut ctx, 1);
        self.sizes.bind_to(&mut ctx, 2);
        self.luma16.bind_to(&mut ctx, 3);
        self.chroma16.bind_to(&mut ctx, 4);
    }
}

/// What film.wgsl's `haze` reads: the colours, sampled.
#[derive(Clone, Copy)]
struct Haze {
    rgb: gpu::TextureView,
    linear_sampler: gpu::Sampler,
    sizes: [[f32; 4]; 4],
}

impl gpu::ShaderData for Haze {
    fn layout() -> gpu::ShaderDataLayout {
        gpu::ShaderDataLayout {
            bindings: vec![
                ("rgb", gpu::ShaderBinding::Texture),
                ("linear_sampler", gpu::ShaderBinding::Sampler),
                ("sizes", gpu::ShaderBinding::Plain { size: 64 }),
            ],
        }
    }

    fn fill(&self, mut ctx: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.rgb.bind_to(&mut ctx, 0);
        self.linear_sampler.bind_to(&mut ctx, 1);
        self.sizes.bind_to(&mut ctx, 2);
    }
}

/// A picture drawn into a layer at a time: the whole, and each layer's own view.
#[derive(Clone, Copy, Debug)]
struct Layered {
    image: Image,
    layers: [gpu::TextureView; 2],
}

/// What a video's picture is drawn from, a layer each for the two videos that can be shown at once.
#[derive(Clone, Copy, Debug)]
struct Sheets {
    luma: Image,
    chroma: Image,
    /// 10-bit pictures' planes, each 16-bit word as two bytes of a texel, as in film.rs.
    luma16: Image,
    chroma16: Image,
    deep: bool,
    /// Whether the planes are full size: decoder buffers read in place need none (1×1 stand-ins).
    planes: bool,
    colours: Layered,
    haze: Layered,
    size: (u32, u32),
}

impl Sheets {
    fn new(context: &gpu::Context, new: &mut Vec<gpu::Texture>, (w, h): (u32, u32), deep: bool, planes: bool) -> Self {
        let mut plane = |format, (w, h): (u32, u32)| {
            let image = Image::new(
                context,
                format,
                (w.max(1), h.max(1), 2),
                gpu::ViewDimension::D2Array,
                gpu::TextureUsage::RESOURCE | gpu::TextureUsage::COPY,
            );
            new.push(image.texture);
            image
        };
        let half = |(w, h): (u32, u32)| (w.div_ceil(2), h.div_ceil(2));
        let (pw, ph) = if planes { (w, h) } else { (1, 1) };
        let (dw, dh) = if deep && planes { (w, h) } else { (1, 1) };
        let luma = plane(gpu::TextureFormat::R8Unorm, (pw, ph));
        let chroma = plane(gpu::TextureFormat::Rg8Unorm, half((pw, ph)));
        let luma16 = plane(gpu::TextureFormat::Rg8Unorm, (dw, dh));
        let chroma16 = plane(gpu::TextureFormat::Rgba8Unorm, half((dw, dh)));
        let mut drawn = |(w, h): (u32, u32)| {
            let usage = gpu::TextureUsage::RESOURCE | gpu::TextureUsage::TARGET;
            let image = Image::new(context, COLOURS, (w.max(1), h.max(1), 2), gpu::ViewDimension::D2Array, usage);
            new.push(image.texture);
            let layers = [0, 1].map(|layer| {
                let subresources = gpu::TextureSubresources {
                    base_array_layer: layer,
                    array_layer_count: std::num::NonZeroU32::new(1),
                    ..Default::default()
                };
                context.create_texture_view(
                    image.texture,
                    gpu::TextureViewDesc {
                        name: "layer",
                        format: COLOURS,
                        dimension: gpu::ViewDimension::D2,
                        subresources: &subresources,
                    },
                )
            });
            Layered { image, layers }
        };
        let colours = drawn((w, h));
        let haze = drawn((w / HAZE, h / HAZE));
        Self { luma, chroma, luma16, chroma16, deep, planes, colours, haze, size: (w, h) }
    }

    fn images(&self) -> [Image; 6] {
        [self.luma, self.chroma, self.luma16, self.chroma16, self.colours.image, self.haze.image]
    }

    fn retire(self, context: &gpu::Context, gone: &mut Gone) {
        for v in self.colours.layers.into_iter().chain(self.haze.layers) {
            context.destroy_texture_view(v);
        }
        gone.extend(self.images());
    }
}

pub(super) struct Film {
    convert: gpu::RenderPipeline,
    haze: gpu::RenderPipeline,
    /// Each layer's picture size and kind, then its black bars, as film.wgsl and pic.wgsl read them.
    pub(super) sizes: [[f32; 4]; 4],
    sheets: Sheets,
    /// The layers whose new picture is copied in but not yet turned to colours and haze.
    due: [bool; 2],
    #[cfg(any(target_os = "android", target_os = "windows"))]
    hardware: super::hardware::Hardware,
    /// Each layer's new picture from a Mac decoder: its planes read from the IOSurface, to be copied in on the GPU.
    #[cfg(target_os = "macos")]
    surfaces: [Option<Surface>; 2],
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy)]
struct Surface {
    planes: [gpu::Texture; 2],
    deep: bool,
    size: (u32, u32),
}

impl Film {
    pub(super) fn new(context: &gpu::Context, new: &mut Vec<gpu::Texture>) -> Self {
        let film = shader(context, include_str!("../film.wgsl"), "");
        let none = gpu::PipelineConstants::default();
        let make = |layout: &gpu::ShaderDataLayout, fs: &str| {
            context.create_render_pipeline(gpu::RenderPipelineDesc {
                name: fs,
                data_layouts: &[layout],
                vertex: gpu::ShaderFunction { shader: &film, entry_point: "vs", constants: &none },
                vertex_fetches: &[],
                primitive: Default::default(),
                depth_stencil: None,
                fragment: Some(gpu::ShaderFunction { shader: &film, entry_point: fs, constants: &none }),
                color_targets: &[COLOURS.into()],
                multisample_state: Default::default(),
            })
        };
        Self {
            convert: make(&<Turn as gpu::ShaderData>::layout(), "convert"),
            haze: make(&<Haze as gpu::ShaderData>::layout(), "haze"),
            sizes: [[0.0; 4]; 4],
            sheets: Sheets::new(context, new, (HAZE, HAZE), false, false),
            due: [false; 2],
            #[cfg(any(target_os = "android", target_os = "windows"))]
            hardware: Default::default(),
            #[cfg(target_os = "macos")]
            surfaces: [None; 2],
        }
    }

    /// Makes room for the videos' pictures when they would not fit, or lets it go with no video; true when it did.
    pub(super) fn room(
        &mut self,
        (context, new, gone): (&gpu::Context, &mut Vec<gpu::Texture>, &mut Gone),
        videos: &mut [Option<VideoFrame>; 2],
    ) -> bool {
        #[cfg(any(target_os = "android", target_os = "windows"))]
        let planes = videos.iter().flatten().any(|f| f.hardware.is_none());
        #[cfg(not(any(target_os = "android", target_os = "windows")))]
        let planes = videos.iter().flatten().next().is_some();
        let s = self.sheets;
        let room = video_room(videos, s.size, s.deep).or((planes && !s.planes).then_some((s.size, s.deep)));
        let Some((size, deep)) = room else { return false };
        let planes = planes || (s.planes && size == s.size);
        let old = std::mem::replace(&mut self.sheets, Sheets::new(context, new, size, deep, planes));
        old.retire(context, gone);
        videos.iter_mut().flatten().for_each(|f| f.fresh = true);
        true
    }

    /// Bytes of staging the new pictures take.
    pub(super) fn waiting(videos: &[Option<VideoFrame>; 2]) -> u64 {
        videos.iter().flatten().filter(|f| f.fresh).map(|f| (f.luma.len() + f.chroma.len()) as u64 + 32).sum()
    }

    /// Puts the pictures new since the last into staging, to be copied into their layers; gives the bytes put.
    pub(super) fn upload(
        &mut self,
        staging: &mut Staging,
        videos: &mut [Option<VideoFrame>; 2],
        #[cfg_attr(
            not(any(target_os = "android", target_os = "windows", target_os = "macos")),
            allow(unused_variables)
        )]
        (context, gone): (&gpu::Context, &mut Gone),
    ) -> u64 {
        let mut bytes = 0;
        for (layer, f) in videos.iter_mut().enumerate() {
            #[cfg(any(target_os = "android", target_os = "windows"))]
            if f.as_ref().is_none_or(|f| f.fresh && f.hardware.is_none()) {
                self.hardware.let_go(layer, gone);
            }
            let Some(f) = f.as_mut().filter(|f| f.fresh) else { continue };
            f.fresh = false;
            self.due[layer] = true;
            self.sizes[layer] = told(f);
            self.sizes[2 + layer] = f.bars;
            #[cfg(any(target_os = "android", target_os = "windows"))]
            if let Some(h) = f.hardware.clone() {
                let read = self.hardware.take((context, gone), layer, h, COLOURS);
                // A texture Windows' decoder shared that Vulkan will not import: its decoders go back to planes.
                if !read && cfg!(target_os = "windows") {
                    crate::paint::TAKES_HARDWARE_FRAMES.store(false, std::sync::atomic::Ordering::Relaxed);
                }
                continue;
            }
            #[cfg(target_os = "macos")]
            if let Some(h) = f.hardware.take() {
                self.surface(context, gone, layer, (f.width, f.height, f.sample == 2), h);
                continue;
            }
            let s = &self.sheets;
            let (luma, chroma) = if f.sample == 2 { (s.luma16, s.chroma16) } else { (s.luma, s.chroma) };
            let half = (f.width.div_ceil(2), f.height.div_ceil(2));
            for (image, pixels, stride, (width, height)) in
                [(luma, &f.luma, f.luma_stride, (f.width, f.height)), (chroma, &f.chroma, f.chroma_stride, half)]
            {
                let piece = gpu::TexturePiece {
                    texture: image.texture,
                    mip_level: 0,
                    array_layer: layer as u32,
                    origin: [0; 3],
                };
                staging.put(pixels, stride, piece, gpu::Extent { width, height, depth: 1 });
                bytes += pixels.len() as u64;
            }
        }
        bytes
    }

    /// Reads the planes of the IOSurface `h` holds, to be copied into `layer`'s by `develop`; the frame and the
    /// planes are let go once no frame reads them. A surface Metal will not read turns the decoders to planes.
    #[cfg(target_os = "macos")]
    fn surface(
        &mut self,
        context: &gpu::Context,
        gone: &mut Gone,
        layer: usize,
        (w, h, deep): (u32, u32, bool),
        frame: crate::HardwareFrame,
    ) {
        use gpu::TextureFormat as F;
        let (lf, cf) = if deep { (F::Rg8Unorm, F::Rgba8Unorm) } else { (F::R8Unorm, F::Rg8Unorm) };
        let ptr = frame.buffer.as_ptr();
        let half = (w.div_ceil(2), h.div_ceil(2));
        #[allow(unsafe_code, reason = "the decoder's IOSurface, alive while the frame holds it")]
        // SAFETY: `ptr` is a live IOSurfaceRef kept by `frame`; each texture takes a reference of its own.
        let planes = unsafe {
            [context.import_iosurface_plane(ptr, 0, lf, (w, h)), context.import_iosurface_plane(ptr, 1, cf, half)]
        };
        gone.frames.push(frame);
        if let [Some(a), Some(b)] = planes {
            gone.surfaces.extend([a, b]);
            self.surfaces[layer] = Some(Surface { planes: [a, b], deep, size: (w, h) });
        } else {
            gone.surfaces.extend(planes.into_iter().flatten());
            self.due[layer] = false;
            crate::paint::TAKES_HARDWARE_FRAMES.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// The videos' colours and their hazes, as the shapes read them.
    pub(super) fn views(&self) -> [gpu::TextureView; 2] {
        [self.sheets.colours.image.view, self.sheets.haze.image.view]
    }

    /// Bytes of its pictures on the GPU.
    pub(super) fn bytes(&self) -> u64 {
        self.sheets.images().iter().map(|i| i.bytes).sum()
    }

    /// The room the pictures have, as decoded.
    pub(super) fn size(&self) -> (u32, u32) {
        self.sheets.size
    }

    /// Hands back the lines of pictures drawn in place that frame `slot` read when last drawn.
    #[cfg(any(target_os = "android", target_os = "windows"))]
    pub(super) fn harvest(&mut self, slot: usize) {
        self.hardware.harvest(slot);
    }

    /// Turns the new pictures to colours and makes their hazes: two passes for each, none when no picture is new.
    pub(super) fn develop(&mut self, encoder: &mut gpu::CommandEncoder, sampler: gpu::Sampler) -> u32 {
        let s = self.sheets;
        let turn = Turn {
            luma: s.luma.view,
            chroma: s.chroma.view,
            sizes: self.sizes,
            luma16: s.luma16.view,
            chroma16: s.chroma16.view,
        };
        let haze = Haze { rgb: s.colours.image.view, linear_sampler: sampler, sizes: self.sizes };
        let mut passes = 0;
        for l in 0..2u32 {
            if !std::mem::take(&mut self.due[l as usize]) {
                continue;
            }
            let black = gpu::InitOp::Clear(gpu::TextureColor::OpaqueBlack);
            #[cfg(target_os = "macos")]
            if let Some(m) = self.surfaces[l as usize].take() {
                let (luma, chroma) = if m.deep { (s.luma16, s.chroma16) } else { (s.luma, s.chroma) };
                let half = (m.size.0.div_ceil(2), m.size.1.div_ceil(2));
                let mut t = encoder.transfer("surface");
                for (from, to, (width, height)) in [(m.planes[0], luma, m.size), (m.planes[1], chroma, half)] {
                    let piece =
                        |texture, array_layer| gpu::TexturePiece { texture, mip_level: 0, array_layer, origin: [0; 3] };
                    t.copy_texture_to_texture(
                        piece(from, 0),
                        piece(to.texture, l),
                        gpu::Extent { width, height, depth: 1 },
                    );
                }
            }
            #[cfg(any(target_os = "android", target_os = "windows"))]
            let decoded = self.hardware.holds(l as usize);
            #[cfg(not(any(target_os = "android", target_os = "windows")))]
            let decoded = false;
            if decoded {
                #[cfg(any(target_os = "android", target_os = "windows"))]
                self.hardware.convert(encoder, l, self.sizes, s.colours.layers[l as usize]);
            } else {
                let mut pass = open(encoder, "drawing", s.colours.layers[l as usize], black);
                let mut pc = pass.with(&self.convert);
                pc.bind(0, &turn);
                pc.draw(0, 3, l, 1);
            }
            let mut pass = open(encoder, "drawing", s.haze.layers[l as usize], black);
            let mut pc = pass.with(&self.haze);
            pc.bind(0, &haze);
            pc.draw(0, 3, l, 1);
            passes += 2;
        }
        passes
    }

    pub(super) fn destroy(&mut self, context: &gpu::Context) {
        #[cfg(any(target_os = "android", target_os = "windows"))]
        self.hardware.destroy(context);
        context.destroy_render_pipeline(&mut self.convert);
        context.destroy_render_pipeline(&mut self.haze);
        let mut gone = Gone::default();
        self.sheets.retire(context, &mut gone);
        gone.destroy(context);
    }
}
