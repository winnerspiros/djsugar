//! How long the GPU takes over each kind of pass, read back a few frames late so that no frame waits for it.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Passes timed in one frame; any beyond go untimed.
const PASSES: u32 = 32;
const BYTES: u64 = PASSES as u64 * 16;

/// What a pass is for.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    /// Shapes, pictures, text and the panes themselves.
    Drawing = 0,
    /// The scene blurred or set aside for glass to look at.
    Frost = 1,
    /// The finished scene copied to the screen.
    Copy = 2,
}

/// The GPU's time since last asked, in nanoseconds for drawing, frosting and copying, over so many frames.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuWork {
    pub frames: u32,
    pub ns: [u64; 3],
}

#[derive(Debug)]
struct Back {
    buffer: wgpu::Buffer,
    /// The kind of each pass timed into it; empty while it is free.
    kinds: Vec<Kind>,
    ready: Arc<AtomicBool>,
}

#[derive(Debug)]
pub(crate) struct Timing {
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    backs: Vec<Back>,
    /// Which of `backs` this frame's times go to.
    going: Option<usize>,
    period: f64,
    used: Cell<u32>,
    kinds: std::cell::RefCell<Vec<Kind>>,
    work: GpuWork,
}

impl Timing {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor { label: None, size: BYTES, usage, mapped_at_creation: false })
        };
        let back = || Back {
            buffer: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            kinds: Vec::new(),
            ready: Arc::default(),
        };
        Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: None,
                ty: wgpu::QueryType::Timestamp,
                count: PASSES * 2,
            }),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            backs: (0..4).map(|_| back()).collect(),
            going: None,
            period: f64::from(queue.get_timestamp_period()),
            used: Cell::new(0),
            kinds: Default::default(),
            work: GpuWork::default(),
        }
    }

    /// Takes in the times that have come back, and makes ready to time a frame. It never polls the device: a poll
    /// waits for the device's lock, held for hundreds of ms by a pipeline being made or memory being freed, and
    /// each submit already hands back what is ready.
    pub(crate) fn begin(&mut self) {
        for b in &mut self.backs {
            if !b.ready.swap(false, Ordering::AcqRel) {
                continue;
            }
            if let Ok(bytes) = b.buffer.slice(..).get_mapped_range() {
                for (pass, kind) in bytes.as_chunks::<16>().0.iter().zip(&b.kinds) {
                    let (from, to) = pass.split_at(8);
                    let tick = |t: &[u8]| u64::from_le_bytes(t.try_into().unwrap_or_default());
                    self.work.ns[*kind as usize] += (tick(to).saturating_sub(tick(from)) as f64 * self.period) as u64;
                }
                self.work.frames += 1;
            }
            b.buffer.unmap();
            b.kinds.clear();
        }
        self.used.set(0);
        self.kinds.borrow_mut().clear();
    }

    /// Where a pass of this kind writes when it began and ended.
    pub(crate) fn pass(&self, kind: Kind) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let n = self.used.get();
        if n >= PASSES {
            return None;
        }
        self.used.set(n + 1);
        self.kinds.borrow_mut().push(kind);
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(n * 2),
            end_of_pass_write_index: Some(n * 2 + 1),
        })
    }

    /// Has the frame's times copied to where they can be read, if a place is free.
    pub(crate) fn end(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let used = self.used.get();
        self.going = self.backs.iter().position(|b| b.kinds.is_empty()).filter(|_| used > 0);
        let Some(to) = self.going else { return };
        encoder.resolve_query_set(&self.set, 0..used * 2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.backs[to].buffer, 0, u64::from(used) * 16);
        // Swapped, not taken: the empty list comes back with its room, so timing a frame asks for no memory.
        std::mem::swap(&mut self.backs[to].kinds, &mut *self.kinds.borrow_mut());
    }

    /// Asks for the times, once the frame is with the GPU.
    pub(crate) fn sent(&mut self) {
        let Some(b) = self.going.take().map(|n| &self.backs[n]) else { return };
        let ready = b.ready.clone();
        b.buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| ready.store(r.is_ok(), Ordering::Release));
    }

    pub(crate) fn work(&mut self) -> GpuWork {
        std::mem::take(&mut self.work)
    }
}
