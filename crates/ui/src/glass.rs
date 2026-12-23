//! Glass that shows what lies behind it. Where panes come, the scene so far is blurred by halving it three times and
//! doubling it back once, and the panes bend and tint the result; a clear pane looks at the scene as it is. A
//! screen that cannot be looked at gets the frame from a picture of its own, copied over when it is done.

use crate::Pane;
use crate::behind::{HALVES, Keeping, SEEN, copied, fit, frost, halved_size, looked_at};
use crate::timing::{Kind, Timing};

const PANE_ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Uint32, 3 => Uint32, 4 => Float32x4, 5 => Float32x4
];

/// A picture to draw into and to look at, and how much of it is in use, told to the shaders that read it.
#[derive(Debug)]
struct Sheet {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    seen: wgpu::BindGroup,
    fit: wgpu::Buffer,
    cap: (u32, u32),
}

impl Sheet {
    /// Tells the shaders that the top left `used` of the picture is the part in use: the share of the picture it is,
    /// and the last place within it to sample, so nothing beyond it bleeds in.
    fn fit(&self, queue: &wgpu::Queue, used: (u32, u32)) {
        queue.write_buffer(&self.fit, 0, bytemuck::cast_slice(&fit(self.cap, used)));
    }
}

/// The scene and its halved copies, for one size of window, in pictures that may be larger.
#[derive(Debug)]
struct Behind {
    size: (u32, u32),
    cap: (u32, u32),
    scene: Sheet,
    /// The scene as it was when a clear pane came, for that pane to look at: made with the first, as most pages
    /// have none and it is the size of the screen.
    clear: Option<Sheet>,
    halved: Vec<Sheet>,
}

#[derive(Debug)]
pub(crate) struct Glass {
    format: wgpu::TextureFormat,
    looked: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    copy: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    panes: wgpu::RenderPipeline,
    /// Lays a smaller picture over the scene, stretched to the scene's size.
    stretch: wgpu::RenderPipeline,
    /// The picture the music's pictures are drawn into when drawn smaller, and its size.
    small: Option<((u32, u32), Sheet)>,
    instances: crate::render::Instances,
    behind: Option<Behind>,
    pub(crate) keeping: Keeping,
    /// Bind groups made since the renderer last counted them.
    pub(crate) bound: u32,
}

