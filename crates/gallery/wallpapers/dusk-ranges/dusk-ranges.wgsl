// Dusk Ranges. Glaze contributors, MIT. No textures or external inputs.
fn ridge(x: f32) -> f32 {
    return 0.048 * sin(5.0 * x) + 0.029 * sin(11.0 * x + 1.4)
         + 0.017 * sin(23.0 * x) + 0.008 * sin(53.0 * x + 0.5)
         + 0.003 * sin(127.0 * x) + 0.001 * sin(281.0 * x);
}

fn wallpaper(frag: vec2f) -> vec4f {
    let p = (frag - paper.resolution * 0.5) / paper.resolution.y;
    let t = paper.time * 0.012;
    let sun = vec2f(0.24, -0.115 + 0.025 * sin(t));
    let r = length(p - sun);
    let top = vec3f(0.145, 0.126, 0.315);
    let haze = vec3f(0.99, 0.52, 0.36);
    var sky = mix(top, haze, smoothstep(-0.59, 0.11, p.y));
    sky += vec3f(0.31, 0.17, 0.05) * exp(-r * 5.0);
    sky = mix(sky, vec3f(1.0, 0.92, 0.68), 1.0 - smoothstep(0.067, 0.069, r));

    // Thin cirrus drifts past the disk above six layers of fading foothills.
    let wisp = p.y + 0.145 + 0.014 * sin(3.3 * p.x - t) + 0.005 * sin(13.0 * p.x - 4.0 * t);
    let cloud = 0.5 + 0.5 * sin(4.0 * p.x - 1.7 * t);
    sky = mix(sky, vec3f(0.99, 0.77, 0.64), 0.48 * exp(-abs(wisp) * 66.0) * cloud);
    for (var i = 0; i < 6; i++) {
        let k = f32(i);
        let x = p.x * (1.3 - 0.09 * k) + 7.3 * k + 0.045 * sin(t * (1.0 + k));
        let h = p.y - (0.01 + 0.069 * k + ridge(x));
        let ink = mix(vec3f(0.65, 0.295, 0.35), vec3f(0.045, 0.055, 0.135), sqrt(k * 0.2));
        let mist = 0.30 * (1.0 - k * 0.2) * smoothstep(0.0, 0.13, h);
        sky = mix(sky, mix(ink, haze, mist), smoothstep(-0.001, 0.001, h));
    }
    return vec4f(sky, 1.0);
}
