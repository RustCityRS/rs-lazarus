// Copied by rs-lazarus from its std/src/gpu/WebGpuDrawableFactory.ts into the RuneScape 3 (rev 790)
// client (built 2013-12-16), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { JavaError, requireNonNull } from '../jvm';
import { type GL, GLCapabilities, type GLCapabilitiesChooser, GLContext, type GLDrawable, GLDrawableFactory, GLException, registerGLDrawableFactory } from './GlTypes';
import { toJoglView } from './GraphicsDriver';
import { CAPS_PROFILE_FORMAT, type CapsProfile, validateCapsProfile } from './CapsProfile';
import { GLX } from './GlEnums';
import GpuDevice from './GpuDevice';
import Presenter, { defaultSurface, presenterFor, type WebGpuSurface } from './Presenter';
import SurfaceTargets from './SurfaceTargets';
import WebGpuGL, { type WebGpuGLHost } from './WebGpuGL';

// The WebGPU platform behind the GL compatibility layer. Host code, not a Java port.
//
// WebGpuDrawableFactory registers with the GLDrawableFactory registry (registerWebGpuDrawableFactory).
// It follows the contracts in GlTypes.ts and behaves identically to NullGLDrawableFactory where client code observes it:
// - getGLDrawable(null, ...) throws IllegalArgumentException('Null target'); a target the surface resolver does not
//   understand throws IllegalArgumentException('GLDrawables not supported for objects of type ...'). Otherwise a new,
//   unrealized drawable holding capabilities.clone() (new GLCapabilities() for null).
// - makeCurrent: CONTEXT_CURRENT when already current; otherwise releases the current context, returns
//   CONTEXT_NOT_CURRENT for an unrealized drawable, a destroyed context or a surface with no size yet, and
//   CONTEXT_CURRENT_NEW the first time, CONTEXT_CURRENT afterwards. With no device (or a lost one) it throws a
//   JavaError (UnsatisfiedLinkError).
// - swapBuffers: ends the frame (resolve MSAA, copy back to front, blit front to the canvas, submit). The back buffer
//   is preserved. A lost device throws GLException.
// - setSwapInterval is recorded by the GL and does nothing.

export interface WebGpuFactoryOptions {
    // The device the drawables use; default GpuDevice.current() at the time a context is made current.
    readonly device?: GpuDevice | null;
    // Resolves a getGLDrawable target to a surface (default: defaultSurface in Presenter.ts).
    readonly resolveSurface?: (target: object) => WebGpuSurface | null;
    /** Page JOGL factory can transfer a drawable to the dedicated renderer before creating a local surface. */
    readonly workerDrawable?: (target: object, caps: GLCapabilities) => GLDrawable | null;
}

// The game queries the GL implementation. Native GL vendor strings would select
// workarounds for old OpenGL drivers even though WebGPU executes the draws.
export function webGpuCapsProfile(limits: GPUSupportedLimits): CapsProfile {
    // The indexed shader implements up to three fixed-function texture stages.
    const stages = Math.min(3, limits.maxSampledTexturesPerShaderStage, limits.maxSamplersPerShaderStage);
    return {
        format: CAPS_PROFILE_FORMAT,
        name: 'webgpu',
        strings: {
            [GLX.GL_VENDOR]: 'Lazarus',
            [GLX.GL_RENDERER]: 'WebGPU',
            [GLX.GL_VERSION]: '2.1.0 WebGPU',
            [GLX.GL_EXTENSIONS]:
                'GL_ARB_multitexture GL_ARB_texture_env_combine GL_ARB_vertex_buffer_object GL_ARB_multisample GL_ARB_texture_cube_map GL_ARB_vertex_program GL_EXT_texture3D GL_EXT_framebuffer_object GL_EXT_framebuffer_multisample GL_EXT_framebuffer_blit'
        },
        integers: {
            [GLX.GL_MAX_TEXTURE_SIZE]: [limits.maxTextureDimension2D],
            [GLX.GL_MAX_CUBE_MAP_TEXTURE_SIZE]: [limits.maxTextureDimension2D],
            [GLX.GL_MAX_3D_TEXTURE_SIZE]: [limits.maxTextureDimension3D],
            [GLX.GL_MAX_TEXTURE_UNITS]: [stages],
            [GLX.GL_MAX_TEXTURE_COORDS]: [stages],
            [GLX.GL_MAX_TEXTURE_IMAGE_UNITS]: [stages]
        },
        floats: {},
        missingEntryPoints: []
    };
}

