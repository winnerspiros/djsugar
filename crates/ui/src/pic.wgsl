struct Pic {
    @location(0) rect: vec4<f32>,
    @location(1) uv: vec4<u32>,
    @location(2) radius: f32,
    @location(3) tint: u32,
}

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) corner: vec2<f32>,
    @location(1) @interpolate(flat) origin: vec2<f32>,
    @location(2) @interpolate(flat) size: vec2<f32>,
    @location(3) @interpolate(flat) half: vec2<f32>,
    @location(4) @interpolate(flat) shape: vec2<f32>,
    // The video's layer, or -1 for a picture.
    @location(5) @interpolate(flat) layer: i32,
    // How bright a video is drawn and in what cast, from its tint: lowered so words read over it.
    @location(6) @interpolate(flat) light: vec3<f32>,
    // 1 for a video blown up as the soft ground under its own sharp picture.
    @location(7) @interpolate(flat) soft: f32,
    // 1 for a video softened under words: its bright parts are held down more than its dark ones.
    @location(8) @interpolate(flat) words: f32,
}

// How much harder the softened video under words is held down where it is bright, and harder still where it
// is near white, so white words keep their edge on snow.
const HOLD: f32 = 2.0;
const HOLD_WHITE: f32 = 2.5;

// The window's size, then the screen's turn as 1 - cos and sin: all zeros draw it as it is.
@group(0) @binding(0) var<uniform> viewport: vec4<f32>;

// A pixel of the window, in clip space turned as the screen is.
fn to_clip(px: vec2<f32>) -> vec4<f32> {
    let p = px / viewport.xy * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let c = 1.0 - viewport.z;
    return vec4(c * p.x - viewport.w * p.y, viewport.w * p.x + c * p.y, 0.0, 1.0);
}
@group(0) @binding(2) var pictures: texture_2d<f32>;
// The videos' colours, and their hazes an eighth of the size, made once for each new picture (film.wgsl).
@group(0) @binding(3) var colours: texture_2d_array<f32>;
@group(0) @binding(4) var hazes: texture_2d_array<f32>;
@group(0) @binding(5) var linear_sampler: sampler;
// Each video layer's size, then its black bars (top, foot, left, right as fractions), as film.wgsl reads them.
@group(0) @binding(6) var<uniform> sizes: array<vec4<f32>, 4>;

// The part of a video's frame inside its black bars, in the frame's pixels about its middle: centre, then half size.
fn inside(i: Out) -> vec4<f32> {
    let b = sizes[u32(i.layer) + 2u];
    let full = sizes[u32(i.layer)].xy;
    let lo = (vec2(b.z, b.x) * full - i.origin) / i.size;
    let hi = (full - vec2(b.w, b.y) * full - i.origin) / i.size;
    let a = (clamp(lo, vec2(0.0), vec2(1.0)) - 0.5) * 2.0 * i.half;
    let z = (clamp(hi, vec2(0.0), vec2(1.0)) - 0.5) * 2.0 * i.half;
    return vec4((a + z) * 0.5, max(z - a, vec2(0.0)) * 0.5);
}

@vertex
fn vs(@builtin(vertex_index) v: u32, p: Pic) -> Out {
    let corner = vec2(f32(v & 1u), f32(v >> 1u));
    let px = p.rect.xy + corner * p.rect.zw;
    var o: Out;
    o.pos = to_clip(px);
    o.corner = corner;
    o.origin = vec2<f32>(p.uv.xy);
    o.layer = -1;
    if p.uv.x >= 32768u {
        o.origin = vec2(f32(p.uv.x - 32768u), f32(p.uv.y & 16383u));
        o.layer = i32((p.uv.y >> 14u) & 1u);
        o.soft = f32(p.uv.y >> 15u);
        o.words = f32(p.uv.z >> 15u);
    }
    o.size = vec2<f32>(p.uv.zw & vec2(32767u));
    o.half = p.rect.zw * 0.5;
    o.shape = vec2(min(p.radius, min(o.half.x, o.half.y)), unpack4x8unorm(p.tint).a);
    o.light = unpack4x8unorm(p.tint).rgb;
    return o;
}

fn tap(i: Out, at: vec2<f32>) -> vec4<f32> {
    let p = clamp(at - 0.5, vec2(0.0), i.size - 1.0);
    let base = floor(p);
    let f = p - base;
    let a = vec2<i32>(i.origin + base);
    let b = vec2<i32>(i.origin + min(base + 1.0, i.size - 1.0));
    let top = mix(textureLoad(pictures, a, 0), textureLoad(pictures, vec2(b.x, a.y), 0), f.x);
    let bottom = mix(textureLoad(pictures, vec2(a.x, b.y), 0), textureLoad(pictures, b, 0), f.x);
    return mix(top, bottom, f.y);
}

