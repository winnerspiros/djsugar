//! Videos' pictures read where the phone's decoder left them: each of its few buffers imported once, kept while
//! the decoder cycles them, and turned to colours by film.wgsl's `convert_frame` through a Y'CbCr sampler that
//! hands it the codes as stored, with no copy of the planes on the CPU or the GPU.

use blade_graphics as gpu;

use super::{Gone, open, shader};
use crate::HardwareFrame;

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

/// A kind of buffer, its sampler and the pipeline made with it.
struct Kind {
    format: gpu::HardwareBufferFormat,
    sampler: gpu::YcbcrSampler,
    pipeline: gpu::RenderPipeline,
}

/// A buffer of the decoder's, by its address, imported.
struct Import {
    buffer: usize,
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
        let buffer = f.buffer.as_ptr() as usize;
        let known = self.imports.iter().any(|i| i.buffer == buffer);
        let read = known || self.import(context, &f, colours);
        let old = std::mem::replace(&mut self.held[layer], read.then_some(f));
        gone.frames.extend(old);
        let (uploads, held) = (self.uploads, self.held.clone());
        let shown = |i: &Import| held.iter().flatten().any(|f| f.buffer.as_ptr() as usize == i.buffer);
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

    fn import(&mut self, context: &gpu::Context, f: &HardwareFrame, colours: gpu::TextureFormat) -> bool {
        let ptr = f.buffer.as_ptr();
        #[allow(unsafe_code, reason = "the decoder's buffer, alive while the frame holds it")]
        // SAFETY: `ptr` is a live AHardwareBuffer: `f` keeps it from being given back.
        let Some(format) = (unsafe { context.hardware_buffer_format(ptr) }) else { return false };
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
                self.kinds.push(Kind { format, sampler, pipeline });
                self.kinds.len() - 1
            }
        };
        #[allow(unsafe_code, reason = "the decoder's buffer, alive while the frame holds it")]
        // SAFETY: as above; the import takes a reference of its own.
        let image = unsafe { context.import_hardware_buffer(ptr, f.size, &self.kinds[kind].sampler) };
        let Some(image) = image else { return false };
        self.imports.push(Import { buffer: ptr as usize, image, kind, used: 0 });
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
        &self,
        encoder: &mut gpu::CommandEncoder,
        layer: u32,
        sizes: [[f32; 4]; 4],
        to: gpu::TextureView,
    ) {
        let Some(f) = &self.held[layer as usize] else { return };
        let buffer = f.buffer.as_ptr() as usize;
        let Some(import) = self.imports.iter().find(|i| i.buffer == buffer) else { return };
        encoder.acquire_hardware_buffer(&import.image);
        let place = [f.origin.0 as f32, f.origin.1 as f32, f.size.0 as f32, f.size.1 as f32];
        let mut pass = open(encoder, "drawing", to, gpu::InitOp::Clear(gpu::TextureColor::OpaqueBlack));
        let mut pc = pass.with(&self.kinds[import.kind].pipeline);
        pc.bind(0, &Framed { frame: import.image.view, sizes, place });
        pc.draw(0, 3, layer, 1);
        mark_in_place(false);
    }

    pub(super) fn destroy(&mut self, context: &gpu::Context) {
        self.held = [None, None];
        for i in self.imports.drain(..) {
            context.destroy_hardware_buffer_image(i.image);
        }
        for mut k in self.kinds.drain(..) {
            context.destroy_render_pipeline(&mut k.pipeline);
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
