// Copied by rs-lazarus from its std/src/gpu/WebGpuGL.ts into the RuneScape 2 (rev 615) client
// (built 2010-08-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import { blendCubeMaps } from './CubeMapBlend';
import { blitRegion, stretchRegion, copyWindowToTexture, generateMipmaps, generateMipmaps3d } from './FramebufferCopy';
import { type Attachment, FramebufferObject, RenderbufferObject } from './FramebufferObject';
import { GlslProgram, GlslShader } from './ShaderObjects';
import { decodeS3tc, s3tcBlockBytes } from './S3tc';
import { packTextureImage } from './TextureReadback';
import { readTextureBytes, readWindowPixels } from './PixelReadback';
import ByteBuffer from '../java/nio/ByteBuffer';
import ClassicBloom from './ClassicBloom';
import type Buffer from '../java/nio/Buffer';
import FloatBuffer from '../java/nio/FloatBuffer';
import { bufferByteView } from '../java/nio/BufferBytes';
import { arrayAtI32, arrayPutF32, arrayPutI32, requireNonNull } from '../jvm';
import { GLException, type GL, type GLbitfield, type GLboolean, type GLclampd, type GLclampf, type GLdouble, type GLenum, type GLfloat, type GLint, type GLintptrARB, type GLsizei, type GLsizeiptrARB, type GLubyte, type GLuint } from './GlTypes';
import { type CapsProfile, profileHasExtension, validateCapsProfile } from './CapsProfile';
import { bitsToFloat } from './GlTraceHelpers';
import { BufferObject, StaticBufferStores } from './BufferObject';
import ImmediateRenderer, { type FastImmediateList } from './ImmediateRenderer';
import IndexedRenderer from './IndexedRenderer';
import { DriverBatch, GLX as E, GlUnsupported, notYet } from './GlEnums';
import GlState, { type ArrayPointer, copyFloatBits, isTextureTarget, PROGRAM_LOCAL_PARAMETERS, ServerFlag, type TextureTarget, textureTargetSlot } from './GlState';
import type { default as GpuDevice, BufferSlice } from './GpuDevice';
import { type default as SurfaceTargets, glLogicalBoxToRect } from './SurfaceTargets';
import { transferPixels } from './PixelTransfer';
import { captureSprite } from './SpriteCapture';
import { baseFormat, bytesPerTexel, isFloatFormat, componentCount, convertPixels, cubeFaceIndex, isCubeFace, type LevelImage, TextureObject, unpackImage, unpackFloatRgba } from './TextureObject';

// WebGpuGL: the GL 1.3/2.1 compatibility-profile WebGPU driver backing the hardware toolkits (530 JOGL, 647 jaggl/jagdx).
// Implements the GL interface of GlTypes.ts on WebGPU; it never makes draw decisions of its own and executes
// the exact calls it receives.
//
// - Client-observable queries match NullGL: array-offset/range checks, missing entry points from CapsProfile,
//   monotonically increasing object names (1, 2, 3, ...), profile strings/integers/floats/extensions, proxy rules,
//   and state-backed readbacks (DRAW_BUFFER, READ_BUFFER, LIGHT_MODEL_AMBIENT, PROGRAM_ERROR_POSITION_ARB from the last program load).
// - Full state mirror (GlState), texture objects (TextureObject), buffer objects (BufferObject), display lists,
//   ARB vertex programs and GLSL programs translated to WGSL (TranslatedProgram.ts), glClear (loadOp or scissored clear quad), and swapBuffers.
// - Immediate mode replays display lists via ImmediateRenderer; indexed geometry enters through glDrawElements.
// - Any enum value outside the client inventory throws GlUnsupported; GL errors set the sticky error flag.
//
// A WebGpuGL made with no host keeps CPU state; framebuffer operations require the buffers supplied by a drawable.

export interface WebGpuGLHost {
    readonly gpu: GpuDevice;
    // The drawable's buffers at the surface's current size (allocated on first use).
    targets(): SurfaceTargets;
    front(): GPUTexture;
    // The colour buffer's alpha bits (0 for opaque drawables: alpha reads as 1).
    readonly alphaBits: number;
}

import { ArbProgramError, translateArbVertexProgram } from './ArbVertexProgram';
import { PROGRAM_REGISTER_FLOATS, SamplerDimension, type TranslatedProgram } from './TranslatedProgram';

type Command = () => void;

// glPixelTransferf pnames -> scale slots 0..3 / bias slots 4..7 (RED, GREEN, BLUE, ALPHA).
const PIXEL_TRANSFER = new Map<number, number>([
    [0x0d14, 0], // GL_RED_SCALE
    [0x0d15, 4], // GL_RED_BIAS
    [0x0d18, 1], // GL_GREEN_SCALE
    [0x0d19, 5], // GL_GREEN_BIAS
    [0x0d1a, 2], // GL_BLUE_SCALE
    [0x0d1b, 6], // GL_BLUE_BIAS
    [0x0d1c, 3], // GL_ALPHA_SCALE
    [0x0d1d, 7] // GL_ALPHA_BIAS
]);

interface FastListBuilder {
    stage: number;
    mode: number;
    hasTexCoord: boolean;
    allTexCoords: boolean;
    pendingTex: boolean;
    curS: number;
    curT: number;
    readonly vertices: number[];
    readonly hasVertexTex: number[];
}

interface CompilingList {
    readonly name: number;
    readonly commands: Command[];
    fast?: FastListBuilder | null;
}

// An ARB vertex program: its source translated (ArbVertexProgram.ts), over registers whose first
// PROGRAM_LOCAL_PARAMETERS vec4s are its local parameters.
export class ProgramObject {
    readonly name: number;
    source: string | null = null;
    translated: TranslatedProgram | null = null;
    readonly registers = new Float32Array(PROGRAM_REGISTER_FLOATS);
    readonly local = this.registers.subarray(0, PROGRAM_LOCAL_PARAMETERS * 4);

    constructor(name: number) {
        this.name = name;
    }
}

const MAX_LIST_NESTING = 64;

const PROXY_TEXTURE_1D = E.GL_PROXY_TEXTURE_1D;
const PROXY_TEXTURE_2D = E.GL_PROXY_TEXTURE_2D;
const PROXY_TEXTURE_3D = E.GL_PROXY_TEXTURE_3D;
const PROXY_TEXTURE_CUBE_MAP = E.GL_PROXY_TEXTURE_CUBE_MAP;

const COMBINE_MODES = new Set<number>([E.GL_REPLACE, E.GL_MODULATE, E.GL_ADD, E.GL_ADD_SIGNED, E.GL_INTERPOLATE, E.GL_SUBTRACT]);
const COMBINE_SOURCES = new Set<number>([E.GL_TEXTURE, E.GL_CONSTANT, E.GL_PRIMARY_COLOR, E.GL_PREVIOUS]);
const PIXEL_STORE = new Set<number>([
    E.GL_UNPACK_SWAP_BYTES,
    E.GL_UNPACK_LSB_FIRST,
    E.GL_UNPACK_ROW_LENGTH,
    E.GL_UNPACK_SKIP_ROWS,
    E.GL_UNPACK_SKIP_PIXELS,
    E.GL_UNPACK_ALIGNMENT,
    E.GL_PACK_SKIP_IMAGES,
    E.GL_PACK_IMAGE_HEIGHT,
    E.GL_PACK_SWAP_BYTES,
    E.GL_PACK_LSB_FIRST,
    E.GL_PACK_ROW_LENGTH,
    E.GL_PACK_SKIP_ROWS,
    E.GL_PACK_SKIP_PIXELS,
    E.GL_PACK_ALIGNMENT
]);

function isCompareFunc(func: number): boolean {
    return func >= E.GL_NEVER && func <= E.GL_ALWAYS && (func | 0) === func;
}

function isBlendSrc(factor: number): boolean {
    return factor === 0 || factor === 1 || (factor >= E.GL_CONSTANT_COLOR && factor <= E.GL_ONE_MINUS_CONSTANT_ALPHA) || (factor >= 768 && factor <= 776 && (factor | 0) === factor);
}

function isBlendDst(factor: number): boolean {
    return factor === 0 || factor === 1 || (factor >= E.GL_CONSTANT_COLOR && factor <= E.GL_ONE_MINUS_CONSTANT_ALPHA) || (factor >= 768 && factor <= 775 && (factor | 0) === factor);
}

function isMinFilter(param: number): boolean {
    return param === E.GL_NEAREST || param === E.GL_LINEAR || (param >= E.GL_NEAREST_MIPMAP_NEAREST && param <= E.GL_LINEAR_MIPMAP_LINEAR && (param | 0) === param);
}

function clamp01(v: number): number {
    return v < 0 ? 0 : v > 1 ? 1 : v;
}

function unsupported(what: string, value: number): GlUnsupported {
    return new GlUnsupported(what + ' ' + value + " is outside the jar's inventory");
}

// The array-offset check every array overload of GL makes before execution (matching NullGL).
function checkArrayOffset(array: Int32Array | Float32Array | null, offset: number, name: string): void {
    if (array !== null && array.length <= offset) {
        throw new GLException('array offset argument "' + name + '" (' + offset + ') equals or exceeds array length (' + array.length + ')');
    }
}

// Minimum remaining elements check for array-backed GL calls.
function rangeCheck(array: Int32Array | null, offset: number, minElementsRemaining: number): void {
    if (array === null) return;
    if (array.length < ((offset + minElementsRemaining) | 0)) {
        throw new RangeError('Required ' + minElementsRemaining + ' elements in array, only had ' + ((array.length - offset) | 0));
    }
}

// The bytes GL reads through a client Buffer argument: the storage from the buffer's position to its capacity (JOGL
// passes the address at the position; the native code reads as much as the command needs, past the limit if so).
function clientBytes(buffer: Buffer): Uint8Array {
    return bufferByteView(buffer, buffer.position(), buffer.capacity());
}

export default class WebGpuGL implements Omit<GL, import('../javax/media/opengl/GL').JoglArbShaderMethod> {
    readonly profile: CapsProfile;
    readonly state: GlState;
    private readonly missingEntryPoints: Set<string> | null;
    private host: WebGpuGLHost | null;
    // BufferObject calls this synchronously when renaming the currently attached device's VBO.
    private readonly retireBuffer = (buffer: GPUBuffer): void => {
        const gpu = this.requireHost().gpu;
        if (typeof gpu.recycleBuffer === 'function') {
            gpu.recycleBuffer(buffer);
        } else {
            gpu.retire(buffer);
        }
    };
    private readonly clearRect = { x: 0, y: 0, width: 0, height: 0 };
    private readonly clearColorScratch = new Float32Array(4);
    private nextTexture = 1;
    private nextBuffer = 1;
    private nextProgram = 1;
    private readonly programLocalScratch = new Float32Array(4);
    private readonly programLocalBytes = new Uint8Array(this.programLocalScratch.buffer);
    private nextList = 1;
    readonly textures = new Map<number, TextureObject>();
    private readonly defaultTextures = new Map<TextureTarget, TextureObject>();
    private readonly defaultTextureBySlot: readonly TextureObject[];
    readonly buffers = new Map<number, BufferObject>();
    readonly bufferList: (BufferObject | undefined)[] = [];
    boundArrayBuffer: BufferObject | null = null;
    boundElementBuffer: BufferObject | null = null;
    private fanScratchU16: Uint16Array | null = null;
    private fanScratchBytes: Uint8Array | null = null;
    private readonly staticStores = new StaticBufferStores();
    private bloom: ClassicBloom | null = null;
    private bloomWindow: SurfaceTargets | null = null;
    private captureDx = 0;
    private captureDy = 0;
    private captureTop = 0;
    readonly programs = new Map<number, ProgramObject>();
    // GL_PROGRAM_ERROR_POSITION_ARB / GL_PROGRAM_ERROR_STRING_ARB of the last glProgramStringARB.
    private programErrorPosition = -1;
    programErrorString = '';
    readonly lists = new Map<number, Command[]>();
    private readonly fastLists = new Map<number, FastImmediateList>();
    private compiling: CompilingList | null = null;
    private callDepth = 0;
    private immediate = new ImmediateRenderer();
    private indexed = new IndexedRenderer();
    private readonly proxyImages = new Map<number, Map<number, readonly [number, number, number]>>();
    // setSwapInterval is recorded and has no effect (the browser paces frames).
    swapInterval = 0;
    // glClear calls executed (diagnostics).
    clears = 0;
    private fanElementBuffer: BufferObject | null = null;
    private fanCapacity = 0;
    private quadElementBuffer: BufferObject | null = null;
    /** quads the quad index buffer covers */
    private quadCapacity = 0;
    // jagdx (natives/jagdx): Direct3D shaders in place of fixed-function vertex processing.
    private direct3DProgram: TranslatedProgram | null = null;
    // ---- GL_ARB_shader_objects / GL_ARB_fragment_shader (ShaderObjects.ts) ---------------------------------------

    private readonly glslObjects = new Map<bigint, GlslShader | GlslProgram>();
    private nextGlslObject = 1n;
    private glslCurrent: GlslProgram | null = null;
    // ---- GL_EXT_framebuffer_object --------------------------------------------------------------------------------

    private readonly framebuffers = new Map<number, FramebufferObject>();
    private readonly renderbuffers = new Map<number, RenderbufferObject>();
    private nextFramebuffer = 1;
    private nextRenderbuffer = 1;
    private drawFramebuffer: FramebufferObject | null = null;
    private readFramebuffer: FramebufferObject | null = null;
    private boundRenderbuffer: RenderbufferObject | null = null;
    private drawableTargets: (() => SurfaceTargets) | null = null;

    constructor(profile: CapsProfile, doubleBuffered: boolean = true, host: WebGpuGLHost | null = null) {
        validateCapsProfile(profile);
        this.profile = profile;
        this.missingEntryPoints = profile.missingEntryPoints.length > 0 ? new Set(profile.missingEntryPoints) : null;
        const units = profile.integers[String(E.GL_MAX_TEXTURE_UNITS)];
        const unitCount = units === undefined || units.length === 0 ? 4 : Math.max(1, Math.min(8, units[0]));
        this.state = new GlState(unitCount, doubleBuffered);
        this.host = null;
        if (host) {
            this.attach(host);
        }
        for (const pname of PIXEL_STORE) {
            const v = profile.integers[String(pname)];
            if (v !== undefined && v.length > 0) {
                this.state.pixelStore.set(pname, v[0]);
            }
        }
        const pointMax = profile.floats[String(E.GL_POINT_SIZE_MAX)];
        if (pointMax !== undefined && pointMax.length > 0) {
            this.state.pointSizeMax = bitsToFloat(parseInt(pointMax[0], 16) >>> 0);
        }
        const t1d = new TextureObject(0, E.GL_TEXTURE_1D);
        const t2d = new TextureObject(0, E.GL_TEXTURE_2D);
        const t3d = new TextureObject(0, E.GL_TEXTURE_3D);
        const tCube = new TextureObject(0, E.GL_TEXTURE_CUBE_MAP);
        this.defaultTextures.set(E.GL_TEXTURE_1D, t1d);
        this.defaultTextures.set(E.GL_TEXTURE_2D, t2d);
        this.defaultTextures.set(E.GL_TEXTURE_3D, t3d);
        this.defaultTextures.set(E.GL_TEXTURE_CUBE_MAP, tCube);
        this.defaultTextureBySlot = [t1d, t2d, t3d, tCube];
    }

    beginBloomCapture(x: number, y: number, width: number, height: number): void {
        if (this.bloomWindow || width <= 0 || height <= 0) {
            return;
        }
        const host = this.requireHost();
        const window = host.targets();
        host.gpu.endPass();
        if (this.bloom !== null && (this.bloom.capture.gpu !== host.gpu || this.bloom.capture.sampleCount !== window.sampleCount)) {
            this.bloom.dispose();
            this.bloom = null;
        }
        this.bloom ??= new ClassicBloom(host.gpu, window.sampleCount);
        this.bloom.capture.ensureSize(width, height);
        this.bloomWindow = window;
        this.captureTop = y;
        this.captureDx = -x;
        this.captureDy = y + height - window.height;
        this.shiftWindowRects(this.captureDx, this.captureDy);
    }

    private shiftWindowRects(dx: number, dy: number): void {
        this.state.viewport[0] += dx;
        this.state.viewport[1] += dy;
        this.state.scissor[0] += dx;
        this.state.scissor[1] += dy;
        this.state.uniformRevision++;
    }

    resolveBloomCapture(threshold: number, white: number, strength: number): void {
        if (!this.bloomWindow) {
            return;
        }
        const window = this.bloomWindow;
        this.bloomWindow = null;
        const left = -this.captureDx;
        this.shiftWindowRects(left, -this.captureDy);
        this.captureDx = this.captureDy = 0;
        requireNonNull(this.bloom).resolve(window, left, this.captureTop, threshold, white, strength);
    }

    releaseBloom(): void {
        if (this.bloomWindow) {
            this.shiftWindowRects(-this.captureDx, -this.captureDy);
            this.bloomWindow = null;
            this.captureDx = this.captureDy = 0;
        }
        this.bloom?.dispose();
        this.bloom = null;
    }

    // Host only: binds the GL to a drawable's buffers (WebGpuContext does this when it is first made current).
    attach(host: WebGpuGLHost): void {
        this.drawableTargets = () => host.targets();
        this.host = {
            ...host,
            targets: () => (this.drawFramebuffer !== null ? this.drawFramebuffer.drawTargets(host.gpu) : this.bloomWindow ? requireNonNull(this.bloom).capture : host.targets())
        };
    }

    prewarmIndexedPipelines(sampleCount: number): Promise<void> {
        const host = this.requireHost();
        return this.indexed.prewarm(host.gpu, sampleCount, host.alphaBits);
    }

    private requireHost(): WebGpuGLHost {
        if (this.host === null) {
            throw new Error('WebGpuGL: no drawable (this GL was made without a host)');
        }
        return this.host;
    }

    // Not in the shipped interface: the sticky GL error, cleared by reading it (NullGL always answers 0).
    glGetError(): number {
        return this.state.takeError();
    }

    // com.sun.opengl.impl.GLImpl: `if (__addr_ == 0) throw new GLException("Method \"<name>\" not available")`
    private checkAvailable(name: string): void {
        if (this.missingEntryPoints !== null && this.missingEntryPoints.has(name)) {
            throw new GLException('Method "' + name + '" not available');
        }
    }

    private pushCompiled(command: Command): void {
        const c = requireNonNull(this.compiling);
        c.fast = null;
        c.commands.push(command);
    }

    // Runs a server command now, or appends it to the display list being compiled.
    private emit(command: Command): void {
        if (this.compiling !== null) {
            this.compiling.fast = null;
            this.compiling.commands.push(command);
        } else {
            command();
        }
    }

    private get compilingList(): boolean {
        return this.compiling !== null;
    }

    // A display list retains its argument. An ordinary GL call consumes it synchronously.
    private floatArgument(src: Float32Array, offset: number, count: number): Float32Array {
        if (!this.compilingList && offset === 0 && src.length === count) {
            return src;
        }
        const out = new Float32Array(count);
        copyFloatBits(out, src, offset, count);
        return out;
    }

    // ----- objects -------------------------------------------------------------------------------------------------

    // The texture object bound to `target` on the active unit (name 0: the target's default object).
    blendCubeMaps(first: number, second: number, factor: number, output: number): void {
        const dest = requireNonNull(this.textures.get(output));
        dest.renderAttachment = true;
        blendCubeMaps(this.requireHost().gpu, this.realizeTexture(requireNonNull(this.textures.get(first))), this.realizeTexture(requireNonNull(this.textures.get(second))), factor, this.realizeTexture(dest));
    }

    captureSpriteRegion(sourceX: number, sourceY: number, destX: number, destY: number, width: number, height: number, mode: number, flipDestination: boolean): void {
        const host = this.requireHost();
        const source = host.targets().resolved();
        const dest = this.boundTexture(E.GL_TEXTURE_2D);
        dest.renderAttachment = true;
        const destination = this.realizeTexture(dest);
        captureSprite(host.gpu, source, destination, sourceX, sourceY, destX, destY, width, height, mode, host.targets().alphaBits === 0, flipDestination);
    }

    boundTexture(target: TextureTarget, unit: number = this.state.activeTexture): TextureObject {
        const slot = textureTargetSlot(target);
        return this.state.units[unit].boundObjects[slot] ?? this.defaultTextureBySlot[slot];
    }

    // The texture a unit samples: the bound object of its highest-priority enabled target, or null when no target is
    // enabled or that object is incomplete (GL: an incomplete texture disables the unit; there is no fallback to a
    // lower-priority target).
    effectiveTexture(unit: number): TextureObject | null {
        const u = this.state.units[unit];
        const slot = u.targetEnabled.selectedSlot;
        if (slot < 0) {
            return null;
        }
        const t = u.boundObjects[slot] ?? this.defaultTextureBySlot[slot];
        return t.isComplete() ? t : null;
    }

    // The GPU texture of a complete texture object (draw time; tests call it directly).
    realizeTexture(texture: TextureObject): GPUTexture {
        return texture.realize(this.requireHost().gpu);
    }

    // The GPU copy of a buffer object, marked as used by the current submission (draw time; tests call it directly).
    realizeBuffer(buffer: BufferObject): GPUBuffer {
        const gpu = this.requireHost().gpu;
        return buffer.realize(gpu.device, gpu.epoch, this.retireBuffer);
    }

    realizeBufferSlice(buffer: BufferObject, out?: BufferSlice, align = 4): BufferSlice {
        const gpu = this.requireHost().gpu;
        return buffer.realizeSlice(gpu, this.retireBuffer, out, align);
    }

    getBuffer(id: number): BufferObject | undefined {
        if (id === 0) {
            return undefined;
        }
        return id >= 0 && id < 65536 ? this.bufferList[id] : this.buffers.get(id);
    }

