// God Rays, from Paper Shaders by Paper (https://shaders.paper.design).
// Original: https://github.com/paper-design/shaders/blob/6a745ab08e96aadab785e52923bab84d41a5f9fe/packages/shaders/src/shaders/god-rays.ts
// Apache-2.0: https://www.apache.org/licenses/LICENSE-2.0 (full text and notice in themes/licenses/).
// Changes: WGSL port, the light sits at the top of a wide screen, a hash instead of the noise texture, colors and motion as settings.

// @param back color = #000000 "Background"
// @param bloom color = #0000ff "Bloom"
// @param first color = #a600ff "First ray"
// @param second color = #6200ff "Second ray"
// @param third color = #ffffff "Third ray"
// @param fourth color = #33fff5 "Fourth ray"
// @param strength float 0..1 = 0.8 "Strength"
// @param speed float 0..2 = 0.5 "Speed"

// Color settings arrive as light; Paper mixes the values a screen shows, and so does the engine.
fn shown(c: vec4f) -> vec3f {
    return select(1.055 * pow(c.rgb, vec3f(1.0 / 2.4)) - 0.055, c.rgb * 12.92, c.rgb <= vec3f(0.0031308));
}
fn finish(c: vec3f, frag: vec2f) -> vec4f {
    let dither = fract(sin(dot(0.014 * frag, vec2f(12.9898, 78.233))) * 43758.5453) - 0.5;
    return vec4f(clamp(c + dither / 256.0, vec3f(0.0), vec3f(1.0)), 1.0);
}
fn rotate(uv: vec2f, th: f32) -> vec2f {
    return vec2f(cos(th) * uv.x - sin(th) * uv.y, sin(th) * uv.x + cos(th) * uv.y);
}
fn hash21(at: vec2f) -> f32 {
    // Paper reads a 100 x 100 texture of random values; its own procedural hash does the same here.
    var p = fract((at - 100.0 * floor(at / 100.0)) * vec2f(0.3183099, 0.3678794)) + 0.1;
    p += dot(p, p + 19.19);
    return fract(p.x * p.y);
}
fn value_noise(st: vec2f) -> f32 {
    let i = floor(st);
    let f = fract(st);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash21(i), hash21(i + vec2f(1.0, 0.0)), u.x),
        mix(hash21(i + vec2f(0.0, 1.0)), hash21(i + vec2f(1.0, 1.0)), u.x), u.y);
}

const TAU = 6.28318530718;

fn hash11(at: f32) -> f32 {
    var p = fract(at * 0.3183099) + 0.1;
    p *= p + 19.19;
    return fract(p * p);
}

fn rays(uv: vec2f, r: f32, freq: f32, power: f32) -> f32 {
    let a = atan2(uv.y, uv.x);
    let left = pow(value_noise(vec2f(a * freq, r)), power);
    let right = pow(value_noise(vec2f(fract(a / TAU) * TAU * freq, r)), power);
    return mix(right, left, smoothstep(-0.15, 0.15, uv.x));
}

fn wallpaper(frag: vec2f) -> vec4f {
    let size = paper.resolution;
    // Paper's y points up, and its default puts the source above the picture.
    let uv = (vec2f(frag.x, size.y - frag.y) - vec2f(0.5, 1.05) * size) / size.y;
    let t = 0.2 * paper.time * params.speed;
    let radius = length(uv);
    let power = 4.0 - 3.0 * params.strength;
    let middle = pow(pow(0.4, 0.3) * (1.0 - smoothstep(0.04, 2.0, 3.0 * radius)), 5.0);
    let colors = array<vec3f, 4>(shown(params.first), shown(params.second), shown(params.third), shown(params.fourth));
    let alphas = array<f32, 4>(0.43, 0.94, 1.0, 1.0);
    let bloom = 0.4;
    var color = vec3f(0.0);
    var alpha = 0.0;
    for (var i = 0; i < 4; i++) {
        let n = f32(i);
        let turned = rotate(uv, n + 1.0);
        let r1 = radius * (1.0 + 0.4 * n) - 3.0 * t;
        let r2 = 0.5 * radius * 2.95 - 2.0 * t;
        let f = mix(1.0, 3.0 + 0.5 * n, hash11(n * 15.0)) * 1.8;
        var ray = rays(turned, r1, 5.0 * f, power) * rays(turned, r2, 4.0 * f, power);
        ray = clamp(ray + (1.0 + 4.0 * ray) * middle, 0.0, 1.0);
        let source_alpha = alphas[i] * ray;
        let source = colors[i] * source_alpha;
        color = mix(color + (1.0 - alpha) * source, color + source, bloom);
        alpha = mix(alpha + (1.0 - alpha) * source_alpha, alpha + source_alpha, bloom);
    }
    color = mix(color, color + alpha * shown(params.bloom), bloom);
    return finish(color + max(1.0 - alpha, 0.0) * shown(params.back), frag);
}
