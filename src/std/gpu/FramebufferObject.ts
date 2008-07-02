// Copied by rs-lazarus from its std/src/gpu/FramebufferObject.ts into the RuneScape 2 (rev 503)
// client (built 2008-07-02), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { GLX as E, GlUnsupported } from './GlEnums';
import type { AttachmentRegion } from './FramebufferCopy';
import { type default as GpuDevice, COLOR_FORMAT, DEPTH_FORMAT } from './GpuDevice';
import SurfaceTargets from './SurfaceTargets';
import type { TextureObject } from './TextureObject';

// GL_EXT_framebuffer_object: framebuffer and renderbuffer objects. Host code, not a Java port.
//
// A framebuffer object draws into the texture level or renderbuffer at the colour attachment its draw buffer names,
// with its depth attachment (or a scratch depth buffer). It hands the renderers a SurfaceTargets over those
// attachments, which keeps GL rows bottom-up (as the texture is later sampled) where the window keeps them top-down.

export class RenderbufferObject {
    readonly name: number;
    internalFormat = 0;
    width = 0;
    height = 0;
    // GL_EXT_framebuffer_multisample: 1, or 4 for any multisample request (WebGPU's one multisample count, as the
    // window's 2x and 4x anti-aliasing).
    samples = 1;
    gpu: GPUTexture | null = null;

    constructor(name: number) {
        this.name = name;
    }

    static isDepthFormat(internalFormat: number): boolean {
        return internalFormat === E.GL_DEPTH_COMPONENT || internalFormat === E.GL_DEPTH_COMPONENT16 || internalFormat === E.GL_DEPTH_COMPONENT24 || internalFormat === E.GL_DEPTH_COMPONENT32;
    }

    // glRenderbufferStorageEXT / glRenderbufferStorageMultisampleEXT: (re)allocates the storage, contents undefined.
    // `scaleX`/`scaleY` (rs-lazarus supersampling): the storage is that many times the GL size.
    storage(gpu: GpuDevice, internalFormat: number, width: number, height: number, samples = 0, scaleX = 1, scaleY = 1): void {
        if (!RenderbufferObject.isDepthFormat(internalFormat) && RenderbufferObject.colorFormat(internalFormat) === null) {
            throw new GlUnsupported('renderbuffer internal format ' + internalFormat);
        }
        this.internalFormat = internalFormat;
        this.width = width;
        this.height = height;
        this.samples = samples > 1 ? 4 : 1;
        this.allocate(gpu, Math.max(1, Math.round(width * scaleX)), Math.max(1, Math.round(height * scaleY)));
    }

    private static colorFormat(internalFormat: number): GPUTextureFormat | null {
        if (internalFormat === E.GL_RGBA16F || internalFormat === E.GL_RGBA32F_ARB) {
            return 'rgba16float';
        }
        if (internalFormat === E.GL_RGBA || internalFormat === E.GL_RGBA8 || internalFormat === E.GL_RGB || internalFormat === E.GL_RGB8) {
            return COLOR_FORMAT;
        }
        return null;
    }

    /** Reallocates the storage at `width` x `height` texels (a depth buffer following its colour buffer's scale). */
    matchStorage(gpu: GpuDevice, width: number, height: number): void {
        if (this.gpu !== null && this.gpu.width === width && this.gpu.height === height) {
            return;
        }
        this.allocate(gpu, width, height);
    }

    private allocate(gpu: GpuDevice, storageWidth: number, storageHeight: number): void {
        if (this.gpu !== null) {
            gpu.retire(this.gpu);
        }
        const format = RenderbufferObject.isDepthFormat(this.internalFormat) ? DEPTH_FORMAT : RenderbufferObject.colorFormat(this.internalFormat)!;
        this.gpu =
            this.width > 0 && this.height > 0
                ? gpu.device.createTexture({
                    label: 'gl-renderbuffer-' + this.name,
                    size: { width: storageWidth, height: storageHeight },
                    format,
                    sampleCount: this.samples,
                    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_SRC | GPUTextureUsage.COPY_DST
                })
                : null;
    }