    private boundBuffer(target: number): BufferObject | null {
        return target === E.GL_ARRAY_BUFFER ? this.boundArrayBuffer : this.boundElementBuffer;
    }

    private boundProgram(): ProgramObject {
        const name = this.state.vertexProgramBinding;
        let p = this.programs.get(name);
        if (p === undefined) {
            p = new ProgramObject(name);
            this.programs.set(name, p);
        }
        return p;
    }

    // Disposes every GPU resource (context destroy). CPU state stays readable.
    dispose(): void {
        const host = this.host;
        this.releaseBloom();
        this.immediate.dispose(host?.gpu);
        this.indexed.dispose(host?.gpu);
        host?.gpu.releaseUploadPages();
        const retire = (r: GPUTexture | GPUBuffer) => {
            if (host !== null) {
                host.gpu.retire(r);
            } else {
                r.destroy();
            }
        };
        if (this.fanElementBuffer !== null) {
            this.fanElementBuffer.destroy(retire);
            this.fanElementBuffer = null;
            this.fanCapacity = 0;
        }
        if (this.quadElementBuffer !== null) {
            this.quadElementBuffer.destroy(retire);
            this.quadElementBuffer = null;
            this.quadCapacity = 0;
        }
        for (const t of this.textures.values()) {
            t.destroy(retire);
        }
        for (const t of this.defaultTextures.values()) {
            t.destroy(retire);
        }
        for (const b of this.buffers.values()) {
            b.destroy(retire);
        }
        for (const fbo of this.framebuffers.values()) {
            fbo.destroy(host?.gpu ?? null);
        }
        for (const rb of this.renderbuffers.values()) {
            rb.destroy(host?.gpu ?? null);
        }
        this.bufferList.length = 0;
        this.boundArrayBuffer = null;
        this.boundElementBuffer = null;
        this.fanScratchU16 = null;
        this.fanScratchBytes = null;
        host?.gpu.flushRetired();
    }

    // ----- proxy rule (identical to NullGL) ------------------------------------------------------------------------

    private maxSize(pname: number): number {
        const values = this.profile.integers[String(pname)] ?? this.profile.integers['3379'];
        return values === undefined || values.length === 0 ? 0 : values[0];
    }

    private proxyImage(target: number, level: number, border: number, width: number, height: number, depth: number): boolean {
        let dims: number;
        let max: number;
        if (target === PROXY_TEXTURE_1D) {
            dims = 1;
            max = this.maxSize(E.GL_MAX_TEXTURE_SIZE);
        } else if (target === PROXY_TEXTURE_2D) {
            dims = 2;
            max = this.maxSize(E.GL_MAX_TEXTURE_SIZE);
        } else if (target === PROXY_TEXTURE_CUBE_MAP) {
            dims = 2;
            max = this.maxSize(E.GL_MAX_CUBE_MAP_TEXTURE_SIZE);
        } else if (target === PROXY_TEXTURE_3D) {
            dims = 3;
            max = this.maxSize(E.GL_MAX_3D_TEXTURE_SIZE);
        } else {
            return false;
        }
        const size = [width, height, depth].slice(0, dims);
        const fits = (d: number) => d >= 0 && d * 2 ** level <= max;
        const supported = border === 0 && level >= 0 && size.every(fits) && (target !== PROXY_TEXTURE_CUBE_MAP || width === height);
        let levels = this.proxyImages.get(target);
        if (levels === undefined) {
            levels = new Map();
            this.proxyImages.set(target, levels);
        }
        levels.set(level, supported ? [width, dims >= 2 ? height : 1, dims >= 3 ? depth : 1] : [0, 0, 0]);
        return true;
    }

    private proxyQuery(target: number, level: number, pname: number): number {
        const image = this.proxyImages.get(target)?.get(level);
        if (image === undefined) {
            return 0;
        }
        if (pname === E.GL_TEXTURE_WIDTH) {
            return image[0];
        }
        if (pname === E.GL_TEXTURE_HEIGHT) {
            return image[1];
        }
        if (pname === E.GL_TEXTURE_DEPTH) {
            return image[2];
        }
        return 0;
    }

    // ----- validation helpers ---------------------------------------------------------------------------------------

    private unitOf(texture: number, what: string): number {
        const unit = texture - E.GL_TEXTURE0;
        if (unit < 0 || unit >= 32) {
            throw unsupported(what, texture);
        }
        return unit;
    }

    private lightIndex(light: number): number {
        const i = light - E.GL_LIGHT0;
        if (!Number.isInteger(i) || i < 0 || i > 7) {
            throw unsupported('light', light);
        }
        return i;
    }

    private checkCap(cap: number, enabling: boolean): void {
        if (isTextureTarget(cap)) {
            return;
        }
        if (cap >= E.GL_TEXTURE_GEN_S && cap <= E.GL_TEXTURE_GEN_Q) {
            return;
        }
        if (cap >= E.GL_LIGHT0 && cap <= E.GL_LIGHT7) {
            this.lightIndex(cap);
            return;
        }
        if (cap === E.GL_FRAGMENT_PROGRAM_ARB && enabling) {
            throw unsupported('glEnable', cap);
        }
        if (!this.state.enabled.has(cap)) {
            throw unsupported(enabling ? 'glEnable' : 'glDisable', cap);
        }
    }

    private texGenCoord(coord: number): number {
        const i = coord - E.GL_S;
        if (i < 0 || i > 3) {
            throw unsupported('texgen coord', coord);
        }
        return i;
    }

    private checkTexEnvTarget(target: number): void {
        if (target !== E.GL_TEXTURE_ENV) {
            throw unsupported('texture environment target', target);
        }
    }

    // Inventory check for an enum-valued texture environment parameter.
    private checkTexEnvEnum(pname: number, value: number): void {
        switch (pname) {
            case E.GL_TEXTURE_ENV_MODE:
                if (value !== E.GL_MODULATE && value !== E.GL_REPLACE && value !== E.GL_ADD && value !== E.GL_COMBINE) {
                    throw unsupported('TEXTURE_ENV_MODE', value);
                }
                return;
            case E.GL_COMBINE_RGB:
            case E.GL_COMBINE_ALPHA:
                if (!COMBINE_MODES.has(value)) {
                    throw unsupported('combiner function', value);
                }
                return;
            case E.GL_SOURCE0_RGB:
            case E.GL_SOURCE1_RGB:
            case E.GL_SOURCE2_RGB:
            case E.GL_SOURCE0_ALPHA:
            case E.GL_SOURCE1_ALPHA:
            case E.GL_SOURCE2_ALPHA:
                if (!COMBINE_SOURCES.has(value)) {
                    throw unsupported('combiner source', value);
                }
                return;
            case E.GL_OPERAND0_RGB:
            case E.GL_OPERAND1_RGB:
            case E.GL_OPERAND2_RGB:
                if (value < E.GL_SRC_COLOR || value > E.GL_ONE_MINUS_SRC_ALPHA || (value | 0) !== value) {
                    throw unsupported('combiner RGB operand', value);
                }
                return;
            case E.GL_OPERAND0_ALPHA:
            case E.GL_OPERAND1_ALPHA:
            case E.GL_OPERAND2_ALPHA:
                if (value !== E.GL_SRC_ALPHA && value !== E.GL_ONE_MINUS_SRC_ALPHA) {
                    throw unsupported('combiner alpha operand', value);
                }
                return;
            case E.GL_RGB_SCALE:
            case E.GL_ALPHA_SCALE:
                return;
            default:
                throw unsupported('texture environment parameter', pname);
        }
    }

    private checkTexParameter(target: number, pname: number, param: number): void {
        if (!isTextureTarget(target)) {
            throw unsupported('glTexParameteri target', target);
        }
        switch (pname) {
            case E.GL_TEXTURE_MIN_FILTER:
                if (!isMinFilter(param)) {
                    throw unsupported('TEXTURE_MIN_FILTER', param);
                }
                return;
            case E.GL_TEXTURE_MAG_FILTER:
                if (param !== E.GL_NEAREST && param !== E.GL_LINEAR) {
                    throw unsupported('TEXTURE_MAG_FILTER', param);
                }
                return;
            case E.GL_TEXTURE_WRAP_S:
            case E.GL_TEXTURE_WRAP_T:
            case E.GL_TEXTURE_WRAP_R:
                if (param !== E.GL_REPEAT && param !== E.GL_CLAMP_TO_EDGE) {
                    throw unsupported('texture wrap mode', param);
                }
                return;
            default:
                throw unsupported('glTexParameteri pname', pname);
        }
    }

    // =============================================================================================================
    // GL entry points, in the shipped interface's order. Each follows NullGL's JOGL checks, then the driver semantics.
    // =============================================================================================================

    // javax.media.opengl.GL.glActiveTexture(I)V
    glActiveTexture(texture: GLenum): void {
        this.checkAvailable('glActiveTexture');
        const unit = this.unitOf(texture, 'glActiveTexture');
        if (this.compiling === null) {
            this.setActiveTexture(unit);
        } else {
            this.pushCompiled(this.setActiveTexture.bind(this, unit));
        }
    }

    private setActiveTexture(unit: number): void {
        if (unit >= this.state.unitCount) {
            this.state.setError(E.GL_INVALID_ENUM);
        } else {
            this.state.activeTexture = unit;
        }
    }

    // javax.media.opengl.GL.glAlphaFunc(IF)V
    glAlphaFunc(func: GLenum, ref: GLclampf): void {
        if (!isCompareFunc(func)) {
            throw unsupported('glAlphaFunc', func);
        }
        const r = clamp01(Math.fround(ref));
        if (this.compiling === null) {
            this.state.alphaFunc = func;
            this.state.alphaRef = r;
        } else {
            this.pushCompiled(() => {
                this.state.alphaFunc = func;
                this.state.alphaRef = r;
            });
        }
    }

    // javax.media.opengl.GL.glBegin(I)V
    glBegin(mode: GLenum): void {
        if (mode !== E.GL_LINES && mode !== E.GL_LINE_LOOP && mode !== E.GL_TRIANGLES && mode !== E.GL_TRIANGLE_FAN && mode !== E.GL_QUADS) {
            throw unsupported('glBegin mode', mode);
        }
        if (this.compiling === null) {
            this.immediate.begin(mode, this);
        } else {
            const f = this.compiling.fast;
            if (f !== null && f !== undefined) {
                if (f.stage === 0) {
                    f.stage = 1;
                    f.mode = mode;
                } else {
                    this.compiling.fast = null;
                }
            }
            this.compiling.commands.push(this.immediate.begin.bind(this.immediate, mode, this));
        }
    }

    // javax.media.opengl.GL.glBindBufferARB(II)V
    glBindBufferARB(target: GLenum, buffer: GLuint): void {
        if (this.missingEntryPoints !== null) {
            this.checkAvailable('glBindBufferARB');
        }
        if (target === E.GL_ARRAY_BUFFER) {
            if (this.state.arrayBufferBinding === buffer) {
                return;
            }
            let obj: BufferObject | null = null;
            if (buffer !== 0) {
                let existing = buffer >= 0 && buffer < 65536 ? this.bufferList[buffer] : this.buffers.get(buffer);
                if (existing === undefined) {
                    existing = new BufferObject(buffer, this.staticStores);
                    this.buffers.set(buffer, existing);
                    if (buffer >= 0 && buffer < 65536) {
                        this.bufferList[buffer] = existing;
                    }
                }
                obj = existing;
            }
            this.state.arrayBufferBinding = buffer;
            this.boundArrayBuffer = obj;
            return;
        }
        if (target === E.GL_ELEMENT_ARRAY_BUFFER) {
            if (this.state.elementArrayBufferBinding === buffer) {
                return;
            }
            let obj: BufferObject | null = null;
            if (buffer !== 0) {
                let existing = buffer >= 0 && buffer < 65536 ? this.bufferList[buffer] : this.buffers.get(buffer);
                if (existing === undefined) {
                    existing = new BufferObject(buffer, this.staticStores);
                    this.buffers.set(buffer, existing);
                    if (buffer >= 0 && buffer < 65536) {
                        this.bufferList[buffer] = existing;
                    }
                }
                obj = existing;
            }
            this.state.elementArrayBufferBinding = buffer;
            this.boundElementBuffer = obj;
            return;
        }
        throw unsupported('glBindBufferARB target', target);
    }

    // javax.media.opengl.GL.glBindProgramARB(II)V
    glBindProgramARB(target: GLenum, program: GLuint): void {
        this.checkAvailable('glBindProgramARB');
        if (target !== E.GL_VERTEX_PROGRAM_ARB) {
            throw unsupported('glBindProgramARB target', target);
        }
        if (this.compiling === null) {
            if (!this.programs.has(program)) {
                this.programs.set(program, new ProgramObject(program));
            }
            this.state.vertexProgramBinding = program;
        } else {
            this.pushCompiled(() => {
                if (!this.programs.has(program)) {
                    this.programs.set(program, new ProgramObject(program));
                }
                this.state.vertexProgramBinding = program;
            });
        }
    }

    // javax.media.opengl.GL.glBindTexture(II)V
    glBindTexture(target: GLenum, texture: GLuint): void {
        if (!isTextureTarget(target)) {
            throw unsupported('glBindTexture target', target);
        }
        if (this.compiling === null) {
            this.bindTexture(target, texture);
        } else {
            this.pushCompiled(this.bindTexture.bind(this, target, texture));
        }
    }

    private bindTexture(target: TextureTarget, texture: GLuint): void {
        const unit = this.state.unit;
        const slot = textureTargetSlot(target);
        const current = unit.boundObjects[slot];
        // A rectangle texture's size is part of the fixed-function texture matrix (GlState.fixedTextureMatrix).
        if (current?.rectangle) {
            this.state.uniformRevision++;
        }
        if (texture === 0) {
            if (current === null) {
                return;
            }
            unit.boundObjects[slot] = null;
            unit.binding.set(target, 0);
            return;
        }
        if (current !== null && current.name === texture) {
            return;
        }
        let object = this.textures.get(texture);
        if (object === undefined) {
            object = new TextureObject(texture, target);
            this.textures.set(texture, object);
        } else if (object.target !== target) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        unit.boundObjects[slot] = object;
        unit.binding.set(target, texture);
        if (object.rectangle) {
            this.state.uniformRevision++;
        }
    }

    /**
     * jaggl (natives/jaggl/OpenGL.ts): `texture` is a GL_ARB_texture_rectangle texture, which the driver stores
     * as a 2D texture. Fixed-function texture coordinates address it in texels (GlState.fixedTextureMatrix), and
     * it starts out as the extension defines: clamped to its edges and filtered linearly.
     */
    markRectangleTexture(texture: GLuint): void {
        if (texture === 0) {
            return;
        }
        let object = this.textures.get(texture);
        if (object === undefined) {
            object = new TextureObject(texture, E.GL_TEXTURE_2D);
            this.textures.set(texture, object);
        }
        if (object.rectangle || object.target !== E.GL_TEXTURE_2D) {
            return;
        }
        object.rectangle = true;
        object.setParameter(E.GL_TEXTURE_WRAP_S, E.GL_CLAMP_TO_EDGE);
        object.setParameter(E.GL_TEXTURE_WRAP_T, E.GL_CLAMP_TO_EDGE);
        object.setParameter(E.GL_TEXTURE_MIN_FILTER, E.GL_LINEAR);
        this.state.uniformRevision++;
    }

    /** Defines a level of the bound texture; a rectangle texture's new size refreshes the texture matrices. */
    private setBoundImage(target: TextureTarget, face: number, level: number, image: LevelImage): void {
        const texture = this.boundTexture(target);
        texture.setImage(face, level, image);
        if (texture.rectangle && level === 0) {
            this.state.uniformRevision++;
        }
    }

    // 742 jaggl/OpenGL.glDepthRange(FF)V
    glDepthRange(near: number, far: number): void {
        this.emit(() => {
            this.state.depthNear = clamp01(near);
            this.state.depthFar = clamp01(far);
            this.state.uniformRevision++;
        });
    }

    // 742 jaggl/OpenGL.glStencilFunc(III)V. These depth-only drawables have zero stencil bits,
    // so the reference clamps to zero and all fragments pass the stencil test (GL 2.1 ?4.1.4).
    glStencilFunc(func: number, _ref: number, mask: number): void {
        if (!isCompareFunc(func)) {
            return this.state.setError(E.GL_INVALID_ENUM);
        }
        this.emit(() => {
            this.state.stencilFunc = func;
            this.state.stencilMask = mask;
        });
    }

    // 742 jaggl/OpenGL.glStencilOp(III)V
    glStencilOp(fail: number, depthFail: number, depthPass: number): void {
        const ops: readonly number[] = [E.GL_ZERO, E.GL_KEEP, E.GL_REPLACE, E.GL_INCR, E.GL_DECR, E.GL_INVERT, E.GL_INCR_WRAP, E.GL_DECR_WRAP];
        if (![fail, depthFail, depthPass].every(op => ops.includes(op))) {
            return this.state.setError(E.GL_INVALID_ENUM);
        }
        this.emit(() => {
            this.state.stencilFail = fail;
            this.state.stencilDepthFail = depthFail;
            this.state.stencilDepthPass = depthPass;
        });
    }

    // 742 jaggl/OpenGL.glBlendColor(FFFF)V
    glBlendColor(r: number, g: number, b: number, a: number): void {
        this.emit(() => this.state.blendColor.set([clamp01(r), clamp01(g), clamp01(b), clamp01(a)]));
    }

    // javax.media.opengl.GL.glBlendFunc(II)V
    glBlendFunc(sfactor: GLenum, dfactor: GLenum): void {
        this.glBlendFuncSeparate(sfactor, dfactor, sfactor, dfactor);
    }

    // 742 jaggl/OpenGL.glBlendFuncSeparate(IIII)V
    glBlendFuncSeparate(src: number, dst: number, srcAlpha: number, dstAlpha: number): void {
        if (!isBlendSrc(src) || !isBlendDst(dst) || !isBlendSrc(srcAlpha) || !isBlendDst(dstAlpha)) {
            return this.state.setError(E.GL_INVALID_ENUM);
        }
        this.emit(() => {
            this.state.blendSrc = src;
            this.state.blendDst = dst;
            this.state.blendSrcAlpha = srcAlpha;
            this.state.blendDstAlpha = dstAlpha;
        });
    }

    // 555..578 jaggl/opengl.glBlendEquation(I)V
    glBlendEquation(mode: number): void {
        const op: GPUBlendOperation | undefined =
            mode === 0x8006 ? 'add' :
            mode === 0x800a ? 'subtract' :
            mode === 0x800b ? 'reverse-subtract' :
            mode === 0x8007 ? 'min' :
            mode === 0x8008 ? 'max' :
            undefined;
        if (op === undefined) {
            return this.state.setError(E.GL_INVALID_ENUM);
        }
        this.emit(() => {
            this.state.blendOp = op;
        });
    }