// One pixel of video's colours or haze, read between its texels: the two are laid over the same picture.
fn frame(i: Out, t: texture_2d_array<f32>, at: vec2<f32>) -> vec3<f32> {
    let uv = (i.origin + at) / vec2<f32>(textureDimensions(colours));
    return textureSampleLevel(t, linear_sampler, uv, i.layer, 0.0).rgb;
}

// The colours with their alpha, which film.wgsl makes 0 in a video's black bars.
fn seen_at(i: Out, at: vec2<f32>) -> vec4<f32> {
    let uv = (i.origin + at) / vec2<f32>(textureDimensions(colours));
    return textureSampleLevel(colours, linear_sampler, uv, i.layer, 0.0);
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    if i.layer >= 0 {
        let at = i.corner * i.size;
        let p = (i.corner - 0.5) * 2.0 * i.half;
        if i.soft > 0.5 {
            // Its haze, stretched: one read where the picture was smeared once for all frames of the screen.
            let c = frame(i, hazes, at);
            if i.words > 0.5 {
                // Under words: bright ground is pressed down harder than dark, so snow keeps a fifth of its light
                // and a dark room over half, and the cut fades out on an eased curve with no crease.
                var k = 1.0;
                if i.shape.x < 0.0 {
                    let near = clamp((i.half - abs(p)) / -i.shape.x, vec2(0.0), vec2(1.0));
                    let n = near * near * near * (near * (near * 6.0 - 15.0) + 10.0);
                    k = n.x * n.y;
                }
                let lit = c * i.light;
                let l = dot(lit, vec3(0.2126, 0.7152, 0.0722));
                let held = lit / (1.0 + HOLD * l + HOLD_WHITE * l * l);
                // About a level of noise as the screen stores it, so the long, slow fades show no bands.
                let grain = (fract(52.9829189 * fract(dot(i.pos.xy, vec2(0.06711056, 0.00583715)))) - 0.5) / 255.0;
                let step = 2.2 * pow(max(held, vec3(0.0005)), vec3(0.55));
                let a = clamp(k + grain, 0.0, 1.0);
                return vec4(max(held + grain * step, vec3(0.0)), 1.0) * a * i.shape.y;
            }
            let edge = 1.0 - 0.55 * smoothstep(0.35, 1.4, length(p / i.half));
            // Feathered as a sharp picture is, so a softened pane has no line where it ends.
            var k = 1.0;
            if i.shape.x < 0.0 {
                let near = i.half - abs(p);
                k = smoothstep(0.0, -i.shape.x, near.x) * smoothstep(0.0, -i.shape.x, near.y);
            } else if i.shape.x > 0.0 {
                // Rounded as the box it fills, so a ground in a small picture keeps its corners.
                let q = abs(p) - i.half + i.shape.x;
                let d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - i.shape.x;
                k = clamp(0.5 - d, 0.0, 1.0);
            }
            return vec4(c * i.light * edge, 1.0) * k * i.shape.y;
        }
        let step = i.size / (i.half * 2.0) * 0.25;
        // Alpha is 0 in the video's black bars, so what lies behind shows there.
        let s = (seen_at(i, at - step) + seen_at(i, at + step)) * 0.5;
        let c = s.rgb;
        // The picture inside the bars is what is rounded or feathered, as the bars ease in and out.
        let r = inside(i);
        let m = p - r.xy;
        if i.shape.x < 0.0 {
            // Feathered: it fades out over its last pixels into the ground beneath, with no line between.
            let near = r.zw - abs(m);
            let k = smoothstep(0.0, -i.shape.x, near.x) * smoothstep(0.0, -i.shape.x, near.y);
            return vec4(c * i.light, 1.0) * s.a * k * i.shape.y;
        }
        let round = min(i.shape.x, min(r.z, r.w));
        let q = abs(m) - r.zw + round;
        let d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - round;
        return vec4(c * i.light, 1.0) * s.a * clamp(0.5 - d, 0.0, 1.0) * i.shape.y;
    }
    let at = i.corner * i.size;
    let texels = i.size / (i.half * 2.0);
    var c: vec4<f32>;
    if all(texels <= vec2(1.0)) {
        // Drawn at its own size or larger, a pixel covers no more than a texel: one tap is the picture.
        c = tap(i, at);
    } else {
        // Four taps a pixel, spread over the texels it covers, so a picture drawn small does not shimmer.
        let step = texels * 0.25;
        c = (tap(i, at + step * vec2(-1.0, -1.0)) + tap(i, at + step * vec2(1.0, -1.0))
            + tap(i, at + step * vec2(-1.0, 1.0)) + tap(i, at + step)) * 0.25;
    }
    let p = (i.corner - 0.5) * 2.0 * i.half;
    let q = abs(p) - i.half + i.shape.x;
    let d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - i.shape.x;
    return vec4(c.rgb, 1.0) * clamp(0.5 - d, 0.0, 1.0) * i.shape.y;
}
