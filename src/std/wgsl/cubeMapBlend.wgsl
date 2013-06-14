// Copied by rs-lazarus from its std/src/wgsl/cubeMapBlend.wgsl into the RuneScape 2 (rev 766)
// client (built 2013-06-14), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

@group(0) @binding(0) var<uniform> factor: f32;
@group(1) @binding(0) var first: texture_2d<f32>;
@group(1) @binding(1) var second: texture_2d<f32>;
@group(1) @binding(2) var linearSampler: sampler;
struct Vertex { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@vertex fn vertex(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(uv * vec2f(2,-2) + vec2f(-1,1), 0, 1), uv);
}
@fragment fn fragment(v: Vertex) -> @location(0) vec4f {
    return mix(textureSample(first, linearSampler, v.uv), textureSample(second, linearSampler, v.uv), factor);
}
