// Copied by rs-lazarus from its std/src/wgsl/classicBloom.wgsl into the RuneScape 2 (rev 732)
// client (built 2012-08-24), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

struct Params { dims:vec2f, threshold:f32, strength:f32, white:f32, reserved:f32, origin:vec2f };
@group(0) @binding(0) var<uniform> p:Params;
@group(0) @binding(1) var source:texture_2d<f32>;
@group(0) @binding(2) var glow:texture_2d<f32>;
@group(0) @binding(3) var linearFilter:sampler;
@vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4f{
 let pos=array<vec2f,3>(vec2f(-1,-1),vec2f(3,-1),vec2f(-1,3));return vec4f(pos[i],0,1);
}
fn halfDown(x:vec2f)->vec2f {
 let a=abs(x);
 var h=pack2x16float(a);let r=unpack2x16float(h);
 let low=(h&65535u)-select(0u,1u,r.x>a.x);
 let high=(h>>16u)-select(0u,1u,r.y>a.y);
 return sign(x)*unpack2x16float(low|(high<<16u));
}
fn rt(v:vec4f)->vec4f{return vec4f(halfDown(v.rg),halfDown(v.ba));}
@fragment fn downsample(@builtin(position) at:vec4f)->@location(0) vec4f{
 // Use the sampler's mirrored half to preserve OpenGL's bottom-up tap order.
 return rt(textureSampleLevel(source, linearFilter, vec2f(at.x / p.dims.x, -at.y / p.dims.y), 0));
}
@fragment fn bright(@builtin(position) at:vec4f)->@location(0) vec4f{
 let c=textureSampleLevel(source,linearFilter,at.xy/p.dims,0);return rt(select(vec4f(0),c,dot(c.rgb,vec3f(.2126,.7152,.0722))>=p.threshold));
}
const weights=array<f32,9>(0.091396265,0.088584304,0.08065692,0.068989515,0.055434637,0.04184426,0.029672023,0.019765828,0.012369139);
fn blur(at:vec2i,axis:vec2i)->vec4f{
 let hi=vec2i(textureDimensions(source))-vec2i(1);
 var v=textureLoad(source,at,0)*weights[0];
 for(var i=1;i<=8;i++){v=fma(textureLoad(source,clamp(at-i*axis,vec2i(0),hi),0),vec4f(weights[i]),v);v=fma(textureLoad(source,clamp(at+i*axis,vec2i(0),hi),0),vec4f(weights[i]),v);}
 return rt(v);
}
@fragment fn horizontal(@builtin(position) at:vec4f)->@location(0) vec4f{return blur(vec2i(at.xy),vec2i(1,0));}
@fragment fn vertical(@builtin(position) at:vec4f)->@location(0) vec4f{return blur(vec2i(at.xy),vec2i(0,1));}
@fragment fn composite(@builtin(position) at:vec4f)->@location(0) vec4f{
 let pos = at.xy - p.origin;
 let c=textureLoad(source,vec2i(pos),0);let b=textureSampleLevel(glow,linearFilter,pos/p.dims,0);
 let pre=.99*dot(c.rgb,vec3f(.2126,.7152,.0722))+.01; let post=pre*(1+pre/p.white)/(pre+1);
 return vec4f((c*(post/pre)+b*p.strength).rgb,1);
}
