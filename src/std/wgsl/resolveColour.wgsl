// Copied by rs-lazarus from its std/src/wgsl/resolveColour.wgsl into the RuneScape 2 (rev 532)
// client (built 2009-02-20), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

@group(0) @binding(1) var samples: texture_multisampled_2d<f32>;
fn toLinear(c: vec3f) -> vec3f {
    let v = max(c, vec3f(0));
    return select(pow((v + 0.055) / 1.055, vec3f(2.4)), v / 12.92, v <= vec3f(0.04045));
}
fn fromLinear(l: vec3f) -> vec3f {
    return select(1.055 * pow(l, vec3f(1.0 / 2.4)) - 0.055, l * 12.92, l <= vec3f(0.0031308));
}
@fragment fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    // Source and destination both keep GL rows bottom-up: the source texel under this one's centre, scaled by map.xy
    // (1 when both images have the same scale) and offset by map.zw.
    let texel = vec2i(floor(position.xy * resolve.map.xy + resolve.map.zw));
    let count = i32(textureNumSamples(samples));
    var rgb = vec3f(0);
    var alpha = 0.0;
    for (var i = 0; i < count; i++) {
        let s = textureLoad(samples, texel, i);
        rgb += toLinear(s.rgb);
        alpha += s.a;
    }
    return vec4f(fromLinear(rgb / f32(count)), alpha / f32(count));
}
