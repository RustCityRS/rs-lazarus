// Copied by rs-lazarus from its std/src/wgsl/immediate.wgsl into the RuneScape 3 (rev 789) client
// (built 2013-12-10), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

struct Varying {
    @builtin(position) pos: vec4f,
    @location(0) color: vec4f,
    @location(1) uv0: vec2f,
    @location(2) uv1: vec2f,
    @location(3) @interpolate(flat) uvBounds: vec4f,
    // The r texture coordinate of units 0 and 1 (3D and cube map textures).
    @location(4) uvR: vec2f
}

@vertex fn vertex(@location(0) pos: vec4f, @location(1) color: vec4f, @location(2) uv0: vec2f, @location(3) uv1: vec2f, @location(4) uvBounds: vec4f, @location(5) uvR: vec2f) -> Varying {
    return Varying(pos, color, uv0, uv1, uvBounds, uvR);
}

@vertex fn solidVertex(@location(0) pos: vec4f, @location(1) color: vec4f) -> Varying {
    return Varying(pos, color, vec2f(0), vec2f(0), vec4f(0), vec2f(0));
}

@fragment fn fragment(v: Varying) -> @location(0) vec4f {
    var outColor = v.color;
    /* @FRAGMENT_OPERATIONS */
    return outColor;
}
