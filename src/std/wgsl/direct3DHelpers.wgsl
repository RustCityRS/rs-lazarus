// Copied by rs-lazarus from its std/src/wgsl/direct3DHelpers.wgsl into the RuneScape 3 (rev 836)
// client (built 2015-02-11), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

fn d3dRcp(x: f32) -> f32 {
    if (x == 1.0) { return 1.0; }
    if (x == 0.0) { return 0x1.fffffep+127f; }
    return 1.0 / x;
}
fn d3dRsq(x: f32) -> f32 {
    let a = abs(x);
    if (a == 1.0) { return 1.0; }
    if (a == 0.0) { return 0x1.fffffep+127f; }
    return inverseSqrt(a);
}
fn d3dLog(x: f32) -> f32 {
    let a = abs(x);
    if (a == 0.0) { return -0x1.fffffep+127f; }
    return log2(a);
}
fn d3dLit(s: vec4f) -> vec4f {
    var r = vec4f(1.0, 0.0, 0.0, 1.0);
    if (s.x > 0.0) {
        r.y = s.x;
        if (s.y > 0.0) { r.z = pow(s.y, clamp(s.w, -127.9961, 127.9961)); }
    }
    return r;
}
fn d3dExpp(w: f32) -> vec4f {
    let f = floor(w);
    return vec4f(exp2(f), w - f, exp2(w), 1.0);
}
fn d3dLogp(w: f32) -> vec4f {
    let l = d3dLog(w);
    let e = floor(l);
    return vec4f(e, abs(w) / exp2(e), l, 1.0);
}
