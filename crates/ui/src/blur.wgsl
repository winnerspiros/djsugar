struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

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
    return textureSampleLevel(source, samp, uv, 0.0);
}

@fragment
fn copy(i: Out) -> @location(0) vec4<f32> {
    return at(i.uv);
}

// To half the size: the middle counts for as much as the four corners together.
@fragment
fn down(i: Out) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(source));
    let c = at(i.uv) * 4.0 + at(i.uv + vec2(-t.x, -t.y)) + at(i.uv + vec2(t.x, -t.y)) + at(i.uv + vec2(-t.x, t.y))
        + at(i.uv + t);
    return c / 8.0;
}

// To twice the size: a tent over the eight texels round the middle.
@fragment
fn up(i: Out) -> @location(0) vec4<f32> {
    let t = 0.5 / vec2<f32>(textureDimensions(source));
    let far = at(i.uv + vec2(-2.0 * t.x, 0.0)) + at(i.uv + vec2(2.0 * t.x, 0.0)) + at(i.uv + vec2(0.0, -2.0 * t.y))
        + at(i.uv + vec2(0.0, 2.0 * t.y));
    let near = at(i.uv + vec2(-t.x, -t.y)) + at(i.uv + vec2(t.x, -t.y)) + at(i.uv + vec2(-t.x, t.y)) + at(i.uv + t);
    return (far + near * 2.0) / 12.0;
}
