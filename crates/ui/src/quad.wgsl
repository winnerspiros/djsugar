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
    o.more = vec2(q.stroke, q.fill2);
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
    // Every picture breathes in on the beat, and draws back.
    p *= 1.0 - 0.035 * l.w;
    var col = look(n, p, t, s, l, i.fill.rgb, i.stroke.rgb, i.fill2.rgb);
    // A bloom off the middle on the beat, in the song's colours.
    col += mix(i.fill.rgb, i.fill2.rgb, 0.5) * exp(-dot(p, p) * 1.6) * l.w * 0.12;
    // Finishing: fine lines as on a screen, or a grain that moves.
    if post == 4u { col *= 0.85 + 0.15 * sin(i.local.y * 1.6); }
    if post == 5u { col += (hash(i.local + fract(t) * 91.0) - 0.5) * 0.05; }
    // Filmic roll-off so the brightest beats do not clip.
    col = max(col / (1.0 + col) * 1.35, vec3(0.0));
    // Light on what lies behind, not a picture in a box: where it is dark the ground shows through, only a
    // little dimmed so the light tells, and it thins away to nothing over its rounding, with no edge to see.
    let d = rounded(i.local, i.half, i.shape.x);
    let edge = smoothstep(0.0, 1.0, clamp(-d / max(i.shape.x, 1.0), 0.0, 1.0));
    let bright = max(col.r, max(col.g, col.b));
    let cover = clamp(0.22 + bright * 1.6, 0.0, 1.0);
    return vec4(col, cover) * edge;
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
    let depth = clamp(-d / max(min(i.half.x, i.half.y) * 0.55, 1.0), 0.0, 1.0);
    let body = mix(i.fill, i.fill2, t) * (1.0 + 1.6 * pow(1.0 - depth, 3.0));
    let rim = clamp(1.0 - abs(d + 0.9) / 0.9, 0.0, 1.0) * (0.14 + 0.86 * lit * lit * lit);
    // Glass has a thickness: under its upper edge the light it carries inside shows as a soft sheen, a second
    // fainter line of light lies a little way in from the rim, and its foot is a shade darker.
    let facing = max(dot(n, vec2(-0.3, -0.954)), 0.0);
    let sheen = pow(1.0 - depth, 2.0) * facing * 0.2 + smoothstep(0.5, 0.0, t) * 0.035;
    let inner = clamp(1.0 - abs(d + 3.4) / 1.6, 0.0, 1.0) * lit * 0.16;
    let foot = vec4(0.0, 0.0, 0.0, smoothstep(0.55, 1.0, t) * 0.07 * i.stroke.a);
    return (body + i.stroke * (rim + sheen + inner) + foot) * clamp(0.5 - d, 0.0, 1.0);
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    if i.shape.w > 1.5 {
        return scene(i);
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
