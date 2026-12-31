struct Quad {
    @location(0) rect: vec4<f32>,
    @location(1) shape: vec4<f32>,
    @location(2) fill: u32,
    @location(3) stroke: u32,
    @location(4) fill2: u32,
    @location(5) arc: u32,
}

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) half: vec2<f32>,
    @location(2) @interpolate(flat) shape: vec4<f32>,
    @location(3) @interpolate(flat) fill: vec4<f32>,
    @location(4) @interpolate(flat) stroke: vec4<f32>,
    @location(5) @interpolate(flat) fill2: vec4<f32>,
    @location(6) @interpolate(flat) arc: vec2<f32>,
    @location(7) @interpolate(flat) raw: u32,
    @location(8) @interpolate(flat) more: vec2<u32>,
    @location(9) @interpolate(flat) last: vec4<f32>,
}

// The window's size, then the screen's turn as 1 - cos and sin: all zeros draw it as it is.
@group(0) @binding(0) var<uniform> viewport: vec4<f32>;

// A pixel of the window, in clip space turned as the screen is.
fn to_clip(px: vec2<f32>) -> vec4<f32> {
    let p = px / viewport.xy * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let c = 1.0 - viewport.z;
    return vec4(c * p.x - viewport.w * p.y, viewport.w * p.x + c * p.y, 0.0, 1.0);
}
// The decks' waveforms, a layer each, and where each is seen this frame: see wave.rs.
@group(0) @binding(7) var waves: texture_2d_array<f32>;
@group(0) @binding(8) var<uniform> places: array<vec4<f32>, 8>;

const TAU: f32 = 6.2831853;
const ANY_LOOK: u32 = 1000u;
// The one look a pipeline draws, or any, as each quad says.
override LOOK: u32 = ANY_LOOK;
// Whether the pictures go to a high-range picture whose own passes bloom, light and tone map them (light.rs).
override HDR: bool = false;

fn linear(c: u32) -> vec4<f32> {
    let s = unpack4x8unorm(c);
    let rgb = select(pow((s.rgb + 0.055) / 1.055, vec3(2.4)), s.rgb / 12.92, s.rgb <= vec3(0.04045));
    return vec4(rgb * s.a, s.a);
}

@vertex
fn vs(@builtin(vertex_index) v: u32, q: Quad) -> Out {
    let corner = vec2(f32(v & 1u), f32(v >> 1u));
    let half = q.rect.zw * 0.5;
    let pad = 1.0 + q.shape.z;
    let local = (corner * 2.0 - 1.0) * (half + pad);
    // A line's box is turned about its middle, by the cosine and sine in its stroke.
    let turned = q.shape.w > 0.2 && q.shape.w < 0.3;
    let t = select(vec2(1.0, 0.0), unpack2x16snorm(q.stroke), turned);
    let px = q.rect.xy + half + vec2(t.x * local.x - t.y * local.y, t.y * local.x + t.x * local.y);
    var o: Out;
    o.pos = to_clip(px);
    o.local = local;
    o.half = half;
    o.shape = vec4(min(q.shape.x, min(half.x, half.y)), q.shape.y, q.shape.z, q.shape.w);
    o.fill = linear(q.fill);
    o.stroke = linear(q.stroke);
    o.fill2 = select(o.fill, linear(q.fill2), q.fill2 != 0u);
    o.arc = unpack2x16unorm(q.arc);
    o.raw = q.arc;
    o.more = vec2(q.stroke, q.fill2);
    o.last = linear(u32(q.shape.x) | 0xff000000u);
    return o;
}

