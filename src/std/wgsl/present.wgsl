// Copied by rs-lazarus from its std/src/wgsl/present.wgsl into the RuneScape 3 (rev 782) client
// (built 2013-10-17), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Presentation blit: copies the front texture (rgba8unorm, the last swapped frame) into the
// canvas texture at full physical device resolution. Uses exact 1:1 textureLoad when
// texSize == dstSize and area-anti-aliased sharp-bilinear upscaling when scaled (matching
// CanvasScaler's WGSL_SHARP so Fixed HD and HiDPI fractional scales stay razor sharp).

struct PresentUniforms {
    texSize: vec2f,
    dstSize: vec2f,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var srcSampler: sampler;
@group(0) @binding(2) var<uniform> u: PresentUniforms;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    var corners = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return vec4f(corners[i], 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    if (all(u.texSize == u.dstSize)) {
        let c = textureLoad(src, vec2i(pos.xy), 0);
        return vec4f(c.rgb, 1.0);
    }
    let uv = pos.xy / u.dstSize;
    let srcPixel = uv * u.texSize;
    let scale = max(u.dstSize / u.texSize, vec2f(1.0, 1.0));
    let pixelFloor = floor(srcPixel - 0.5);
    let frac = srcPixel - 0.5 - pixelFloor;
    let smoothFrac = clamp((frac - 0.5) * scale + 0.5, vec2f(0.0, 0.0), vec2f(1.0, 1.0));
    let sampleUv = (pixelFloor + 0.5 + smoothFrac) / u.texSize;
    let c = textureSampleLevel(src, srcSampler, sampleUv, 0.0);
    return vec4f(c.rgb, 1.0);
}
