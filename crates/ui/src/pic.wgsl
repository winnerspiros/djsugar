struct Pic {
    @location(0) rect: vec4<f32>,
    @location(1) uv: vec4<u32>,
    @location(2) radius: f32,
    @location(3) tint: u32,
    @location(4) vj: vec2<u32>,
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
    // Two videos laid together and the look given them (vj.wgsl's words, from Vj::pack); 0 for one alone.
    @location(9) @interpolate(flat) vj: vec2<u32>,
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
    var px = p.rect.xy + corner * p.rect.zw;
    if p.uv.x < 32768u && p.vj.x != 0u {
        let a = bitcast<f32>(p.vj.x);
        let d = px - p.rect.xy - p.rect.zw * 0.5;
        px += vec2(d.x * cos(a) - d.y * sin(a), d.x * sin(a) + d.y * cos(a)) - d;
    }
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
    o.vj = p.vj;
    return o;
}

// A picture's texel with its colour times its alpha, in linear light, so a clear one adds nothing when mixed.
fn texel(at: vec2<i32>) -> vec4<f32> {
    let c = textureLoad(pictures, at, 0);
    return vec4(c.rgb * c.a, c.a);
}

fn tap(i: Out, at: vec2<f32>) -> vec4<f32> {
    let p = clamp(at - 0.5, vec2(0.0), i.size - 1.0);
    let base = floor(p);
    let f = p - base;
    let a = vec2<i32>(i.origin + base);
    let b = vec2<i32>(i.origin + min(base + 1.0, i.size - 1.0));
    let top = mix(texel(a), texel(vec2(b.x, a.y)), f.x);
    let bottom = mix(texel(vec2(a.x, b.y)), texel(b), f.x);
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
    if i.layer >= 0 && (i.vj.x & 127u) != 0u {
        return mixed(i);
    }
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
    // Its own alpha kept: an emoji's clear ground shows what is beneath, not a dark square.
    return c * clamp(0.5 - d, 0.0, 1.0) * i.shape.y;
}

// The part of video layer `l` that fills a box of half size `half` as a cover does, inside its bars: origin, size.
fn cover(l: u32, half: vec2<f32>) -> vec4<f32> {
    let full = sizes[l].xy;
    let b = sizes[l + 2u];
    let lo = vec2(b.z, b.x) * full;
    let span = max(full - lo - vec2(b.w, b.y) * full, vec2(2.0));
    let k = max(2.0 * half.x / span.x, 2.0 * half.y / span.y);
    let cut = min(2.0 * half / k, span);
    return vec4(lo + (span - cut) * 0.5, cut);
}

fn shot(l: u32, c: vec4<f32>, uv: vec2<f32>) -> vec4<f32> {
    let at = (c.xy + clamp(uv, vec2(0.0), vec2(1.0)) * c.zw) / vec2<f32>(textureDimensions(colours));
    return textureSampleLevel(colours, linear_sampler, at, l, 0.0);
}

fn haze_at(l: u32, c: vec4<f32>, uv: vec2<f32>) -> vec3<f32> {
    let at = (c.xy + clamp(uv, vec2(0.0), vec2(1.0)) * c.zw) / vec2<f32>(textureDimensions(colours));
    return textureSampleLevel(hazes, linear_sampler, at, l, 0.0).rgb;
}

