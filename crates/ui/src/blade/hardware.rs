//! Videos' pictures read where the decoder left them (a phone's hardware buffers, Windows' shared D3D11 textures): each of its few buffers imported once, kept while
//! the decoder cycles them, and turned to colours by film.wgsl's `convert_frame` through a Y'CbCr sampler that
//! hands it the codes as stored, with no copy of the planes on the CPU or the GPU.

use blade_graphics as gpu;

use super::{FRAMES, Gone, Image, open, shader};
use crate::HardwareFrame;
use crate::look::{Look, WIDE};

/// Imports kept, most recently used first: each of the two video layers's ImageReader cycles 5 buffers, and each held
/// import pins a whole decoded picture, so a recycled buffer's stale import is let go at once.
const KEPT: usize = 10;

/// What `convert_frame` reads.
#[derive(Clone, Copy)]
struct Framed {
    frame: gpu::TextureView,
    sizes: [[f32; 4]; 4],
    place: [f32; 4],
}

/// The layout of `convert_frame`'s pipeline, made with its sampler.
fn framed_layout(sampler: gpu::Sampler) -> gpu::ShaderDataLayout {
    gpu::ShaderDataLayout {
        bindings: vec![
            ("frame", gpu::ShaderBinding::YcbcrTexture { sampler }),
            ("sizes", gpu::ShaderBinding::Plain { size: 64 }),
            ("place", gpu::ShaderBinding::Plain { size: 16 }),
        ],
    }
}

impl gpu::ShaderData for Framed {
    fn layout() -> gpu::ShaderDataLayout {
        unreachable!("the layout holds the pipeline's own sampler: see `framed_layout`")
    }

    fn fill(&self, mut ctx: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.frame.bind_to(&mut ctx, 0);
        self.sizes.bind_to(&mut ctx, 1);
        self.place.bind_to(&mut ctx, 2);
    }
}

/// What `look_frame` reads.
#[derive(Clone, Copy)]
struct Looking {
    frame: gpu::TextureView,
    place: [f32; 4],
    look: [[f32; 4]; 7],
}

fn looking_layout(sampler: gpu::Sampler) -> gpu::ShaderDataLayout {
    gpu::ShaderDataLayout {
        bindings: vec![
            ("frame", gpu::ShaderBinding::YcbcrTexture { sampler }),
            ("place", gpu::ShaderBinding::Plain { size: 16 }),
            ("look", gpu::ShaderBinding::Plain { size: 112 }),
        ],
    }
}

impl gpu::ShaderData for Looking {
    fn layout() -> gpu::ShaderDataLayout {
        unreachable!("the layout holds the pipeline's own sampler: see `looking_layout`")
    }

    fn fill(&self, mut ctx: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.frame.bind_to(&mut ctx, 0);
        self.place.bind_to(&mut ctx, 1);
        self.look.bind_to(&mut ctx, 2);
    }
}

/// A kind of buffer, its sampler and the pipelines made with it: to colours, and to the lines bars are found on.
struct Kind {
    format: gpu::HardwareBufferFormat,
    sampler: gpu::YcbcrSampler,
    pipeline: gpu::RenderPipeline,
    looking: gpu::RenderPipeline,
}

/// A layer's lines as the GPU writes them, and a buffer for each frame in flight that they are copied into, read
/// once that frame's fence has passed anyway: nothing waits on them.
#[derive(Default)]
struct Lines {
    target: Option<Image>,
    fresh: bool,
    /// Asked for with the picture last taken, and not yet drawn.
    due: bool,
    ring: [Option<(gpu::Buffer, usize)>; FRAMES],
    sent: [Option<(Look, usize)>; FRAMES],
}

/// A buffer of the decoder's, by its address and key, imported.
struct Import {
    buffer: (usize, u64),
    image: gpu::HardwareBufferImage,
    kind: usize,
    used: u64,
}