impl Glass {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shapes: &wgpu::BindGroupLayout,
        cache: Option<&wgpu::PipelineCache>,
    ) -> Self {
        let looked = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let blur = device.create_shader_module(wgpu::include_wgsl!("blur.wgsl"));
        let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&looked)],
            immediate_size: 0,
        });
        let over = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(shapes), Some(&looked)],
            immediate_size: 0,
        });
        let make = |layout: &wgpu::PipelineLayout,
                    shader: &wgpu::ShaderModule,
                    fragment: &str,
                    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                    blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        let pane = device.create_shader_module(wgpu::include_wgsl!("glass.wgsl"));
        let per_pane = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Pane>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &PANE_ATTRIBUTES,
        })];
        Self {
            format,
            copy: make(&whole, &blur, "copy", &[], None),
            down: make(&whole, &blur, "down", &[], None),
            up: make(&whole, &blur, "up", &[], None),
            panes: make(&over, &pane, "fs", &per_pane, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            stretch: make(&whole, &blur, "copy", &[], Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            small: None,
            instances: crate::render::Instances::new(device, 16 * size_of::<Pane>()),
            looked,
            sampler,
            behind: None,
            keeping: Keeping::default(),
            bound: 0,
        }
    }

    fn sheet(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32) -> Sheet {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let fit = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.bound += 1;
        let seen = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.looked,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: fit.as_entire_binding() },
            ],
        });
        let sheet = Sheet { texture, view, seen, fit, cap: (width, height) };
        sheet.fit(queue, (width, height));
        sheet
    }

    /// Makes ready for a frame with panes: the pictures at the window's size, the panes sent to the GPU. A screen
    /// that can be copied from (`on_screen`) is drawn on as it is; otherwise returns the picture to draw the frame into.
    pub(crate) fn begin(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        (panes, clear): (&[Pane], bool),
        on_screen: bool,
    ) -> Option<wgpu::TextureView> {
        if let Some(cap) = self.keeping.remake(self.behind.as_ref().map(|b| (b.cap, b.size)), size) {
            let scene = self.sheet(device, queue, cap.0, cap.1);
            let halved = (1..=HALVES).map(|n| self.sheet(device, queue, cap.0 >> n, cap.1 >> n)).collect();
            self.behind = Some(Behind { size: cap, cap, scene, clear: None, halved });
        }
        if let Some(cap) = self.behind.as_ref().filter(|b| clear && b.clear.is_none()).map(|b| b.cap) {
            let sheet = self.sheet(device, queue, cap.0, cap.1);
            sheet.fit(queue, size);
            if let Some(b) = self.behind.as_mut() {
                b.clear = Some(sheet);
            }
        }
        if let Some(b) = self.behind.as_mut().filter(|b| b.size != size) {
            b.size = size;
            b.scene.fit(queue, size);
            b.clear.iter().for_each(|c| c.fit(queue, size));
            for (n, h) in b.halved.iter().enumerate() {
                h.fit(queue, halved_size(size, n + 1));
            }
        }
        self.instances.send(device, queue, bytemuck::cast_slice(panes));
        if on_screen {
            return None;
        }
        self.behind.as_ref().map(|b| b.scene.view.clone())
    }

    /// A picture of `size` to draw the music's pictures into, kept from frame to frame.
    pub(crate) fn small(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, size: (u32, u32)) -> wgpu::TextureView {
        match &self.small {
            Some((had, sheet)) if *had == size => sheet.view.clone(),
            _ => {
                let sheet = self.sheet(device, queue, size.0, size.1);
                let view = sheet.view.clone();
                self.small = Some((size, sheet));
                view
            }
        }
    }

    /// Lays the small picture over the part `within` of the scene, as x, y, width and height in pixels.
    pub(crate) fn stretch(&self, pass: &mut wgpu::RenderPass<'_>, [x, y, w, h]: [u32; 4], size: (u32, u32)) {
        let Some((_, small)) = &self.small else { return };
        if w == 0 || h == 0 {
            return;
        }
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(&self.stretch);
        pass.set_bind_group(0, &small.seen, &[]);
        pass.draw(0..3, 0..1);
        pass.set_scissor_rect(0, 0, size.0, size.1);
    }

    /// Keeps a pass over the scene to the part of its picture in use.
    pub(crate) fn fit_pass(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(b) = &self.behind {
            pass.set_viewport(0.0, 0.0, b.size.0.max(1) as f32, b.size.1.max(1) as f32, 0.0, 1.0);
        }
    }

    /// Lets go of the small picture, when no frame draws into it.
    pub(crate) fn unshrink(&mut self) {
        self.small = None;
    }

    /// Lets go of the pictures once frames have gone without a pane for a while.
    pub(crate) fn rest(&mut self) {
        if self.keeping.rest() {
            self.behind = None;
        }
    }

    /// Fills the part `within` of `to` (all of it when none is given) with what `of` shows there.
    fn fill(
        encoder: &mut wgpu::CommandEncoder,
        to: &wgpu::TextureView,
        with: &wgpu::RenderPipeline,
        of: &Sheet,
        (used, within): ((u32, u32), Option<[u32; 4]>),
        timed: Option<(&Timing, Kind)>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: to,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timed.and_then(|(t, kind)| t.pass(kind)),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(0.0, 0.0, used.0.max(1) as f32, used.1.max(1) as f32, 0.0, 1.0);
        if let Some([x, y, w, h]) = within {
            if w == 0 || h == 0 {
                return;
            }
            pass.set_scissor_rect(x, y, w, h);
        }
        pass.set_pipeline(with);
        pass.set_bind_group(0, &of.seen, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Blurs the scene as drawn so far, between two passes over it; for clear panes it is only copied. Only the
    /// part `panes` look at is worked on: a bar of glass at the foot of the page costs a bar's worth, not a page's.
    pub(crate) fn blur(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        panes: &[Pane],
        clear: bool,
        timing: Option<&Timing>,
        screen: Option<&wgpu::Texture>,
    ) {
        let timed = timing.map(|t| (t, Kind::Frost));
        let Some(b) = &self.behind else { return };
        let seen = looked_at(panes, b.size);
        if let Some(screen) = screen {
            Self::copy_in(encoder, screen, b, seen);
        }
        if clear {
            if let Some(c) = &b.clear {
                Self::fill(encoder, &c.view, &self.copy, &b.scene, (b.size, Some(seen)), timed);
            }
            return;
        }
        let sheet = |n: usize| if n == 0 { &b.scene } else { &b.halved[n - 1] };
        for s in frost(seen, b.size) {
            let with = if s.up { &self.up } else { &self.down };
            Self::fill(encoder, &sheet(s.to).view, with, sheet(s.from), (s.used, Some(s.within)), timed);
        }
    }

    /// Copies the part of the screen that is looked at into the scene's own picture, with the texels the first
    /// halving samples round its edge: a copy is no bind group made anew for each frame's screen, as a look at it is.
    fn copy_in(encoder: &mut wgpu::CommandEncoder, screen: &wgpu::Texture, b: &Behind, seen: [u32; 4]) {
        let Some([x0, y0, w, h]) = copied(seen, b.size) else { return };
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo { origin: wgpu::Origin3d { x: x0, y: y0, z: 0 }, ..screen.as_image_copy() },
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x: x0, y: y0, z: 0 },
                ..b.scene.texture.as_image_copy()
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }

    /// Draws `panes` of those sent, in a pass over the scene.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, panes: std::ops::Range<u32>, clear: bool) {
        let Some(b) = &self.behind else { return };
        pass.set_pipeline(&self.panes);
        let seen = if clear { b.clear.as_ref().map(|c| &c.seen) } else { None };
        pass.set_bind_group(1, seen.unwrap_or(&b.halved[SEEN].seen), &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..4, panes);
    }

    /// Bytes of its pictures on the GPU.
    pub(crate) fn bytes(&self) -> u64 {
        let behind =
            self.behind.iter().flat_map(|b| [Some(&b.scene), b.clear.as_ref()].into_iter().flatten().chain(&b.halved));
        behind.chain(self.small.iter().map(|s| &s.1)).map(|s| crate::render::bytes(&s.texture)).sum()
    }

    /// Copies the finished scene to the screen.
    pub(crate) fn show(&self, encoder: &mut wgpu::CommandEncoder, screen: &wgpu::TextureView, timing: Option<&Timing>) {
        if let Some(b) = &self.behind {
            Self::fill(encoder, screen, &self.copy, &b.scene, (b.size, None), timing.map(|t| (t, Kind::Copy)));
        }
    }
}
