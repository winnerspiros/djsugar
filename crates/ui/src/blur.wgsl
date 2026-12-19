struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
// The share of the source in use, and the farthest place in it to sample: it may be a larger picture used in part.
@group(0) @binding(2) var<uniform> fit: vec4<f32>;

@vertex
fn vs(@builtin(vertex_index) v: u32) -> Out {
    // One triangle that covers the target.
    let uv = vec2(f32((v << 1u) & 2u), f32(v & 2u));
    var o: Out;
    o.pos = vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}

fn at(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(source, samp, min(uv, fit.zw), 0.0);
}

@fragment
fn copy(i: Out) -> @location(0) vec4<f32> {
    return at(i.uv * fit.xy);
}

// To half the size: the middle counts for as much as the four corners together.
@fragment
fn down(i: Out) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(source));
    let u = i.uv * fit.xy;
    let c = at(u) * 4.0 + at(u + vec2(-t.x, -t.y)) + at(u + vec2(t.x, -t.y)) + at(u + vec2(-t.x, t.y)) + at(u + t);
    return c / 8.0;
}

// To twice the size: a tent over the eight texels round the middle.
@fragment
fn up(i: Out) -> @location(0) vec4<f32> {
    let t = 0.5 / vec2<f32>(textureDimensions(source));
    let u = i.uv * fit.xy;
    let far = at(u + vec2(-2.0 * t.x, 0.0)) + at(u + vec2(2.0 * t.x, 0.0)) + at(u + vec2(0.0, -2.0 * t.y))
        + at(u + vec2(0.0, 2.0 * t.y));
    let near = at(u + vec2(-t.x, -t.y)) + at(u + vec2(t.x, -t.y)) + at(u + vec2(-t.x, t.y)) + at(u + t);
    return (far + near * 2.0) / 12.0;
}
