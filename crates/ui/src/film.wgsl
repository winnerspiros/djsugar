// Made once for each new picture of a video, not for each frame of the screen: its colours, and the haze of it
// at an eighth of its size that its blurred ground stretches.

@group(0) @binding(0) var luma: texture_2d_array<f32>;
@group(0) @binding(1) var chroma: texture_2d_array<f32>;
@group(0) @binding(2) var rgb: texture_2d_array<f32>;
@group(0) @binding(3) var linear_sampler: sampler;
// Each layer's picture size in texels, in z what kind of picture it is (`kind` in film.rs; 0: 8-bit SDR), and
// in w the stream's peak in nits (`peak_nits` in hdr.rs).
// Then each layer's see-through black bars: top, foot, left, right as fractions of the picture.
@group(0) @binding(4) var<uniform> sizes: array<vec4<f32>, 4>;
// 10-bit pictures' planes: each 16-bit word as the two bytes of a texel.
@group(0) @binding(5) var luma16: texture_2d_array<f32>;
@group(0) @binding(6) var chroma16: texture_2d_array<f32>;
// A picture left in the decoder's own buffer (Blade on Android): its sampler gives the codes as stored, Cr, Y'
// and Cb, the chroma less 128/255. `place` is the picture's corner in the buffer, then the buffer's size.
@group(0) @binding(7) var frame: texture_2d<f32>;
@group(0) @binding(8) var frame_sampler: sampler;
@group(0) @binding(9) var<uniform> place: vec4<f32>;
// The lines black bars are looked for on (look.rs), for the picture as decoded and the part shown: each one's
// rectangle in the buffer, its spans' starts and counts from the top, foot, left and right; then the rows they take.
@group(0) @binding(10) var<uniform> look: array<vec4<f32>, 7>;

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
    let kind = u32(sizes[i.layer].z);
    let a = seen(i);
    if kind != 0u {
        return vec4(hdr(i, t, kind), a);
    }
    return sdr(textureLoad(luma, t, i.layer, 0).r, textureLoad(chroma, t / 2, i.layer, 0).rg - 0.5, a);
}

// An 8-bit SDR code of brightness and the two colour differences, centred, to linear light.
fn sdr(code: f32, uv: vec2<f32>, a: f32) -> vec4<f32> {
    let y = (code - 0.0627) * 1.164;
    let rgb = vec3(y + 1.793 * uv.y, y - 0.213 * uv.x - 0.533 * uv.y, y + 2.112 * uv.x);
    let s = clamp(rgb, vec3(0.0), vec3(1.0));
    return vec4(select(pow((s + 0.055) / 1.055, vec3(2.4)), s / 12.92, s <= vec3(0.04045)), a);
}

// As `convert` for 8-bit SDR, from the decoder's buffer: the same codes, so the same colours.
@fragment
fn convert_frame(i: Out) -> @location(0) vec4<f32> {
    let t = min(floor(i.pos.xy), sizes[i.layer].xy - 1.0);
    let c = textureSampleLevel(frame, frame_sampler, (t + place.xy + 0.5) / place.zw, 0.0).rgb;
    return sdr(c.g, c.br + (128.0 / 255.0 - 0.5), seen(i));
}

// Lines a part of `look` reads: its spans, then the middle's grid; none in a rectangle of no size.
fn part_lines(r: vec4<f32>, counts: vec4<f32>) -> u32 {
    if r.z < 1.0 || r.w < 1.0 {
        return 0u;
    }
    return u32(counts.x + counts.y + counts.z + counts.w) + 8u;
}

// One sample of a line black bars are looked for on, its brightness's code as stored: each texel holds sample
// `x % 32` of line `x / 32 * rows + y`, at the places `line` and `middle` in bands.rs read on the CPU.
@fragment
fn look_frame(i: Out) -> @location(0) vec4<f32> {
    let t = vec2<u32>(floor(i.pos.xy));
    let rows = u32(look[6].x);
    let n = t.x % 32u;
    var k = t.x / 32u * rows + t.y;
    var at = 0u;
    let first = part_lines(look[0], look[2]);
    if k >= first {
        k -= first;
        at = 3u;
    }
    let r = look[at];
    let starts = vec4<u32>(look[at + 1u]);
    let counts = vec4<u32>(look[at + 2u]);
    let w = u32(r.z);
    let h = u32(r.w);
    if t.y >= rows || k >= part_lines(r, look[at + 2u]) {
        return vec4(0.0);
    }
    var p: vec2<u32>;
    if k < counts.x {
        p = vec2((2u * n + 1u) * w / 64u, starts.x + k);
    } else if k < counts.x + counts.y {
        p = vec2((2u * n + 1u) * w / 64u, h - 1u - (starts.y + k - counts.x));
    } else if k < counts.x + counts.y + counts.z {
        p = vec2(starts.z + k - counts.x - counts.y, (2u * n + 1u) * h / 64u);
    } else if k < counts.x + counts.y + counts.z + counts.w {
        p = vec2(w - 1u - (starts.w + k - counts.x - counts.y - counts.z), (2u * n + 1u) * h / 64u);
    } else {
        let j = k - counts.x - counts.y - counts.z - counts.w;
        p = vec2(w / 4u + (2u * n + 1u) * w / 128u, h / 4u + (2u * j + 1u) * h / 32u);
    }
    let uv = (vec2<f32>(p) + r.xy + 0.5) / place.zw;
    return vec4(textureSampleLevel(frame, frame_sampler, uv, 0.0).g, 0.0, 0.0, 1.0);
}

