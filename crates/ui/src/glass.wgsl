// A pane of glass over what was drawn before it, and up to two drops that run into it as liquid does. The pane is flat in its middle and curves down to its rim; a ray
// through the curve is bent toward the middle, so the rim shows what lies further in, each colour bent a little
// more than the last. A light from the upper left catches the rim there and, fainter, where it leaves.

struct Pane {
    @location(0) rect: vec4<f32>,
    // Corner radius, how much of the pane is there, how far the rim bends in pixels, how wide the curve is.
    @location(1) shape: vec4<f32>,
    @location(2) tint: u32,
    // How dark its shadow is, as a tint's alpha.
    @location(3) shade: u32,
    // Two drops: where each is, its radius, and from how far off it joins the pane. No radius, no drop.
    @location(4) one: vec4<f32>,
    @location(5) two: vec4<f32>,
}

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) half: vec2<f32>,
    @location(2) @interpolate(flat) shape: vec4<f32>,
    @location(3) @interpolate(flat) tint: vec4<f32>,
    @location(4) @interpolate(flat) view: vec4<f32>,
    @location(5) @interpolate(flat) shade: f32,
    @location(6) @interpolate(flat) one: vec4<f32>,
    @location(7) @interpolate(flat) two: vec4<f32>,
}

// The window's size, then the screen's turn as 1 - cos and sin: all zeros draw it as it is.
@group(0) @binding(0) var<uniform> viewport: vec4<f32>;

// A pixel of the window, in clip space turned as the screen is.
fn to_clip(px: vec2<f32>) -> vec4<f32> {
    let p = px / viewport.xy * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let c = 1.0 - viewport.z;
    return vec4(c * p.x - viewport.w * p.y, viewport.w * p.x + c * p.y, 0.0, 1.0);
}
@group(1) @binding(0) var behind: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
// The share of the picture behind in use, and the farthest place in it to sample.
@group(1) @binding(2) var<uniform> fit: vec4<f32>;

// How far the shadow reaches past the pane, as a share of the curve's width.
const REACH: f32 = 1.6;

@vertex
fn vs(@builtin(vertex_index) v: u32, p: Pane) -> Out {
    let corner = vec2(f32(v & 1u), f32(v >> 1u));
    let half = p.rect.zw * 0.5;
    let middle = p.rect.xy + half;
    // The square drawn holds the pane, its drops and their shadows.
    var low = -half;
    var high = half;
    if p.one.z > 0.0 {
        low = min(low, p.one.xy - middle - p.one.z);
        high = max(high, p.one.xy - middle + p.one.z);
    }
    if p.two.z > 0.0 {
        low = min(low, p.two.xy - middle - p.two.z);
        high = max(high, p.two.xy - middle + p.two.z);
    }
    let pad = 2.0 + p.shape.w * REACH * 2.0;
    let local = mix(low - pad, high + pad, corner);
    var o: Out;
    o.pos = to_clip(middle + local);
    o.local = local;
    o.half = half;
    o.shape = vec4(min(p.shape.x, min(half.x, half.y)), p.shape.yzw);
    let t = unpack4x8unorm(p.tint);
    o.tint = vec4(pow(t.rgb, vec3(2.2)), t.a);
    // The picture behind is the screen's: its size and turn.
    let c = 1.0 - viewport.z;
    o.view = vec4(select(viewport.xy, viewport.yx, abs(viewport.w) > 0.5), c, viewport.w);
    o.shade = unpack4x8unorm(p.shade).a;
    o.one = vec4(p.one.xy - middle, p.one.zw);
    o.two = vec4(p.two.xy - middle, p.two.zw);
    return o;
}

fn rounded(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let d = abs(p) - half + r;
    return length(max(d, vec2(0.0))) + min(max(d.x, d.y), 0.0) - r;
}

// The nearer of two outlines, rounded into one where they come within `k` of each other.
fn joined(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / max(k, 0.001);
    return min(a, b) - h * h * k * 0.25;
}

// How far `p` is outside the pane and its drops together; less than nothing inside.
fn outline(p: vec2<f32>, i: Out) -> f32 {
    var d = rounded(p, i.half, i.shape.x);
    if i.one.z > 0.0 {
        d = joined(d, length(p - i.one.xy) - i.one.z, i.one.w);
    }
    if i.two.z > 0.0 {
        d = joined(d, length(p - i.two.xy) - i.two.z, i.two.w);
    }
    return d;
}