    destroy(gpu: GpuDevice | null): void {
        if (this.gpu !== null) {
            gpu?.retire(this.gpu);
        }
        this.gpu = null;
    }
}

export type Attachment = { readonly texture: TextureObject; readonly face: number; readonly level: number } | { readonly renderbuffer: RenderbufferObject };

/** GL_EXT_framebuffer_object attachments follow storage redefinitions, including those made through another FBO. */
function sameStorage(attachment: Attachment | null, storage: GPUTexture | null): boolean {
    if (attachment === null) return true;
    if ('renderbuffer' in attachment) return attachment.renderbuffer.gpu === storage;
    const texture = attachment.texture;
    return storage !== null && texture.gpu === storage && texture.gpuVersion === texture.version;
}

/** An attachment's GPU texture, a single-level view of it, its GL size and its storage size (larger when supersampled). */
interface Resolved {
    readonly texture: GPUTexture;
    readonly view: GPUTextureView;
    readonly width: number;
    readonly height: number;
    readonly storageWidth: number;
    readonly storageHeight: number;
}

export class FramebufferObject {
    /** GL texture row zero is the bottom edge. D3D render targets store row zero at the top. */
    bottomUp = true;
    readonly name: number;
    readonly color: (Attachment | null)[] = new Array<Attachment | null>(16).fill(null);
    depth: Attachment | null = null;
    drawBuffer: number = E.GL_COLOR_ATTACHMENT0_EXT;
    readBuffer: number = E.GL_COLOR_ATTACHMENT0_EXT;
    private targets: SurfaceTargets | null = null;
    private targetColor: GPUTextureView | null = null;
    private targetDepth: GPUTextureView | null = null;
    private drawEpoch = -1;
    private lastColor: Attachment | null = null;
    private lastDepth: Attachment | null = null;
    private colorStorage: GPUTexture | null = null;
    private depthStorage: GPUTexture | null = null;
    private scratchColor: GPUTexture | null = null;
    private readonly views = new WeakMap<GPUTexture, Map<string, GPUTextureView>>();

    constructor(name: number) {
        this.name = name;
    }

    static attachmentIndex(attachment: number): number {
        return attachment >= E.GL_COLOR_ATTACHMENT0_EXT && attachment <= E.GL_COLOR_ATTACHMENT15_EXT ? attachment - E.GL_COLOR_ATTACHMENT0_EXT : -1;
    }

    private view(texture: GPUTexture, level: number, layer: number): GPUTextureView {
        let byLevel = this.views.get(texture);
        if (!byLevel) {
            this.views.set(texture, (byLevel = new Map()));
        }
        const key = level + ':' + layer;
        let view = byLevel.get(key);
        if (!view) {
            view = texture.createView({ dimension: '2d', baseMipLevel: level, mipLevelCount: 1, baseArrayLayer: layer, arrayLayerCount: 1 });
            byLevel.set(key, view);
        }
        return view;
    }

    private resolve(gpu: GpuDevice, attachment: Attachment): Resolved | null {
        if ('renderbuffer' in attachment) {
            const rb = attachment.renderbuffer;
            if (rb.gpu === null) {
                return null;
            }
            return { texture: rb.gpu, view: this.view(rb.gpu, 0, 0), width: rb.width, height: rb.height, storageWidth: rb.gpu.width, storageHeight: rb.gpu.height };
        }
        const { texture, face, level } = attachment;
        const image = texture.images[face]?.get(level);
        if (image === undefined || image.width === 0 || image.height === 0) {
            return null;
        }
        texture.renderAttachment = true;
        const gpuTexture = texture.realize(gpu, true);
        return {
            texture: gpuTexture,
            view: this.view(gpuTexture, level, face),
            width: image.width,
            height: image.height,
            storageWidth: Math.max(1, gpuTexture.width >> level),
            storageHeight: Math.max(1, gpuTexture.height >> level)
        };
    }