    // javax.media.opengl.GL.glBufferDataARB(IILjava/nio/Buffer;I)V
    glBufferDataARB(target: GLenum, size: GLsizeiptrARB, data: Buffer | null, usage: GLenum): void {
        this.checkAvailable('glBufferDataARB');
        if (target !== E.GL_ARRAY_BUFFER && target !== E.GL_ELEMENT_ARRAY_BUFFER) {
            throw unsupported('glBufferDataARB target', target);
        }
        if (usage !== E.GL_STATIC_DRAW && usage !== E.GL_STREAM_DRAW) {
            throw unsupported('glBufferDataARB usage', usage);
        }
        // Not compiled into display lists.
        const b = this.boundBuffer(target);
        if (b === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        if (size < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        let src: Uint8Array | null = null;
        if (data !== null) {
            src = clientBytes(data);
            if (src.length < size) {
                throw new RangeError('glBufferDataARB reads ' + size + ' bytes from a buffer holding ' + src.length);
            }
        }
        b.setData(size, src, usage, target);
        if (target === E.GL_ARRAY_BUFFER) {
            this.indexed.invalidateVertexInput();
        }
    }

    // Fast byte-array overload used by jaggl/OpenGL.glBufferDataARBub to avoid ByteBuffer.wrap allocations.
    glBufferDataARBBytes(target: GLenum, size: GLsizeiptrARB, bytes: Uint8Array | Int8Array | null, offset: number, usage: GLenum): void {
        this.checkAvailable('glBufferDataARB');
        if (target !== E.GL_ARRAY_BUFFER && target !== E.GL_ELEMENT_ARRAY_BUFFER) {
            throw unsupported('glBufferDataARB target', target);
        }
        if (usage !== E.GL_STATIC_DRAW && usage !== E.GL_STREAM_DRAW) {
            throw unsupported('glBufferDataARB usage', usage);
        }
        const b = this.boundBuffer(target);
        if (b === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        if (size < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        let src: Uint8Array | null = null;
        if (bytes !== null) {
            const lim = (offset + size) | 0;
            if (lim > bytes.length || lim < 0 || offset > lim || offset < 0) {
                this.glBufferDataARB(target, size, ByteBuffer.wrap(bytes, offset, size), usage);
                return;
            }
            src = bytes instanceof Uint8Array && offset === 0 && bytes.length === size ? bytes : new Uint8Array(bytes.buffer, bytes.byteOffset + offset, size);
        }
        b.setData(size, src, usage, target);
        if (target === E.GL_ARRAY_BUFFER) {
            this.indexed.invalidateVertexInput();
        }
    }

    // javax.media.opengl.GL.glBufferSubDataARB(IIILjava/nio/Buffer;)V
    glBufferSubDataARB(target: GLenum, offset: GLintptrARB, size: GLsizeiptrARB, data: Buffer | null): void {
        this.checkAvailable('glBufferSubDataARB');
        if (target !== E.GL_ARRAY_BUFFER && target !== E.GL_ELEMENT_ARRAY_BUFFER) {
            throw unsupported('glBufferSubDataARB target', target);
        }
        const b = this.boundBuffer(target);
        if (b === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        if (offset < 0 || size < 0 || offset + size > b.byteLength) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const src = data === null ? new Uint8Array(size) : clientBytes(data);
        if (src.length < size) {
            throw new RangeError('glBufferSubDataARB reads ' + size + ' bytes from a buffer holding ' + src.length);
        }
        b.setSubData(offset, src.length === size ? src : src.subarray(0, size));
        if (target === E.GL_ARRAY_BUFFER) {
            this.indexed.invalidateVertexInput();
        }
    }

    // Fast byte-array overload used by jaggl/OpenGL.glBufferSubDataARBub to avoid ByteBuffer.wrap allocations.
    glBufferSubDataARBBytes(target: GLenum, start: GLintptrARB, size: GLsizeiptrARB, bytes: Uint8Array | Int8Array, offset: number): void {
        this.checkAvailable('glBufferSubDataARB');
        if (target !== E.GL_ARRAY_BUFFER && target !== E.GL_ELEMENT_ARRAY_BUFFER) {
            throw unsupported('glBufferSubDataARB target', target);
        }
        const b = this.boundBuffer(target);
        if (b === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        if (start < 0 || size < 0 || start + size > b.byteLength) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const lim = (offset + size) | 0;
        if (lim > bytes.length || lim < 0 || offset > lim || offset < 0) {
            this.glBufferSubDataARB(target, start, size, ByteBuffer.wrap(bytes, offset, size));
            return;
        }
        const src = bytes instanceof Uint8Array && offset === 0 && bytes.length === size ? bytes : new Uint8Array(bytes.buffer, bytes.byteOffset + offset, size);
        b.setSubData(start, src);
        if (target === E.GL_ARRAY_BUFFER) {
            this.indexed.invalidateVertexInput();
        }
    }

    // javax.media.opengl.GL.glCallList(I)V
    glCallList(list: GLuint): void {
        if (this.compiling === null) {
            this.execCallList(list);
        } else {
            this.pushCompiled(this.execCallList.bind(this, list));
        }
    }

    private execCallList(list: number): void {
        if (this.callDepth >= MAX_LIST_NESTING) {
            return;
        }
        const fast = this.fastLists.get(list);
        if (fast !== undefined && this.immediate.isIdle()) {
            this.immediate.replayFast(this, this.host, fast);
            return;
        }
        const commands = this.lists.get(list);
        if (commands === undefined) {
            return;
        }
        this.callDepth++;
        try {
            for (let i = 0; i < commands.length; i++) {
                commands[i]();
            }
        } finally {
            this.callDepth--;
        }
    }

    // javax.media.opengl.GL.glClear(I)V
    glClear(mask: GLbitfield): void {
        if ((mask & ~(E.GL_COLOR_BUFFER_BIT | E.GL_DEPTH_BUFFER_BIT | E.GL_STENCIL_BUFFER_BIT)) !== 0) {
            throw unsupported('glClear mask', mask);
        }
        if (this.compiling === null) {
            this.execClear(mask);
        } else {
            this.pushCompiled(() => this.execClear(mask));
        }
    }

    // GL's glClear honours the scissor box and the depth mask but no other per-fragment state. Unscissored (or a
    // scissor box covering the surface), it is a new render pass with loadOp 'clear' for the cleared buffers; otherwise
    // a clear quad clipped to the scissor rect, writing colour and/or depth.
    private execClear(mask: number): void {
        const s = this.state;
        const color = (mask & E.GL_COLOR_BUFFER_BIT) !== 0 && s.colorMask !== 0;
        const depth = (mask & E.GL_DEPTH_BUFFER_BIT) !== 0 && s.depthMask;
        this.clears++;
        if (!color && !depth) {
            return;
        }
        if (color && this.drawFramebuffer === null && s.drawBuffer !== E.GL_BACK && s.drawBuffer !== E.GL_BACK_LEFT) {
            throw notYet(DriverBatch.H2, 'glClear with draw buffer ' + s.drawBuffer);
        }
        const host = this.requireHost();
        let t = host.targets();
        let rect = this.clearRect;
        rect.x = 0;
        rect.y = 0;
        rect.width = t.width;
        rect.height = t.height;
        if ((s.enabled.mask & ServerFlag.Scissor) !== 0) {
            const r = glLogicalBoxToRect(s.scissor[0], s.scissor[1], s.scissor[2], s.scissor[3], t.scaleX, t.scaleY, t.width, t.height, rect, t.bottomUp);
            if (r === null) {
                return;
            }
            rect = r;
        }
        const c = s.clearColor;
        const alpha = t.alphaBits === 0 ? 1 : c[3];
        const full = rect.x === 0 && rect.y === 0 && rect.width === t.width && rect.height === t.height;
        if (full && (!color || s.colorMask === 15)) {
            // A fixed-size D3D scene keeps its MSAA surfaces across display resizes. A full colour
            // and depth clear is the point at which both can adopt the new pixel grid without losing data.
            if (color && depth && t.sampleCount > 1 && this.drawFramebuffer?.bottomUp === false) {
                const window = this.windowTargets();
                const attachment = this.drawFramebuffer.color[0];
                if (attachment && 'renderbuffer' in attachment && t.logicalWidth === window.logicalWidth && t.logicalHeight === window.logicalHeight
                    && (t.width !== window.width || t.height !== window.height)) {
                    attachment.renderbuffer.matchStorage(host.gpu, window.width, window.height);
                    t = host.targets();
                }
            }
            t.beginPass(color ? { r: c[0], g: c[1], b: c[2], a: alpha } : null, depth ? s.clearDepth : null);
        } else {
            const cc = this.clearColorScratch;
            cc[0] = c[0];
            cc[1] = c[1];
            cc[2] = c[2];
            cc[3] = alpha;
            t.clearQuad(rect, cc, s.clearDepth, color ? s.colorMask : 0, depth);
        }
    }

    // javax.media.opengl.GL.glClearColor(FFFF)V
    glClearColor(red: GLclampf, green: GLclampf, blue: GLclampf, alpha: GLclampf): void {
        const r = clamp01(Math.fround(red)),
            g = clamp01(Math.fround(green)),
            b = clamp01(Math.fround(blue)),
            a = clamp01(Math.fround(alpha));
        if (this.compiling === null) {
            const cc = this.state.clearColor;
            cc[0] = r;
            cc[1] = g;
            cc[2] = b;
            cc[3] = a;
        } else {
            this.pushCompiled(() => {
                const cc = this.state.clearColor;
                cc[0] = r;
                cc[1] = g;
                cc[2] = b;
                cc[3] = a;
            });
        }
    }

    // javax.media.opengl.GL.glClearDepth(D)V
    glClearDepth(depth: GLclampd): void {
        const d = clamp01(depth);
        if (this.compiling === null) {
            this.state.clearDepth = d;
        } else {
            this.pushCompiled(() => {
                this.state.clearDepth = d;
            });
        }
    }

    // javax.media.opengl.GL.glClientActiveTexture(I)V
    glClientActiveTexture(texture: GLenum): void {
        this.checkAvailable('glClientActiveTexture');
        const unit = this.unitOf(texture, 'glClientActiveTexture');
        // Client state: not compiled.
        if (unit >= this.state.unitCount) {
            this.state.setError(E.GL_INVALID_ENUM);
        } else {
            this.state.clientActiveTexture = unit;
        }
    }

    // javax.media.opengl.GL.glColor3ub(BBB)V
    glColor3ub(red: GLubyte, green: GLubyte, blue: GLubyte): void {
        const r = Math.fround((red & 0xff) / 255),
            g = Math.fround((green & 0xff) / 255),
            b = Math.fround((blue & 0xff) / 255);
        if (this.compiling === null) {
            this.state.setCurrentColor(r, g, b, 1);
        } else {
            this.pushCompiled(this.state.setCurrentColor.bind(this.state, r, g, b, 1));
        }
    }

    // javax.media.opengl.GL.glColor4f(FFFF)V
    async finish(): Promise<void> {
        const gpu = this.requireHost().gpu;
        gpu.submit();
        await gpu.device.queue.onSubmittedWorkDone();
    }

    glColorMask(red: boolean, green: boolean, blue: boolean, alpha: boolean): void {
        const mask = +red | (+green << 1) | (+blue << 2) | (+alpha << 3);
        if (this.compiling === null) {
            this.state.colorMask = mask;
        } else {
            this.pushCompiled(() => {
                this.state.colorMask = mask;
            });
        }
    }

    glColor4f(red: GLfloat, green: GLfloat, blue: GLfloat, alpha: GLfloat): void {
        const r = Math.fround(red),
            g = Math.fround(green),
            b = Math.fround(blue),
            a = Math.fround(alpha);
        if (this.compiling === null) {
            this.state.setCurrentColor(r, g, b, a);
        } else {
            this.pushCompiled(this.state.setCurrentColor.bind(this.state, r, g, b, a));
        }
    }

    // javax.media.opengl.GL.glColor4fv([FI)V
    glColor4fv(v: Float32Array | null, v_offset: number): void {
        checkArrayOffset(v, v_offset, 'v_offset');
        const arr = requireNonNull(v);
        if (this.compiling === null) {
            if (v_offset < 0 || v_offset + 4 > arr.length) {
                throw new RangeError('GL read 4 floats at ' + v_offset + ' of a float[' + arr.length + ']');
            }
            this.state.setCurrentColor(arr[v_offset], arr[v_offset + 1], arr[v_offset + 2], arr[v_offset + 3]);
        } else {
            const c = this.floatArgument(arr, v_offset, 4);
            this.pushCompiled(() => this.state.setCurrentColor(c[0], c[1], c[2], c[3]));
        }
    }

    // jaggl.OpenGL.glNormal3f(FFF)V
    glNormal3f(x: number, y: number, z: number): void {
        if (this.compiling === null) {
            this.state.currentNormal[0] = x;
            this.state.currentNormal[1] = y;
            this.state.currentNormal[2] = z;
            this.state.uniformRevision++;
        } else {
            if (this.compiling.fast) {
                this.compiling.fast = null;
            }
            this.compiling.commands.push(() => {
                this.state.currentNormal[0] = x;
                this.state.currentNormal[1] = y;
                this.state.currentNormal[2] = z;
                this.state.uniformRevision++;
            });
        }
    }

    // javax.media.opengl.GL.glColor4ub(BBBB)V
    glColor4ub(red: GLubyte, green: GLubyte, blue: GLubyte, alpha: GLubyte): void {
        const r = Math.fround((red & 0xff) / 255),
            g = Math.fround((green & 0xff) / 255);
        const b = Math.fround((blue & 0xff) / 255),
            a = Math.fround((alpha & 0xff) / 255);
        if (this.compiling === null) {
            this.state.setCurrentColor(r, g, b, a);
        } else {
            this.pushCompiled(this.state.setCurrentColor.bind(this.state, r, g, b, a));
        }
    }

    // javax.media.opengl.GL.glColorMaterial(II)V
    glColorMaterial(face: GLenum, mode: GLenum): void {
        if (face !== E.GL_FRONT && face !== E.GL_BACK && face !== E.GL_FRONT_AND_BACK) {
            throw unsupported('glColorMaterial face', face);
        }
        if (mode !== E.GL_AMBIENT_AND_DIFFUSE) {
            throw unsupported('glColorMaterial mode', mode);
        }
        if (this.compiling === null) {
            this.state.setColorMaterial(face, mode);
        } else {
            this.pushCompiled(() => this.state.setColorMaterial(face, mode));
        }
    }

    // javax.media.opengl.GL.glColorPointer(IIILjava/nio/Buffer;)V
    glColorPointer(size: GLint, type: GLenum, stride: GLsizei, ptr: Buffer | null): void;

    // javax.media.opengl.GL.glColorPointer(IIIJ)V
    glColorPointer(size: GLint, type: GLenum, stride: GLsizei, ptr_buffer_offset: bigint): void;

    glColorPointer(size: GLint, type: GLenum, stride: GLsizei, ptr: Buffer | null | bigint): void {
        const bgra = size === E.GL_BGRA && type === E.GL_UNSIGNED_BYTE;
        const sz = bgra ? 4 : size;
        if (sz !== 3 && sz !== 4) {
            throw unsupported('glColorPointer size', sz);
        }
        if (type !== E.GL_UNSIGNED_BYTE && type !== E.GL_FLOAT) {
            throw unsupported('glColorPointer type', type);
        }
        this.setPointer(this.state.colorArray, sz, type, stride, ptr, bgra);
    }

    // 742 jaggl/OpenGL.glVertexAttribPointer(IIIZIJ)V, captured at pointer specification.
    glVertexAttribPointer(index: number, size: number, type: number, normalized: boolean, stride: number, ptr: Buffer | bigint): void {
        const p = this.state.genericArrays[index];
        if (!p || size < 1 || size > 4 || stride < 0) {
            return this.state.setError(E.GL_INVALID_VALUE);
        }
        if ((type < E.GL_BYTE || type > E.GL_FLOAT) && type !== E.GL_DOUBLE) {
            return this.state.setError(E.GL_INVALID_ENUM);
        }
        this.setPointer(p, size, type, stride, ptr);
        if (p.normalized !== normalized) {
            p.normalized = normalized;
            this.indexed.invalidateVertexInput();
        }
    }

    // 742 jaggl/OpenGL.glEnableVertexAttribArray(I)V and glDisableVertexAttribArray(I)V.
    setVertexAttribArray(index: number, enabled: boolean): void {
        const p = this.state.genericArrays[index];
        if (!p) {
            return this.state.setError(E.GL_INVALID_VALUE);
        }
        if (p.enabled === enabled) {
            return;
        }
        p.enabled = enabled;
        this.state.genericArrayMask = enabled ? this.state.genericArrayMask | (1 << index) : this.state.genericArrayMask & ~(1 << index);
        this.indexed.invalidateVertexInput();
    }

    // Client state (not compiled). The long form is an offset into the ARRAY_BUFFER bound now; the Buffer form
    // addresses client memory from the buffer's position.
    private setPointer(p: ArrayPointer, size: number, type: number, stride: number, ptr: Buffer | null | bigint, bgra = false): void {
        if (stride < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const buffer = this.state.arrayBufferBinding;
        const offset = typeof ptr === 'bigint' ? Number(ptr) : 0;
        const client = typeof ptr === 'bigint' ? null : ptr;
        const clientPosition = client !== null ? client.position() : 0;
        if (p.bgra === bgra && p.size === size && p.type === type && p.stride === stride && p.buffer === buffer && p.offset === offset && p.client === client && p.clientPosition === clientPosition) {
            return;
        }
        p.bgra = bgra;
        p.size = size;
        p.type = type;
        p.stride = stride;
        p.buffer = buffer;
        p.offset = offset;
        p.client = client;
        p.clientPosition = clientPosition;
        this.indexed.invalidateVertexInput();
    }

    // javax.media.opengl.GL.glCopyPixels(IIIII)V
    glCopyPixels(x: GLint, y: GLint, width: GLsizei, height: GLsizei, type: GLenum): void {
        if (type !== E.GL_COLOR) {
            throw unsupported('glCopyPixels type', type);
        }
        this.emit(() => {
            if (!this.drawPixelRect(width, height)) {
                return;
            }
            const host = this.requireHost();
            const targets = host.targets();
            if (this.state.readBuffer === E.GL_FRONT || this.state.readBuffer === E.GL_FRONT_LEFT) {
                transferPixels(this.state, targets, host.front(), x, y, width, height, true, targets.alphaBits === 0);
            } else {
                // A self-copy must sample a snapshot, including when the rectangles overlap.
                const back = targets.resolved();
                const saved = host.gpu.device.createTexture({ label: 'gl-copy-pixels', size: [targets.width, targets.height], format: targets.format, usage: GPUTextureUsage.COPY_DST | GPUTextureUsage.TEXTURE_BINDING });
                host.gpu.getEncoder().copyTextureToTexture({ texture: back }, { texture: saved }, [targets.width, targets.height]);
                host.gpu.retire(saved);
                transferPixels(this.state, targets, saved, x, y, width, height, true, targets.alphaBits === 0);
            }
        });
    }

    private drawPixelRect(width: number, height: number): boolean {
        if (width < 0 || height < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return false;
        }
        return width !== 0 && height !== 0 && this.state.rasterPosValid && this.state.pixelZoomX !== 0 && this.state.pixelZoomY !== 0;
    }

    // javax.media.opengl.GL.glCullFace(I)V
    glCullFace(mode: GLenum): void {
        if (mode !== E.GL_FRONT && mode !== E.GL_BACK) {
            throw unsupported('glCullFace', mode);
        }
        if (this.compiling === null) {
            this.state.cullFaceMode = mode;
        } else {
            this.pushCompiled(() => {
                this.state.cullFaceMode = mode;
            });
        }
    }

    // javax.media.opengl.GL.glDeleteBuffersARB(I[II)V
    glDeleteBuffersARB(n: GLsizei, ids: Int32Array | null, ids_offset: number): void {
        rangeCheck(ids, ids_offset, n);
        checkArrayOffset(ids, ids_offset, 'ids_offset');
        this.checkAvailable('glDeleteBuffersARB');
        if (n < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const array = requireNonNull(ids);
        const host = this.host;
        const retire = (r: GPUBuffer): void => {
            if (host === null) {
                r.destroy();
            } else if (typeof host.gpu.recycleBuffer === 'function') {
                host.gpu.recycleBuffer(r);
            } else {
                host.gpu.retire(r);
            }
        };
        for (let i = 0; i < n; i++) {
            const name = array[ids_offset + i];
            const b = name === 0 ? undefined : name >= 0 && name < 65536 ? this.bufferList[name] : this.buffers.get(name);
            if (b === undefined) {
                continue;
            }
            b.destroy(retire);
            this.buffers.delete(name);
            if (name >= 0 && name < 65536) {
                this.bufferList[name] = undefined;
            }
            this.indexed.invalidateVertexInput();
            const s = this.state;
            if (s.arrayBufferBinding === name) {
                s.arrayBufferBinding = 0;
                this.boundArrayBuffer = null;
            }
            if (s.elementArrayBufferBinding === name) {
                s.elementArrayBufferBinding = 0;
                this.boundElementBuffer = null;
            }
            for (const p of s.genericArrays) {
                if (p.buffer === name) {
                    p.buffer = 0;
                }
            }
            if (s.vertexArray.buffer === name) {
                s.vertexArray.buffer = 0;
            }
            if (s.normalArray.buffer === name) {
                s.normalArray.buffer = 0;
            }
            if (s.colorArray.buffer === name) {
                s.colorArray.buffer = 0;
            }
            for (let t = 0; t < s.texCoordArrays.length; t++) {
                if (s.texCoordArrays[t].buffer === name) {
                    s.texCoordArrays[t].buffer = 0;
                }
            }
        }
    }

    // javax.media.opengl.GL.glDeleteLists(II)V
    glDeleteLists(list: GLuint, range: GLsizei): void {
        if (range < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        for (let i = 0; i < range; i++) {
            const id = (list + i) | 0;
            this.lists.delete(id);
            this.fastLists.delete(id);
        }
    }

    // javax.media.opengl.GL.glDeleteTextures(I[II)V
    glDeleteTextures(n: GLsizei, textures: Int32Array | null, textures_offset: number): void {
        rangeCheck(textures, textures_offset, n);
        checkArrayOffset(textures, textures_offset, 'textures_offset');
        if (n < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const array = requireNonNull(textures);
        const host = this.host;
        let deletedAny = false;
        for (let i = 0; i < n; i++) {
            const name = array[textures_offset + i];
            const t = name === 0 ? undefined : this.textures.get(name);
            if (t === undefined) {
                continue;
            }
            deletedAny = true;
            t.destroy(r => (host !== null ? host.gpu.retire(r) : r.destroy()));
            this.textures.delete(name);
            // GL: a deleted texture that is bound reverts that binding to 0.
            const slot = textureTargetSlot(t.target);
            const units = this.state.units;
            for (let uIdx = 0; uIdx < units.length; uIdx++) {
                const u = units[uIdx];
                if (u.boundObjects[slot] === t) {
                    u.boundObjects[slot] = null;
                    u.binding.set(t.target, 0);
                }
            }
        }
        if (deletedAny) {
            this.indexed.clearTextureMru();
            this.immediate.clearTextureMru();
        }
    }

    // javax.media.opengl.GL.glDepthFunc(I)V
    glDepthFunc(func: GLenum): void {
        if (!isCompareFunc(func)) {
            throw unsupported('glDepthFunc', func);
        }
        if (this.compiling === null) {
            this.state.depthFunc = func;
        } else {
            this.pushCompiled(() => {
                this.state.depthFunc = func;
            });
        }
    }

    // javax.media.opengl.GL.glDepthMask(Z)V
    glDepthMask(flag: GLboolean): void {
        if (this.compiling === null) {
            this.state.depthMask = flag;
        } else {
            this.pushCompiled(() => {
                this.state.depthMask = flag;
            });
        }
    }

    // javax.media.opengl.GL.glDisable(I)V
    glDisable(cap: GLenum): void {
        this.checkCap(cap, false);
        if (this.compiling === null) {
            this.state.setEnabled(cap, false);
        } else {
            this.pushCompiled(this.state.setEnabled.bind(this.state, cap, false));
        }
    }

    // javax.media.opengl.GL.glDisableClientState(I)V
    glDisableClientState(array: GLenum): void {
        const pointer = this.clientArray(array);
        if (pointer.enabled) {
            pointer.enabled = false;
            this.indexed.invalidateVertexInput();
        }
    }

    private clientArray(array: number): ArrayPointer {
        const s = this.state;
        switch (array) {
            case E.GL_VERTEX_ARRAY:
                return s.vertexArray;
            case E.GL_NORMAL_ARRAY:
                return s.normalArray;
            case E.GL_COLOR_ARRAY:
                return s.colorArray;
            case E.GL_TEXTURE_COORD_ARRAY:
                return s.texCoordArrays[s.clientActiveTexture];
            default:
                throw unsupported('client array', array);
        }
    }

    // javax.media.opengl.GL.glDrawBuffer(I)V
    glDrawBuffer(mode: GLenum): void {
        // A framebuffer object keeps its own draw buffer: a colour attachment or none.
        if (this.drawFramebuffer !== null) {
            if (mode !== E.GL_NONE && FramebufferObject.attachmentIndex(mode) < 0) {
                this.state.setError(E.GL_INVALID_OPERATION);
                return;
            }
            this.drawFramebuffer.drawBuffer = mode;
            return;
        }
        if (mode !== E.GL_FRONT && mode !== E.GL_BACK && mode !== E.GL_FRONT_LEFT && mode !== E.GL_BACK_LEFT) {
            throw unsupported('glDrawBuffer', mode);
        }
        if (this.compiling === null) {
            this.state.drawBuffer = mode;
        } else {
            this.pushCompiled(() => {
                this.state.drawBuffer = mode;
            });
        }
    }

    /**
     * OpenGL and D3D9 vertex shaders can compute position from another attribute. The 742
     * bloom passes supply only a TEXCOORD containing an index into three shader constants.
     */
    private hasVertexInput(): boolean {
        return this.state.vertexArray.enabled || this.state.genericArrayMask !== 0 || this.direct3DProgram !== null
            || this.glslProgram?.hasVertexShader() === true || (this.state.enabled.mask & ServerFlag.VertexProgram) !== 0;
    }

    glDrawArrays(mode: number, first: number, count: number): void {
        if (first < 0 || count < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        if (!count || !this.hasVertexInput()) {
            return;
        }
        const host = this.requireHost();
        if (mode === E.GL_QUADS) {
            // GL_QUADS (the 647 GL toolkit's billboards and particles): two triangles per quad,
            // 0 1 2 and 0 2 3 as in immediate mode, which keeps the winding; leftover vertices draw nothing.
            const quads = count >> 2;
            if (quads === 0) {
                return;
            }
            let quad = this.quadElementBuffer;
            if (quad === null) {
                quad = new BufferObject(0, this.staticStores);
                this.quadElementBuffer = quad;
            }
            if (quads > this.quadCapacity) {
                const capacity = Math.max(16, quads, this.quadCapacity * 2);
                const indices = capacity * 4 <= 65536 ? new Uint16Array(capacity * 6) : new Uint32Array(capacity * 6);
                for (let q = 0; q < capacity; q++) {
                    const v = q * 4,
                        i = q * 6;
                    indices[i] = v;
                    indices[i + 1] = v + 1;
                    indices[i + 2] = v + 2;
                    indices[i + 3] = v;
                    indices[i + 4] = v + 2;
                    indices[i + 5] = v + 3;
                }
                quad.setData(indices.byteLength, new Uint8Array(indices.buffer), E.GL_STATIC_DRAW, E.GL_ELEMENT_ARRAY_BUFFER);
                this.quadCapacity = capacity;
            }
            this.indexed.draw(this, host, quads * 6, 0n, this.quadCapacity * 4 <= 65536 ? 2 : 4, 'triangle-list', first, quad);
            return;
        }
        if (mode === E.GL_TRIANGLE_FAN) {
            if (count < 3) {
                return;
            }
            let fan = this.fanElementBuffer;
            if (fan === null) {
                fan = new BufferObject(0, this.staticStores);
                this.fanElementBuffer = fan;
            }
            if (count > this.fanCapacity) {
                const capacity = Math.max(4, count, this.fanCapacity * 2);
                const indices = capacity <= 65536 ? new Uint16Array((capacity - 2) * 3) : new Uint32Array((capacity - 2) * 3);
                for (let i = 0; i < capacity - 2; i++) {
                    indices[i * 3 + 1] = i + 1;
                    indices[i * 3 + 2] = i + 2;
                }
                fan.setData(indices.byteLength, new Uint8Array(indices.buffer), E.GL_STATIC_DRAW, E.GL_ELEMENT_ARRAY_BUFFER);
                this.fanCapacity = capacity;
            }
            this.indexed.draw(this, host, (count - 2) * 3, 0n, this.fanCapacity <= 65536 ? 2 : 4, 'triangle-list', first, fan);
            return;
        }
        const topology = mode === E.GL_TRIANGLES ? 'triangle-list' : mode === E.GL_TRIANGLE_STRIP ? 'triangle-strip' : mode === E.GL_LINES ? 'line-list' : mode === E.GL_LINE_STRIP ? 'line-strip' : mode === E.GL_POINTS ? 'point-list' : null;
        if (!topology) {
            throw unsupported('glDrawArrays mode', mode);
        }
        this.indexed.draw(this, host, count, first, 2, topology);
    }

    // D3DTSS_TEXCOORDINDEX selects the input independently of the sampler stage.
    setTextureCoordinateIndex(stage: number, index: number): void {
        this.state.units[stage].coordinateIndex = index;
    }

    drawDirect3DIndices(primitive: number, baseVertex: number, firstIndex: number, primitives: number, indexBytes = 2): void {
        if (primitives === 0 || !this.hasVertexInput()) {
            return;
        }
        const host = this.requireHost();
        if (primitive === 6) {
            if (indexBytes !== 2) {
                throw new GlUnsupported('32-bit indexed triangle fan');
            }
            const elem = this.boundElementBuffer;
            if (elem === null) {
                throw new GlUnsupported('indexed draw offset without an element buffer');
            }
            const indices = elem.data;
            const outCount = primitives * 3;
            let data = this.fanScratchU16;
            if (data === null || data.length < outCount) {
                data = new Uint16Array(Math.max(outCount, 96));
                this.fanScratchU16 = data;
                this.fanScratchBytes = new Uint8Array(data.buffer);
            }
            const firstByte = firstIndex * 2;
            const first = indices[firstByte] | (indices[firstByte + 1] << 8);
            for (let i = 0; i < primitives; i++) {
                const off = firstByte + (i + 1) * 2;
                data[i * 3] = first;
                data[i * 3 + 1] = indices[off] | (indices[off + 1] << 8);
                data[i * 3 + 2] = indices[off + 2] | (indices[off + 3] << 8);
            }
            const bytes = requireNonNull(this.fanScratchBytes);
            this.indexed.drawClientIndexBytes(this, host, outCount, bytes.subarray(0, outCount * 2), 2, 'triangle-list', baseVertex);
            return;
        }
        const count = primitive === 4 ? primitives * 3 : primitive === 2 ? primitives * 2 : primitive === 5 ? primitives + 2 : primitive === 3 ? primitives + 1 : primitives;
        const topology = primitive === 4 ? 'triangle-list' : primitive === 5 ? 'triangle-strip' : primitive === 2 ? 'line-list' : primitive === 3 ? 'line-strip' : 'point-list';
        this.indexed.drawOffset(this, host, count, firstIndex * indexBytes, indexBytes, topology, baseVertex);
    }

    /**
     * jagdx's solid fills and lines (Direct3DDevice.drawSolid): `count` untextured vertices already in clip space, all
     * of one colour, drawn by the immediate renderer so that successive ones join one draw.
     */
    drawDirect3DSolid(mode: GLenum, clip: Float64Array, count: number, colour: Float32Array): void {
        if (this.compiling !== null || !this.immediate.isIdle()) {
            throw new GlUnsupported('Direct3D draw inside a display list or glBegin');
        }
        this.immediate.drawSolid(this, this.requireHost(), mode, clip, count, colour);
    }

    setDirect3DProgram(program: TranslatedProgram | null): void {
        if (this.direct3DProgram === program) {
            return;
        }
        this.direct3DProgram = program;
        this.state.uniformRevision++;
    }

    /**
     * The program indexed draws run, translated: jagdx's Direct3D shaders, else the GLSL program in use when it
     * has a vertex shader, else the bound ARB vertex program while GL_VERTEX_PROGRAM_ARB is enabled.
     */
    translatedProgram(): TranslatedProgram | null | undefined {
        if (this.direct3DProgram !== null) {
            return this.direct3DProgram;
        }
        const glsl = this.glslProgram;
        if (glsl !== null && glsl.hasVertexShader()) {
            const program = glsl.indexedProgram();
            if (program) {
                return program;
            }
            this.state.setError(E.GL_INVALID_OPERATION);
            return undefined;
        }
        if ((this.state.enabled.mask & ServerFlag.VertexProgram) === 0) {
            return null;
        }
        const program = this.programs.get(this.state.vertexProgramBinding)?.translated;
        if (program == null) {
            throw new GlUnsupported('indexed draw with an unloaded vertex program');
        }
        return program;
    }

    /**
     * What a shader sampler of `dimension` on texture unit `unit` reads: the texture bound to that target, when
     * complete. Shaders ignore the fixed-function target enables.
     */
    samplerTexture(unit: number, dimension: SamplerDimension | undefined): TextureObject | null {
        if (dimension === undefined) {
            return null;
        }
        const target = dimension === SamplerDimension.Cube ? E.GL_TEXTURE_CUBE_MAP : dimension === SamplerDimension.ThreeD ? E.GL_TEXTURE_3D : E.GL_TEXTURE_2D;
        const u = this.state.units[unit];
        const slot = textureTargetSlot(target);
        const t = u.boundObjects[slot] ?? this.defaultTextureBySlot[slot];
        if (!t.isComplete()) {
            throw new GlUnsupported('shader samples texture unit ' + unit + ' without a complete ' + (dimension === SamplerDimension.Cube ? 'cube' : dimension === SamplerDimension.ThreeD ? '3d' : '2d') + ' texture');
        }
        return t;
    }

    direct3DConstantsChanged(): void {
        this.state.uniformRevision++;
    }

    bufferBytes(name: number): Uint8Array | null {
        return this.getBuffer(name)?.data ?? null;
    }

    // javax.media.opengl.GL.glDrawElements(IIILjava/nio/Buffer;)V
    glDrawElements(mode: GLenum, count: GLsizei, type: GLenum, indices: Buffer | null): void;

    // javax.media.opengl.GL.glDrawElements(IIIJ)V
    glDrawElements(mode: GLenum, count: GLsizei, type: GLenum, indices_buffer_offset: bigint): void;

    glDrawElements(mode: GLenum, count: GLsizei, type: GLenum, indices: Buffer | null | bigint): void {
        if (mode !== E.GL_TRIANGLES) {
            throw unsupported('glDrawElements mode', mode);
        }
        if (type !== E.GL_UNSIGNED_INT && type !== E.GL_UNSIGNED_SHORT) {
            throw unsupported('glDrawElements type', type);
        }
        if (this.compilingList) {
            throw new GlUnsupported("glDrawElements inside a display list is outside the jar's inventory");
        }
        if (count < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        if (count === 0 || !this.hasVertexInput()) {
            return;
        }
        const indexBytes = type === E.GL_UNSIGNED_SHORT ? 2 : 4;
        if (typeof indices === 'bigint') {
            this.indexed.drawOffset(this, this.requireHost(), count, Number(indices), indexBytes);
            return;
        }
        this.indexed.draw(this, this.requireHost(), count, indices, indexBytes);
    }

    // javax.media.opengl.GL.glDrawPixels(IIIILjava/nio/Buffer;)V
    glDrawPixels(width: GLsizei, height: GLsizei, format: GLenum, type: GLenum, pixels: Buffer | null): void {
        if (format !== E.GL_BGRA) {
            throw unsupported('glDrawPixels format', format);
        }
        if (type !== E.GL_UNSIGNED_BYTE && type !== E.GL_UNSIGNED_INT_8_8_8_8_REV) {
            throw unsupported('glDrawPixels type', type);
        }
        if (this.compilingList) {
            throw new GlUnsupported("glDrawPixels inside a display list is outside the jar's inventory");
        }
        if (!this.drawPixelRect(width, height)) {
            return;
        }
        const store = this.state.pixelStore;
        const bgra = unpackImage(clientBytes(requireNonNull(pixels)), width, height, 1, 4, {
            alignment: requireNonNull(store.get(E.GL_UNPACK_ALIGNMENT)),
            rowLength: requireNonNull(store.get(E.GL_UNPACK_ROW_LENGTH)),
            skipRows: requireNonNull(store.get(E.GL_UNPACK_SKIP_ROWS)),
            skipPixels: requireNonNull(store.get(E.GL_UNPACK_SKIP_PIXELS))
        });
        const swapWord = type === E.GL_UNSIGNED_INT_8_8_8_8_REV && store.get(E.GL_UNPACK_SWAP_BYTES) !== 0;
        if (swapWord) {
            for (let i = 0; i < bgra.length; i += 4) {
                const a = bgra[i],
                    b = bgra[i + 1];
                bgra[i] = bgra[i + 3];
                bgra[i + 1] = bgra[i + 2];
                bgra[i + 2] = b;
                bgra[i + 3] = a;
            }
        }
        const host = this.requireHost();
        const targets = host.targets();
        const source = host.gpu.device.createTexture({ label: 'gl-draw-pixels', size: [width, height], format: 'bgra8unorm', usage: GPUTextureUsage.COPY_DST | GPUTextureUsage.TEXTURE_BINDING });
        host.gpu.device.queue.writeTexture({ texture: source }, bgra, { bytesPerRow: width * 4 }, [width, height]);
        host.gpu.retire(source);
        transferPixels(this.state, targets, source, 0, 0, width, height, false, targets.alphaBits === 0);
    }

    // javax.media.opengl.GL.glEnable(I)V
    glEnable(cap: GLenum): void {
        this.checkCap(cap, true);
        if (this.compiling === null) {
            this.state.setEnabled(cap, true);
        } else {
            this.pushCompiled(this.state.setEnabled.bind(this.state, cap, true));
        }
    }

    // javax.media.opengl.GL.glEnableClientState(I)V
    glEnableClientState(array: GLenum): void {
        const pointer = this.clientArray(array);
        if (!pointer.enabled) {
            pointer.enabled = true;
            this.indexed.invalidateVertexInput();
        }
    }

    // javax.media.opengl.GL.glEnd()V
    glEnd(): void {
        if (this.compiling === null) {
            this.immediate.end(this, this.host);
        } else {
            const f = this.compiling.fast;
            if (f !== null && f !== undefined) {
                if (f.stage === 1) {
                    f.stage = 2;
                } else {
                    this.compiling.fast = null;
                }
            }
            this.compiling.commands.push(this.endImmediate.bind(this));
        }
    }

    private endImmediate(): void {
        this.immediate.end(this, this.host);
    }

    // javax.media.opengl.GL.glEndList()V
    glEndList(): void {
        const c = this.compiling;
        if (c === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        this.lists.set(c.name, c.commands);
        const f = c.fast;
        if (f !== null && f !== undefined && f.stage === 2 && f.hasVertexTex.length > 0) {
            this.fastLists.set(c.name, {
                mode: f.mode,
                vertexCount: f.hasVertexTex.length,
                hasTexCoord: f.hasTexCoord,
                allTexCoords: f.allTexCoords,
                lastS: f.curS,
                lastT: f.curT,
                vertices: new Float32Array(f.vertices),
                hasVertexTex: new Uint8Array(f.hasVertexTex)
            });
        } else {
            this.fastLists.delete(c.name);
        }
        this.compiling = null;
    }

    // javax.media.opengl.GL.glFogf(IF)V
    glFogf(pname: GLenum, param: GLfloat): void {
        const v = Math.fround(param);
        if (pname === E.GL_FOG_MODE) {
            this.glFogi(pname, v | 0);
            return;
        }
        if (pname !== E.GL_FOG_DENSITY && pname !== E.GL_FOG_START && pname !== E.GL_FOG_END) {
            throw unsupported('glFogf pname', pname);
        }
        if (this.compiling === null) {
            this.state.setFogScalar(pname, v);
        } else {
            this.pushCompiled(() => this.state.setFogScalar(pname, v));
        }
    }

    // javax.media.opengl.GL.glFogfv(I[FI)V
    glFogfv(pname: GLenum, params: Float32Array | null, params_offset: number): void {
        checkArrayOffset(params, params_offset, 'params_offset');
        const array = requireNonNull(params);
        if (pname === E.GL_FOG_COLOR) {
            if (this.compiling === null) {
                this.state.setFogColor(array, params_offset);
            } else {
                const c = this.floatArgument(array, params_offset, 4);
                this.pushCompiled(() => this.state.setFogColor(c, 0));
            }
            return;
        }
        if (params_offset < 0 || params_offset >= array.length) {
            throw new RangeError('GL read 1 floats at ' + params_offset + ' of a float[' + array.length + ']');
        }
        this.glFogf(pname, array[params_offset]);
    }

    // javax.media.opengl.GL.glFogi(II)V
    glFogi(pname: GLenum, param: GLint): void {
        if (pname === E.GL_FOG_MODE) {
            if (param !== E.GL_LINEAR) {
                throw unsupported('FOG_MODE', param);
            }
            if (this.compiling === null) {
                this.state.setFogScalar(pname, param);
            } else {
                this.pushCompiled(() => this.state.setFogScalar(pname, param));
            }
            return;
        }
        if (pname !== E.GL_FOG_DENSITY && pname !== E.GL_FOG_START && pname !== E.GL_FOG_END) {
            throw unsupported('glFogi pname', pname);
        }
        if (this.compiling === null) {
            this.state.setFogScalar(pname, param);
        } else {
            this.pushCompiled(() => this.state.setFogScalar(pname, param));
        }
    }

    // javax.media.opengl.GL.glGenBuffersARB(I[II)V
    glGenBuffersARB(n: GLsizei, ids: Int32Array | null, ids_offset: number): void {
        rangeCheck(ids, ids_offset, n);
        checkArrayOffset(ids, ids_offset, 'ids_offset');
        this.checkAvailable('glGenBuffersARB');
        for (let i = 0; i < n; i++) {
            arrayPutI32(ids, ids_offset + i, this.nextBuffer++);
        }
    }

    // javax.media.opengl.GL.glGenLists(I)I
    glGenLists(range: GLsizei): GLuint {
        if (range < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
        }
        if (range <= 0) {
            return 0;
        }
        const base = this.nextList;
        this.nextList = (this.nextList + range) | 0;
        for (let i = 0; i < range; i++) {
            const id = (base + i) | 0;
            this.lists.set(id, []);
            this.fastLists.delete(id);
        }
        return base;
    }

    // javax.media.opengl.GL.glGenProgramsARB(I[II)V
    glGenProgramsARB(n: GLsizei, ids: Int32Array | null, ids_offset: number): void {
        rangeCheck(ids, ids_offset, n);
        checkArrayOffset(ids, ids_offset, 'ids_offset');
        this.checkAvailable('glGenProgramsARB');
        for (let i = 0; i < n; i++) {
            arrayPutI32(ids, ids_offset + i, this.nextProgram++);
        }
    }

    // javax.media.opengl.GL.glDeleteProgramsARB(I[II)V
    glDeleteProgramsARB(n: GLsizei, ids: Int32Array | null, ids_offset: number): void {
        rangeCheck(ids, ids_offset, n);
        checkArrayOffset(ids, ids_offset, 'ids_offset');
        this.checkAvailable('glDeleteProgramsARB');
        for (let i = 0; i < n; i++) {
            const name = arrayAtI32(ids, ids_offset + i);
            if (name === 0 || !this.programs.delete(name)) {
                continue;
            }
            // GL: deleting the bound program binds program 0.
            if (this.state.vertexProgramBinding === name) {
                this.state.vertexProgramBinding = 0;
                this.state.uniformRevision++;
            }
        }
    }

    // javax.media.opengl.GL.glGenTextures(I[II)V
    glGenTextures(n: GLsizei, textures: Int32Array | null, textures_offset: number): void {
        rangeCheck(textures, textures_offset, n);
        checkArrayOffset(textures, textures_offset, 'textures_offset');
        for (let i = 0; i < n; i++) {
            arrayPutI32(textures, textures_offset + i, this.nextTexture++);
        }
    }

    // javax.media.opengl.GL.glGetFloatv(ILjava/nio/FloatBuffer;)V
    glGetFloatv(pname: GLenum, params: FloatBuffer | null): void;

    // javax.media.opengl.GL.glGetFloatv(I[FI)V
    glGetFloatv(pname: GLenum, params: Float32Array | null, params_offset: number): void;

    glGetFloatv(pname: GLenum, params: FloatBuffer | Float32Array | null, params_offset?: number): void {
        const bits = this.floatAnswer(pname);
        if (params_offset === undefined) {
            // The FloatBuffer form writes from the buffer's position on; the position does not move.
            const buffer = requireNonNull(params instanceof Float32Array ? null : params);
            if (bits === null) {
                return;
            }
            for (let i = 0; i < bits.length; i++) {
                buffer.put(buffer.position() + i, bitsToFloat(bits[i]));
            }
            return;
        }
        const array = params instanceof FloatBuffer ? null : params;
        checkArrayOffset(array, params_offset, 'params_offset');
        if (bits === null) {
            return;
        }
        const target = requireNonNull(array);
        const raw = new Uint32Array(target.buffer, target.byteOffset, target.length);
        for (let i = 0; i < bits.length; i++) {
            arrayPutF32(target, params_offset + i, bitsToFloat(bits[i])); // the Java array store checks
            raw[params_offset + i] = bits[i]; // exact bits, NaN payloads included
        }
    }

    // The binary32 bits glGetFloatv writes for pname, or null when it writes nothing. LIGHT_MODEL_AMBIENT is the
    // mirror's state; everything else is the profile's static answer, as NullGL gives it.
    private floatAnswer(pname: number): number[] | null {
        if (pname === E.GL_DEPTH_RANGE || pname === E.GL_BLEND_COLOR) {
            const floats = pname === E.GL_DEPTH_RANGE ? Float32Array.of(this.state.depthNear, this.state.depthFar) : this.state.blendColor;
            return [...new Uint32Array(floats.buffer, floats.byteOffset, floats.length)];
        }
        if (pname === E.GL_LIGHT_MODEL_AMBIENT) {
            const a = this.state.lightModelAmbient;
            return [...new Uint32Array(a.buffer, a.byteOffset, 4)];
        }
        if (pname === E.GL_MODELVIEW_MATRIX) {
            const m = this.state.modelview;
            return [...new Uint32Array(m.buffer, m.byteOffset, 16)];
        }
        const values = this.profile.floats[String(pname)];
        return values === undefined ? null : values.map(v => parseInt(v, 16) >>> 0);
    }

    // javax.media.opengl.GL.glGetIntegerv(I[II)V
    glGetIntegerv(pname: GLenum, params: Int32Array | null, params_offset: number): void {
        checkArrayOffset(params, params_offset, 'params_offset');
        let values: readonly number[] | undefined;
        const s = this.state;
        if (pname === E.GL_DRAW_BUFFER) {
            values = [this.drawFramebuffer?.drawBuffer ?? s.drawBuffer];
        } else if (pname === E.GL_READ_BUFFER) {
            values = [this.readFramebuffer?.readBuffer ?? s.readBuffer];
        } else if (pname === E.GL_VIEWPORT) {
            values = [s.viewport[0] - this.captureDx, s.viewport[1] - this.captureDy, s.viewport[2], s.viewport[3]];
        } else if (pname === E.GL_STENCIL_BITS || pname === E.GL_STENCIL_REF) {
            values = [0];
        } else if (pname === E.GL_STENCIL_TEST) {
            values = [Number(s.isEnabled(pname))];
        } else if (pname === E.GL_NUM_COMPRESSED_TEXTURE_FORMATS) {
            values = [4];
        } else if (pname === E.GL_COMPRESSED_TEXTURE_FORMATS) {
            values = [E.GL_COMPRESSED_RGB_S3TC_DXT1_EXT, E.GL_COMPRESSED_RGBA_S3TC_DXT1_EXT, E.GL_COMPRESSED_RGBA_S3TC_DXT3_EXT, E.GL_COMPRESSED_RGBA_S3TC_DXT5_EXT];
        } else if (pname === E.GL_MAX_VERTEX_ATTRIBS) {
            values = [s.genericArrays.length];
        } else if (pname === E.GL_STENCIL_FUNC) {
            values = [s.stencilFunc];
        } else if (pname === E.GL_STENCIL_VALUE_MASK) {
            values = [s.stencilMask];
        } else if (pname === E.GL_STENCIL_FAIL) {
            values = [s.stencilFail];
        } else if (pname === E.GL_STENCIL_PASS_DEPTH_FAIL) {
            values = [s.stencilDepthFail];
        } else if (pname === E.GL_STENCIL_PASS_DEPTH_PASS) {
            values = [s.stencilDepthPass];
        } else if (pname === E.GL_PROGRAM_ERROR_POSITION_ARB) {
            values = [this.programErrorPosition];
        } else if (s.pixelStore.has(pname)) {
            values = [requireNonNull(s.pixelStore.get(pname))];
        } else {
            values = this.profile.integers[String(pname)];
        }
        if (values === undefined) {
            return;
        }
        for (let i = 0; i < values.length; i++) {
            arrayPutI32(params, params_offset + i, values[i]);
        }
    }

    // javax.media.opengl.GL.glGetString(I)Ljava/lang/String;
    glGetString(name: GLenum): string | null {
        const value = this.profile.strings[String(name)];
        return value === undefined ? null : value;
    }

    // javax.media.opengl.GL.glGetTexLevelParameteriv(III[II)V
    // Proxy targets answer by the proxy rule (as NullGL). Real targets answer from the bound object's image (the jar
    // and JOGL's GLU only ever query proxies).
    glGetTexLevelParameteriv(target: GLenum, level: GLint, pname: GLenum, params: Int32Array | null, params_offset: number): void {
        checkArrayOffset(params, params_offset, 'params_offset');
        arrayPutI32(params, params_offset, this.texLevelParameter(target, level, pname));
    }

    // OpenGL 2.1 glGetTexLevelParameter{if}v, shared by JOGL and jaggl.
    texLevelParameter(target: number, level: number, pname: number): number {
        if (target === PROXY_TEXTURE_1D || target === PROXY_TEXTURE_2D || target === PROXY_TEXTURE_3D || target === PROXY_TEXTURE_CUBE_MAP) {
            return this.proxyQuery(target, level, pname);
        }
        const objTarget: number = isCubeFace(target) ? E.GL_TEXTURE_CUBE_MAP : target;
        if (!isTextureTarget(objTarget)) {
            return 0;
        }
        const img = this.boundTexture(objTarget).images[isCubeFace(target) ? cubeFaceIndex(target) : 0].get(level);
        if (img === undefined) {
            return 0;
        }
        if (pname === E.GL_TEXTURE_WIDTH) {
            return img.width;
        }
        if (pname === E.GL_TEXTURE_HEIGHT) {
            return img.height;
        }
        if (pname === E.GL_TEXTURE_DEPTH) {
            return img.depth;
        }
        if (pname === E.GL_TEXTURE_INTERNAL_FORMAT) {
            return img.requestedFormat ?? img.internalFormat;
        }
        if (pname === E.GL_TEXTURE_BORDER) {
            return img.border;
        }
        if (pname === E.GL_TEXTURE_COMPRESSED) {
            return Number(s3tcBlockBytes(img.internalFormat) !== 0);
        }
        if (pname === E.GL_TEXTURE_COMPRESSED_IMAGE_SIZE) {
            const block = s3tcBlockBytes(img.internalFormat);
            if (!block) {
                this.state.setError(E.GL_INVALID_OPERATION);
            }
            return Math.ceil(img.width / 4) * Math.ceil(img.height / 4) * block;
        }
        return 0;
    }

    // javax.media.opengl.GL.glHint(II)V
    glHint(target: GLenum, mode: GLenum): void {
        if (target !== E.GL_FOG_HINT) {
            throw unsupported('glHint target', target);
        }
        if (mode !== E.GL_FASTEST) {
            throw unsupported('glHint mode', mode);
        }
        this.emit(() => {
            this.state.fogHint = mode;
        });
    }

    // javax.media.opengl.GL.glInterleavedArrays(IILjava/nio/Buffer;)V
    glInterleavedArrays(format: GLenum, stride: GLsizei, pointer: Buffer | null): void;

    // javax.media.opengl.GL.glInterleavedArrays(IIJ)V
    glInterleavedArrays(format: GLenum, stride: GLsizei, pointer_buffer_offset: bigint): void;

    // GL 2.1 2.8 table 2.5: C4UB_V3F enables colour (4 ubyte at 0) and vertex (3 float at 4), stride 16; T2F_V3F
    // enables texcoord (2 float at 0, client-active unit) and vertex (3 float at 8), stride 20; both disable the
    // arrays their format lacks (normal; texcoord or colour). Client state: not compiled.
    glInterleavedArrays(format: GLenum, stride: GLsizei, pointer: Buffer | null | bigint): void {
        if (format !== E.GL_C4UB_V3F && format !== E.GL_T2F_V3F) {
            throw unsupported('glInterleavedArrays format', format);
        }
        if (stride < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const s = this.state;
        const c4ub = format === E.GL_C4UB_V3F;
        const step = stride !== 0 ? stride : c4ub ? 16 : 20;
        const vbo = typeof pointer === 'bigint';
        const base = vbo ? Number(pointer) : 0;
        const client = vbo ? null : pointer;
        const binding = s.arrayBufferBinding;
        const tex = s.texCoordArrays[s.clientActiveTexture];
        this.indexed.invalidateVertexInput();
        s.normalArray.enabled = false;
        if (c4ub) {
            tex.enabled = false;
            s.colorArray.enabled = true;
            s.colorArray.set(4, E.GL_UNSIGNED_BYTE, step, binding, base, client);
            s.vertexArray.enabled = true;
            s.vertexArray.set(3, E.GL_FLOAT, step, binding, base + 4, client);
        } else {
            s.colorArray.enabled = false;
            tex.enabled = true;
            tex.set(2, E.GL_FLOAT, step, binding, base, client);
            s.vertexArray.enabled = true;
            s.vertexArray.set(3, E.GL_FLOAT, step, binding, base + 8, client);
        }
    }

    // javax.media.opengl.GL.glLightModelfv(I[FI)V
    glLightModelfv(pname: GLenum, params: Float32Array | null, params_offset: number): void {
        checkArrayOffset(params, params_offset, 'params_offset');
        if (pname !== E.GL_LIGHT_MODEL_AMBIENT) {
            throw unsupported('glLightModelfv pname', pname);
        }
        // NullGL changes LIGHT_MODEL_AMBIENT only for 0 <= offset <= length - 4.
        if (params === null || params_offset < 0 || params_offset > params.length - 4) {
            return;
        }
        if (this.compiling === null) {
            this.state.setLightModelAmbient(params, params_offset);
        } else {
            const v = this.floatArgument(params, params_offset, 4);
            this.pushCompiled(() => this.state.setLightModelAmbient(v, 0));
        }
    }

    setPointLightRange(slot: number, range: number): void {
        if (this.state.lights[slot].range !== range) {
            this.state.lights[slot].range = range;
            this.state.uniformRevision++;
        }
    }

    // javax.media.opengl.GL.glLightf(IIF)V
    glLightf(light: GLenum, pname: GLenum, param: GLfloat): void {
        const i = this.lightIndex(light);
        if (pname !== E.GL_CONSTANT_ATTENUATION && pname !== E.GL_LINEAR_ATTENUATION && pname !== E.GL_QUADRATIC_ATTENUATION) {
            throw unsupported('glLightf pname', pname);
        }
        const v = Math.fround(param);
        if (this.compiling === null) {
            this.state.setLightScalar(i, pname, v);
        } else {
            this.pushCompiled(() => this.state.setLightScalar(i, pname, v));
        }
    }

    // javax.media.opengl.GL.glLightfv(II[FI)V
    glLightfv(light: GLenum, pname: GLenum, params: Float32Array | null, params_offset: number): void {
        checkArrayOffset(params, params_offset, 'params_offset');
        const i = this.lightIndex(light);
        if (pname !== E.GL_AMBIENT && pname !== E.GL_DIFFUSE && pname !== E.GL_POSITION) {
            throw unsupported('glLightfv pname', pname);
        }
        const src = requireNonNull(params);
        if (this.compiling === null) {
            this.state.setLightVector(i, pname, src, params_offset);
        } else {
            this.pushCompiled(this.state.setLightVector.bind(this.state, i, pname, this.floatArgument(src, params_offset, 4), 0));
        }
    }

    // javax.media.opengl.GL.glLoadIdentity()V
    glLoadIdentity(): void {
        if (this.compiling === null) {
            this.state.loadIdentity();
        } else {
            this.pushCompiled(this.state.loadIdentity.bind(this.state));
        }
    }

    // javax.media.opengl.GL.glLoadMatrixf([FI)V
    glLoadMatrixf(m: Float32Array | null, m_offset: number): void {
        checkArrayOffset(m, m_offset, 'm_offset');
        const src = requireNonNull(m);
        if (this.compiling === null) {
            this.state.loadMatrix(src, m_offset);
        } else {
            this.pushCompiled(this.state.loadMatrix.bind(this.state, this.floatArgument(src, m_offset, 16), 0));
        }
    }

    glMultMatrixf(m: Float32Array | null, offset: number): void {
        checkArrayOffset(m, offset, 'm_offset');
        const src = requireNonNull(m);
        if (this.compiling === null) {
            this.state.multMatrix(offset === 0 ? src : src.subarray(offset, offset + 16));
        } else {
            this.pushCompiled(this.state.multMatrix.bind(this.state, this.floatArgument(src, offset, 16)));
        }
    }

    // javax.media.opengl.GL.glMatrixMode(I)V
    glMatrixMode(mode: GLenum): void {
        if (mode !== E.GL_MODELVIEW && mode !== E.GL_PROJECTION && mode !== E.GL_TEXTURE) {
            throw unsupported('glMatrixMode', mode);
        }
        if (this.compiling === null) {
            this.state.setMatrixMode(mode);
        } else {
            this.pushCompiled(this.state.setMatrixMode.bind(this.state, mode));
        }
    }

    // javax.media.opengl.GL.glMultiTexCoord2f(IFF)V
    glMultiTexCoord2f(target: GLenum, s: GLfloat, t: GLfloat): void {
        this.checkAvailable('glMultiTexCoord2f');
        const unit = this.unitOf(target, 'glMultiTexCoord2f');
        const ss = Math.fround(s),
            tt = Math.fround(t);
        if (this.compiling === null) {
            this.setTexCoord(unit, ss, tt);
        } else {
            this.pushCompiled(this.setTexCoord.bind(this, unit, ss, tt));
        }
    }

    private setTexCoord(unit: number, s: number, t: number): void {
        if (unit >= this.state.unitCount) {
            this.state.setError(E.GL_INVALID_ENUM);
            return;
        }
        const coord = this.state.units[unit].texCoord;
        if (Object.is(coord[0], s) && Object.is(coord[1], t) && Object.is(coord[2], 0) && coord[3] === 1) {
            return;
        }
        this.state.uniformRevision++;
        coord[0] = s;
        coord[1] = t;
        coord[2] = 0;
        coord[3] = 1;
    }

    // (s, t, r) coordinates: 3D textures (GLNormalMapGenerator) and cube map directions (GLEnvironmentBlendedMap).
    glTexCoord3f(s: GLfloat, t: GLfloat, r: GLfloat): void {
        this.texCoord3(0, Math.fround(s), Math.fround(t), Math.fround(r));
    }

    glTexCoord3i(s: GLint, t: GLint, r: GLint): void {
        this.texCoord3(0, s, t, r);
    }

    glMultiTexCoord3f(target: GLenum, s: GLfloat, t: GLfloat, r: GLfloat): void {
        this.texCoord3(this.unitOf(target, 'glMultiTexCoord3f'), Math.fround(s), Math.fround(t), Math.fround(r));
    }

    glMultiTexCoord3i(target: GLenum, s: GLint, t: GLint, r: GLint): void {
        this.texCoord3(this.unitOf(target, 'glMultiTexCoord3i'), s, t, r);
    }

    private texCoord3(unit: number, s: number, t: number, r: number): void {
        if (this.compiling === null) {
            this.setTexCoord3(unit, s, t, r);
            return;
        }
        this.compiling.fast = null;
        this.compiling.commands.push(this.setTexCoord3.bind(this, unit, s, t, r));
    }

    private setTexCoord3(unit: number, s: number, t: number, r: number): void {
        if (unit >= this.state.unitCount) {
            this.state.setError(E.GL_INVALID_ENUM);
            return;
        }
        const coord = this.state.units[unit].texCoord;
        if (Object.is(coord[0], s) && Object.is(coord[1], t) && Object.is(coord[2], r) && coord[3] === 1) {
            return;
        }
        this.state.uniformRevision++;
        coord[0] = s;
        coord[1] = t;
        coord[2] = r;
        coord[3] = 1;
    }

    // javax.media.opengl.GL.glNewList(II)V
    glNewList(list: GLuint, mode: GLenum): void {
        if (mode === E.GL_COMPILE_AND_EXECUTE) {
            throw unsupported('glNewList mode', mode);
        }
        if (mode !== E.GL_COMPILE) {
            this.state.setError(E.GL_INVALID_ENUM);
            return;
        }
        if (list === 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        if (this.compiling !== null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        this.compiling = {
            name: list,
            commands: [],
            fast: {
                stage: 0,
                mode: 0,
                hasTexCoord: false,
                allTexCoords: true,
                pendingTex: false,
                curS: 0,
                curT: 0,
                vertices: [],
                hasVertexTex: []
            }
        };
    }

    // javax.media.opengl.GL.glNormalPointer(IILjava/nio/Buffer;)V
    glNormalPointer(type: GLenum, stride: GLsizei, ptr: Buffer | null): void;

    // javax.media.opengl.GL.glNormalPointer(IIJ)V
    glNormalPointer(type: GLenum, stride: GLsizei, ptr_buffer_offset: bigint): void;

    glNormalPointer(type: GLenum, stride: GLsizei, ptr: Buffer | null | bigint): void {
        if (type !== E.GL_FLOAT) {
            throw unsupported('glNormalPointer type', type);
        }
        this.setPointer(this.state.normalArray, 3, type, stride, ptr);
    }

    // javax.media.opengl.GL.glOrtho(DDDDDD)V
    glOrtho(left: GLdouble, right: GLdouble, bottom: GLdouble, top: GLdouble, zNear: GLdouble, zFar: GLdouble): void {
        if (this.compiling === null) {
            this.state.ortho(left, right, bottom, top, zNear, zFar);
        } else {
            this.pushCompiled(() => this.state.ortho(left, right, bottom, top, zNear, zFar));
        }
    }

    // javax.media.opengl.GL.glPixelStorei(II)V
    // Client state: not compiled. The packed pixel blit uses byte swapping. Bitmaps are outside the inventory.
    glPixelStorei(pname: GLenum, param: GLint): void {
        if (!PIXEL_STORE.has(pname)) {
            throw unsupported('glPixelStorei pname', pname);
        }
        if (pname === E.GL_UNPACK_LSB_FIRST && param !== 0) {
            throw unsupported('glPixelStorei(' + pname + ')', param);
        }
        if (pname === E.GL_UNPACK_SWAP_BYTES) {
            this.state.pixelStore.set(pname, param === 0 ? 0 : 1);
            return;
        }
        if (pname === E.GL_UNPACK_ALIGNMENT || pname === E.GL_PACK_ALIGNMENT) {
            if (param !== 1 && param !== 2 && param !== 4 && param !== 8) {
                this.state.setError(E.GL_INVALID_VALUE);
                return;
            }
        } else if (param < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        this.state.pixelStore.set(pname, param);
    }

    // javax.media.opengl.GL.glPixelZoom(FF)V
    glPixelZoom(xfactor: GLfloat, yfactor: GLfloat): void {
        const x = Math.fround(xfactor),
            y = Math.fround(yfactor);
        if (this.compiling === null) {
            this.state.pixelZoomX = x;
            this.state.pixelZoomY = y;
        } else {
            this.pushCompiled(() => {
                this.state.pixelZoomX = x;
                this.state.pixelZoomY = y;
            });
        }
    }

    // javax.media.opengl.GL.glPointParameterfARB(IF)V
    // Recorded with no effect on rendering: no points are drawn.
    glPointParameterfARB(pname: GLenum, param: GLfloat): void {
        this.checkAvailable('glPointParameterfARB');
        this.pointParameter(pname, Math.fround(param));
    }

    private pointParameter(pname: number, v: number): void {
        if (pname !== E.GL_POINT_SIZE_MIN && pname !== E.GL_POINT_SIZE_MAX && pname !== E.GL_POINT_FADE_THRESHOLD_SIZE) {
            throw unsupported('point parameter', pname);
        }
        this.emit(() => {
            if (v < 0) {
                this.state.setError(E.GL_INVALID_VALUE);
                return;
            }
            if (pname === E.GL_POINT_SIZE_MIN) {
                this.state.pointSizeMin = v;
            } else if (pname === E.GL_POINT_SIZE_MAX) {
                this.state.pointSizeMax = v;
            } else {
                this.state.pointFadeThreshold = v;
            }
        });
    }

    // javax.media.opengl.GL.glPointParameterfvARB(I[FI)V
    glPointParameterfvARB(pname: GLenum, v: Float32Array | null, v_offset: number): void {
        checkArrayOffset(v, v_offset, 'v_offset');
        this.checkAvailable('glPointParameterfvARB');
        if (pname === E.GL_POINT_DISTANCE_ATTENUATION) {
            const a = this.floatArgument(requireNonNull(v), v_offset, 3);
            this.emit(() => this.state.pointDistanceAttenuation.set(a));
            return;
        }
        this.pointParameter(pname, this.floatArgument(requireNonNull(v), v_offset, 1)[0]);
    }

    // javax.media.opengl.GL.glPolygonMode(II)V
    glPolygonMode(face: GLenum, mode: GLenum): void {
        if (face !== E.GL_FRONT) {
            throw unsupported('glPolygonMode face', face);
        }
        if (mode !== E.GL_FILL) {
            throw unsupported('glPolygonMode mode', mode);
        }
        if (this.compiling === null) {
            this.state.polygonModeFront = mode;
        } else {
            this.pushCompiled(() => {
                this.state.polygonModeFront = mode;
            });
        }
    }

    // javax.media.opengl.GL.glPopAttrib()V
    glPopAttrib(): void {
        if (this.compiling === null) {
            this.state.popAttrib();
        } else {
            this.pushCompiled(() => this.state.popAttrib());
        }
    }

    // javax.media.opengl.GL.glPopMatrix()V
    glPopMatrix(): void {
        if (this.compiling === null) {
            this.state.popMatrix();
        } else {
            this.pushCompiled(this.state.popMatrix.bind(this.state));
        }
    }

    // javax.media.opengl.GL.glProgramLocalParameter4fARB(IIFFFF)V
    glProgramLocalParameter4fARB(target: GLenum, index: GLuint, x: GLfloat, y: GLfloat, z: GLfloat, w: GLfloat): void {
        this.checkAvailable('glProgramLocalParameter4fARB');
        if (target !== E.GL_VERTEX_PROGRAM_ARB) {
            throw unsupported('glProgramLocalParameter4fARB target', target);
        }
        if (this.compiling !== null) {
            this.pushCompiled(this.execProgramLocal.bind(this, index, Float32Array.of(x, y, z, w)));
        } else {
            const v = this.programLocalScratch;
            v[0] = x;
            v[1] = y;
            v[2] = z;
            v[3] = w;
            this.execProgramLocal(index, v);
        }
    }

    private execProgramLocal(index: number, v: Float32Array): void {
        if (index < 0 || index >= PROGRAM_LOCAL_PARAMETERS) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        this.boundProgram().local.set(v, index * 4);
        this.state.uniformRevision++;
    }

    // javax.media.opengl.GL.glProgramLocalParameter4fvARB(IILjava/nio/FloatBuffer;)V
    glProgramLocalParameter4fvARB(target: GLenum, index: GLuint, params: FloatBuffer | null): void;

    // javax.media.opengl.GL.glProgramLocalParameter4fvARB(II[FI)V
    glProgramLocalParameter4fvARB(target: GLenum, index: GLuint, params: Float32Array | null, params_offset: number): void;

    glProgramLocalParameter4fvARB(target: GLenum, index: GLuint, params: FloatBuffer | Float32Array | null, params_offset?: number): void {
        if (params_offset !== undefined) {
            checkArrayOffset(params instanceof FloatBuffer ? null : params, params_offset, 'params_offset');
        }
        this.checkAvailable('glProgramLocalParameter4fvARB');
        if (target !== E.GL_VERTEX_PROGRAM_ARB) {
            throw unsupported('glProgramLocalParameter4fvARB target', target);
        }
        let v: Float32Array;
        if (params_offset === undefined) {
            // The FloatBuffer form reads 4 floats as stored from the buffer's position (GL's byte view).
            const buffer = requireNonNull(params instanceof Float32Array ? null : params);
            const pos = buffer.position();
            const remaining = (buffer.capacity() - pos) * 4;
            if (remaining < 16) {
                throw new RangeError('GL read 4 floats from a buffer holding ' + remaining + ' bytes');
            }
            const bytes = bufferByteView(buffer, pos, pos + 4);
            if (this.compiling !== null) {
                v = new Float32Array(bytes.slice().buffer);
            } else {
                this.programLocalBytes.set(bytes);
                v = this.programLocalScratch;
            }
        } else {
            v = this.floatArgument(requireNonNull(params instanceof FloatBuffer ? null : params), params_offset, 4);
        }
        if (this.compiling !== null) {
            this.pushCompiled(this.execProgramLocal.bind(this, index, v));
        } else {
            this.execProgramLocal(index, v);
        }
    }

    // javax.media.opengl.GL.glProgramStringARB(IIILjava/lang/String;)V
    glProgramStringARB(target: GLenum, format: GLenum, len: GLsizei, string: string | null): void {
        this.checkAvailable('glProgramStringARB');
        if (target !== E.GL_VERTEX_PROGRAM_ARB) {
            throw unsupported('glProgramStringARB target', target);
        }
        if (format !== E.GL_PROGRAM_FORMAT_ASCII_ARB) {
            throw unsupported('glProgramStringARB format', format);
        }
        const source = requireNonNull(string);
        void len;
        this.emit(() => {
            // Translated as the program it is (ArbVertexProgram.ts). A program the driver cannot run fails as
            // GL reports it: INVALID_OPERATION with the error position (glGetIntegerv) and string.
            const program = this.boundProgram();
            try {
                program.translated = translateArbVertexProgram(source, program.registers);
                program.source = source;
                this.programErrorPosition = -1;
                this.programErrorString = '';
            } catch (error) {
                if (!(error instanceof ArbProgramError)) {
                    throw error;
                }
                this.programErrorPosition = Math.max(0, error.position);
                this.programErrorString = error.message;
                this.state.setError(E.GL_INVALID_OPERATION);
                console.warn('[gl] ARB vertex program not supported: ' + error.message);
            }
            this.state.uniformRevision++;
        });
    }

    // javax.media.opengl.GL.glPushAttrib(I)V
    glPushAttrib(mask: GLbitfield): void {
        if ((mask & ~(E.GL_ENABLE_BIT | E.GL_FOG_BIT | E.GL_VIEWPORT_BIT)) !== 0 || mask === 0) {
            throw unsupported('glPushAttrib mask', mask);
        }
        if (this.compiling === null) {
            this.state.pushAttrib(mask);
        } else {
            this.pushCompiled(() => this.state.pushAttrib(mask));
        }
    }

    // javax.media.opengl.GL.glPushMatrix()V
    glPushMatrix(): void {
        if (this.compiling === null) {
            this.state.pushMatrix();
        } else {
            this.pushCompiled(this.state.pushMatrix.bind(this.state));
        }
    }

    // javax.media.opengl.GL.glRasterPos2i(II)V
    glRasterPos2i(x: GLint, y: GLint): void {
        this.emit(() => {
            if ((this.state.enabled.mask & ServerFlag.VertexProgram) !== 0) {
                throw notYet(DriverBatch.H2, 'glRasterPos2i under an ARB vertex program');
            }
            this.state.setRasterPos(x, y, 0, 1);
        });
    }

    // javax.media.opengl.GL.glReadBuffer(I)V
    glReadBuffer(mode: GLenum): void {
        if (this.readFramebuffer !== null) {
            if (mode !== E.GL_NONE && FramebufferObject.attachmentIndex(mode) < 0) {
                this.state.setError(E.GL_INVALID_OPERATION);
                return;
            }
            this.readFramebuffer.readBuffer = mode;
            return;
        }
        if (mode !== E.GL_FRONT && mode !== E.GL_BACK && mode !== E.GL_FRONT_LEFT && mode !== E.GL_BACK_LEFT) {
            throw unsupported('glReadBuffer', mode);
        }
        if (this.compiling === null) {
            this.state.readBuffer = mode;
        } else {
            this.pushCompiled(() => {
                this.state.readBuffer = mode;
            });
        }
    }

    // javax.media.opengl.GL.glRotatef(FFFF)V
    glRotatef(angle: GLfloat, x: GLfloat, y: GLfloat, z: GLfloat): void {
        if (this.compiling === null) {
            this.state.rotate(angle, x, y, z);
        } else {
            this.pushCompiled(this.state.rotate.bind(this.state, angle, x, y, z));
        }
    }

    // javax.media.opengl.GL.glScalef(FFF)V
    glScalef(x: GLfloat, y: GLfloat, z: GLfloat): void {
        if (this.compiling === null) {
            this.state.scale(x, y, z);
        } else {
            this.pushCompiled(this.state.scale.bind(this.state, x, y, z));
        }
    }

    private setScissor(x: number, y: number, width: number, height: number): void {
        if (width < 0 || height < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const sc = this.state.scissor;
        sc[0] = x + this.captureDx;
        sc[1] = y + this.captureDy;
        sc[2] = width;
        sc[3] = height;
    }

    // javax.media.opengl.GL.glScissor(IIII)V
    glScissor(x: GLint, y: GLint, width: GLsizei, height: GLsizei): void {
        if (this.compiling === null) {
            this.setScissor(x, y, width, height);
        } else {
            this.pushCompiled(() => this.setScissor(x, y, width, height));
        }
    }

    // javax.media.opengl.GL.glShadeModel(I)V
    glShadeModel(mode: GLenum): void {
        if (mode !== E.GL_SMOOTH) {
            throw unsupported('glShadeModel', mode);
        }
        if (this.compiling === null) {
            this.state.shadeModel = mode;
        } else {
            this.pushCompiled(() => {
                this.state.shadeModel = mode;
            });
        }
    }

    // javax.media.opengl.GL.glTexCoord2f(FF)V
    glTexCoord2f(s: GLfloat, t: GLfloat): void {
        const ss = Math.fround(s),
            tt = Math.fround(t);
        if (this.compiling === null) {
            this.setTexCoord(0, ss, tt);
        } else {
            const f = this.compiling.fast;
            if (f !== null && f !== undefined) {
                if (f.stage === 1) {
                    f.hasTexCoord = true;
                    f.pendingTex = true;
                    f.curS = ss;
                    f.curT = tt;
                } else {
                    this.compiling.fast = null;
                }
            }
            this.compiling.commands.push(this.setTexCoord.bind(this, 0, ss, tt));
        }
    }

    // javax.media.opengl.GL.glTexCoord2i(II)V
    glTexCoord2i(s: GLint, t: GLint): void {
        this.glTexCoord2f(s, t);
    }

    // javax.media.opengl.GL.glMultiTexCoord2i(III)V
    glMultiTexCoord2i(target: GLenum, s: GLint, t: GLint): void {
        this.glMultiTexCoord2f(target, s, t);
    }

    // javax.media.opengl.GL.glLineWidth(F)V
    glLineWidth(_width: GLfloat): void {
    }

    // javax.media.opengl.GL.glPointSize(F)V
    glPointSize(_size: GLfloat): void {
    }

    // javax.media.opengl.GL.glMaterialfv(II[FI)V
    glMaterialfv(_face: GLenum, _pname: GLenum, _params: Float32Array | null, _params_offset: number): void {
    }

    // javax.media.opengl.GL.glTexCoordPointer(IIILjava/nio/Buffer;)V
    glTexCoordPointer(size: GLint, type: GLenum, stride: GLsizei, ptr: Buffer | null): void;

    // javax.media.opengl.GL.glTexCoordPointer(IIIJ)V
    glTexCoordPointer(size: GLint, type: GLenum, stride: GLsizei, ptr_buffer_offset: bigint): void;

    glTexCoordPointer(size: GLint, type: GLenum, stride: GLsizei, ptr: Buffer | null | bigint): void {
        if (size !== 1 && size !== 2 && size !== 3 && size !== 4) {
            throw unsupported('glTexCoordPointer size', size);
        }
        if (type !== E.GL_FLOAT) {
            throw unsupported('glTexCoordPointer type', type);
        }
        this.setPointer(this.state.texCoordArrays[this.state.clientActiveTexture], size, type, stride, ptr);
    }

    // javax.media.opengl.GL.glTexEnvf(IIF)V
    glTexEnvf(target: GLenum, pname: GLenum, param: GLfloat): void {
        this.checkTexEnvTarget(target);
        const v = Math.fround(param);
        if (pname === E.GL_RGB_SCALE || pname === E.GL_ALPHA_SCALE) {
            if (this.compiling === null) {
                this.state.setTexEnvScale(pname, v);
            } else {
                this.pushCompiled(() => this.state.setTexEnvScale(pname, v));
            }
            return;
        }
        this.glTexEnvi(target, pname, v | 0);
    }

    // javax.media.opengl.GL.glTexEnvfv(II[FI)V
    glTexEnvfv(target: GLenum, pname: GLenum, params: Float32Array | null, params_offset: number): void {
        checkArrayOffset(params, params_offset, 'params_offset');
        this.checkTexEnvTarget(target);
        const array = requireNonNull(params);
        if (pname === E.GL_TEXTURE_ENV_COLOR) {
            if (this.compiling === null) {
                this.state.setTexEnvColor(array, params_offset);
            } else {
                this.pushCompiled(this.state.setTexEnvColor.bind(this.state, this.floatArgument(array, params_offset, 4), 0));
            }
            return;
        }
        if (params_offset < 0 || params_offset >= array.length) {
            throw new RangeError('GL read 1 floats at ' + params_offset + ' of a float[' + array.length + ']');
        }
        this.glTexEnvf(target, pname, array[params_offset]);
    }

    // javax.media.opengl.GL.glTexEnvi(III)V
    glTexEnvi(target: GLenum, pname: GLenum, param: GLint): void {
        this.checkTexEnvTarget(target);
        this.checkTexEnvEnum(pname, param);
        if (this.compiling === null) {
            this.state.setTexEnvEnum(pname, param);
        } else {
            this.pushCompiled(this.state.setTexEnvEnum.bind(this.state, pname, param));
        }
    }

    // javax.media.opengl.GL.glTexGenfv(II[FI)V
    glTexGenfv(coord: GLenum, pname: GLenum, params: Float32Array | null, params_offset: number): void {
        checkArrayOffset(params, params_offset, 'params_offset');
        const c = this.texGenCoord(coord);
        if (pname !== E.GL_OBJECT_PLANE && pname !== E.GL_EYE_PLANE) {
            throw unsupported('glTexGenfv pname', pname);
        }
        const src = requireNonNull(params);
        // EYE_PLANE uses the matrix at execution. Only a list retains the input plane.
        if (this.compiling === null) {
            this.state.setTexGenPlane(c, pname, src, params_offset);
        } else {
            this.pushCompiled(this.state.setTexGenPlane.bind(this.state, c, pname, this.floatArgument(src, params_offset, 4), 0));
        }
    }

    private setTexGenMode(c: number, param: number): void {
        if ((param === E.GL_NORMAL_MAP || param === E.GL_REFLECTION_MAP) && c === 3) {
            this.state.setError(E.GL_INVALID_ENUM);
            return;
        }
        const g = this.state.unit.gen[c];
        if (g.mode !== param) {
            g.mode = param;
            this.state.uniformRevision++;
        }
    }

    // javax.media.opengl.GL.glTexGeni(III)V
    glTexGeni(coord: GLenum, pname: GLenum, param: GLint): void {
        const c = this.texGenCoord(coord);
        if (pname !== E.GL_TEXTURE_GEN_MODE) {
            throw unsupported('glTexGeni pname', pname);
        }
        if (param !== E.GL_OBJECT_LINEAR && param !== E.GL_EYE_LINEAR && param !== E.GL_NORMAL_MAP && param !== E.GL_REFLECTION_MAP) {
            throw unsupported('TEXTURE_GEN_MODE', param);
        }
        if (this.compiling === null) {
            this.setTexGenMode(c, param);
        } else {
            this.pushCompiled(() => this.setTexGenMode(c, param));
        }
    }

    // javax.media.opengl.GL.glTexImage1D(IIIIIIILjava/nio/Buffer;)V
    glTexImage1D(target: GLenum, level: GLint, internalformat: GLint, width: GLsizei, border: GLint, format: GLenum, type: GLenum, pixels: Buffer | null): void {
        if (this.proxyImage(target, level, border, width, 1, 1)) {
            return;
        }
        if (target !== E.GL_TEXTURE_1D) {
            throw unsupported('glTexImage1D target', target);
        }
        this.texImage(target, level, internalformat, width, 1, 1, border, format, type, pixels);
    }

    // javax.media.opengl.GL.glTexImage2D(IIIIIIIILjava/nio/Buffer;)V
    glTexImage2D(target: GLenum, level: GLint, internalformat: GLint, width: GLsizei, height: GLsizei, border: GLint, format: GLenum, type: GLenum, pixels: Buffer | null): void {
        if (this.proxyImage(target, level, border, width, height, 1)) {
            return;
        }
        if (target !== E.GL_TEXTURE_2D && !isCubeFace(target)) {
            throw unsupported('glTexImage2D target', target);
        }
        this.texImage(target, level, internalformat, width, height, 1, border, format, type, pixels);
    }

    // javax.media.opengl.GL.glTexImage3D(IIIIIIIIILjava/nio/Buffer;)V
    glTexImage3D(target: GLenum, level: GLint, internalformat: GLint, width: GLsizei, height: GLsizei, depth: GLsizei, border: GLint, format: GLenum, type: GLenum, pixels: Buffer | null): void {
        this.checkAvailable('glTexImage3D');
        if (this.proxyImage(target, level, border, width, height, depth)) {
            return;
        }
        if (target !== E.GL_TEXTURE_3D) {
            throw unsupported('glTexImage3D target', target);
        }
        this.texImage(target, level, internalformat, width, height, depth, border, format, type, pixels);
    }

    // 742 jaggl/OpenGL.glGetTexImage(IIII[B)V, glGetTexImageub(IIII[BI)V and glGetTexImagei(IIII[II)V.
    glGetTexImage(target: number, level: number, format: number, type: number, out: Uint8Array): void {
        const cube = isCubeFace(target);
        if (!cube && target !== E.GL_TEXTURE_1D && target !== E.GL_TEXTURE_2D && target !== E.GL_TEXTURE_3D) {
            return this.state.setError(E.GL_INVALID_ENUM);
        }
        if (level < 0) {
            return this.state.setError(E.GL_INVALID_VALUE);
        }
        const texture = this.boundTexture(cube ? E.GL_TEXTURE_CUBE_MAP : target as TextureTarget);
        const face = cube ? cubeFaceIndex(target) : 0;
        const img = texture.images[face].get(level);
        if (!img) {
            return;
        }
        let bytes = img.data;
        if (bytes === null) {
            this.drawFramebuffer?.flushUi();
            const resident = img.detached?.texture ?? texture.gpu;
            if (!resident) {
                return this.state.setError(E.GL_INVALID_OPERATION);
            }
            bytes = readTextureBytes(this.requireHost().gpu, resident, img.detached ? 0 : level,
                img.detached ? 0 : face, img.width, img.height, img.depth, bytesPerTexel(img.base, img.internalFormat));
        }
        const error = packTextureImage(img, bytes, format, type, this.state.pixelStore, out, target === E.GL_TEXTURE_3D);
        if (error) {
            this.state.setError(error);
        }
    }

    // 742 jaggl/OpenGL.glCompressedTexImage2Dub(IIIIIII[BI)V (EXT_texture_compression_s3tc).
    glCompressedTexImage2Dub(target: number, level: number, format: number, width: number, height: number, border: number, size: number, data: Int8Array | null, offset: number): void {
        const block = s3tcBlockBytes(format);
        const cube = isCubeFace(target);
        if (!block || (!cube && target !== E.GL_TEXTURE_2D)) {
            return this.state.setError(E.GL_INVALID_ENUM);
        }
        const bytes = Math.ceil(width / 4) * Math.ceil(height / 4) * block;
        if (level < 0 || border !== 0 || width < 0 || height < 0 || (cube && width !== height) ||
            size !== bytes || offset < 0 || (data !== null && bytes > data.length - offset)) {
            return this.state.setError(E.GL_INVALID_VALUE);
        }
        const source = data === null ? new Uint8Array(bytes) : new Uint8Array(data.buffer, data.byteOffset + offset, bytes);
        const image: LevelImage = {
            width, height, depth: 1, border, internalFormat: format,
            base: format === E.GL_COMPRESSED_RGB_S3TC_DXT1_EXT ? E.GL_RGB : E.GL_RGBA,
            data: decodeS3tc(format, width, height, source)
        };
        this.emit(() => this.setBoundImage(cube ? E.GL_TEXTURE_CUBE_MAP : E.GL_TEXTURE_2D, cube ? cubeFaceIndex(target) : 0, level, image));
    }

    /** GL_ARB_texture_float storage usable for linear sampling and framebuffer blending on this device. */
    private textureStorageFormat(format: number): number {
        if (format !== E.GL_RGBA32F_ARB) {
            return format;
        }
        const features = this.host?.gpu.device.features;
        return features?.has('float32-filterable') && features.has('float32-blendable') ? format : E.GL_RGBA16F;
    }

    // A non-proxy image specification. The client bytes are unpacked now (pixel store current at the call), so a
    // compiled glTexImage keeps the image as it was when compiled, as GL does.
    private texImage(target: number, level: number, internalformat: number, width: number, height: number, depth: number, border: number, format: number, type: number, pixels: Buffer | null): void {
        const base = baseFormat(internalformat);
        const hdr = isFloatFormat(internalformat);
        if (hdr ? format !== E.GL_RGBA || (type !== E.GL_FLOAT && type !== E.GL_HALF_FLOAT && type !== E.GL_UNSIGNED_BYTE) : type !== E.GL_UNSIGNED_BYTE) {
            throw unsupported('texture pixel type', type);
        }
        const components = componentCount(format);
        if (border !== 0) {
            throw unsupported('texture border', border);
        }
        if (level < 0 || width < 0 || height < 0 || depth < 0 || (isCubeFace(target) && width !== height)) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const s = this.state.pixelStore;
        const unpack = {
            alignment: requireNonNull(s.get(E.GL_UNPACK_ALIGNMENT)),
            rowLength: requireNonNull(s.get(E.GL_UNPACK_ROW_LENGTH)),
            skipRows: requireNonNull(s.get(E.GL_UNPACK_SKIP_ROWS)),
            skipPixels: requireNonNull(s.get(E.GL_UNPACK_SKIP_PIXELS))
        };
        const source = pixels === null ? null : clientBytes(pixels);
        // Ground shadows repeatedly redefine a tightly packed level from the same 128x128 scratch buffer.
        // Display lists and in-flight textures still need a private snapshot of the specified pixels.
        if (!hdr && source !== null && this.compiling === null && this.host !== null && target === E.GL_TEXTURE_2D && level === 0 && format === base && base !== E.GL_RGB) {
            const stride = width * components;
            if ((unpack.rowLength === 0 || unpack.rowLength === width) && unpack.skipRows === 0 && unpack.skipPixels === 0 && stride % unpack.alignment === 0 && source.length >= stride * height) {
                if (this.boundTexture(E.GL_TEXTURE_2D).updateResident2D(this.host.gpu, width, height, internalformat, stride, source)) {
                    return;
                }
            }
        }
        const storage = this.textureStorageFormat(internalformat);
        let data: Uint8Array<ArrayBuffer>;
        if (hdr) {
            data = unpackFloatRgba(source, width, height, depth, unpack, type, storage);
        } else if (source === null) {
            data = new Uint8Array(width * height * depth * bytesPerTexel(base, internalformat));
            if (base === E.GL_RGB) {
                for (let i = 3; i < data.length; i += 4) {
                    data[i] = 0xff;
                }
            }
        } else {
            data = convertPixels(unpackImage(source, width, height, depth, components, unpack), format, base);
        }
        const image: LevelImage = { width, height, depth, border, internalFormat: storage, requestedFormat: storage === internalformat ? undefined : internalformat, base, data };
        const objTarget: TextureTarget = isCubeFace(target) ? E.GL_TEXTURE_CUBE_MAP : (target as TextureTarget);
        const face = isCubeFace(target) ? cubeFaceIndex(target) : 0;
        if (this.compiling === null) {
            this.setBoundImage(objTarget, face, level, image);
        } else {
            this.pushCompiled(() => {
                this.setBoundImage(objTarget, face, level, image);
            });
        }
    }

    /** The GLSL program in use, when it linked: immediate draws run its fragment shader. */
    get glslProgram(): GlslProgram | null {
        return this.glslCurrent !== null && this.glslCurrent.linked ? this.glslCurrent : null;
    }

    /** A texture a GLSL sampler reads on `unit`: the unit's texture of the sampler's target whatever is enabled, when complete. */
    glslTexture(unit: number, target: number): TextureObject | null {
        const texture = this.boundTexture(target as TextureTarget, unit);
        return texture.isComplete() ? texture : null;
    }

    private glslShader(handle: bigint): GlslShader | null {
        const object = this.glslObjects.get(handle);
        return object instanceof GlslShader ? object : null;
    }

    private glslProgramObject(handle: bigint): GlslProgram | null {
        const object = this.glslObjects.get(handle);
        return object instanceof GlslProgram ? object : null;
    }

    glCreateShaderObjectARB(shaderType: GLenum): bigint {
        if (shaderType !== E.GL_FRAGMENT_SHADER_ARB && shaderType !== E.GL_VERTEX_SHADER_ARB) {
            this.state.setError(E.GL_INVALID_ENUM);
            return 0n;
        }
        const handle = this.nextGlslObject++;
        this.glslObjects.set(handle, new GlslShader(handle, shaderType));
        return handle;
    }

    glShaderSourceARB(shader: bigint, source: string): void {
        const object = this.glslShader(shader);
        if (object === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
        } else {
            object.source = source;
        }
    }

    glShaderSourceRawARB(shader: bigint, source: Uint8Array | Int8Array): void {
        this.glShaderSourceARB(shader, String.fromCharCode(...new Uint8Array(source.buffer, source.byteOffset, source.length)));
    }

    glCompileShaderARB(shader: bigint): void {
        const object = this.glslShader(shader);
        if (object === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
        } else {
            object.compile();
        }
    }

    glCreateProgramObjectARB(): bigint {
        const handle = this.nextGlslObject++;
        this.glslObjects.set(handle, new GlslProgram(handle));
        return handle;
    }

    glAttachObjectARB(program: bigint, shader: bigint): void {
        const p = this.glslProgramObject(program),
            s = this.glslShader(shader);
        if (p === null || s === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
        } else {
            p.shaders.add(s);
        }
    }

    glDetachObjectARB(program: bigint, shader: bigint): void {
        const p = this.glslProgramObject(program),
            s = this.glslShader(shader);
        if (p === null || s === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        p.shaders.delete(s);
        if (s.deleted && ![...this.glslObjects.values()].some(o => o instanceof GlslProgram && o.shaders.has(s))) {
            this.glslObjects.delete(shader);
        }
    }

    // 742 jaggl/OpenGL.glBindAttribLocation(IILjava/lang/String;)V. Bindings take effect at link time.
    glBindAttribLocation(id: number, index: number, name: string): void {
        const program = this.glslProgramObject(BigInt(id));
        if (!program || name.startsWith('gl_')) {
            return this.state.setError(E.GL_INVALID_OPERATION);
        }
        if (index < 0 || index >= this.state.genericArrays.length) {
            return this.state.setError(E.GL_INVALID_VALUE);
        }
        program.attributeBindings.set(name, index);
    }

    // 742 jaggl/OpenGL.glGetAttribLocation(ILjava/lang/String;)I
    glGetAttribLocation(id: number, name: string): number {
        const program = this.glslProgramObject(BigInt(id));
        if (!program?.linked) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return -1;
        }
        return program.attributeLocation(name);
    }

    glLinkProgramARB(program: bigint): void {
        const p = this.glslProgramObject(program);
        if (p === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
        } else {
            p.link();
        }
    }

    glUseProgramObjectARB(program: bigint): void {
        const next = this.glslProgramObject(program);
        if (program !== 0n && !next?.linked) {
            return this.state.setError(E.GL_INVALID_OPERATION);
        }
        const old = this.glslCurrent;
        this.glslCurrent = next;
        if (old?.deleted && old !== next) {
            this.glDeleteObjectARB(old.handle);
        }
    }

    glDeleteObjectARB(obj: bigint): void {
        const object = this.glslObjects.get(obj);
        if (object === undefined) {
            return;
        }
        object.deleted = true;
        // GL keeps an object in use (the current program, a shader still attached) until it is released.
        if (object === this.glslCurrent) {
            return;
        }
        if (object instanceof GlslShader && [...this.glslObjects.values()].some(o => o instanceof GlslProgram && o.shaders.has(object))) {
            return;
        }
        this.glslObjects.delete(obj);
        if (object instanceof GlslProgram) {
            for (const shader of object.shaders) {
                if (shader.deleted) {
                    this.glDeleteObjectARB(shader.handle);
                }
            }
            object.shaders.clear();
        }
    }

    // OpenGL 2.0 core object queries/deletion distinguish shader and program names.
    validShaderObject(id: number, program: boolean): boolean {
        const obj = this.glslObjects.get(BigInt(id));
        if (obj && (obj instanceof GlslProgram) === program) {
            return true;
        }
        this.state.setError(obj ? E.GL_INVALID_OPERATION : E.GL_INVALID_VALUE);
        return false;
    }

    glGetObjectParameterivARB(obj: bigint, pname: GLenum, params: Int32Array, offset: number): void {
        const object = this.glslObjects.get(obj);
        if (object === undefined) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        switch (pname) {
            case E.GL_OBJECT_TYPE_ARB:
                params[offset] = object instanceof GlslProgram ? E.GL_PROGRAM_OBJECT_ARB : E.GL_SHADER_OBJECT_ARB;
                return;
            case E.GL_OBJECT_SUBTYPE_ARB:
                params[offset] = object instanceof GlslShader ? object.type : 0;
                return;
            case E.GL_OBJECT_DELETE_STATUS_ARB:
                params[offset] = object.deleted ? 1 : 0;
                return;
            case E.GL_OBJECT_COMPILE_STATUS_ARB:
                params[offset] = object instanceof GlslShader && object.compiled ? 1 : 0;
                return;
            case E.GL_OBJECT_LINK_STATUS_ARB:
                params[offset] = object instanceof GlslProgram && object.linked ? 1 : 0;
                return;
            case E.GL_SHADER_SOURCE_LENGTH:
                params[offset] = object instanceof GlslShader && object.source ? object.source.length + 1 : 0;
                return;
            case E.GL_ATTACHED_SHADERS:
                params[offset] = object instanceof GlslProgram ? object.shaders.size : 0;
                return;
            case E.GL_ACTIVE_ATTRIBUTES:
            case E.GL_ACTIVE_ATTRIBUTE_MAX_LENGTH:
            case E.GL_ACTIVE_UNIFORMS:
            case E.GL_ACTIVE_UNIFORM_MAX_LENGTH:
                params[offset] = object instanceof GlslProgram ? object.activeParameter(pname) : 0;
                return;
            case E.GL_VALIDATE_STATUS:
                params[offset] = 0; // jaggl exposes no ValidateProgram entry point.
                return;
            case E.GL_OBJECT_INFO_LOG_LENGTH_ARB:
                params[offset] = object.log.length === 0 ? 0 : object.log.length + 1;
                return;
            default:
                this.state.setError(E.GL_INVALID_ENUM);
        }
    }

    glGetInfoLogARB(obj: bigint, maxLength: GLsizei, length: Int32Array | null, lengthOffset: number, infoLog: Uint8Array | Int8Array, infoLogOffset: number): void {
        if (maxLength < 0) {
            return this.state.setError(E.GL_INVALID_VALUE);
        }
        const object = this.glslObjects.get(obj);
        const log = object?.log ?? '';
        const n = Math.max(0, Math.min(log.length, maxLength - 1));
        for (let i = 0; i < n; i++) {
            infoLog[infoLogOffset + i] = log.charCodeAt(i) & 0xff;
        }
        if (maxLength > 0) {
            infoLog[infoLogOffset + n] = 0;
        }
        if (length !== null) {
            length[lengthOffset] = n;
        }
    }

    glGetUniformLocationARB(program: bigint, name: string): number {
        const p = this.glslProgramObject(program);
        if (p === null || !p.linked) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return -1;
        }
        return p.uniformLocation(name);
    }

    private glslUniform(location: number, x: number, y?: number, z?: number, w?: number): void {
        if (location === -1) {
            return;
        }
        if (this.glslCurrent === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        this.glslCurrent.setUniform(location, x, y, z, w);
        this.state.uniformRevision++;
    }

    private glslUniformMatrix(location: number, columns: number, count: number, transpose: boolean, value: Float32Array, offset: number): void {
        if (location === -1) {
            return;
        }
        if (this.glslCurrent === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        if (!this.glslCurrent.setUniformMatrix(location, columns, count, transpose, value, offset)) {
            this.state.setError(E.GL_INVALID_OPERATION);
        }
        this.state.uniformRevision++;
    }

    // 742 jaggl/OpenGL.glUniform{1,2,3,4}fv(II[FI)V, offset in floats.
    glUniformfv(location: number, width: number, count: number, value: Float32Array, offset: number): void {
        if (location === -1) {
            return;
        }
        if (this.glslCurrent?.setUniformVectors(location, width, count, value, offset)) {
            this.state.uniformRevision++;
        } else if (count < 0 || offset < 0 || count * width > value.length - offset) {
            this.state.setError(E.GL_INVALID_VALUE);
        } else {
            this.state.setError(E.GL_INVALID_OPERATION);
        }
    }

    glUniform1iARB(location: GLint, v0: GLint): void {
        this.glslUniform(location, v0);
    }

    glUniform1fARB(location: GLint, v0: GLfloat): void {
        this.glslUniform(location, Math.fround(v0));
    }

    glUniform2fARB(location: GLint, v0: GLfloat, v1: GLfloat): void {
        this.glslUniform(location, Math.fround(v0), Math.fround(v1));
    }

    glUniform3fARB(location: GLint, v0: GLfloat, v1: GLfloat, v2: GLfloat): void {
        this.glslUniform(location, Math.fround(v0), Math.fround(v1), Math.fround(v2));
    }

    glUniform4fARB(location: GLint, v0: GLfloat, v1: GLfloat, v2: GLfloat, v3: GLfloat): void {
        this.glslUniform(location, Math.fround(v0), Math.fround(v1), Math.fround(v2), Math.fround(v3));
    }

    glUniformMatrix4fvARB(location: GLint, count: GLsizei, transpose: boolean, value: Float32Array, offset: number): void {
        this.glslUniformMatrix(location, 4, count, transpose, value, offset);
    }

    glUniformMatrix3fvARB(location: GLint, count: GLsizei, transpose: boolean, value: Float32Array, offset: number): void {
        this.glslUniformMatrix(location, 3, count, transpose, value, offset);
    }

    glUniformMatrix2fvARB(location: GLint, count: GLsizei, transpose: boolean, value: Float32Array, offset: number): void {
        this.glslUniformMatrix(location, 2, count, transpose, value, offset);
    }

    glGenFramebuffersEXT(n: GLsizei, framebuffers: Int32Array | null, offset: number): void {
        if (framebuffers === null) return;
        for (let i = 0; i < n; i++) {
            const name = this.nextFramebuffer++;
            this.framebuffers.set(name, new FramebufferObject(name));
            framebuffers[offset + i] = name;
        }
    }

    /** IDirect3DDevice9::StretchRect on the bound read/draw surfaces in D3D top-left coordinates. */
    stretchDirect3DSurfaces(sx: number, sy: number, sw: number, sh: number, dx: number, dy: number, dw: number, dh: number, linear: boolean): boolean {
        const gpu = this.requireHost().gpu, window = this.windowTargets();
        this.readFramebuffer?.flushUi();
        this.drawFramebuffer?.flushUi();
        window.flushUi();
        const size = { width: window.logicalWidth, height: window.logicalHeight, level: 0, layer: 0 };
        const src = this.readFramebuffer ? this.readFramebuffer.readSource(gpu) : { ...size, texture: window.resolved() };
        if (!src) {
            return false;
        }
        // D3D9 resolves a whole multisampled surface into an equally sized single-sample texture.
        // Keep its storage on the source's pixel grid so post-processing can sample every resolved texel.
        if (src.texture.sampleCount > 1 && sx === 0 && sy === 0 && dx === 0 && dy === 0 &&
            sw === src.width && sh === src.height && dw === sw && dh === sh) {
            const attachment = this.drawFramebuffer?.color[0];
            if (attachment && 'texture' in attachment && attachment.level === 0 && attachment.texture.target === E.GL_TEXTURE_2D &&
                attachment.texture.images[0].size === 1) {
                const image = attachment.texture.baseImage();
                if (image?.width === dw && image.height === dh) {
                    attachment.texture.setRenderScale(src.texture.width / sw, src.texture.height / sh);
                }
            }
        }
        const dst = this.drawFramebuffer ? this.drawFramebuffer.drawDestination(gpu) : { ...size, texture: window.backTexture };
        return !!dst && stretchRegion(gpu, src, dst, sx, sy, sw, sh, dx, dy, dw, dh, linear ? 'linear' : 'nearest');
    }

    /** IDirect3DDevice9::SetRenderTarget uses D3D's top-down surface storage for offscreen draws as well. */
    createDirect3DFramebuffer(): number {
        const name = this.nextFramebuffer++;
        const fbo = new FramebufferObject(name);
        fbo.bottomUp = false;
        this.framebuffers.set(name, fbo);
        return name;
    }

    glDeleteFramebuffersEXT(n: GLsizei, framebuffers: Int32Array | null, offset: number): void {
        if (framebuffers === null) return;
        for (let i = 0; i < n; i++) {
            const fbo = this.framebuffers.get(framebuffers[offset + i]);
            if (fbo === undefined) {
                continue;
            }
            // Deleting a bound framebuffer binds the window in its place.
            if (fbo === this.drawFramebuffer) {
                this.drawFramebuffer = null;
            }
            if (fbo === this.readFramebuffer) {
                this.readFramebuffer = null;
            }
            this.host?.gpu.endPass();
            fbo.destroy(this.host?.gpu ?? null);
            this.framebuffers.delete(fbo.name);
        }
    }

    glBindFramebufferEXT(target: GLenum, framebuffer: GLuint): void {
        if (target !== E.GL_FRAMEBUFFER_EXT && target !== E.GL_DRAW_FRAMEBUFFER_EXT && target !== E.GL_READ_FRAMEBUFFER_EXT) {
            this.state.setError(E.GL_INVALID_ENUM);
            return;
        }
        let fbo: FramebufferObject | null = null;
        if (framebuffer !== 0) {
            fbo = this.framebuffers.get(framebuffer) ?? null;
            if (fbo === null) {
                fbo = new FramebufferObject(framebuffer);
                this.framebuffers.set(framebuffer, fbo);
            }
        }
        if (target !== E.GL_READ_FRAMEBUFFER_EXT) {
            // 2D drawn into a supersampled framebuffer object's UI layer lands in its attachments before they are used.
            if (this.drawFramebuffer !== fbo) {
                this.drawFramebuffer?.flushUi();
            }
            this.drawFramebuffer = fbo;
        }
        if (target !== E.GL_DRAW_FRAMEBUFFER_EXT) {
            this.readFramebuffer = fbo;
        }
    }

    /** The window's display scale (rs-lazarus supersampling): its storage size over its GL size. */
    private windowScale(): { x: number; y: number } {
        const targets = this.drawableTargets?.();
        return targets === undefined ? { x: 1, y: 1 } : { x: targets.scaleX, y: targets.scaleY };
    }

    // rs-lazarus supersampling: jaggl's rectangle textures that become framebuffer attachments hold part of the window
    // (GLPostProcessing's capture), so they are stored at the window's display scale and drawn into like the window.
    supersampleRenderTarget(texture: GLuint): void {
        const object = this.textures.get(texture);
        if (object === undefined) {
            return;
        }
        const scale = this.windowScale();
        object.setRenderScale(scale.x, scale.y);
    }

    private framebufferFor(target: number): FramebufferObject | null {
        return target === E.GL_READ_FRAMEBUFFER_EXT ? this.readFramebuffer : this.drawFramebuffer;
    }

    private setAttachment(fbo: FramebufferObject, attachment: number, value: Attachment | null): boolean {
        fbo.flushUi();
        const index = FramebufferObject.attachmentIndex(attachment);
        if (index >= 0) {
            fbo.color[index] = value;
        } else if (attachment === E.GL_DEPTH_ATTACHMENT_EXT) {
            fbo.depth = value;
        } else if (attachment === E.GL_STENCIL_ATTACHMENT_EXT) {
            return value === null;
        } else {
            return false;
        }
        return true;
    }

    glFramebufferTexture2DEXT(target: GLenum, attachment: GLenum, textarget: GLenum, texture: GLuint, level: GLint): void {
        const fbo = this.framebufferFor(target);
        if (fbo === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        let value: Attachment | null = null;
        if (texture !== 0) {
            const object = this.textures.get(texture);
            if (object === undefined || (textarget !== E.GL_TEXTURE_2D && !isCubeFace(textarget))) {
                this.state.setError(E.GL_INVALID_OPERATION);
                return;
            }
            value = { texture: object, face: isCubeFace(textarget) ? cubeFaceIndex(textarget) : 0, level };
        }
        this.host?.gpu.endPass();
        if (!this.setAttachment(fbo, attachment, value)) {
            throw unsupported('glFramebufferTexture2DEXT attachment', attachment);
        }
    }

    // 3D attachments (GLNormalMapGenerator's water normal volume) need GLSL the driver does not recognise.
    glFramebufferTexture3DEXT(_target: GLenum, attachment: GLenum, _textarget: GLenum, _texture: GLuint, _level: GLint, _zoffset: GLint): void {
        throw unsupported('glFramebufferTexture3DEXT attachment', attachment);
    }

    glFramebufferRenderbufferEXT(target: GLenum, attachment: GLenum, renderbuffertarget: GLenum, renderbuffer: GLuint): void {
        const fbo = this.framebufferFor(target);
        if (fbo === null || renderbuffertarget !== E.GL_RENDERBUFFER_EXT) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        const rb = renderbuffer === 0 ? null : (this.renderbuffers.get(renderbuffer) ?? null);
        if (renderbuffer !== 0 && rb === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        this.host?.gpu.endPass();
        if (!this.setAttachment(fbo, attachment, rb === null ? null : { renderbuffer: rb })) {
            throw unsupported('glFramebufferRenderbufferEXT attachment', attachment);
        }
    }

    glCheckFramebufferStatusEXT(target: GLenum): number {
        const fbo = this.framebufferFor(target);
        return fbo === null ? E.GL_FRAMEBUFFER_COMPLETE_EXT : fbo.status();
    }

    glGenRenderbuffersEXT(n: GLsizei, renderbuffers: Int32Array | null, offset: number): void {
        if (renderbuffers === null) return;
        for (let i = 0; i < n; i++) {
            const name = this.nextRenderbuffer++;
            this.renderbuffers.set(name, new RenderbufferObject(name));
            renderbuffers[offset + i] = name;
        }
    }

    glDeleteRenderbuffersEXT(n: GLsizei, renderbuffers: Int32Array | null, offset: number): void {
        if (renderbuffers === null) return;
        for (let i = 0; i < n; i++) {
            const rb = this.renderbuffers.get(renderbuffers[offset + i]);
            if (rb === undefined) {
                continue;
            }
            if (rb === this.boundRenderbuffer) {
                this.boundRenderbuffer = null;
            }
            // GL detaches a deleted renderbuffer from the bound framebuffer objects.
            for (const fbo of [this.drawFramebuffer, this.readFramebuffer]) {
                if (fbo === null) {
                    continue;
                }
                for (let index = 0; index < fbo.color.length; index++) {
                    const a = fbo.color[index];
                    if (a !== null && 'renderbuffer' in a && a.renderbuffer === rb) {
                        fbo.color[index] = null;
                    }
                }
                if (fbo.depth !== null && 'renderbuffer' in fbo.depth && fbo.depth.renderbuffer === rb) {
                    fbo.depth = null;
                }
            }
            this.host?.gpu.endPass();
            rb.destroy(this.host?.gpu ?? null);
            this.renderbuffers.delete(rb.name);
        }
    }

    glBindRenderbufferEXT(target: GLenum, renderbuffer: GLuint): void {
        if (target !== E.GL_RENDERBUFFER_EXT) {
            this.state.setError(E.GL_INVALID_ENUM);
            return;
        }
        let rb: RenderbufferObject | null = null;
        if (renderbuffer !== 0) {
            rb = this.renderbuffers.get(renderbuffer) ?? null;
            if (rb === null) {
                rb = new RenderbufferObject(renderbuffer);
                this.renderbuffers.set(renderbuffer, rb);
            }
        }
        this.boundRenderbuffer = rb;
    }

    glRenderbufferStorageEXT(target: GLenum, internalformat: GLenum, width: GLsizei, height: GLsizei): void {
        this.glRenderbufferStorageMultisampleEXT(target, 0, internalformat, width, height);
    }

    // GL_EXT_framebuffer_multisample: GLPostProcessing's capture with anti-aliasing on. Any multisample request gets
    // 4 samples (WebGPU's one multisample count, as the window's 2x and 4x); glBlitFramebufferEXT resolves them. Being
    // the window's anti-aliased image, it is also stored at the window's display scale (rs-lazarus supersampling).
    glRenderbufferStorageMultisampleEXT(target: GLenum, samples: GLsizei, internalformat: GLenum, width: GLsizei, height: GLsizei): void {
        if (target !== E.GL_RENDERBUFFER_EXT || this.boundRenderbuffer === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        const gpu = this.requireHost().gpu;
        gpu.endPass();
        const scale = samples > 1 ? this.windowScale() : { x: 1, y: 1 };
        this.boundRenderbuffer.storage(gpu, internalformat, width, height, samples, scale.x, scale.y);
    }

    // GL_EXT_framebuffer_blit: a rectangle of the read framebuffer's read buffer (and depth) into the draw framebuffer.
    // With anti-aliasing on, GLPostProcessing draws the scene into a multisample framebuffer object and blits it into
    // the texture its bloom passes read. Framebuffer object to framebuffer object, unscaled, which is all it does.
    glBlitFramebufferEXT(srcX0: GLint, srcY0: GLint, srcX1: GLint, srcY1: GLint, dstX0: GLint, dstY0: GLint, dstX1: GLint, dstY1: GLint, mask: GLbitfield, filter: GLenum): void {
        if ((mask & ~(E.GL_COLOR_BUFFER_BIT | E.GL_DEPTH_BUFFER_BIT)) !== 0) {
            throw unsupported('glBlitFramebufferEXT mask', mask);
        }
        const width = srcX1 - srcX0,
            height = srcY1 - srcY0;
        if (width < 0 || height < 0 || dstX1 - dstX0 !== width || dstY1 - dstY0 !== height) {
            throw unsupported('glBlitFramebufferEXT scaled or mirrored width', width);
        }
        this.emit(() => {
            if (filter !== E.GL_NEAREST && filter !== E.GL_LINEAR) {
                this.state.setError(E.GL_INVALID_ENUM);
                return;
            }
            if ((mask & E.GL_DEPTH_BUFFER_BIT) !== 0 && filter !== E.GL_NEAREST) {
                this.state.setError(E.GL_INVALID_OPERATION);
                return;
            }
            const read = this.readFramebuffer,
                draw = this.drawFramebuffer;
            if (read === null || draw === null) {
                throw unsupported('glBlitFramebufferEXT window framebuffer', 0);
            }
            if (width === 0 || height === 0) {
                return;
            }
            const gpu = this.requireHost().gpu;
            const scissor = (this.state.enabled.mask & ServerFlag.Scissor) !== 0 ? this.state.scissor : undefined;
            if ((mask & E.GL_COLOR_BUFFER_BIT) !== 0) {
                // GL copies no colour when there is no read or draw buffer.
                const source = read.readSource(gpu),
                    dest = draw.drawDestination(gpu);
                if (source !== null && dest !== null) {
                    blitRegion(gpu, source, dest, srcX0, srcY0, dstX0, dstY0, width, height, scissor);
                }
            }
            if ((mask & E.GL_DEPTH_BUFFER_BIT) !== 0) {
                const source = read.depthImage(gpu),
                    dest = draw.depthImage(gpu);
                if (source !== null && dest !== null) {
                    blitRegion(gpu, source, dest, srcX0, srcY0, dstX0, dstY0, width, height, scissor);
                }
            }
        });
    }

    // glGenerateMipmapEXT: the whole chain below the base level, filtered down on the GPU.
    glGenerateMipmapEXT(target: GLenum): void {
        if (target !== E.GL_TEXTURE_2D && target !== E.GL_TEXTURE_CUBE_MAP && target !== E.GL_TEXTURE_3D) {
            throw unsupported('glGenerateMipmapEXT target', target);
        }
        const texture = this.boundTexture(target as TextureTarget);
        const base = texture.images[0].get(0);
        if (base === undefined || base.width === 0 || base.height === 0) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        const is3d = target === E.GL_TEXTURE_3D;
        const levels = TextureObject.chainLength(base.width, base.height, is3d ? base.depth : 1);
        const texel = bytesPerTexel(base.base, base.internalFormat);
        for (let face = 0; face < texture.images.length; face++) {
            for (let level = 1; level < levels; level++) {
                const width = Math.max(1, base.width >> level),
                    height = Math.max(1, base.height >> level),
                    depth = is3d ? Math.max(1, base.depth >> level) : 1;
                texture.setImage(face, level, { width, height, depth, border: 0, internalFormat: base.internalFormat, requestedFormat: base.requestedFormat, base: base.base, data: new Uint8Array(width * height * depth * texel) });
            }
        }
        const gpu = this.requireHost().gpu;
        texture.renderAttachment = true;
        const realized = texture.realize(gpu, true);
        if (is3d) {
            generateMipmaps3d(gpu, realized, levels);
        } else {
            generateMipmaps(gpu, realized, texture.images.length, levels);
        }
    }

    // glCopyTexImage2D (GL 1.1): a new level from a window region (the minimap floor, reflections).
    glCopyTexImage2D(target: GLenum, level: GLint, internalformat: GLenum, x: GLint, y: GLint, width: GLsizei, height: GLsizei, border: GLint): void {
        if (target !== E.GL_TEXTURE_2D && !isCubeFace(target)) {
            throw unsupported('glCopyTexImage2D target', target);
        }
        if (border !== 0) {
            throw unsupported('texture border', border);
        }
        const base = baseFormat(internalformat);
        if (base !== E.GL_RGBA && base !== E.GL_RGB) {
            throw unsupported('glCopyTexImage2D internal format', internalformat);
        }
        this.emit(() => {
            if (level < 0 || width < 0 || height < 0) {
                this.state.setError(E.GL_INVALID_VALUE);
                return;
            }
            const storage = this.textureStorageFormat(internalformat);
            const data = new Uint8Array(width * height * bytesPerTexel(base, storage));
            const objTarget: TextureTarget = isCubeFace(target) ? E.GL_TEXTURE_CUBE_MAP : (target as TextureTarget);
            const face = isCubeFace(target) ? cubeFaceIndex(target) : 0;
            this.setBoundImage(objTarget, face, level, { width, height, depth: 1, border, internalFormat: storage, requestedFormat: storage === internalformat ? undefined : internalformat, base, data });
            this.copyWindow(objTarget, face, level, 0, 0, x, y, width, height);
        });
    }

    // glCopyTexSubImage2D (GL 1.1).
    glCopyTexSubImage2D(target: GLenum, level: GLint, xoffset: GLint, yoffset: GLint, x: GLint, y: GLint, width: GLsizei, height: GLsizei): void {
        if (target !== E.GL_TEXTURE_2D && !isCubeFace(target)) {
            throw unsupported('glCopyTexSubImage2D target', target);
        }
        this.emit(() => {
            const objTarget: TextureTarget = isCubeFace(target) ? E.GL_TEXTURE_CUBE_MAP : (target as TextureTarget);
            this.copyWindow(objTarget, isCubeFace(target) ? cubeFaceIndex(target) : 0, level, xoffset, yoffset, x, y, width, height);
        });
    }

    // GL 1.2: a read-buffer region into one slice of a 3D texture (GLNormalMapGenerator's water normal volume).
    glCopyTexSubImage3D(target: GLenum, level: GLint, xoffset: GLint, yoffset: GLint, zoffset: GLint, x: GLint, y: GLint, width: GLsizei, height: GLsizei): void {
        if (target !== E.GL_TEXTURE_3D) {
            throw unsupported('glCopyTexSubImage3D target', target);
        }
        this.emit(() => this.copyWindow(E.GL_TEXTURE_3D, 0, level, xoffset, yoffset, x, y, width, height, zoffset));
    }

    private copyWindow(target: TextureTarget, face: number, level: number, xoffset: number, yoffset: number, x: number, y: number, width: number, height: number, zoffset = 0): void {
        const texture = this.boundTexture(target);
        const image = texture.images[face].get(level);
        if (image === undefined) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        if (width < 0 || height < 0 || xoffset < 0 || yoffset < 0 || zoffset < 0 || zoffset >= Math.max(1, image.depth) || xoffset + width > image.width || yoffset + height > image.height) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        if (image.base !== E.GL_RGBA && image.base !== E.GL_RGB) {
            throw unsupported('glCopyTexSubImage2D base format', image.base);
        }
        if (width === 0 || height === 0) {
            return;
        }
        const host = this.requireHost();
        const source = this.readSource();
        if (source === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        texture.renderAttachment = true;
        const dest = texture.realize(host.gpu, true);
        if (level === 0 && (dest.width !== image.width || dest.height !== image.height)) {
            // A supersampled render target: the GL rectangle covers proportionally more texels, sampled from the same
            // window region (the window scaled by as much).
            const sx = dest.width / image.width,
                sy = dest.height / image.height;
            const dx = Math.round(xoffset * sx),
                dy = Math.round(yoffset * sy);
            const dw = Math.round((xoffset + width) * sx) - dx,
                dh = Math.round((yoffset + height) * sy) - dy;
            copyWindowToTexture(host.gpu, source.texture, source.width * (dw / width), source.height * (dh / height), dest, 0, face, dx, dy, x * (dw / width), y * (dh / height), dw, dh, this.state, source);
            return;
        }
        copyWindowToTexture(host.gpu, source.texture, source.width, source.height, dest, level, target === E.GL_TEXTURE_3D ? zoffset : face, xoffset, yoffset, x, y, width, height, this.state, source);
    }

    /**
     * What glCopyTex*Image and glReadPixels read: the read framebuffer object's read buffer (bottom-up), or the
     * window's front or back buffer (top-down, at the GL window's size whatever its scale).
     */
    private readSource(): { texture: GPUTexture; width: number; height: number; level: number; layer: number; bottomUp: boolean } | null {
        const host = this.requireHost();
        if (this.readFramebuffer !== null) {
            const source = this.readFramebuffer.readSource(host.gpu);
            // GL reads a multisample framebuffer only through glBlitFramebufferEXT (GL_INVALID_OPERATION otherwise).
            return source === null || source.texture.sampleCount > 1 ? null : { ...source, bottomUp: this.readFramebuffer.bottomUp };
        }
        const targets = this.bloomWindow ? requireNonNull(this.bloom).capture : this.windowTargets();
        const front = this.state.readBuffer === E.GL_FRONT || this.state.readBuffer === E.GL_FRONT_LEFT;
        return {
            texture: front ? host.front() : targets.resolved(),
            width: targets.logicalWidth > 0 ? targets.logicalWidth : targets.width,
            height: targets.logicalHeight > 0 ? targets.logicalHeight : targets.height,
            level: 0,
            layer: 0,
            bottomUp: false
        };
    }

    /** The window's targets whatever framebuffer object is bound for drawing. */
    private windowTargets(): SurfaceTargets {
        return requireNonNull(this.drawableTargets)();
    }

    // glPixelTransferf (GL 1.0): the colour scale and bias of framebuffer copies and reads (jaggl's sprite tinting
    // copies the window through scale 0.5, bias 0.499).
    glPixelTransferf(pname: GLenum, param: GLfloat): void {
        const slot = PIXEL_TRANSFER.get(pname);
        if (slot === undefined) {
            throw unsupported('glPixelTransferf pname', pname);
        }
        const value = Math.fround(param);
        this.emit(() => {
            (slot < 4 ? this.state.pixelScale : this.state.pixelBias)[slot & 3] = value;
        });
    }

    // glReadPixels (GL 1.0): a synchronous readback through a canvas (PixelReadback), one pixel per GL pixel.
    glReadPixels(x: GLint, y: GLint, width: GLsizei, height: GLsizei, format: GLenum, type: GLenum, pixels: Buffer | null): void {
        if (format !== E.GL_BGRA && format !== E.GL_RGBA) {
            throw unsupported('glReadPixels format', format);
        }
        if (type !== E.GL_UNSIGNED_BYTE && type !== E.GL_UNSIGNED_INT_8_8_8_8_REV) {
            throw unsupported('glReadPixels type', type);
        }
        if (width < 0 || height < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        if (width === 0 || height === 0 || pixels === null) {
            return;
        }
        const out = bufferByteView(pixels, pixels.position(), pixels.capacity());
        this.readPixelsInto(x, y, width, height, format, out);
    }

    // jaggl's array forms (offsets in elements).
    glReadPixelsi(x: GLint, y: GLint, width: GLsizei, height: GLsizei, format: GLenum, type: GLenum, pixels: Int32Array, offset: number): void {
        this.glReadPixels(x, y, width, height, format, type, ByteBuffer.wrap(new Int8Array(pixels.buffer, pixels.byteOffset + offset * 4, (pixels.length - offset) * 4)));
    }

    glReadPixelsub(x: GLint, y: GLint, width: GLsizei, height: GLsizei, format: GLenum, type: GLenum, pixels: Uint8Array | Int8Array, offset: number): void {
        this.glReadPixels(x, y, width, height, format, type, ByteBuffer.wrap(new Int8Array(pixels.buffer, pixels.byteOffset + offset, pixels.length - offset)));
    }

    private readPixelsInto(x: number, y: number, width: number, height: number, format: number, out: Uint8Array): void {
        const host = this.requireHost();
        const source = this.readSource();
        if (source === null) {
            this.state.setError(E.GL_INVALID_OPERATION);
            return;
        }
        const rgba = readWindowPixels(host.gpu, source.texture, source.width, source.height, x, y, width, height, this.state, source);
        // Rows pack at PACK_ALIGNMENT, which four-byte pixels always meet.
        const n = Math.min(rgba.length, out.length - (out.length % 4));
        if (format === E.GL_RGBA) {
            out.set(rgba.subarray(0, n));
            return;
        }
        for (let i = 0; i < n; i += 4) {
            out[i] = rgba[i + 2];
            out[i + 1] = rgba[i + 1];
            out[i + 2] = rgba[i];
            out[i + 3] = rgba[i + 3];
        }
    }

    // glTexSubImage2D (GL 1.1): jaggl's glTexSubImage2Di/ub/f update sprite, font and glyph textures in place.
    glTexSubImage2D(target: GLenum, level: GLint, xoffset: GLint, yoffset: GLint, width: GLsizei, height: GLsizei, format: GLenum, type: GLenum, pixels: Buffer | null): void {
        if (target !== E.GL_TEXTURE_2D && !isCubeFace(target)) {
            throw unsupported('glTexSubImage2D target', target);
        }
        this.texSubImage(target, level, xoffset, yoffset, 0, width, height, 1, format, type, pixels);
    }

    // glTexSubImage3D (GL 1.2).
    glTexSubImage3D(target: GLenum, level: GLint, xoffset: GLint, yoffset: GLint, zoffset: GLint, width: GLsizei, height: GLsizei, depth: GLsizei, format: GLenum, type: GLenum, pixels: Buffer | null): void {
        if (target !== E.GL_TEXTURE_3D) {
            throw unsupported('glTexSubImage3D target', target);
        }
        this.texSubImage(target, level, xoffset, yoffset, zoffset, width, height, depth, format, type, pixels);
    }

    private texSubImage(target: number, level: number, x: number, y: number, z: number, width: number, height: number, depth: number, format: number, type: number, pixels: Buffer | null): void {
        const scalarBytes = type === E.GL_HALF_FLOAT ? 2 : type === E.GL_FLOAT ? 4 : 1;
        if (type !== E.GL_UNSIGNED_BYTE && (scalarBytes === 1 || format !== E.GL_RGBA)) {
            throw unsupported('texture pixel type', type);
        }
        if (pixels === null || width < 0 || height < 0 || depth < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const s = this.state.pixelStore;
        const unpack = {
            alignment: requireNonNull(s.get(E.GL_UNPACK_ALIGNMENT)),
            rowLength: requireNonNull(s.get(E.GL_UNPACK_ROW_LENGTH)),
            skipRows: requireNonNull(s.get(E.GL_UNPACK_SKIP_ROWS)),
            skipPixels: requireNonNull(s.get(E.GL_UNPACK_SKIP_PIXELS))
        };
        const objTarget: TextureTarget = isCubeFace(target) ? E.GL_TEXTURE_CUBE_MAP : (target as TextureTarget);
        const face = isCubeFace(target) ? cubeFaceIndex(target) : 0;
        // glTexSubImage consumes the client pixels before returning. A display list must keep them for every replay.
        const packed = unpackImage(clientBytes(pixels), width, height, depth, componentCount(format) * scalarBytes, unpack, this.compiling === null);
        const apply = (): void => {
            const texture = this.boundTexture(objTarget);
            const image = texture.images[face].get(level);
            if (!image) {
                return this.state.setError(E.GL_INVALID_OPERATION);
            }
            const base = image.base, hdr = isFloatFormat(image.internalFormat);
            if (scalarBytes > 1 && !hdr) {
                return this.state.setError(E.GL_INVALID_OPERATION);
            }
            // Matching formats already have the GPU layout, except GL_RGB which uses opaque RGBA storage.
            const converted = format === base && base !== E.GL_RGB ? packed : convertPixels(new Uint8Array(packed), format, base);
            const nativeType = image.internalFormat === E.GL_RGBA32F_ARB ? E.GL_FLOAT : E.GL_HALF_FLOAT;
            const texels = hdr && type !== nativeType
                ? unpackFloatRgba(converted, width, height, depth, { alignment: 1, rowLength: 0, skipRows: 0, skipPixels: 0 }, type, image.internalFormat) : converted;
            const error = texture.subImage(this.host?.gpu ?? null, face, level, x, y, z, width, height, depth, texels);
            if (error !== 0) {
                this.state.setError(error);
            }
        };
        if (this.compiling === null) {
            apply();
        } else {
            this.pushCompiled(apply);
        }
    }

    // javax.media.opengl.GL.glTexParameteri(III)V
    glTexParameteri(target: GLenum, pname: GLenum, param: GLint): void {
        this.checkTexParameter(target, pname, param);
        if (this.compiling === null) {
            this.boundTexture(target as TextureTarget).setParameter(pname, param);
        } else {
            this.pushCompiled(() => this.boundTexture(target as TextureTarget).setParameter(pname, param));
        }
    }

    // javax.media.opengl.GL.glTranslatef(FFF)V
    glTranslatef(x: GLfloat, y: GLfloat, z: GLfloat): void {
        if (this.compiling === null) {
            this.state.translate(x, y, z);
        } else {
            this.pushCompiled(this.state.translate.bind(this.state, x, y, z));
        }
    }

    private recordFastVertex(xx: number, yy: number, zz: number): void {
        const c = this.compiling;
        if (c === null) {
            return;
        }
        const f = c.fast;
        if (f === null || f === undefined) {
            return;
        }
        if (f.stage !== 1) {
            c.fast = null;
            return;
        }
        f.vertices.push(xx, yy, zz, f.pendingTex ? f.curS : 0, f.pendingTex ? f.curT : 0);
        f.hasVertexTex.push(f.pendingTex ? 1 : 0);
        if (!f.pendingTex) {
            f.allTexCoords = false;
        }
    }

    // javax.media.opengl.GL.glVertex2f(FF)V
    glVertex2f(x: GLfloat, y: GLfloat): void {
        const xx = Math.fround(x),
            yy = Math.fround(y);
        if (this.compiling === null) {
            this.immediate.vertex(xx, yy, this.state);
        } else {
            this.recordFastVertex(xx, yy, 0);
            this.compiling.commands.push(this.immediate.vertex.bind(this.immediate, xx, yy, this.state, 0));
        }
    }

    // jaggl.OpenGL.glVertex2i(II)V
    glVertex2i(x: GLint, y: GLint): void {
        this.glVertex2f(x, y);
    }

    // jaggl.OpenGL.glVertex3f(FFF)V
    glVertex3f(x: GLfloat, y: GLfloat, z: GLfloat): void {
        const xx = Math.fround(x),
            yy = Math.fround(y),
            zz = Math.fround(z);
        if (this.compiling === null) {
            this.immediate.vertex(xx, yy, this.state, zz);
        } else {
            this.recordFastVertex(xx, yy, zz);
            this.compiling.commands.push(this.immediate.vertex.bind(this.immediate, xx, yy, this.state, zz));
        }
    }

    // javax.media.opengl.GL.glVertexPointer(IIILjava/nio/Buffer;)V
    glVertexPointer(size: GLint, type: GLenum, stride: GLsizei, ptr: Buffer | null): void;

    // javax.media.opengl.GL.glVertexPointer(IIIJ)V
    glVertexPointer(size: GLint, type: GLenum, stride: GLsizei, ptr_buffer_offset: bigint): void;

    glVertexPointer(size: GLint, type: GLenum, stride: GLsizei, ptr: Buffer | null | bigint): void {
        if (size !== 2 && size !== 3 && size !== 4) {
            throw unsupported('glVertexPointer size', size);
        }
        if (type !== E.GL_FLOAT) {
            throw unsupported('glVertexPointer type', type);
        }
        this.setPointer(this.state.vertexArray, size, type, stride, ptr);
    }

    private setViewport(x: number, y: number, width: number, height: number): void {
        if (width < 0 || height < 0) {
            this.state.setError(E.GL_INVALID_VALUE);
            return;
        }
        const vp = this.state.viewport;
        const nx = x + this.captureDx;
        const ny = y + this.captureDy;
        if (vp[0] === nx && vp[1] === ny && vp[2] === width && vp[3] === height) {
            return;
        }
        vp[0] = nx;
        vp[1] = ny;
        vp[2] = width;
        vp[3] = height;
        this.state.uniformRevision++;
    }

    // javax.media.opengl.GL.glViewport(IIII)V
    glViewport(x: GLint, y: GLint, width: GLsizei, height: GLsizei): void {
        if (this.compiling === null) {
            this.setViewport(x, y, width, height);
        } else {
            this.pushCompiled(() => this.setViewport(x, y, width, height));
        }
    }

    // javax.media.opengl.GL.isExtensionAvailable(Ljava/lang/String;)Z
    isExtensionAvailable(glExtensionName: string | null): boolean {
        return profileHasExtension(this.profile, glExtensionName);
    }

    // javax.media.opengl.GL.setSwapInterval(I)V
    setSwapInterval(interval: number): void {
        this.swapInterval = interval;
    }
}
