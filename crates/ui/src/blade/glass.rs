//! Glass on Blade: the pictures, passes and shaders of glass.rs, each pass's picture bound by name.

use blade_graphics as gpu;

use super::{Gone, Image, Instances, Turn, attribute, open, shader};
use crate::Pane;
use crate::behind::{HALVES, Keeping, SEEN, copied, fit, frost, halved_size, looked_at};

/// What blur.wgsl reads: a picture, how it is sampled, and the part of it in use.
#[derive(Clone, Copy)]
struct Seen {
    source: gpu::TextureView,
    samp: gpu::Sampler,
    fit: [f32; 4],
}

impl gpu::ShaderData for Seen {
    fn layout() -> gpu::ShaderDataLayout {
        gpu::ShaderDataLayout {
            bindings: vec![
                ("source", gpu::ShaderBinding::Texture),
                ("samp", gpu::ShaderBinding::Sampler),
                ("fit", gpu::ShaderBinding::Plain { size: 16 }),
            ],
        }
    }

    fn fill(&self, mut ctx: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.source.bind_to(&mut ctx, 0);
        self.samp.bind_to(&mut ctx, 1);
        self.fit.bind_to(&mut ctx, 2);
    }
}

/// What glass.wgsl reads besides its panes: the window's size and the picture behind them.
#[derive(Clone, Copy)]
struct Looked {
    viewport: [f32; 4],
    behind: gpu::TextureView,
    samp: gpu::Sampler,
    fit: [f32; 4],
}

impl gpu::ShaderData for Looked {
    fn layout() -> gpu::ShaderDataLayout {
        gpu::ShaderDataLayout {
            bindings: vec![
                ("viewport", gpu::ShaderBinding::Plain { size: 16 }),
                ("behind", gpu::ShaderBinding::Texture),
                ("samp", gpu::ShaderBinding::Sampler),
                ("fit", gpu::ShaderBinding::Plain { size: 16 }),
            ],
        }
    }

    fn fill(&self, mut ctx: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.viewport.bind_to(&mut ctx, 0);
        self.behind.bind_to(&mut ctx, 1);
        self.samp.bind_to(&mut ctx, 2);
        self.fit.bind_to(&mut ctx, 3);
    }
}

fn pane_layout() -> gpu::VertexLayout {
    use gpu::VertexFormat::{F32Vec4, U32};
    gpu::VertexLayout {
        attributes: vec![
            attribute("rect", 0, F32Vec4),
            attribute("shape", 16, F32Vec4),
            attribute("tint", 32, U32),
            attribute("shade", 36, U32),
            attribute("one", 40, F32Vec4),
            attribute("two", 56, F32Vec4),
        ],
        stride: size_of::<Pane>() as u32,
    }
}

/// A picture to draw into and to look at, and what the shaders are told of the part of it in use.
#[derive(Clone, Copy, Debug)]
struct Sheet {
    image: Image,
    cap: (u32, u32),
    fit: [f32; 4],
}

impl Sheet {
    fn fit(&mut self, used: (u32, u32)) {
        self.fit = fit(self.cap, used);
    }
}

/// The scene and its halved copies, for one size of window, in pictures that may be larger.
#[derive(Debug)]
struct Behind {
    size: (u32, u32),
    cap: (u32, u32),
    scene: Sheet,
    /// The scene as it was when a clear pane came, for that pane to look at.
    clear: Option<Sheet>,
    halved: Vec<Sheet>,
    /// A fingerprint of what the frost and the clear sheet were last made of: made of it again, they are kept.
    made_of: [Option<u64>; 2],
}

impl Behind {
    fn sheets(&self) -> impl Iterator<Item = &Sheet> {
        [Some(&self.scene), self.clear.as_ref()].into_iter().flatten().chain(&self.halved)
    }
}