#[derive(Default)]
pub(super) struct Hardware {
    kinds: Vec<Kind>,
    imports: Vec<Import>,
    /// Each layer's picture, kept while shown: the room for it may be made anew, and it turned to colours again.
    held: [Option<HardwareFrame>; 2],
    uploads: u64,
    lines: [Lines; 2],
    /// The frame in flight drawn now.
    slot: usize,
}

impl Hardware {
    /// Takes `f` as `layer`'s picture, imported unless it was; false when the GPU cannot read it.
    pub(super) fn take(
        &mut self,
        (context, gone): (&gpu::Context, &mut Gone),
        layer: usize,
        f: HardwareFrame,
        colours: gpu::TextureFormat,
    ) -> bool {
        self.uploads += 1;
        let buffer = (f.buffer.as_ptr() as usize, f.key);
        let known = self.imports.iter().any(|i| i.buffer == buffer);
        let read = known || self.import(context, &f, colours);
        let rows = f.look.as_ref().map_or(0, Look::rows);
        if read && rows > 0 {
            self.room(context, gone, layer, rows);
        }
        self.lines[layer].due = read && rows > 0;
        let old = std::mem::replace(&mut self.held[layer], read.then_some(f));
        gone.frames.extend(old);
        let (uploads, held) = (self.uploads, self.held.clone());
        let shown = |i: &Import| held.iter().flatten().any(|f| (f.buffer.as_ptr() as usize, f.key) == i.buffer);
        for i in &mut self.imports {
            if i.buffer == buffer {
                i.used = uploads;
            }
        }
        let mut imports = std::mem::take(&mut self.imports);
        imports.sort_by_key(|i| std::cmp::Reverse(i.used));
        let (keep, unused): (Vec<_>, Vec<_>) =
            imports.into_iter().enumerate().partition(|(n, i)| *n < KEPT || shown(i));
        let (keep, unused) = (keep.into_iter().map(|(_, i)| i), unused.into_iter().map(|(_, i)| i));
        self.imports = keep.collect();
        gone.imports.extend(unused.map(|i| i.image));
        read
    }

    /// Makes `layer`'s target and buffers hold `rows` rows at least, letting the smaller go once unread.
    fn room(&mut self, context: &gpu::Context, gone: &mut Gone, layer: usize, rows: usize) {
        let l = &mut self.lines[layer];
        if l.target.as_ref().is_none_or(|t| (t.height as usize) < rows) {
            let usage = gpu::TextureUsage::TARGET | gpu::TextureUsage::COPY;
            let size = (WIDE as u32, rows as u32, 1);
            let image = Image::new(context, gpu::TextureFormat::R8Unorm, size, gpu::ViewDimension::D2, usage);
            gone.extend(l.target.replace(image));
            l.fresh = true;
        }
        for b in &mut l.ring {
            if b.as_ref().is_none_or(|(_, r)| *r < rows) {
                let size = (rows * WIDE) as u64;
                let made =
                    context.create_buffer(gpu::BufferDesc { name: "lines", size, memory: gpu::Memory::Download });
                gone.buffers.extend(b.replace((made, rows)).map(|(b, _)| b));
                // Lines on their way into the buffer let go are not read from the new one.
                l.sent = Default::default();
            }
        }
    }

    /// Hands back the lines read in frame `slot` when it was last drawn, now that its fence has passed.
    pub(super) fn harvest(&mut self, slot: usize) {
        self.slot = slot;
        for l in &mut self.lines {
            let (Some((look, rows)), Some((buffer, _))) = (l.sent[slot].take(), &l.ring[slot]) else { continue };
            #[allow(unsafe_code, reason = "reading memory the GPU copied a picture's lines into")]
            // SAFETY: the buffer holds `rows` rows, written by a copy the wait for this slot's fence saw finished.
            let bytes = unsafe { std::slice::from_raw_parts(buffer.data(), rows * WIDE) };
            look.to.put(look.whole, look.cut, bytes);
        }
    }

