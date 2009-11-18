// Copied by rs-lazarus from its std/src/wgsl/spriteCapture.wgsl into the RuneScape 2 (rev 574)
// client (built 2009-11-18), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

struct Params { offset: vec2<i32>, mode: i32, flags: i32 }
@group(0) @binding(0) var screen: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var previous: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    var sourcePoint = vec2<i32>(pos.xy) + params.offset;
    if (params.mode <= -2) { sourcePoint.y = params.offset.y - i32(pos.y); }
    let value = textureLoad(screen, sourcePoint, 0);
    if (params.mode == -3) { return vec4<f32>(value.rgb * 0.5 + 0.499, 1.0); }
    let point = vec2<i32>(pos.xy);
    var rgb = vec3<f32>(0.0);
    var alpha = 1.0;
    if ((params.flags & 2) != 0) {
        let old = textureLoad(previous, vec2<i32>(point.x, i32(textureDimensions(previous).y) - 1 - point.y), 0);
        rgb = old.rgb;
        alpha = old.a;
    }
    if (params.mode < 0) { return vec4<f32>(value.rgb, 1.0); }
    switch (params.mode) {
        case 0: { alpha = value.r; }
        case 1: { alpha = value.g; }
        case 2: { alpha = value.b; }
        case 3: { alpha = select(0.0, 1.0, (params.flags & 1) != 0 || any(value != vec4<f32>(0.0))); }
        default: {}
    }
    return vec4<f32>(rgb, alpha);
}
