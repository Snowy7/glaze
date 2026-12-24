//! Catalog preparation only. The desktop downloads reviewed WGSL, never arbitrary
//! code from a shader search. Preserve the original source and notices alongside it.
use anyhow::{Context, Result, ensure};
use naga::back::wgsl::{WriterFlags, write_string};
use naga::valid::{Capabilities, ValidationFlags, Validator};
use sha2::{Digest, Sha256};

/// Convert the reviewed single-pass Shadertoy original. Preserve the original and
/// notices. The hand-tuned variants in the catalog remain the published versions.
pub fn wgsl(original: &str) -> Result<String> {
    // Adaptation permission is specific to these reviewed bytes, never inferred
    // from a site-wide default or a licence string supplied by an unknown uploader.
    const SEASCAPE: &str = "54ef0258a8ee8ab8777d0d5bf5dfc77db04d382a1ea2ba4427046d78b97def46";
    ensure!(format!("{:x}", Sha256::digest(original.as_bytes())) == SEASCAPE,
        "This shader has no reviewed adaptation rights");
    let code = translate(original)?;
    Ok(format!("// Seascape by Alexander Alekseev (TDM)\n\
        // Adapted to Glaze. CC-BY-NC-SA-3.0 https://creativecommons.org/licenses/by-nc-sa/3.0/\n\
        // https://github.com/tdmaav/shadertoy/blob/master/Seascape.shader\n{code}"))
}

fn translate(original: &str) -> Result<String> {
    ensure!(!original.contains("iChannel"), "This shader needs extra textures or passes that Glaze cannot show");
    // The engine's stack converter uses a uniform block and a noise texture.
    // Standalone theme shaders instead take paper inputs and expose wallpaper().
    glaze_theme::stack::check::glsl(original).map_err(|e| anyhow::anyhow!("Glaze cannot read this shader. {}", e.message))?;
    let source = format!(r#"#version 450
vec3 iResolution;
float iTime;
vec4 iMouse;
int iFrame;
{original}
vec4 galleryDraw(vec2 pixel, vec2 size, vec2 pointer, float elapsed, uint frameCount) {{
    iResolution = vec3(size, 1.0);
    iTime = elapsed;
    iMouse = vec4(pointer.x, size.y - pointer.y, 0.0, 0.0);
    iFrame = int(frameCount);
    vec4 result = vec4(0.0);
    mainImage(result, vec2(pixel.x, size.y - pixel.y));
    return vec4(result.rgb, 1.0);
}}
void main() {{}}
"#);
    let options = naga::front::glsl::Options::from(naga::ShaderStage::Fragment);
    let mut module = naga::front::glsl::Frontend::default().parse(&options, &source)
        .context("This shader uses inputs Glaze cannot show")?;
    module.entry_points.clear();
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module)
        .context("Glaze cannot show this shader")?;
    let mut code = write_string(&module, &info, WriterFlags::empty()).context("Could not convert this shader to WGSL")?;
    code.push_str("\nfn wallpaper(frag: vec2f) -> vec4f {\n    return galleryDraw(frag, paper.resolution, paper.mouse, paper.time, paper.frame);\n}\n");
    let full = format!("{code}\n{}", include_str!("../../wallpaper/src/prelude.wgsl"));
    glaze_theme::stack::check::wgsl(&full, Some).map_err(|e| anyhow::anyhow!("Glaze cannot show the converted shader. {}", e.message))?;
    Ok(code)
}