pub(super) struct Glass {
    format: gpu::TextureFormat,
    sampler: gpu::Sampler,
    copy: gpu::RenderPipeline,
    down: gpu::RenderPipeline,
    up: gpu::RenderPipeline,
    panes: gpu::RenderPipeline,
    /// Lays a smaller picture over the scene, stretched to the scene's size.
    stretch: gpu::RenderPipeline,
    /// The picture the music's pictures are drawn into when drawn smaller, and its size.
    small: Option<((u32, u32), Sheet)>,
    instances: Instances,
    /// This frame's panes, as sent.
    sent: Option<gpu::Buffer>,
    behind: Option<Behind>,
    pub(super) keeping: Keeping,
    /// The screen's turn: the pictures are the screen's size and orientation, the panes laid out in the window's.
    pub(super) turn: Turn,
}

impl Glass {
    pub(super) fn new(context: &gpu::Context, format: gpu::TextureFormat, sampler: gpu::Sampler) -> Self {
        let blur = shader(context, include_str!("../blur.wgsl"), "");
        let pane = shader(context, include_str!("../glass.wgsl"), "Pane");
        let none = gpu::PipelineConstants::default();
        let make = |shader: &gpu::Shader,
                    layout: &gpu::ShaderDataLayout,
                    fs: &str,
                    fetches: &[gpu::VertexFetchState<'_>],
                    blend: Option<gpu::BlendState>| {
            context.create_render_pipeline(gpu::RenderPipelineDesc {
                name: fs,
                data_layouts: &[layout],
                vertex: gpu::ShaderFunction { shader, entry_point: "vs", constants: &none },
                vertex_fetches: fetches,
                primitive: gpu::PrimitiveState {
                    topology: gpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                fragment: Some(gpu::ShaderFunction { shader, entry_point: fs, constants: &none }),
                color_targets: &[gpu::ColorTargetState { format, blend, write_mask: gpu::ColorWrites::ALL }],
                multisample_state: Default::default(),
            })
        };
        let seen = <Seen as gpu::ShaderData>::layout();
        let looked = <Looked as gpu::ShaderData>::layout();
        let pane_layout = pane_layout();
        let per_pane = [gpu::VertexFetchState { layout: &pane_layout, instanced: true }];
        let over = Some(gpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        Self {
            format,
            sampler,
            copy: make(&blur, &seen, "copy", &[], None),
            down: make(&blur, &seen, "down", &[], None),
            up: make(&blur, &seen, "up", &[], None),
            panes: make(&pane, &looked, "fs", &per_pane, over),
            stretch: make(&blur, &seen, "copy", &[], over),
            small: None,
            instances: Instances::default(),
            sent: None,
            behind: None,
            keeping: Keeping::default(),
            turn: Turn::default(),
        }
    }

    fn sheet(&self, context: &gpu::Context, new: &mut Vec<gpu::Texture>, (w, h): (u32, u32)) -> Sheet {
        let usage = gpu::TextureUsage::TARGET | gpu::TextureUsage::RESOURCE | gpu::TextureUsage::COPY;
        let image = Image::new(context, self.format, (w.max(1), h.max(1), 1), gpu::ViewDimension::D2, usage);
        new.push(image.texture);
        Sheet { image, cap: (w, h), fit: fit((w, h), (w, h)) }
    }

    /// Makes ready for a frame with panes: the pictures at the window's size, the panes sent to the GPU. A screen
    /// that can be copied from (`on_screen`) is drawn on as it is; otherwise gives the picture to draw the frame into.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn begin(
        &mut self,
        (context, new, gone): (&gpu::Context, &mut Vec<gpu::Texture>, &mut Gone),
        slot: usize,
        size: (u32, u32),
        (panes, clear): (&[Pane], bool),
        on_screen: bool,
    ) -> Option<gpu::TextureView> {
        if let Some(cap) = self.keeping.remake(self.behind.as_ref().map(|b| (b.cap, b.size)), size) {
            if let Some(old) = self.behind.take() {
                gone.extend(old.sheets().map(|s| s.image));
            }
            let scene = self.sheet(context, new, cap);
            let halved = (1..=HALVES).map(|n| self.sheet(context, new, (cap.0 >> n, cap.1 >> n))).collect();
            self.behind = Some(Behind { size: cap, cap, scene, clear: None, halved, made_of: [None; 2] });
        }
        if let Some(cap) = self.behind.as_ref().filter(|b| clear && b.clear.is_none()).map(|b| b.cap) {
            let mut sheet = self.sheet(context, new, cap);
            sheet.fit(size);
            if let Some(b) = self.behind.as_mut() {
                b.clear = Some(sheet);
                b.made_of[1] = None;
            }
        }
        if let Some(b) = self.behind.as_mut().filter(|b| b.size != size) {
            b.size = size;
            b.scene.fit(size);
            b.clear.iter_mut().for_each(|c| c.fit(size));
            for (n, h) in b.halved.iter_mut().enumerate() {
                h.fit(halved_size(size, n + 1));
            }
        }
        self.sent = Some(self.instances.send(context, slot, bytemuck::cast_slice(panes)).0);
        if on_screen {
            return None;
        }
        self.behind.as_ref().map(|b| b.scene.image.view)
    }

    /// A picture of `size` to draw the music's pictures into, kept from frame to frame.
    pub(super) fn small(
        &mut self,
        (context, new, gone): (&gpu::Context, &mut Vec<gpu::Texture>, &mut Gone),
        size: (u32, u32),
    ) -> gpu::TextureView {
        match &self.small {
            Some((had, sheet)) if *had == size => sheet.image.view,
            _ => {
                self.unshrink(gone);
                let sheet = self.sheet(context, new, size);
                self.small = Some((size, sheet));
                sheet.image.view
            }
        }
    }

    /// Lays the small picture over the part `within` of the scene, as x, y, width and height in pixels.
    pub(super) fn stretch(&self, pass: &mut gpu::RenderCommandEncoder<'_>, [x, y, w, h]: [u32; 4], size: (u32, u32)) {
        let Some((_, small)) = &self.small else { return };
        if w == 0 || h == 0 {
            return;
        }
        pass.set_scissor_rect(&self.turn.scissor([x, y, w, h], size));
        {
            // Metal's encoder ends with its drop, so it must be gone before the pass is touched again.
            let mut pc = pass.with(&self.stretch);
            pc.bind(0, &Seen { source: small.image.view, samp: self.sampler, fit: small.fit });
            pc.draw(0, 3, 0, 1);
        }
        let (w, h) = self.turn.size(size);
        pass.set_scissor_rect(&gpu::ScissorRect { x: 0, y: 0, w, h });
    }

    /// Keeps a pass over the scene to the part of its picture in use.
    pub(super) fn fit_pass(&self, pass: &mut gpu::RenderCommandEncoder<'_>) {
        if let Some(b) = &self.behind {
            pass.set_viewport(&viewport(b.size));
        }
    }

    /// Lets go of the small picture, when no frame draws into it.
    pub(super) fn unshrink(&mut self, gone: &mut Gone) {
        gone.extend(self.small.take().map(|s| s.1.image));
    }

    /// Lets go of the pictures once frames have gone without a pane for a while.
    pub(super) fn rest(&mut self, gone: &mut Gone) {
        if self.keeping.rest()
            && let Some(old) = self.behind.take()
        {
            gone.extend(old.sheets().map(|s| s.image));
        }
    }

    /// Fills the part `within` of `to` (all of it when none is given) with what `of` shows there.
    fn fill(
        &self,
        encoder: &mut gpu::CommandEncoder,
        (name, to): (&str, gpu::TextureView),
        with: &gpu::RenderPipeline,
        of: &Sheet,
        (used, within): ((u32, u32), Option<[u32; 4]>),
    ) {
        let mut pass = open(encoder, name, to, gpu::InitOp::Clear(gpu::TextureColor::OpaqueBlack));
        pass.set_viewport(&viewport(used));
        if let Some([x, y, w, h]) = within {
            if w == 0 || h == 0 {
                return;
            }
            pass.set_scissor_rect(&gpu::ScissorRect { x: x as i32, y: y as i32, w, h });
        }
        let mut pc = pass.with(with);
        pc.bind(0, &Seen { source: of.image.view, samp: self.sampler, fit: of.fit });
        pc.draw(0, 3, 0, 1);
    }

    /// Blurs the scene as drawn so far, between two passes over it; for clear panes it is only copied. A screen
    /// that can be copied from (`screen`) first gives the scene the part the panes look at. Kept, and false, when
    /// `print` says the scene and panes are those the sheet was last made of.
    pub(super) fn blur(
        &mut self,
        encoder: &mut gpu::CommandEncoder,
        (panes, clear): (&[Pane], bool),
        screen: Option<gpu::Texture>,
        print: Option<u64>,
    ) -> bool {
        let Some(made_of) = self.behind.as_mut().map(|b| &mut b.made_of[usize::from(clear)]) else { return false };
        if print.is_some() && *made_of == print {
            return false;
        }
        *made_of = print;
        let Some(b) = &self.behind else { return false };
        let window = self.turn.size(b.size);
        let seen = self.turn.rect(looked_at(panes, window), window);
        if let Some((screen, [x, y, w, h])) = screen.zip(copied(seen, b.size)) {
            let piece = |texture| gpu::TexturePiece { texture, mip_level: 0, array_layer: 0, origin: [x, y, 0] };
            let extent = gpu::Extent { width: w, height: h, depth: 1 };
            // Timed as copying, not frosting: wgpu's frost leaves this copy out, so the two compare.
            encoder.transfer("copy").copy_texture_to_texture(piece(screen), piece(b.scene.image.texture), extent);
        }
        if clear {
            if let Some(c) = &b.clear {
                self.fill(encoder, ("frost", c.image.view), &self.copy, &b.scene, (b.size, Some(seen)));
            }
            return true;
        }
        let sheet = |n: usize| if n == 0 { &b.scene } else { &b.halved[n - 1] };
        for s in frost(seen, b.size) {
            let with = if s.up { &self.up } else { &self.down };
            self.fill(encoder, ("frost", sheet(s.to).image.view), with, sheet(s.from), (s.used, Some(s.within)));
        }
        true
    }

    /// Draws `panes` of those sent, in a pass over the scene.
    pub(super) fn draw(
        &self,
        pass: &mut gpu::RenderCommandEncoder<'_>,
        panes: std::ops::Range<u32>,
        clear: bool,
        size: (u32, u32),
    ) {
        let (Some(b), Some(sent)) = (&self.behind, self.sent) else { return };
        let seen = if clear { b.clear.as_ref() } else { None }.unwrap_or(&b.halved[SEEN]);
        let mut pc = pass.with(&self.panes);
        pc.bind(
            0,
            &Looked { viewport: self.turn.uniform(size), behind: seen.image.view, samp: self.sampler, fit: seen.fit },
        );
        pc.bind_vertex(0, sent.into());
        pc.draw(0, 4, panes.start, panes.end - panes.start);
    }

    /// Bytes of its pictures on the GPU.
    pub(super) fn bytes(&self) -> u64 {
        let behind = self.behind.iter().flat_map(Behind::sheets);
        behind.chain(self.small.iter().map(|s| &s.1)).map(|s| s.image.bytes).sum()
    }

    /// Copies the finished scene to the screen.
    pub(super) fn show(&self, encoder: &mut gpu::CommandEncoder, screen: gpu::TextureView) {
        if let Some(b) = &self.behind {
            self.fill(encoder, ("copy", screen), &self.copy, &b.scene, (b.size, None));
        }
    }

    pub(super) fn destroy(&mut self, context: &gpu::Context) {
        for p in [&mut self.copy, &mut self.down, &mut self.up, &mut self.panes, &mut self.stretch] {
            context.destroy_render_pipeline(p);
        }
        let behind = self.behind.iter().flat_map(Behind::sheets);
        for s in behind.chain(self.small.iter().map(|s| &s.1)) {
            s.image.destroy(context);
        }
        self.instances.destroy(context);
    }
}

/// The top left `used` of a picture, as a pass's viewport.
fn viewport(used: (u32, u32)) -> gpu::Viewport {
    gpu::Viewport { x: 0.0, y: 0.0, w: used.0.max(1) as f32, h: used.1.max(1) as f32, depth: 0.0..1.0 }
}
