//! The music's pictures' light on wgpu, as light.rs plans it: the half-float picture they are drawn into, the
//! bloom's levels and the rays' picture, and the passes from one to the next and onto the page.

use crate::light::{Lit, Plan, Tier};
use crate::scenes::{Maker, Scenes};
use crate::timing::Timing;

pub(crate) const HIGH: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The pictures of one plan and what each pass reads, bound.
#[derive(Debug)]
struct Sheets {
    plan: Plan,
    scene: wgpu::TextureView,
    levels: Vec<wgpu::TextureView>,
    rays: wgpu::TextureView,
    bright: wgpu::BindGroup,
    /// Each halving's, from the largest level.
    down: Vec<wgpu::BindGroup>,
    lit: wgpu::BindGroup,
    /// Each growing's, onto the level of the same place, from the largest.
    up: Vec<wgpu::BindGroup>,
    finish: wgpu::BindGroup,
}

#[derive(Debug)]
pub(crate) struct Glow {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    light: wgpu::Buffer,
    /// A texel standing in for the pictures a pass does not read.
    none: wgpu::TextureView,
    bright: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    rays: wgpu::RenderPipeline,
    finish: wgpu::RenderPipeline,
    sheets: Option<Sheets>,
    /// The pictures' own pipelines into the half-float picture.
    pub(crate) scenes: Scenes<wgpu::RenderPipeline>,
}

impl Glow {
    /// The passes for a page of `format`, or none where the GPU cannot draw into half floats, blend and filter them.
    pub(crate) fn new(adapter: &wgpu::Adapter, quad: Maker, format: wgpu::TextureFormat) -> Option<Self> {
        let f = adapter.get_texture_format_features(HIGH);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let flags = wgpu::TextureFormatFeatureFlags::FILTERABLE | wgpu::TextureFormatFeatureFlags::BLENDABLE;
        if !f.allowed_usages.contains(usage) || !f.flags.contains(flags) {
            return None;
        }
        let device = quad.device.clone();
        let picture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                picture(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                picture(2),
                picture(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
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
        let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("post.wgsl"));
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let make = |fs: &str, format, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&whole),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: quad.kept.cache(),
            })
        };
        let glow = Self {
            bright: make("fs_bright", HIGH, None),
            down: make("fs_down", HIGH, None),
            up: make("fs_up", HIGH, Some(wgpu::BlendState { color: add, alpha: add })),
            rays: make("fs_rays", HIGH, None),
            finish: make("fs_finish", format, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            light: device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: size_of::<Lit>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            none: picture_of(&device, (1, 1)),
            layout,
            sheets: None,
            scenes: Scenes::new(Maker { format: HIGH, high: true, ..quad }),
        };
        Some(glow)
    }

    fn group(&self, device: &wgpu::Device, [source, glow, rays]: [&wgpu::TextureView; 3]) -> wgpu::BindGroup {
        let view = wgpu::BindingResource::TextureView;
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: view(source) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: view(glow) },
                wgpu::BindGroupEntry { binding: 3, resource: view(rays) },
                wgpu::BindGroupEntry { binding: 4, resource: self.light.as_entire_binding() },
            ],
        })
    }

    /// Readies a frame at `tier` for a screen of `size`, the pictures `shrink` times smaller on a hot phone, lit as
    /// `lit` says: gives the picture to draw them into.
    pub(crate) fn begin(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        size: (u32, u32),
        (tier, shrink): (Tier, u32),
        lit: &Lit,
    ) -> wgpu::TextureView {
        let plan = Plan::new(size, tier, shrink);
        if self.sheets.as_ref().is_none_or(|s| s.plan != plan) {
            self.sheets = None;
            let scene = picture_of(device, plan.scene);
            let levels: Vec<_> = plan.levels.iter().map(|&l| picture_of(device, l)).collect();
            let rays = picture_of(device, plan.rays());
            let none = &self.none;
            let down = levels.windows(2).map(|w| self.group(device, [&w[0], none, none])).collect();
            let up = levels.windows(2).map(|w| self.group(device, [&w[1], none, none])).collect();
            self.sheets = Some(Sheets {
                bright: self.group(device, [&scene, none, none]),
                lit: self.group(device, [&levels[1], none, none]),
                finish: self.group(device, [&scene, &levels[0], &rays]),
                down,
                up,
                plan,
                scene,
                levels,
                rays,
            });
        }
        queue.write_buffer(&self.light, 0, bytemuck::bytes_of(lit));
        self.sheets.as_ref().map(|s| s.scene.clone()).unwrap_or_else(|| self.none.clone())
    }

    /// The passes between the pictures drawn and the page: the bright parts halved down the chain, the rays drawn
    /// from the second level, and the chain grown back up. Gives the passes run.
    pub(crate) fn spread(&self, encoder: &mut wgpu::CommandEncoder, timing: Option<&Timing>) -> u32 {
        let Some(s) = &self.sheets else { return 0 };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let run = |encoder: &mut wgpu::CommandEncoder, to, with, group, load| {
            let mut pass = crate::render::open(encoder, to, load, timing);
            pass.set_pipeline(with);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        };
        run(encoder, &s.levels[0], &self.bright, &s.bright, clear);
        for (n, group) in s.down.iter().enumerate() {
            run(encoder, &s.levels[n + 1], &self.down, group, clear);
            if n == 0 {
                run(encoder, &s.rays, &self.rays, &s.lit, clear);
            }
        }
        for (n, group) in s.up.iter().enumerate().rev() {
            run(encoder, &s.levels[n], &self.up, group, wgpu::LoadOp::Load);
        }
        (2 + s.down.len() + s.up.len()) as u32
    }

    /// Lays the lit pictures onto the page over the part `[x, y, w, h]` of a screen of `size`.
    pub(crate) fn finish(&self, pass: &mut wgpu::RenderPass<'_>, [x, y, w, h]: [u32; 4], size: (u32, u32)) {
        let Some(s) = &self.sheets else { return };
        if w == 0 || h == 0 {
            return;
        }
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(&self.finish);
        pass.set_bind_group(0, &s.finish, &[]);
        pass.draw(0..3, 0..1);
        pass.set_scissor_rect(0, 0, size.0, size.1);
    }

    /// Lets go of the pictures, when no frame draws into them.
    pub(crate) fn rest(&mut self) {
        self.sheets = None;
    }

    /// Bytes of its pictures on the GPU.
    pub(crate) fn bytes(&self) -> u64 {
        let Some(s) = &self.sheets else { return 0 };
        let px = |(w, h): (u32, u32)| u64::from(w * h);
        (px(s.plan.scene) + px(s.plan.rays()) + s.plan.levels.iter().copied().map(px).sum::<u64>()) * 8
    }
}

/// A half-float picture of `size` to draw into and read from.
fn picture_of(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HIGH,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    texture.create_view(&Default::default())
}
