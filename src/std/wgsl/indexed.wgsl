// Copied by rs-lazarus from its std/src/wgsl/indexed.wgsl into the RuneScape 3 (rev 839) client
// (built 2015-03-10), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

struct Light {
    ambient: vec4f, diffuse: vec4f, position: vec4f, attenuation: vec4f
}

struct Uniforms {
    modelview: mat4x4f, projection: mat4x4f, normalMatrix: mat4x4f,
    textureMatrices: array<mat4x4f,3>, viewport: vec4f, currentColor: vec4f, currentNormal: vec4f,
    materialAmbient: vec4f, materialDiffuse: vec4f, emission: vec4f, sceneAmbient: vec4f,
    fogColor: vec4f, fogParams: vec4f, currentTex: array<vec4f,3>, planes: array<vec4f,12>,
    envColors: array<vec4f,3>,
    /* @UNIFORM_FIELDS */
}

@group(1) @binding(0) var<uniform> u: Uniforms;

// The matrices that change with every model, kept apart so a new model uploads only these. The
// `modelview` and `normalMatrix` of `Uniforms` keep their places but are not read.
struct Transform {
    modelview: mat4x4f, normalMatrix: mat4x4f,
}

@group(1) @binding(1) var<uniform> transforms: array<Transform, /* @TRANSFORM_COUNT */>;

// Native vertex fetch preserves finite texture coordinates alongside a NaN component.
fn vertexTexCoord(value: vec4f) -> vec4f {
    let magnitude = bitcast<vec4u>(value) & vec4u(0x7fffffffu);
    return select(value, vec4f(0), magnitude > vec4u(0x7f800000u));
}

struct Varying {
    @builtin(position) position: vec4f, @location(0) color: vec4f, @location(1) eyeZ: f32,
    /* @VARYINGS */
}

@vertex fn vertex(@builtin(instance_index) model: u32, /* @VERTEX_INPUTS */) -> Varying {
    let t = transforms[model];
    let pos = a0;
    let eye = t.modelview * pos;
    /* @CAMERA_TRANSFORM */
    let clip = u.projection * /* @VIEW_POSITION */;
    let normal = (t.normalMatrix * vec4f(/* @NORMAL_INPUT */.xyz,0)).xyz;
    var out: Varying;
    out.position = vec4f(clip.xy * u.viewport.xy + clip.w * u.viewport.zw, (/* @DEPTH_SIGN */clip.z + clip.w) * 0.5, clip.w);
    out.eyeZ = /* @VIEW_POSITION */.z;
    let primary = /* @COLOR_INPUT */;
    out.color = primary;
    /* @LIGHTING */
    /* @TEXGEN */
    return out;
}

@fragment fn fragment(v: Varying) -> @location(0) vec4f {
    var outColor = v.color;
    /* @FRAGMENT_OPERATIONS */
    /* @FOG */
    return outColor;
}
