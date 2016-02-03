// Copied by rs-lazarus from its std/src/gpu/dx/render-abi.ts into the RuneScape 3 (rev 865) client
// (built 2016-02-03), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The jagdx worker uses COM handles on the wire. Both the Java peer and static handle bindings
// identify the same Direct3D operations. Adapter queries operate on the page device.

// D3D9 exposes 16 vertex streams and 16 pixel samplers.
export const enum DeviceBinding {
    FirstStream = 0,
    Indices = 16,
    Declaration,
    VertexShader,
    PixelShader,
    FirstTexture,
    End = FirstTexture + 16,
}
const deviceBindings: Partial<Record<string, DeviceBinding>> = {
    SetStreamSource: DeviceBinding.FirstStream,
    SetIndices: DeviceBinding.Indices,
    SetVertexDeclaration: DeviceBinding.Declaration,
    SetVertexShader: DeviceBinding.VertexShader,
    SetPixelShader: DeviceBinding.PixelShader,
    SetTexture: DeviceBinding.FirstTexture,
};

export interface RenderOp {
    readonly code: number;
    readonly owner: string;
    readonly name: string;
    readonly descriptor: string;
    /** J is a COM handle. A is a native address whose bytes travel with the call. */
    readonly fields: readonly string[];
    /** Inline scalar positions in the jagdx record. Arrays, structs and addresses use the payload. */
    readonly wordFields: readonly number[];
    readonly floatFields: readonly number[];
    readonly binding?: DeviceBinding;
    readonly download: boolean;
    readonly geometryUpload: boolean;
}

export { PAYLOAD_CHUNK, RESIZE } from '../worker/ring';
export const FORGET_HANDLE = 2;
export const renderOps: RenderOp[] = [];

