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
}

@group(0) @binding(0) var<uniform> viewport: vec2<f32>;

const TAU: f32 = 6.2831853;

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
    let px = q.rect.xy + half + local;
    var o: Out;
    o.pos = vec4(px / viewport * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
    o.local = local;
    o.half = half;
    o.shape = vec4(min(q.shape.x, min(half.x, half.y)), q.shape.y, q.shape.z, q.shape.w);
    o.fill = linear(q.fill);
    o.stroke = linear(q.stroke);
    o.fill2 = select(o.fill, linear(q.fill2), q.fill2 != 0u);
    o.arc = unpack2x16unorm(q.arc);
    o.raw = q.arc;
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

fn tint(t: f32, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    let k = fract(t) * 3.0;
    return select(select(mix(c, a, k - 2.0), mix(b, c, k - 1.0), k < 2.0), mix(a, b, k), k < 1.0);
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

fn scene(i: Out) -> vec4<f32> {
    let side = min(i.half.x, i.half.y);
    var p = i.local / side;
    let kind = i.shape.w - 2.0;
    let n = u32(kind / 10.0);
    let post = u32(kind) % 10u;
    let s = fract(kind);
    let t = i.shape.y;
    let l = unpack4x8unorm(i.raw);
    // Warps on the way in: a mirror, a ripple out from the middle on the beat, or a slow swirl.
    if post == 1u { p.x = abs(p.x); }
    if post == 2u { p *= 1.0 - 0.08 * l.w * sin(length(p) * 12.0 - t * 4.0); }
    if post == 3u {
        let tw = 0.4 * sin(t * 0.2) * (1.0 - length(p) * 0.5);
        p = mat2x2<f32>(cos(tw), sin(tw), -sin(tw), cos(tw)) * p;
    }
    var col = look(n, p, t, s, l, i.fill.rgb, i.stroke.rgb, i.fill2.rgb);
    // Finishing: fine lines as on a screen, or a grain that moves.
    if post == 4u { col *= 0.85 + 0.15 * sin(i.local.y * 1.6); }
    if post == 5u { col += (hash(i.local + fract(t) * 91.0) - 0.5) * 0.05; }
    // Filmic roll-off so the brightest beats do not clip, and darker to the edges.
    col = col / (1.0 + col) * 1.35;
    col *= 1.0 - 0.35 * dot(p, p) * 0.5;
    let d = rounded(i.local, i.half, i.shape.x);
    let edge = clamp(0.5 - d, 0.0, 1.0);
    return vec4(max(col, vec3(0.0)), 1.0) * edge;
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    if i.shape.w > 1.5 {
        return scene(i);
    }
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
