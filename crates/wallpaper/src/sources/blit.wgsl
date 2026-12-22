// Draws a texture over the whole target. `scale`/`offset` map screen UV to
// texture UV (see fit_transform in blit.rs); outside the texture is black.

struct Blit {
    scale: vec2f,
    offset: vec2f,
    opacity: f32,
    // 1 to make the next smaller version of a texture that is clear in places.
    halve: f32,
    // Scalars, not a vec2f, as `Params` in blit.rs has them.
    _pad1: f32,
    _pad2: f32,
}

@group(0) @binding(0) var<uniform> blit: Blit;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct Out {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Out;
    out.pos = vec4f(p * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2f(p.x, 1.0 - p.y);
    return out;
}

// Four texels as one: what is clear has no say in the color, unless all of it is.
fn halved(at: vec2i) -> vec4f {
    let last = vec2i(textureDimensions(tex)) - 1;
    var seen = vec4f(0.0);
    var plain = vec3f(0.0);
    for (var i = 0; i < 4; i++) {
        let c = textureLoad(tex, min(at * 2 + vec2i(i & 1, i >> 1u), last), 0);
        seen += vec4f(c.rgb * c.a, c.a);
        plain += c.rgb * 0.25;
    }
    return vec4f(select(plain, seen.rgb / max(seen.a, 0.001), seen.a > 0.0), seen.a * 0.25);
}

@fragment
fn fs(in: Out) -> @location(0) vec4f {
    if blit.halve > 0.0 {
        return halved(vec2i(in.pos.xy));
    }
    let uv = in.uv * blit.scale + blit.offset;
    let inside = all(uv >= vec2f(0.0)) && all(uv <= vec2f(1.0));
    let color = textureSampleLevel(tex, samp, uv, 0.0).rgb;
    return vec4f(select(vec3f(0.0), color, inside), blit.opacity);
}
