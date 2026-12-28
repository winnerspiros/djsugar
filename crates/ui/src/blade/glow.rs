//! The music's pictures' light on Blade: the pictures and passes of glow.rs, each pass's pictures bound by name.

use blade_graphics as gpu;

use super::{Gone, Image, Maker, Turn, open, shader};
use crate::light::{Lit, Plan, Tier};
use crate::scenes::Scenes;

pub(super) const HIGH: gpu::TextureFormat = gpu::TextureFormat::Rgba16Float;

/// What post.wgsl reads: a picture, how it is sampled, the bloom and the rays, and the light.
#[derive(Clone, Copy)]
struct Post {
    source: gpu::TextureView,
    samp: gpu::Sampler,
    glow: gpu::TextureView,
    rays: gpu::TextureView,
    light: Lit,
}

impl gpu::ShaderData for Post {
    fn layout() -> gpu::ShaderDataLayout {
        gpu::ShaderDataLayout {
            bindings: vec![
                ("source", gpu::ShaderBinding::Texture),
                ("samp", gpu::ShaderBinding::Sampler),
                ("glow", gpu::ShaderBinding::Texture),
                ("rays", gpu::ShaderBinding::Texture),
                ("light", gpu::ShaderBinding::Plain { size: size_of::<Lit>() as u32 }),
            ],
        }
    }

    fn fill(&self, mut ctx: gpu::PipelineContext) {
        use gpu::ShaderBindable as _;
        self.source.bind_to(&mut ctx, 0);
        self.samp.bind_to(&mut ctx, 1);
        self.glow.bind_to(&mut ctx, 2);
        self.rays.bind_to(&mut ctx, 3);
        self.light.bind_to(&mut ctx, 4);
    }
}

/// The pictures of one plan.
struct Sheets {
    plan: Plan,
    scene: Image,
    levels: Vec<Image>,
    rays: Image,
}

impl Sheets {
    fn images(&self) -> impl Iterator<Item = Image> + '_ {
        [self.scene, self.rays].into_iter().chain(self.levels.iter().copied())
    }
}

pub(super) struct Glow {
    sampler: gpu::Sampler,
    /// A texel standing in for the pictures a pass does not read.
    none: Image,
    bright: gpu::RenderPipeline,
    down: gpu::RenderPipeline,
    up: gpu::RenderPipeline,
    rays: gpu::RenderPipeline,
    finish: gpu::RenderPipeline,
    sheets: Option<Sheets>,
    lit: Lit,
    /// The pictures' own pipelines into the half-float picture.
    pub(super) scenes: Scenes<gpu::RenderPipeline>,
}

