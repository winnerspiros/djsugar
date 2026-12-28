// The music's pictures' light in high range: bright parts picked out and halved down a chain, grown back up,
// rays drawn toward the key light, and all of it tone mapped onto the page through a haze. See light.rs.
struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

struct Light {
    // The key light in the picture's uv, how strong its rays are, and the seconds.
    at: vec4<f32>,
    // Bass, middle, top and beat.
    levels: vec4<f32>,
    // The key light's colour, and how strong the bloom is.
    key: vec4<f32>,
    // Edges smoothed or not, the threshold and its knee, and how thick the haze is.
    more: vec4<f32>,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var glow: texture_2d<f32>;
@group(0) @binding(3) var rays: texture_2d<f32>;
@group(0) @binding(4) var<uniform> light: Light;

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

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

fn hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2(123.34, 456.21));
    let r = q + dot(q, q + 45.32);
    return fract(r.x * r.y);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x);
    let b = mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x);
    return mix(a, b, u.y);
}

// What of a colour passes the threshold, eased in over its knee so nothing pops in.
fn over(c: vec3<f32>) -> vec3<f32> {
    let b = max(c.r, max(c.g, c.b));
    let knee = light.more.y * light.more.z;
    let soft = clamp(b - light.more.y + knee, 0.0, 2.0 * knee);
    let w = max(soft * soft / (4.0 * knee + 1e-4), b - light.more.y) / max(b, 1e-4);
    return c * w;
}

// The mean of four, weighed down by its brightness so one hot pixel cannot flicker as a blob of bloom.
fn group(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec4<f32> {
    let m = over((a + b + c + d) * 0.25);
    let w = 1.0 / (1.0 + luma(m));
    return vec4(m * w, w);
}

// The thirteen taps of a halving: four overlapping boxes about the middle and one on it, so nothing shimmers.
@fragment
fn fs_bright(i: Out) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(source));
    let u = i.uv;
    let a = at(u + t * vec2(-2.0, -2.0)).rgb;
    let b = at(u + t * vec2(0.0, -2.0)).rgb;
    let c = at(u + t * vec2(2.0, -2.0)).rgb;
    let d = at(u + t * vec2(-1.0, -1.0)).rgb;
    let e = at(u + t * vec2(1.0, -1.0)).rgb;
    let f = at(u + t * vec2(-2.0, 0.0)).rgb;
    let g = at(u).rgb;
    let h = at(u + t * vec2(2.0, 0.0)).rgb;
    let j = at(u + t * vec2(-1.0, 1.0)).rgb;
    let k = at(u + t * vec2(1.0, 1.0)).rgb;
    let l = at(u + t * vec2(-2.0, 2.0)).rgb;
    let m = at(u + t * vec2(0.0, 2.0)).rgb;
    let n = at(u + t * vec2(2.0, 2.0)).rgb;
    let s = group(d, e, j, k) * 0.5 + (group(a, b, f, g) + group(b, c, g, h) + group(f, g, l, m) + group(g, h, m, n)) * 0.125;
    return vec4(s.rgb / max(s.a, 1e-4), 1.0);
}

@fragment
fn fs_down(i: Out) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(source));
    let u = i.uv;
    let corners = at(u + t * vec2(-2.0, -2.0)) + at(u + t * vec2(2.0, -2.0)) + at(u + t * vec2(-2.0, 2.0)) + at(u + t * 2.0);
    let sides = at(u + t * vec2(0.0, -2.0)) + at(u + t * vec2(-2.0, 0.0)) + at(u + t * vec2(2.0, 0.0)) + at(u + t * vec2(0.0, 2.0));
    let near = at(u - t) + at(u + t * vec2(1.0, -1.0)) + at(u + t * vec2(-1.0, 1.0)) + at(u + t);
    return vec4((at(u) * 0.125 + corners * 0.03125 + sides * 0.0625 + near * 0.125).rgb, 1.0);
}

// Twice the size, a tent over the nine texels about the middle, added onto the level below.
@fragment
fn fs_up(i: Out) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(source));
    let u = i.uv;
    let corners = at(u - t) + at(u + t * vec2(1.0, -1.0)) + at(u + t * vec2(-1.0, 1.0)) + at(u + t);
    let sides = at(u + vec2(0.0, -t.y)) + at(u + vec2(-t.x, 0.0)) + at(u + vec2(t.x, 0.0)) + at(u + vec2(0.0, t.y));
    return vec4(((at(u) * 4.0 + sides * 2.0 + corners) / 16.0).rgb, 1.0);
}