// MSAA: WebGPU allows 1 or 4 samples. GLCapabilities with sample buffers and 2 or more samples get 4; anything else 1.
export function sampleCountFor(caps: GLCapabilities): number {
    return caps.getSampleBuffers() && caps.getNumSamples() >= 2 ? 4 : 1;
}

export class WebGpuDrawableFactory extends GLDrawableFactory {
    readonly profile: CapsProfile;
    private readonly options: WebGpuFactoryOptions;

    constructor(profile: CapsProfile, options: WebGpuFactoryOptions = {}) {
        super();
        validateCapsProfile(profile);
        this.profile = profile;
        this.options = options;
    }

    device(): GpuDevice | null {
        return this.options.device ?? GpuDevice.current();
    }

    // javax.media.opengl.GLDrawableFactory.getGLDrawable(Ljava/lang/Object;Ljavax/media/opengl/GLCapabilities;Ljavax/media/opengl/GLCapabilitiesChooser;)Ljavax/media/opengl/GLDrawable;
    getGLDrawable(target: object | null, capabilities: GLCapabilities | null, _chooser: GLCapabilitiesChooser | null): GLDrawable {
        if (target === null) {
            throw new Error('IllegalArgumentException: Null target');
        }
        const caps = capabilities === null ? new GLCapabilities() : capabilities.clone();
        const remote = this.options.workerDrawable?.(target, caps);
        if (remote) {
            return remote;
        }
        const surface = (this.options.resolveSurface ?? defaultSurface)(target);
        if (surface === null) {
            const type = (target as { constructor?: { name?: string } }).constructor?.name ?? typeof target;
            throw new Error('IllegalArgumentException: GLDrawables not supported for objects of type ' + type + ' (only Components are supported in this implementation)');
        }
        return new WebGpuDrawable(this, target, surface, caps);
    }
}

// Follows the GLDrawable contract in GlTypes.ts.
export class WebGpuDrawable implements GLDrawable {
    readonly factory: WebGpuDrawableFactory;
    readonly target: object;
    readonly surface: WebGpuSurface;
    readonly capabilities: GLCapabilities;
    readonly sampleCount: number;
    private realized = false;
    private surfaceTargets: SurfaceTargets | null = null;
    private worldDrawDepth = 0;
    private sceneTargets: SurfaceTargets | null = null;
    private presenter: Presenter | null = null;
    // Completed swaps (diagnostics).
    swaps = 0;

    constructor(factory: WebGpuDrawableFactory, target: object, surface: WebGpuSurface, capabilities: GLCapabilities) {
        this.factory = factory;
        this.target = target;
        this.surface = surface;
        this.capabilities = capabilities;
        this.sampleCount = sampleCountFor(capabilities);
    }

    isRealized(): boolean {
        return this.realized;
    }

    // The buffers of this drawable on `gpu`, sized to the surface now. Allocated on first use.
    targets(gpu: GpuDevice): SurfaceTargets {
        let t = this.surfaceTargets;
        if (t !== null && t === this.sceneTargets && t.gpu === gpu) {
            return t;
        }
        if (t === null || t.gpu !== gpu) {
            if (t !== null) {
                t.dispose();
                t.gpu.flushRetired();
            }
            t = new SurfaceTargets(gpu, this.sampleCount, this.capabilities.getAlphaBits());
            this.surfaceTargets = t;
            this.presenter = presenterFor(gpu, this.target, this.surface);
        }
        if (this.surface.sizeTargets) {
            this.surface.sizeTargets(t);
        } else {
            const width = this.surface.width();
            const height = this.surface.height();
            t.ensureSize(width, height, this.surface.logicalWidth?.() ?? width, this.surface.logicalHeight?.() ?? height);
        }
        if (this.worldDrawDepth !== 0) {
            this.sceneTargets = t;
        }
        return t;
    }

    // World traversal is synchronous and never resizes the canvas. A resize between
    // viewports, including one in the same browser task, is visible on the next draw.
    beginWorldDraw(): void {
        this.worldDrawDepth++;
    }

    endWorldDraw(): void {
        if (--this.worldDrawDepth === 0) {
            this.sceneTargets = null;
        }
    }

    // The drawable's buffers if a context has used them (tests read them back).
    currentTargets(): SurfaceTargets | null {
        return this.surfaceTargets;
    }

    currentPresenter(): Presenter | null {
        return this.presenter;
    }

    // javax.media.opengl.GLDrawable.createContext(Ljavax/media/opengl/GLContext;)Ljavax/media/opengl/GLContext;
    createContext(_shareWith: GLContext | null): GLContext {
        return new WebGpuContext(this, new WebGpuGL(this.factory.profile, this.capabilities.getDoubleBuffered()));
    }

