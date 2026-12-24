// Neuro Noise, from Paper Shaders by Paper (https://shaders.paper.design).
// Original: https://github.com/paper-design/shaders/blob/6a745ab08e96aadab785e52923bab84d41a5f9fe/packages/shaders/src/shaders/neuro-noise.ts
// Apache-2.0: https://www.apache.org/licenses/LICENSE-2.0 (full text and notice in themes/licenses/).
// Changes: WGSL port, framed by the height of the screen, colors and motion as settings.

// @param front color = #ffffff "Highlights"
// @param middle color = #47a6ff "Lines"
// @param back color = #000000 "Background"
// @param brightness float 0..1 = 0.05 "Brightness"
// @param contrast float 0..1 = 0.3 "Contrast"
// @param speed float 0..2 = 0.4 "Speed"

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

fn wallpaper(frag: vec2f) -> vec4f {
    let size = paper.resolution;
    var uv = 0.13 * 10.0 * (vec2f(frag.x, size.y - frag.y) - 0.5 * size) / size.y;
    let t = 0.5 * paper.time * params.speed;
    var bend = vec2f(0.0);
    var sum = vec2f(0.0);
    var scale = 8.0;
    for (var j = 0; j < 15; j++) {
        uv = rotate(uv, 1.0);
        bend = rotate(bend, 1.0);
        let layer = uv * scale + f32(j) + bend - t;
        bend += sin(layer);
        sum += (0.5 + 0.5 * cos(layer)) / scale;
        scale *= 1.2;
    }
    var noise = sum.x + sum.y;
    noise = min(1.4, pow((1.0 + params.brightness) * noise * noise, 0.7 + 6.0 * params.contrast));
    let front = mix(shown(params.middle), shown(params.front), smoothstep(0.7, 1.4, noise));
    return finish(front * noise + shown(params.back) * (1.0 - clamp(noise, 0.0, 1.0)), frag);
}
