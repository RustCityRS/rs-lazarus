// Copied by rs-lazarus from its std/src/gpu/GlTypes.ts into the RuneScape 2 (rev 744) client (built
// 2012-11-26), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The emulator's view of javax.media.opengl. These are the very classes the JOGL shims export, so the
// emulator, the 530 jar's JOGL calls and the jaggl/jagdx natives agree on GLContext.getCurrent(), the
// registered drawable factory and GLException.
export {
    GL,
    GLConstants,
    glMethods,
    type GLMethod,
    type GLbitfield,
    type GLboolean,
    type GLclampd,
    type GLclampf,
    type GLdouble,
    type GLenum,
    type GLfloat,
    type GLint,
    type GLintptrARB,
    type GLsizei,
    type GLsizeiptrARB,
    type GLubyte,
    type GLuint,
} from '../javax/media/opengl/GL';
export { GLCapabilities } from '../javax/media/opengl/GLCapabilities';
export type { GLCapabilitiesChooser } from '../javax/media/opengl/GLCapabilitiesChooser';
export { GLContext } from '../javax/media/opengl/GLContext';
export type { GLDrawable } from '../javax/media/opengl/GLDrawable';
export { GLDrawableFactory, registerGLDrawableFactory } from '../javax/media/opengl/GLDrawableFactory';
export { GLException } from '../javax/media/opengl/GLException';
