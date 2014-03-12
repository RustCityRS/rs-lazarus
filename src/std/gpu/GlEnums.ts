// Copied by rs-lazarus from its std/src/gpu/GlEnums.ts into the RuneScape 3 (rev 800) client (built
// 2014-03-12), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GL } from './GlTypes';

// GL enum values the WebGPU driver needs beyond GlTypes.ts.
// Host code, not a Java port: values are from the OpenGL 2.1 compatibility spec / glext.h. Everything the client itself
// passes is read from the GL object; this file adds the GL-legal neighbours the driver must recognise (initial
// values, query pnames, error-free alternatives it rejects on purpose) so that every literal has a name.
export const GLX = Object.freeze({
    ...GL,
    GL_POINTS: 0,
    GL_HALF_FLOAT: 0x140b,
    GL_LINE_STRIP: 3,
    GL_TRIANGLE_STRIP: 5,
    GL_ZERO: 0,
    GL_NONE: 0,
    GL_ONE_MINUS_SRC_COLOR: 769,
    GL_DST_ALPHA: 772,
    GL_ONE_MINUS_DST_ALPHA: 773,
    GL_ONE_MINUS_DST_COLOR: 775,
    GL_SRC_ALPHA_SATURATE: 776,

    GL_CONSTANT_COLOR: 0x8001,
    GL_ONE_MINUS_CONSTANT_COLOR: 0x8002,
    GL_CONSTANT_ALPHA: 0x8003,
    GL_ONE_MINUS_CONSTANT_ALPHA: 0x8004,
    GL_BLEND_COLOR: 0x8005,
    GL_DEPTH_RANGE: 0x0b70,
    GL_MODELVIEW_MATRIX: 0x0ba6,
    GL_STENCIL_BUFFER_BIT: 0x0400,
    GL_STENCIL_TEST: 0x0b90,
    GL_STENCIL_FUNC: 0x0b92,
    GL_STENCIL_VALUE_MASK: 0x0b93,
    GL_STENCIL_FAIL: 0x0b94,
    GL_STENCIL_PASS_DEPTH_FAIL: 0x0b95,
    GL_STENCIL_PASS_DEPTH_PASS: 0x0b96,
    GL_STENCIL_REF: 0x0b97,
    GL_STENCIL_BITS: 0x0d57,
    GL_KEEP: 0x1e00,
    GL_INCR: 0x1e02,
    GL_DECR: 0x1e03,
    GL_INVERT: 0x150a,
    GL_INCR_WRAP: 0x8507,
    GL_DECR_WRAP: 0x8508,

    GL_NEVER: 512,
    GL_LESS: 513,
    GL_EQUAL: 514,
    GL_NOTEQUAL: 517,
    GL_GEQUAL: 518,
    GL_ALWAYS: 519,

    GL_FRONT_AND_BACK: 1032,
    GL_CW: 2304,
    GL_VIEWPORT_BIT: 2048,
    GL_VIEWPORT: 2978,
    GL_MULTISAMPLE: 32925,
    GL_SAMPLE_ALPHA_TO_COVERAGE: 32926,
    GL_CCW: 2305,

    GL_POINT: 6912,
    GL_LINE: 6913,
    GL_FLAT: 7424,

    GL_EXP: 2048,
    GL_EXP2: 2049,
    GL_FOG_INDEX: 2913,

    GL_DONT_CARE: 4352,
    GL_NICEST: 4354,

    GL_SPECULAR: 4610,
    GL_SPOT_DIRECTION: 4612,
    GL_SPOT_EXPONENT: 4613,
    GL_SPOT_CUTOFF: 4614,
    GL_EMISSION: 5632,
    GL_SHININESS: 5633,

    GL_COMPILE_AND_EXECUTE: 4865,

    GL_DECAL: 8449,
    GL_ALPHA_SCALE: 3356,
    GL_OPERAND2_RGB: 34194,
    GL_OPERAND0_ALPHA: 34200,
    GL_OPERAND1_ALPHA: 34201,
    GL_OPERAND2_ALPHA: 34202,
    GL_DOT3_RGB: 34478,
    GL_DOT3_RGBA: 34479,

    GL_SPHERE_MAP: 9218,
    GL_REFLECTION_MAP: 34066,

    GL_NEAREST_MIPMAP_NEAREST: 9984,
    GL_LINEAR_MIPMAP_NEAREST: 9985,
    GL_NEAREST_MIPMAP_LINEAR: 9986,
    GL_CLAMP: 10496,
    GL_MIRRORED_REPEAT: 33648,

    GL_TEXTURE_HEIGHT: 4097,
    GL_TEXTURE_INTERNAL_FORMAT: 4099,
    GL_TEXTURE_BORDER: 4101,
    GL_RGB8: 32849,
    GL_RGBA8: 32856,
    GL_TEXTURE_DEPTH: 32881,
    GL_PROXY_TEXTURE_3D: 32880,
    GL_MAX_3D_TEXTURE_SIZE: 32883,
    GL_MAX_CUBE_MAP_TEXTURE_SIZE: 34076,

    GL_COMPRESSED_RGB_S3TC_DXT1_EXT: 0x83f0,
    GL_COMPRESSED_RGBA_S3TC_DXT1_EXT: 0x83f1,
    GL_COMPRESSED_RGBA_S3TC_DXT3_EXT: 0x83f2,
    GL_COMPRESSED_RGBA_S3TC_DXT5_EXT: 0x83f3,
    GL_NUM_COMPRESSED_TEXTURE_FORMATS: 0x86a2,
    GL_COMPRESSED_TEXTURE_FORMATS: 0x86a3,
    GL_TEXTURE_COMPRESSED: 0x86a1,
    GL_TEXTURE_COMPRESSED_IMAGE_SIZE: 0x86a0,
    GL_PACK_SKIP_IMAGES: 0x806b,
    GL_PACK_IMAGE_HEIGHT: 0x806c,
    GL_DOUBLE: 0x140a,
    GL_MAX_VERTEX_ATTRIBS: 0x8869,
    GL_DYNAMIC_DRAW: 35048,

    GL_POINT_FADE_THRESHOLD_SIZE: 33064,

    // GL errors (glGetError; not in the shipped interface, kept by the driver for tests and diagnostics)
    GL_NO_ERROR: 0,
    GL_INVALID_ENUM: 1280,
    GL_INVALID_VALUE: 1281,
    GL_INVALID_OPERATION: 1282,
    GL_STACK_OVERFLOW: 1283,
    GL_STACK_UNDERFLOW: 1284,
    GL_OUT_OF_MEMORY: 1285,

    // GL_EXT_framebuffer_object (and the read/draw targets of GL_EXT_framebuffer_blit)
    GL_FRAMEBUFFER_EXT: 36160,
    GL_READ_FRAMEBUFFER_EXT: 36008,
    GL_DRAW_FRAMEBUFFER_EXT: 36009,
    GL_RENDERBUFFER_EXT: 36161,
    GL_COLOR_ATTACHMENT0_EXT: 36064,
    GL_COLOR_ATTACHMENT15_EXT: 36079,
    GL_DEPTH_ATTACHMENT_EXT: 36096,
    GL_STENCIL_ATTACHMENT_EXT: 36128,
    GL_FRAMEBUFFER_COMPLETE_EXT: 36053,
    GL_FRAMEBUFFER_INCOMPLETE_ATTACHMENT_EXT: 36054,
    GL_FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT_EXT: 36055,
    GL_FRAMEBUFFER_INCOMPLETE_DIMENSIONS_EXT: 36057,
    GL_FRAMEBUFFER_INCOMPLETE_FORMATS_EXT: 36058,
    GL_FRAMEBUFFER_INCOMPLETE_DRAW_BUFFER_EXT: 36059,
    GL_FRAMEBUFFER_INCOMPLETE_READ_BUFFER_EXT: 36060,
    GL_FRAMEBUFFER_UNSUPPORTED_EXT: 36061,
    GL_FRAMEBUFFER_INCOMPLETE_MULTISAMPLE_EXT: 36182,
    GL_DEPTH_COMPONENT16: 33189,
    GL_DEPTH_COMPONENT24: 33190,
    GL_DEPTH_COMPONENT32: 33191,

    // GL_ARB_texture_float
    GL_RGBA32F_ARB: 34836,

    // GL_ARB_shader_objects / GL_ARB_fragment_shader / GL_ARB_vertex_shader
    GL_FRAGMENT_SHADER_ARB: 35632,
    GL_VERTEX_SHADER_ARB: 35633,
    GL_OBJECT_TYPE_ARB: 35662,
    GL_OBJECT_SUBTYPE_ARB: 35663,
    GL_OBJECT_DELETE_STATUS_ARB: 35712,
    GL_OBJECT_COMPILE_STATUS_ARB: 35713,
    GL_OBJECT_LINK_STATUS_ARB: 35714,
    GL_OBJECT_INFO_LOG_LENGTH_ARB: 35716,
    GL_VALIDATE_STATUS: 0x8b83,
    GL_ATTACHED_SHADERS: 0x8b85,
    GL_ACTIVE_UNIFORMS: 0x8b86,
    GL_ACTIVE_UNIFORM_MAX_LENGTH: 0x8b87,
    GL_SHADER_SOURCE_LENGTH: 0x8b88,
    GL_ACTIVE_ATTRIBUTES: 0x8b89,
    GL_ACTIVE_ATTRIBUTE_MAX_LENGTH: 0x8b8a,
    GL_PROGRAM_OBJECT_ARB: 35648,
    GL_SHADER_OBJECT_ARB: 35656
} as const);

// Thrown for any GL use outside the supported inventory: an enum value the client never passes, or a feature the
// WebGPU emulation does not implement. It is a plain Error, so a port slip surfaces at once instead of drawing
// something wrong. It is not a GLException: no client code catches it on purpose.
export class GlUnsupported extends Error {
    constructor(what: string) {
        super('WebGpuGL: ' + what);
        this.name = 'GlUnsupported';
    }
}

export const enum DriverBatch {
    H2 = 2,
    H3 = 3,
}

// Rendering entry points not implemented by the WebGPU GL driver.
export function notYet(batch: DriverBatch, what: string): GlUnsupported {
    return new GlUnsupported('H' + batch + ': ' + what + ' is not implemented in driver v1');
}
