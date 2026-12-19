// Made once for each new picture of a video, not for each frame of the screen: its colours, and the haze of it
// at an eighth of its size that its blurred ground stretches.

@group(0) @binding(0) var luma: texture_2d_array<f32>;
@group(0) @binding(1) var chroma: texture_2d_array<f32>;
@group(0) @binding(2) var rgb: texture_2d_array<f32>;
@group(0) @binding(3) var linear_sampler: sampler;
// Each layer's picture size in texels.
@group(0) @binding(4) var<uniform> sizes: array<vec4<f32>, 2>;

// How many times smaller each way the haze is than the colours, as `HAZE` in film.rs.
const HAZE: f32 = 8.0;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) layer: u32,
}

// One triangle over the whole target; the instance tells which video's layer is read.
@vertex
fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) layer: u32) -> Out {
    let p = vec2(f32((v << 1u) & 2u), f32(v & 2u));
    var o: Out;
    o.pos = vec4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
    o.layer = layer;
    return o;
}

// Brightness and colour as phones' video holds them (BT.709, the studio range), to linear light; past the
// picture's edge the edge goes on, so what is stretched there never shows the unused part of the planes.
@fragment
fn convert(i: Out) -> @location(0) vec4<f32> {
    let size = sizes[i.layer].xy;
    let t = vec2<i32>(min(floor(i.pos.xy), size - 1.0));
    let y = (textureLoad(luma, t, i.layer, 0).r - 0.0627) * 1.164;
    let uv = textureLoad(chroma, t / 2, i.layer, 0).rg - 0.5;
    let rgb = vec3(y + 1.793 * uv.y, y - 0.213 * uv.x - 0.533 * uv.y, y + 2.112 * uv.x);
    let s = clamp(rgb, vec3(0.0), vec3(1.0));
    return vec4(select(pow((s + 0.055) / 1.055, vec3(2.4)), s / 12.92, s <= vec3(0.04045)), 1.0);
}

fn one(i: Out, p: vec2<f32>) -> vec3<f32> {
    let uv = clamp(p, vec2(0.5), sizes[i.layer].xy - 0.5) / vec2<f32>(textureDimensions(rgb));
    return textureSampleLevel(rgb, linear_sampler, uv, i.layer, 0.0).rgb;
}

// The picture around `p` over the width of a texel of the haze, so that it does not shimmer as the video moves.
fn at(i: Out, p: vec2<f32>) -> vec3<f32> {
    let d = HAZE * 0.25;
    return (one(i, p + vec2(-d, -d)) + one(i, p + vec2(d, -d)) + one(i, p + vec2(-d, d)) + one(i, p + vec2(d, d)))
        * 0.25;
}

// A four by four grid of the picture's averages, weighted as a bell, smooths it to a haze with no ring of ghosts
// in it, smooth enough at its own texel that stretched wide it shows no blocks or creases.
@fragment
fn haze(i: Out) -> @location(0) vec4<f32> {
    let c = i.pos.xy * HAZE;
    let gap = HAZE;
    var sum = vec3(0.0);
    var weight = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let d = vec2(f32(x), f32(y)) - 1.5;
            let w = exp(-dot(d, d) * 0.25);
            sum += at(i, c + d * gap) * w;
            weight += w;
        }
    }
    return vec4(sum / weight, 1.0);
}