    private colorAttachment(buffer: number): Attachment | null {
        const index = FramebufferObject.attachmentIndex(buffer);
        return index < 0 ? null : this.color[index];
    }

    // glCheckFramebufferStatusEXT: attachments present, renderable, one size; draw and read buffers attached.
    status(): number {
        let width = -1,
            height = -1,
            any = false;
        for (const attachment of [...this.color, this.depth]) {
            if (attachment === null) {
                continue;
            }
            any = true;
            let w: number, h: number;
            if ('renderbuffer' in attachment) {
                w = attachment.renderbuffer.width;
                h = attachment.renderbuffer.height;
                if (w === 0 || h === 0) {
                    return E.GL_FRAMEBUFFER_INCOMPLETE_ATTACHMENT_EXT;
                }
            } else {
                const image = attachment.texture.images[attachment.face]?.get(attachment.level);
                if (image === undefined || image.width === 0 || image.height === 0) {
                    return E.GL_FRAMEBUFFER_INCOMPLETE_ATTACHMENT_EXT;
                }
                if (attachment !== this.depth && image.base !== E.GL_RGBA && image.base !== E.GL_RGB) {
                    return E.GL_FRAMEBUFFER_UNSUPPORTED_EXT;
                }
                if (attachment === this.depth) {
                    return E.GL_FRAMEBUFFER_UNSUPPORTED_EXT;
                }
                w = image.width;
                h = image.height;
            }
            if (width < 0) {
                width = w;
                height = h;
            } else if (w !== width || h !== height) {
                return E.GL_FRAMEBUFFER_INCOMPLETE_DIMENSIONS_EXT;
            }
        }
        if (!any) {
            return E.GL_FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT_EXT;
        }
        const samples = new Set([...this.color, this.depth].filter(a => a !== null).map(a => ('renderbuffer' in a ? a.renderbuffer.samples : 1)));
        if (samples.size > 1) {
            return E.GL_FRAMEBUFFER_INCOMPLETE_MULTISAMPLE_EXT;
        }
        if (this.depth !== null && 'renderbuffer' in this.depth && !RenderbufferObject.isDepthFormat(this.depth.renderbuffer.internalFormat)) {
            return E.GL_FRAMEBUFFER_INCOMPLETE_ATTACHMENT_EXT;
        }
        if (this.drawBuffer !== E.GL_NONE && this.colorAttachment(this.drawBuffer) === null) {
            return E.GL_FRAMEBUFFER_INCOMPLETE_DRAW_BUFFER_EXT;
        }
        if (this.readBuffer !== E.GL_NONE && this.colorAttachment(this.readBuffer) === null) {
            return E.GL_FRAMEBUFFER_INCOMPLETE_READ_BUFFER_EXT;
        }
        return E.GL_FRAMEBUFFER_COMPLETE_EXT;
    }

