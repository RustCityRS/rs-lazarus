// Copied by rs-lazarus from its std/src/wgsl/indexedLighting.wgsl into the RuneScape 3 (rev 843)
// client (built 2015-05-21), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

let ambient = /* @AMBIENT */;
let diffuse = /* @DIFFUSE */;
var color = u.emission.rgb + ambient.rgb * u.sceneAmbient.rgb;
for (var i=0u; i<8u; i++) {
    let l = u.lights[i];
    if (l.attenuation.w == 0.0) { continue; }
    var direction = l.position.xyz;
    var attenuation = 1.0;
    if (l.position.w != 0.0) {
        direction = direction / l.position.w - eye.xyz / eye.w;
        let d = length(direction);
        if (l.attenuation.w < 0.0 && d > -l.attenuation.w - 1.0) { continue; }
        attenuation = 1.0 / dot(l.attenuation.xyz, vec3f(1,d,d*d));
    }
    let nDotL = max(dot(normal, normalize(direction)), 0.0);
    color += attenuation * (l.ambient.rgb * ambient.rgb + l.diffuse.rgb * diffuse.rgb * nDotL);
}
out.color = saturate(vec4f(color,diffuse.a));