// The rectangle inside the black bars, in texels: least corner, then greatest.
fn inside(layer: u32) -> vec4<f32> {
    let size = sizes[layer].xy;
    let b = sizes[layer + 2u];
    return vec4(vec2(b.z, b.x) * size, size - vec2(b.w, b.y) * size);
}

// How much of a texel lies inside the bars: 0 in a bar, 1 in the picture, a pixel soft between.
fn seen(i: Out) -> f32 {
    let r = inside(i.layer);
    let k = clamp(i.pos.xy - r.xy + 0.5, vec2(0.0), vec2(1.0)) * clamp(r.zw - i.pos.xy + 0.5, vec2(0.0), vec2(1.0));
    return k.x * k.y;
}

// A 16-bit word from the two bytes of a texel, 0 to 65535, exact.
fn word(lo: f32, hi: f32) -> f32 {
    return round(lo * 255.0) + round(hi * 255.0) * 256.0;
}

// PQ (ST 2084) code to light in nits, as `pq_to_nits` in hdr.rs.
fn pq(e: vec3<f32>) -> vec3<f32> {
    let p = pow(clamp(e, vec3(0.0), vec3(1.0)), vec3(32.0 / 2523.0));
    let m = max(p - 0.8359375, vec3(0.0)) / (18.8515625 - 18.6875 * p);
    return 10000.0 * pow(m, vec3(16384.0 / 2610.0));
}

// HLG code to scene light, as `hlg_to_scene` in hdr.rs.
fn hlg(e: vec3<f32>) -> vec3<f32> {
    let a = 0.17883277;
    let c = 0.5 - a * log(4.0 * a);
    let x = clamp(e, vec3(0.0), vec3(1.0));
    return select((exp((x - c) / a) + 1.0 - 4.0 * a) / 12.0, x * x / 3.0, x <= vec3(0.5));
}

// The shoulder of `tone_map` in hdr.rs.
fn tone(x: f32, peak: f32) -> f32 {
    let knee = 0.75;
    if x <= knee || peak <= 1.0 {
        return min(x, 1.0);
    }
    let t = (x - knee) / (1.0 - knee);
    let top = (peak - knee) / (1.0 - knee);
    return knee + (1.0 - knee) * t * (1.0 + t / (top * top)) / (1.0 + t);
}

// Any picture but 8-bit SDR: its codes (8 or 10 bits) to Y'CbCr, to R'G'B' with BT.709's or BT.2020's
// coefficients, then to linear BT.709 light for an SDR screen as `from_codes` and `to_sdr` in hdr.rs do: the
// SDR curve as above, or PQ and HLG to light, BT.2020 to BT.709, and the shoulder up to the stream's peak.
fn hdr(i: Out, t: vec2<i32>, kind: u32) -> vec3<f32> {
    var c: vec3<f32>;
    if (kind & 32u) != 0u {
        let l = textureLoad(luma16, t, i.layer, 0).rg;
        let ch = textureLoad(chroma16, t / 2, i.layer, 0);
        let k = select(1.0 / 64.0, 1.0, (kind & 2u) != 0u);
        c = floor(vec3(word(l.r, l.g), word(ch.r, ch.g), word(ch.b, ch.a)) * k);
    } else {
        let l = textureLoad(luma, t, i.layer, 0).r;
        let ch = textureLoad(chroma, t / 2, i.layer, 0).rg;
        c = round(vec3(l, ch) * 255.0) * 4.0;
    }
    let y = (c.x - 64.0) / 876.0;
    let uv = (c.yz - 512.0) / 896.0;
    let wide = (kind & 4u) != 0u;
    var e: vec3<f32>;
    if wide {
        e = vec3(y + 1.4746 * uv.y, y - 0.16455 * uv.x - 0.57135 * uv.y, y + 1.8814 * uv.x);
    } else {
        e = vec3(y + 1.5748 * uv.y, y - 0.1873 * uv.x - 0.4681 * uv.y, y + 1.8556 * uv.x);
    }
    e = clamp(e, vec3(0.0), vec3(1.0));
    var light: vec3<f32>;
    if (kind & 8u) != 0u {
        light = pq(e) / 203.0;
    } else if (kind & 16u) != 0u {
        let s = hlg(e);
        let ys = dot(s, vec3(0.2627, 0.678, 0.0593));
        // BT.2100's OOTF for a display of the tone map's peak, as `to_sdr` in hdr.rs.
        let peak = sizes[i.layer].w;
        let gamma = 1.2 + 0.42 * log2(max(peak, 1.0) / 1000.0) * 0.30103;
        light = s * pow(max(ys, 1e-6), gamma - 1.0) * peak / 203.0;
    } else {
        return select(pow((e + 0.055) / 1.055, vec3(2.4)), e / 12.92, e <= vec3(0.04045));
    }
    if wide {
        light = mat3x3<f32>(
            vec3(1.6605, -0.1246, -0.0182),
            vec3(-0.5876, 1.1329, -0.1006),
            vec3(-0.0728, -0.0083, 1.1187),
        ) * light;
    }
    let lum = max(dot(light, vec3(0.2126, 0.7152, 0.0722)), 1e-6);
    return clamp(light * (tone(lum, sizes[i.layer].w / 203.0) / lum), vec3(0.0), vec3(1.0));
}

fn one(i: Out, p: vec2<f32>) -> vec3<f32> {
    let r = inside(i.layer);
    let uv = clamp(p, r.xy + 0.5, max(r.zw - 0.5, r.xy + 0.5)) / vec2<f32>(textureDimensions(rgb));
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
