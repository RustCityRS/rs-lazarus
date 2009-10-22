// Copied by rs-lazarus from its std/src/javax/media/opengl/GLCapabilitiesChooser.ts into the
// RuneScape 2 (rev 569) client (built 2009-10-22), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import type GLCapabilities from './GLCapabilities';

// javax.media.opengl.GLCapabilitiesChooser (shipped jogl.jar, JOGL 1.1.x). It appears in the signature of
// GLDrawableFactory.getGLDrawable; the gamepack always passes null, which lets the platform factory use
// its default chooser.
interface GLCapabilitiesChooser {
    // javax.media.opengl.GLCapabilitiesChooser.chooseCapabilities(Ljavax/media/opengl/GLCapabilities;[Ljavax/media/opengl/GLCapabilities;I)I
    chooseCapabilities(desired: GLCapabilities | null, available: (GLCapabilities | null)[] | null, windowSystemRecommendedChoice: number): number;
}

export type { GLCapabilitiesChooser, GLCapabilitiesChooser as default };
