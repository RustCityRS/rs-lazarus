// Copied by rs-lazarus from its std/src/wgsl/generateMipmap3d.wgsl into the RuneScape 2 (rev 616)
// client (built 2010-08-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

struct Slice { r: vec4f }
@group(0) @binding(0) var above: texture_3d<f32>;
@group(0) @binding(1) var linearSampler: sampler;
@group(0) @binding(2) var<uniform> slice: Slice;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1);
}
@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size = max(floor(vec2f(textureDimensions(above, 0).xy) * 0.5), vec2f(1));
    return textureSampleLevel(above, linearSampler, vec3f(position.xy / size, slice.r.x), 0);
}