    /// Reads the lines `layer`'s picture asked for into the slot's buffer, if it asked: one pass of a few texels
    /// for each line, then a copy of them.
    fn look(&mut self, encoder: &mut gpu::CommandEncoder, layer: usize, import: usize, place: [f32; 4]) {
        let (slot, l) = (self.slot, &mut self.lines[layer]);
        if !std::mem::take(&mut l.due) {
            return;
        }
        let fresh = std::mem::take(&mut l.fresh);
        let (Some(f), Some(target), Some((buffer, _))) = (&self.held[layer], &l.target, &l.ring[slot]) else { return };
        let Some(look) = &f.look else { return };
        if fresh {
            encoder.init_texture(target.texture);
        }
        let rows = look.rows();
        let [w0, w1, w2] = look.whole.uniform();
        let [c0, c1, c2] = look.cut.unwrap_or_default().uniform();
        let at = [w0, w1, w2, c0, c1, c2, [rows as f32, 0.0, 0.0, 0.0]];
        let import = &self.imports[import];
        {
            let clear = gpu::InitOp::Clear(gpu::TextureColor::TransparentBlack);
            let mut pass = open(encoder, "looking", target.view, clear);
            // Only the rows the lines take are drawn: a few once the bars hold still.
            pass.set_scissor_rect(&gpu::ScissorRect { x: 0, y: 0, w: WIDE as u32, h: rows as u32 });
            let mut pc = pass.with(&self.kinds[import.kind].looking);
            pc.bind(0, &Looking { frame: import.image.view, place, look: at });
            pc.draw(0, 3, 0, 1);
        }
        let extent = gpu::Extent { width: WIDE as u32, height: rows as u32, depth: 1 };
        encoder.transfer("lines").copy_texture_to_buffer(target.texture.into(), (*buffer).into(), WIDE as u32, extent);
        l.sent[slot] = Some((look.clone(), rows));
    }

