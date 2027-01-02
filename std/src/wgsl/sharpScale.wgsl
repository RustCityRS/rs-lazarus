// Area-anti-aliased sharp-bilinear WGSL shader: bit-exact at integer scales (1x/2x/3x),
// uniform 1px bitmap font stroke thickness at fractional DPI / Auto Sizing scales.
// Each texel edge blends over half a destination pixel (EDGE_BLEND). A full pixel left small
// bitmap text (mouse-over text, tooltips) visibly soft at fractional fill scales such as 2.15x
// (765x503 fixed mode in a 1920x1080 window); half a pixel keeps strokes even and edges crisp.
struct Uniforms {
    texSize: vec2<f32>,
    dstSize: vec2<f32>,
};

const EDGE_BLEND: f32 = 0.5;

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
    let scale = max(u.dstSize / u.texSize, vec2<f32>(1.0, 1.0)) / EDGE_BLEND;
    let f = fract(p);
    let sharpF = clamp(f * scale, vec2<f32>(0.0), vec2<f32>(0.5))
               + clamp((f - vec2<f32>(1.0)) * scale + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(0.5));
    let uv = (floor(p) + sharpF) / u.texSize;
    return textureSample(uTex, uSampler, uv);
}
