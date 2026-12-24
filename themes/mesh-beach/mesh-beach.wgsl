// Mesh Gradient, from Paper Shaders by Paper (https://shaders.paper.design).
// Original: https://github.com/paper-design/shaders/blob/6a745ab08e96aadab785e52923bab84d41a5f9fe/packages/shaders/src/shaders/mesh-gradient.ts
// Apache-2.0: https://www.apache.org/licenses/LICENSE-2.0 (full text and notice in themes/licenses/).
// Changes: WGSL port, framed to cover a wide screen, four colors, no grain, colors and motion as settings.

// @param first color = #e0eaff "First color"
// @param second color = #241d9a "Second color"
// @param third color = #f75092 "Third color"
// @param fourth color = #9f50d3 "Fourth color"
// @param distortion float 0..1 = 0.8 "Distortion"
// @param swirl float 0..1 = 0.1 "Swirl"
// @param speed float 0..2 = 0.35 "Speed"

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

fn place(i: f32, t: f32) -> vec2f {
    let b = 0.6 + fract(i / 3.0) * 0.9;
    let c = 0.8 + fract((i + 1.0) / 4.0);
    return 0.5 + 0.5 * vec2f(sin(t * b + i * 0.37), cos(t * c + i * 0.555));
}

fn wallpaper(frag: vec2f) -> vec4f {
    let size = paper.resolution;
    var uv = (frag - 0.5 * size) / size + 0.5;
    let t = 0.5 * (paper.time * params.speed + 41.5);
    let radius = smoothstep(0.0, 1.0, length(uv - 0.5));
    let center = 1.0 - radius;
    for (var i = 1.0; i <= 2.0; i += 1.0) {
        let y = smoothstep(0.0, 1.0, uv.y);
        uv.x += params.distortion * center / i * sin(t + i * 0.4 * y) * cos(0.2 * t + i * 2.4 * y);
        uv.y += params.distortion * center / i * cos(t + i * 2.0 * smoothstep(0.0, 1.0, uv.x));
    }
    uv = rotate(uv - 0.5, -3.0 * params.swirl * radius) + 0.5;
    let colors = array<vec3f, 4>(shown(params.first), shown(params.second), shown(params.third), shown(params.fourth));
    var color = vec3f(0.0);
    var total = 0.0;
    for (var i = 0; i < 4; i++) {
        let weight = 1.0 / (pow(length(uv - place(f32(i), t)), 3.5) + 1e-3);
        color += colors[i] * weight;
        total += weight;
    }
    return finish(color / total, frag);
}
