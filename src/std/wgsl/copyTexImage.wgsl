// Copied by rs-lazarus from its std/src/wgsl/copyTexImage.wgsl into the RuneScape 2 (rev 529)
// client (built 2009-01-22), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

struct Copy { src: vec4f, dst: vec4f, scale: vec4f, bias: vec4f }
@group(0) @binding(0) var<uniform> copy: Copy;
@group(0) @binding(1) var window: texture_2d<f32>;
@group(0) @binding(2) var linearSampler: sampler;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1);
}
// Map a destination texel to the normalized source rectangle used by both copy operations.
fn sampleSource(position: vec2f) -> vec4f {
    let local = (position - copy.dst.xy) / copy.dst.zw;
    return textureSampleLevel(window, linearSampler, copy.src.xy + local * copy.src.zw, 0);
}
// glCopyTexSubImage applies GL's pixel-transfer scale, bias and clamp.
@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    return clamp(sampleSource(position.xy) * copy.scale + copy.bias, vec4f(0), vec4f(1));
}
// Framebuffer blits and D3D9 StretchRect preserve the range of floating-point attachments.
@fragment fn blit(@builtin(position) position: vec4f) -> @location(0) vec4f {
    return sampleSource(position.xy);
}
