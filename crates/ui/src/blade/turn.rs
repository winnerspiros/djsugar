//! The screen's turn, drawn by the app so the compositor need not turn every frame (Vulkan's pre-rotation): the
//! shaders turn shapes in clip space, and every rectangle given to the GPU is turned here alike.

use blade_graphics as gpu;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Turn(pub(super) gpu::SurfaceTransform);

impl Turn {
    /// The turn's cosine and sine in clip space with y up, as the shaders write it (Blade flips y in the
    /// viewport): Vulkan's `ROTATE_90` asks for content turned a quarter clockwise, so a negative sine.
    fn cos_sin(self) -> (f32, f32) {
        match self.0 {
            gpu::SurfaceTransform::Identity => (1.0, 0.0),
            gpu::SurfaceTransform::Rotate90 => (0.0, -1.0),
            gpu::SurfaceTransform::Rotate180 => (-1.0, 0.0),
            gpu::SurfaceTransform::Rotate270 => (0.0, 1.0),
        }
    }

    /// What the shaders read as `viewport`: the window's size, then 1 - cos and sin, so zeros mean no turn.
    pub(super) fn uniform(self, (w, h): (u32, u32)) -> [f32; 4] {
        let (c, s) = self.cos_sin();
        [w as f32, h as f32, 1.0 - c, s]
    }

    /// The size of the screen's pictures for a window of `size`.
    pub(super) fn size(self, (w, h): (u32, u32)) -> (u32, u32) {
        if self.0.swaps_axes() { (h, w) } else { (w, h) }
    }

    /// Where the window's rectangle `[x, y, w, h]` lies on the screen's picture, for a window of `size`.
    pub(super) fn rect(self, [x, y, w, h]: [u32; 4], (sw, sh): (u32, u32)) -> [u32; 4] {
        let right = sw.saturating_sub(x.saturating_add(w));
        let bottom = sh.saturating_sub(y.saturating_add(h));
        match self.0 {
            gpu::SurfaceTransform::Identity => [x, y, w, h],
            gpu::SurfaceTransform::Rotate90 => [bottom, x, h, w],
            gpu::SurfaceTransform::Rotate180 => [right, bottom, w, h],
            gpu::SurfaceTransform::Rotate270 => [y, right, h, w],
        }
    }

    /// Where the window's point `(x, y)` lies on the screen's picture, for a window of `size`; it may lie beyond.
    pub(super) fn point(self, (x, y): (f32, f32), (w, h): (u32, u32)) -> (f32, f32) {
        let (w, h) = (w as f32, h as f32);
        match self.0 {
            gpu::SurfaceTransform::Identity => (x, y),
            gpu::SurfaceTransform::Rotate90 => (h - y, x),
            gpu::SurfaceTransform::Rotate180 => (w - x, h - y),
            gpu::SurfaceTransform::Rotate270 => (y, w - x),
        }
    }

    /// The scissor for the window's rectangle.
    pub(super) fn scissor(self, rect: [u32; 4], size: (u32, u32)) -> gpu::ScissorRect {
        let [x, y, w, h] = self.rect(rect, size);
        gpu::ScissorRect { x: x as i32, y: y as i32, w, h }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where clip-space turning as the shaders do it takes a window pixel, in the screen's picture.
    fn shader(turn: Turn, (px, py): (f32, f32), size: (u32, u32)) -> (f32, f32) {
        let [w, h, z, s] = turn.uniform(size);
        let (x, y) = (px / w * 2.0 - 1.0, 1.0 - py / h * 2.0);
        let c = 1.0 - z;
        let (tx, ty) = (c * x - s * y, s * x + c * y);
        let (sw, sh) = turn.size(size);
        (((tx + 1.0) * 0.5 * sw as f32).round(), ((1.0 - ty) * 0.5 * sh as f32).round())
    }

    #[test]
    fn rectangles_land_where_the_shaders_draw() {
        let size = (2316, 1080);
        let rect = [100, 40, 300, 200];
        for t in [
            gpu::SurfaceTransform::Identity,
            gpu::SurfaceTransform::Rotate90,
            gpu::SurfaceTransform::Rotate180,
            gpu::SurfaceTransform::Rotate270,
        ] {
            let turn = Turn(t);
            let [x, y, w, h] = turn.rect(rect, size);
            let corners = [(100.0, 40.0), (400.0, 240.0)].map(|p| shader(turn, p, size));
            let xs = (corners[0].0.min(corners[1].0), corners[0].0.max(corners[1].0));
            let ys = (corners[0].1.min(corners[1].1), corners[0].1.max(corners[1].1));
            assert_eq!((x as f32, (x + w) as f32), xs, "{t:?}");
            assert_eq!((y as f32, (y + h) as f32), ys, "{t:?}");
            for p in [(100.0, 40.0), (300.0, -500.0)] {
                assert_eq!(turn.point(p, size), shader(turn, p, size), "{t:?}: points too, even off the window");
            }
        }
    }

    #[test]
    fn a_quarter_turn_is_clockwise() {
        // The window's top left goes to the top right of a picture turned a quarter clockwise.
        let size = (2316, 1080);
        assert_eq!(shader(Turn(gpu::SurfaceTransform::Rotate90), (0.0, 0.0), size), (1080.0, 0.0));
    }
}