// The light on a lens of half size `half` rounded by `r`: a spot toward the light, and a thin arc where it leaves
// low on the far side. On a long lens both follow its length.
fn glint(p: vec2<f32>, half: vec2<f32>, r: f32, light: vec2<f32>) -> f32 {
    if r <= 0.0 {
        return 0.0;
    }
    let along = max(half - vec2(r), vec2(0.0));
    let q = (p - clamp(p, -along, along)) / r;
    let spot = q - light * 0.5;
    let far = max(dot(normalize(q + vec2(0.0001)), -light), 0.0);
    let ring = length(q) - 0.76;
    return exp(-dot(spot, spot) / 0.05) * 0.2 + exp(-ring * ring / 0.012) * far * far * far * 0.16;
}

// What lies behind the screen's pixel `here`, `off` window pixels away.
fn seen(here: vec2<f32>, off: vec2<f32>, view: vec4<f32>) -> vec3<f32> {
    let px = here + vec2(view.z * off.x + view.w * off.y, view.z * off.y - view.w * off.x);
    return textureSampleLevel(behind, samp, min(clamp(px / view.xy, vec2(0.0), vec2(1.0)) * fit.xy, fit.zw), 0.0).rgb;
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    let there = i.shape.y;
    let d = outline(i.local, i);
    let curve = max(i.shape.w, 1.0);
    // Outside: the shadow, fallen a little below.
    let fall = outline(i.local - vec2(0.0, curve * 0.45), i);
    let dark = i.shade * there * exp(-max(fall, 0.0) * max(fall, 0.0) / (curve * curve * REACH)) * 0.9;
    let cover = clamp(0.5 - d, 0.0, 1.0);
    if cover <= 0.0 {
        return vec4(0.0, 0.0, 0.0, dark);
    }
    // The way out: up the slope of the distance to the outline.
    let e = vec2(1.0, 0.0);
    let slope = vec2(outline(i.local + e.xy, i) - outline(i.local - e.xy, i),
        outline(i.local + e.yx, i) - outline(i.local - e.yx, i));
    let n = slope / max(length(slope), 0.0001);
    let depth = clamp(-d / curve, 0.0, 1.0);
    // A quarter circle's profile: steep at the rim, flat where the curve ends.
    let u = 1.0 - depth;
    let bevel = 1.0 - sqrt(max(1.0 - u * u, 0.0));
    let here = i.pos.xy;
    // What is behind is bent toward the middle where the glass curves down to its rim, red a little less than
    // blue, as a prism parts them.
    let bend = -n * i.shape.z * bevel;
    var c: vec3<f32>;
    if bevel > 0.0 {
        c = vec3(seen(here, bend * 0.86, i.view).r, seen(here, bend, i.view).g, seen(here, bend * 1.14, i.view).b);
    } else {
        // The flat middle bends nothing: one look serves all three colours.
        c = seen(here, vec2(0.0), i.view);
    }
    // Glass deepens the colours it lets through, then takes its own.
    let grey = dot(c, vec3(0.2126, 0.7152, 0.0722));
    c = max(mix(vec3(grey), c, 1.35), vec3(0.0));
    c = mix(c, i.tint.rgb, i.tint.a);
    // A flat sheet of frost has no curve to bend or light: its edge must not show as a line.
    if i.shape.w <= 0.0 {
        let a = cover * there;
        return vec4(c * a, a);
    }
    c = c * 1.04 + 0.012;
    // Where the glass turns away at its edge, light from just outside spills in, its colours deepened.
    let spill = exp(-depth * 3.0) * 0.22;
    let out_there = seen(here, n * curve * 0.9, i.view);
    let og = dot(out_there, vec3(0.2126, 0.7152, 0.0722));
    c = mix(c, max(mix(vec3(og), out_there, 1.5), vec3(0.0)), spill);
    // The light: full along the rim that faces it, half where it leaves the glass on the far side. The rim is a
    // fine bright line just inside the outline with a soft falloff behind it, so the edge reads as glass turning,
    // not a drawn line.
    let light = normalize(vec2(-0.55, -0.83));
    let facing = dot(n, light);
    let sd = -d;
    let rim = 0.75 * exp(-(sd - 0.7) * (sd - 0.7) / 0.6) + 0.25 * exp(-sd / 2.6);
    let lit = rim * (pow(max(facing, 0.0), 1.5) * 0.8 + pow(max(-facing, 0.0), 2.5) * 0.42 + 0.17);
    // Light focused through the body gathers inside the far edge.
    c += vec3(exp(-depth * 4.0) * pow(max(-facing, 0.0), 1.2) * 0.07);
    // A sheen across the curve, and the body a little darker where it turns away.
    let sheen = bevel * (0.5 + 0.5 * facing) * 0.1;
    c = c * (1.0 - bevel * 0.06 * (0.5 - 0.5 * facing)) + vec3(lit + sheen);
    // Round all over, it is a lens: the light sits on it as a spot, and gathers again low on the far side.
    if curve >= i.shape.x {
        c += vec3(glint(i.local, i.half, i.shape.x, light));
    }
    let a = cover * there;
    return vec4(c * a, a + dark * (1.0 - a));
}
