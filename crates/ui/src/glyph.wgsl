struct Glyph {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec4<u32>,
    @location(2) colour: u32,
    @location(3) turn: vec2<f32>,
}

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) origin: vec2<i32>,
    @location(1) @interpolate(flat) colour: vec4<f32>,
    @location(2) local: vec2<f32>,
    @location(3) @interpolate(flat) size: vec2<f32>,
}

@group(0) @binding(0) var<uniform> viewport: vec2<f32>;
@group(0) @binding(1) var atlas: texture_2d<f32>;

fn linear(c: u32) -> vec4<f32> {
    let s = unpack4x8unorm(c);
    let rgb = select(pow((s.rgb + 0.055) / 1.055, vec3(2.4)), s.rgb / 12.92, s.rgb <= vec3(0.04045));
    return vec4(rgb * s.a, s.a);
}

@vertex
fn vs(@builtin(vertex_index) v: u32, g: Glyph) -> Out {
    let size = vec2<f32>(g.uv.zw);
    let local = vec2(f32(v & 1u), f32(v >> 1u)) * size;
    // Turned about its corner; upright, this is the corner plus the local place.
    let px = g.pos + vec2(local.x * g.turn.x - local.y * g.turn.y, local.x * g.turn.y + local.y * g.turn.x);
    var o: Out;
    o.pos = vec4(px / viewport * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    o.origin = vec2<i32>(g.uv.xy);
    o.local = local;
    o.size = size;
    o.colour = linear(g.colour);
    return o;
}

fn texel(i: Out, at: vec2<f32>) -> f32 {
    let c = clamp(at, vec2(0.0), i.size - vec2(1.0));
    let inside = all(at >= vec2(-0.5)) && all(at <= i.size - vec2(0.5));
    return select(0.0, textureLoad(atlas, i.origin + vec2<i32>(c), 0).r, inside);
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    // Read between the atlas's pixels, so a turned glyph is smooth; upright, this falls on one pixel exactly.
    let p = i.local - vec2(0.5);
    let f = fract(p);
    let o = floor(p);
    let top = mix(texel(i, o), texel(i, o + vec2(1.0, 0.0)), f.x);
    let foot = mix(texel(i, o + vec2(0.0, 1.0)), texel(i, o + vec2(1.0, 1.0)), f.x);
    return i.colour * mix(top, foot, f.y);
}