impl Glow {
    /// The passes for a page of `format`, and the pictures' pipelines made in high range by `maker`.
    pub(super) fn new(context: &gpu::Context, format: gpu::TextureFormat, sampler: gpu::Sampler, maker: Maker) -> Self {
        let post = shader(context, include_str!("../post.wgsl"), "");
        let none = gpu::PipelineConstants::default();
        let layout = <Post as gpu::ShaderData>::layout();
        let make = |fs: &str, format, blend| {
            context.create_render_pipeline(gpu::RenderPipelineDesc {
                name: fs,
                data_layouts: &[&layout],
                vertex: gpu::ShaderFunction { shader: &post, entry_point: "vs", constants: &none },
                vertex_fetches: &[],
                primitive: gpu::PrimitiveState {
                    topology: gpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                fragment: Some(gpu::ShaderFunction { shader: &post, entry_point: fs, constants: &none }),
                color_targets: &[gpu::ColorTargetState { format, blend, write_mask: gpu::ColorWrites::ALL }],
                multisample_state: Default::default(),
            })
        };
        let usage = gpu::TextureUsage::TARGET | gpu::TextureUsage::RESOURCE;
        Self {
            sampler,
            none: Image::new(context, HIGH, (1, 1, 1), gpu::ViewDimension::D2, usage),
            bright: make("fs_bright", HIGH, None),
            down: make("fs_down", HIGH, None),
            up: make("fs_up", HIGH, Some(gpu::BlendState::ADDITIVE)),
            rays: make("fs_rays", HIGH, None),
            finish: make("fs_finish", format, Some(gpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            sheets: None,
            lit: Lit::default(),
            scenes: Scenes::new(maker),
        }
    }

    /// Readies a frame at `tier` for a screen's picture of `size`, the pictures `shrink` times smaller on a hot
    /// phone, lit as `lit` says: gives the picture to draw them into.
    pub(super) fn begin(
        &mut self,
        (context, new, gone): (&gpu::Context, &mut Vec<gpu::Texture>, &mut Gone),
        size: (u32, u32),
        (tier, shrink): (Tier, u32),
        lit: Lit,
    ) -> gpu::TextureView {
        let plan = Plan::new(size, tier, shrink);
        if self.sheets.as_ref().is_none_or(|s| s.plan != plan) {
            self.rest(gone);
            let mut picture = |(w, h): (u32, u32)| {
                let usage = gpu::TextureUsage::TARGET | gpu::TextureUsage::RESOURCE;
                let image = Image::new(context, HIGH, (w, h, 1), gpu::ViewDimension::D2, usage);
                new.push(image.texture);
                image
            };
            let (scene, rays) = (picture(plan.scene), picture(plan.rays()));
            let levels = plan.levels.iter().map(|&l| picture(l)).collect();
            self.sheets = Some(Sheets { plan, scene, levels, rays });
        }
        self.lit = lit;
        self.sheets.as_ref().map_or(self.none.view, |s| s.scene.view)
    }

    /// The passes between the pictures drawn and the page, as glow.rs runs them. Gives the passes run.
    pub(super) fn spread(&self, encoder: &mut gpu::CommandEncoder) -> u32 {
        let Some(s) = &self.sheets else { return 0 };
        let none = self.none.view;
        let run = |encoder: &mut gpu::CommandEncoder, to: &Image, with, source: &Image, init| {
            let mut pass = open(encoder, "glow", to.view, init);
            let mut pc = pass.with(with);
            let post = Post { source: source.view, samp: self.sampler, glow: none, rays: none, light: self.lit };
            pc.bind(0, &post);
            pc.draw(0, 3, 0, 1);
        };
        let clear = gpu::InitOp::Clear(gpu::TextureColor::TransparentBlack);
        run(encoder, &s.levels[0], &self.bright, &s.scene, clear);
        for n in 1..s.levels.len() {
            run(encoder, &s.levels[n], &self.down, &s.levels[n - 1], clear);
            if n == 1 {
                run(encoder, &s.rays, &self.rays, &s.levels[1], clear);
            }
        }
        for n in (1..s.levels.len()).rev() {
            run(encoder, &s.levels[n - 1], &self.up, &s.levels[n], gpu::InitOp::Load);
        }
        (s.levels.len() * 2) as u32
    }

    /// Lays the lit pictures onto the page over the window's part `rect` of a window of `size`.
    pub(super) fn finish(
        &self,
        pass: &mut gpu::RenderCommandEncoder<'_>,
        rect: [u32; 4],
        size: (u32, u32),
        turn: Turn,
    ) {
        let Some(s) = &self.sheets else { return };
        if rect[2] == 0 || rect[3] == 0 {
            return;
        }
        pass.set_scissor_rect(&turn.scissor(rect, size));
        {
            // Metal's encoder ends with its drop, so it must be gone before the pass is touched again.
            let mut pc = pass.with(&self.finish);
            let light = self.lit;
            pc.bind(
                0,
                &Post { source: s.scene.view, samp: self.sampler, glow: s.levels[0].view, rays: s.rays.view, light },
            );
            pc.draw(0, 3, 0, 1);
        }
        let (w, h) = turn.size(size);
        pass.set_scissor_rect(&gpu::ScissorRect { x: 0, y: 0, w, h });
    }

    /// Lets go of the pictures, when no frame draws into them.
    pub(super) fn rest(&mut self, gone: &mut Gone) {
        gone.extend(self.sheets.take().iter().flat_map(Sheets::images));
    }

    /// Bytes of its pictures on the GPU.
    pub(super) fn bytes(&self) -> u64 {
        self.sheets.iter().flat_map(Sheets::images).map(|i| i.bytes).sum()
    }

    pub(super) fn destroy(&mut self, context: &gpu::Context) {
        for p in [&mut self.bright, &mut self.down, &mut self.up, &mut self.rays, &mut self.finish] {
            context.destroy_render_pipeline(p);
        }
        for mut p in self.scenes.made() {
            context.destroy_render_pipeline(&mut p);
        }
        self.sheets.iter().flat_map(Sheets::images).chain([self.none]).for_each(|i| i.destroy(context));
    }
}