/** Assigns a wire operation to a jagdx native, including the receiver and inline fields for peer-struct snapshots. */
function method(owner: string, signature: string, peerFields?: string[]): RenderOp {
    const at = signature.indexOf('(');
    const name = signature.slice(0, at), descriptor = signature.slice(at);
    const fields = peerFields ?? descriptor.slice(1, descriptor.indexOf(')')).match(/\[F|\[B|L[^;]+;|[JIZF]/g) ?? [];
    if (name === 'Upload' || name === 'Download') fields[fields.length - 1] = 'A';
    if ((name === 'SetVertexShaderConstantF' || name === 'SetPixelShaderConstantF') && fields[2] === 'J') fields[2] = 'A';
    if (name === 'CreateVertexDeclaration') fields[1] = 'A';
    const geometryUpload = name === 'Upload' && (owner === 'IDirect3DVertexBuffer' || owner === 'IDirect3DIndexBuffer');
    const binding = owner === 'IDirect3DDevice' ? deviceBindings[name] : undefined;
    const wordFields = fields.flatMap((f, i) => f === 'J' || f === 'I' || f === 'Z' ? [i] : []);
    const floatFields = fields.flatMap((f, i) => f === 'F' ? [i] : []);
    const op = { code: renderOps.length + 4, owner: 'jagdx/' + owner, name, descriptor, fields, wordFields, floatFields,
        binding, download: name === 'Download', geometryUpload };
    renderOps.push(op);
    return op;
}

/** Registers the native overloads exported by each jagdx COM interface. */
function methods(owner: string, signatures: readonly string[]): void {
    for (const signature of signatures) method(owner, signature);
}

methods('IUnknown', ['AddRef(J)I', 'Release(J)I']);
methods('D3DLIGHT', [
    'Create()J', 'Destroy(J)V', 'SetType(JI)V', 'SetDiffuse(JFFFF)V', 'SetAmbient(JFFFF)V',
    'SetSpecular(JFFFF)V', 'SetPosition(JFFF)V', 'SetDirection(JFFF)V', 'SetRange(JF)V',
    'SetAttenuation(JFFF)V', 'SetSpotParams(JFFF)V',
]);
methods('IDirect3DDevice', [
    'Destroy(J)V', 'Reset(JLjagdx/D3DPRESENT_PARAMETERS;)I', 'BeginScene(J)I', 'EndScene(J)I', 'TestCooperativeLevel(J)I',
    'SetRenderState(JII)I', 'SetRenderStateb(JIZ)I', 'SetRenderStatef(JIF)I', 'SetTextureStageState(JIII)I',
    'SetSamplerState(JIII)I', 'SetTexture(JIJ)I', 'SetTransform(JI[F)I', 'SetLight(JIJ)I', 'LightEnable(JIZ)Z',
    'SetViewport(JIIIIFF)I', 'SetScissorRect(JIIII)I', 'SetStreamSource(JIJII)I', 'SetIndices(JJ)I',
    'SetVertexDeclaration(JJ)I', 'SetVertexShader(JJ)I', 'SetPixelShader(JJ)I',
    'SetVertexShaderConstantF(JIJI)I', 'SetPixelShaderConstantF(JIJI)I',
    'Clear(JIIFI)I', 'DrawPrimitive(JIII)I', 'DrawIndexedPrimitive(JIIIIII)I', 'DrawIndexedPrimitiveIB(JJIIIIII)I',
    'CreateVertexBuffer(JIIII)J', 'CreateIndexBuffer(JIIII)J', 'CreateVertexDeclaration(JJ)J',
    'CreateTexture(JIIIIII)J', 'CreateCubeTexture(JIIIII)J', 'CreateVolumeTexture(JIIIIIII)J',
    'CreateVertexShader(J[B)J', 'CreatePixelShader(J[B)J', 'CreateEventQuery(J)J',
    'GetSwapChain(JI)J', 'CreateAdditionalSwapChain(JLjagdx/D3DPRESENT_PARAMETERS;)J', 'GetBackBuffer(JIII)J',
    'GetRenderTarget(JI)J', 'GetDepthStencilSurface(J)J', 'SetRenderTarget(JIJ)I', 'SetDepthStencilSurface(JJ)I',
    'CreateRenderTarget(JIIIIIZ)J', 'CreateDepthStencilSurface(JIIIIIZ)J', 'CreateOffscreenPlainSurface(JIIII)J',
    'StretchRect(JJIIIIJIIIII)I', 'GetRenderTargetData(JJJ)V', 'UpdateTexture(JJJ)I',
]);
for (const owner of ['IDirect3DVertexBuffer', 'IDirect3DIndexBuffer']) {
    methods(owner, ['Lock(JIII)J', 'Unlock(J)V', 'Upload(JIIIJ)I', 'Download(JIIIJ)I']);
}
methods('IDirect3DSurface', ['Upload(JIIIIIIJ)I', 'Download(JIIIIIIJ)I']);
methods('IDirect3DTexture', ['Upload(JIIIIIIIJ)I', 'Download(JIIIIIIIJ)I', 'GetSurfaceLevel(JI)J']);
methods('IDirect3DCubeTexture', ['Upload(JIIIIIIIIJ)I', 'Download(JIIIIIIIIJ)I']);
methods('IDirect3DVolumeTexture', ['Upload(JIIIIIIIIIJ)I', 'Download(JIIIIIIIIIJ)I']);
methods('IDirect3DSwapChain', ['GetBackBuffer(JII)J', 'Present(JI)I']);
methods('IDirect3DEventQuery', ['Issue(J)I', 'IsSignaled(J)I']);

// IDirect3DDevice's peer bindings take Java float arrays and a VertexElementCollection.
methods('IDirect3DDevice', ['SetFVF(JI)I', 'SetVertexShaderConstantF(JI[FI)I', 'SetPixelShaderConstantF(JI[FI)I']);
export const peerDeclarationSignature = '_CreateVertexDeclaration(Ljagdx/VertexElementCollection;Ljagdx/IDirect3DVertexDeclaration;)I';
export const peerDeclarationOp = method('IDirect3DDevice', peerDeclarationSignature, []);
export const peerLightOp = method('IDirect3DDevice', 'SetLight(ILjagdx/D3DLIGHT;)I', ['J', 'I', 'I']);
export const deviceContextSignature = 'CreateDeviceContext(JIILjava/awt/Component;ILjagdx/D3DPRESENT_PARAMETERS;)J';
export const peerDeviceSignature = '_CreateDevice(IILjava/awt/Canvas;ILjagdx/D3DPRESENT_PARAMETERS;Ljagdx/IDirect3DDevice;)I';