fn rounded(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let d = abs(p) - half + r;
    return length(max(d, vec2(0.0))) + min(max(d.x, d.y), 0.0) - r;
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

// Three octaves, turned between each so no grid shows; enough for a phone at full rate.
fn fbm(p0: vec2<f32>) -> f32 {
    var p = p0;
    var v = 0.0;
    var a = 0.5;
    for (var k = 0; k < 3; k++) {
        v += a * noise(p);
        p = mat2x2<f32>(1.6, 1.2, -1.2, 1.6) * p;
        a *= 0.5;
    }
    return v;
}

// Which grain of sand a place falls in.
fn i_grain(p: vec2<f32>) -> vec2<f32> {
    return floor(p * 140.0);
}

fn tint(t: f32, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    let k = fract(t) * 3.0;
    return select(select(mix(c, a, k - 2.0), mix(b, c, k - 1.0), k < 2.0), mix(a, b, k), k < 1.0);
}

// The figure sand takes on a plate sung to: where this is nought the sand gathers. `n` and `m` say which.
fn plate(p: vec2<f32>, n: f32, m: f32) -> f32 {
    let q = p * 3.14159265;
    return cos(n * q.x) * cos(m * q.y) - cos(m * q.x) * cos(n * q.y);
}

// The pictures the music draws. `p` is centred, -1..1 across the shorter side; `l` is bass, middle, top, beat.
fn look(n: u32, p0: vec2<f32>, t: f32, s: f32, l: vec4<f32>, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    var p = p0;
    let r = length(p);
    var ang = atan2(p.y, p.x);
    switch n {
        // Down a tunnel of panels, flying on with the music and lit by the beat.
        case 0u: {
            let z = -log(r + 0.002) * (1.0 + s) + t * 0.6;
            let seg = 5.0 + floor(s * 7.0);
            let ta = ang / TAU + z * (s - 0.5) * 0.15;
            let panel = abs(fract(ta * seg) - 0.5) * 2.0;
            let ring = abs(fract(z * 1.5) - 0.5) * 2.0;
            let id = hash(vec2(floor(ta * seg), floor(z * 1.5)));
            let wall = fbm(vec2(z * 0.8, ta * 6.0)) * 0.6 + id * 0.4;
            var col = tint(id * 0.5 + z * 0.05, a, b, c) * wall * smoothstep(0.0, 0.7, r) * (0.5 + l.x * 0.8);
            col += c * (exp(-panel * panel * 40.0) + exp(-ring * ring * 40.0)) * (0.15 + l.y * 0.5) * smoothstep(0.0, 0.5, r);
            col += vec3(exp(-r * r * 30.0) * l.w * 0.8);
            return col;
        }
        // Smoke folded through itself, rolling with the middle and swelling with the bass.
        case 1u: {
            let q = vec2(fbm(p * 1.6 + t * 0.12), fbm(p * 1.6 - t * 0.1 + 5.2));
            let w = fbm(p * 1.8 + q * (1.5 + l.x * 1.5) + vec2(t * 0.05, s * 9.0));
            var col = tint(w * 1.4 + s + t * 0.02, a, b, c) * (w * w * 2.2) * (0.6 + l.x * 0.7);
            col += c * pow(w, 4.0) * l.z * 3.0;
            return col;
        }
        // A kaleidoscope of noise and rings, as many mirrors as the dice give.
        case 2u: {
            let m = 4.0 + floor(s * 6.0);
            let w = TAU / m;
            ang = abs(fract((ang + t * 0.1) / w) - 0.5) * w;
            p = vec2(cos(ang), sin(ang)) * r;
            let f = fbm(p * 3.0 + vec2(t * 0.3, 0.0));
            let rings = 0.5 + 0.5 * sin(r * (14.0 + l.x * 10.0) - t * 3.0 + f * 4.0);
            var col = tint(f + r * 0.6 + s, a, b, c) * (rings * 0.7 + 0.2) * (0.5 + l.y);
            col += vec3(pow(rings, 12.0)) * l.z * 0.7;
            return col * smoothstep(1.4, 0.2, r);
        }
        // Curtains of light hung across, swaying, brighter as the top end climbs.
        case 3u: {
            var col = vec3(0.0);
            for (var k = 0; k < 3; k++) {
                let fk = f32(k);
                let y = p.y + 0.35 * (fk - 1.0) + 0.25 * sin(p.x * (1.5 + fk * 0.7 + s) + t * (0.4 + fk * 0.2)) + (fbm(vec2(p.x * 2.0, t * 0.2 + fk)) - 0.5) * 0.6;
                let lv = select(select(l.z, l.y, k == 1), l.x, k == 0);
                let band = exp(-y * y * (40.0 - lv * 30.0)) * (0.3 + lv * 1.2);
                let streak = 0.6 + 0.4 * noise(vec2(p.x * 30.0, fk * 9.0 + t));
                col += tint(fk * 0.33 + p.x * 0.1 + s, a, b, c) * band * streak;
            }
            return col;
        }
        // Rays out of a bright middle, turning, with the beat sending a wave out through them.
        case 4u: {
            let rays = 6.0 + floor(s * 14.0);
            let ray = pow(abs(cos(ang * rays * 0.5 + t * (0.3 + s * 0.4) + sin(r * 6.0 - t))), 8.0 + l.y * 8.0);
            let wave = exp(-pow((r - fract(t * 0.5) * 1.6) * 6.0, 2.0)) * l.w;
            var col = tint(r * 0.5 - t * 0.05 + s, a, b, c) * ray * (0.25 + l.x) / (r * 2.0 + 0.3);
            col += c * wave + vec3(exp(-r * r * 20.0) * (0.3 + l.w * 0.7));
            return col;
        }
        // Northern lights: three veils hung from wandering lines, bright at the hem and rayed up from it.
        case 6u: {
            var col = vec3(0.0);
            for (var k = 0; k < 3; k++) {
                let fk = f32(k);
                let x = p.x * (1.2 + fk * 0.5) + s * 7.0 + fk * 3.1;
                let hem = (fbm(vec2(x * 0.9 + t * 0.07 * (1.0 + fk), fk * 4.0)) - 0.5) * 1.1 + (1.0 - fk) * 0.3;
                let up = hem - p.y;
                let lv = select(select(l.z, l.y, k == 1), l.x, k == 0);
                let rays = 0.5 + 0.5 * noise(vec2(x * 14.0 + t * 0.3, fk * 5.0));
                let veil = exp(-max(up, 0.0) * (2.4 - lv * 1.3)) * smoothstep(-0.05, 0.0, up);
                let edge = exp(-up * up * 260.0);
                col += tint(fk * 0.3 + x * 0.05 + s, a, b, c) * (veil * rays * (0.3 + lv * 1.1) + edge * (0.25 + lv));
            }
            return col + vec3(l.w * 0.06);
        }
        // Sand on a plate that is sung to: its lines of rest glow, and move to a new figure every few bars.
        case 7u: {
            let turn = t * 0.22;
            let now = floor(turn);
            let h = vec2(hash(vec2(now, s * 9.0 + 1.0)), hash(vec2(now + 1.0, s * 9.0 + 1.0)));
            let n = 1.0 + floor(h * 5.0);
            let m = n + 1.0 + floor(fract(h * 7.3) * 3.0);
            let q = p * (0.75 + l.x * 0.04);
            let f = abs(mix(plate(q, n.x, m.x), plate(q, n.y, m.y), smoothstep(0.55, 1.0, fract(turn))));
            let line = exp(-f * f * (70.0 - l.x * 45.0));
            let sand = 0.6 + 0.4 * hash(floor(i_grain(p) + t * 3.0));
            var col = tint(r * 0.4 + s + f * 0.15, a, b, c) * line * sand * (0.45 + l.y * 0.9);
            col += c * exp(-f * 14.0) * (0.08 + l.w * 0.4);
            col += vec3(pow(line, 6.0)) * l.z * 0.5;
            return col * smoothstep(1.7, 0.4, r);
        }
        // Flying into lights: three depths of them streaming out from the middle, faster as the bass rises.
        case 8u: {
            var col = vec3(0.0);
            for (var k = 0; k < 3; k++) {
                let fk = f32(k);
                let lanes = 9.0 + fk * 5.0 + floor(s * 4.0);
                let u = vec2(ang / TAU * lanes, log(r + 0.002) * (2.0 + fk) - t * (0.35 + fk * 0.2));
                let id = floor(u);
                let h = hash(id + fk * 17.0);
                let f = (fract(u) - 0.5 - vec2((h - 0.5) * 0.6, 0.0)) * vec2(1.0, 0.3 / (1.0 + l.x * 2.0));
                let star = exp(-dot(f, f) * 110.0) * step(0.35, h);
                let lv = select(select(l.z, l.y, k == 1), l.x, k == 0);
                col += tint(h + s + fk * 0.2, a, b, c) * star * (0.5 + lv * 1.3) * smoothstep(0.02, 0.35, r);
            }
            return col + c * exp(-r * r * 14.0) * (0.12 + l.w * 0.5);
        }
        // Lamps over a stage: four beams swung from below through haze, each to its own part of the music.
        case 9u: {
            var col = vec3(0.0);
            let haze = 0.55 + 0.45 * fbm(p * 2.4 + vec2(t * 0.08, -t * 0.05));
            for (var k = 0; k < 4; k++) {
                let fk = f32(k);
                let foot = vec2((fk - 1.5) * 0.62, 1.25);
                let lean = sin(t * (0.28 + fk * 0.09) + fk * 1.9 + s * TAU) * 0.7;
                let dir = vec2(sin(lean), -cos(lean));
                let rel = p - foot;
                let along = dot(rel, dir);
                let off = abs(rel.x * dir.y - rel.y * dir.x);
                let wide = 0.025 + max(along, 0.0) * 0.11;
                let lv = select(select(select(l.w, l.z, k == 2), l.y, k == 1), l.x, k == 0);
                let beam = exp(-off * off / (wide * wide)) * smoothstep(0.0, 0.25, along) / (1.0 + along * 0.7);
                col += tint(fk * 0.25 + s, a, b, c) * beam * haze * (0.25 + lv * 1.3);
            }
            return col;
        }
        // A galaxy: arms of dust wound about a bright heart, turning, stars sparking with the top end.
        case 10u: {
            let arms = 2.0 + floor(s * 3.0);
            let wound = ang + log(r + 0.05) * (2.4 + s) - t * 0.22;
            let arm = pow(0.5 + 0.5 * cos(wound * arms), 2.0 + l.y * 3.0);
            let dust = fbm(vec2(wound * 1.5, r * 5.0 - t * 0.15));
            var col = tint(r * 0.6 + s + dust * 0.25, a, b, c) * arm * (0.35 + dust) * (0.5 + l.x * 1.3) * exp(-r * 1.3) * 2.2;
            let g = mat2x2<f32>(0.8, 0.6, -0.6, 0.8) * p * 26.0;
            let h = hash(floor(g));
            let f = fract(g) - 0.5;
            col += vec3(step(0.975 - l.z * 0.03, h) * exp(-dot(f, f) * 60.0) * (0.4 + 0.6 * sin(t * 2.0 + h * 40.0)));
            return col + mix(c, vec3(1.0), 0.5) * exp(-r * r * 22.0) * (0.5 + l.w * 0.8);
        }
        // Lamp oil: warm blobs that rise, meet and part, swelling with the bass, lit at their skin.
        case 11u: {
            var f = 0.0;
            for (var k = 0; k < 5; k++) {
                let fk = f32(k);
                let at = vec2(sin(t * (0.21 + fk * 0.07) + fk * 2.4 + s * 6.0) * 0.75, cos(t * (0.17 + fk * 0.05) + fk * 1.3) * 0.65);
                let lv = select(select(l.z, l.y, k % 3 == 1), l.x, k % 3 == 0);
                let big = 0.2 + fk * 0.02 + lv * 0.12;
                let off = p - at;
                f += big * big / (dot(off, off) + 0.002);
            }
            let body = smoothstep(0.92, 1.08, f);
            let skin = exp(-(f - 1.0) * (f - 1.0) * 9.0);
            var col = tint(f * 0.12 + s + t * 0.02, a, b, c) * body * (0.35 + 0.25 * min(f, 3.0)) * (0.6 + l.x * 0.6);
            col += mix(c, vec3(1.0), 0.3) * skin * (0.25 + l.z * 0.9 + l.w * 0.4);
            return col;
        }
        // Ribbons of neon: five strings plucked by the music, each ringing to its own part of it.
        case 12u: {
            var col = vec3(0.0);
            for (var k = 0; k < 5; k++) {
                let fk = f32(k);
                let lv = select(select(l.z, l.y, k % 3 == 1), l.x, k % 3 == 0);
                let swing = (0.1 + lv * 0.26) * sin(p.x * (2.0 + fk * 0.7 + s * 2.0) + t * (0.9 + fk * 0.3) + fk);
                let y = p.y - (fk - 2.0) * 0.24 - swing - 0.05 * sin(p.x * 9.0 - t * 2.0) * l.w;
                let thin = 0.008 + lv * 0.012;
                col += tint(fk * 0.2 + s + p.x * 0.12, a, b, c) * (thin / (abs(y) + thin)) * (0.3 + lv * 1.2);
                col += vec3(exp(-y * y * 9000.0)) * (0.2 + lv * 0.6);
            }
            return col;
        }
        // Cut glass: facets folded over and over, each catching the colours as it turns to the beat.
        case 13u: {
            var q = p * (1.1 + s * 0.6);
            var glow = 0.0;
            var hue = 0.0;
            for (var k = 0; k < 4; k++) {
                let fk = f32(k);
                q = abs(q) - vec2(0.42 + 0.06 * sin(t * 0.3 + fk), 0.3 + l.x * 0.08);
                let w = t * 0.11 + fk * 0.9 + s * TAU;
                q = mat2x2<f32>(cos(w), sin(w), -sin(w), cos(w)) * q;
                let edge = min(abs(q.x), abs(q.y));
                glow += exp(-edge * (26.0 - l.y * 12.0)) / (1.0 + fk * 0.6);
                hue += edge;
            }
            var col = tint(hue * 0.9 + s + t * 0.03, a, b, c) * glow * (0.35 + l.x * 0.8);
            col += vec3(pow(glow * 0.5, 4.0)) * (0.2 + l.z + l.w * 0.6);
            return col * smoothstep(1.9, 0.5, r);
        }
        // A road of light laid to the horizon, a striped sun over it and a skyline that rises with the music.
        case 14u: {
            let hz = -0.12;
            var col = vec3(0.0);
            if p.y > hz {
                let depth = 0.5 / (p.y - hz + 0.02);
                let gx = p.x * depth;
                let gz = depth + t * (1.2 + l.x * 2.0);
                let wide = 0.03 + 0.012 * depth;
                let dx = abs(fract(gx + 0.5) - 0.5);
                let dz = abs(fract(gz + 0.5) - 0.5);
                let line = max(smoothstep(wide, 0.0, dx), smoothstep(wide, 0.0, dz));
                let far = exp(-depth * 0.11);
                col = a * line * far * (0.7 + l.w);
                let lit = step(0.8, hash(vec2(floor(gz), floor(gx) + floor(s * 9.0))));
                col += c * lit * far * 0.35 * l.y;
                col += b * exp(-(p.y - hz) * 7.0) * (0.35 + 0.4 * l.x);
            } else {
                let sun = p - vec2(0.0, hz - 0.36);
                let d = length(sun);
                let size = 0.33 + 0.03 * l.x;
                let cut = step(sin((p.y - hz) * 46.0 - t * 1.5), 0.2 - (p.y - hz + 0.36) * 2.2);
                col = mix(c, a, clamp(sun.y / size * 0.5 + 0.5, 0.0, 1.0)) * smoothstep(size, size - 0.012, d) * cut;
                col += a * exp(-d * 2.6) * (0.25 + 0.5 * l.x);
                let bar = floor(p.x * 16.0);
                let h = hash(vec2(bar, 2.0 + floor(s * 9.0)));
                let m = clamp(abs(p.x) * 0.9, 0.0, 1.0);
                let lvl = mix(mix(l.x, l.y, clamp(m * 2.0, 0.0, 1.0)), l.z, clamp(m * 2.0 - 1.0, 0.0, 1.0));
                let tall = 0.03 + (0.1 + 0.3 * lvl) * (0.5 + 0.5 * sin(t * (2.0 + h * 5.0) + h * TAU));
                let on = step(hz - p.y, tall) * step(0.14, fract(p.x * 16.0));
                col = mix(col, b * (0.5 + 0.6 * (hz - p.y) / tall), on * 0.9);
            }
            return col;
        }
        // A world turning: clouds of colour banded round it, lit from one side, a ring of dust about it.
        case 15u: {
            let size = 0.6 + 0.07 * l.x + 0.04 * l.w;
            var col = a * exp(-max(r - size, 0.0) * 5.0) * (0.25 + 0.5 * l.x);
            if r < size {
                let nrm = vec3(p, sqrt(size * size - r * r)) / size;
                let lon = atan2(nrm.x, nrm.z) + t * 0.25;
                let lat = asin(clamp(nrm.y, -1.0, 1.0));
                let f = fbm(vec2(lon * 2.0, lat * 3.0 - t * 0.15) + s * 9.0);
                let bands = 0.5 + 0.5 * sin(f * 10.0 + lat * 6.0 + t * 0.6);
                // Key, fill and rim: the key wraps softly over the terminator, the ring's shadow falls across.
                let sun = vec3(-0.53, -0.64, 0.56);
                let wrap = max(dot(nrm, sun) + 0.25, 0.0) / 1.25;
                let fill = max(dot(nrm, vec3(0.7, 0.45, 0.55)), 0.0) * 0.22;
                let ring = abs(nrm.y * 3.2 + nrm.x * 0.6 + 0.35);
                let shadow = 1.0 - 0.55 * exp(-ring * ring * 30.0) * smoothstep(-0.1, 0.2, nrm.y);
                let rough = mix(0.25, 0.7, bands);
                let nh = max(dot(nrm, vec3(-0.3, -0.362, 0.882)), 0.0);
                let d = nh * nh * (rough * rough - 1.0) + 1.0;
                let ggx = rough * rough / (3.14159 * d * d) * 0.25;
                let albedo = tint(f * 1.5 + s, a, b, c) * (0.25 + 0.75 * bands);
                col = albedo * (wrap * wrap * shadow * (0.8 + l.w * 0.6) * mix(a, vec3(1.0), 0.35) + fill * b + 0.015);
                col += vec3(ggx * wrap * shadow) * (0.8 + l.z);
                col += c * pow(1.0 - nrm.z, 4.0) * (0.9 + l.x * 1.6);
            }
            let q = vec2(p.x, p.y * 3.2 + p.x * 0.6);
            let dots = 0.5 + 0.5 * sin(atan2(q.y, q.x) * 40.0 - t * 2.0);
            let seen = select(0.0, 1.0, q.y > 0.0 || r > size);
            col += b * exp(-abs(length(q) - size * 1.75) * 28.0) * (0.35 + 0.7 * dots * l.z + 0.5 * l.w) * seen;
            return col;
        }
        // The music's bars stood in a ring: bass at the foot, the top end at the head, a heart beating within.
        case 16u: {
            let seg = (ang / TAU + 0.75) * 48.0;
            let id = floor(seg);
            let m = abs(fract(id / 48.0) * 2.0 - 1.0);
            let lvl = mix(mix(l.x, l.y, clamp(m * 2.0, 0.0, 1.0)), l.z, clamp(m * 2.0 - 1.0, 0.0, 1.0));
            let h = hash(vec2(id, 3.0 + floor(s * 9.0)));
            let long = 0.05 + 0.5 * lvl * (0.55 + 0.45 * sin(t * (3.0 + h * 5.0) + h * TAU)) + 0.1 * l.w;
            let r0 = 0.42 + 0.04 * l.w;
            let bar = smoothstep(0.0, 0.01, r - r0) * smoothstep(r0 + long + 0.01, r0 + long, r);
            let gap = smoothstep(0.5, 0.34, abs(fract(seg) - 0.5));
            var col = tint(m * 0.8 + s + (r - r0), a, b, c) * bar * gap * 1.3;
            col += c * exp(-abs(r - r0 - long) * 30.0) * gap * 0.5;
            col += a * exp(-abs(r - r0 + 0.02) * 60.0) * 0.8;
            let heart = smoothstep(r0 - 0.03, r0 - 0.07, r);
            col += mix(a, b, fbm(p * 3.0 + t * 0.2)) * heart * (0.12 + 0.5 * l.x);
            let wave = sin(ang * 6.0 + t) * 0.03 * l.y;
            col += b * exp(-abs(r - 1.2 - wave - 0.1 * l.x) * 40.0) * 0.35;
            col += tint(fbm(p * 1.3 - t * 0.05) + s, a, b, c) * 0.07;
            return col;
        }
        // Oil on water: colour folded through itself twice over, its ridges catching the light.
        case 17u: {
            let q = p * (1.1 + s * 0.6);
            let w1 = vec2(fbm(q + vec2(0.0, t * 0.12)), fbm(q + vec2(5.2, -t * 0.1)));
            let w2 = vec2(fbm(q + 3.0 * w1 + vec2(1.7, 9.2) + t * 0.07), fbm(q + 3.0 * w1 + vec2(8.3, 2.8) - t * 0.06));
            let f = fbm(q + 3.5 * w2 * (0.8 + 0.5 * l.x));
            var col = tint(f * 1.6 + length(w2) * 0.8 + s + t * 0.02, a, b, c);
            col *= 0.2 + 1.5 * f * f + 0.6 * pow(length(w1), 3.0);
            col += c * pow(1.0 - abs(2.0 * f - 1.0), 8.0) * (0.12 + 0.6 * l.z);
            return col * (0.8 + 0.5 * l.w);
        }
        // Ridges one behind another, each a line of the music drawn across, the near ones hiding the far.
        case 18u: {
            var col = vec3(0.0);
            let env = exp(-p.x * p.x * (2.4 - l.x));
            for (var k = 0; k < 14; k++) {
                let fk = f32(k);
                let lvl = 0.1 + 0.55 * mix(l.z, l.x, fk / 13.0);
                let tall = fbm(vec2(p.x * 3.0 + fk * 7.3 + s * 20.0, t * 0.5 + fk * 0.37)) * env * lvl;
                let under = p.y - (-0.7 + fk * 0.115 - tall);
                col *= 1.0 - smoothstep(0.0, 0.012, under);
                col += tint(fk / 14.0 + s, a, b, c) * exp(-abs(under) * 90.0) * (0.75 + l.w);
                col += tint(fk / 14.0 + s, a, b, c) * exp(-max(under, 0.0) * 9.0) * step(0.0, under) * 0.1;
            }
            return col;
        }
        // A field of cells, each breathing at its own beat, the high end making them spark.
        default: {
            let g = p * (4.0 + s * 4.0) + vec2(0.0, t * 0.3);
            let id = floor(g);
            let h = hash(id);
            let f = fract(g) - 0.5 + (vec2(hash(id + 3.1), hash(id + 7.7)) - 0.5) * 0.4;
            let pulse = 0.5 + 0.5 * sin(t * (1.0 + h * 3.0) + h * TAU);
            let d = length(f) - (0.08 + 0.18 * pulse * (0.4 + l.x));
            var col = tint(h + s, a, b, c) * smoothstep(0.03, -0.03, d) * (0.4 + pulse * 0.6);
            col += c * exp(-max(d, 0.0) * 18.0) * 0.25 * (0.3 + l.y);
            col += vec3(step(0.97 - l.z * 0.15, hash(id + floor(t * 8.0)))) * smoothstep(0.1, -0.1, d) * 0.6;
            return col;
        }
    }
}

// The picture lit as relief: its brightness is its height, under a key light in the cover's colour that swells on
// the beat, a fill from below and a rim with the bass; then shafts and bloom, left in high range to their own
// passes (post.wgsl), where highlights may pass white. `side` is the pixels to one unit of `p`.
fn lit(c0: vec3<f32>, p: vec2<f32>, side: f32, t: f32, l: vec4<f32>, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    let lum = dot(c0, vec3(0.2126, 0.7152, 0.0722));
    let slope = clamp(vec2(dpdx(lum), dpdy(lum)) * side * 0.02 * (0.7 + l.x * 0.6), vec2(-3.0), vec2(3.0));
    let nrm = normalize(vec3(-slope, 1.0));
    let key = vec3(-0.498, -0.647, 0.577);
    let fill = vec3(0.6, 0.55, 0.58);
    let keyc = mix(a, vec3(1.0), 0.6) * (0.85 + l.w * 0.6);
    let fillc = mix(b, vec3(0.5), 0.3) * (0.35 + l.y * 0.25);
    // Lambert from each light, the flat face giving the picture back as it was drawn.
    let dif = keyc * max(dot(nrm, key), 0.0) / key.z + fillc * max(dot(nrm, fill), 0.0) / fill.z;
    let ao = 0.6 + 0.4 * smoothstep(0.0, 0.35, lum);
    var col = c0 * mix(vec3(1.0), dif / (1.2 + l.w * 0.6), 0.75) * ao;
    // Blinn-Phong highlights and a Schlick rim: only slopes catch them, the flat face stays as drawn.
    let nh = max(dot(nrm, vec3(-0.28, -0.364, 0.888)), 0.0);
    col += keyc * max(pow(nh, 60.0) - 0.0008, 0.0) * min(lum * 3.0, 1.0) * select(1.6, 3.2, HDR);
    let fres = pow(1.0 - nrm.z, 3.0);
    col += c * fres * (0.6 + l.x * 1.4) * min(lum * 4.0, 1.0);
    if HDR {
        return col + mix(a, c, 0.5) * exp(-dot(p, p) * 1.6) * l.w * 0.12;
    }
    // Shafts falling from above through haze, thick as the music is loud.
    let src = p - vec2(-0.35, -1.6);
    let shaft = noise(vec2(atan2(src.x, src.y) * 9.0, t * 0.15)) * noise(vec2(atan2(src.x, src.y) * 23.0 + 4.0, t * 0.1));
    let haze = exp(-length(src) * 0.9) * (0.02 + (l.x + l.y + l.z) * 0.04 + l.w * 0.05);
    col += keyc * haze * (0.4 + 2.2 * shaft * shaft) * (1.0 - min(lum, 1.0) * 0.5);
    // Bloom on the bright cores and a soft one off the middle on the beat.
    col += max(col - vec3(0.65), vec3(0.0)) * (0.6 + l.w * 0.6);
    return col + mix(a, c, 0.5) * exp(-dot(p, p) * 1.6) * l.w * 0.08;
}

fn scene(i: Out) -> vec4<f32> {
    let side = min(i.half.x, i.half.y);
    // The second colour's strength is how far down the box the picture's middle lies.
    let mid = max(i.stroke.a, 0.004);
    let two = i.stroke.rgb / mid;
    var p = (i.local - vec2(0.0, (mid * 2.0 - 1.0) * i.half.y)) / side;
    let kind = i.shape.w - 2.0;
    let n = select(u32(kind / 10.0), LOOK, LOOK != ANY_LOOK);
    let post = u32(kind) % 10u;
    let s = fract(kind);
    let t = i.shape.y;
    let l = unpack4x8unorm(i.raw);
    // The first colour's own strength is how far the whole picture has come in.
    let come = i.fill.a;
    let own = i.fill.rgb / max(come, 0.004);
    // Warps on the way in: a mirror, a slow ripple out from the middle, or a slow swirl.
    if post == 1u { p.x = abs(p.x); }
    if post == 2u { p *= 1.0 - 0.02 * sin(length(p) * 12.0 - t * 2.0); }
    if post == 3u {
        let tw = 0.4 * sin(t * 0.2) * (1.0 - length(p) * 0.5);
        p = mat2x2<f32>(cos(tw), sin(tw), -sin(tw), cos(tw)) * p;
    }
    // The camera drifts on a slow arc and leans in on the beat, never a jump.
    let sway = 0.05 * sin(t * 0.13 + s * TAU);
    p = mat2x2<f32>(cos(sway), sin(sway), -sin(sway), cos(sway)) * p * (1.0 - 0.03 * l.w);
    var col = look(n, p, t, s, l, own, two, i.fill2.rgb);
    col = lit(col, p, side, t, l, own, two, i.fill2.rgb);
    // Finishing: fine lines as on a screen, or a grain that moves.
    if post == 4u { col *= 0.85 + 0.15 * sin(i.local.y * 1.6); }
    if post == 5u { col += (hash(i.local + fract(t) * 91.0) - 0.5) * 0.05; }
    let edge = smoothstep(0.0, 1.0, (i.half.x - i.local.x) / max(i.shape.x, 0.001));
    if HDR {
        return vec4(max(col, vec3(0.0)), 1.0) * edge * come;
    }
    // Its colours a little deeper, then ACES's filmic curve so the brightest beats roll off, not clip.
    col = max(mix(vec3(dot(col, vec3(0.2126, 0.7152, 0.0722))), col, 1.15), vec3(0.0));
    col *= 0.95 + 0.3 * (l.x + l.y) * 0.5;
    col = clamp(col * (2.51 * col + 0.03) / (col * (2.43 * col + 0.59) + 0.14), vec3(0.0), vec3(1.0));
    // Triangle dither of one step in sRGB, so the dark gradients never band.
    let tri = hash(i.local + fract(t) * 37.0) + hash(i.local.yx + 17.0) - 1.0;
    col = pow(max(sqrt(col) + tri / 255.0, vec3(0.0)), vec3(2.0));
    // Light on what lies behind, not a picture in a box: where it is dark the ground shows through, only a
    // little dimmed so the light tells, and it thins away to nothing over its rounding, with no edge to see.
    let bright = max(col.r, max(col.g, col.b));
    let cover = clamp(bright * 1.4, 0.3, 0.92);
    return vec4(col, cover) * edge * come;
}

fn limb(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let off = p - a;
    let run = b - a;
    return length(off - run * clamp(dot(off, run) / dot(run, run), 0.0, 1.0));
}

// The nearer of two shapes, flowing into one another over `k` where they meet.
fn joined(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

fn head(p: vec2<f32>, c: vec2<f32>) -> f32 {
    let q = p - c;
    let r = vec2(0.37, 0.265);
    let t = vec2(q.x * 0.94 - q.y * 0.342, q.x * 0.342 + q.y * 0.94);
    return (length(t / r) - 1.0) * r.y;
}

// Two notes beamed, as one shape: leaning heads, stems and beam flow into each other with no seam, and
// being one shape it is covered once however clear its colour.
fn note(i: Out) -> vec4<f32> {
    let u = min(i.half.x, i.half.y);
    let p = i.local / u;
    let a = vec2(-0.56, 0.66);
    let b = vec2(0.46, 0.46);
    let sa = vec2(a.x + 0.3, -0.52);
    let sb = vec2(b.x + 0.3, -0.72);
    var d = joined(head(p, a), limb(p, vec2(sa.x, a.y - 0.08), sa) - 0.075, 0.07);
    d = min(d, joined(head(p, b), limb(p, vec2(sb.x, b.y - 0.08), sb) - 0.075, 0.07));
    d = joined(d, limb(p, sa + vec2(0.075, 0.0), sb - vec2(0.075, 0.0)) - 0.15, 0.05);
    return i.fill * clamp(0.5 - d * u, 0.0, 1.0);
}

// A soap bubble, whole: a film too thin to see face on that thickens to the eye toward its rim, the colours of
// its thickness running slowly in it, the window it mirrors curved high on its lit side and again, fainter and
// upside down, off its far wall. Its depth rides in the stroke's alpha, its lean in the arc, its age in the border.
fn bubble(i: Out) -> vec4<f32> {
    let p = i.local / i.half;
    let rr = length(p);
    let depth = i.stroke.a;
    let px = (1.0 + (1.0 - depth) * 4.0) / min(i.half.x, i.half.y);
    let inside = clamp((1.0 - rr) / px, 0.0, 1.0);
    if inside <= 0.0 {
        return vec4(0.0);
    }
    let z = sqrt(max(1.0 - rr * rr, 0.0));
    let slant = pow(1.0 - z, 2.2);
    let age = i.shape.y;
    let lean = (i.arc - vec2(0.5)) * 2.0;
    let flow = fbm(p * 1.6 + vec2(age * 0.013, -age * 0.009) + i.half * 0.37);
    let hue = (1.0 - z) * 1.4 + flow * 0.9 + p.y * 0.22;
    let sheen = 0.5 + 0.5 * cos(TAU * (hue + vec3(0.0, 0.33, 0.67)));
    var col = mix(sheen, i.fill.rgb, 0.3) * (0.03 + 0.6 * slant);
    var a = 0.012 + 0.34 * slant;
    let line = smoothstep(0.93, 0.99, rr);
    col += vec3(line * 0.3);
    a += line * 0.22;
    let l = normalize(vec2(-0.55, -0.78) - lean * 0.3);
    let side = vec2(-l.y, l.x);
    let toward = dot(p, l) / max(rr, 0.0001);
    // The window: a curved pane along the rim, split by its bar, with a small hard glint beside it.
    let band = smoothstep(0.52, 0.64, rr) * (1.0 - smoothstep(0.80, 0.88, rr));
    let across = dot(p, side);
    let bar = smoothstep(0.015, 0.05, abs(across + 0.06));
    let pane = smoothstep(0.80, 0.95, toward) * band * bar * 0.8;
    let g = p - l * 0.46 - side * 0.34;
    let glint = exp(-dot(g, g) * 240.0) * 0.9;
    let back = smoothstep(0.88, 0.98, -toward) * smoothstep(0.66, 0.76, rr) * (1.0 - smoothstep(0.84, 0.92, rr)) * 0.28;
    let shine = pane + glint + back;
    col += vec3(shine);
    a += shine * 0.9;
    // A little shade low inside, away from the light: what makes it a ball and not a ring.
    a += smoothstep(0.1, 1.0, dot(p, -l)) * (1.0 - slant) * 0.06;
    return vec4(col, min(a, 1.0)) * inside * (0.3 + 0.7 * depth);
}

// A triangle with rounded corners, as one shape: its corners ride in the three words a box has no use for.
fn wedge(i: Out) -> vec4<f32> {
    let a = (unpack2x16unorm(i.more.x) * 2.0 - 1.0) * i.half;
    let b = (unpack2x16unorm(i.more.y) * 2.0 - 1.0) * i.half;
    let c = (unpack2x16unorm(i.raw) * 2.0 - 1.0) * i.half;
    let e0 = b - a;
    let e1 = c - b;
    let e2 = a - c;
    let v0 = i.local - a;
    let v1 = i.local - b;
    let v2 = i.local - c;
    let p0 = v0 - e0 * clamp(dot(v0, e0) / dot(e0, e0), 0.0, 1.0);
    let p1 = v1 - e1 * clamp(dot(v1, e1) / dot(e1, e1), 0.0, 1.0);
    let p2 = v2 - e2 * clamp(dot(v2, e2) / dot(e2, e2), 0.0, 1.0);
    let s = sign(e0.x * e2.y - e0.y * e2.x);
    let d = min(
        min(vec2(dot(p0, p0), s * (v0.x * e0.y - v0.y * e0.x)), vec2(dot(p1, p1), s * (v1.x * e1.y - v1.y * e1.x))),
        vec2(dot(p2, p2), s * (v2.x * e2.y - v2.y * e2.x)),
    );
    let far = -sqrt(d.x) * sign(d.y) - i.shape.x;
    return i.fill * clamp(0.5 - far, 0.0, 1.0);
}

// A film of clear glass: hardly anything in its middle, a little more toward its edge where glass is seen
// through at a slant, and a rim that is lit where it faces the light or faces away from it and is nearly not
// there between, as a pane's edge catches a lamp.
fn film(i: Out) -> vec4<f32> {
    let d = rounded(i.local, i.half, i.shape.x);
    let q = abs(i.local) - i.half + i.shape.x;
    var n = select(vec2(0.0, 1.0), vec2(1.0, 0.0), q.x > q.y);
    if q.x > 0.0 && q.y > 0.0 {
        n = normalize(q);
    }
    n *= sign(i.local + vec2(0.0001));
    let lit = abs(dot(n, vec2(-0.5, -0.866)));
    let t = clamp(i.local.y / max(i.half.y, 1.0) * 0.5 + 0.5, 0.0, 1.0);
    // Flat clear glass: an even body, a hair of light under its upper edge, and one fine rim.
    let body = mix(i.fill, i.fill2, t);
    let rim = clamp(1.0 - abs(d + 0.7) / 0.7, 0.0, 1.0) * (0.2 + 0.8 * lit * lit * lit);
    let sheen = smoothstep(0.5, 0.0, t) * 0.03;
    return (body + i.stroke * (rim + sheen)) * clamp(0.5 - d, 0.0, 1.0);
}

// A box that comes in across its width, eased at both ends, its colour running top to foot.
fn seam(i: Out) -> vec4<f32> {
    let d = rounded(i.local, i.half, 0.0);
    let across = clamp(i.local.x / max(i.half.x, 1.0) * 0.5 + 0.5, 0.0, 1.0);
    let down = clamp(i.local.y / max(i.half.y, 1.0) * 0.5 + 0.5, 0.0, 1.0);
    return mix(i.fill, i.fill2, down) * smoothstep(0.0, 1.0, across) * clamp(0.5 - d, 0.0, 1.0);
}

// Four bars about one middle line, each within the last: a column of a wave. Half width `w`, heights `h`, at
// `p`; the outer in `base`, the others in the stroke, second fill and last colours at alpha `a`.
fn bars(i: Out, p: vec2<f32>, w: f32, h: vec4<f32>, a: f32, base: vec4<f32>) -> vec4<f32> {
    var c = base * clamp(0.5 - rounded(p, vec2(w, h.x), 0.0), 0.0, 1.0);
    let one = i.stroke * a * clamp(0.5 - rounded(p, vec2(w, h.y), 0.0), 0.0, 1.0);
    c = one + c * (1.0 - one.a);
    let mid = i.fill2 * a * clamp(0.5 - rounded(p, vec2(w, h.z), 0.0), 0.0, 1.0);
    c = mid + c * (1.0 - mid.a);
    let top = i.last * a * clamp(0.5 - rounded(p, vec2(w, h.w), 0.0), 0.0, 1.0);
    return top + c * (1.0 - top.a);
}

// A whole waveform as one shape: each pixel draws the bars of its column and the neighbour nearer it, as the
// columns drawn one by one would overlap there. The arc's number is the slot.
fn wave(i: Out) -> vec4<f32> {
    let at = (i.local.x + i.half.x) / places[i.raw * 2u].x;
    let c = i32(floor(at));
    let near = select(c - 1, c + 1, fract(at) >= 0.5);
    let under = column(i, min(c, near));
    let over = column(i, max(c, near));
    return over + under * (1.0 - over.a);
}

// Column `c` of a waveform: the bars of the entry it shows, faded before the middle; none past the ends.
fn column(i: Out, c: i32) -> vec4<f32> {
    let a = places[i.raw * 2u];
    let b = places[i.raw * 2u + 1u];
    let cols = round(i.half.x * 2.0 / a.x);
    let n = i32(a.z) + i32(floor(a.w + f32(c) * a.y));
    if c < 0 || f32(c) >= cols || n < 0 || f32(n) >= b.x {
        return vec4(0.0);
    }
    let row = i32(textureDimensions(waves).x);
    let e = textureLoad(waves, vec2(n % row, n / row), i32(i.raw), 0) * 255.0;
    let amp = e.x / 255.0 * i.half.y;
    let total = max(e.y + e.z + e.w, 1.0);
    let parts = min(sqrt(e.yzw / total), vec3(1.0)) * vec3(1.0, 0.8, 0.6) * b.y;
    let alpha = select(1.0, 144.0 / 255.0, f32(c) < cols * 0.5);
    let p = vec2(i.local.x + i.half.x - (f32(c) + 0.5) * a.x, i.local.y);
    return bars(i, p, a.x * 0.5, vec4(1.0, parts) * amp, alpha, i.fill * alpha);
}

// A stretch of soft light in haze from a to b, as wide as w.x and w.y from its axis at each end, lying at t.x
// to t.y of its beam's length: brightest on the axis and near the lens, gone at its edge and far end, and added.
fn beam(i: Out) -> vec4<f32> {
    let corner = -i.half;
    let a = unpack2x16float(i.more.x) + corner;
    let b = unpack2x16float(i.more.y) + corner;
    let w = unpack2x16float(i.raw);
    let code = u32(i.shape.y);
    let t = vec2(f32(code >> 10u), f32(code & 1023u)) / 1023.0;
    let run = b - a;
    let s = dot(i.local - a, run) / max(dot(run, run), 1e-3);
    let r = mix(w.x, w.y, clamp(s, 0.0, 1.0)) + 0.75;
    let off = length(i.local - a - run * s) / r;
    let along = mix(t.x, t.y, clamp(s, 0.0, 1.0));
    let across = pow(clamp(1.0 - off * off, 0.0, 1.0), 1.6) + exp(-off * off * 20.0) * 0.5;
    let fall = (1.0 - along) * (1.0 - along) * 0.85 + 0.15 * (1.0 - along) + exp(-along * 14.0) * 0.8;
    let k = across * fall * f32(s >= 0.0 && s < 1.0);
    // A grain under a level's step, so the long soft ramp shows no bands.
    let grain = (hash(floor(i.pos.xy)) - 0.5) / 255.0 * f32(k > 0.002);
    return vec4(max(i.fill.rgb * k + vec3(grain), vec3(0.0)), 0.0);
}

// A soft glow on the ellipse with axes u and v about c: a lens's bloom, or a pool of light lying on the floor in
// perspective, its heart as hard as the border says. Added to what lies behind.
fn halo(i: Out) -> vec4<f32> {
    let u = unpack2x16float(i.more.x);
    let v = unpack2x16float(i.more.y);
    let p = i.local + i.half - unpack2x16float(i.raw);
    let det = u.x * v.y - u.y * v.x;
    let q = vec2(p.x * v.y - p.y * v.x, u.x * p.y - u.y * p.x) / select(det, 1e-3, abs(det) < 1e-3);
    let d = dot(q, q);
    let heart = i.shape.y;
    let k = (exp(-d * 3.5) * (1.0 - heart) + exp(-d * 24.0) * heart * 2.0) * clamp((1.0 - d) * 4.0, 0.0, 1.0);
    let grain = (hash(floor(i.pos.xy)) - 0.5) / 255.0 * f32(k > 0.002);
    return vec4(max(i.fill.rgb * k + vec3(grain), vec3(0.0)), 0.0);
}

// Prepare's ground: a sky of stars, a sun cut by lines and a neon floor running to the horizon. `shape.y`
// counts beats and wraps at 64; the levels are bass, middle, top and the beat's hit.
fn vapor(i: Out) -> vec4<f32> {
    let l = unpack4x8unorm(i.raw);
    let t = i.shape.y;
    let p = i.local / i.half.y;
    let horizon = 0.62;
    let sky = i.fill.rgb / max(i.fill.a, 0.004);
    let sun = i.stroke.rgb / max(i.stroke.a, 0.004);
    let neon = i.fill2.rgb / max(i.fill2.a, 0.004);
    let up = smoothstep(horizon, horizon - 0.5, p.y);
    var col = mix(vec3(0.006, 0.004, 0.016), sky * 0.5, smoothstep(-1.0, horizon, p.y));
    // Stars drifting left, twinkling with the top end.
    let g = vec2(p.x * 13.0 + t * 0.25, p.y * 13.0);
    let id = floor(g);
    let h = hash(id);
    let f = fract(g) - 0.1 - vec2(hash(id + 1.3), hash(id + 5.1)) * 0.8;
    let twinkle = 0.5 + 0.5 * sin(t * TAU * 0.25 + h * TAU);
    col += vec3(0.85, 0.8, 1.0) * step(0.88, h) * exp(-dot(f, f) * 1400.0) * (0.2 + twinkle * 0.3 + l.z) * up;
    // The sun, its lower half cut by lines that slide down and widen with the bass.
    let sc = vec2(i.half.x / i.half.y * 0.42, horizon - 0.24);
    let rs = 0.4;
    let d = length(p - sc) - rs;
    let v = (p.y - sc.y + rs) / (2.0 * rs);
    let band = fract((p.y - sc.y) * 14.0 - t * 0.5);
    let gap = clamp((v - 0.45) * 1.2, 0.0, 0.75) * (0.5 + 0.5 * l.x);
    let aa = 14.0 / i.half.y;
    let cut = select(1.0, smoothstep(gap, gap + aa * 2.0, band), v > 0.45);
    let disc = clamp(0.5 - d * i.half.y, 0.0, 1.0) * cut * step(p.y, horizon);
    let face = mix(vec3(1.0, 0.78, 0.3), sun, smoothstep(0.1, 0.8, v));
    col = mix(col, face * (0.42 + 0.25 * l.x), disc);
    col += sun * exp(-max(d, 0.0) * 5.0) * (0.06 + 0.14 * l.x) * up;
    // The floor: lines across come on one a beat, lines along run to the horizon, both lit on the hit.
    let y = max(p.y - horizon, 0.002);
    let z = 0.3 / y;
    let fx = p.x * z;
    let fz = z + t;
    let wx = fwidth(fx);
    let wz = fwidth(fz);
    let lx = 1.0 - smoothstep(0.0, wx * 1.5, abs(fract(fx + 0.5) - 0.5));
    let lz = 1.0 - smoothstep(0.0, wz * 1.5, abs(fract(fz + 0.5) - 0.5));
    let far = clamp(1.6 - wz * 3.0, 0.0, 1.0);
    let lines = max(lx, lz) * far;
    let ground = step(horizon, p.y);
    col = mix(col, vec3(0.01, 0.004, 0.025), ground * 0.85);
    col += neon * lines * ground * (0.3 + 0.7 * l.w) * (0.6 + 0.4 * clamp(y * 3.0, 0.0, 1.0));
    col += mix(neon, sun, 0.5) * exp(-abs(p.y - horizon) * 30.0) * (0.25 + 0.4 * l.x);
    // A screen's fine lines, shimmering slowly.
    col *= 0.94 + 0.06 * sin(i.local.y * 1.7 + t * TAU * 0.125);
    return vec4(col, 1.0);
}

// The music's pictures alone, each look in a pipeline of its own when LOOK names it: a pixel of one look then
// costs what that look takes, not what the largest of them all would.
@fragment
fn fs_scene(i: Out) -> @location(0) vec4<f32> {
    return scene(i);
}

// Every other shape, without the pictures' weight.
@fragment
fn fs_shapes(i: Out) -> @location(0) vec4<f32> {
    if i.shape.w < -8.5 {
        return vapor(i);
    }
    if i.shape.w < -7.5 {
        return halo(i);
    }
    if i.shape.w < -6.5 {
        return beam(i);
    }
    if i.shape.w < -5.5 {
        return wave(i);
    }
    if i.shape.w < -4.5 {
        return seam(i);
    }
    if i.shape.w < -3.5 {
        return bubble(i);
    }
    if i.shape.w < -2.5 {
        return wedge(i);
    }
    if i.shape.w < -1.5 {
        return film(i);
    }
    if i.shape.w < -0.5 {
        return note(i);
    }
    return flat(i);
}

// The shapes nearly everything is made of, for a pipeline that knows no others: the fewer shapes a pipeline
// can draw, the less each of its pixels costs.
@fragment
fn fs_plain(i: Out) -> @location(0) vec4<f32> {
    if i.shape.w < -5.5 {
        return wave(i);
    }
    return flat(i);
}

// A rounded box, filled plainly or from one colour to another, with a border and maybe only an arc of it.
fn flat(i: Out) -> vec4<f32> {
    let d = rounded(i.local, i.half, i.shape.x);
    let soft = i.shape.z + 1.0;
    let outer = clamp(0.5 - d / soft, 0.0, 1.0);
    let inner = clamp(0.5 - d - i.shape.y, 0.0, 1.0);
    var t = clamp(i.local.y / max(i.half.y, 1.0) * 0.5 + 0.5, 0.0, 1.0);
    if i.shape.w > 0.5 {
        t = clamp(length(i.local) / max(i.half.x, 1.0), 0.0, 1.0);
    }
    let fill = mix(i.fill, i.fill2, t);
    var c = mix(i.stroke, fill, select(1.0, inner, i.shape.y > 0.0)) * outer;
    if i.arc.y > 0.0 {
        let a = fract(atan2(i.local.x, -i.local.y) / TAU - i.arc.x + 1.0);
        let edge = 1.0 / max(TAU * length(i.local), 1.0);
        c *= clamp((i.arc.y - a) / edge + 0.5, 0.0, 1.0);
    }
    return c;
}
