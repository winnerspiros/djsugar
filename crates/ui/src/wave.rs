//! The decks' moving waveforms: each track's columns go to the GPU once, and a frame moves them by a few numbers
//! (where the view starts and how far a column steps), so a scrolling wave sends bytes, not a shape per column.

/// Waveforms drawn at once, a layer of the texture each.
pub(crate) const SLOTS: usize = 4;
/// Entries a row of the texture holds; more than the smallest GPU takes is not asked for.
pub(crate) const ROW: u32 = 2048;

/// A deck's waveform as painted: `detail` holds a level and three bands per entry. `area` is its box, its middle
/// the wave's middle line; `start` is the entry its first column shows, `step` how many entries a column moves,
/// `inks` the four layers' colours; `bands` false draws the whole level in the first ink alone.
#[derive(Clone, Copy, Debug)]
pub struct Wave<'a> {
    pub detail: &'a [[u8; 4]],
    pub area: [f32; 4],
    pub start: f64,
    pub step: f32,
    pub inks: [u32; 4],
    pub bands: bool,
}

/// A slot's view this frame, as quad.wgsl reads it: the width of a column in pixels, the step, and the start's
/// whole part and fraction; then its entries and whether bands show, and room the uniform's layout asks for.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Place {
    width: f32,
    step: f32,
    whole: f32,
    fraction: f32,
    entries: f32,
    bands: f32,
    pad: [f32; 2],
}

impl Place {
    pub(crate) fn new(width: f32, w: &Wave<'_>) -> Self {
        let whole = w.start.floor();
        Self {
            width,
            step: w.step,
            whole: whole as f32,
            fraction: (w.start - whole) as f32,
            entries: w.detail.len() as f32,
            bands: f32::from(u8::from(w.bands)),
            pad: [0.0; 2],
        }
    }
}

/// The tracks painted into each slot, kept until another comes so the GPU is sent each only once.
#[derive(Debug, Default)]
pub(crate) struct Tracks {
    /// Each slot's track, known by where its entries lie and how many there are.
    held: [(usize, usize); SLOTS],
    data: [Vec<[u8; 4]>; SLOTS],
    pub(crate) places: [Place; SLOTS],
}

impl Tracks {
    pub(crate) fn hold(&mut self, slot: usize, detail: &[[u8; 4]]) {
        let id = (detail.as_ptr() as usize, detail.len());
        if self.held[slot] != id {
            self.held[slot] = id;
            self.data[slot] = detail.to_vec();
        }
    }

    /// The texture's rows the longest track needs, within the `most` a GPU takes.
    pub(crate) fn rows(&self, most: u32) -> u32 {
        self.data.iter().map(|d| (d.len() as u32).div_ceil(ROW)).max().unwrap_or(1).clamp(1, most)
    }

    /// Hands `write` each track not yet in its layer as `has` tells: the slot, the row it starts at and the
    /// entries, the whole rows and then the rest.
    pub(crate) fn unsent<'a>(
        &'a self,
        has: &mut [Option<(usize, usize)>; SLOTS],
        rows: u32,
        mut write: impl FnMut(u32, u32, &'a [[u8; 4]]),
    ) {
        for (slot, data) in self.data.iter().enumerate() {
            if has[slot] == Some(self.held[slot]) {
                continue;
            }
            has[slot] = Some(self.held[slot]);
            let data = &data[..data.len().min((ROW * rows) as usize)];
            let whole = data.len() / ROW as usize * ROW as usize;
            let (full, rest) = data.split_at(whole);
            for (y, part) in [(0, full), (whole as u32 / ROW, rest)] {
                if !part.is_empty() {
                    write(slot as u32, y, part);
                }
            }
        }
    }

    /// What tells this frame's waveforms apart from the last's, for the painter's fingerprint.
    pub(crate) fn print(&self) -> [u64; SLOTS * 2] {
        let mut out = [0; SLOTS * 2];
        for (n, (ptr, len)) in self.held.iter().enumerate() {
            out[n * 2] = *ptr as u64;
            out[n * 2 + 1] = *len as u64;
        }
        out
    }
}

/// The width and height in the texture of a part of a track as [`Tracks::unsent`] gives it.
pub(crate) fn extent(part: &[[u8; 4]]) -> (u32, u32) {
    ((part.len() as u32).min(ROW), (part.len() as u32).div_ceil(ROW))
}

/// The waveforms on the GPU: a layer of entries per slot, and the slots' places.
#[cfg(not(feature = "blade"))]
#[derive(Debug)]
pub(crate) struct Gpu {
    texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    pub(crate) places: wgpu::Buffer,
    sent: [Place; SLOTS],
    /// The track each layer holds, as [`Tracks`] knows it.
    has: [Option<(usize, usize)>; SLOTS],
}

#[cfg(not(feature = "blade"))]
impl Gpu {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let texture = texture(device, 1);
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let places = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size_of::<[Place; SLOTS]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { texture, view, places, sent: [Place::default(); SLOTS], has: [None; SLOTS] }
    }

    pub(crate) fn bytes(&self) -> u64 {
        crate::render::bytes(&self.texture)
    }

    /// Sends new tracks and moved places; true when the texture grew, so what binds it must be made again.
    /// Gives the bytes sent.
    pub(crate) fn send(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, tracks: &Tracks) -> (bool, u64) {
        let rows = tracks.rows(device.limits().max_texture_dimension_2d);
        let grown = rows > self.texture.height();
        if grown {
            self.texture = texture(device, rows);
            self.view = self.texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
            self.has = [None; SLOTS];
        }
        let mut sent = 0;
        tracks.unsent(&mut self.has, rows, |slot, y, part| {
            let (width, height) = extent(part);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y, z: slot },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(part),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ROW * 4), rows_per_image: None },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
            sent += part.len() as u64 * 4;
        });
        if tracks.places != self.sent {
            self.sent = tracks.places;
            queue.write_buffer(&self.places, 0, bytemuck::cast_slice(&self.sent));
            sent += size_of::<[Place; SLOTS]>() as u64;
        }
        (grown, sent)
    }
}

#[cfg(not(feature = "blade"))]
fn texture(device: &wgpu::Device, rows: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: ROW, height: rows, depth_or_array_layers: SLOTS as u32 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}
