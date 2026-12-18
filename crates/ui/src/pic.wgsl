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
    // How bright a video is drawn, from its tint's grey: lowered so words read over it.
    @location(6) @interpolate(flat) light: f32,
    // 1 for a video blown up as the soft ground under its own sharp picture.
    @location(7) @interpolate(flat) soft: f32,
}

@group(0) @binding(0) var<uniform> viewport: vec2<f32>;
@group(0) @binding(2) var pictures: texture_2d<f32>;
@group(0) @binding(3) var luma: texture_2d_array<f32>;
@group(0) @binding(4) var chroma: texture_2d_array<f32>;

@vertex
fn vs(@builtin(vertex_index) v: u32, p: Pic) -> Out {
    let corner = vec2(f32(v & 1u), f32(v >> 1u));
    let px = p.rect.xy + corner * p.rect.zw;
    var o: Out;
    o.pos = vec4(px / viewport * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    o.corner = corner;
    o.origin = vec2<f32>(p.uv.xy);
    o.layer = -1;
    if p.uv.x >= 32768u {
        o.origin = vec2(f32(p.uv.x - 32768u), f32(p.uv.y & 16383u));
        o.layer = i32((p.uv.y >> 14u) & 1u);
        o.soft = f32(p.uv.y >> 15u);
    }
    o.size = vec2<f32>(p.uv.zw);
    o.half = p.rect.zw * 0.5;
    o.shape = vec2(min(p.radius, min(o.half.x, o.half.y)), unpack4x8unorm(p.tint).a);
    o.light = unpack4x8unorm(p.tint).g;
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

// One pixel of video, read between its texels, brightness and colour as phones' video holds them (BT.709, the
// studio range).
fn frame(i: Out, at: vec2<f32>) -> vec3<f32> {
    let lim = vec2<f32>(textureDimensions(luma)) - 1.0;
    let p = clamp(i.origin + at - 0.5, vec2(0.0), lim);
    let b = floor(p);
    let f = p - b;
    let a = vec2<i32>(b);
    let c = vec2<i32>(min(b + 1.0, lim));
    let y0 = mix(textureLoad(luma, a, i.layer, 0).r, textureLoad(luma, vec2(c.x, a.y), i.layer, 0).r, f.x);
    let y1 = mix(textureLoad(luma, vec2(a.x, c.y), i.layer, 0).r, textureLoad(luma, c, i.layer, 0).r, f.x);
    let q = clamp((i.origin + at) * 0.5 - 0.5, vec2(0.0), vec2<f32>(textureDimensions(chroma)) - 1.0);
    let uv = textureLoad(chroma, vec2<i32>(q), i.layer, 0).rg - 0.5;
    let y = (mix(y0, y1, f.y) - 0.0627) * 1.164;
    let rgb = vec3(y + 1.793 * uv.y, y - 0.213 * uv.x - 0.533 * uv.y, y + 2.112 * uv.x);
    let s = clamp(rgb, vec3(0.0), vec3(1.0));
    // To linear light, as the pictures' sRGB texture is read.
    return select(pow((s + 0.055) / 1.055, vec3(2.4)), s / 12.92, s <= vec3(0.04045));
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    if i.layer >= 0 {
        let at = i.corner * i.size;
        let p = (i.corner - 0.5) * 2.0 * i.half;
        if i.soft > 0.5 {
            // Eight taps on two rings a thirtieth and a seventieth of the frame out smear it to a haze in one
            // pass, without the four ghosts a single ring leaves of a sharp edge; it darkens toward the edges.
            let r = vec2(max(i.size.x, i.size.y) * 0.03);
            let q = r * 0.45;
            let c = (frame(i, at + r * vec2(-1.0, -0.6)) + frame(i, at + r * vec2(1.0, -0.6))
                + frame(i, at + r * vec2(-0.6, 1.0)) + frame(i, at + r * vec2(0.6, 1.0))
                + frame(i, at + q * vec2(0.0, -1.0)) + frame(i, at + q * vec2(1.0, 0.2))
                + frame(i, at + q * vec2(-1.0, 0.2)) + frame(i, at + q * vec2(0.0, 1.0))) * 0.125;
            let e = p / i.half;
            let edge = 1.0 - 0.55 * smoothstep(0.35, 1.4, length(e));
            // Feathered as a sharp picture is, so a softened pane under words has no line where it ends.
            var k = 1.0;
            if i.shape.x < 0.0 {
                let near = i.half - abs(p);
                k = smoothstep(0.0, -i.shape.x, near.x) * smoothstep(0.0, -i.shape.x, near.y);
            }
            return vec4(c * i.light * edge, 1.0) * k * i.shape.y;
        }
        let step = i.size / (i.half * 2.0) * 0.25;
        let c = (frame(i, at - step) + frame(i, at + step)) * 0.5;
        if i.shape.x < 0.0 {
            // Feathered: it fades out over its last pixels into the ground beneath, with no line between.
            let near = i.half - abs(p);
            let k = smoothstep(0.0, -i.shape.x, near.x) * smoothstep(0.0, -i.shape.x, near.y);
            return vec4(c * i.light, 1.0) * k * i.shape.y;
        }
        let q = abs(p) - i.half + i.shape.x;
        let d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - i.shape.x;
        return vec4(c * i.light, 1.0) * clamp(0.5 - d, 0.0, 1.0) * i.shape.y;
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