    /** The targets drawing goes to: the draw buffer's attachment and the depth attachment. */
    drawTargets(gpu: GpuDevice): SurfaceTargets {
        const colorAttachment = this.colorAttachment(this.drawBuffer);
        // The first draw of each submission still calls TextureObject.realize to record use of its storage.
        if (this.targets?.gpu === gpu && this.drawEpoch === gpu.epoch && colorAttachment === this.lastColor && this.depth === this.lastDepth
            && sameStorage(colorAttachment, this.colorStorage) && sameStorage(this.depth, this.depthStorage)) {
            return this.targets;
        }
        let color = colorAttachment === null ? null : this.resolve(gpu, colorAttachment);
        // A depth renderbuffer is stored at the colour buffer's (supersampled) size.
        if (color !== null && this.depth !== null && 'renderbuffer' in this.depth) {
            this.depth.renderbuffer.matchStorage(gpu, color.storageWidth, color.storageHeight);
        }
        const depth = this.depth === null ? null : this.resolve(gpu, this.depth);
        if (color === null) {
            // Nothing to draw colour into (GL_NONE, or depth only): a scratch colour buffer the size of the depth.
            const width = depth?.storageWidth ?? 1,
                height = depth?.storageHeight ?? 1,
                sampleCount = depth?.texture.sampleCount ?? 1;
            if (this.scratchColor === null || this.scratchColor.width !== width || this.scratchColor.height !== height || this.scratchColor.sampleCount !== sampleCount) {
                if (this.scratchColor !== null) {
                    gpu.retire(this.scratchColor);
                }
                this.scratchColor = gpu.device.createTexture({ label: 'gl-fbo-no-color', size: { width, height }, format: COLOR_FORMAT, sampleCount, usage: GPUTextureUsage.RENDER_ATTACHMENT });
            }
            color = { texture: this.scratchColor, view: this.view(this.scratchColor, 0, 0), width: depth?.width ?? 1, height: depth?.height ?? 1, storageWidth: width, storageHeight: height };
        }
        const format = color.texture.format;
        const sampleCount = color.texture.sampleCount;
        if (this.targets === null || this.targets.gpu !== gpu || this.targets.format !== format || this.targets.sampleCount !== sampleCount) {
            this.targets?.dispose();
            this.targets = new SurfaceTargets(gpu, sampleCount, 8, format);
            this.targetColor = this.targetDepth = null;
        }
        if (
            this.targetColor !== color.view ||
            this.targetDepth !== (depth?.view ?? null) ||
            this.targets.width !== color.storageWidth ||
            this.targets.height !== color.storageHeight ||
            this.targets.logicalWidth !== color.width ||
            this.targets.logicalHeight !== color.height
        ) {
            // Composite 2D drawn for the attachments being replaced into them first.
            this.targets.flushUi();
            this.targets.adoptAttachments(color.texture, color.view, depth?.texture ?? null, depth?.view ?? null, color.storageWidth, color.storageHeight, color.width, color.height);
            this.targets.bottomUp = this.bottomUp;
            this.targetColor = color.view;
            this.targetDepth = depth?.view ?? null;
        }
        this.lastColor = colorAttachment;
        this.lastDepth = this.depth;
        this.colorStorage = color.texture;
        this.depthStorage = depth?.texture ?? null;
        this.drawEpoch = gpu.epoch;
        return this.targets;
    }

    /**
     * Composites the 2D drawn into this framebuffer object's logical-resolution UI layer (when it is supersampled)
     * into its attachments, before anything reads them or the framebuffer stops being drawn into.
     */
    flushUi(): void {
        this.targets?.flushUi();
    }

    /** What reads (glCopyTexSubImage2D, glReadPixels, blits) take: the read buffer's attachment, bottom-up. */
    readSource(gpu: GpuDevice): AttachmentRegion | null {
        return this.image(gpu, this.colorAttachment(this.readBuffer));
    }

    /** Where blits write colour: the draw buffer's attachment, bottom-up. */
    drawDestination(gpu: GpuDevice): AttachmentRegion | null {
        return this.image(gpu, this.colorAttachment(this.drawBuffer));
    }

    /** The depth attachment, for depth blits. */
    depthImage(gpu: GpuDevice): AttachmentRegion | null {
        return this.image(gpu, this.depth);
    }

    private image(gpu: GpuDevice, attachment: Attachment | null): AttachmentRegion | null {
        if (attachment === null) {
            return null;
        }
        this.flushUi();
        const resolved = this.resolve(gpu, attachment);
        if (resolved === null) {
            return null;
        }
        const level = 'renderbuffer' in attachment ? 0 : attachment.level;
        const layer = 'renderbuffer' in attachment ? 0 : attachment.face;
        return { texture: resolved.texture, level, layer, width: resolved.width, height: resolved.height };
    }

    destroy(gpu: GpuDevice | null): void {
        this.targets?.dispose();
        this.targets = null;
        this.lastColor = this.lastDepth = null;
        this.colorStorage = this.depthStorage = null;
        if (this.scratchColor !== null) {
            gpu?.retire(this.scratchColor);
        }
        this.scratchColor = null;
    }
}