fn hash(n: f32) -> f32 {
    return fract(sin(n * 12.9898) * 43758.5453);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

// Lifts light `c` toward its square root by `k`: the mids rise, black and white stay put, so nothing clips.
fn lifted(c: vec3<f32>, k: f32) -> vec3<f32> {
    return mix(c, sqrt(max(c, vec3(0.0))), k);
}

// Two videos in one pass: the first is this picture's layer, the second rides on the mode's top bit. Each is
// cut to fill the box, moved by the look (zoom, shake, glitch), laid together by the mode, then coloured.
fn mixed(i: Out) -> vec4<f32> {
    let w0 = i.vj.x;
    let w1 = i.vj.y;
    let mode = w0 & 127u;
    let la = u32(i.layer);
    var lb = (w0 >> 7u) & 1u;
    if mode == 1u {
        lb = la;
    }
    let t = f32((w0 >> 8u) & 255u) / 255.0;
    let drain = f32((w0 >> 16u) & 255u) / 255.0;
    let ghost = f32(w0 >> 24u) / 255.0;
    let zoom = f32(w1 & 255u) / 255.0;
    let shake = f32((w1 >> 8u) & 255u) / 255.0;
    let lift = f32((w1 >> 16u) & 255u) / 255.0;
    let glitch = f32((w1 >> 24u) & 63u) / 63.0;
    let seed = f32(w1 >> 30u) + 1.0;
    var uv = i.corner;
    // Kicks push in a breath and nudge a little, along a way the seed picks.
    uv = (uv - 0.5) * (1.0 - zoom * 0.035) + 0.5;
    uv += vec2(hash(seed) - 0.5, hash(seed + 7.0) - 0.5) * shake * 0.006;
    // A crush or stutter slips a few wide bands sideways by a hair, never tearing the picture apart.
    let row = floor(i.corner.y * 12.0);
    if hash(row + seed * 31.0) < glitch * 0.35 {
        uv.x += (hash(row * 3.1 + seed) - 0.5) * 0.035 * glitch;
    }
    let ca = cover(la, i.half);
    let cb = cover(lb, i.half);
    var a = shot(la, ca, uv);
    var b = shot(lb, cb, uv);
    // An echo softens the picture toward its own haze, as a trail would: the haze is its blur, no brighter.
    if ghost > 0.0 {
        a = vec4(mix(a.rgb, haze_at(la, ca, uv), ghost * 0.35), a.a);
        b = vec4(mix(b.rgb, haze_at(lb, cb, uv), ghost * 0.35), b.a);
    }
    var k = t;
    var c = vec4(0.0);
    let soft = 0.04;
    switch mode {
        case 1u: {
            c = a;
        }
        case 3u: {
            // The second's bright parts come through first, then the rest.
            let key = smoothstep(1.0 - t * 1.3, 1.0 - t * 1.3 + 0.15, luma(b.rgb));
            k = clamp(key + smoothstep(0.8, 1.0, t), 0.0, 1.0);
            c = mix(a, b, k);
        }
        case 5u: {
            // Half a fade and half a screen at the middle: the second's light shows through the first's without
            // the two adding up to white.
            let screen = 1.0 - (1.0 - a.rgb) * (1.0 - b.rgb);
            let rgb = mix(mix(a.rgb, b.rgb, t), screen, 2.0 * t * (1.0 - t));
            c = vec4(rgb, mix(a.a, b.a, t));
        }
        case 7u: {
            k = smoothstep(i.corner.x - soft, i.corner.x + soft, t * (1.0 + 2.0 * soft) - soft);
            c = mix(a, b, k);
        }
        case 8u: {
            let d = length((i.corner - 0.5) * i.half / max(i.half.x, i.half.y)) * 1.42;
            k = smoothstep(d - soft, d + soft, t * (1.0 + 2.0 * soft) - soft);
            c = mix(a, b, k);
        }
        case 9u: {
            let d = (i.corner.x + 1.0 - i.corner.y) * 0.5;
            k = smoothstep(d - soft, d + soft, t * (1.0 + 2.0 * soft) - soft);
            c = mix(a, b, k);
        }
        case 10u: {
            // Eight bars, each turned over whole on its beat, in a shuffled order.
            let j = floor(i.corner.x * 8.0);
            let order = (floor(hash(j + 0.5) * 8.0) + 0.5) / 8.0;
            k = step(order, t);
            c = mix(a, b, k);
        }
        case 11u: {
            // Side by side, each video's middle in its half, the line moving over as the second comes in.
            let e = 1.0 - t;
            let ua = vec2(uv.x - e * 0.5 + 0.5, uv.y);
            let ub = vec2(uv.x - (1.0 + e) * 0.5 + 0.5, uv.y);
            k = step(e, i.corner.x);
            c = mix(shot(la, ca, ua), shot(lb, cb, ub), k);
            let seam = 1.0 - smoothstep(0.0, 0.004, abs(i.corner.x - e)) * 0.85;
            c = vec4(c.rgb * select(1.0, 0.15, seam > 0.9 && e > 0.02 && e < 0.98), c.a);
        }
        case 12u: {
            // The second as a small picture in the corner, then grown over the whole.
            let grow = smoothstep(0.7, 1.0, t);
            let size = mix(0.34, 1.0, grow);
            let o = mix(vec2(0.62, 0.62), vec2(0.0), grow) - vec2(0.04) * (1.0 - grow);
            let q = (i.corner - o) / size;
            let within = step(0.0, q.x) * step(q.x, 1.0) * step(0.0, q.y) * step(q.y, 1.0);
            k = within * smoothstep(0.0, 0.1, t);
            c = mix(a, shot(lb, cb, q), k);
        }
        default: {
            c = mix(a, b, t);
        }
    }
    var rgb = c.rgb;
    if drain > 0.0 {
        rgb = mix(rgb, vec3(luma(rgb)), drain * 0.6);
    }
    if lift > 0.0 {
        rgb = lifted(rgb, lift * 0.3);
    }
    let p = (i.corner - 0.5) * 2.0 * i.half;
    var edge = 1.0;
    if i.shape.x < 0.0 {
        let near = i.half - abs(p);
        edge = smoothstep(0.0, -i.shape.x, near.x) * smoothstep(0.0, -i.shape.x, near.y);
    } else {
        let q = abs(p) - i.half + i.shape.x;
        let d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - i.shape.x;
        edge = clamp(0.5 - d, 0.0, 1.0);
    }
    return vec4(rgb * i.light, 1.0) * c.a * edge * i.shape.y;
}
