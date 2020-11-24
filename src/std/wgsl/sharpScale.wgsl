// Copied by rs-lazarus from its std/src/wgsl/sharpScale.wgsl into the Old School RuneScape (rev
// 193) client (built 2020-11-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Area-anti-aliased sharp-bilinear WGSL shader: bit-exact at integer scales (1x/2x/3x),
// uniform 1px bitmap font stroke thickness at fractional DPI / Auto Sizing scales.
struct Uniforms {
    texSize: vec2<f32>,
    dstSize: vec2<f32>,
};

@group(0) @binding(0) var uSampler: sampler;
@group(0) @binding(1) var uTex: texture_2d<f32>;
@group(0) @binding(2) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let p = positions[idx];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4<f32> {
    let p = in.uv * u.texSize;
    let scale = max(u.dstSize / u.texSize, vec2<f32>(1.0, 1.0));
    let f = fract(p);
    let sharpF = clamp(f * scale, vec2<f32>(0.0), vec2<f32>(0.5))
               + clamp((f - vec2<f32>(1.0)) * scale + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(0.5));
    let uv = (floor(p) + sharpF) / u.texSize;
    return textureSample(uTex, uSampler, uv);
}