    fn import(&mut self, context: &gpu::Context, f: &HardwareFrame, colours: gpu::TextureFormat) -> bool {
        let ptr = f.buffer.as_ptr();
        #[cfg(target_os = "android")]
        #[allow(unsafe_code, reason = "the decoder's buffer, alive while the frame holds it")]
        // SAFETY: `ptr` is a live AHardwareBuffer: `f` keeps it from being given back.
        let Some(format) = (unsafe { context.hardware_buffer_format(ptr) }) else { return false };
        #[cfg(target_os = "windows")]
        let Some(format) = context.d3d11_texture_format(f.deep) else { return false };
        let kind = match self.kinds.iter().position(|k| k.format == format) {
            Some(k) => k,
            None => {
                mark_in_place(true);
                let sampler = context.create_ycbcr_sampler(format, gpu::YcbcrModel::Identity, false);
                let film = shader(context, include_str!("../film.wgsl"), "");
                let none = gpu::PipelineConstants::default();
                let fs = gpu::ShaderFunction { shader: &film, entry_point: "convert_frame", constants: &none };
                let pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
                    name: "convert_frame",
                    data_layouts: &[&framed_layout(sampler.sampler)],
                    vertex: gpu::ShaderFunction { shader: &film, entry_point: "vs", constants: &none },
                    vertex_fetches: &[],
                    primitive: Default::default(),
                    depth_stencil: None,
                    fragment: Some(fs),
                    color_targets: &[colours.into()],
                    multisample_state: Default::default(),
                });
                let fs = gpu::ShaderFunction { shader: &film, entry_point: "look_frame", constants: &none };
                let looking = context.create_render_pipeline(gpu::RenderPipelineDesc {
                    name: "look_frame",
                    data_layouts: &[&looking_layout(sampler.sampler)],
                    vertex: gpu::ShaderFunction { shader: &film, entry_point: "vs", constants: &none },
                    vertex_fetches: &[],
                    primitive: Default::default(),
                    depth_stencil: None,
                    fragment: Some(fs),
                    color_targets: &[gpu::TextureFormat::R8Unorm.into()],
                    multisample_state: Default::default(),
                });
                self.kinds.push(Kind { format, sampler, pipeline, looking });
                self.kinds.len() - 1
            }
        };
        #[cfg(target_os = "android")]
        #[allow(unsafe_code, reason = "the decoder's buffer, alive while the frame holds it")]
        // SAFETY: as above; the import takes a reference of its own.
        let image = unsafe { context.import_hardware_buffer(ptr, f.size, &self.kinds[kind].sampler) };
        #[cfg(target_os = "windows")]
        #[allow(unsafe_code, reason = "the decoder's shared texture, alive while the frame holds it")]
        // SAFETY: `ptr` is the NT handle of a live NV12/P010 texture on the renderer's adapter, kept open by `f`.
        let image = unsafe { context.import_d3d11_texture(ptr as isize, f.size, &self.kinds[kind].sampler) };
        let Some(image) = image else { return false };
        self.imports.push(Import { buffer: (ptr as usize, f.key), image, kind, used: 0 });
        true
    }

    /// Lets go of `layer`'s picture, once no frame reads it.
    pub(super) fn let_go(&mut self, layer: usize, gone: &mut Gone) {
        gone.frames.extend(self.held[layer].take());
    }

    /// Whether `layer` shows a picture of the decoder's.
    pub(super) fn holds(&self, layer: usize) -> bool {
        self.held[layer].is_some()
    }

    /// Turns `layer`'s picture to colours, into `to`.
    pub(super) fn convert(
        &mut self,
        encoder: &mut gpu::CommandEncoder,
        layer: u32,
        sizes: [[f32; 4]; 4],
        to: gpu::TextureView,
    ) {
        let Some(f) = &self.held[layer as usize] else { return };
        let buffer = (f.buffer.as_ptr() as usize, f.key);
        let Some(n) = self.imports.iter().position(|i| i.buffer == buffer) else { return };
        let import = &self.imports[n];
        encoder.acquire_hardware_buffer(&import.image);
        let place = [f.origin.0 as f32, f.origin.1 as f32, f.size.0 as f32, f.size.1 as f32];
        {
            let mut pass = open(encoder, "drawing", to, gpu::InitOp::Clear(gpu::TextureColor::OpaqueBlack));
            let mut pc = pass.with(&self.kinds[import.kind].pipeline);
            pc.bind(0, &Framed { frame: import.image.view, sizes, place });
            pc.draw(0, 3, layer, 1);
        }
        mark_in_place(false);
        // The lines read in the whole buffer: `look`'s rectangles are of the buffer, not of the cut drawn.
        self.look(encoder, layer as usize, n, [0.0, 0.0, place[2], place[3]]);
    }

    pub(super) fn destroy(&mut self, context: &gpu::Context) {
        self.held = [None, None];
        for i in self.imports.drain(..) {
            context.destroy_hardware_buffer_image(i.image);
        }
        for l in &mut self.lines {
            l.sent = Default::default();
            l.target.take().into_iter().for_each(|t| t.destroy(context));
            l.ring.iter_mut().filter_map(Option::take).for_each(|(b, _)| context.destroy_buffer(b));
        }
        for mut k in self.kinds.drain(..) {
            context.destroy_render_pipeline(&mut k.pipeline);
            context.destroy_render_pipeline(&mut k.looking);
            context.destroy_ycbcr_sampler(k.sampler);
        }
    }
}

/// Whether the in-place mark is there: 0 never, 1 written, 2 taken away.
static IN_PLACE_MARKED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Writes the mark before the first in-place picture is drawn, and takes it away once one was.
fn mark_in_place(drawing: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    let Some(path) = crate::paint::IN_PLACE_MARK.get() else { return };
    if drawing && IN_PLACE_MARKED.compare_exchange(0, 1, Relaxed, Relaxed).is_ok() {
        let _ = std::fs::write(path, b"drawing a video in place");
    } else if !drawing && IN_PLACE_MARKED.compare_exchange(1, 2, Relaxed, Relaxed).is_ok() {
        let _ = std::fs::remove_file(path);
    }
}
