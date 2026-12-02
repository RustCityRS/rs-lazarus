// jagdx.IDirect3D: one adapter, the page's WebGPU device, offering what Direct3DDevice implements.

import { createCanvasGlContext, GpuDevice, webGpuCapsProfile } from '../../gpu';
import { GLX as E } from '../../gpu/GlEnums';
import GLContext from '../../javax/media/opengl/GLContext';
import { jniGetField, jniSetField, type ScriptClass } from '../../jvm/jni';
import * as peers from '../peers';
import Direct3DDevice from './Direct3DDevice';
import { D3D_OK, D3DERR_NOTAVAILABLE, Direct3DResource, E_FAIL, textureFormat } from './resources';

const D3DFMT_X8R8G8B8 = 22;
const D3DFMT_A8R8G8B8 = 21;
const DEPTH_FORMATS = new Set([75, 77, 80]); // D24S8, D24X8, D16
const D3DUSAGE_RENDERTARGET = 1;
const D3DUSAGE_DEPTHSTENCIL = 2;

/** The texture units the driver's indexed draws read (at most three). */
function textureUnits(): number {
    const gpu = GpuDevice.current();
    if (gpu === null) return 0;
    const units = webGpuCapsProfile(gpu.device.limits).integers[String(E.GL_MAX_TEXTURE_UNITS)];
    return Math.max(1, Math.min(3, units === undefined || units.length === 0 ? 4 : units[0]));
}

function supported(ok: boolean): number {
    return ok ? D3D_OK : D3DERR_NOTAVAILABLE;
}

export const IDirect3D: ScriptClass = {
    natives: {
        '_Direct3DCreate(ILjagdx/IDirect3D;)I': (_cls: unknown, _sdkVersion: number, out: object) => {
            const gpu = GpuDevice.current();
            if (gpu === null || gpu.lost) return E_FAIL;
            peers.attachPeer(out, new Direct3DResource());
            return D3D_OK;
        },
        '_GetDeviceCaps(IILjagdx/D3DCAPS;)I': (_self: object, _adapter: number, _deviceType: number, caps: object) => {
            const set = (field: string, value: number) => jniSetField(caps, field + ':I', value | 0);
            set('DevCaps', 0x100000); // HWTRANSFORMANDLIGHT
            set('RasterCaps', 0x1000000); // SCISSORTEST
            // PERSPECTIVE, ALPHA, PROJECTED, CUBEMAP, VOLUMEMAP, MIPMAP, MIPVOLUMEMAP, MIPCUBEMAP; not POW2.
            set('TextureCaps', 0x1 | 0x4 | 0x400 | 0x800 | 0x2000 | 0x4000 | 0x8000 | 0x10000);
            // DISABLE, SELECTARG1/2, MODULATE(2X/4X), ADD, ADDSIGNED(2X), SUBTRACT, BLEND*ALPHA, LERP.
            set('TextureOpCaps', 0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x20 | 0x40 | 0x80 | 0x100 | 0x200 | 0x800 | 0x1000 | 0x2000 | 0x8000 | 0x2000000);
            set('SrcBlendCaps', 0x7ff);
            set('DestBlendCaps', 0x3ff);
            set('MaxSimultaneousTextures', textureUnits());
            set('MaxActiveLights', 8);
            set('MaxStreams', 16);
            set('VertexShaderVersion', 0xfffe0200); // vs_2_0: shaders run translated (gpu/Direct3DShader.ts)
            return D3D_OK;
        },
        '_GetAdapterIdentifier(IILjagdx/D3DADAPTER_IDENTIFIER;)I': (_self: object, _adapter: number, _flags: number, id: object) => {
            jniSetField(id, 'Description:Ljava/lang/String;', 'WebGPU');
            jniSetField(id, 'VendorID:I', 0);
            jniSetField(id, 'DriverVersion:J', 0n);
            return D3D_OK;
        },
        '_GetAdapterDisplayMode(ILjagdx/D3DDISPLAYMODE;)I': (_self: object, _adapter: number, mode: object) => {
            jniSetField(mode, 'Format:I', D3DFMT_X8R8G8B8);
            return D3D_OK;
        },
        'CheckDeviceType(IIIIZ)I': (_self: object, _adapter: number, _deviceType: number, _displayFormat: number, backBufferFormat: number, _windowed: boolean) =>
            supported(backBufferFormat === D3DFMT_X8R8G8B8 || backBufferFormat === D3DFMT_A8R8G8B8),
        'CheckDeviceFormat(IIIIII)I': (_self: object, _adapter: number, _deviceType: number, _displayFormat: number, usage: number, _resourceType: number, format: number) => {
            if (usage & D3DUSAGE_DEPTHSTENCIL) return supported(DEPTH_FORMATS.has(format));
            if (usage & D3DUSAGE_RENDERTARGET) return supported(format === D3DFMT_X8R8G8B8 || format === D3DFMT_A8R8G8B8);
            return supported(textureFormat(format) !== null);
        },
        // WebGPU multisamples four times, which serves every level the client asks for.
        'CheckDeviceMultiSampleType(IIIZI)I': (_self: object, _adapter: number, _deviceType: number, _format: number, _windowed: boolean, type: number) => supported(type === 0 || (type >= 2 && type <= 4)),
        'CheckDepthStencilMatch(IIIII)I': () => D3D_OK,
        '_CreateDevice(IILjava/awt/Canvas;ILjagdx/D3DPRESENT_PARAMETERS;Ljagdx/IDirect3DDevice;)I': (
            _self: object,
            _adapter: number,
            _deviceType: number,
            canvas: object | null,
            _behaviorFlags: number,
            params: object | null,
            out: object
        ) => {
            if (canvas === null) return D3DERR_NOTAVAILABLE;
            const samples = params === null ? 0 : jniGetField<number>(params, 'MultiSampleType:I');
            const created = createCanvasGlContext(canvas, { samples, supersample: true });
            if (created === null) return D3DERR_NOTAVAILABLE;
            let current: number;
            try {
                current = created.context.makeCurrent();
            } catch {
                current = GLContext.CONTEXT_NOT_CURRENT;
            }
            if (current === GLContext.CONTEXT_NOT_CURRENT) {
                created.context.destroy();
                created.drawable.setRealized(false);
                return D3DERR_NOTAVAILABLE;
            }
            const device = new Direct3DDevice(created.drawable, created.context, created.gl);
            if (params !== null) fillBackBufferSize(device, params);
            peers.attachPeer(out, device);
            return D3D_OK;
        },
    },
};

/** A windowed device's back buffer is the window's size where the parameters leave it 0. */
export function fillBackBufferSize(device: Direct3DDevice, params: object): void {
    const [width, height] = device.windowSize();
    if (jniGetField<number>(params, 'BackBufferWidth:I') === 0) jniSetField(params, 'BackBufferWidth:I', width);
    if (jniGetField<number>(params, 'BackBufferHeight:I') === 0) jniSetField(params, 'BackBufferHeight:I', height);
}
