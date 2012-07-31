// Copied by rs-lazarus from its std/src/wgsl/getTexImageBytes.wgsl into the RuneScape 2 (rev 728)
// client (built 2012-07-31), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

@group(0) @binding(0) var<storage, read> words: array<u32>;
fn byteAt(i: u32) -> f32 { return f32((words[i / 4u] >> ((i % 4u) * 8u)) & 255u) / 255.0; }
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32((i << 1u) & 2u) * 2.0 - 1.0, 1.0 - f32(i & 2u) * 2.0, 0, 1);
}
@fragment fn fragment(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let i = (u32(p.y) * 256u + u32(p.x)) * 3u;
    return vec4f(byteAt(i), byteAt(i + 1u), byteAt(i + 2u), 1);
}
