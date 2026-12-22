
// How many pixels of the screen one unit of the scene covers.
fn fit() -> f32 {
    return max(paper.resolution.x / CANVAS.x, paper.resolution.y / CANVAS.y);
}

fn turned(v: vec2f, angle: f32) -> vec2f {
    let s = sin(angle);
    let c = cos(angle);
    return vec2f(v.x * c - v.y * s, v.x * s + v.y * c);
}

// A place in the scene as a place on a layer (0..1, top first), and back.
fn onto(p: vec2f, center: vec2f, size: vec2f, angle: f32) -> vec2f {
    let v = turned(p - center, -angle) / size;
    return vec2f(v.x, -v.y) + 0.5;
}
fn from_layer(uv: vec2f, center: vec2f, size: vec2f, angle: f32) -> vec2f {
    return turned(vec2f(uv.x - 0.5, 0.5 - uv.y) * size, angle) + center;
}

// 1 on a layer, 0 beside it, soft over one pixel at its edge.
fn cover(uv: vec2f, size: vec2f) -> f32 {
    let inside = (0.5 - abs(uv - 0.5)) * abs(size) * fit();
    return clamp(min(inside.x, inside.y) + 0.5, 0.0, 1.0);
}
fn within(uv: vec2f) -> f32 {
    return select(0.0, 1.0, all(uv >= vec2f(0.0)) && all(uv <= vec2f(1.0)));
}

// Which smaller version of a texture to read when `size` of the scene shows `texels` of it.
fn level(texels: vec2f, size: vec2f) -> f32 {
    let dense = texels / max(abs(size) * fit(), vec2f(1.0));
    return max(log2(max(dense.x, dense.y)), 0.0);
}

fn dice(p: vec2f) -> vec4f {
    var q = fract(vec4f(p.xyx, p.y) * vec4f(0.1031, 0.1030, 0.0973, 0.1099));
    q += dot(q, q.wzxy + 33.33);
    return fract((q.xxyz + q.yzzw) * q.zywx);
}
fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let low = mix(dice(i).x, dice(i + vec2f(1.0, 0.0)).x, u.x);
    let high = mix(dice(i + vec2f(0.0, 1.0)).x, dice(i + vec2f(1.0, 1.0)).x, u.x);
    return mix(low, high, u.y);
}
// The slope of small waves crossing each other.
fn ripples(p: vec2f, t: f32) -> vec2f {
    let a = vec2f(0.8, 0.6) * cos(dot(p, vec2f(0.8, 0.6)) * 6.0 + t);
    let b = vec2f(-0.5, 0.87) * cos(dot(p, vec2f(-0.5, 0.87)) * 7.7 + t * 1.3 + 1.7);
    let c = vec2f(0.26, -0.97) * cos(dot(p, vec2f(0.26, -0.97)) * 11.3 + t * 1.7 + 4.1);
    let d = vec2f(-0.94, -0.34) * cos(dot(p, vec2f(-0.94, -0.34)) * 13.9 + t * 0.9 + 2.9);
    return (a + b + c + d) * 0.4;
}
// Looks somewhere, holds still, then looks elsewhere.
fn glance(t: f32) -> vec2f {
    let i = floor(t);
    return mix(dice(vec2f(i, 3.0)).xy, dice(vec2f(i + 1.0, 3.0)).xy, smoothstep(0.85, 1.0, t - i)) - 0.5;
}

fn blend(mode: i32, a: vec3f, b: vec3f) -> vec3f {
    switch mode {
        case 1: { return min(a, b); }
        case 2: { return a * b; }
        case 3: { return 1.0 - min((1.0 - a) / max(b, vec3f(0.004)), vec3f(1.0)); }
        case 6: { return max(a, b); }
        case 7: { return 1.0 - (1.0 - a) * (1.0 - b); }
        case 8: { return min(a / max(1.0 - b, vec3f(0.004)), vec3f(1.0)); }
        case 9: { return a + b; }
        case 11: { return select(1.0 - 2.0 * (1.0 - a) * (1.0 - b), 2.0 * a * b, a < vec3f(0.5)); }
        case 12: { return (1.0 - 2.0 * b) * a * a + 2.0 * b * a; }
        case 13: { return select(1.0 - 2.0 * (1.0 - a) * (1.0 - b), 2.0 * a * b, b < vec3f(0.5)); }
        case 18: { return abs(a - b); }
        case 19: { return a + b - 2.0 * a * b; }
        case 20: { return max(a - b, vec3f(0.0)); }
        default: { return b; }
    }
}

