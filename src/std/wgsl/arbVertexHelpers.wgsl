// Copied by rs-lazarus from its std/src/wgsl/arbVertexHelpers.wgsl into the RuneScape 2 (rev 510)
// client (built 2008-09-17), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

fn arbRcp(x: f32) -> f32 {
    if (x == 1.0) { return 1.0; }
    if (x == 0.0) { return 0x1.fffffep+127f; }
    return 1.0 / x;
}
fn arbRsq(x: f32) -> f32 {
    let a = abs(x);
    if (a == 0.0) { return 0x1.fffffep+127f; }
    return inverseSqrt(a);
}
fn arbLg2(x: f32) -> f32 {
    let a = abs(x);
    if (a == 0.0) { return -0x1.fffffep+127f; }
    return log2(a);
}
fn arbLit(s: vec4f) -> vec4f {
    var r = vec4f(1.0, 0.0, 0.0, 1.0);
    if (s.x > 0.0) {
        r.y = s.x;
        r.z = pow(max(s.y, 0.0), clamp(s.w, -128.0, 128.0));
    }
    return r;
}
fn arbExp(x: f32) -> vec4f {
    let f = floor(x);
    return vec4f(exp2(f), x - f, exp2(x), 1.0);
}
fn arbLog(x: f32) -> vec4f {
    let l = arbLg2(x);
    let e = floor(l);
    return vec4f(e, abs(x) / exp2(e), l, 1.0);
}
