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
    @location(4) @interpolate(flat) soft: f32,
}

// The window's size, then the screen's turn as 1 - cos and sin: all zeros draw it as it is.
@group(0) @binding(0) var<uniform> viewport: vec4<f32>;

// A pixel of the window, in clip space turned as the screen is.
fn to_clip(px: vec2<f32>) -> vec4<f32> {
    let p = px / viewport.xy * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let c = 1.0 - viewport.z;
    return vec4(c * p.x - viewport.w * p.y, viewport.w * p.x + c * p.y, 0.0, 1.0);
}
@group(0) @binding(1) var atlas: texture_2d<f32>;

fn linear(c: u32) -> vec4<f32> {
    let s = unpack4x8unorm(c);
    let rgb = select(pow((s.rgb + 0.055) / 1.055, vec3(2.4)), s.rgb / 12.92, s.rgb <= vec3(0.04045));
    return vec4(rgb * s.a, s.a);
}

@vertex
fn vs(@builtin(vertex_index) v: u32, g: Glyph) -> Out {
    let size = vec2<f32>(g.uv.zw);
    // The turn is a cosine and sine; shorter than one, it says by its length how far the glyph is blurred.
    let len = max(length(g.turn), 0.001);
    let turn = g.turn / len;
    let far = (1.0 / len - 1.0) * 16.0;
    let soft = select(0.0, far, far > 0.05);
    // Upright on whole pixels, a glyph is read one texel a pixel: told to the fragment as less than no blur.
    let whole = soft == 0.0 && turn.y == 0.0 && turn.x > 0.0 && all(fract(g.pos) == vec2(0.0));
    let local = vec2(f32(v & 1u), f32(v >> 1u)) * (size + vec2(2.0 * soft)) - vec2(soft);
    // Turned about its corner; upright, this is the corner plus the local place.
    let px = g.pos + vec2(local.x * turn.x - local.y * turn.y, local.x * turn.y + local.y * turn.x);
    var o: Out;
    o.pos = to_clip(px);
    o.origin = vec2<i32>(g.uv.xy);
    o.local = local;
    o.size = size;
    o.soft = select(soft, -1.0, whole);
    o.colour = linear(g.colour);
    return o;
}

fn texel(i: Out, at: vec2<f32>) -> f32 {
    let c = clamp(at, vec2(0.0), i.size - vec2(1.0));
    let inside = all(at >= vec2(-0.5)) && all(at <= i.size - vec2(0.5));
    return select(0.0, textureLoad(atlas, i.origin + vec2<i32>(c), 0).r, inside);
}

// A glyph out of focus: thirteen readings about the place, nearer ones counting for more, the ring of them turned
// from pixel to pixel so that what would show as steps shows as grain too fine to see.
fn blurred(i: Out) -> f32 {
    let p = i.local - vec2(0.5);
    let a = 6.2831853 * fract(52.9829189 * fract(dot(i.pos.xy, vec2(0.06711056, 0.00583715))));
    let turn = vec2(cos(a), sin(a));
    var sum = texel(i, p);
    for (var n = 0; n < 12; n++) {
        let ring = select(0.9, 0.45, n < 4);
        let weight = select(0.2, 0.67, n < 4);
        let b = f32(n) * select(0.7853982, 1.5707963, n < 4);
        let d = vec2(cos(b), sin(b)) * ring * i.soft;
        sum += weight * texel(i, p + vec2(d.x * turn.x - d.y * turn.y, d.x * turn.y + d.y * turn.x));
    }
    return sum / (1.0 + 4.0 * 0.67 + 8.0 * 0.2);
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    if i.soft > 0.0 {
        return i.colour * blurred(i);
    }
    let p = i.local - vec2(0.5);
    if i.soft < 0.0 {
        return i.colour * texel(i, round(p));
    }
    // Read between the atlas's pixels, so a turned glyph is smooth.
    let f = fract(p);
    let o = floor(p);
    let top = mix(texel(i, o), texel(i, o + vec2(1.0, 0.0)), f.x);
    let foot = mix(texel(i, o + vec2(0.0, 1.0)), texel(i, o + vec2(1.0, 1.0)), f.x);
    return i.colour * mix(top, foot, f.y);
}
