// Copied by rs-lazarus from its std/src/wgsl/resolveVertex.wgsl into the RuneScape 2 (rev 624)
// client (built 2010-10-18), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

struct Resolve { map: vec4f }
@group(0) @binding(0) var<uniform> resolve: Resolve;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1);
}
