// Glass Tide. Glaze contributors, MIT. No textures or external inputs.
fn wallpaper(frag: vec2f) -> vec4f {
    let p = (frag - 0.5 * paper.resolution) / paper.resolution.y;
    let t = paper.time * 0.18;
    let x = p.x + 0.04 * sin(2.0 * p.y + t);
    let y = p.y + 0.12 * sin(2.9 * x - t * 0.7);
    var rgb = mix(vec3f(0.018, 0.044, 0.105), vec3f(0.07, 0.19, 0.26),
                  smoothstep(-0.8, 0.65, x - y * 0.4));

    // Each translucent fold has a narrow reflected edge, then a longer falloff.
    for (var i = 0; i < 7; i++) {
        let u = f32(i) / 6.0;
        let phase = 2.5 * x + t + u * 3.7;
        let line = 0.56 * u - 0.25 + 0.17 * sin(phase)
                 + 0.036 * sin(6.0 * x - 1.4 * t + 4.0 * u);
        let d = y - line;
        let rim = exp(-abs(d) * 290.0);
        let glow = exp(-abs(d) * 16.0);
        let ink = mix(vec3f(0.06, 0.94, 0.82), vec3f(0.62, 0.31, 1.0), u);
        let shade = 0.42 + 0.24 * cos(phase - 0.9);
        let surface = ink * shade * (0.15 + 0.85 * glow);
        rgb = mix(rgb, surface, 0.73 * smoothstep(-0.001, 0.001, d));
        rgb += ink * (0.13 * glow + 0.46 * rim) * shade;
    }
    return vec4f(rgb, 1.0);
}
