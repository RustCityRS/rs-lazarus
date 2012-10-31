// Copied by rs-lazarus from its std/src/wgsl/depthRead.wgsl into the RuneScape 2 (rev 741) client
// (built 2012-10-31), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Diagnostic depth readback (tests only): depth24plus cannot be copied to a buffer, so a compute pass loads each
// texel (sample 0 of a multisampled buffer) and stores it as f32, top row first.

@group(0) @binding(0) var depthTex: texture_depth_2d;
@group(0) @binding(1) var<storage, read_write> outDepth: array<f32>;
@group(0) @binding(2) var<uniform> size: vec4u;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    outDepth[id.y * size.x + id.x] = textureLoad(depthTex, vec2i(id.xy), 0);
}
