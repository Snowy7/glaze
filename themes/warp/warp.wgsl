// Warp, from Paper Shaders by Paper (https://shaders.paper.design).
// Original: https://github.com/paper-design/shaders/blob/6a745ab08e96aadab785e52923bab84d41a5f9fe/packages/shaders/src/shaders/warp.ts
// Apache-2.0: https://www.apache.org/licenses/LICENSE-2.0 (full text and notice in themes/licenses/).
// Changes: WGSL port, the checks shape, framed closer, a hash instead of the noise texture, colors and motion as settings.

// @param first color = #121212 "First color"
// @param second color = #9470ff "Second color"
// @param third color = #121212 "Third color"
// @param fourth color = #8838ff "Fourth color"
// @param distortion float 0..1 = 0.25 "Distortion"
// @param swirl float 0..1 = 0.8 "Swirl"
// @param speed float 0..2 = 0.6 "Speed"

// Color settings arrive as light; Paper mixes the values a screen shows, and so does the engine.
fn shown(c: vec4f) -> vec3f {
    return select(1.055 * pow(c.rgb, vec3f(1.0 / 2.4)) - 0.055, c.rgb * 12.92, c.rgb <= vec3f(0.0031308));
}
fn finish(c: vec3f, frag: vec2f) -> vec4f {
    let dither = fract(sin(dot(0.014 * frag, vec2f(12.9898, 78.233))) * 43758.5453) - 0.5;
    return vec4f(clamp(c + dither / 256.0, vec3f(0.0), vec3f(1.0)), 1.0);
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

fn wallpaper(frag: vec2f) -> vec4f {
    let size = paper.resolution;
    var uv = 0.5 * (vec2f(frag.x, size.y - frag.y) - 0.5 * size) / size.y * 6.0;
    let t = 0.0625 * (paper.time * params.speed + 118.0);
    let angle = value_noise(uv + t) * 6.28318530718;
    uv += 4.0 * params.distortion * value_noise(uv * 2.0 - t) * vec2f(cos(angle), sin(angle));
    for (var i = 1.0; i < 10.0; i += 1.0) {
        uv.x += params.swirl / i * cos(t + i * 1.5 * uv.y);
        uv.y += params.swirl / i * cos(t + i * uv.x);
    }
    let checks = uv * 0.85;
    let shape = 0.5 + 0.5 * sin(checks.x) * cos(checks.y) - 0.48 * sqrt(0.05);
    let mixer = clamp(shape, 0.0, 1.0) * 3.0;
    var color = shown(params.first);
    color = mix(color, shown(params.second), clamp(mixer, 0.0, 1.0));
    color = mix(color, shown(params.third), clamp(mixer - 1.0, 0.0, 1.0));
    color = mix(color, shown(params.fourth), clamp(mixer - 2.0, 0.0, 1.0));
    return finish(color, frag);
}
