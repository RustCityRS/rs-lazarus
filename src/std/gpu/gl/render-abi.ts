// Copied by rs-lazarus from its std/src/gpu/gl/render-abi.ts into the RuneScape 2 (rev 532) client
// (built 2009-02-20), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { glMethods } from '../GlTypes';

// The same wire names are built into the page and worker. JOGL supplies its own API table.
// jaggl's WebGpuGL extensions and host operations are listed by name so property mangling preserves them.
const extensions = [
    'glAttachObjectARB', 'glBindAttribLocation', 'glBindFramebufferEXT', 'glBindRenderbufferEXT',
    'glBlendColor', 'glBlendEquation', 'glBlendFuncSeparate', 'glBlitFramebufferEXT', 'glBufferDataARBBytes',
    'glBufferSubDataARBBytes', 'glCheckFramebufferStatusEXT', 'glColorMask', 'glCompileShaderARB',
    'glCompressedTexImage2Dub', 'glCopyTexImage2D', 'glCopyTexSubImage2D', 'glCopyTexSubImage3D',
    'glCreateProgramObjectARB', 'glCreateShaderObjectARB', 'glDeleteFramebuffersEXT', 'glDeleteObjectARB',
    'glDeleteProgramsARB', 'glDeleteRenderbuffersEXT', 'glDepthRange', 'glDetachObjectARB', 'glDrawArrays',
    'glFramebufferRenderbufferEXT', 'glFramebufferTexture2DEXT', 'glFramebufferTexture3DEXT',
    'glGenFramebuffersEXT', 'glGenRenderbuffersEXT', 'glGenerateMipmapEXT', 'glGetAttribLocation', 'glGetError',
    'glGetInfoLogARB', 'glGetObjectParameterivARB', 'glGetTexImage', 'glGetUniformLocationARB',
    'glLinkProgramARB', 'glLineWidth', 'glMaterialfv', 'glMultMatrixf', 'glMultiTexCoord2i', 'glMultiTexCoord3f', 'glMultiTexCoord3i', 'glNormal3f',
    'glPixelTransferf', 'glPointSize', 'glReadPixels', 'glReadPixelsi', 'glReadPixelsub', 'glRenderbufferStorageEXT',
    'glRenderbufferStorageMultisampleEXT', 'glShaderSourceARB', 'glShaderSourceRawARB', 'glStencilFunc',
    'glStencilOp', 'glTexCoord2i', 'glTexCoord3f', 'glTexCoord3i', 'glTexSubImage2D', 'glTexSubImage3D', 'glUniform1fARB',
    'glUniform1iARB', 'glUniform2fARB', 'glUniform3fARB', 'glUniform4fARB', 'glUniformMatrix2fvARB',
    'glUniformMatrix3fvARB', 'glUniformMatrix4fvARB', 'glUniformfv', 'glUseProgramObjectARB', 'glVertex2i',
    'glVertex3f', 'glVertexAttribPointer', 'beginBloomCapture', 'resolveBloomCapture', 'releaseBloom',
    'blendCubeMaps', 'captureSpriteRegion', 'markRectangleTexture', 'supersampleRenderTarget',
    'setVertexAttribArray', 'validShaderObject', 'texLevelParameter',
] as const;

export const enum GlControl {
    CreateContext = 4, MakeCurrent, Release, Destroy, Realize, Present, DropDrawable,
    UpdateStorage, DropStorage, BeginWorld, EndWorld, GenSingleBuffer
}

export interface GlOp {
    readonly code: number;
    readonly name: string;
    /** GL queries, generated names and readbacks return before the Java call resumes. */
    readonly sync: boolean;
}

export const FIRST_GL = 16;
export const glOps: readonly GlOp[] = [...new Set<string>([...glMethods.map(([name]) => name), ...extensions])].map((name, i) => ({
    code: FIRST_GL + i, name,
    sync: /^(glGet|glGen(?!erate)|glCreate|glCheck|glReadPixels)/.test(name) ||
        name === 'isExtensionAvailable' || name === 'validShaderObject' || name === 'texLevelParameter',
}));

/** The driver surface jaggl uses in addition to the JOGL interface. */
export type OpenGlDriver = import('../GraphicsDriver').default & Pick<import('../WebGpuGL').default,
    typeof extensions[number] | 'glTexCoord2f' | 'glMultiTexCoord2f'>;