    // Unrealizing unbinds the surface: the drawable's buffers are freed. The window's front buffer stays with the Presenter.
    setRealized(realized: boolean): void {
        this.realized = realized;
        this.surface.onRealized?.(realized);
        if (!realized) {
            this.sceneTargets = null;
            this.worldDrawDepth = 0;
        }
        if (!realized && this.surfaceTargets !== null) {
            const targets = this.surfaceTargets;
            targets.dispose();
            this.surfaceTargets = null;
            targets.gpu.flushRetired();
        }
    }

    // javax.media.opengl.GLDrawable.swapBuffers()V
    swapBuffers(): void {
        const t = this.surfaceTargets;
        const p = this.presenter;
        if (t === null || p === null) {
            return;
        } // no context has drawn into this drawable yet
        const gpu = t.gpu;
        if (gpu.lost) {
            throw new GLException('WebGPU device lost: ' + gpu.lostMessage);
        }
        const front = p.ensureFront(t.width, t.height);
        t.copyTo(front);
        p.present();
        gpu.submit();
        this.swaps++;
    }
}

// Follows the GLContext contract in GlTypes.ts.
export class WebGpuContext extends GLContext {
    readonly drawable: WebGpuDrawable;
    private readonly gl: WebGpuGL;
    private created = false;
    private destroyed = false;

    constructor(drawable: WebGpuDrawable, gl: WebGpuGL) {
        super();
        this.drawable = drawable;
        this.gl = gl;
    }

    // javax.media.opengl.GLContext.makeCurrent()I
    makeCurrent(): number {
        const current = GLContext.getCurrent();
        if (current === this) {
            return GLContext.CONTEXT_CURRENT;
        }
        if (current !== null) {
            current.release();
        }
        if (!this.drawable.isRealized() || this.destroyed) {
            return GLContext.CONTEXT_NOT_CURRENT;
        }
        const gpu = this.drawable.factory.device();
        if (gpu === null || gpu.lost) {
            throw new JavaError('UnsatisfiedLinkError: no WebGPU device' + (gpu === null ? '' : ' (lost: ' + gpu.lostMessage + ')'));
        }
        const width = this.drawable.surface.width();
        const height = this.drawable.surface.height();
        const logicalWidth = this.drawable.surface.logicalWidth ? this.drawable.surface.logicalWidth() : width;
        const logicalHeight = this.drawable.surface.logicalHeight ? this.drawable.surface.logicalHeight() : height;
        if (!(width > 0 && height > 0 && logicalWidth > 0 && logicalHeight > 0)) {
            return GLContext.CONTEXT_NOT_CURRENT;
        }
        const drawable = this.drawable;
        if (!this.created) {
            // GL: the viewport and scissor box start as the (logical) window size when the context is first made current.
            this.gl.state.initWindowRects(logicalWidth, logicalHeight);
            const host: WebGpuGLHost = {
                gpu,
                alphaBits: drawable.capabilities.getAlphaBits(),
                targets: () => drawable.targets(gpu),
                front: () => {
                    const targets = drawable.targets(gpu);
                    return requireNonNull(drawable.currentPresenter()).ensureFront(targets.width, targets.height);
                }
            };
            this.gl.attach(host);
            drawable.targets(gpu);
            void this.gl.prewarmIndexedPipelines(drawable.sampleCount);
        }
        const result = this.created ? GLContext.CONTEXT_CURRENT : GLContext.CONTEXT_CURRENT_NEW;
        this.created = true;
        WebGpuContext.setCurrent(this);
        return result;
    }

    // javax.media.opengl.GLContext.release()V
    release(): void {
        WebGpuContext.setCurrent(null);
    }

    // javax.media.opengl.GLContext.destroy()V
    destroy(): void {
        if (!this.destroyed) {
            this.gl.dispose();
        }
        this.destroyed = true;
    }

    private jogl: GL | null = null;

    // javax.media.opengl.GLContext.getGL()Ljavax/media/opengl/GL;
    getGL(): GL {
        return (this.jogl ??= toJoglView(this.gl));
    }

    // Host only: the driver object (the same object getGL() returns).
    driver(): WebGpuGL {
        return this.gl;
    }
}

// Registers the WebGPU platform with the GL factory registry when a device is available. Returns false, and
// registers nothing, without one: GLDrawableFactory.getFactory() then stays null so the client falls back to software.
export function registerWebGpuDrawableFactory(profile: CapsProfile, options: WebGpuFactoryOptions = {}): boolean {
    const device = options.device ?? GpuDevice.current();
    if (device === null) return false;
    registerGLDrawableFactory(() => new WebGpuDrawableFactory(profile, { ...options, device }));
    return true;
}