// Light scattered toward the eye along each pixel's line to the key light: the bright parts smeared away from it,
// fading with distance, and shafts of the key's own light fanned out from it through the haze, as loud as the bass.
@fragment
fn fs_rays(i: Out) -> @location(0) vec4<f32> {
    let n = 28;
    let toward = light.at.xy - i.uv;
    let step = toward * min(1.0, 0.6 / max(length(toward), 1e-4)) / f32(n);
    var uv = i.uv;
    var sum = vec3(0.0);
    var w = 1.0;
    for (var k = 0; k < n; k++) {
        sum += at(uv).rgb * w;
        w *= 0.95;
        uv += step;
    }
    let size = vec2<f32>(textureDimensions(source));
    let off = (i.uv - light.at.xy) * vec2(size.x / size.y, 1.0);
    let ang = atan2(off.x, off.y);
    let t = light.at.w;
    let streak = noise(vec2(ang * 9.0, t * 0.15)) * noise(vec2(ang * 23.0 + 4.0, t * 0.1));
    let shafts = exp(-length(off) * 0.9) * (0.3 + 2.4 * streak * streak) * 0.06;
    return vec4(sum / f32(n) * 0.6 + vec3(shafts), 1.0);
}

// Edges smoothed along their run: where the four texels about one differ, the picture is blended across the
// edge, not along it, and only as far as stays within the colours about it.
fn smoothed(u: vec2<f32>, c: vec4<f32>) -> vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(source));
    let soft = seen(c);
    let n = seen(at(u + vec2(0.0, -t.y)));
    let s = seen(at(u + vec2(0.0, t.y)));
    let w = seen(at(u + vec2(-t.x, 0.0)));
    let e = seen(at(u + vec2(t.x, 0.0)));
    let low = min(soft, min(min(n, s), min(w, e)));
    let high = max(soft, max(max(n, s), max(w, e)));
    if high - low < max(0.04, high * 0.12) {
        return c;
    }
    let dir = vec2(s - n, w - e);
    let d = clamp(dir / (min(abs(dir.x), abs(dir.y)) + max((n + s + w + e) * 0.03, 0.008)), vec2(-2.0), vec2(2.0)) * t;
    let near = (at(u - d / 6.0) + at(u + d / 6.0)) * 0.5;
    let far = near * 0.5 + (at(u - d * 0.5) + at(u + d * 0.5)) * 0.25;
    let f = seen(far);
    return select(far, near, f < low || f > high);
}

// The brightness edges are judged by, as the eye takes high-range light.
fn seen(c: vec4<f32>) -> f32 {
    let l = luma(c.rgb);
    return l / (1.0 + l);
}

// ACES's film curve as fitted by Narkowicz, on each channel: highlights roll off to white, colours stay deep.
fn aces(c: vec3<f32>) -> vec3<f32> {
    return clamp(c * (2.51 * c + 0.03) / (c * (2.43 * c + 0.59) + 0.14), vec3(0.0), vec3(1.0));
}

// The picture onto the page: its light, the bloom and rays added, a haze lit by the key that the bass thickens
// and that drifts, then the film curve and a dither, over the page as much as its light covers it.
@fragment
fn fs_finish(i: Out) -> @location(0) vec4<f32> {
    let u = i.uv;
    var hdr = at(u);
    if light.more.x > 0.5 {
        hdr = smoothed(u, hdr);
    }
    let a = hdr.a;
    let l = light.levels;
    var col = hdr.rgb / max(a, 1e-3);
    col += textureSampleLevel(glow, samp, u, 0.0).rgb * light.key.w;
    col += textureSampleLevel(rays, samp, u, 0.0).rgb * light.at.z * light.key.rgb * 1.6;
    let size = vec2<f32>(textureDimensions(source));
    let aspect = vec2(size.x / size.y, 1.0);
    let off = (u - light.at.xy) * aspect;
    let fog = noise(u * aspect * 4.0 + vec2(light.at.w * 0.05, -light.at.w * 0.11)) * 0.6
        + noise(u * aspect * 9.0 - vec2(light.at.w * 0.08, 0.0)) * 0.4;
    // The haze takes the key's colour deeper than the key itself, so it tints the dark and does not grey it.
    let tint = light.key.rgb * light.key.rgb / max(max(light.key.r, max(light.key.g, light.key.b)), 0.05);
    col += tint * light.more.w * exp(-length(off) * 1.3) * (0.45 + 0.9 * fog);
    // Its colours a little deeper, louder music a little brighter, then the curve.
    col = max(mix(vec3(luma(col)), col, 1.15), vec3(0.0)) * (0.8 + 0.1 * (l.x + l.y));
    col = aces(col);
    // Triangle dither of one step in sRGB, so the dark gradients never band.
    let tri = hash(i.pos.xy + fract(light.at.w) * 37.0) + hash(i.pos.yx + 17.0) - 1.0;
    col = pow(max(sqrt(col) + tri / 255.0, vec3(0.0)), vec3(2.0));
    // Light on what lies behind: where dark the ground shows through, dimmed only a little.
    let cover = clamp(max(col.r, max(col.g, col.b)) * 1.4, 0.3, 0.92) * a;
    return vec4(col * cover, cover);
}
